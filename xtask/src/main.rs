//! Developer tools. All commands run as the build user and only write build outputs.
#[cfg(target_os = "linux")]
mod arch;
#[cfg(target_os = "linux")]
mod linux;

use std::io;
use std::path::Path;
use std::process::{Command, ExitCode};

const HELP: &str = "\
cargo xtask check
cargo xtask stage --destdir DIR [--cli-only]
cargo xtask package [--format arch] [--cli-only]

Stage builds a Linux release into an empty directory. Package defaults to
Arch on Linux and writes to target/dist. Other formats are reserved.";

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}

fn run(command: &mut Command) -> io::Result<()> {
    let status = command
        .status()
        .map_err(|e| io::Error::new(e.kind(), format!("{command:?} failed: {e}")))?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "{command:?} exited with {status}"
        )));
    }
    Ok(())
}

fn cargo() -> Command {
    let mut command = Command::new(env!("CARGO"));
    command.current_dir(root());
    command
}

fn check() -> io::Result<()> {
    run(cargo().args(["fmt", "--all", "--", "--check"]))?;
    for features in [
        &["--workspace"][..],
        &["-p", "capswap", "--no-default-features"],
    ] {
        run(cargo()
            .args(["clippy", "--locked", "--all-targets"])
            .args(features)
            .args(["--", "-D", "warnings"]))?;
        run(cargo().args(["test", "--locked"]).args(features))?;
    }
    #[cfg(target_os = "linux")]
    run(Command::new("udevadm")
        .current_dir(root())
        .args(["verify", "packaging/linux/90-capswap.rules"]))?;
    Ok(())
}

fn package(format: &str, cli_only: bool) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    if format == "arch" {
        return arch::package(cli_only);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = cli_only;

    match format {
        "arch" | "deb" | "rpm" | "dmg" | "exe" => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!(
                "{format} packaging is unavailable on {}",
                std::env::consts::OS
            ),
        )),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("unknown package format '{format}'"),
        )),
    }
}

fn dispatch(args: &[&str]) -> io::Result<()> {
    let cli_only = args.ends_with(&["--cli-only"]);
    let args = args.strip_suffix(&["--cli-only"]).unwrap_or(args);
    match args {
        [] | ["help" | "--help" | "-h"] if !cli_only => {
            println!("{HELP}");
            Ok(())
        }
        ["check"] if !cli_only => check(),
        #[cfg(target_os = "linux")]
        ["stage", "--destdir", dir] if !dir.is_empty() => linux::stage(Path::new(dir), cli_only),
        ["package", "--format", format] => package(format, cli_only),
        ["package"] => package(
            match std::env::consts::OS {
                "windows" => "exe",
                "macos" => "dmg",
                _ => "arch",
            },
            cli_only,
        ),
        _ => Err(io::Error::new(io::ErrorKind::InvalidInput, HELP)),
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match dispatch(&args.iter().map(String::as_str).collect::<Vec<_>>()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xtask: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_formats_and_invalid_arguments_do_not_start_builds() {
        for format in ["deb", "rpm", "dmg", "exe"] {
            assert_eq!(
                dispatch(&["package", "--format", format])
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::Unsupported
            );
        }
        for args in [
            &["stage"][..],
            &["stage", "--destdir", ""],
            &["package", "--install"],
            &["package", "--format", "unknown"],
        ] {
            assert_eq!(
                dispatch(args).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
        }
    }
}
