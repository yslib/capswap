//! Re-exec the restricted helper with a specific target and desired state. Only
//! this short-lived invocation is elevated. The privileged side re-resolves ID.
use super::{access, effective_uid, watch::Watch};
use crate::model::{Authorization, Dispatch, Mode, Operation, Verification};
use std::io;
use std::process::{Child, Stdio};

#[derive(Default)]
pub(crate) struct Prompt {
    pending: Option<Child>,
    watch: Option<Watch>,
    attempted_auto_read: bool,
}

#[cfg(test)]
impl Prompt {
    pub(crate) fn with_live_snapshot(rows: &str) -> Self {
        Self {
            pending: None,
            watch: Some(Watch::with_snapshot(rows)),
            attempted_auto_read: true,
        }
    }
}

impl Authorization for Prompt {
    fn panel_opened(&mut self) {
        if self.watch.is_none() {
            self.attempted_auto_read = false;
        }
    }

    fn delegate(&mut self, operation: Operation<'_>, mode: Mode) -> io::Result<Dispatch> {
        if self.pending.is_some() {
            return Err(io::Error::other("another change is pending"));
        }
        let Some(mut command) = access::command(
            operation,
            mode,
            effective_uid() == 0,
            access::installed().as_deref(),
        )?
        else {
            return Ok(Dispatch::Local);
        };
        match mode {
            // Synchronous requests inherit the terminal and the helper's output.
            Mode::Blocking => access::outcome(operation, command.status().map(|s| s.code())),
            Mode::Background => {
                let child = command
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped())
                    .spawn()
                    .map_err(|e| io::Error::other(format!("could not start pkexec: {e}")))?;
                self.pending = Some(child);
                Ok(Dispatch::Delegated)
            }
        }
    }

    fn verify(&mut self) -> io::Result<()> {
        if self.watch.is_none() {
            self.watch = Some(Watch::start(access::installed().as_deref())?);
        }
        Ok(())
    }

    fn verification(&mut self) -> io::Result<Verification> {
        // A denied or disconnected watcher must not start a prompt loop.
        if !self.attempted_auto_read {
            self.attempted_auto_read = true;
            if let Some(helper) = access::installed() {
                self.watch = Some(Watch::start(Some(&helper))?);
            }
        }
        let Some(watch) = &mut self.watch else {
            return Ok(Verification::Local { can_verify: true });
        };
        match watch.poll() {
            Ok(Some(devices)) => Ok(Verification::Live(devices)),
            Ok(None) => Ok(Verification::Waiting),
            Err(error) => {
                self.watch = None;
                Err(error)
            }
        }
    }

    fn pending(&mut self) -> io::Result<bool> {
        let Some(mut child) = self.pending.take() else {
            return Ok(false);
        };
        if child.try_wait()?.is_none() {
            self.pending = Some(child);
            return Ok(true);
        }
        if let Some(watch) = &mut self.watch {
            watch.invalidate()?;
        }
        let output = child.wait_with_output()?;
        if !output.status.success() {
            let message = String::from_utf8_lossy(&output.stderr);
            let error = match output.status.code() {
                Some(126) => "Authorization cancelled",
                Some(127) => "Authorization failed",
                _ => message
                    .lines()
                    .last()
                    .unwrap_or("Could not update keyboard"),
            };
            return Err(io::Error::other(error.to_owned()));
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reopening_rearms_a_failed_auto_read_without_replacing_a_live_watcher() {
        let mut prompt = Prompt {
            attempted_auto_read: true,
            ..Prompt::default()
        };
        assert!(matches!(
            prompt.verification().unwrap(),
            Verification::Local { can_verify: true }
        ));
        prompt.panel_opened();
        assert!(!prompt.attempted_auto_read);

        let mut running = Prompt::with_live_snapshot("i8042:serio0 off false false AT keyboard");
        running.panel_opened();
        assert!(running.attempted_auto_read);
        assert!(matches!(
            running.verification().unwrap(),
            Verification::Live(_)
        ));
    }
}
