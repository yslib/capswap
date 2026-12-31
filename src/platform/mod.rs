//! The only place that selects a runtime platform. Other targets can expose
//! a single logical keyboard for a system-wide setting.
use crate::app::Application;
use crate::model::{Authorization, Backend, Dispatch, Mode, Operation};
use std::io;

#[cfg(any(test, not(any(target_os = "linux", target_os = "macos"))))]
pub(crate) mod system_wide;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub(crate) use linux::Linux as Native;

// Exercise macOS policy and transactions with fake services on every host.
#[cfg(any(target_os = "macos", test))]
mod macos;
#[cfg(target_os = "macos")]
pub(crate) use macos::MacOS as Native;

#[cfg(any(windows, test))]
mod windows;
#[cfg(windows)]
pub(crate) use windows::Windows as Native;

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod unsupported;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub(crate) use unsupported::Unsupported as Native;

/// Private and administrative requests are consumed before public parsing.
/// A restricted invocation can only return a validated keyboard operation.
#[cfg_attr(
    not(target_os = "linux"),
    allow(dead_code, reason = "private commands depend on the selected platform")
)]
pub(crate) enum Entry<'a> {
    Public,
    Handled,
    Restricted(Operation<'a>),
}

pub(crate) trait Platform {
    type System: Backend + 'static;
    type Auth: Authorization + 'static;
    const HELP: &'static str = "";

    /// Wire up the backend without opening devices, prompting or starting a UI.
    /// Help and version commands must work without access to the native setting.
    fn application() -> Application<Self::System, Self::Auth>;

    fn entry(_args: &[String]) -> io::Result<Entry<'_>> {
        Ok(Entry::Public)
    }

    fn prepare_tray() -> io::Result<()> {
        Ok(())
    }

    /// Slint now has a context, but no panel has been shown.
    fn tray_created() -> io::Result<()> {
        Ok(())
    }
}

/// For native operations that can run locally without prompting or blocking the UI.
#[cfg_attr(
    any(target_os = "linux", windows),
    allow(dead_code, reason = "these platforms provide their own authorization")
)]
pub(crate) struct Direct;

impl Authorization for Direct {
    fn delegate(&mut self, _: Operation<'_>, _: Mode) -> io::Result<Dispatch> {
        Ok(Dispatch::Local)
    }
}

// FNV-1a keeps identifiers compact and stable across Rust releases. It is not
// authentication. Ambiguity must be checked against all connected devices.
#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn fingerprint(value: &str) -> String {
    let hash = value.bytes().fold(0xcbf29ce484222325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    });
    format!("{hash:016x}")
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn usable_serial(s: &str) -> bool {
    !matches!(
        s.to_ascii_lowercase().as_str(),
        "noserial" | "unknown" | "none"
    ) && s.chars().any(|c| !matches!(c, '0' | ':' | '-'))
}
