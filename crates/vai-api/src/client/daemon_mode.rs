use std::ffi::OsString;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

const MARKER: &str = "VAI_DAEMON_MODE";
const STATE_DIR: &str = "VAI_DAEMON_STATE_DIR";
const CPUS: &str = "VAI_DAEMON_CPUS";
const EXIT_WHEN_IDLE: &str = "VAI_DAEMON_EXIT_WHEN_IDLE";

/// How a client re-launches its own executable as the daemon: through the
/// environment, so the host program's argument parser is never involved.
///
/// [`Client::with_current_exe`](crate::Client::with_current_exe) sets it on the
/// process it starts, and `vai_daemon::run_if_daemon_mode` reads it back.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DaemonMode {
    state_dir: PathBuf,
    cpus: Option<NonZeroU32>,
    exit_when_idle: Option<Duration>,
}

impl DaemonMode {
    /// The daemon of the state directory `state_dir`, with a budget of `cpus`
    /// (the number of physical cores by default).
    pub fn new(state_dir: impl Into<PathBuf>, cpus: Option<NonZeroU32>) -> Self {
        Self {
            state_dir: state_dir.into(),
            cpus,
            exit_when_idle: None,
        }
    }

    /// Makes the daemon exit after it has been idle for `after`.
    #[must_use]
    pub fn with_exit_when_idle(mut self, after: Duration) -> Self {
        self.exit_when_idle = Some(after);
        self
    }

    /// The mode this process was launched in, or `None` for ordinary use.
    ///
    /// # Errors
    ///
    /// A message when the marker is set but the state directory or the budget
    /// is missing or malformed.
    pub fn from_env() -> Option<Result<Self, String>> {
        std::env::var_os(MARKER)?;
        Some(Self::parse(
            std::env::var_os(STATE_DIR),
            std::env::var(CPUS).ok(),
            std::env::var(EXIT_WHEN_IDLE).ok(),
        ))
    }

    fn parse(
        state_dir: Option<OsString>,
        cpus: Option<String>,
        exit_when_idle: Option<String>,
    ) -> Result<Self, String> {
        let state_dir = state_dir
            .filter(|dir| !dir.is_empty())
            .ok_or_else(|| format!("{STATE_DIR} is not set"))?;
        let cpus = cpus
            .map(|cpus| {
                cpus.parse::<NonZeroU32>()
                    .map_err(|error| format!("{CPUS}={cpus:?}: {error}"))
            })
            .transpose()?;
        let exit_when_idle = exit_when_idle
            .map(|value| {
                crate::parse_duration(&value)
                    .map_err(|error| format!("{EXIT_WHEN_IDLE}={value:?}: {error}"))
            })
            .transpose()?;
        Ok(Self {
            exit_when_idle,
            ..Self::new(state_dir, cpus)
        })
    }

    /// The state directory the daemon keeps its files in.
    pub fn state_dir(&self) -> &std::path::Path {
        &self.state_dir
    }

    /// The CPU budget, if one was asked for.
    pub fn cpus(&self) -> Option<NonZeroU32> {
        self.cpus
    }

    /// How long the daemon may be idle before it exits, if it should.
    pub fn exit_when_idle(&self) -> Option<Duration> {
        self.exit_when_idle
    }

    pub(super) fn apply(&self, command: &mut Command) {
        command.env(MARKER, "1").env(STATE_DIR, &self.state_dir);
        match self.cpus {
            Some(cpus) => command.env(CPUS, cpus.to_string()),
            None => command.env_remove(CPUS),
        };
        match self.exit_when_idle {
            Some(after) => command.env(EXIT_WHEN_IDLE, format!("{}ms", after.as_millis())),
            None => command.env_remove(EXIT_WHEN_IDLE),
        };
    }
}
