//! One restricted pkexec entry point for the CLI and tray. The access file
//! only hints when to request a live read. It never authorizes a request.
pub(super) mod admin;

use super::{effective_uid, files::protected_file, require_root};
use crate::model::{Action, Dispatch, Mode, Operation, Target};
use crate::platform::Entry;
use std::io;
use std::path::{Path, PathBuf};
use std::process;

pub(super) const ENTRY: &str = "__manage";
const ACCESS: &str = "/etc/capswap/access";
const PROGRAM: &str = "/usr/bin/capswap";

fn helper_path(hint: &str, uid: u32) -> Option<&Path> {
    let mut lines = hint.lines();
    if uid == 0 || lines.next()?.parse::<u32>().ok()? != uid {
        return None;
    }
    (lines.next()? == PROGRAM && lines.next().is_none()).then_some(Path::new(PROGRAM))
}

// Never resolve an installed privileged helper via PATH.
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

// Keep the installed helper's wire format stable. Only keyboard operations can
// be represented here, and no other arguments from the caller are forwarded.
fn helper_args(operation: Operation<'_>) -> (&'static str, Option<&str>) {
    let (action, target) = match operation {
        Operation::List(None) => return ("list", None),
        Operation::List(Some(id)) => return ("status", Some(id)),
        Operation::Update(action, target) => (action, target),
    };
    let verb = match action {
        Action::Set(true) => "on",
        Action::Set(false) => "off",
        Action::Switch => "switch",
    };
    let selector = match target {
        Target::Only => None,
        Target::Id(id) => Some(id),
        Target::All => Some("--all"),
    };
    (verb, selector)
}

fn validate_selector(operation: Operation<'_>) -> io::Result<()> {
    let id = match operation {
        Operation::List(None) | Operation::Update(_, Target::Only | Target::All) => return Ok(()),
        Operation::List(Some(id)) | Operation::Update(_, Target::Id(id)) => id,
    };
    if id.is_empty()
        || id.starts_with('-')
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'-'))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid keyboard ID",
        ));
    }
    Ok(())
}

pub(super) fn command(
    operation: Operation<'_>,
    mode: Mode,
    root: bool,
    helper: Option<&Path>,
) -> io::Result<Option<process::Command>> {
    match (mode, operation) {
        (Mode::Blocking, _) if root => return Ok(None),
        (Mode::Blocking, Operation::List(_)) if helper.is_none() => return Ok(None),
        (Mode::Blocking, _) => {}
        (Mode::Background, Operation::Update(Action::Set(_), Target::Id(_) | Target::All)) => {}
        (Mode::Background, _) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected an explicit keyboard state and ID",
            ));
        }
    }
    validate_selector(operation)?;
    let (verb, selector) = helper_args(operation);
    let mut child = pkexec(helper)?;
    child.arg(verb).args(selector);
    Ok(Some(child))
}

/// Never retry a failed write. Resolve a switch under the settings lock once.
pub(super) fn outcome(
    operation: Operation<'_>,
    status: io::Result<Option<i32>>,
) -> io::Result<Dispatch> {
    match status {
        Ok(Some(0)) => Ok(Dispatch::Delegated),
        // An inactive or remote login can match the hint. If pkexec never
        // ran the helper, retain the local inventory with unverified states.
        Err(_) | Ok(Some(126 | 127)) if matches!(operation, Operation::List(_)) => {
            eprintln!("capswap: privileged read unavailable, showing local results");
            Ok(Dispatch::Local)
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
fn restricted(args: &[String]) -> io::Result<Operation<'_>> {
    let operation = Operation::parse(args)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid helper operation"))?;
    validate_selector(operation)?;
    Ok(operation)
}

pub(super) fn run(args: &[String]) -> io::Result<Entry<'_>> {
    require_root()?;
    if let [cmd] = args
        && cmd == "watch"
    {
        super::watch::watch()?;
        return Ok(Entry::Handled);
    }
    Ok(Entry::Restricted(restricted(args)?))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let read = Operation::List(None);
        let write = Operation::Update(Action::Switch, Target::Id("internal"));
        for helper in [None, Some(Path::new(PROGRAM))] {
            let delegates = |op, root| command(op, Mode::Blocking, root, helper).unwrap().is_some();
            assert!(delegates(write, false));
            assert_eq!(delegates(read, false), helper.is_some());
            assert!(!delegates(read, true));
            assert!(!delegates(write, true));
        }
    }

    #[test]
    fn typed_requests_round_trip_through_the_installed_helper_protocol() {
        for (op, args) in [
            (Operation::List(None), &["list"][..]),
            (Operation::List(Some("internal")), &["status", "internal"]),
            (Operation::Update(Action::Switch, Target::Only), &["switch"]),
            (Operation::Update(Action::Set(true), Target::Only), &["on"]),
            (
                Operation::Update(Action::Set(true), Target::All),
                &["on", "--all"],
            ),
            (
                Operation::Update(Action::Set(false), Target::All),
                &["off", "--all"],
            ),
            (
                Operation::Update(Action::Switch, Target::All),
                &["switch", "--all"],
            ),
            (
                Operation::Update(Action::Switch, Target::Id("usb:a:1")),
                &["switch", "usb:a:1"],
            ),
            (
                Operation::Update(Action::Set(true), Target::Id("usb:a:1")),
                &["on", "usb:a:1"],
            ),
            (
                Operation::Update(Action::Set(false), Target::Id("i8042:serio0")),
                &["off", "i8042:serio0"],
            ),
        ] {
            for mode in [Mode::Blocking, Mode::Background] {
                let launch = command(op, mode, false, Some(Path::new(PROGRAM)));
                if matches!(mode, Mode::Background)
                    && !matches!(
                        op,
                        Operation::Update(Action::Set(_), Target::Id(_) | Target::All)
                    )
                {
                    assert!(launch.is_err());
                    continue;
                }
                let cmd = launch.unwrap().unwrap();
                let tail = cmd
                    .get_args()
                    .skip(2)
                    .map(|v| v.to_str().unwrap().to_owned())
                    .collect::<Vec<_>>();
                assert_eq!(tail, args);
                assert_eq!(restricted(&tail).unwrap(), op);
            }
        }
    }

    #[test]
    fn an_explicit_id_cannot_become_an_omitted_or_collective_selector() {
        for id in ["", "--all"] {
            for operation in [
                Operation::List(Some(id)),
                Operation::Update(Action::Set(true), Target::Id(id)),
            ] {
                for mode in [Mode::Blocking, Mode::Background] {
                    assert!(command(operation, mode, false, Some(Path::new(PROGRAM))).is_err());
                }
            }
        }
    }

    #[test]
    fn denied_reads_keep_the_local_inventory_but_writes_never_retry() {
        for op in [
            Operation::List(None),
            Operation::Update(Action::Switch, Target::Id("internal")),
        ] {
            assert_eq!(outcome(op, Ok(Some(0))).unwrap(), Dispatch::Delegated);
            assert!(outcome(op, Ok(Some(1))).is_err());
            for failure in [
                Ok(Some(126)),
                Ok(Some(127)),
                Err(io::ErrorKind::NotFound.into()),
            ] {
                let result = outcome(op, failure);
                if matches!(op, Operation::List(_)) {
                    assert_eq!(result.unwrap(), Dispatch::Local);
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
            &["on", "--all", "internal"],
            &["status", "--all"],
            &["status", ""],
            &["off", ""],
            &["on", "--all=true"],
            &["off", "a", "b"],
            &["status", "a\nb"],
        ] {
            assert!(!accepted(args));
        }
    }
}
