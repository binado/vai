use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{Argv, Argvs, ArrayName, Provenance, Target, Threads};

/// What a client asks the daemon, one per line on the socket.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Request {
    /// Queue a job.
    Submit(Submit),
    /// Start a single job even when the CPU budget is full.
    SubmitOversubscribed(Submit),
    /// Queue an array: several jobs under one name.
    SubmitArray(SubmitArray),
    /// List jobs.
    Status(Status),
    /// Wait for jobs to reach a final state.
    Wait(Wait),
    /// Cancel jobs.
    Cancel(Cancel),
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

fn one_cpu() -> NonZeroU32 {
    NonZeroU32::MIN
}

/// A job to queue, with what the client captured when it was submitted.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Submit {
    /// The command.
    pub argv: Argv,
    /// The directory it runs in.
    pub cwd: PathBuf,
    /// The full environment it runs with.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// How many CPUs it reserves.
    #[serde(default = "one_cpu")]
    pub cpus: NonZeroU32,
    /// How its thread variables are set.
    #[serde(default)]
    pub threads: Threads,
    /// Free text shown next to the job.
    #[serde(default)]
    pub label: Option<String>,
    /// The session that submits the job.
    #[serde(default)]
    pub session: Option<String>,
    /// Where the job comes from, as the client captured it.
    #[serde(default)]
    pub provenance: Option<Provenance>,
}

impl Submit {
    /// Runs `argv` in `cwd` with an empty environment, one CPU and
    /// [`Threads::Auto`].
    pub fn new(argv: Argv, cwd: PathBuf) -> Self {
        Self {
            argv,
            cwd,
            env: BTreeMap::new(),
            cpus: one_cpu(),
            threads: Threads::Auto,
            label: None,
            session: None,
            provenance: None,
        }
    }
}

/// The jobs of an array to queue, which share what the client captured when
/// it submitted them.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SubmitArray {
    /// The array's name.
    pub name: ArrayName,
    /// The commands, in index order.
    pub argvs: Argvs,
    /// The directory every job runs in.
    pub cwd: PathBuf,
    /// The full environment every job runs with.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// How many CPUs each job reserves.
    #[serde(default = "one_cpu")]
    pub cpus: NonZeroU32,
    /// How each job's thread variables are set.
    #[serde(default)]
    pub threads: Threads,
    /// Free text shown next to every job.
    #[serde(default)]
    pub label: Option<String>,
    /// The session that submits the jobs.
    #[serde(default)]
    pub session: Option<String>,
    /// What the client captured at submission, shared by every job.
    #[serde(default)]
    pub provenance: Option<Provenance>,
}

impl SubmitArray {
    /// One [`Submit`] per command, in index order.
    pub fn submits(&self) -> Vec<Submit> {
        self.argvs
            .iter()
            .map(|argv| Submit {
                argv: argv.clone(),
                cwd: self.cwd.clone(),
                env: self.env.clone(),
                cpus: self.cpus,
                threads: self.threads,
                label: self.label.clone(),
                session: self.session.clone(),
                provenance: self.provenance.clone(),
            })
            .collect()
    }
}

/// Which jobs to list.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Status {
    /// Only this job or array, if set.
    #[serde(default)]
    pub target: Option<Target>,
    /// Only the jobs of this session, if set.
    #[serde(default)]
    pub session: Option<String>,
}

/// Jobs to wait for. A wait ends when every job is final or stale, since a
/// stale job only changes when it is resubmitted.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Wait {
    /// The jobs and arrays to wait for.
    pub targets: Vec<Target>,
    /// Returns after this many milliseconds even if some jobs are not final;
    /// no limit when unset.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

/// Jobs to cancel.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Cancel {
    /// The jobs and arrays to cancel.
    pub targets: Vec<Target>,
}

/// Stale jobs to queue again, with the environment captured anew by the
/// client.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Resubmit {
    /// The jobs and arrays named.
    #[serde(default)]
    pub targets: Vec<Target>,
    /// Whether every stale job is meant, rather than `targets`.
    #[serde(default)]
    pub all_stale: bool,
    /// The environment the jobs run with.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

/// The job whose record to show.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Show {
    /// The job; it must name one job.
    pub target: Target,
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

impl Default for LogRange {
    /// The whole log.
    fn default() -> Self {
        Self::Offset(0)
    }
}

/// Part of a job's output to read.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Logs {
    /// The job; it must name one job.
    pub target: Target,
    /// The stream.
    #[serde(default)]
    pub stream: LogStream,
    /// The part to read.
    #[serde(default)]
    pub range: LogRange,
}

impl Logs {
    /// The whole standard output of `target`.
    pub fn new(target: Target) -> Self {
        Self {
            target,
            stream: LogStream::default(),
            range: LogRange::default(),
        }
    }
}

/// Finished jobs to delete, with their directories.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Clean {
    /// The jobs and arrays named; none means every finished job. The daemon
    /// refuses the request if a named job is not final.
    #[serde(default)]
    pub targets: Vec<Target>,
    /// Only jobs that ended at least this many milliseconds ago.
    #[serde(default)]
    pub older_than_ms: Option<u64>,
}

/// Stop the daemon.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Shutdown {
    /// Cancel the jobs that hold CPUs first, and wait for them to end;
    /// otherwise the daemon refuses while any job holds CPUs.
    #[serde(default)]
    pub force: bool,
}
