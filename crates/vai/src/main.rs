mod cli;
mod client;
mod commands;
mod error;
mod execute;
mod input;
mod mcp;
mod provenance;
mod style;
mod ui;

use std::io::{self, Read};
use std::process::{self, ExitStatus};

#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;

use clap::Parser;

use cli::{Cli, Command, Input, RunArgs};
use error::Error;
use execute::{Exit, INTERRUPTED, execute};

fn main() {
    let cli = Cli::parse();

    match run(&cli) {
        Ok(Exit::Success) => {}
        Ok(Exit::Failed(status)) => process::exit(exit_code(status)),
        Ok(Exit::Interrupted) => process::exit(INTERRUPTED),
        Ok(Exit::Code(code)) => process::exit(code),
        // The reader of a pipeline ended early, as in `vai logs -f | head`.
        Err(Error::WriteStdout(error)) if error.kind() == std::io::ErrorKind::BrokenPipe => {}
        Err(error) => {
            style::error(error);
            process::exit(1);
        }
    }
}

fn run(cli: &Cli) -> Result<Exit, Error> {
    match &cli.command {
        Command::Run(args) => run_batch(args),
        Command::Submit(args) => commands::submit(args),
        Command::Resubmit(args) => commands::resubmit(args),
        Command::Ps(args) => commands::ps(args),
        Command::Show(args) => commands::show(args),
        Command::Logs(args) => commands::logs(args),
        Command::Wait(args) => commands::wait(args),
        Command::Cancel(args) => commands::cancel(args),
        Command::Pause(args) => commands::pause(args),
        Command::Resume(args) => commands::resume(args),
        Command::Clean(args) => commands::clean(args),
        Command::Daemon(args) => commands::daemon(args),
        Command::Mcp => mcp::serve(),
    }
}

fn run_batch(args: &RunArgs) -> Result<Exit, Error> {
    let commands = input::parse(&read(args.input())?)?;
    execute(commands, args.mode())
}

/// Reads the whole command list, so every line is checked before anything runs.
fn read(input: Input<'_>) -> Result<Vec<u8>, Error> {
    match input {
        Input::Stdin => {
            let mut bytes = Vec::new();
            io::stdin()
                .lock()
                .read_to_end(&mut bytes)
                .map_err(Error::ReadStdin)?;
            Ok(bytes)
        }
        Input::File(path) => std::fs::read(path).map_err(|source| Error::ReadFile {
            path: path.to_owned(),
            source,
        }),
    }
}

fn exit_code(status: ExitStatus) -> i32 {
    if let Some(code) = status.code() {
        return code;
    }

    signal_exit_code(status).unwrap_or(1)
}

#[cfg(unix)]
fn signal_exit_code(status: ExitStatus) -> Option<i32> {
    status.signal().map(|signal| 128 + signal)
}

#[cfg(not(unix))]
fn signal_exit_code(_status: ExitStatus) -> Option<i32> {
    None
}
