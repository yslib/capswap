use crate::model::{self, Action, Backend, Keyboard, Mapping};
use std::io::{self, Write};

const HELP: &str = "\
capswap — swap Caps Lock and Left Ctrl per keyboard

  capswap [tray]              Open the tray with per-keyboard switches
  capswap list                List IDs, configured state and live keymaps
  capswap status [ID]         Show one keyboard (or all when ID is omitted)
  capswap on|off|switch [ID]  Set or toggle a keyboard (polkit or sudo on Linux)
  capswap access grant USER   Allow one active local user to use the helper
  capswap access revoke USER  Restore standard authorization for that user

Use 'internal' for the built-in AT keyboard. Omitting ID for a change
is only allowed with one connected keyboard. Unknown live state usually
means that the device cannot be read. Run 'sudo capswap status' to verify.
Access changes require root on Linux. Use 'sudo capswap access grant \"$USER\"'
after installing the package to enable passwordless CLI and tray access.";

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum Access {
    Grant,
    Revoke,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Command<'a> {
    Help,
    Version,
    Tray,
    List(Option<&'a str>),
    Update(Action, &'a str),
    Access(Access, &'a str),
}

pub(crate) fn parse(args: &[String]) -> io::Result<Command<'_>> {
    if let [cmd, action, user] = args
        && cmd == "access"
        && !user.is_empty()
        && !user.starts_with('-')
    {
        match action.as_str() {
            "grant" => return Ok(Command::Access(Access::Grant, user)),
            "revoke" => return Ok(Command::Access(Access::Revoke, user)),
            _ => {}
        }
    }
    let cmd = args.first().map(String::as_str).unwrap_or("tray");
    let id = args.get(1).map(String::as_str);
    if args.len() <= 2 && !id.is_some_and(|s| s.is_empty() || s.starts_with('-')) {
        match (cmd, id) {
            ("-h" | "--help" | "help", None) => return Ok(Command::Help),
            ("-V" | "--version", None) => return Ok(Command::Version),
            ("tray", None) => return Ok(Command::Tray),
            ("list", None) | ("status", _) => return Ok(Command::List(id)),
            ("on" | "off" | "switch", _) => {
                let action = if cmd == "switch" {
                    Action::Switch
                } else {
                    Action::Set(cmd == "on")
                };
                return Ok(Command::Update(action, id.unwrap_or_default()));
            }
            _ => {}
        }
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "invalid arguments, run 'capswap --help'",
    ))
}

fn state(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

fn print_row(out: &mut impl Write, keyboard: &Keyboard) -> io::Result<()> {
    if let Mapping::Unknown(reason) = &keyboard.mapping {
        eprintln!("capswap: {} · {reason}", keyboard.id);
    }
    writeln!(
        out,
        "{}\t{}\t{}\t{}{}",
        keyboard.id,
        state(keyboard.configured),
        keyboard.mapping.label(),
        keyboard.name,
        if keyboard.ambiguous {
            " (ambiguous ID)"
        } else {
            ""
        }
    )
}

pub(crate) fn execute(
    system: &impl Backend,
    cmd: Command<'_>,
    out: &mut impl Write,
) -> io::Result<()> {
    if matches!(cmd, Command::List(_) | Command::Update(..))
        && let Some(warning) = system.warning()
    {
        eprintln!("capswap: {warning}");
    }
    match cmd {
        Command::Help => writeln!(out, "{HELP}"),
        Command::Version => writeln!(out, "capswap {}", env!("CARGO_PKG_VERSION")),
        Command::Tray | Command::Access(..) => unreachable!("handled by the entry point"),
        Command::List(id) => {
            let devices = system.keyboards()?;
            let rows = match id {
                Some(selector) => {
                    std::slice::from_ref(model::select(&devices, selector, |k| &k.id)?)
                }
                None => devices.as_slice(),
            };
            writeln!(out, "ID\tSAVED\tLIVE\tKEYBOARD")?;
            for keyboard in rows {
                print_row(out, keyboard)?;
            }
            Ok(())
        }
        Command::Update(action, id) => writeln!(out, "{}", state(system.update(id, action)?)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_only_known_commands_and_arity() {
        let parse_args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(parse(&[]).unwrap(), Command::Tray);
        assert_eq!(parse(&parse_args(&["tray"])).unwrap(), Command::Tray);
        for (name, action) in [("grant", Access::Grant), ("revoke", Access::Revoke)] {
            assert_eq!(
                parse(&parse_args(&["access", name, "alice"])).unwrap(),
                Command::Access(action, "alice")
            );
        }
        assert_eq!(
            parse(&parse_args(&["switch", "internal"])).unwrap(),
            Command::Update(Action::Switch, "internal")
        );
        assert_eq!(
            parse(&parse_args(&["off"])).unwrap(),
            Command::Update(Action::Set(false), "")
        );
        for invalid in [
            &["off", ""][..],
            &["list", "x"],
            &["on", "--all"],
            &["on", "x", "y"],
            &["__apply"],
            &["access", "grant"],
            &["access", "grant", ""],
            &["access", "grant", "--all"],
            &["access", "revoke", "a", "b"],
            &["access", "add", "alice"],
        ] {
            assert!(parse(&parse_args(invalid)).is_err());
        }
    }
}
