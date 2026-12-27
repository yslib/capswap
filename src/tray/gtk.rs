//! GTK owns the switch panel. The desktop host only renders the tray icon.
use super::{Event, Panel, View, notifier::Notifier};
use std::ffi::{CString, c_char, c_int, c_uint, c_ulong, c_void};
use std::io;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

type Object = *mut c_void;
type Text = *const c_char;
type Callback = *const ();

// Keep GTK optional even in GUI builds. No GTK symbol is needed for the CLI.
super::ffi::bindings! {
    Api, "libgtk-3.so.0",
    gtk_init_check(*mut c_int, *mut *mut *mut c_char) -> c_int;
    gtk_window_new(c_int) -> Object;
    gtk_window_set_title(Object, Text);
    gtk_window_set_icon_name(Object, Text);
    gtk_window_set_default_size(Object, c_int, c_int);
    gtk_window_set_resizable(Object, c_int);
    gtk_window_set_type_hint(Object, c_int);
    gtk_window_set_position(Object, c_int);
    gtk_window_present(Object);
    gtk_container_set_border_width(Object, c_uint);
    gtk_container_add(Object, Object);
    gtk_box_new(c_int, c_int) -> Object;
    gtk_box_pack_start(Object, Object, c_int, c_int, c_uint);
    gtk_box_pack_end(Object, Object, c_int, c_int, c_uint);
    gtk_label_new(Text) -> Object;
    gtk_label_set_xalign(Object, f32);
    gtk_label_set_line_wrap(Object, c_int);
    gtk_label_set_line_wrap_mode(Object, c_int);
    gtk_label_set_max_width_chars(Object, c_int);
    gtk_separator_new(c_int) -> Object;
    gtk_button_new_with_label(Text) -> Object;
    gtk_switch_new() -> Object;
    gtk_switch_set_active(Object, c_int);
    gtk_switch_get_active(Object) -> c_int;
    gtk_widget_set_valign(Object, c_int);
    gtk_widget_get_style_context(Object) -> Object;
    gtk_style_context_add_class(Object, Text);
    gtk_widget_destroy(Object);
    gtk_widget_show_all(Object);
    gtk_widget_hide(Object);
    g_signal_connect_data(Object, Text, Callback, Object, Callback, c_uint) -> c_ulong;
    g_timeout_add(c_uint, extern "C" fn(Object) -> c_int, Object) -> c_uint;
    g_main_context_iteration(Object, c_int) -> c_int;
    g_source_remove(c_uint) -> c_int;
}

// No Rust references cross a signal boundary. Handle events after returning
// from GLib so nested signals cannot replace widgets under an active callback.
static VERIFY: AtomicBool = AtomicBool::new(false);
static QUIT: AtomicBool = AtomicBool::new(false);
static HIDE: AtomicBool = AtomicBool::new(false);
static REFRESH: AtomicBool = AtomicBool::new(false);

extern "C" fn verify(_: Object, _: Object) {
    VERIFY.store(true, Relaxed);
}
extern "C" fn quit(_: Object, _: Object) {
    QUIT.store(true, Relaxed);
}
extern "C" fn close(_: Object, _: Object, _: Object) -> c_int {
    HIDE.store(true, Relaxed);
    1 // Keep the window alive until the user selects Quit.
}
extern "C" fn tick(_: Object) -> c_int {
    REFRESH.store(true, Relaxed);
    1 // G_SOURCE_CONTINUE
}
extern "C" fn defer_change(_: Object, _: c_int, _: Object) -> c_int {
    1 // Block the default state-set handler until we have live readback.
}

pub(super) struct Tray {
    api: Api,
    notifier: Notifier,
    window: Object,
    content: Object,
    timer: c_uint,
    switches: Vec<(usize, Object)>,
    present: bool,
}

impl Tray {
    pub(super) fn new() -> io::Result<Self> {
        let api = Api::load().map_err(|err| {
            io::Error::other(format!("install GTK 3 or use capswap status ({err})"))
        })?;
        // SAFETY: GTK accepts null argc/argv. This thread owns the window
        // and runs its default GLib main context until Drop.
        unsafe {
            if (api.gtk_init_check)(null_mut(), null_mut()) == 0 {
                return Err(io::Error::other(
                    "no GTK display available, run capswap in a desktop session or use capswap status",
                ));
            }
            let notifier = Notifier::new()?;
            let window = (api.gtk_window_new)(0); // GTK_WINDOW_TOPLEVEL
            (api.gtk_window_set_title)(window, c"capswap".as_ptr());
            (api.gtk_window_set_icon_name)(window, c"input-keyboard".as_ptr());
            (api.gtk_window_set_type_hint)(window, 1); // GDK_WINDOW_TYPE_HINT_DIALOG
            (api.gtk_window_set_position)(window, 2); // GTK_WIN_POS_MOUSE when supported
            (api.gtk_window_set_default_size)(window, 384, -1);
            (api.gtk_window_set_resizable)(window, 0);
            (api.g_signal_connect_data)(
                window,
                c"delete-event".as_ptr(),
                close as Callback,
                null_mut(),
                null(),
                0,
            );
            Ok(Self {
                timer: (api.g_timeout_add)(1000, tick, null_mut()),
                api,
                notifier,
                window,
                content: null_mut(),
                switches: Vec::new(),
                present: false,
            })
        }
    }
}

impl Api {
    // SAFETY: the caller supplies a live GtkBox. All dynamic labels are
    // plain text, including keyboard names supplied by a USB device.
    unsafe fn label(&self, parent: Object, text: &str, dim: bool) {
        let text = CString::new(text).unwrap_or_default();
        unsafe {
            let label = (self.gtk_label_new)(text.as_ptr());
            (self.gtk_label_set_xalign)(label, 0.0);
            (self.gtk_label_set_max_width_chars)(label, 40);
            (self.gtk_label_set_line_wrap)(label, 1);
            (self.gtk_label_set_line_wrap_mode)(label, 2); // PANGO_WRAP_WORD_CHAR
            if dim {
                let context = (self.gtk_widget_get_style_context)(label);
                (self.gtk_style_context_add_class)(context, c"dim-label".as_ptr());
            }
            (self.gtk_box_pack_start)(parent, label, 0, 1, 0);
        }
    }
}

impl View for Tray {
    fn render(&mut self, panel: &Panel) {
        let api = &self.api;
        self.switches.clear();
        // SAFETY: each container sinks its children's floating references.
        // Only switch pointers in the current content subtree are retained.
        unsafe {
            if !self.content.is_null() {
                (api.gtk_widget_destroy)(self.content);
            }
            let content = (api.gtk_box_new)(1, 14);
            (api.gtk_container_set_border_width)(content, 18);
            (api.gtk_container_add)(self.window, content);
            self.content = content;
            api.label(content, "Caps Lock ↔ Left Ctrl", true);
            for (index, row) in panel.rows.iter().enumerate() {
                let line = (api.gtk_box_new)(0, 16);
                let labels = (api.gtk_box_new)(1, 4);
                api.label(labels, &row.label, false);
                if !row.detail.is_empty() {
                    api.label(labels, &row.detail, true);
                }
                (api.gtk_box_pack_start)(line, labels, 1, 1, 0);
                if let Some(checked) = row.checked {
                    let switch = (api.gtk_switch_new)();
                    (api.gtk_widget_set_valign)(switch, 3); // GTK_ALIGN_CENTER
                    (api.gtk_switch_set_active)(switch, checked.into());
                    (api.g_signal_connect_data)(
                        switch,
                        c"state-set".as_ptr(),
                        defer_change as Callback,
                        null_mut(),
                        null(),
                        0,
                    );
                    (api.gtk_box_pack_end)(line, switch, 0, 0, 0);
                    self.switches.push((index, switch));
                }
                (api.gtk_box_pack_start)(content, line, 0, 1, 0);
            }
            if !panel.notice.is_empty() {
                api.label(content, &panel.notice, true);
            }
            (api.gtk_box_pack_start)(content, (api.gtk_separator_new)(0), 0, 1, 0);
            let footer = (api.gtk_box_new)(0, 8);
            if panel.offer_verification {
                let button = (api.gtk_button_new_with_label)(c"Verify keyboard state…".as_ptr());
                (api.g_signal_connect_data)(
                    button,
                    c"clicked".as_ptr(),
                    verify as Callback,
                    null_mut(),
                    null(),
                    0,
                );
                (api.gtk_box_pack_start)(footer, button, 0, 0, 0);
            }
            let exit = (api.gtk_button_new_with_label)(c"Quit".as_ptr());
            (api.g_signal_connect_data)(
                exit,
                c"clicked".as_ptr(),
                quit as Callback,
                null_mut(),
                null(),
                0,
            );
            (api.gtk_box_pack_end)(footer, exit, 0, 0, 0);
            (api.gtk_box_pack_start)(content, footer, 0, 1, 0);
            (api.gtk_widget_show_all)(content);
        }
    }

    fn wait(&mut self, panel: &Panel) -> Event {
        let api = &self.api;
        loop {
            // SAFETY: the only delete handler defers hiding. The window and
            // switches stay alive throughout each GLib iteration.
            unsafe {
                if self.present {
                    self.present = false;
                    (api.gtk_window_present)(self.window);
                }
                (api.g_main_context_iteration)(null_mut(), 1);
                if QUIT.swap(false, Relaxed) {
                    return Event::Quit;
                }
                if HIDE.swap(false, Relaxed) {
                    (api.gtk_widget_hide)(self.window);
                }
                if self.notifier.take_activation() {
                    self.present = true;
                    return Event::Refresh;
                }
                if VERIFY.swap(false, Relaxed) {
                    return Event::Verify;
                }
                for &(index, switch) in &self.switches {
                    let active = (api.gtk_switch_get_active)(switch) != 0;
                    if panel.rows[index].checked != Some(active) {
                        (api.gtk_switch_set_active)(switch, (!active).into());
                        return Event::Toggle(index);
                    }
                }
            }
            if REFRESH.swap(false, Relaxed) {
                return Event::Refresh;
            }
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        // SAFETY: these resources were created on this same GTK thread.
        unsafe {
            (self.api.g_source_remove)(self.timer);
            (self.api.gtk_widget_destroy)(self.window);
        }
    }
}
