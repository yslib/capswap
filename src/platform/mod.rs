//! Compile-time backend selection. Future ports can return one logical
//! keyboard for a machine-wide setting without changing either frontend.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub(crate) use linux::{Prompt, System, access, replay, wait_for_tray};

#[cfg(not(target_os = "linux"))]
mod unsupported;
#[cfg(not(target_os = "linux"))]
pub(crate) use unsupported::{Prompt, System};
