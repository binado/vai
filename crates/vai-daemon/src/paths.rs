use std::path::{Path, PathBuf};

use etcetera::{BaseStrategy, choose_base_strategy};
use thiserror::Error;
use vai_proto::JobId;

/// Where the daemon keeps its files: `$XDG_STATE_HOME/vai`, or
/// `~/.local/state/vai`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Paths {
    root: PathBuf,
}

/// The state directory cannot be found.
#[derive(Debug, Error, Clone, Eq, PartialEq)]
#[non_exhaustive]
pub enum PathsError {
    /// No home directory can be found.
    #[error("cannot find the state directory: set HOME or XDG_STATE_HOME to an absolute path")]
    NoHome,
}

impl Paths {
    /// Files under `root`.
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// The state directory from the process environment: `vai` under the
    /// user's state directory as `etcetera` finds it. That is an absolute
    /// `$XDG_STATE_HOME`, else `~/.local/state`, on Linux and macOS alike
    /// (the command line convention, not `~/Library`).
    ///
    /// # Errors
    ///
    /// [`PathsError::NoHome`] when no home directory can be found.
    pub fn from_env() -> Result<Self, PathsError> {
        let state = choose_base_strategy()
            .ok()
            .and_then(|strategy| strategy.state_dir())
            .ok_or(PathsError::NoHome)?;
        Ok(Self::new(state.join("vai")))
    }

    /// The state directory itself.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The daemon's Unix socket.
    pub fn socket(&self) -> PathBuf {
        self.root.join("vai.sock")
    }

    /// The lock that serializes daemon startup.
    pub fn lock(&self) -> PathBuf {
        self.root.join("daemon.lock")
    }

    /// The daemon's own log.
    pub fn log(&self) -> PathBuf {
        self.root.join("daemon.log")
    }

    /// The file holding the next job id.
    pub fn next_id(&self) -> PathBuf {
        self.root.join("next_id")
    }

    /// The directory holding one directory per job.
    pub fn jobs(&self) -> PathBuf {
        self.root.join("jobs")
    }

    /// The directory of job `id`, holding `meta.json` and its logs.
    pub fn job(&self, id: JobId) -> PathBuf {
        self.jobs().join(id.to_string())
    }

    /// The record of job `id`.
    pub fn meta(&self, id: JobId) -> PathBuf {
        self.job(id).join("meta.json")
    }

    /// The standard output of job `id`.
    pub fn stdout(&self, id: JobId) -> PathBuf {
        self.job(id).join("stdout.log")
    }

    /// The standard error of job `id`.
    pub fn stderr(&self, id: JobId) -> PathBuf {
        self.job(id).join("stderr.log")
    }
}
