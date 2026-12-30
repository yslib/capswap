//! The Modifier Keys pane stores one array per native keyboard key in the
//! current user's global, current-host CFPreferences domain.
use super::keymap::KeyMap;
use libloading::Library;
use objc2::rc::autoreleasepool;
use objc2_core_foundation::{
    CFPreferencesCopyValue, CFPreferencesSetValue, CFPreferencesSynchronize, CFString, CFType,
    kCFPreferencesAnyApplication, kCFPreferencesCurrentHost, kCFPreferencesCurrentUser,
};
use objc2_io_kit::IOHIDServiceClient;
use std::io;
use std::sync::OnceLock;

const FRAMEWORK: &str =
    "/System/Library/PrivateFrameworks/MachineSettings.framework/MachineSettings";
const PREFIX: &str = "com.apple.keyboard.modifiermapping";

// The suffix is not always vendor-product-0. Ask the same resolver used by
// KeyboardSettings. Never guess a key if this private API is unavailable.
pub(super) fn key(service: &IOHIDServiceClient) -> Option<String> {
    type Resolve = unsafe extern "C-unwind" fn(&IOHIDServiceClient) -> *const CFType;
    static LIBRARY: OnceLock<Option<Library>> = OnceLock::new();
    // SAFETY: Load only Apple's framework by absolute path and keep it loaded
    // for the lifetime of its exported functions and NSString constants.
    let library = LIBRARY
        .get_or_init(|| unsafe { Library::new(FRAMEWORK) }.ok())
        .as_ref()?;
    autoreleasepool(|_| {
        // SAFETY: MachineSettings exports ModifierMappingKey as an NSString
        // constant. createKeyForKeyboard takes a service and returns a nullable
        // autoreleased NSString. Copy both strings before draining the pool.
        let (prefix, suffix) = unsafe {
            let prefix = library
                .get::<*const *const CFType>(b"ModifierMappingKey")
                .ok()?;
            let resolve = library.get::<Resolve>(b"createKeyForKeyboard").ok()?;
            let prefix = (**prefix).as_ref()?.downcast_ref::<CFString>()?;
            let suffix = resolve(service).as_ref()?.downcast_ref::<CFString>()?;
            (prefix.to_string(), suffix.to_string())
        };
        if prefix != PREFIX
            || suffix.is_empty()
            || !suffix
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return None;
        }
        Some(format!("{prefix}.{suffix}"))
    })
}

fn domain() -> (&'static CFString, &'static CFString, &'static CFString) {
    // SAFETY: These are immutable Core Foundation constants.
    unsafe {
        (
            kCFPreferencesAnyApplication,
            kCFPreferencesCurrentUser,
            kCFPreferencesCurrentHost,
        )
    }
}

pub(super) fn sync() -> io::Result<()> {
    let (app, user, host) = domain();
    if CFPreferencesSynchronize(app, user, host) {
        Ok(())
    } else {
        Err(io::Error::other(
            "cannot synchronize macOS Modifier Keys preferences",
        ))
    }
}

// The caller synchronizes the shared domain once per batch of reads.
pub(super) fn read_cached(key: &str) -> io::Result<Option<KeyMap>> {
    let (app, user, host) = domain();
    CFPreferencesCopyValue(&CFString::from_str(key), app, user, host)
        .as_deref()
        .map(KeyMap::parse)
        .transpose()
}

pub(super) fn write(key: &str, map: Option<&KeyMap>) -> io::Result<()> {
    let (app, user, host) = domain();
    let property = map.map(KeyMap::property);
    // SAFETY: The native preference accepts the same array of HID dictionaries
    // as the service. A null value removes just this keyboard's preference.
    unsafe {
        CFPreferencesSetValue(
            &CFString::from_str(key),
            property.as_deref().map(|v| v.as_ref()),
            app,
            user,
            host,
        );
    }
    sync()
}
