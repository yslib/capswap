//! Windows edits one native map for the next boot. Nothing here intercepts
//! keyboard events or assumes that a stored map is already in effect.
#[cfg(windows)]
mod elevate;
#[cfg(windows)]
mod native;
#[cfg(windows)]
mod registry;
mod scancode;
#[cfg(test)]
mod tests;

#[cfg(windows)]
pub(crate) use native::Windows;

use super::system_wide::State;
use crate::model::{Action, ApplyResult, Mapping, WriteAccess};
use std::io;

fn describe(value: Option<&[u8]>) -> io::Result<State> {
    let configured = scancode::mapping(value)?.swapped();
    Ok(State {
        configured,
        mapping: Mapping::Unknown("All users · Live mapping unavailable".into()),
        access: if configured.is_some() {
            WriteAccess::OnRestart
        } else {
            WriteAccess::ReadOnly("Custom Caps Lock or Left Ctrl mapping".into())
        },
        // A registry read cannot establish whether a restart has occurred.
        restart_required: false,
    })
}

const HELPER: &str = "__windows-update";

fn helper_action(args: &[String]) -> io::Result<Option<Action>> {
    if args.first().is_none_or(|arg| arg != HELPER) {
        return Ok(None);
    }
    match &args[1..] {
        [verb] if let Some(action) = Action::parse(verb) => Ok(Some(action)),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid arguments for Windows update",
        )),
    }
}

// The elevated child has a separate console. Reserve private exit codes so
// the caller can distinguish the writer's result from a later registry edit.
const SAVED_OFF: u32 = 20;
const SAVED_ON: u32 = 21;
const UNCHANGED_OFF: u32 = 22;
const UNCHANGED_ON: u32 = 23;

fn helper_code(result: ApplyResult) -> i32 {
    match result {
        ApplyResult::RestartRequired(false) => SAVED_OFF as i32,
        ApplyResult::RestartRequired(true) => SAVED_ON as i32,
        ApplyResult::AlreadySaved(false) => UNCHANGED_OFF as i32,
        ApplyResult::AlreadySaved(true) => UNCHANGED_ON as i32,
        ApplyResult::Applied(_) => unreachable!("Scancode Map cannot apply immediately"),
    }
}

fn helper_result(code: u32) -> io::Result<ApplyResult> {
    match code {
        SAVED_OFF | SAVED_ON => Ok(ApplyResult::RestartRequired(code == SAVED_ON)),
        UNCHANGED_OFF | UNCHANGED_ON => Ok(ApplyResult::AlreadySaved(code == UNCHANGED_ON)),
        _ => Err(io::Error::other(format!(
            "elevated update failed (exit {code}), retry in an administrator PowerShell for details"
        ))),
    }
}
