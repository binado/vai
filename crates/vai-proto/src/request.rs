use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{Argv, ParseError, Provenance, SweepName, Target, Threads};

/// What a client asks the daemon, one per line on the socket.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Request {
    /// Queue a job.
    Submit(Submit),
    /// Queue a sweep: several jobs under one name.
    SubmitSweep(SubmitSweep),
    /// List jobs.
    Status(Status),
    /// Wait for jobs to reach a final state.
    Wait(Wait),
    /// Cancel jobs.
    Cancel(Cancel),
    /// Hold queued jobs back from starting.
    Pause(Pause),
    /// Queue paused jobs again.
    Resume(Resume),
    /// Queue stale jobs again.
    Resubmit(Resubmit),
    /// Show one job's record.
    Show(Show),
    /// Read a job's output.
    Logs(Logs),
    /// Delete finished jobs' directories.
    Clean(Clean),
    /// Stop the daemon.
    Shutdown(Shutdown),
}

/// A job to queue, with what the client captured when it was submitted.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Submit {
    argv: Argv,
    cwd: PathBuf,
    env: BTreeMap<String, String>,
    cpus: NonZeroU32,
    threads: Threads,
    label: Option<String>,
    session: Option<String>,
    #[serde(default)]
    provenance: Option<Provenance>,
}

impl Submit {
    /// Runs `argv` in `cwd` with an empty environment, one CPU and
    /// [`Threads::Auto`].
    pub fn new(argv: Argv, cwd: PathBuf) -> Self {
        Self {
            argv,
            cwd,
            env: BTreeMap::new(),
            cpus: NonZeroU32::MIN,
            threads: Threads::Auto,
            label: None,
            session: None,
            provenance: None,
        }
    }

    /// The full environment the job runs with.
    #[must_use]
    pub fn with_env(mut self, env: BTreeMap<String, String>) -> Self {
        self.env = env;
        self
    }

    /// How many CPUs the job reserves.
    #[must_use]
    pub fn with_cpus(mut self, cpus: NonZeroU32) -> Self {
        self.cpus = cpus;
        self
    }

    /// How the job's thread variables are set.
    #[must_use]
    pub fn with_threads(mut self, threads: Threads) -> Self {
        self.threads = threads;
        self
    }

    /// Free text shown next to the job.
    #[must_use]
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// The session that submits the job.
    #[must_use]
    pub fn with_session(mut self, session: impl Into<String>) -> Self {
        self.session = Some(session.into());
        self
    }

    /// Where the job comes from, as the client captured it.
    #[must_use]
    pub fn with_provenance(mut self, provenance: Provenance) -> Self {
        self.provenance = Some(provenance);
        self
    }

    /// The command.
    pub fn argv(&self) -> &Argv {
        &self.argv
    }

    /// The directory it runs in.
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// The environment it runs with.
    pub fn env(&self) -> &BTreeMap<String, String> {
        &self.env
    }

    /// The CPUs it reserves.
    pub fn cpus(&self) -> NonZeroU32 {
        self.cpus
    }

    /// How its thread variables are set.
    pub fn threads(&self) -> Threads {
        self.threads
    }

    /// Its label.
    pub fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }

    /// The session that submitted it.
    pub fn session(&self) -> Option<&str> {
        self.session.as_deref()
    }

    /// Where it comes from.
    pub fn provenance(&self) -> Option<&Provenance> {
        self.provenance.as_ref()
    }
}

/// The jobs of a sweep to queue, which share what the client captured when
/// it submitted them.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawSubmitSweep")]
pub struct SubmitSweep {
    name: SweepName,
    max_running: NonZeroU32,
    argvs: Vec<Argv>,
    cwd: PathBuf,
    env: BTreeMap<String, String>,
    cpus: NonZeroU32,
    threads: Threads,
    label: Option<String>,
    session: Option<String>,
    #[serde(default)]
    provenance: Option<Provenance>,
}

#[derive(Deserialize)]
struct RawSubmitSweep {
    name: SweepName,
    max_running: NonZeroU32,
    argvs: Vec<Argv>,
    cwd: PathBuf,
    env: BTreeMap<String, String>,
    cpus: NonZeroU32,
    threads: Threads,
    label: Option<String>,
    session: Option<String>,
    #[serde(default)]
    provenance: Option<Provenance>,
}

impl TryFrom<RawSubmitSweep> for SubmitSweep {
    type Error = ParseError;

    fn try_from(raw: RawSubmitSweep) -> Result<Self, ParseError> {
        if raw.argvs.is_empty() {
            return Err(ParseError::EmptySweep);
        }
        Ok(Self {
            name: raw.name,
            max_running: raw.max_running,
            argvs: raw.argvs,
            cwd: raw.cwd,
            env: raw.env,
            cpus: raw.cpus,
            threads: raw.threads,
            label: raw.label,
            session: raw.session,
            provenance: raw.provenance,
        })
    }
}

impl SubmitSweep {
    /// The sweep `name` running `argvs` in `cwd`, in order, with an empty
    /// environment, one CPU per job, [`Threads::Auto`] and no cap.
    ///
    /// # Errors
    ///
    /// [`ParseError::EmptySweep`] when `argvs` is empty.
    pub fn new(name: SweepName, argvs: Vec<Argv>, cwd: PathBuf) -> Result<Self, ParseError> {
        RawSubmitSweep {
            name,
            max_running: NonZeroU32::MAX,
            argvs,
            cwd,
            env: BTreeMap::new(),
            cpus: NonZeroU32::MIN,
            threads: Threads::Auto,
            label: None,
            session: None,
            provenance: None,
        }
        .try_into()
    }

    /// At most this many jobs of the sweep run at once.
    #[must_use]
    pub fn with_max_running(mut self, max_running: NonZeroU32) -> Self {
        self.max_running = max_running;
        self
    }

    /// The full environment every job runs with.
    #[must_use]
    pub fn with_env(mut self, env: BTreeMap<String, String>) -> Self {
        self.env = env;
        self
    }

    /// How many CPUs each job reserves.
    #[must_use]
    pub fn with_cpus(mut self, cpus: NonZeroU32) -> Self {
        self.cpus = cpus;
        self
    }

    /// How each job's thread variables are set.
    #[must_use]
    pub fn with_threads(mut self, threads: Threads) -> Self {
        self.threads = threads;
        self
    }

    /// Free text shown next to every job.
    #[must_use]
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// The session that submits the jobs.
    #[must_use]
    pub fn with_session(mut self, session: impl Into<String>) -> Self {
        self.session = Some(session.into());
        self
    }

    /// What the client captured at submission, shared by every job.
    #[must_use]
    pub fn with_provenance(mut self, provenance: Provenance) -> Self {
        self.provenance = Some(provenance);
        self
    }

    /// The sweep's name.
    pub fn name(&self) -> &SweepName {
        &self.name
    }

    /// The cap on running jobs of the sweep.
    pub fn max_running(&self) -> NonZeroU32 {
        self.max_running
    }

    /// The commands, in index order. Never empty.
    pub fn argvs(&self) -> &[Argv] {
        &self.argvs
    }

    /// One [`Submit`] per command, in index order.
    pub fn submits(&self) -> Vec<Submit> {
        self.argvs
            .iter()
            .map(|argv| {
                let mut submit = Submit::new(argv.clone(), self.cwd.clone())
                    .with_env(self.env.clone())
                    .with_cpus(self.cpus)
                    .with_threads(self.threads);
                if let Some(label) = &self.label {
                    submit = submit.with_label(label);
                }
                if let Some(session) = &self.session {
                    submit = submit.with_session(session);
                }
                if let Some(provenance) = &self.provenance {
                    submit = submit.with_provenance(provenance.clone());
                }
                submit
            })
            .collect()
    }
}

/// Which jobs to list.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Status {
    target: Option<Target>,
    session: Option<String>,
}

impl Status {
    /// Every job of every session.
    pub fn all() -> Self {
        Self::default()
    }

    /// Only `target`.
    #[must_use]
    pub fn of(mut self, target: Target) -> Self {
        self.target = Some(target);
        self
    }

    /// Only the jobs of `session`.
    #[must_use]
    pub fn in_session(mut self, session: impl Into<String>) -> Self {
        self.session = Some(session.into());
        self
    }

    /// The job or sweep to list, if only one.
    pub fn target(&self) -> Option<&Target> {
        self.target.as_ref()
    }

    /// The session to list, if only one.
    pub fn session(&self) -> Option<&str> {
        self.session.as_deref()
    }
}

/// Jobs to wait for. A wait ends when every job is final or stale, since a
/// stale job only changes when it is resubmitted.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Wait {
    targets: Vec<Target>,
    timeout_ms: Option<u64>,
}

impl Wait {
    /// Waits, without a time limit, until every job of `targets` is final or stale.
    pub fn new(targets: Vec<Target>) -> Self {
        Self {
            targets,
            timeout_ms: None,
        }
    }

    /// Returns after `timeout` even if some jobs are not final, rounded down
    /// to milliseconds.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout_ms = Some(u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX));
        self
    }

    /// The jobs and sweeps to wait for.
    pub fn targets(&self) -> &[Target] {
        &self.targets
    }

    /// How long to wait at most.
    pub fn timeout(&self) -> Option<Duration> {
        self.timeout_ms.map(Duration::from_millis)
    }
}

/// Jobs to cancel.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Cancel {
    targets: Vec<Target>,
}

impl Cancel {
    /// Cancels every job of `targets`.
    pub fn new(targets: Vec<Target>) -> Self {
        Self { targets }
    }

    /// The jobs and sweeps to cancel.
    pub fn targets(&self) -> &[Target] {
        &self.targets
    }
}

/// Queued jobs to hold back from starting.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Pause {
    targets: Vec<Target>,
}

impl Pause {
    /// Pauses every job of `targets`.
    pub fn new(targets: Vec<Target>) -> Self {
        Self { targets }
    }

    /// The jobs and sweeps to pause.
    pub fn targets(&self) -> &[Target] {
        &self.targets
    }
}

/// Paused jobs to queue again.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Resume {
    targets: Vec<Target>,
}

impl Resume {
    /// Resumes every job of `targets`.
    pub fn new(targets: Vec<Target>) -> Self {
        Self { targets }
    }

    /// The jobs and sweeps to resume.
    pub fn targets(&self) -> &[Target] {
        &self.targets
    }
}

/// Stale jobs to queue again, with the environment captured anew by the
/// client.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Resubmit {
    targets: Vec<Target>,
    all_stale: bool,
    env: BTreeMap<String, String>,
    #[serde(default)]
    provenance: Option<Provenance>,
}

impl Resubmit {
    /// Queues the stale jobs of `targets` again with `env`.
    pub fn new(targets: Vec<Target>, env: BTreeMap<String, String>) -> Self {
        Self {
            targets,
            all_stale: false,
            env,
            provenance: None,
        }
    }

    /// Queues every stale job again with `env`.
    pub fn all_stale(env: BTreeMap<String, String>) -> Self {
        Self {
            targets: Vec::new(),
            all_stale: true,
            env,
            provenance: None,
        }
    }

    /// What the client captured of the new environment. Only its environment
    /// is used: the daemon records which hashed variables differ from the
    /// submission.
    #[must_use]
    pub fn with_provenance(mut self, provenance: Provenance) -> Self {
        self.provenance = Some(provenance);
        self
    }

    /// The jobs and sweeps named.
    pub fn targets(&self) -> &[Target] {
        &self.targets
    }

    /// Whether every stale job is meant, rather than [`Resubmit::targets`].
    pub fn is_all_stale(&self) -> bool {
        self.all_stale
    }

    /// The environment the jobs run with.
    pub fn env(&self) -> &BTreeMap<String, String> {
        &self.env
    }

    /// The new environment as it is recorded.
    pub fn provenance(&self) -> Option<&Provenance> {
        self.provenance.as_ref()
    }
}

/// The job whose record to show.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Show {
    target: Target,
}

impl Show {
    /// Shows `target`, which names one job.
    pub fn new(target: Target) -> Self {
        Self { target }
    }

    /// The job.
    pub fn target(&self) -> &Target {
        &self.target
    }
}

/// One of a job's two output streams.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogStream {
    /// Standard output.
    #[default]
    Stdout,
    /// Standard error.
    Stderr,
}

/// Which part of a log to read.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogRange {
    /// The last lines.
    Tail(u64),
    /// Everything from this byte on.
    Offset(u64),
}

/// Part of a job's output to read.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Logs {
    target: Target,
    stream: LogStream,
    range: LogRange,
}

impl Logs {
    /// The whole standard output of `target`, which names one job.
    pub fn new(target: Target) -> Self {
        Self {
            target,
            stream: LogStream::Stdout,
            range: LogRange::Offset(0),
        }
    }

    /// Reads `stream` instead.
    #[must_use]
    pub fn with_stream(mut self, stream: LogStream) -> Self {
        self.stream = stream;
        self
    }

    /// Reads only `range`.
    #[must_use]
    pub fn with_range(mut self, range: LogRange) -> Self {
        self.range = range;
        self
    }

    /// The job.
    pub fn target(&self) -> &Target {
        &self.target
    }

    /// The stream.
    pub fn stream(&self) -> LogStream {
        self.stream
    }

    /// The part to read.
    pub fn range(&self) -> LogRange {
        self.range
    }
}

/// Finished jobs to delete, with their directories.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Clean {
    targets: Vec<Target>,
    older_than_ms: Option<u64>,
}

impl Clean {
    /// Every finished job.
    pub fn all() -> Self {
        Self::default()
    }

    /// The finished jobs of `targets`; the daemon refuses the request if one
    /// of them is not final.
    pub fn of(targets: Vec<Target>) -> Self {
        Self {
            targets,
            older_than_ms: None,
        }
    }

    /// Only jobs that ended at least `age` ago, rounded down to milliseconds.
    #[must_use]
    pub fn older_than(mut self, age: Duration) -> Self {
        self.older_than_ms = Some(u64::try_from(age.as_millis()).unwrap_or(u64::MAX));
        self
    }

    /// The jobs and sweeps named; none means every finished job.
    pub fn targets(&self) -> &[Target] {
        &self.targets
    }

    /// The least time since a job ended.
    pub fn older_than_age(&self) -> Option<Duration> {
        self.older_than_ms.map(Duration::from_millis)
    }
}

/// Stop the daemon.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Shutdown {
    force: bool,
}

impl Shutdown {
    /// Stops the daemon, unless jobs hold CPUs.
    pub fn new() -> Self {
        Self::default()
    }

    /// Cancels the jobs that hold CPUs first, and waits for them to end.
    #[must_use]
    pub fn forced(mut self) -> Self {
        self.force = true;
        self
    }

    /// Whether running jobs are cancelled.
    pub fn is_forced(&self) -> bool {
        self.force
    }
}
