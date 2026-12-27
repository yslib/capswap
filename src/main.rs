mod cli;
mod model;
mod platform;
#[cfg(all(feature = "tray", target_os = "linux"))]
mod tray;

use std::{env, io, process::ExitCode};

fn run() -> io::Result<()> {
    let args = env::args_os()
        .skip(1)
        .map(|arg| {
            arg.into_string()
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "non-UTF-8 argument"))
        })
        .collect::<io::Result<Vec<_>>>()?;
    #[cfg(target_os = "linux")]
    if let [cmd, event] = args.as_slice()
        && cmd == "__apply"
    {
        return platform::replay(event);
    }
    #[cfg(target_os = "linux")]
    if let [cmd, rest @ ..] = args.as_slice()
        && cmd == platform::access::ENTRY
    {
        return platform::access::run(rest);
    }
    let system = platform::System;
    let command = cli::parse(&args)?;
    // Passwordless helpers must never be able to grant or revoke access.
    if let cli::Command::Access(action, user) = command {
        #[cfg(target_os = "linux")]
        return platform::access::admin::configure(action, user);
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (action, user);
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "access management is only available on Linux",
            ));
        }
    }
    if matches!(command, cli::Command::Tray) {
        #[cfg(all(feature = "tray", target_os = "linux"))]
        return tray::run(system, platform::Prompt::default());
        #[cfg(not(all(feature = "tray", target_os = "linux")))]
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "tray unavailable in this build, use 'capswap --help'",
        ));
    }
    #[cfg(target_os = "linux")]
    if platform::access::delegate(&command, &args)? {
        return Ok(());
    }
    cli::execute(&system, command, &mut io::stdout().lock())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("capswap: {e}");
            ExitCode::FAILURE
        }
    }
}
