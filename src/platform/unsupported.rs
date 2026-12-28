//! Windows (Scancode Map) and macOS (IOKit) are reserved backend targets.
//! Keep unsupported builds explicit and side-effect free.
use crate::model::{Action, Authorization, Backend, Keyboard, Verification};
use std::io;

pub(crate) struct System;

fn unavailable() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!(
            "the {} keyboard backend is not implemented yet",
            std::env::consts::OS
        ),
    )
}

impl Backend for System {
    fn keyboards(&self) -> io::Result<Vec<Keyboard>> {
        Err(unavailable())
    }

    fn update(&self, _: &str, _: Action) -> io::Result<bool> {
        Err(unavailable())
    }
}

// The shared panel displays the backend error and never offers a switch.
#[derive(Default)]
pub(crate) struct Prompt {}

impl Authorization for Prompt {
    fn start(&mut self, _: &str, _: bool) -> io::Result<()> {
        Err(unavailable())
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
