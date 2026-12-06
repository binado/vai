use std::io;
use std::path::PathBuf;

use thiserror::Error;
use vai_api::ParseError;
use vai_daemon::DaemonError;

use crate::input::InputError;

/// Anything that stops `vai` from finishing its work.
#[derive(Debug, Error)]
pub enum Error {
    /// Standard input could not be read.
    #[error("failed to read standard input: {0}")]
    ReadStdin(#[source] io::Error),

    /// The input file could not be read.
    #[error("failed to read `{}`: {source}", path.display())]
    ReadFile {
        path: PathBuf,
        #[source]
        source: io::Error,
    },

    /// Standard output could not be written.
    #[error("failed to write standard output: {0}")]
    WriteStdout(#[source] io::Error),

    /// A line of the command list is not a command.
    #[error(transparent)]
    Input(#[from] InputError),

    /// The command given after `--` is not a command.
    #[error(transparent)]
    Argv(#[from] ParseError),

    /// A request to the daemon failed.
    #[error(transparent)]
    Api(#[from] vai_api::Error),

    /// The MCP transport failed.
    #[error("mcp: {0}")]
    Mcp(String),

    /// The terminal UI failed.
    #[error("tui: {0}")]
    Tui(std::io::Error),

    /// The daemon itself failed.
    #[error(transparent)]
    Daemon(#[from] DaemonError),
}
