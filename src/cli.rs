//! Public command syntax and plain-text output. The application runs operations.
use crate::app::Response;
use crate::model::{ApplyResult, Keyboard, Mapping, Operation};
use std::io::{self, Write};

const HELP: &str = "\
capswap — swap Caps Lock and Left Ctrl per keyboard

  capswap [tray]              Open the tray with per-keyboard switches
  capswap list                List IDs, configured state and live keymaps
  capswap status [ID]         Show one keyboard (or all when ID is omitted)
  capswap on|off|switch [ID]  Set or toggle a keyboard
  capswap on|off|switch --all Apply once to all connected keyboards

Omitting ID requires one connected keyboard. A collective switch needs
one consistent live state. Otherwise use on --all or off --all.";

pub(crate) fn help(platform_help: &str, out: &mut impl Write) -> io::Result<()> {
    writeln!(out, "{HELP}")?;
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
    if let Mapping::Unknown(reason) = &keyboard.mapping {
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
    if keyboard.restart_required {
        write!(out, " (restart required)")?;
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
        Response::Updated(ApplyResult::RestartRequired(on)) => {
            writeln!(out, "{} (restart required)", state(on))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Action;

    #[test]
    fn parse_only_known_commands_and_arity() {
        let parse_args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(parse(&[]).unwrap(), Command::Tray);
        assert_eq!(parse(&parse_args(&["tray"])).unwrap(), Command::Tray);
        assert_eq!(
            parse(&parse_args(&["switch", "kbd"])).unwrap(),
            Command::Operation(Operation::Update(Action::Switch, "kbd"))
        );
        assert_eq!(
            parse(&parse_args(&["off"])).unwrap(),
            Command::Operation(Operation::Update(Action::Set(false), ""))
        );
        assert_eq!(
            parse(&parse_args(&["on", "--all"])).unwrap(),
            Command::Operation(Operation::All(Action::Set(true)))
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
        help("", &mut out).unwrap();
        assert_eq!(out, format!("{HELP}\n").as_bytes());
        out.clear();
        help("Platform commands", &mut out).unwrap();
        assert_eq!(out, format!("{HELP}\n\nPlatform commands\n").as_bytes());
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
    fn updates_print_once_and_distinguish_pending_restart() {
        let mut out = Vec::new();
        print(Response::Delegated, &mut out).unwrap();
        print(Response::Updated(ApplyResult::Applied(false)), &mut out).unwrap();
        print(
            Response::Updated(ApplyResult::RestartRequired(true)),
            &mut out,
        )
        .unwrap();
        assert_eq!(out, b"off\non (restart required)\n");
    }
}
