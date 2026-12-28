//! Windows and macOS share a side-effect-free placeholder until their
//! keyboard implementations are available.
use super::Platform;
use crate::app::Application;
use crate::model::{
    Action, ApplyResult, Authorization, Backend, Dispatch, Keyboard, Mode, Operation, Verification,
};
use std::io;

pub(crate) struct Unsupported;

impl Platform for Unsupported {
    type System = Self;
    type Auth = Self;

    fn application() -> Application<Self, Self> {
        Application::new(Self, Self)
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

impl Backend for Unsupported {
    fn keyboards(&self) -> io::Result<Vec<Keyboard>> {
        Err(unavailable())
    }

    fn update(&self, _: &str, _: Action) -> io::Result<ApplyResult> {
        Err(unavailable())
    }
}

impl Authorization for Unsupported {
    fn delegate(&mut self, _: Operation<'_>, _: Mode) -> io::Result<Dispatch> {
        Ok(Dispatch::Local)
    }

    fn verify(&mut self) -> io::Result<()> {
        Err(unavailable())
    }

    fn verification(&mut self) -> io::Result<Verification> {
        Ok(Verification::Local)
    }

    fn pending(&mut self) -> io::Result<bool> {
        Ok(false)
    }
}
