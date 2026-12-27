//! Compile-time backend selection. Future ports can return one logical
//! keyboard for a machine-wide setting without changing either frontend.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(all(feature = "tray", target_os = "linux"))]
pub(crate) use linux::{Prompt, watch};
#[cfg(target_os = "linux")]
pub(crate) use linux::{System, replay};

#[cfg(not(target_os = "linux"))]
mod unsupported;
#[cfg(not(target_os = "linux"))]
pub(crate) use unsupported::System;
