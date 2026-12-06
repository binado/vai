mod cli;
mod client;
mod commands;
mod error;
mod input;
mod mcp;
mod provenance;
mod run;
mod shell;
mod style;

use std::process;

use clap::Parser;

use cli::{Cli, Command};
use error::Error;
use run::Exit;

fn main() {
    let cli = Cli::parse();

    match run(&cli) {
        Ok(Exit::Success) => {}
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
        Command::Run(args) => run::run(args),
        Command::Submit(args) => commands::submit(args),
        Command::Resubmit(args) => commands::resubmit(args),
        Command::Ps(args) => commands::ps(args),
        Command::Show(args) => commands::show(args),
        Command::Logs(args) => commands::logs(args),
        Command::Wait(args) => commands::wait(args),
        Command::Cancel(args) => commands::cancel(args),
        Command::Clean(args) => commands::clean(args),
        Command::Daemon(args) => commands::daemon(args),
        Command::Mcp => mcp::serve(),
    }
}
