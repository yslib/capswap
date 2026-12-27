//! Windows (Scancode Map) and macOS (IOKit) are reserved backend targets.
//! Keep unsupported builds explicit and side-effect free.
use crate::model::{Action, Backend, Keyboard};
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
