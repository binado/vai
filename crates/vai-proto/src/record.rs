use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{Argv, JobId, JobState, ParseError, Submit, Threads};

/// Everything recorded about a job: its `meta.json` on disk, and what the
/// daemon answers about it. Times are milliseconds since the Unix epoch.
///
/// The submitted environment is not part of it: it is kept in memory only.
///
/// Its state moves only through the transition methods, and a record read
/// from disk or from the socket is refused when its fields contradict its
/// state.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawRecord")]
pub struct JobRecord {
    id: JobId,
    argv: Argv,
    cwd: PathBuf,
    cpus: NonZeroU32,
    threads: Threads,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session: Option<String>,
    state: JobState,
    submitted_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    started_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ended_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    process: Option<Process>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exit: Option<Exit>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    env_set: BTreeMap<String, String>,
}

impl JobRecord {
    /// A queued job `id`, as `submit` asked for it at `submitted_ms`.
    pub fn queued(id: JobId, submit: &Submit, submitted_ms: u64) -> Self {
        Self {
            id,
            argv: submit.argv().clone(),
            cwd: submit.cwd().to_owned(),
            cpus: submit.cpus(),
            threads: submit.threads(),
            label: submit.label().map(str::to_owned),
            session: submit.session().map(str::to_owned),
            state: JobState::Queued,
            submitted_ms,
            started_ms: None,
            ended_ms: None,
            process: None,
            exit: None,
            env_set: BTreeMap::new(),
        }
    }

    /// The job's id.
    pub fn id(&self) -> JobId {
        self.id
    }

    /// The command.
    pub fn argv(&self) -> &Argv {
        &self.argv
    }

    /// The directory it runs in.
    pub fn cwd(&self) -> &Path {
        &self.cwd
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

    /// Where it is in its life.
    pub fn state(&self) -> JobState {
        self.state
    }

    /// When it was submitted.
    pub fn submitted_ms(&self) -> u64 {
        self.submitted_ms
    }

    /// When it started, if it did.
    pub fn started_ms(&self) -> Option<u64> {
        self.started_ms
    }

    /// When it reached a final state, if it did.
    pub fn ended_ms(&self) -> Option<u64> {
        self.ended_ms
    }

    /// The process it runs as, once spawned.
    pub fn process(&self) -> Option<Process> {
        self.process
    }

    /// How its process exited, when that is known.
    pub fn exit(&self) -> Option<Exit> {
        self.exit
    }

    /// The environment variables vai set for it, on top of the submitted
    /// environment. Empty until it is spawned.
    pub fn env_set(&self) -> &BTreeMap<String, String> {
        &self.env_set
    }

    /// Starts a queued job: it holds CPUs from now on, but has no process yet.
    ///
    /// # Errors
    ///
    /// [`TransitionError`] unless it is queued.
    pub fn mark_running(&mut self) -> Result<(), TransitionError> {
        self.allow(JobState::Running, &[JobState::Queued])?;
        self.state = JobState::Running;
        Ok(())
    }

    /// Records that a running job was spawned at `now_ms` as `process`, with
    /// `env_set` the variables vai set for it.
    ///
    /// # Errors
    ///
    /// [`TransitionError`] unless it is running and was not spawned yet.
    pub fn record_spawn(
        &mut self,
        now_ms: u64,
        process: Process,
        env_set: BTreeMap<String, String>,
    ) -> Result<(), TransitionError> {
        self.allow(JobState::Running, &[JobState::Running])?;
        if self.process.is_some() {
            return Err(self.refuse(JobState::Running));
        }
        self.started_ms = Some(now_ms);
        self.process = Some(process);
        self.env_set = env_set;
        Ok(())
    }

    /// Holds a queued job back from starting.
    ///
    /// # Errors
    ///
    /// [`TransitionError`] unless it is queued.
    pub fn pause(&mut self) -> Result<(), TransitionError> {
        self.allow(JobState::Paused, &[JobState::Queued])?;
        self.state = JobState::Paused;
        Ok(())
    }

    /// Queues a paused job again.
    ///
    /// # Errors
    ///
    /// [`TransitionError`] unless it is paused.
    pub fn resume(&mut self) -> Result<(), TransitionError> {
        self.allow(JobState::Queued, &[JobState::Paused])?;
        self.state = JobState::Queued;
        Ok(())
    }

    /// Marks a job that was running when the daemon died, and whose process
    /// is still there, as orphaned.
    ///
    /// # Errors
    ///
    /// [`TransitionError`] unless it is running or orphaned.
    pub fn mark_orphaned(&mut self) -> Result<(), TransitionError> {
        self.allow(JobState::Orphaned, &[JobState::Running, JobState::Orphaned])?;
        self.state = JobState::Orphaned;
        Ok(())
    }

    /// Marks a queued or paused job, whose environment is gone, as stale.
    ///
    /// # Errors
    ///
    /// [`TransitionError`] unless it is queued or paused.
    pub fn mark_stale(&mut self) -> Result<(), TransitionError> {
        self.allow(JobState::Stale, &[JobState::Queued, JobState::Paused])?;
        self.state = JobState::Stale;
        Ok(())
    }

    /// Queues a stale job again.
    ///
    /// # Errors
    ///
    /// [`TransitionError`] unless it is stale.
    pub fn requeue(&mut self) -> Result<(), TransitionError> {
        self.allow(JobState::Queued, &[JobState::Stale])?;
        self.state = JobState::Queued;
        Ok(())
    }

    /// Ends the job in the final state `to` at `now_ms`, with its exit status
    /// when known. Nothing changes when it is refused.
    ///
    /// # Errors
    ///
    /// [`TransitionError`] when `to` is not final, when the job is not in a
    /// state that can end that way (only a cancellation can end a job that
    /// holds no CPUs), or when `exit` does not fit `to`: a succeeded job
    /// exited with status 0, and a lost one has no status.
    pub fn end(
        &mut self,
        to: JobState,
        now_ms: u64,
        exit: Option<Exit>,
    ) -> Result<(), TransitionError> {
        let from: &[JobState] = match to {
            JobState::Cancelled => &[
                JobState::Queued,
                JobState::Paused,
                JobState::Stale,
                JobState::Running,
                JobState::Orphaned,
            ],
            JobState::Succeeded | JobState::Failed | JobState::Lost => {
                &[JobState::Running, JobState::Orphaned]
            }
            _ => &[],
        };
        self.allow(to, from)?;
        if !exit_fits(to, exit) {
            return Err(TransitionError::Exit { id: self.id, to });
        }
        self.state = to;
        self.ended_ms = Some(now_ms);
        self.exit = exit;
        Ok(())
    }

    fn allow(&self, to: JobState, from: &[JobState]) -> Result<(), TransitionError> {
        if from.contains(&self.state) {
            Ok(())
        } else {
            Err(self.refuse(to))
        }
    }

    fn refuse(&self, to: JobState) -> TransitionError {
        TransitionError::Illegal {
            id: self.id,
            from: self.state,
            to,
        }
    }

    /// Why its fields contradict its state, if they do.
    fn contradiction(&self) -> Option<String> {
        let state = self.state;
        let unstarted = self.started_ms.is_none()
            && self.process.is_none()
            && self.ended_ms.is_none()
            && self.exit.is_none();
        if self.process.is_none() && !self.env_set.is_empty() {
            return Some("a job without a process has no environment set".to_owned());
        }
        match state {
            JobState::Queued | JobState::Paused | JobState::Stale if !unstarted => {
                Some(format!("a {state} job has not started, ended or exited"))
            }
            JobState::Running | JobState::Orphaned
                if self.ended_ms.is_some()
                    || self.exit.is_some()
                    || self.started_ms.is_some() != self.process.is_some() =>
            {
                Some(format!(
                    "a {state} job has not ended, and has a start time exactly when it has a process"
                ))
            }
            JobState::Succeeded | JobState::Failed | JobState::Cancelled | JobState::Lost
                if self.ended_ms.is_none() || !exit_fits(state, self.exit) =>
            {
                Some(format!(
                    "a {state} job ended with an exit status that does not fit"
                ))
            }
            _ => None,
        }
    }
}

/// Whether a job that ended in `state` can have exited as `exit`.
fn exit_fits(state: JobState, exit: Option<Exit>) -> bool {
    match state {
        JobState::Succeeded => exit == Some(Exit::Code(0)),
        JobState::Lost => exit.is_none(),
        _ => true,
    }
}

/// A change of state a record refuses.
#[derive(Debug, Error, Clone, Eq, PartialEq)]
#[non_exhaustive]
pub enum TransitionError {
    /// The job is in a state that cannot move that way.
    #[error("job {id} is {from}, so it cannot become {to}")]
    Illegal {
        /// The job.
        id: JobId,
        /// Its state.
        from: JobState,
        /// Where it was asked to go.
        to: JobState,
    },

    /// The exit status does not fit the final state.
    #[error("job {id} cannot end as {to} with that exit status")]
    Exit {
        /// The job.
        id: JobId,
        /// The final state it was asked to end in.
        to: JobState,
    },
}

/// A record as it is read, before its fields are checked against its state.
#[derive(Deserialize)]
struct RawRecord {
    id: JobId,
    argv: Argv,
    cwd: PathBuf,
    cpus: NonZeroU32,
    threads: Threads,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    session: Option<String>,
    state: JobState,
    submitted_ms: u64,
    #[serde(default)]
    started_ms: Option<u64>,
    #[serde(default)]
    ended_ms: Option<u64>,
    #[serde(default)]
    process: Option<Process>,
    #[serde(default)]
    exit: Option<Exit>,
    #[serde(default)]
    env_set: BTreeMap<String, String>,
}

impl TryFrom<RawRecord> for JobRecord {
    type Error = String;

    fn try_from(raw: RawRecord) -> Result<Self, String> {
        let record = Self {
            id: raw.id,
            argv: raw.argv,
            cwd: raw.cwd,
            cpus: raw.cpus,
            threads: raw.threads,
            label: raw.label,
            session: raw.session,
            state: raw.state,
            submitted_ms: raw.submitted_ms,
            started_ms: raw.started_ms,
            ended_ms: raw.ended_ms,
            process: raw.process,
            exit: raw.exit,
            env_set: raw.env_set,
        };
        match record.contradiction() {
            Some(reason) => Err(reason),
            None => Ok(record),
        }
    }
}

/// The process a job runs as: enough to signal it and to recognize it after
/// the daemon restarts.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawProcess")]
pub struct Process {
    pid: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_time: Option<u64>,
}

#[derive(Deserialize)]
struct RawProcess {
    pid: u32,
    #[serde(default)]
    start_time: Option<u64>,
}

impl TryFrom<RawProcess> for Process {
    type Error = ParseError;

    fn try_from(raw: RawProcess) -> Result<Self, ParseError> {
        Self::new(raw.pid, raw.start_time)
    }
}

impl Process {
    /// Process `pid`, which leads its own process group, started at
    /// `start_time` as the operating system reports it, if it could be read.
    ///
    /// # Errors
    ///
    /// [`ParseError::Process`] when `pid` is 0 or too large to be a process
    /// id: signalling it would reach another group than the job's.
    pub fn new(pid: u32, start_time: Option<u64>) -> Result<Self, ParseError> {
        if pid == 0 || i32::try_from(pid).is_err() {
            return Err(ParseError::Process(pid));
        }
        Ok(Self { pid, start_time })
    }

    /// The process id, which is also the id of its process group.
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// When it started, in the operating system's own unit, if it was
    /// known. Only compared with another reading of the same process.
    pub fn start_time(&self) -> Option<u64> {
        self.start_time
    }
}

/// How a process ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Exit {
    /// It exited with this status.
    Code(i32),
    /// It was killed by this signal.
    Signal(i32),
}
