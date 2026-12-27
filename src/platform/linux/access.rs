//! One restricted pkexec entry point for the CLI and tray. The access file
//! only hints when to request a live read. It never authorizes a request.
use super::{System, effective_uid, require_root};
use crate::cli::{self, Command};
use std::io;
use std::path::Path;
use std::process;

pub(crate) const ENTRY: &str = "__manage";
const ACCESS: &str = "/etc/capswap/access";

fn matches_install(hint: &str, uid: u32, executable: &Path) -> bool {
    let mut lines = hint.lines();
    uid != 0
        && lines.next().and_then(|s| s.parse().ok()) == Some(uid)
        && lines.next().map(Path::new) == Some(executable)
        && lines.next().is_none()
}

pub(super) fn automatic_reads() -> bool {
    let (Ok(hint), Ok(executable)) = (std::fs::read_to_string(ACCESS), std::env::current_exe())
    else {
        return false;
    };
    matches_install(&hint, effective_uid(), &executable)
}

pub(super) fn pkexec() -> io::Result<process::Command> {
    let mut child = process::Command::new("/usr/bin/pkexec");
    child.arg(std::env::current_exe()?).arg(ENTRY);
    Ok(child)
}

fn needs_helper(command: &Command<'_>, root: bool, automatic: impl FnOnce() -> bool) -> bool {
    !root
        && match command {
            Command::List(_) => automatic(),
            Command::Update(..) => true,
            _ => false,
        }
}

/// Inherit the CLI's terminal and output. Never retry a failed write. A
/// switch must be resolved inside the privileged settings lock exactly once.
pub(crate) fn delegate(command: &Command<'_>, args: &[String]) -> io::Result<bool> {
    if !needs_helper(command, effective_uid() == 0, automatic_reads) {
        return Ok(false);
    }
    let status = pkexec()?.args(args).status().map(|status| status.code());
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
        let installed = Path::new("/usr/local/bin/capswap");
        let hint = "1000\n/usr/local/bin/capswap\n";
        assert!(matches_install(hint, 1000, installed));
        assert!(!matches_install(hint, 1001, installed));
        assert!(!matches_install(hint, 1000, Path::new("/tmp/capswap")));
        assert!(!matches_install("1000\n", 1000, installed));
        assert!(!matches_install(&format!("{hint}extra"), 1000, installed));
    }

    #[test]
    fn only_opted_in_reads_and_non_root_changes_delegate() {
        let read = Command::List(None);
        let write = Command::Update(Action::Switch, "internal");
        for auto in [false, true] {
            assert!(needs_helper(&write, false, || auto));
            assert_eq!(needs_helper(&read, false, || auto), auto);
            for cmd in [&write, &read, &Command::Tray, &Command::Help] {
                assert!(!needs_helper(cmd, true, || auto));
            }
            assert!(!needs_helper(&Command::Tray, false, || auto));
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
        let command = pkexec().unwrap();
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
