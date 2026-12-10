//! The daemon process: a connection loop and a scheduler loop over one shared
//! state.

use std::collections::{BTreeSet, HashMap};
use std::fs::{File, OpenOptions};
use std::future::Future;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nix::fcntl::{Flock, FlockArg};
use std::process::Child;
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Notify, watch};
use tokio::task::JoinHandle;
use vai_api::{
    Cancel, Clean, Handshake, JobId, JobRecord, JobState, LogRange, LogStream, Logs, Process,
    Request, RequestError, Response, Resubmit, Show, Shutdown, Status, Submit, SubmitArray, Target,
    Wait,
};

use crate::environment::job_env;
use crate::process::{self, GRACE};
use crate::state::{Cancellation, Job};
use vai_api::Paths;

use crate::{End, State, StateError, Store, StoreError, schedule};

/// How the daemon runs.
#[derive(Clone, Debug)]
pub struct Config {
    cpus: NonZeroU32,
    detach: bool,
    grace: Duration,
    group_probe: Option<Duration>,
    exit_when_idle: Option<Duration>,
}

impl Config {
    /// A budget of `cpus`, in the foreground.
    pub fn new(cpus: NonZeroU32) -> Self {
        Self {
            cpus,
            detach: false,
            grace: GRACE,
            group_probe: None,
            exit_when_idle: None,
        }
    }

    /// The number of physical cores, the default budget.
    pub fn physical_cpus() -> NonZeroU32 {
        u32::try_from(num_cpus::get_physical())
            .ok()
            .and_then(NonZeroU32::new)
            .unwrap_or(NonZeroU32::MIN)
    }

    /// Leaves the caller's session first, so the daemon outlives the
    /// terminal that started it.
    #[must_use]
    pub fn detached(mut self) -> Self {
        self.detach = true;
        self
    }

    /// How long a cancelled job has between SIGTERM and SIGKILL.
    #[must_use]
    pub fn with_grace(mut self, grace: Duration) -> Self {
        self.grace = grace;
        self
    }

    /// How often the group of an orphaned job whose leader exited is probed.
    #[must_use]
    pub fn with_group_probe(mut self, every: Duration) -> Self {
        self.group_probe = Some(every);
        self
    }

    /// Exits once nothing is queued, running or orphaned and no client is
    /// connected, for `after`. Finished records stay in the state directory.
    /// By default the daemon never exits on its own.
    #[must_use]
    pub fn exit_when_idle(mut self, after: Duration) -> Self {
        self.exit_when_idle = Some(after);
        self
    }
}

/// Why the daemon could not start or had to stop.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum DaemonError {
    /// Another daemon holds the lock of this state directory.
    #[error("a daemon is already running")]
    AlreadyRunning,

    /// The daemon's own files could not be used.
    #[error(transparent)]
    Store(#[from] StoreError),

    /// A file or socket of the state directory could not be used.
    #[error("`{}`: {source}", path.display())]
    Io {
        /// The file.
        path: PathBuf,
        /// Why.
        #[source]
        source: io::Error,
    },

    /// The async runtime, a signal handler or the socket failed.
    #[error(transparent)]
    Runtime(#[from] io::Error),
}

impl From<StateError> for RequestError {
    fn from(error: StateError) -> Self {
        match error {
            StateError::TooLarge { cpus, capacity } => Self::TooLarge { cpus, capacity },
            StateError::ArrayExists(name) => Self::ArrayExists { name },
            StateError::UnknownTarget(target) => Self::UnknownTarget { target },
            StateError::UnknownJob(id) => Self::UnknownTarget {
                target: Target::Job(id),
            },
            StateError::NotStale { id, state } => Self::NotStale { id, state },
            StateError::NotFinal { id, state } => Self::NotFinal { id, state },
            other => Self::Internal {
                message: other.to_string(),
            },
        }
    }
}

/// Runs the daemon on a new runtime until it is shut down or receives
/// SIGTERM or SIGINT. Jobs still running when it returns keep running.
///
/// # Errors
///
/// [`DaemonError::AlreadyRunning`] when another daemon holds the lock, and any
/// failure to set up its files or socket.
pub fn serve(paths: Paths, config: Config) -> Result<(), DaemonError> {
    if config.detach {
        nix::unistd::setsid().map_err(io::Error::from)?;
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(run(paths, config));
    // A blocking task still reaping a running job must not hold the exit: the
    // job keeps running and is found again by the next daemon.
    runtime.shutdown_background();
    result
}

/// Runs the daemon on the current runtime; see [`serve`].
///
/// # Errors
///
/// See [`serve`].
pub async fn run(paths: Paths, config: Config) -> Result<(), DaemonError> {
    let store = Store::open(paths.clone())?;
    let _lock = lock(&paths.lock())?;

    let scan = store.scan()?;
    for skipped in scan.skipped() {
        eprintln!("vai: skipping a stored file: {skipped}");
    }
    let next_id = store.next_id()?;
    let (state, changed) = State::restore(
        config.cpus,
        scan.records().iter().cloned(),
        next_id,
        now_ms(),
        process::alive,
    );
    for id in changed {
        let record = state.job(id).expect("restored jobs exist").record();
        store.write(record)?;
    }

    let socket = paths.socket();
    match std::fs::remove_file(&socket) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            return Err(DaemonError::Io {
                path: socket,
                source: error,
            });
        }
        _ => {}
    }
    let listener = UnixListener::bind(&socket).map_err(|source| DaemonError::Io {
        path: socket.clone(),
        source,
    })?;
    eprintln!(
        "vai: daemon {} listening on {} with {} CPUs",
        env!("CARGO_PKG_VERSION"),
        socket.display(),
        config.cpus
    );

    let (stop, _) = watch::channel(false);
    let daemon = Arc::new(Daemon {
        shared: Mutex::new(Shared {
            state,
            store,
            watches: HashMap::new(),
            cancelling: BTreeSet::new(),
            closing: false,
            connections: 0,
        }),
        wake: Notify::new(),
        activity: Notify::new(),
        stop,
        config,
    });
    let orphans: Vec<_> = daemon
        .lock()
        .state
        .jobs()
        .filter(|job| job.state() == JobState::Orphaned)
        .filter_map(|job| Some((job.record().id(), job.record().process()?)))
        .collect();
    for (id, process) in orphans {
        daemon.spawn_job_task(id, "watcher", daemon.clone().orphan(id, process));
    }

    let result = tokio::try_join!(
        daemon.clone().accept(listener),
        daemon.clone().schedule(),
        daemon.clone().signals(),
        daemon.clone().idle(),
    );
    let _ = std::fs::remove_file(&socket);
    result.map(|_| ())
}

/// Stops the daemon of `paths` with SIGTERM, whatever protocol it speaks,
/// and waits up to `timeout` for it to release its lock. Its jobs keep
/// running, as with any SIGTERM, and the next daemon recovers them. Returns
/// whether a daemon was running.
///
/// # Errors
///
/// [`DaemonError::Io`] when the lock or its pid cannot be read, or the
/// daemon is still there after `timeout`.
pub fn signal_stop(paths: &Paths, timeout: Duration) -> Result<bool, DaemonError> {
    let lock = paths.lock();
    let io_error = |source: io::Error| DaemonError::Io {
        path: lock.clone(),
        source,
    };
    let holds_lock = || -> Result<bool, DaemonError> {
        let file = match File::open(&lock) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(io_error(error)),
        };
        match Flock::lock(file, FlockArg::LockExclusiveNonblock) {
            Ok(_) => Ok(false),
            Err((_, errno)) if errno == nix::errno::Errno::EWOULDBLOCK => Ok(true),
            Err((_, errno)) => Err(io_error(errno.into())),
        }
    };
    if !holds_lock()? {
        return Ok(false);
    }
    let pid = std::fs::read_to_string(&lock)
        .map_err(io_error)?
        .trim()
        .parse::<i32>()
        .map_err(|error| io_error(io::Error::other(error)))?;
    match nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(pid),
        nix::sys::signal::Signal::SIGTERM,
    ) {
        Ok(()) => {}
        Err(nix::errno::Errno::ESRCH) => return Ok(false),
        Err(errno) => return Err(io_error(errno.into())),
    }
    let deadline = std::time::Instant::now() + timeout;
    while holds_lock()? {
        if std::time::Instant::now() >= deadline {
            return Err(io_error(io::Error::other("the daemon did not stop")));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(true)
}

/// Takes the daemon's lock for as long as it runs, and writes its pid in it.
fn lock(path: &Path) -> Result<Flock<File>, DaemonError> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .map_err(|source| DaemonError::Io {
            path: path.to_owned(),
            source,
        })?;
    let lock = Flock::lock(file, FlockArg::LockExclusiveNonblock).map_err(|(_, errno)| {
        if errno == nix::errno::Errno::EWOULDBLOCK {
            DaemonError::AlreadyRunning
        } else {
            DaemonError::Io {
                path: path.to_owned(),
                source: errno.into(),
            }
        }
    })?;
    let mut file: &File = &lock;
    file.set_len(0)
        .and_then(|()| writeln!(file, "{}", std::process::id()))
        .map_err(|source| DaemonError::Io {
            path: path.to_owned(),
            source,
        })?;
    Ok(lock)
}

/// Whether a wait is over for a job in `state`: it is final, or stale and
/// waiting for someone to resubmit it.
fn settled(state: JobState) -> bool {
    state.is_final() || state == JobState::Stale
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

struct Daemon {
    shared: Mutex<Shared>,
    wake: Notify,
    /// Signalled when a client connects or leaves or a job ends, for the
    /// idle timer.
    activity: Notify,
    stop: watch::Sender<bool>,
    config: Config,
}

/// Everything the loops share. Locked once per request or scheduling pass,
/// never across an `.await`.
struct Shared {
    state: State,
    store: Store,
    watches: HashMap<JobId, watch::Sender<JobState>>,
    cancelling: BTreeSet<JobId>,
    /// Set by a shutdown or by going idle: nothing starts and no client is
    /// accepted any more.
    closing: bool,
    /// Clients connected now.
    connections: usize,
}

impl Shared {
    /// Whether no job is queued, running or orphaned and no client is
    /// connected.
    fn idle(&self) -> bool {
        self.connections == 0
            && self.state.jobs().all(|job| {
                !matches!(
                    job.state(),
                    JobState::Queued | JobState::Running | JobState::Orphaned
                )
            })
    }

    /// Writes job `id`'s record.
    fn persist(&self, id: JobId) -> Result<(), StoreError> {
        match self.state.job(id) {
            Some(job) => self.store.write(job.record()),
            None => Ok(()),
        }
    }

    /// Tells the waiters of job `id` its state.
    fn notify(&mut self, id: JobId) {
        let Some(state) = self.state.job(id).map(Job::state) else {
            return;
        };
        self.watches
            .entry(id)
            .or_insert_with(|| watch::channel(state).0)
            .send_replace(state);
    }

    /// Writes job `id`'s record and tells its waiters about its state. The
    /// state in memory is the truth even when the record cannot be written;
    /// say which record is behind.
    fn changed(&mut self, id: JobId) {
        if let Err(error) = self.persist(id) {
            let state = self.state.job(id).map(Job::state);
            eprintln!(
                "vai: job {id} is now {}, but its record could not be written: {error}",
                state.map_or("gone", JobState::as_str),
            );
        }
        self.notify(id);
    }

    fn subscribe(&mut self, id: JobId) -> watch::Receiver<JobState> {
        let state = self.state.job(id).map_or(JobState::Lost, Job::state);
        self.watches
            .entry(id)
            .or_insert_with(|| watch::channel(state).0)
            .subscribe()
    }

    fn resolve(&self, targets: &[Target]) -> Result<Vec<JobId>, RequestError> {
        let mut ids = Vec::new();
        for target in targets {
            for id in self.state.resolve(target)? {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        Ok(ids)
    }

    fn resolve_one(&self, target: &Target) -> Result<JobId, RequestError> {
        match self.state.resolve(target)?.as_slice() {
            [id] => Ok(*id),
            _ => Err(RequestError::NotOneJob {
                target: target.clone(),
            }),
        }
    }

    fn records(&self, ids: &[JobId]) -> Vec<JobRecord> {
        ids.iter()
            .filter_map(|id| self.state.job(*id))
            .map(|job| job.record().clone())
            .collect()
    }

    /// Cancels job `id`, returning whether it was not final yet.
    fn cancel(&mut self, id: JobId, grace: Duration) -> Result<bool, RequestError> {
        match self.state.cancel(id, now_ms())? {
            Cancellation::AlreadyFinal => Ok(false),
            Cancellation::Cancelled => {
                self.changed(id);
                Ok(true)
            }
            Cancellation::Signal(process) => {
                self.cancelling.insert(id);
                if let Some(process) = process {
                    spawn_watched(
                        format!("the termination of job {id}"),
                        process::terminate(process.pid(), grace),
                    );
                }
                Ok(true)
            }
        }
    }

    /// Ends a job that held a reservation, as cancelled if it was being
    /// cancelled.
    fn end(
        &mut self,
        id: JobId,
        end: End,
        exit: Option<vai_api::Exit>,
        rusage: Option<vai_api::Rusage>,
    ) {
        let end = if self.cancelling.remove(&id) {
            End::Cancelled
        } else {
            end
        };
        if let Err(error) = self.state.finish(id, end, exit, rusage, now_ms()) {
            eprintln!("vai: {error}");
        }
        self.changed(id);
    }
}

impl Daemon {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|poisoned| {
            eprintln!("vai: a task panicked while it held the daemon's state; going on with it");
            self.shared.clear_poison();
            poisoned.into_inner()
        })
    }

    /// Runs `task`, which supervises job `id`. When it panics, the job could
    /// otherwise hold its CPUs forever: end it as failed instead.
    fn spawn_job_task(
        self: &Arc<Self>,
        id: JobId,
        what: &str,
        task: impl Future<Output = ()> + Send + 'static,
    ) {
        let daemon = self.clone();
        let watched = spawn_watched(format!("the {what} of job {id}"), task);
        tokio::spawn(async move {
            if watched.await.unwrap_or(true) {
                daemon.abandon(id);
            }
        });
    }

    /// Ends job `id` as failed if it still holds its reservation.
    fn abandon(&self, id: JobId) {
        let mut shared = self.lock();
        if shared
            .state
            .job(id)
            .is_some_and(|job| job.state().holds_reservation())
        {
            shared.end(id, End::Failed, None, None);
        }
        drop(shared);
        self.wake.notify_one();
    }

    async fn stopped(&self) {
        let mut stop = self.stop.subscribe();
        let _ = stop.wait_for(|stop| *stop).await;
    }

    async fn accept(self: Arc<Self>, listener: UnixListener) -> Result<(), DaemonError> {
        loop {
            tokio::select! {
                accepted = listener.accept() => match accepted {
                    Ok((stream, _)) => {
                        {
                            // Under the lock the idle timer takes to close,
                            // so a client is either counted before it
                            // closes or dropped before the handshake, which
                            // makes the client start a new daemon.
                            let mut shared = self.lock();
                            if shared.closing {
                                continue;
                            }
                            shared.connections += 1;
                        }
                        spawn_watched("a client connection".to_owned(), self.clone().client(stream));
                    }
                    Err(error) => eprintln!("vai: accepting a client: {error}"),
                },
                () = self.stopped() => return Ok(()),
            }
        }
    }

    async fn client(self: Arc<Self>, stream: UnixStream) {
        if let Err(error) = self.clone().converse(stream).await {
            eprintln!("vai: a client: {error}");
        }
        self.lock().connections -= 1;
        self.activity.notify_one();
    }

    async fn converse(self: Arc<Self>, stream: UnixStream) -> io::Result<()> {
        let (read, mut write) = stream.into_split();
        send(&mut write, &Handshake::new(env!("CARGO_PKG_VERSION"))).await?;
        let mut lines = BufReader::new(read).lines();
        while let Some(line) = lines.next_line().await? {
            if line.trim().is_empty() {
                continue;
            }
            let response = match serde_json::from_str::<Request>(&line) {
                Ok(request) => self.handle(request).await,
                Err(error) => RequestError::BadRequest {
                    message: error.to_string(),
                }
                .into(),
            };
            send(&mut write, &response).await?;
            if response == Response::ShuttingDown {
                self.stop.send_replace(true);
                break;
            }
        }
        Ok(())
    }

    async fn handle(&self, request: Request) -> Response {
        let result = match request {
            Request::Submit(submit) => self.submit(&submit, false),
            Request::SubmitOversubscribed(submit) => self.submit(&submit, true),
            Request::SubmitArray(array) => self.submit_array(&array),
            Request::Status(status) => self.status(&status),
            Request::Show(show) => self.show(&show),
            Request::Logs(logs) => self.logs(&logs),
            Request::Wait(wait) => self.wait(&wait).await,
            Request::Cancel(cancel) => self.cancel(&cancel),
            Request::Resubmit(resubmit) => self.resubmit(&resubmit),
            Request::Clean(clean) => self.clean(&clean),
            Request::Shutdown(shutdown) => self.shutdown(&shutdown).await,
            _ => Err(RequestError::BadRequest {
                message: "this daemon does not know that request".to_owned(),
            }),
        };
        result.unwrap_or_else(Response::from)
    }

    fn submit(&self, submit: &Submit, oversubscribe: bool) -> Result<Response, RequestError> {
        let mut shared = self.lock();
        let id = shared.state.submit_job(submit, now_ms(), oversubscribe)?;
        let next = shared.state.next_id();
        // Nothing is promised to the client, or visible to the scheduler,
        // until the job is on disk.
        let stored = shared
            .store
            .set_next_id(next)
            .and_then(|()| shared.persist(id));
        if let Err(error) = stored {
            shared.state.withdraw(id);
            return Err(RequestError::Internal {
                message: error.to_string(),
            });
        }
        shared.notify(id);
        drop(shared);
        self.wake.notify_one();
        Ok(Response::Submitted { id })
    }

    fn submit_array(&self, array: &SubmitArray) -> Result<Response, RequestError> {
        let mut shared = self.lock();
        let ids = shared
            .state
            .submit_array(&array.name, &array.submits(), now_ms())?;
        let stored = shared
            .store
            .set_next_id(shared.state.next_id())
            .and_then(|()| ids.iter().try_for_each(|id| shared.persist(*id)));
        if let Err(error) = stored {
            for id in &ids {
                shared.state.withdraw(*id);
                // Best effort: a record left behind would come back as a
                // second job of the same index after a restart.
                let _ = shared.store.remove(*id);
            }
            return Err(RequestError::Internal {
                message: error.to_string(),
            });
        }
        for id in &ids {
            shared.notify(*id);
        }
        drop(shared);
        self.wake.notify_one();
        Ok(Response::ArraySubmitted {
            array: array.name.clone(),
            ids,
        })
    }

    fn status(&self, status: &Status) -> Result<Response, RequestError> {
        let shared = self.lock();
        let only = match status.target.as_ref() {
            Some(target) => Some(shared.resolve(std::slice::from_ref(target))?),
            None => None,
        };
        let jobs = shared
            .state
            .list(status.session.as_deref())
            .into_iter()
            .filter(|record| only.as_ref().is_none_or(|ids| ids.contains(&record.id())))
            .cloned()
            .collect();
        Ok(Response::Jobs { jobs })
    }

    fn show(&self, show: &Show) -> Result<Response, RequestError> {
        let shared = self.lock();
        let id = shared.resolve_one(&show.target)?;
        let job = shared.records(&[id]).remove(0);
        Ok(Response::Job { job: Box::new(job) })
    }

    fn logs(&self, logs: &Logs) -> Result<Response, RequestError> {
        let path = {
            let shared = self.lock();
            let id = shared.resolve_one(&logs.target)?;
            let paths = shared.store.paths();
            match logs.stream {
                LogStream::Stdout => paths.stdout(id),
                LogStream::Stderr => paths.stderr(id),
            }
        };
        let (text, next_offset) =
            read_log(&path, logs.range).map_err(|error| RequestError::Internal {
                message: format!("`{}`: {error}", path.display()),
            })?;
        Ok(Response::Logs { text, next_offset })
    }

    async fn wait(&self, wait: &Wait) -> Result<Response, RequestError> {
        let (ids, receivers) = {
            let mut shared = self.lock();
            let ids = shared.resolve(&wait.targets)?;
            let receivers: Vec<_> = ids.iter().map(|id| shared.subscribe(*id)).collect();
            (ids, receivers)
        };
        let all_final = async {
            for mut receiver in receivers {
                let _ = receiver.wait_for(|state| settled(*state)).await;
            }
        };
        match wait.timeout_ms {
            Some(ms) => {
                let _ = tokio::time::timeout(Duration::from_millis(ms), all_final).await;
            }
            None => all_final.await,
        }
        let jobs = self.lock().records(&ids);
        // A job cleaned while it was waited for has no result to report.
        if let Some(id) = ids
            .iter()
            .find(|id| !jobs.iter().any(|job| job.id() == **id))
        {
            return Err(RequestError::UnknownTarget {
                target: Target::Job(*id),
            });
        }
        let timed_out = jobs.iter().any(|job| !settled(job.state()));
        Ok(Response::Waited { jobs, timed_out })
    }

    fn cancel(&self, cancel: &Cancel) -> Result<Response, RequestError> {
        let mut shared = self.lock();
        let mut ids = Vec::new();
        for id in shared.resolve(&cancel.targets)? {
            if shared.cancel(id, self.config.grace)? {
                ids.push(id);
            }
        }
        Ok(Response::Cancelled { ids })
    }

    fn resubmit(&self, resubmit: &Resubmit) -> Result<Response, RequestError> {
        let mut shared = self.lock();
        let ids = if resubmit.all_stale {
            shared
                .state
                .jobs()
                .filter(|job| job.state() == JobState::Stale)
                .map(|job| job.record().id())
                .collect()
        } else {
            shared.resolve(&resubmit.targets)?
        };
        // Every job is checked before any is queued, so a refusal changes
        // nothing.
        for id in &ids {
            shared.state.check_resubmit(*id)?;
        }
        for id in &ids {
            shared.state.resubmit(*id, resubmit.env.clone())?;
            shared.changed(*id);
        }
        drop(shared);
        self.wake.notify_one();
        Ok(Response::Resubmitted { ids })
    }

    fn clean(&self, clean: &Clean) -> Result<Response, RequestError> {
        // Forget under the lock, so a job can no longer start or be served,
        // and delete after it, so slow deletes do not hold up other requests.
        let (ids, store) = {
            let mut shared = self.lock();
            let now = now_ms();
            let ids = if clean.targets.is_empty() {
                shared.state.finished(clean.older_than_ms, now)
            } else {
                let named = shared.resolve(&clean.targets)?;
                // Every named job must be final, even one too young to go.
                for id in &named {
                    let state = shared.state.job(*id).map(Job::state);
                    if let Some(state) = state.filter(|state| !state.is_final()) {
                        return Err(RequestError::NotFinal { id: *id, state });
                    }
                }
                let old_enough = shared.state.finished(clean.older_than_ms, now);
                named
                    .into_iter()
                    .filter(|id| old_enough.contains(id))
                    .collect()
            };
            shared.state.forget(&ids)?;
            for id in &ids {
                shared.watches.remove(id);
            }
            (ids, shared.store.clone())
        };
        for id in &ids {
            store.remove(*id).map_err(|error| RequestError::Internal {
                message: error.to_string(),
            })?;
        }
        Ok(Response::Cleaned { ids })
    }

    async fn shutdown(&self, shutdown: &Shutdown) -> Result<Response, RequestError> {
        let receivers = {
            let mut shared = self.lock();
            let holding: Vec<_> = shared
                .state
                .jobs()
                .filter(|job| job.state().holds_reservation())
                .map(|job| job.record().id())
                .collect();
            if !holding.is_empty() && !shutdown.force {
                return Err(RequestError::StillRunning { ids: holding });
            }
            shared.closing = true;
            let mut receivers = Vec::new();
            for id in holding {
                shared.cancel(id, self.config.grace)?;
                receivers.push(shared.subscribe(id));
            }
            receivers
        };
        for mut receiver in receivers {
            let _ = receiver.wait_for(|state| state.is_final()).await;
        }
        Ok(Response::ShuttingDown)
    }

    async fn schedule(self: Arc<Self>) -> Result<(), DaemonError> {
        loop {
            tokio::select! {
                () = self.wake.notified() => {}
                () = self.stopped() => return Ok(()),
            }
            let (children, failed) = self.start_jobs();
            for (id, child) in children {
                self.spawn_job_task(id, "supervisor", self.clone().supervise(id, child));
            }
            if failed {
                self.wake.notify_one();
                // A job that failed to start has no supervisor to say it ended.
                self.activity.notify_one();
            }
        }
    }

    /// One scheduling pass: starts every queued job that fits. Returns the
    /// spawned children, and whether a job failed to start, which frees its
    /// CPUs for another pass.
    fn start_jobs(&self) -> (Vec<(JobId, Child)>, bool) {
        let mut shared = self.lock();
        let mut children = Vec::new();
        let mut failed = false;
        if shared.closing {
            return (children, failed);
        }
        for start in schedule(&mut shared.state) {
            let id = start.id();
            // The record says running before the process exists, so a crash
            // in between restores the job as lost, never as queued.
            if let Err(error) = shared.persist(id) {
                eprintln!("vai: job {id} failed to start: {error}");
                note_spawn_failure(&shared.store.paths().stderr(id), &error);
                shared.end(id, End::Failed, None, None);
                failed = true;
                continue;
            }
            let job = shared.state.job(id).expect("started jobs exist");
            let env = job.env().cloned().unwrap_or_default();
            let env_set = job_env(job.record());
            match process::spawn(&shared.store, job.record(), &env, &env_set) {
                Ok((child, process)) => {
                    if let Err(error) = shared.state.spawned(id, process, env_set, now_ms()) {
                        eprintln!("vai: {error}");
                    }
                    shared.changed(id);
                    children.push((id, child));
                }
                Err(error) => {
                    eprintln!("vai: job {id} failed to start: {error}");
                    note_spawn_failure(&shared.store.paths().stderr(id), &error);
                    shared.end(id, End::Failed, None, None);
                    failed = true;
                }
            }
        }
        (children, failed)
    }

    async fn supervise(self: Arc<Self>, id: JobId, child: Child) {
        let pgid = child.id();
        let reaped = tokio::task::spawn_blocking(move || process::reap(child))
            .await
            .unwrap_or_else(|error| Err(io::Error::other(error)));
        // A cancelled job keeps its CPUs until its whole group is gone: the
        // leader may exit on SIGTERM while a descendant waits for SIGKILL.
        if self.lock().cancelling.contains(&id) {
            process::until_group_gone(pgid, process::PROBE).await;
        }
        let (end, exit, rusage) = match reaped {
            Ok((status, rusage)) if status.success() => {
                (End::Succeeded, process::exit(status), Some(rusage))
            }
            Ok((status, rusage)) => (End::Failed, process::exit(status), Some(rusage)),
            Err(error) => {
                eprintln!("vai: waiting for job {id}: {error}");
                (End::Failed, None, None)
            }
        };
        self.lock().end(id, end, exit, rusage);
        self.wake.notify_one();
        self.activity.notify_one();
    }

    async fn orphan(self: Arc<Self>, id: JobId, process: Process) {
        let every = self.config.group_probe.unwrap_or(process::ORPHAN_PROBE);
        process::until_group_gone(process.pid(), every).await;
        self.lock().end(id, End::Lost, None, None);
        self.wake.notify_one();
        self.activity.notify_one();
    }

    /// Stops the daemon once it has been idle for the configured time.
    async fn idle(self: Arc<Self>) -> Result<(), DaemonError> {
        let Some(after) = self.config.exit_when_idle else {
            return Ok(());
        };
        loop {
            if self.lock().idle() {
                tokio::select! {
                    () = tokio::time::sleep(after) => {
                        let mut shared = self.lock();
                        if shared.idle() {
                            shared.closing = true;
                            eprintln!("vai: idle; stopping");
                            self.stop.send_replace(true);
                            return Ok(());
                        }
                    }
                    () = self.activity.notified() => {}
                    () = self.stopped() => return Ok(()),
                }
            } else {
                tokio::select! {
                    () = self.activity.notified() => {}
                    () = self.stopped() => return Ok(()),
                }
            }
        }
    }

    async fn signals(self: Arc<Self>) -> Result<(), DaemonError> {
        use tokio::signal::unix::{SignalKind, signal};

        let mut terminate = signal(SignalKind::terminate())?;
        let mut interrupt = signal(SignalKind::interrupt())?;
        tokio::select! {
            _ = terminate.recv() => {}
            _ = interrupt.recv() => {}
            () = self.stopped() => return Ok(()),
        }
        eprintln!("vai: stopping; running jobs keep running");
        self.stop.send_replace(true);
        Ok(())
    }
}

/// Spawns `task`. The handle finishes with whether `task` panicked, which is
/// also logged: a panic in a spawned task is otherwise lost.
fn spawn_watched(
    what: String,
    task: impl Future<Output = ()> + Send + 'static,
) -> JoinHandle<bool> {
    let task = tokio::spawn(task);
    tokio::spawn(async move {
        let panicked = matches!(task.await, Err(error) if error.is_panic());
        if panicked {
            eprintln!("vai: {what} panicked");
        }
        panicked
    })
}

async fn send(
    write: &mut tokio::net::unix::OwnedWriteHalf,
    message: &impl serde::Serialize,
) -> io::Result<()> {
    let mut line = serde_json::to_vec(message).map_err(io::Error::other)?;
    line.push(b'\n');
    write.write_all(&line).await?;
    write.flush().await
}

fn note_spawn_failure(path: &Path, error: &impl std::fmt::Display) {
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "vai: failed to start: {error}");
    }
}

/// Reads `range` of the log at `path`: a missing log is empty. Returns the
/// text and the offset after it.
fn read_log(path: &Path, range: LogRange) -> io::Result<(String, u64)> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok((String::new(), 0));
        }
        Err(error) => return Err(error),
    };
    let end = file.metadata()?.len();
    let start = match range {
        LogRange::Offset(offset) => offset,
        LogRange::Tail(lines) => tail_start(&mut file, end, lines)?,
    };
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.take(end.saturating_sub(start))
        .read_to_end(&mut bytes)?;
    let next = start + bytes.len() as u64;
    Ok((String::from_utf8_lossy(&bytes).into_owned(), next))
}

/// The offset where the last `lines` lines of `file`, of length `end`, begin.
/// Reads backwards in chunks, so a large log is never loaded whole.
fn tail_start(file: &mut File, end: u64, lines: u64) -> io::Result<u64> {
    const CHUNK: u64 = 8192;
    if lines == 0 {
        return Ok(end);
    }
    let mut remaining = lines;
    let mut position = end;
    let mut buffer = vec![0; usize::try_from(CHUNK).unwrap_or(8192)];
    // The final newline ends the last line; it does not start another.
    let mut skip_final = true;
    while position > 0 {
        let size = position.min(CHUNK);
        position -= size;
        let chunk = &mut buffer[..usize::try_from(size).unwrap_or(8192)];
        file.seek(SeekFrom::Start(position))?;
        file.read_exact(chunk)?;
        for (index, byte) in chunk.iter().enumerate().rev() {
            if *byte != b'\n' {
                skip_final = false;
                continue;
            }
            if std::mem::take(&mut skip_final) {
                continue;
            }
            remaining -= 1;
            if remaining == 0 {
                return Ok(position + index as u64 + 1);
            }
        }
    }
    Ok(0)
}
