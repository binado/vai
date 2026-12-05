use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

use thiserror::Error;
use vai_proto::{
    Exit, JobId, JobRecord, JobState, Process, Provenance, Rusage, Submit, SweepJob, SweepName,
    Target, TransitionError,
};

/// What the daemon knows about its jobs and its CPU budget.
///
/// [`State::restore`] can leave more CPUs reserved than the capacity, when jobs
/// that outlived the daemon hold more than a smaller new budget; nothing starts
/// until they end.
#[derive(Debug)]
pub struct State {
    capacity: NonZeroU32,
    reserved: u32,
    next_id: JobId,
    jobs: BTreeMap<JobId, Job>,
    queued: BTreeSet<JobId>,
    sweeps: BTreeMap<SweepName, Sweep>,
}

/// A sweep's cap and members. Its jobs are indexed from 0.
#[derive(Debug)]
struct Sweep {
    max_running: NonZeroU32,
    /// Jobs that hold a reservation, orphaned ones included.
    running: u32,
    jobs: BTreeMap<usize, JobId>,
}

impl Sweep {
    fn new(max_running: NonZeroU32) -> Self {
        Self {
            max_running,
            running: 0,
            jobs: BTreeMap::new(),
        }
    }
}

/// One job: its record, and the environment it runs with while the daemon
/// that received it lives.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Job {
    record: JobRecord,
    env: Option<BTreeMap<String, String>>,
}

impl Job {
    /// Everything recorded about it.
    pub fn record(&self) -> &JobRecord {
        &self.record
    }

    /// The CPUs it reserves while it runs.
    pub fn cpus(&self) -> NonZeroU32 {
        self.record.cpus()
    }

    /// Where it is in its life.
    pub fn state(&self) -> JobState {
        self.record.state()
    }

    /// The full environment it runs with. Absent for jobs read back from disk,
    /// which never stored it.
    pub fn env(&self) -> Option<&BTreeMap<String, String>> {
        self.env.as_ref()
    }
}

/// How a job that held a reservation ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum End {
    /// It exited with status 0.
    Succeeded,
    /// It exited otherwise, was killed by a signal, or could not start.
    Failed,
    /// It was cancelled while running.
    Cancelled,
    /// It was orphaned and its process group is gone.
    Lost,
}

impl From<End> for JobState {
    fn from(end: End) -> Self {
        match end {
            End::Succeeded => Self::Succeeded,
            End::Failed => Self::Failed,
            End::Cancelled => Self::Cancelled,
            End::Lost => Self::Lost,
        }
    }
}

/// What cancelling a job did.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cancellation {
    /// It had not started, and is now `Cancelled`.
    Cancelled,
    /// It holds a reservation: signal its process group, then end it with
    /// [`End::Cancelled`] once it exits.
    Signal(Option<Process>),
    /// It was already final; nothing changed.
    AlreadyFinal,
}

/// A change the state refuses.
#[derive(Debug, Error, Clone, Eq, PartialEq)]
#[non_exhaustive]
pub enum StateError {
    /// The job needs more CPUs than the whole budget, so it could never start.
    #[error("the job needs {cpus} CPUs but the budget is {capacity}")]
    TooLarge {
        /// CPUs requested.
        cpus: NonZeroU32,
        /// The whole budget.
        capacity: NonZeroU32,
    },

    /// No job has this id.
    #[error("there is no job {0}")]
    UnknownJob(JobId),

    /// No job or sweep has this name.
    #[error("there is no job or sweep `{0}`")]
    UnknownTarget(Target),

    /// The job holds no reservation, so it cannot end that way.
    #[error("job {id} is {state}, not running")]
    NotRunning {
        /// The job.
        id: JobId,
        /// Its state.
        state: JobState,
    },

    /// Only queued jobs can be paused.
    #[error("job {id} is {state}, not queued")]
    NotQueued {
        /// The job.
        id: JobId,
        /// Its state.
        state: JobState,
    },

    /// Only paused jobs can be resumed.
    #[error("job {id} is {state}, not paused")]
    NotPaused {
        /// The job.
        id: JobId,
        /// Its state.
        state: JobState,
    },

    /// Only stale jobs can be resubmitted.
    #[error("job {id} is {state}, not stale")]
    NotStale {
        /// The job.
        id: JobId,
        /// Its state.
        state: JobState,
    },

    /// A sweep with this name exists already.
    #[error("there is a sweep named `{0}` already")]
    SweepExists(SweepName),

    /// A sweep needs at least one job.
    #[error("a sweep needs at least one job")]
    EmptySweep,

    /// Only final jobs can be forgotten.
    #[error("job {id} is {state}, not finished")]
    NotFinal {
        /// The job.
        id: JobId,
        /// Its state.
        state: JobState,
    },

    /// Every job id has been used.
    #[error("every job id has been used")]
    IdsExhausted,

    /// A record refused the change.
    #[error(transparent)]
    Transition(#[from] TransitionError),
}

impl State {
    /// No jobs, `capacity` CPUs, and ids counting from 1.
    pub fn new(capacity: NonZeroU32) -> Self {
        Self {
            capacity,
            reserved: 0,
            next_id: JobId::new(1),
            jobs: BTreeMap::new(),
            queued: BTreeSet::new(),
            sweeps: BTreeMap::new(),
        }
    }

    /// The state of a daemon starting after another one stopped or died,
    /// rebuilt from the `records` it left and the `next_id` it stored.
    ///
    /// `alive` says whether a recorded process is still the one the job
    /// started. Running jobs whose process is alive become `Orphaned` and
    /// keep their reservation; other running jobs become `Lost`. Queued and
    /// paused jobs become `Stale`, since their environment is gone.
    ///
    /// `sweeps` holds the `max_running` of each sweep, as stored. A job whose
    /// sweep is not listed is not capped. Orphaned sweep jobs count toward
    /// their sweep's cap.
    ///
    /// Returns the state and the ids of the jobs whose record changed.
    pub fn restore(
        capacity: NonZeroU32,
        sweeps: impl IntoIterator<Item = (SweepName, NonZeroU32)>,
        records: impl IntoIterator<Item = JobRecord>,
        next_id: JobId,
        now_ms: u64,
        mut alive: impl FnMut(&Process) -> bool,
    ) -> (Self, Vec<JobId>) {
        let mut state = Self::new(capacity);
        state.next_id = next_id;
        for (name, max_running) in sweeps {
            state.sweeps.insert(name, Sweep::new(max_running));
        }
        let mut changed = Vec::new();
        for mut record in records {
            let id = record.id();
            let before = record.state();
            let moved = match before {
                JobState::Running | JobState::Orphaned => {
                    if record.process().is_some_and(|process| alive(&process)) {
                        record.mark_orphaned()
                    } else {
                        record.end(JobState::Lost, now_ms, None)
                    }
                }
                JobState::Queued | JobState::Paused => record.mark_stale(),
                _ => Ok(()),
            };
            moved.expect("the state of a restored record can make this move");
            if record.state() != before {
                changed.push(id);
            }
            if id >= state.next_id {
                state.next_id = id.next().unwrap_or(id);
            }
            state.jobs.insert(id, Job { record, env: None });
        }
        for job in state.jobs.values() {
            let record = job.record();
            if let (Some(name), Some(index)) = (record.sweep(), record.index()) {
                let sweep = state
                    .sweeps
                    .entry(name.clone())
                    .or_insert_with(|| Sweep::new(NonZeroU32::MAX));
                sweep.jobs.insert(index, record.id());
                if record.state().holds_reservation() {
                    sweep.running += 1;
                }
            }
        }
        state.reserved = state
            .jobs
            .values()
            .filter(|job| job.state().holds_reservation())
            .fold(0, |sum, job| sum.saturating_add(job.cpus().get()));
        (state, changed)
    }

    /// The whole CPU budget.
    pub fn capacity(&self) -> NonZeroU32 {
        self.capacity
    }

    /// The CPUs no job holds.
    pub fn free_cpus(&self) -> u32 {
        self.capacity.get().saturating_sub(self.reserved)
    }

    /// The id the next submitted job gets.
    pub fn next_id(&self) -> JobId {
        self.next_id
    }

    /// Queues the job `submit` describes, submitted at `now_ms`.
    ///
    /// # Errors
    ///
    /// [`StateError::TooLarge`] when it needs more CPUs than the capacity.
    pub fn submit(&mut self, submit: &Submit, now_ms: u64) -> Result<JobId, StateError> {
        self.check_fits(submit.cpus())?;
        let id = self.next_id;
        self.next_id = id.next().ok_or(StateError::IdsExhausted)?;
        self.jobs.insert(
            id,
            Job {
                record: JobRecord::queued(id, submit, now_ms),
                env: Some(submit.env().clone()),
            },
        );
        self.queued.insert(id);
        Ok(id)
    }

    /// Queues the jobs `submits` as the sweep `name`, in order: the job at
    /// position `i` has index `i`. At most `max_running` of them hold a
    /// reservation at once. Nothing is queued when it fails.
    ///
    /// # Errors
    ///
    /// [`StateError::EmptySweep`], [`StateError::SweepExists`] (even when
    /// every job of the earlier sweep is final), [`StateError::TooLarge`] for
    /// the first job that needs more CPUs than the capacity, or
    /// [`StateError::IdsExhausted`].
    pub fn submit_sweep(
        &mut self,
        name: &SweepName,
        max_running: NonZeroU32,
        submits: &[Submit],
        now_ms: u64,
    ) -> Result<Vec<JobId>, StateError> {
        if submits.is_empty() {
            return Err(StateError::EmptySweep);
        }
        if self.sweeps.contains_key(name) {
            return Err(StateError::SweepExists(name.clone()));
        }
        for submit in submits {
            self.check_fits(submit.cpus())?;
        }
        let mut next = self.next_id;
        let mut ids = Vec::with_capacity(submits.len());
        for _ in submits {
            ids.push(next);
            next = next.next().ok_or(StateError::IdsExhausted)?;
        }
        let mut sweep = Sweep::new(max_running);
        for (index, (submit, id)) in submits.iter().zip(&ids).enumerate() {
            let record =
                JobRecord::queued(*id, submit, now_ms).in_sweep(SweepJob::new(name.clone(), index));
            self.jobs.insert(
                *id,
                Job {
                    record,
                    env: Some(submit.env().clone()),
                },
            );
            self.queued.insert(*id);
            sweep.jobs.insert(index, *id);
        }
        self.next_id = next;
        self.sweeps.insert(name.clone(), sweep);
        Ok(ids)
    }

    /// The job `id`.
    pub fn job(&self, id: JobId) -> Option<&Job> {
        self.jobs.get(&id)
    }

    /// Every job, by id.
    pub fn jobs(&self) -> impl Iterator<Item = &Job> + '_ {
        self.jobs.values()
    }

    /// The jobs of `session`, or of every session, stale jobs first and
    /// then by id.
    pub fn list(&self, session: Option<&str>) -> Vec<&JobRecord> {
        let mut records: Vec<_> = self
            .jobs
            .values()
            .map(Job::record)
            .filter(|record| session.is_none_or(|session| record.session() == Some(session)))
            .collect();
        records.sort_by_key(|record| (record.state() != JobState::Stale, record.id()));
        records
    }

    /// The jobs `target` names.
    ///
    /// # Errors
    ///
    /// [`StateError::UnknownTarget`] when no job or sweep matches. A sweep
    /// resolves to its jobs in index order.
    pub fn resolve(&self, target: &Target) -> Result<Vec<JobId>, StateError> {
        let found = match target {
            Target::Job(id) => self.jobs.contains_key(id).then(|| vec![*id]),
            Target::SweepJob(job) => self
                .sweeps
                .get(job.sweep())
                .and_then(|sweep| sweep.jobs.get(&job.index()))
                .map(|id| vec![*id]),
            Target::Sweep(name) => self
                .sweeps
                .get(name)
                .map(|sweep| sweep.jobs.values().copied().collect()),
        };
        found.ok_or_else(|| StateError::UnknownTarget(target.clone()))
    }

    /// Records that the running job `id` was spawned at `now_ms` as `process`,
    /// with `env_set` the variables vai set for it.
    ///
    /// # Errors
    ///
    /// [`StateError::UnknownJob`], or [`StateError::NotRunning`].
    pub fn spawned(
        &mut self,
        id: JobId,
        process: Process,
        env_set: BTreeMap<String, String>,
        now_ms: u64,
    ) -> Result<(), StateError> {
        let job = self.jobs.get_mut(&id).ok_or(StateError::UnknownJob(id))?;
        if job.state() != JobState::Running {
            return Err(StateError::NotRunning {
                id,
                state: job.state(),
            });
        }
        job.record.record_spawn(now_ms, process, env_set)?;
        Ok(())
    }

    /// Records whether the checkout of the running job `id`, which was not
    /// spawned yet, changed since it was submitted.
    ///
    /// # Errors
    ///
    /// [`StateError::UnknownJob`], or [`StateError::Transition`] unless it is
    /// running, unspawned, has a checkout at submission and was not checked.
    pub fn checkout_checked(&mut self, id: JobId, changed: bool) -> Result<(), StateError> {
        let job = self.jobs.get_mut(&id).ok_or(StateError::UnknownJob(id))?;
        job.record.record_checkout_check(changed)?;
        Ok(())
    }

    /// Ends a running or orphaned job at `now_ms` and releases its
    /// reservation.
    ///
    /// # Errors
    ///
    /// [`StateError::UnknownJob`], or [`StateError::NotRunning`] when the job
    /// holds no reservation.
    pub fn finish(
        &mut self,
        id: JobId,
        end: End,
        exit: Option<Exit>,
        rusage: Option<Rusage>,
        now_ms: u64,
    ) -> Result<(), StateError> {
        let job = self.jobs.get_mut(&id).ok_or(StateError::UnknownJob(id))?;
        if !job.state().holds_reservation() {
            return Err(StateError::NotRunning {
                id,
                state: job.state(),
            });
        }
        job.record
            .end_with_usage(end.into(), now_ms, exit, rusage)?;
        job.env = None;
        self.reserved -= job.cpus().get();
        if let Some(sweep) = job
            .record
            .sweep()
            .and_then(|name| self.sweeps.get_mut(name))
        {
            sweep.running -= 1;
        }
        Ok(())
    }

    /// Cancels the job `id` at `now_ms`. A job that has not started is
    /// cancelled at once; a job that holds a reservation keeps it until its
    /// process group is gone.
    ///
    /// # Errors
    ///
    /// [`StateError::UnknownJob`].
    pub fn cancel(&mut self, id: JobId, now_ms: u64) -> Result<Cancellation, StateError> {
        let job = self.jobs.get_mut(&id).ok_or(StateError::UnknownJob(id))?;
        let state = job.state();
        if state.is_final() {
            return Ok(Cancellation::AlreadyFinal);
        }
        if state.holds_reservation() {
            return Ok(Cancellation::Signal(job.record.process()));
        }
        job.record.end(JobState::Cancelled, now_ms, None)?;
        job.env = None;
        self.queued.remove(&id);
        Ok(Cancellation::Cancelled)
    }

    /// Whether the queued job `id` can be paused, which [`State::pause`] does
    /// without failing.
    ///
    /// # Errors
    ///
    /// [`StateError::UnknownJob`], or [`StateError::NotQueued`].
    pub fn check_pause(&self, id: JobId) -> Result<(), StateError> {
        let job = self.jobs.get(&id).ok_or(StateError::UnknownJob(id))?;
        if job.state() != JobState::Queued {
            return Err(StateError::NotQueued {
                id,
                state: job.state(),
            });
        }
        Ok(())
    }

    /// Holds the queued job `id` back from starting until it is resumed.
    ///
    /// # Errors
    ///
    /// The errors of [`State::check_pause`].
    pub fn pause(&mut self, id: JobId) -> Result<(), StateError> {
        self.check_pause(id)?;
        let job = self.jobs.get_mut(&id).ok_or(StateError::UnknownJob(id))?;
        job.record.pause()?;
        self.queued.remove(&id);
        Ok(())
    }

    /// Whether the paused job `id` can be queued again, which
    /// [`State::resume`] does without failing.
    ///
    /// # Errors
    ///
    /// [`StateError::UnknownJob`], or [`StateError::NotPaused`].
    pub fn check_resume(&self, id: JobId) -> Result<(), StateError> {
        let job = self.jobs.get(&id).ok_or(StateError::UnknownJob(id))?;
        if job.state() != JobState::Paused {
            return Err(StateError::NotPaused {
                id,
                state: job.state(),
            });
        }
        Ok(())
    }

    /// Queues the paused job `id` again, at its place in submit order.
    ///
    /// # Errors
    ///
    /// The errors of [`State::check_resume`].
    pub fn resume(&mut self, id: JobId) -> Result<(), StateError> {
        self.check_resume(id)?;
        let job = self.jobs.get_mut(&id).ok_or(StateError::UnknownJob(id))?;
        job.record.resume()?;
        self.queued.insert(id);
        Ok(())
    }

    /// Whether the stale job `id` can be queued again, which
    /// [`State::resubmit`] does without failing.
    ///
    /// # Errors
    ///
    /// [`StateError::UnknownJob`], [`StateError::NotStale`], or
    /// [`StateError::TooLarge`] when the budget shrank below what it needs.
    pub fn check_resubmit(&self, id: JobId) -> Result<(), StateError> {
        let job = self.jobs.get(&id).ok_or(StateError::UnknownJob(id))?;
        if job.state() != JobState::Stale {
            return Err(StateError::NotStale {
                id,
                state: job.state(),
            });
        }
        self.check_fits(job.cpus())
    }

    /// Queues the stale job `id` again, to run with `env`, which the client
    /// recorded as `provenance`.
    ///
    /// # Errors
    ///
    /// The errors of [`State::check_resubmit`].
    pub fn resubmit(
        &mut self,
        id: JobId,
        env: BTreeMap<String, String>,
        provenance: Option<&Provenance>,
    ) -> Result<(), StateError> {
        self.check_resubmit(id)?;
        let job = self.jobs.get_mut(&id).ok_or(StateError::UnknownJob(id))?;
        job.record.requeue(provenance)?;
        job.env = Some(env);
        self.queued.insert(id);
        Ok(())
    }

    /// The final jobs that ended at least `older_than_ms` before `now_ms`, or
    /// every final job, by id.
    pub fn finished(&self, older_than_ms: Option<u64>, now_ms: u64) -> Vec<JobId> {
        let cutoff = now_ms.saturating_sub(older_than_ms.unwrap_or(0));
        self.jobs
            .values()
            .filter(|job| {
                job.state().is_final()
                    && (older_than_ms.is_none()
                        || job.record.ended_ms().is_some_and(|ended| ended <= cutoff))
            })
            .map(|job| job.record.id())
            .collect()
    }

    /// Forgets the final jobs `ids`. Their ids are not reused. A sweep that
    /// loses its last job is forgotten too, and its name returned.
    ///
    /// # Errors
    ///
    /// [`StateError::UnknownJob`], or [`StateError::NotFinal`] for the first
    /// job that is not final; nothing is forgotten then.
    pub fn forget(&mut self, ids: &[JobId]) -> Result<Vec<SweepName>, StateError> {
        for id in ids {
            let job = self.jobs.get(id).ok_or(StateError::UnknownJob(*id))?;
            if !job.state().is_final() {
                return Err(StateError::NotFinal {
                    id: *id,
                    state: job.state(),
                });
            }
        }
        let mut gone = Vec::new();
        for id in ids {
            let Some(job) = self.jobs.remove(id) else {
                continue;
            };
            if let (Some(name), Some(index)) = (job.record.sweep(), job.record.index())
                && let Some(sweep) = self.sweeps.get_mut(name)
            {
                sweep.jobs.remove(&index);
                if sweep.jobs.is_empty() {
                    self.sweeps.remove(name);
                    gone.push(name.clone());
                }
            }
        }
        Ok(gone)
    }

    /// Forgets the queued job `id`, which was just submitted and could not be
    /// stored. Its id is not reused. A sweep that loses its last job is
    /// forgotten too, so its name can be submitted again.
    pub(crate) fn withdraw(&mut self, id: JobId) {
        let Some(job) = self.jobs.get(&id) else {
            return;
        };
        if job.state() != JobState::Queued {
            return;
        }
        if let (Some(name), Some(index)) = (job.record.sweep(), job.record.index())
            && let Some(sweep) = self.sweeps.get_mut(name)
        {
            sweep.jobs.remove(&index);
            if sweep.jobs.is_empty() {
                self.sweeps.remove(name);
            }
        }
        self.jobs.remove(&id);
        self.queued.remove(&id);
    }

    fn check_fits(&self, cpus: NonZeroU32) -> Result<(), StateError> {
        if cpus > self.capacity {
            return Err(StateError::TooLarge {
                cpus,
                capacity: self.capacity,
            });
        }
        Ok(())
    }

    /// The queued jobs in submit order, with the CPUs each needs and the
    /// sweep it belongs to.
    pub(crate) fn queued(
        &self,
    ) -> impl Iterator<Item = (JobId, NonZeroU32, Option<&SweepName>)> + '_ {
        self.queued.iter().map(|id| {
            let record = self.jobs[id].record();
            (*id, record.cpus(), record.sweep())
        })
    }

    /// How many more jobs of `sweep` may hold a reservation.
    pub(crate) fn sweep_slots(&self, sweep: &SweepName) -> u32 {
        self.sweeps.get(sweep).map_or(u32::MAX, |sweep| {
            sweep.max_running.get().saturating_sub(sweep.running)
        })
    }

    /// Starts a queued job and reserves its CPUs. The scheduler only passes
    /// queued jobs that fit.
    pub(crate) fn start(&mut self, id: JobId) {
        let job = self.jobs.get_mut(&id).expect("scheduled jobs exist");
        assert!(self.queued.remove(&id), "scheduled jobs are queued");
        job.record.mark_running().expect("queued jobs can start");
        self.reserved += job.cpus().get();
        if let Some(sweep) = job
            .record
            .sweep()
            .and_then(|name| self.sweeps.get_mut(name))
        {
            sweep.running += 1;
        }
        assert!(self.reserved <= self.capacity.get(), "scheduled jobs fit");
    }
}
