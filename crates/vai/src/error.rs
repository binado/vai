use std::io;
use std::path::PathBuf;

use thiserror::Error;
use vai_daemon::{DaemonError, PathsError};
use vai_proto::{ParseError, RequestError, VersionMismatch};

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

    /// A command could not be run, or shown as shell syntax.
    #[error(transparent)]
    Exec(#[from] vai_exec::Error),

    /// The feature is planned but not built yet.
    #[error("`vai {0}` is not implemented yet")]
    NotImplemented(&'static str),

    /// The command given after `--` is not a command.
    #[error(transparent)]
    Argv(#[from] ParseError),

    /// The current directory cannot be read.
    #[error("cannot read the current directory: {0}")]
    CurrentDir(#[source] io::Error),

    /// The state directory cannot be found.
    #[error(transparent)]
    Paths(#[from] PathsError),

    /// The daemon's socket exists but cannot be used.
    #[error("cannot connect to the daemon at `{}`: {source}", path.display())]
    Connect {
        path: PathBuf,
        #[source]
        source: io::Error,
    },

    /// The daemon could not be started.
    #[error("failed to start the daemon: {0}")]
    StartDaemon(#[source] io::Error),

    /// The daemon was started but never answered.
    #[error("the daemon did not start; see `{}`", log.display())]
    DaemonDidNotStart { log: PathBuf },

    /// Talking to the daemon failed.
    #[error("talking to the daemon: {0}")]
    Socket(#[source] io::Error),

    /// The daemon closed the connection before answering.
    #[error("the daemon closed the connection")]
    DaemonGone,

    /// The daemon answered something this client does not understand.
    #[error("unexpected answer from the daemon: {0}")]
    Protocol(String),

    /// The daemon speaks another protocol.
    #[error(transparent)]
    Version(#[from] VersionMismatch),

    /// The daemon refused the request.
    #[error(transparent)]
    Refused(#[from] RequestError),

    /// The daemon itself failed.
    #[error(transparent)]
    Daemon(#[from] DaemonError),
}
