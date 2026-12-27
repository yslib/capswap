//! Load the desktop ABI only on the tray path. GTK and GIO register types
//! and callbacks globally, so successful loads live for the whole process.
macro_rules! bindings {
    ($api:ident, $soname:literal, $($name:ident($($arg:ty),*) $(-> $ret:ty)?;)+) => {
        struct $api {
            $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)+
            _library: std::mem::ManuallyDrop<libloading::Library>,
        }

        impl $api {
            fn load() -> Result<Self, libloading::Error> {
                // SAFETY: callers declare the C signatures of the versioned
                // library and its dependencies. No symbol outlives its handle.
                unsafe {
                    let library = libloading::Library::new($soname)?;
                    Ok(Self {
                        $($name: *library.get(stringify!($name).as_bytes())?,)+
                        _library: std::mem::ManuallyDrop::new(library),
                    })
                }
            }
        }
    };
}

pub(super) use bindings;
