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
cargo xtask stage --destdir DIR
cargo xtask package [--format arch]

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
    run(cargo().args([
        "clippy",
        "--locked",
        "--workspace",
        "--all-targets",
        "--",
        "-D",
        "warnings",
    ]))?;
    run(cargo().args(["test", "--locked", "--workspace"]))?;
    #[cfg(target_os = "linux")]
    run(Command::new("udevadm")
        .current_dir(root())
        .args(["verify", "packaging/linux/90-capswap.rules"]))?;
    Ok(())
}

fn package(format: &str) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    if format == "arch" {
        return arch::package();
    }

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
    match args {
        [] | ["help" | "--help" | "-h"] => {
            println!("{HELP}");
            Ok(())
        }
        ["check"] => check(),
        #[cfg(target_os = "linux")]
        ["stage", "--destdir", dir] if !dir.is_empty() => linux::stage(Path::new(dir), &[]),
        ["package", "--format", format] => package(format),
        ["package"] => package(match std::env::consts::OS {
            "windows" => "exe",
            "macos" => "dmg",
            _ => "arch",
        }),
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
            &["package", "--cli-only"],
            &["stage", "--destdir", "test", "--cli-only"],
            &["package", "--format", "unknown"],
        ] {
            assert_eq!(
                dispatch(args).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
        }
    }
}
