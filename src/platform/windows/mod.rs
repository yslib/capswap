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

use super::system_wide::{ID, State};
use crate::model::{Action, ApplyResult, Mapping, Operation, Target, WriteAccess};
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

// Dropping an uncommitted edit discards its writes.
trait Edit {
    fn read(&self) -> io::Result<Option<Vec<u8>>>;
    fn replace(&mut self, value: Option<&[u8]>) -> io::Result<()>;
    fn commit(self) -> io::Result<()>;
}

fn update(
    mut edit: impl Edit,
    resolve: impl FnOnce(Mapping) -> io::Result<bool>,
) -> io::Result<ApplyResult> {
    let old = edit.read()?;
    let enabled = resolve(scancode::mapping(old.as_deref())?)?;
    let next = scancode::changed(old.as_deref(), enabled)?;
    if old == next {
        return Ok(ApplyResult::AlreadySaved(enabled));
    }
    edit.replace(next.as_deref())?;
    if edit.read()? != next {
        return Err(io::Error::other("Scancode Map failed verification"));
    }
    edit.commit()?;
    Ok(ApplyResult::RestartRequired(enabled))
}

// Only requests that the system-wide adapter would accept may prompt for UAC.
fn update_action(op: Operation<'_>) -> Option<Action> {
    match op {
        Operation::Update(action, Target::Only | Target::All | Target::Id(ID)) => Some(action),
        _ => None,
    }
}

fn helper_action(args: &[String]) -> io::Result<Option<Action>> {
    if args.first().is_none_or(|arg| arg != "__windows-update") {
        return Ok(None);
    }
    match &args[1..] {
        [arg] if arg == "on" => Ok(Some(Action::Set(true))),
        [arg] if arg == "off" => Ok(Some(Action::Set(false))),
        [arg] if arg == "switch" => Ok(Some(Action::Switch)),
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
