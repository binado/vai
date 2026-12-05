use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use thiserror::Error;
use vai_proto::{JobId, SweepName};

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
    /// Neither an absolute `XDG_STATE_HOME` nor an absolute `HOME` is set.
    #[error("cannot find the state directory: set HOME or XDG_STATE_HOME to an absolute path")]
    NoHome,
}

impl Paths {
    /// Files under `root`.
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// The state directory from the process environment.
    ///
    /// # Errors
    ///
    /// See [`Paths::from_vars`].
    pub fn from_env() -> Result<Self, PathsError> {
        Self::from_vars(
            std::env::var_os("XDG_STATE_HOME").as_deref(),
            std::env::var_os("HOME").as_deref(),
        )
    }

    /// The state directory for these values of `XDG_STATE_HOME` and `HOME`.
    /// A relative `XDG_STATE_HOME` is ignored, as the XDG specification says.
    ///
    /// # Errors
    ///
    /// [`PathsError::NoHome`] when neither gives an absolute directory.
    pub fn from_vars(
        xdg_state_home: Option<&OsStr>,
        home: Option<&OsStr>,
    ) -> Result<Self, PathsError> {
        fn absolute(value: Option<&OsStr>) -> Option<&Path> {
            value.map(Path::new).filter(|path| path.is_absolute())
        }
        if let Some(state) = absolute(xdg_state_home) {
            return Ok(Self::new(state.join("vai")));
        }
        absolute(home)
            .map(|home| Self::new(home.join(".local/state/vai")))
            .ok_or(PathsError::NoHome)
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

    /// The record of sweep `name`.
    pub fn sweep(&self, name: &SweepName) -> PathBuf {
        self.root.join("sweeps").join(format!("{name}.json"))
    }
}
