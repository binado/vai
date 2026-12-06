use std::io;
use std::path::PathBuf;

use thiserror::Error;

use crate::{PathsError, RequestError, VersionMismatch};

/// Anything that stops a request to the daemon.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    /// The state directory cannot be found.
    #[error(transparent)]
    Paths(#[from] PathsError),

    /// The current directory cannot be read.
    #[error("cannot read the current directory: {0}")]
    CurrentDir(#[source] io::Error),

    /// The daemon's socket exists but cannot be used.
    #[error("cannot connect to the daemon at `{}`: {source}", path.display())]
    Connect {
        /// The socket.
        path: PathBuf,
        /// Why.
        #[source]
        source: io::Error,
    },

    /// The daemon could not be started.
    #[error("failed to start the daemon: {0}")]
    StartDaemon(#[source] io::Error),

    /// The daemon was started but never answered.
    #[error("the daemon did not start; see `{}`", log.display())]
    DaemonDidNotStart {
        /// The daemon's log.
        log: PathBuf,
    },

    /// The daemon was asked to stop but is still there.
    #[error("the daemon did not stop")]
    DaemonDidNotStop,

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

    /// A log file could not be read.
    #[error("failed to read `{}`: {source}", path.display())]
    ReadLog {
        /// The file.
        path: PathBuf,
        /// Why.
        #[source]
        source: io::Error,
    },
}
