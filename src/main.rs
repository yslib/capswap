mod app;
mod cli;
mod model;
mod platform;
mod tray;

use app::Response;
use model::Mode;
use platform::{Entry, Native, Platform};
use std::{
    env,
    io::{self, Write},
    process::ExitCode,
};

fn run<P: Platform>(args: &[String]) -> io::Result<()> {
    let entry = P::entry(args)?;
    let mut app = P::application();
    let response = match entry {
        Entry::Handled => return Ok(()),
        Entry::Restricted(op) => app.local(op),
        Entry::Public => match cli::parse(args)? {
            cli::Command::Help => {
                return cli::help(app.link_capability(), P::HELP, &mut io::stdout().lock());
            }
            cli::Command::Version => {
                return writeln!(io::stdout().lock(), "capswap {}", env!("CARGO_PKG_VERSION"));
            }
            cli::Command::Tray => {
                P::prepare_tray()?;
                return tray::run(app, P::tray_created);
            }
            cli::Command::Operation(op) => app.execute(op, Mode::Blocking),
        },
    };
    if !matches!(response, Ok(Response::Delegated))
        && let Some(warning) = app.warning()
    {
        eprintln!("capswap: {warning}");
    }
    cli::print(response?, &mut io::stdout().lock())
}

fn main() -> ExitCode {
    let args = env::args_os()
        .skip(1)
        .map(|arg| {
            arg.into_string()
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "non-UTF-8 argument"))
        })
        .collect::<io::Result<Vec<_>>>();
    match args.and_then(|args| run::<Native>(&args)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("capswap: {e}");
            ExitCode::FAILURE
        }
    }
}
