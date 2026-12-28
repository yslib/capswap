//! The only place that selects a runtime platform. Other targets can expose
//! a single logical keyboard for a system-wide setting.
use crate::app::Application;
use crate::model::{Authorization, Backend, Operation};
use std::io;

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
    expect(dead_code, reason = "stub platforms have no special commands")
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

    fn application() -> Application<Self::System, Self::Auth>;

    fn entry(_args: &[String]) -> io::Result<Entry<'_>> {
        Ok(Entry::Public)
    }

    fn prepare_tray() -> io::Result<()> {
        Ok(())
    }
}
