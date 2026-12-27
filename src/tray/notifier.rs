//! StatusNotifierItem on the session bus. The host supplies the icon and
//! forwards clicks. The application owns the controls, even on Wayland.
use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::io;
use std::ptr::{self, null_mut};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

const PATH: &CStr = c"/StatusNotifierItem";
const WATCHER: &CStr = c"org.kde.StatusNotifierWatcher";
const ITEM: &CStr = c"org.kde.StatusNotifierItem";
const XML: &CStr = cr#"<node><interface name="org.kde.StatusNotifierItem">
  <property name="Id" type="s" access="read"/>
  <property name="Category" type="s" access="read"/>
  <property name="Title" type="s" access="read"/>
  <property name="Status" type="s" access="read"/>
  <property name="IconName" type="s" access="read"/>
  <property name="ItemIsMenu" type="b" access="read"/>
  <method name="Activate"><arg type="i"/><arg type="i"/></method>
  <method name="SecondaryActivate"><arg type="i"/><arg type="i"/></method>
  <method name="ContextMenu"><arg type="i"/><arg type="i"/></method>
  <method name="Scroll"><arg type="i"/><arg type="s"/></method>
</interface></node>"#;

type Object = *mut c_void;
type Text = *const c_char;
type Destroy = Option<extern "C" fn(Object)>;
type Appeared = extern "C" fn(Object, Text, Text, Object);
type Vanished = Option<extern "C" fn(Object, Text, Object)>;
type Ready = Option<extern "C" fn(Object, Object, Object)>;

#[repr(C)]
struct VTable {
    method: extern "C" fn(Object, Text, Text, Text, Text, Object, Object, Object),
    get: extern "C" fn(Object, Text, Text, Text, Text, *mut Object, Object) -> Object,
    set:
        Option<extern "C" fn(Object, Text, Text, Text, Text, Object, *mut Object, Object) -> c_int>,
    padding: [Object; 8],
}

super::ffi::bindings! {
    Gio, "libgio-2.0.so.0",
    g_bus_get_sync(c_int, Object, *mut Object) -> Object;
    g_bus_watch_name_on_connection(Object, Text, c_uint, Appeared, Vanished, Object, Destroy) -> c_uint;
    g_bus_unwatch_name(c_uint);
    g_dbus_node_info_new_for_xml(Text, *mut Object) -> Object;
    g_dbus_node_info_lookup_interface(Object, Text) -> Object;
    g_dbus_node_info_unref(Object);
    g_dbus_connection_register_object(Object, Text, Object, *const VTable, Object, Destroy, *mut Object) -> c_uint;
    g_dbus_connection_unregister_object(Object, c_uint) -> c_int;
    g_dbus_connection_call(Object, Text, Text, Text, Text, Object, Object, c_uint, c_int, Object, Ready, Object);
    g_dbus_method_invocation_return_value(Object, Object);
    g_variant_new_string(Text) -> Object;
    g_variant_new_boolean(c_int) -> Object;
    g_variant_new_tuple(*const Object, usize) -> Object;
    g_object_unref(Object);
}

// The process exports one item. Callbacks only request that the UI open.
// They never touch keyboard state or hold a pointer to a window.
static ACTIVATED: AtomicBool = AtomicBool::new(false);

fn activates(method: &CStr) -> bool {
    matches!(
        method.to_bytes(),
        b"Activate" | b"SecondaryActivate" | b"ContextMenu"
    )
}

extern "C" fn method(
    _: Object,
    _: Text,
    _: Text,
    _: Text,
    name: Text,
    _: Object,
    invocation: Object,
    data: Object,
) {
    // SAFETY: GIO validates the method and parameters, provides its owned
    // invocation, and returns the process-lifetime Gio pointer from new().
    unsafe {
        let gio = &*data.cast::<Gio>();
        if activates(CStr::from_ptr(name)) {
            ACTIVATED.store(true, Relaxed);
        }
        (gio.g_dbus_method_invocation_return_value)(invocation, null_mut());
    }
}

extern "C" fn property(
    _: Object,
    _: Text,
    _: Text,
    _: Text,
    name: Text,
    _: *mut Object,
    data: Object,
) -> Object {
    // SAFETY: the name is a valid declared property. GIO consumes the
    // floating variant returned to it.
    unsafe {
        let gio = &*data.cast::<Gio>();
        let value = match CStr::from_ptr(name).to_bytes() {
            b"Id" => c"capswap",
            b"Title" => c"Capswap",
            b"Category" => c"Hardware",
            b"Status" => c"Active",
            b"IconName" => c"input-keyboard",
            b"ItemIsMenu" => return (gio.g_variant_new_boolean)(0),
            _ => return null_mut(),
        };
        (gio.g_variant_new_string)(value.as_ptr())
    }
}

extern "C" fn appeared(bus: Object, _: Text, owner: Text, data: Object) {
    // SAFETY: the watcher supplies live bus and owner arguments. Registration
    // takes a single string (the item path), and consumes the floating tuple.
    unsafe {
        let gio = &*data.cast::<Gio>();
        let path = (gio.g_variant_new_string)(PATH.as_ptr());
        (gio.g_dbus_connection_call)(
            bus,
            owner,
            c"/StatusNotifierWatcher".as_ptr(),
            WATCHER.as_ptr(),
            c"RegisterStatusNotifierItem".as_ptr(),
            (gio.g_variant_new_tuple)(&path, 1),
            null_mut(),
            0,
            -1,
            null_mut(),
            None,
            null_mut(),
        );
    }
}

pub(super) struct Notifier {
    gio: &'static Gio,
    bus: Object,
    registration: c_uint,
    watch: c_uint,
}

impl Notifier {
    pub(super) fn new() -> io::Result<Self> {
        static API: OnceLock<Result<Gio, libloading::Error>> = OnceLock::new();
        let gio = API
            .get_or_init(Gio::load)
            .as_ref()
            .map_err(|e| io::Error::other(e.to_string()))?;
        let data = ptr::from_ref(gio).cast_mut().cast();
        let callbacks = VTable {
            method,
            get: property,
            set: None,
            padding: [null_mut(); 8],
        };
        // SAFETY: register_object copies the vtable and retains interface info.
        // The callback data lives for the process. Drop releases the bus last.
        unsafe {
            let bus = (gio.g_bus_get_sync)(2, null_mut(), null_mut()); // G_BUS_TYPE_SESSION
            if bus.is_null() {
                return Err(io::Error::other("no D-Bus session available for the tray"));
            }
            let node = (gio.g_dbus_node_info_new_for_xml)(XML.as_ptr(), null_mut());
            let mut registration = 0;
            if !node.is_null() {
                let info = (gio.g_dbus_node_info_lookup_interface)(node, ITEM.as_ptr());
                if !info.is_null() {
                    registration = (gio.g_dbus_connection_register_object)(
                        bus,
                        PATH.as_ptr(),
                        info,
                        &callbacks,
                        data,
                        None,
                        null_mut(),
                    );
                }
                (gio.g_dbus_node_info_unref)(node);
            }
            if registration == 0 {
                (gio.g_object_unref)(bus);
                return Err(io::Error::other("could not export StatusNotifierItem"));
            }
            // Handles startup before the panel and restarts of the host.
            let watch = (gio.g_bus_watch_name_on_connection)(
                bus,
                WATCHER.as_ptr(),
                0,
                appeared,
                None,
                data,
                None,
            );
            Ok(Self {
                gio,
                bus,
                registration,
                watch,
            })
        }
    }

    pub(super) fn take_activation(&self) -> bool {
        ACTIVATED.swap(false, Relaxed)
    }
}

impl Drop for Notifier {
    fn drop(&mut self) {
        // SAFETY: both IDs and the bus reference were acquired by new().
        unsafe {
            (self.gio.g_bus_unwatch_name)(self.watch);
            (self.gio.g_dbus_connection_unregister_object)(self.bus, self.registration);
            (self.gio.g_object_unref)(self.bus);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicks_open_the_panel_but_scrolling_does_not() {
        for name in [c"Activate", c"SecondaryActivate", c"ContextMenu"] {
            assert!(activates(name));
        }
        assert!(!activates(c"Scroll"));
    }

    #[test]
    fn gio_accepts_the_interface_and_primary_click_opens_the_panel() {
        let Ok(gio) = Gio::load() else { return };
        // SAFETY: exercise the real parser and variant ABI without a session
        // bus. The callback borrows Gio only during the synchronous call.
        unsafe {
            let node = (gio.g_dbus_node_info_new_for_xml)(XML.as_ptr(), null_mut());
            assert!(!node.is_null());
            assert!(!(gio.g_dbus_node_info_lookup_interface)(node, ITEM.as_ptr()).is_null());
            (gio.g_dbus_node_info_unref)(node);
            let data = ptr::from_ref(&gio).cast_mut().cast();
            let value = property(
                null_mut(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                c"ItemIsMenu".as_ptr(),
                null_mut(),
                data,
            );
            let read = gio
                ._library
                .get::<unsafe extern "C" fn(Object) -> c_int>(b"g_variant_get_boolean")
                .unwrap();
            let release = gio
                ._library
                .get::<unsafe extern "C" fn(Object)>(b"g_variant_unref")
                .unwrap();
            assert!(!value.is_null());
            assert_eq!(read(value), 0);
            release(value);
        }
    }
}
