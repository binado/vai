use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{Argv, JobId, JobState, ParseError, Provenance, Submit, SweepJob, SweepName, Threads};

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    provenance: Option<Box<Provenance>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    checkout_changed_before_start: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sweep: Option<SweepName>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    index: Option<usize>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    // Boxed so that a record, and every response holding one, stays small.
    rusage: Option<Box<Rusage>>,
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
            provenance: submit.provenance().cloned().map(Box::new),
            checkout_changed_before_start: None,
            sweep: None,
            index: None,
            state: JobState::Queued,
            submitted_ms,
            started_ms: None,
            ended_ms: None,
            process: None,
            exit: None,
            rusage: None,
            env_set: BTreeMap::new(),
        }
    }

    /// Makes the job a member of a sweep: `job` names the sweep and the
    /// job's index in it, counting from 0.
    #[must_use]
    pub fn in_sweep(mut self, job: SweepJob) -> Self {
        self.index = Some(job.index());
        self.sweep = Some(job.sweep().clone());
        self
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

    /// Where it came from: its environment (values outside the allowlist as
    /// hashes) and its checkout at submission.
    pub fn provenance(&self) -> Option<&Provenance> {
        self.provenance.as_deref()
    }

    /// The sweep it belongs to, if any.
    pub fn sweep(&self) -> Option<&SweepName> {
        self.sweep.as_ref()
    }

    /// Its position in its sweep, counting from 0; present exactly when
    /// [`JobRecord::sweep`] is.
    pub fn index(&self) -> Option<usize> {
        self.index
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

    /// What its process used, when it was spawned, ended and was reaped by
    /// the daemon that ran it. A job that could not start, was cancelled
    /// before it started, or was lost has none.
    pub fn rusage(&self) -> Option<Rusage> {
        self.rusage.as_deref().copied()
    }

    /// The environment variables vai set for it, on top of the submitted
    /// environment. Empty until it is spawned.
    pub fn env_set(&self) -> &BTreeMap<String, String> {
        &self.env_set
    }

    /// Whether the checkout differed (`HEAD` or the dirty flag) when the job
    /// started from what it was at submission. Set only for a job that has a
    /// checkout at submission and started; `None` before that.
    pub fn checkout_changed_before_start(&self) -> Option<bool> {
        self.checkout_changed_before_start
    }

    /// Records, for a running job that was not spawned yet, whether its
    /// checkout changed since submission.
    ///
    /// # Errors
    ///
    /// [`TransitionError`] unless it is running with no process, has a
    /// checkout at submission, and was not checked yet.
    pub fn record_checkout_check(&mut self, changed: bool) -> Result<(), TransitionError> {
        self.allow(JobState::Running, &[JobState::Running])?;
        let has_checkout = self
            .provenance
            .as_deref()
            .is_some_and(|p| p.checkout_at_submission().is_some());
        if self.process.is_some() || !has_checkout || self.checkout_changed_before_start.is_some() {
            return Err(self.refuse(JobState::Running));
        }
        self.checkout_changed_before_start = Some(changed);
        Ok(())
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

    /// Queues a stale job again. `resubmitted` is what the client captured
    /// of the new environment; the record keeps the provenance of the
    /// submission and notes which hashed variables changed since.
    ///
    /// # Errors
    ///
    /// [`TransitionError`] unless it is stale.
    pub fn requeue(&mut self, resubmitted: Option<&Provenance>) -> Result<(), TransitionError> {
        self.allow(JobState::Queued, &[JobState::Stale])?;
        if let Some(provenance) = self.provenance.as_deref_mut() {
            provenance.resubmitted(resubmitted);
        }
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
        self.end_with_usage(to, now_ms, exit, None)
    }

    /// Like [`JobRecord::end`], also recording what the process used.
    ///
    /// # Errors
    ///
    /// The errors of [`JobRecord::end`], and [`TransitionError::Usage`] when
    /// `rusage` is given for a job that was never spawned or that ended as
    /// lost.
    pub fn end_with_usage(
        &mut self,
        to: JobState,
        now_ms: u64,
        exit: Option<Exit>,
        rusage: Option<Rusage>,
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
        if rusage.is_some() && !usage_fits(to, self.process.is_some()) {
            return Err(TransitionError::Usage { id: self.id, to });
        }
        self.state = to;
        self.ended_ms = Some(now_ms);
        self.exit = exit;
        self.rusage = rusage.map(Box::new);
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
        if self.sweep.is_some() != self.index.is_some() {
            return Some("a job has a sweep exactly when it has an index in it".to_owned());
        }
        let unstarted = self.started_ms.is_none()
            && self.process.is_none()
            && self.ended_ms.is_none()
            && self.exit.is_none()
            && self.rusage.is_none();
        if self.process.is_none() && !self.env_set.is_empty() {
            return Some("a job without a process has no environment set".to_owned());
        }
        if self.checkout_changed_before_start.is_some() {
            let has_checkout = self
                .provenance
                .as_deref()
                .is_some_and(|p| p.checkout_at_submission().is_some());
            if !has_checkout {
                return Some("only a job with a checkout at submission has it checked".to_owned());
            }
            if matches!(state, JobState::Queued | JobState::Paused | JobState::Stale) {
                return Some(format!("a {state} job has not started to be checked"));
            }
        }
        match state {
            JobState::Queued | JobState::Paused | JobState::Stale if !unstarted => {
                Some(format!("a {state} job has not started, ended or exited"))
            }
            JobState::Running | JobState::Orphaned
                if self.ended_ms.is_some()
                    || self.exit.is_some()
                    || self.rusage.is_some()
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
        .or_else(|| {
            (self.rusage.is_some() && !usage_fits(state, self.process.is_some()))
                .then(|| format!("a {state} job has no resource usage to record"))
        })
    }
}

/// Whether a job that ended in `state`, spawned or not, can have a recorded
/// resource usage: only one whose process the daemon reaped.
fn usage_fits(state: JobState, spawned: bool) -> bool {
    spawned
        && matches!(
            state,
            JobState::Succeeded | JobState::Failed | JobState::Cancelled
        )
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

    /// The job has no resource usage to record.
    #[error("job {id} cannot end as {to} with a resource usage")]
    Usage {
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
    #[serde(default)]
    provenance: Option<Box<Provenance>>,
    #[serde(default)]
    checkout_changed_before_start: Option<bool>,
    #[serde(default)]
    sweep: Option<SweepName>,
    #[serde(default)]
    index: Option<usize>,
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
    rusage: Option<Box<Rusage>>,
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
            provenance: raw.provenance,
            checkout_changed_before_start: raw.checkout_changed_before_start,
            sweep: raw.sweep,
            index: raw.index,
            state: raw.state,
            submitted_ms: raw.submitted_ms,
            started_ms: raw.started_ms,
            ended_ms: raw.ended_ms,
            process: raw.process,
            exit: raw.exit,
            rusage: raw.rusage,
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

/// What a job's process used, as the operating system reported it when the
/// daemon reaped the process. It covers the descendants the process waited
/// for, not those it left behind.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Rusage {
    max_rss_bytes: u64,
    user_us: u64,
    system_us: u64,
}

impl Rusage {
    /// A peak resident set size of `max_rss_bytes` bytes, and `user_us` and
    /// `system_us` microseconds of CPU time spent in user and kernel mode.
    pub fn new(max_rss_bytes: u64, user_us: u64, system_us: u64) -> Self {
        Self {
            max_rss_bytes,
            user_us,
            system_us,
        }
    }

    /// The peak resident set size, in bytes.
    pub fn max_rss_bytes(&self) -> u64 {
        self.max_rss_bytes
    }

    /// The CPU time spent in user mode, in microseconds.
    pub fn user_us(&self) -> u64 {
        self.user_us
    }

    /// The CPU time spent in kernel mode, in microseconds.
    pub fn system_us(&self) -> u64 {
        self.system_us
    }
}
