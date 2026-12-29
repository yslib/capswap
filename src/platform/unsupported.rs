//! Exercise the native setting interface without touching the host system.
use super::system_wide::{State, SystemSetting, SystemWide};
use super::{Direct, Platform};
use crate::app::Application;
use crate::model::{ApplyResult, Mapping};
use std::io;

pub(crate) struct Unsupported;

impl Platform for Unsupported {
    type System = SystemWide<Self>;
    type Auth = Direct;
    const HELP: &'static str = "Keyboard remapping is not implemented on this platform.";

    fn application() -> Application<Self::System, Direct> {
        Application::new(SystemWide(Self), Direct)
    }
}

fn unavailable() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!(
            "the {} keyboard backend is not implemented yet",
            std::env::consts::OS
        ),
    )
}

impl SystemSetting for Unsupported {
    fn read(&self) -> io::Result<State> {
        Err(unavailable())
    }

    fn update(&self, _: impl FnOnce(Mapping) -> io::Result<bool>) -> io::Result<ApplyResult> {
        Err(unavailable())
    }
}
