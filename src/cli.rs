//! Public command syntax and plain-text output. The application runs operations.
use crate::app::Response;
use crate::model::{ApplyResult, Keyboard, LinkingCapability, Mapping, Operation, WriteAccess};
use std::io::{self, Write};

const HELP: &str = "\
capswap — swap Caps Lock and Left Ctrl

  capswap [tray]              Open the tray
  capswap list                List IDs, configured state and live keymaps
  capswap status [ID]         Show one entry (or all when ID is omitted)
  capswap on|off|switch [ID]  Set or toggle the mapping
  capswap on|off|switch --all Apply once to all keyboards";

const PER_KEYBOARD: &str = "\
For on, off and switch, omitting ID requires exactly one connected keyboard.
--all affects currently connected keyboards. To use switch --all, every
keyboard must have the same live state. Otherwise use on --all or off --all.";

const SYSTEM_WIDE: &str = "\
One system-wide setting applies to every keyboard. Omit the ID, use the
ID shown by 'capswap list', or pass --all to change that same setting.";

pub(crate) fn help(
    capability: LinkingCapability,
    platform_help: &str,
    out: &mut impl Write,
) -> io::Result<()> {
    let scope = match capability {
        LinkingCapability::LinkedOnly => SYSTEM_WIDE,
        LinkingCapability::IndependentOnly | LinkingCapability::Switchable => PER_KEYBOARD,
    };
    writeln!(out, "{HELP}\n\n{scope}")?;
    if !platform_help.is_empty() {
        writeln!(out, "\n{platform_help}")?;
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Command<'a> {
    Help,
    Version,
    Tray,
    Operation(Operation<'a>),
}

pub(crate) fn parse(args: &[String]) -> io::Result<Command<'_>> {
    match args {
        [] => Ok(Command::Tray),
        [cmd] if cmd == "tray" => Ok(Command::Tray),
        [cmd] if matches!(cmd.as_str(), "-h" | "--help" | "help") => Ok(Command::Help),
        [cmd] if matches!(cmd.as_str(), "-V" | "--version") => Ok(Command::Version),
        _ => Operation::parse(args)
            .map(Command::Operation)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "invalid arguments, run 'capswap --help'",
                )
            }),
    }
}

fn state(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

fn print_row(out: &mut impl Write, keyboard: &Keyboard) -> io::Result<()> {
    if let Mapping::Unknown(reason) = &keyboard.mapping
        && keyboard.access != WriteAccess::OnRestart
    {
        eprintln!("capswap: {} · {reason}", keyboard.id);
    }
    write!(
        out,
        "{}\t{}\t{}\t{}",
        keyboard.id,
        keyboard.configured.map(state).unwrap_or("unknown"),
        keyboard.mapping.label(),
        keyboard.name,
    )?;
    if keyboard.ambiguous {
        write!(out, " (ambiguous ID)")?;
    }
    if let WriteAccess::ReadOnly(reason) = &keyboard.access {
        write!(
            out,
            " (read-only · {})",
            reason.replace(char::is_control, " ")
        )?;
    }
    if keyboard.restart_required {
        write!(out, " (restart required)")?;
    } else if keyboard.access == WriteAccess::OnRestart {
        write!(out, " (saved setting applies after restart)")?;
    }
    writeln!(out)
}

pub(crate) fn print(response: Response, out: &mut impl Write) -> io::Result<()> {
    match response {
        Response::Delegated => Ok(()),
        Response::Listed(devices) => {
            writeln!(out, "ID\tSAVED\tLIVE\tKEYBOARD")?;
            for keyboard in &devices {
                print_row(out, keyboard)?;
            }
            Ok(())
        }
        Response::Updated(ApplyResult::Applied(on)) => writeln!(out, "{}", state(on)),
        Response::Updated(ApplyResult::AlreadySaved(on)) => {
            writeln!(out, "{} (already saved)", state(on))
        }
        Response::Updated(ApplyResult::RestartRequired(on)) => {
            writeln!(out, "{} (restart required)", state(on))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Action, Target};

    #[test]
    fn parse_only_known_commands_and_arity() {
        let parse_args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(parse(&[]).unwrap(), Command::Tray);
        assert_eq!(parse(&parse_args(&["tray"])).unwrap(), Command::Tray);
        assert_eq!(
            parse(&parse_args(&["switch", "kbd"])).unwrap(),
            Command::Operation(Operation::Update(Action::Switch, Target::Id("kbd")))
        );
        assert_eq!(
            parse(&parse_args(&["off"])).unwrap(),
            Command::Operation(Operation::Update(Action::Set(false), Target::Only))
        );
        assert_eq!(
            parse(&parse_args(&["on", "--all"])).unwrap(),
            Command::Operation(Operation::Update(Action::Set(true), Target::All))
        );
        for invalid in [
            &["off", ""][..],
            &["list", "x"],
            &["status", "--all"],
            &["on", "--all", "internal"],
            &["on", "x", "y"],
            &["tray", "x"],
            &["help", "x"],
            &["--version", "x"],
        ] {
            assert!(parse(&parse_args(invalid)).is_err());
        }
    }

    #[test]
    fn help_only_appends_available_platform_commands() {
        let mut out = Vec::new();
        help(LinkingCapability::LinkedOnly, "", &mut out).unwrap();
        assert_eq!(out, format!("{HELP}\n\n{SYSTEM_WIDE}\n").as_bytes());
        out.clear();
        help(LinkingCapability::Switchable, "Platform commands", &mut out).unwrap();
        assert_eq!(
            out,
            format!("{HELP}\n\n{PER_KEYBOARD}\n\nPlatform commands\n").as_bytes()
        );
    }

    #[test]
    fn restart_required_does_not_change_the_live_column() {
        let device = Keyboard {
            id: "global".into(),
            instance: "global".into(),
            name: "All keyboards".into(),
            mapping: Mapping::Normal,
            configured: Some(true),
            ambiguous: false,
            access: WriteAccess::Writable,
            restart_required: true,
        };
        let mut out = Vec::new();
        print(Response::Listed(vec![device]), &mut out).unwrap();
        assert_eq!(
            out,
            b"ID\tSAVED\tLIVE\tKEYBOARD\nglobal\ton\toff\tAll keyboards (restart required)\n"
        );
    }

    #[test]
    fn next_boot_settings_show_only_the_saved_value() {
        let device = Keyboard {
            id: "system".into(),
            instance: "system".into(),
            name: "All keyboards".into(),
            mapping: Mapping::Unknown("no live read".into()),
            configured: Some(false),
            ambiguous: false,
            access: WriteAccess::OnRestart,
            restart_required: false,
        };
        let mut out = Vec::new();
        print_row(&mut out, &device).unwrap();
        assert_eq!(
            out,
            b"system\toff\tunknown\tAll keyboards (saved setting applies after restart)\n"
        );
    }

    #[test]
    fn read_only_reason_preserves_live_and_the_four_column_format() {
        let mut keyboard = Keyboard {
            id: "hid:1".into(),
            instance: "1".into(),
            name: "HHKB".into(),
            mapping: Mapping::Swapped,
            configured: Some(false),
            access: WriteAccess::ReadOnly("shared\tpreference\nkey".into()),
            ambiguous: false,
            restart_required: false,
        };
        let mut out = Vec::new();
        print_row(&mut out, &keyboard).unwrap();
        assert_eq!(
            out,
            "hid:1\toff\ton\tHHKB (read-only · shared preference key)\n".as_bytes()
        );
        keyboard.configured = None;
        keyboard.access = WriteAccess::Writable;
        out.clear();
        print_row(&mut out, &keyboard).unwrap();
        assert_eq!(out, b"hid:1\tunknown\ton\tHHKB\n");
    }

    #[test]
    fn updates_print_once_and_distinguish_pending_restart() {
        let mut out = Vec::new();
        print(Response::Delegated, &mut out).unwrap();
        print(Response::Updated(ApplyResult::Applied(false)), &mut out).unwrap();
        print(
            Response::Updated(ApplyResult::RestartRequired(true)),
            &mut out,
        )
        .unwrap();
        print(Response::Updated(ApplyResult::AlreadySaved(true)), &mut out).unwrap();
        assert_eq!(out, b"off\non (restart required)\non (already saved)\n");
    }
}
