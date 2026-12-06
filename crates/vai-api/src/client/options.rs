use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::path::PathBuf;

use super::{Error, provenance};
use crate::{Provenance, Threads};

/// What a job or array is submitted with, besides its command. Whatever is
/// not set is taken from the calling process when the job is submitted:
/// its current directory and its environment, and the provenance captured
/// from them.
#[derive(Clone, Debug)]
pub struct SubmitOptions {
    cwd: Option<PathBuf>,
    env: Option<BTreeMap<String, String>>,
    cpus: NonZeroU32,
    threads: Threads,
    label: Option<String>,
    session: Option<String>,
    provenance: bool,
}

impl Default for SubmitOptions {
    /// One CPU, [`Threads::Auto`], no label or session, and provenance.
    fn default() -> Self {
        Self {
            cwd: None,
            env: None,
            cpus: NonZeroU32::MIN,
            threads: Threads::Auto,
            label: None,
            session: None,
            provenance: true,
        }
    }
}

impl SubmitOptions {
    /// The defaults.
    pub fn new() -> Self {
        Self::default()
    }

    /// Runs in `cwd`; a relative path is taken from the current directory.
    #[must_use]
    pub fn cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    /// Runs with exactly `env`, instead of the process's environment.
    #[must_use]
    pub fn env(mut self, env: BTreeMap<String, String>) -> Self {
        self.env = Some(env);
        self
    }

    /// Reserves `cpus` CPUs.
    #[must_use]
    pub fn cpus(mut self, cpus: NonZeroU32) -> Self {
        self.cpus = cpus;
        self
    }

    /// Sets the thread variables as `threads` says.
    #[must_use]
    pub fn threads(mut self, threads: Threads) -> Self {
        self.threads = threads;
        self
    }

    /// Shows `label` next to the job.
    #[must_use]
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Submits under `session`, which `ps` can filter by.
    #[must_use]
    pub fn session(mut self, session: impl Into<String>) -> Self {
        self.session = Some(session.into());
        self
    }

    /// Records neither the git checkout nor the allowlisted environment.
    #[must_use]
    pub fn no_provenance(mut self) -> Self {
        self.provenance = false;
        self
    }

    /// Fills in what the process provides.
    pub(super) async fn resolve(self) -> Result<Resolved, Error> {
        let here = std::env::current_dir().map_err(Error::CurrentDir)?;
        // The daemon resolves nothing: a relative directory is this process's.
        let cwd = match self.cwd {
            Some(cwd) => here.join(cwd),
            None => here,
        };
        let env = self.env.unwrap_or_else(current_env);
        let provenance = if self.provenance {
            let (cwd, env) = (cwd.clone(), env.clone());
            // Runs `git`, which blocks.
            let captured = tokio::task::spawn_blocking(move || provenance::capture(&cwd, &env))
                .await
                .map_err(|error| Error::Protocol(error.to_string()))?;
            Some(captured)
        } else {
            None
        };
        Ok(Resolved {
            cwd,
            env,
            cpus: self.cpus,
            threads: self.threads,
            label: self.label,
            session: self.session,
            provenance,
        })
    }
}

/// [`SubmitOptions`] with everything decided.
pub(super) struct Resolved {
    pub(super) cwd: PathBuf,
    pub(super) env: BTreeMap<String, String>,
    pub(super) cpus: NonZeroU32,
    pub(super) threads: Threads,
    pub(super) label: Option<String>,
    pub(super) session: Option<String>,
    pub(super) provenance: Option<Provenance>,
}

/// The process's environment. Variables that are not UTF-8 cannot cross the
/// socket and are left out.
pub(super) fn current_env() -> BTreeMap<String, String> {
    std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect()
}
