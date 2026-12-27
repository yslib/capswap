//! Small GTK 3 ABI surface. Only the main thread owns the indicator and its
//! widgets. No pointers to Rust state are ever exposed to GTK.

use super::{Event, Menu, View};
use libloading::Library;
use std::ffi::{CString, c_char, c_int, c_uint, c_ulong, c_void};
use std::io;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

type Object = *mut c_void;
type Text = *const c_char;
type Callback = extern "C" fn(Object, Object);

macro_rules! bindings {
    ($($name:ident($($arg:ty),*) $(-> $ret:ty)?;)+) => {
        struct Api {
            $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)+
            // GLib may retain process-wide callbacks even after the last menu is destroyed.
            _library: std::mem::ManuallyDrop<Library>,
        }

        impl Api {
            fn open(name: &str) -> Result<Self, libloading::Error> {
                // SAFETY: only the two GTK 3 AppIndicator sonames below are
                // loaded. dlsym searches their GTK, GObject and GLib dependencies.
                // The handle outlives every call through the copied symbols.
                unsafe {
                    let library = Library::new(name)?;
                    Ok(Self {
                        $($name: *library.get(stringify!($name).as_bytes())?,)+
                        _library: std::mem::ManuallyDrop::new(library),
                    })
                }
            }
        }
    };
}

bindings! {
    gtk_init_check(*mut c_int, *mut *mut *mut c_char) -> c_int;
    gtk_menu_new() -> Object;
    gtk_menu_item_new_with_label(Text) -> Object;
    gtk_check_menu_item_new_with_label(Text) -> Object;
    gtk_check_menu_item_set_active(Object, c_int);
    gtk_check_menu_item_get_active(Object) -> c_int;
    gtk_menu_shell_append(Object, Object);
    gtk_widget_set_sensitive(Object, c_int);
    gtk_widget_show_all(Object);
    app_indicator_new(Text, Text, c_int) -> Object;
    app_indicator_set_status(Object, c_int);
    app_indicator_set_menu(Object, Object);
    g_signal_connect_data(Object, Text, Callback, Object, Option<Callback>, c_uint) -> c_ulong;
    g_timeout_add(c_uint, extern "C" fn(Object) -> c_int, Object) -> c_uint;
    g_main_context_iteration(Object, c_int) -> c_int;
    g_source_remove(c_uint) -> c_int;
    g_object_unref(Object);
}

// GTK can dispatch nested signals. The callbacks only set flags. All controller
// operations and menu replacement happen after leaving the GLib dispatcher.
static VERIFY: AtomicBool = AtomicBool::new(false);
static QUIT: AtomicBool = AtomicBool::new(false);
static REFRESH: AtomicBool = AtomicBool::new(false);

extern "C" fn verify(_: Object, _: Object) {
    VERIFY.store(true, Relaxed);
}

extern "C" fn quit(_: Object, _: Object) {
    QUIT.store(true, Relaxed);
}

extern "C" fn tick(_: Object) -> c_int {
    REFRESH.store(true, Relaxed);
    1 // G_SOURCE_CONTINUE
}

pub(super) struct Tray {
    api: Api,
    indicator: Object,
    timer: c_uint,
    checks: Vec<Object>,
}

fn label(text: &str) -> CString {
    CString::new(text).unwrap_or_default()
}

impl Tray {
    pub(super) fn new() -> io::Result<Self> {
        let api = Api::open("libayatana-appindicator3.so.1")
            .or_else(|_| Api::open("libappindicator3.so.1"))
            .map_err(|err| {
                io::Error::other(format!(
                    "install GTK 3 and Ayatana AppIndicator or use the CLI (capswap status): {err}"
                ))
            })?;
        // SAFETY: GTK accepts null argc/argv. Create the timer and indicator
        // on this thread and retain them until Drop.
        unsafe {
            if (api.gtk_init_check)(null_mut(), null_mut()) == 0 {
                return Err(io::Error::other(
                    "no GTK display available, run capswap in a desktop session or use capswap status",
                ));
            }
            let indicator =
                (api.app_indicator_new)(c"capswap".as_ptr(), c"input-keyboard".as_ptr(), 0);
            if indicator.is_null() {
                return Err(io::Error::other(
                    "could not create tray icon, use capswap status",
                ));
            }
            let timer = (api.g_timeout_add)(1000, tick, null_mut());
            Ok(Self {
                api,
                indicator,
                timer,
                checks: Vec::new(),
            })
        }
    }
}

impl View for Tray {
    fn render(&mut self, state: &Menu) {
        let banner = &state.notice;
        let api = &self.api;
        self.checks.clear();
        // SAFETY: GTK copies labels. The menu sinks its children's floating
        // references. AppIndicator sinks the new menu and releases the old
        // one, so only pointers from the current menu are kept in checks.
        unsafe {
            let menu = (api.gtk_menu_new)();
            if !banner.is_empty() {
                let notice = (api.gtk_menu_item_new_with_label)(label(banner).as_ptr());
                (api.gtk_widget_set_sensitive)(notice, 0);
                (api.gtk_menu_shell_append)(menu, notice);
            }
            for row in &state.rows {
                let name = label(&row.label);
                let item = if let Some(checked) = row.checked {
                    let item = (api.gtk_check_menu_item_new_with_label)(name.as_ptr());
                    (api.gtk_check_menu_item_set_active)(item, checked.into());
                    item
                } else {
                    let item = (api.gtk_menu_item_new_with_label)(name.as_ptr());
                    (api.gtk_widget_set_sensitive)(item, 0);
                    item
                };
                (api.gtk_menu_shell_append)(menu, item);
                self.checks.push(item);
            }
            if state.offer_verification {
                let item = (api.gtk_menu_item_new_with_label)(c"Verify keyboard state…".as_ptr());
                (api.g_signal_connect_data)(
                    item,
                    c"activate".as_ptr(),
                    verify,
                    null_mut(),
                    None,
                    0,
                );
                (api.gtk_menu_shell_append)(menu, item);
            }
            let exit = (api.gtk_menu_item_new_with_label)(c"Quit".as_ptr());
            (api.g_signal_connect_data)(exit, c"activate".as_ptr(), quit, null_mut(), None, 0);
            (api.gtk_menu_shell_append)(menu, exit);
            (api.gtk_widget_show_all)(menu);
            (api.app_indicator_set_menu)(self.indicator, menu);
            (api.app_indicator_set_status)(self.indicator, 1); // ACTIVE
        }
    }

    fn wait(&mut self, menu: &Menu) -> Event {
        let api = &self.api;
        loop {
            // SAFETY: AppIndicator owns these check items for the lifetime of
            // the current menu. No Rust callback mutates or replaces them.
            unsafe {
                (api.g_main_context_iteration)(null_mut(), 1);
                if QUIT.swap(false, Relaxed) {
                    return Event::Quit;
                }
                if VERIFY.swap(false, Relaxed) {
                    return Event::Verify;
                }
                for (i, (&item, row)) in self.checks.iter().zip(&menu.rows).enumerate() {
                    let Some(checked) = row.checked else {
                        continue;
                    };
                    if ((api.gtk_check_menu_item_get_active)(item) != 0) != checked {
                        // The controller alone confirms the new state after
                        // the helper returns. Restore the check while waiting.
                        (api.gtk_check_menu_item_set_active)(item, checked.into());
                        return Event::Toggle(i);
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
        // SAFETY: tick always returns G_SOURCE_CONTINUE. Both resources were
        // created by new() and have not been released elsewhere.
        unsafe {
            (self.api.g_source_remove)(self.timer);
            (self.api.app_indicator_set_status)(self.indicator, 0);
            (self.api.g_object_unref)(self.indicator);
        }
    }
}
