//! Only the short-lived writer needs the right to set the machine value.
use super::{describe, elevate, helper_action, helper_code, registry, scancode};
use crate::app::Application;
use crate::model::{
    Action, ApplyResult, Authorization, Backend, Dispatch, Mapping, Mode, Operation, Target,
};
use crate::platform::system_wide::{State, SystemSetting, SystemWide, validate_target};
use crate::platform::{Entry, Platform};
use std::io;
use std::thread::{self, JoinHandle};
use windows_sys::Win32::System::Console::{FreeConsole, GetConsoleProcessList};

pub(crate) struct Windows;

impl Platform for Windows {
    type System = SystemWide<Self>;
    type Auth = Prompt;
    const HELP: &'static str = "\
Windows stores one Scancode Map for all users and keyboards.
SAVED is the setting for the next restart. LIVE is unavailable.
Switch toggles the saved setting. Writes may prompt for administrator access.
Restart Windows to apply changes. Capswap never restarts the computer.";

    fn application() -> Application<Self::System, Prompt> {
        Application::new(SystemWide(Self), Prompt::default())
    }

    fn entry(args: &[String]) -> io::Result<Entry<'_>> {
        let Some(action) = helper_action(args)? else {
            return Ok(Entry::Public);
        };
        // No delegation from the helper. Windows checks registry permissions
        // again and the transaction re-reads the map after UAC completes.
        let result = SystemWide(Self).update(Target::Only, action)?;
        std::process::exit(helper_code(result))
    }

    fn tray_created() -> io::Result<()> {
        // Double-clicking the console executable gives the tray its own empty
        // console. Detach only that one, keeping shell diagnostics available.
        let mut pid = 0;
        // SAFETY: pid has room for one process ID. The return value is the
        // full count even when other processes share this console.
        if unsafe { GetConsoleProcessList(&mut pid, 1) } == 1 && pid == std::process::id() {
            // SAFETY: FreeConsole only detaches the calling process.
            unsafe { FreeConsole() };
        }
        Ok(())
    }
}

impl SystemSetting for Windows {
    fn read(&self) -> io::Result<State> {
        describe(registry::read()?.as_deref())
    }

    fn update(&self, resolve: impl FnOnce(Mapping) -> io::Result<bool>) -> io::Result<ApplyResult> {
        scancode::update(registry::begin()?, resolve)
    }
}

#[derive(Default)]
pub(crate) struct Prompt {
    pending: Option<JoinHandle<io::Result<ApplyResult>>>,
}

fn saved() -> io::Result<bool> {
    Windows
        .read()?
        .configured
        .ok_or_else(|| io::Error::other("refusing to overwrite a custom Windows Scancode Map"))
}

fn elevated(action: Action) -> io::Result<ApplyResult> {
    let result = elevate::run(action)?;
    let expected = match result {
        ApplyResult::RestartRequired(on) | ApplyResult::AlreadySaved(on) => on,
        ApplyResult::Applied(_) => unreachable!("Scancode Map cannot apply immediately"),
    };
    if saved()? != expected {
        return Err(io::Error::other("Scancode Map changed after the update"));
    }
    Ok(result)
}

impl Authorization for Prompt {
    fn delegate(&mut self, op: Operation<'_>, mode: Mode) -> io::Result<Dispatch> {
        let Operation::Update(action, target) = op else {
            return Ok(Dispatch::Local);
        };
        validate_target(target)?;
        if self.pending.is_some() {
            return Err(io::Error::other("another change is pending"));
        }
        // Reject invalid maps and avoid prompting for idempotent explicit sets.
        // Switch is always resolved by the writer under the registry transaction.
        let current = saved()?;
        if action == Action::Set(current) {
            return Ok(Dispatch::Updated(ApplyResult::AlreadySaved(current)));
        }
        if registry::can_write()? {
            return Ok(Dispatch::Local);
        }
        match mode {
            Mode::Blocking => elevated(action).map(Dispatch::Updated),
            Mode::Background => {
                self.pending = Some(thread::Builder::new().spawn(move || elevated(action))?);
                Ok(Dispatch::Delegated)
            }
        }
    }

    fn pending(&mut self) -> io::Result<bool> {
        let Some(worker) = self.pending.take() else {
            return Ok(false);
        };
        if !worker.is_finished() {
            self.pending = Some(worker);
            return Ok(true);
        }
        worker
            .join()
            .map_err(|_| io::Error::other("Windows update worker stopped"))??;
        Ok(false)
    }
}
