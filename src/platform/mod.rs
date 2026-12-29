//! The only place that selects a runtime platform. Other targets can expose
//! a single logical keyboard for a system-wide setting.
use crate::app::Application;
use crate::model::{Authorization, Backend, Dispatch, Mode, Operation};
use std::io;

#[cfg(any(test, not(target_os = "linux")))]
pub(crate) mod system_wide;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub(crate) use linux::Linux as Native;

#[cfg(not(target_os = "linux"))]
mod unsupported;
#[cfg(not(target_os = "linux"))]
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
    target_os = "linux",
    allow(dead_code, reason = "Linux delegates to polkit")
)]
pub(crate) struct Direct;

impl Authorization for Direct {
    fn delegate(&mut self, _: Operation<'_>, _: Mode) -> io::Result<Dispatch> {
        Ok(Dispatch::Local)
    }
}
