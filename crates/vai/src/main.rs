mod cli;
mod commands;
mod error;
mod input;
mod mcp;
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
    // The daemon itself builds its own runtime.
    if let Command::Daemon(args) = &cli.command
        && args.action.is_none()
    {
        return commands::serve_daemon(args);
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(vai_api::Error::Socket)?;
    runtime.block_on(dispatch(&cli.command))
}

async fn dispatch(command: &Command) -> Result<Exit, Error> {
    match command {
        Command::Run(args) => run::run(args).await,
        Command::Submit(args) => commands::submit(args).await,
        Command::Resubmit(args) => commands::resubmit(args).await,
        Command::Ps(args) => commands::ps(args).await,
        Command::Show(args) => commands::show(args).await,
        Command::Logs(args) => commands::logs(args).await,
        Command::Wait(args) => commands::wait(args).await,
        Command::Cancel(args) => commands::cancel(args).await,
        Command::Clean(args) => commands::clean(args).await,
        Command::Daemon(args) => match &args.action {
            Some(action) => commands::daemon(action, args).await,
            None => unreachable!("served before the runtime"),
        },
        Command::Mcp => mcp::serve().await,
        Command::Tui => commands::tui().await,
    }
}
