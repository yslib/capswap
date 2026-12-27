//! One restricted pkexec entry point for the CLI and tray. The access file
//! only hints when to request a live read. It never authorizes a request.
pub(crate) mod admin;

use super::{System, effective_uid, require_root};
use crate::cli::{self, Command};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process;

pub(crate) const ENTRY: &str = "__manage";
const ACCESS: &str = "/etc/capswap/access";
const PROGRAM: &str = "/usr/bin/capswap";

fn helper_path(hint: &str, uid: u32) -> Option<&Path> {
    let mut lines = hint.lines();
    if uid == 0 || lines.next()?.parse::<u32>().ok()? != uid {
        return None;
    }
    (lines.next()? == PROGRAM && lines.next().is_none()).then_some(Path::new(PROGRAM))
}

// An installed frontend and a checkout may coexist. Delegate to the
// administrator-installed executable only, never to a PATH lookup. Reject
// symlinks and writable ancestors, including when managing the local grant.
fn protected_dir(path: &Path) -> bool {
    path.ancestors().all(|part| {
        part.symlink_metadata()
            .is_ok_and(|meta| meta.uid() == 0 && meta.mode() & 0o022 == 0 && meta.is_dir())
    })
}

fn protected_file(path: &Path) -> bool {
    path.parent().is_some_and(protected_dir)
        && path
            .symlink_metadata()
            .is_ok_and(|meta| meta.uid() == 0 && meta.mode() & 0o022 == 0 && meta.is_file())
}

pub(super) fn installed() -> Option<PathBuf> {
    if !protected_file(Path::new(ACCESS)) {
        return None;
    }
    let hint = std::fs::read_to_string(ACCESS).ok()?;
    let program = helper_path(&hint, effective_uid())?;
    protected_file(program).then(|| program.to_owned())
}

pub(super) fn pkexec(installed: Option<&Path>) -> io::Result<process::Command> {
    let mut child = process::Command::new("/usr/bin/pkexec");
    match installed {
        Some(path) => child.arg(path),
        None => child.arg(std::env::current_exe()?),
    };
    child.arg(ENTRY);
    Ok(child)
}

fn needs_helper(command: &Command<'_>, root: bool, automatic: bool) -> bool {
    !root
        && match command {
            Command::List(_) => automatic,
            Command::Update(..) => true,
            _ => false,
        }
}

/// Inherit the CLI's terminal and output. Never retry a failed write. A
/// switch must be resolved inside the privileged settings lock exactly once.
pub(crate) fn delegate(command: &Command<'_>, args: &[String]) -> io::Result<bool> {
    let helper = installed();
    if !needs_helper(command, effective_uid() == 0, helper.is_some()) {
        return Ok(false);
    }
    let status = pkexec(helper.as_deref())?
        .args(args)
        .status()
        .map(|status| status.code());
    outcome(command, status)
}

fn outcome(command: &Command<'_>, status: io::Result<Option<i32>>) -> io::Result<bool> {
    match status {
        Ok(Some(0)) => Ok(true),
        // An inactive or remote login can match the hint. If pkexec never
        // ran the helper, retain the local inventory with unverified states.
        Err(_) | Ok(Some(126 | 127)) if matches!(command, Command::List(_)) => {
            eprintln!("capswap: privileged read unavailable, showing local results");
            Ok(false)
        }
        Err(e) => Err(io::Error::other(format!(
            "could not start pkexec ({e}), try sudo capswap"
        ))),
        Ok(Some(126)) => Err(io::Error::other("authorization cancelled")),
        Ok(Some(127)) => Err(io::Error::other(
            "authorization failed, check polkit or use sudo",
        )),
        _ => Err(io::Error::other("keyboard operation failed")),
    }
}

// pkexec matches only the executable and argv[1]. Treat every subsequent
// argument as untrusted, including invocations that bypass the public CLI.
fn restricted(args: &[String]) -> io::Result<Command<'_>> {
    let command = cli::parse(args)?;
    let id = match &command {
        Command::List(id) => id.unwrap_or_default(),
        Command::Update(_, id) => *id,
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid helper operation",
            ));
        }
    };
    if !id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'-'))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid keyboard ID",
        ));
    }
    Ok(command)
}

pub(crate) fn run(args: &[String]) -> io::Result<()> {
    require_root()?;
    #[cfg(feature = "tray")]
    if let [cmd] = args
        && cmd == "watch"
    {
        return super::watch::watch();
    }
    cli::execute(&System, restricted(args)?, &mut io::stdout().lock())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Action;

    #[test]
    fn access_hint_is_specific_to_the_installed_copy_and_account() {
        let installed = Path::new("/usr/bin/capswap");
        let hint = "1000\n/usr/bin/capswap\n";
        assert_eq!(helper_path(hint, 1000), Some(installed));
        assert!(helper_path(hint, 1001).is_none());
        for invalid in [
            "1000\n",
            "1000\nbin/capswap",
            "1000\n/opt/../bin/capswap",
            "1000\n/bin/sh",
            "1000\n/usr/local/bin/capswap",
            "1000\n/tmp/bin/capswap",
            "1000\n/usr/bin/capswap\nextra",
        ] {
            assert!(helper_path(invalid, 1000).is_none());
        }
        let launch = pkexec(helper_path(hint, 1000)).unwrap();
        assert!(
            launch
                .get_args()
                .eq([installed.as_os_str(), std::ffi::OsStr::new(ENTRY)])
        );
    }

    #[test]
    fn only_opted_in_reads_and_non_root_changes_delegate() {
        let read = Command::List(None);
        let write = Command::Update(Action::Switch, "internal");
        for auto in [false, true] {
            assert!(needs_helper(&write, false, auto));
            assert_eq!(needs_helper(&read, false, auto), auto);
            for cmd in [&write, &read, &Command::Tray, &Command::Help] {
                assert!(!needs_helper(cmd, true, auto));
            }
            assert!(!needs_helper(&Command::Tray, false, auto));
        }
    }

    #[test]
    fn denied_reads_keep_the_local_inventory_but_writes_never_retry() {
        for command in [
            Command::List(None),
            Command::Update(Action::Switch, "internal"),
        ] {
            assert!(outcome(&command, Ok(Some(0))).unwrap());
            assert!(outcome(&command, Ok(Some(1))).is_err());
            for failure in [
                Ok(Some(126)),
                Ok(Some(127)),
                Err(io::ErrorKind::NotFound.into()),
            ] {
                let result = outcome(&command, failure);
                if matches!(command, Command::List(_)) {
                    assert!(!result.unwrap());
                } else {
                    assert!(result.is_err());
                }
            }
        }
    }

    #[test]
    fn helper_invocation_matches_the_policy() {
        let command = pkexec(None).unwrap();
        assert_eq!(command.get_program(), "/usr/bin/pkexec");
        let executable = std::env::current_exe().unwrap();
        assert!(
            command
                .get_args()
                .eq([executable.as_os_str(), std::ffi::OsStr::new("__manage")])
        );
    }

    #[test]
    fn private_dispatch_has_no_general_command_fallback() {
        let accepted = |args: &[&str]| {
            restricted(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>()).is_ok()
        };
        for args in [
            &["list"][..],
            &["status", "internal"],
            &["on", "usb:a:1"],
            &["off", "i8042:serio0"],
            &["switch"],
        ] {
            assert!(accepted(args));
        }
        for args in [
            &[][..],
            &["tray"],
            &["help"],
            &["--version"],
            &["__apply", "event0"],
            &["access", "grant", "alice"],
            &["access", "revoke", "alice"],
            &[ENTRY, "on"],
            &["watch", "arg"],
            &["on", "/dev/input/event0"],
            &["switch", "--help"],
            &["off", "a", "b"],
            &["status", "a\nb"],
        ] {
            assert!(!accepted(args));
        }
    }
}
