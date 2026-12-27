//! Re-exec the restricted helper with a specific target and desired state. Only
//! this short-lived invocation is elevated. The privileged side re-resolves ID.
use super::{access, watch::Watch};
use crate::model::{Authorization, Verification};
use std::io;
use std::process::{Child, Stdio};

#[derive(Default)]
pub(crate) struct Prompt {
    pending: Option<Child>,
    watch: Option<Watch>,
    attempted_auto_read: bool,
}

impl Authorization for Prompt {
    fn start(&mut self, id: &str, enabled: bool) -> io::Result<()> {
        if self.pending.is_some() {
            return Err(io::Error::other("another change is pending"));
        }
        let child = access::pkexec(access::installed().as_deref())?
            .args([if enabled { "on" } else { "off" }, id])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| io::Error::other(format!("could not start pkexec: {e}")))?;
        self.pending = Some(child);
        Ok(())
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
            return Ok(Verification::Local);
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
