//! An async client of the daemon: connecting to it, starting it when none
//! listens, and one typed method per request.
//!
//! A [`Client`] keeps no connection. Each call opens its own, so a client is
//! cheap to clone and share, and a call that outlives a daemon (a `wait`, a
//! followed log) simply meets the next one.

mod connection;
mod daemon_mode;
mod error;
mod follow;
mod options;
mod provenance;

use std::fs::{DirBuilder, OpenOptions};
use std::num::NonZeroU32;
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use connection::Connection;
pub use daemon_mode::DaemonMode;
pub use error::Error;
pub use follow::Follow;
pub use options::SubmitOptions;

use crate::{
    Argv, Argvs, ArrayName, Cancel, Clean, JobId, JobRecord, LogRange, Logs, Paths, Request,
    Response, Resubmit, Show, Shutdown, Status, Submit, SubmitArray, Target, Wait,
};

/// How long a client waits for a daemon it started to answer.
const START_TIMEOUT: Duration = Duration::from_secs(5);

/// The jobs waited for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Waited {
    /// Their records, as they are when the wait ended.
    pub jobs: Vec<JobRecord>,
    /// Whether the wait ran out before every job was final or stale.
    pub timed_out: bool,
}

/// Part of a job's output.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Chunk {
    /// The bytes read, with invalid UTF-8 replaced.
    pub text: String,
    /// Where to read next with [`LogRange::Offset`](crate::LogRange::Offset).
    pub next_offset: u64,
}

/// The daemon of one state directory.
///
/// Every request starts the daemon first if none listens, by running
/// `<program> daemon --detach`; see [`Client::with_program`] and
/// [`Client::with_current_exe`].
#[derive(Clone, Debug)]
pub struct Client {
    paths: Paths,
    launch: Launch,
    exit_when_idle: Option<Duration>,
}

/// What a client runs to start the daemon.
#[derive(Clone, Debug)]
enum Launch {
    /// `<program> daemon --detach`.
    Program(PathBuf),
    /// The current executable, in [`DaemonMode`].
    CurrentExe,
}

impl Client {
    /// A client of the daemon that keeps its files in `paths`, started with
    /// the `vai` found on `PATH`.
    pub fn new(paths: Paths) -> Self {
        Self {
            paths,
            launch: Launch::Program(PathBuf::from("vai")),
            exit_when_idle: None,
        }
    }

    /// A client of the daemon of the current user.
    ///
    /// # Errors
    ///
    /// [`Error::Paths`] when no state directory can be found.
    pub fn from_env() -> Result<Self, Error> {
        Ok(Self::new(Paths::from_env()?))
    }

    /// Starts the daemon with this `vai` binary.
    #[must_use]
    pub fn with_program(mut self, program: impl Into<PathBuf>) -> Self {
        self.launch = Launch::Program(program.into());
        self
    }

    /// Starts the daemon by re-launching the current executable in
    /// [`DaemonMode`], so no `vai` binary is needed. The program must call
    /// `vai_daemon::run_if_daemon_mode` first thing in `main`.
    #[must_use]
    pub fn with_current_exe(mut self) -> Self {
        self.launch = Launch::CurrentExe;
        self
    }

    /// Makes a daemon this client starts exit once it has been idle for
    /// `after`: nothing queued or running, and no client connected. By default
    /// a daemon runs until it is stopped.
    #[must_use]
    pub fn with_exit_when_idle(mut self, after: Duration) -> Self {
        self.exit_when_idle = Some(after);
        self
    }

    /// Where the daemon keeps its files, among them every job's logs.
    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    // The daemon

    /// Whether a daemon answers.
    ///
    /// # Errors
    ///
    /// [`Error::Connect`] when the socket exists but cannot be used, and
    /// [`Error::Version`] when the daemon speaks another protocol.
    pub async fn is_running(&self) -> Result<bool, Error> {
        Ok(Connection::open(&self.paths).await?.is_some())
    }

    /// Starts the daemon with a budget of `cpus` (the number of physical
    /// cores by default) and waits for it to answer. Returns `false`, doing
    /// nothing, when one is running already.
    ///
    /// # Errors
    ///
    /// [`Error::StartDaemon`] when it cannot be run, and
    /// [`Error::DaemonDidNotStart`] when it never answers.
    pub async fn start_daemon(&self, cpus: Option<NonZeroU32>) -> Result<bool, Error> {
        if self.is_running().await? {
            return Ok(false);
        }
        self.spawn(cpus)?;
        self.connect_started().await?;
        Ok(true)
    }

    /// Asks the daemon to stop, cancelling its jobs first if `force`, and
    /// waits up to `timeout` for it to go. Returns `false`, doing nothing,
    /// when none is running.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] when jobs still hold CPUs and `force` is not set,
    /// and [`Error::DaemonDidNotStop`] when it is still there after `timeout`.
    pub async fn stop_daemon(&self, force: bool, timeout: Duration) -> Result<bool, Error> {
        let Some(mut connection) = Connection::open(&self.paths).await? else {
            return Ok(false);
        };
        match connection
            .request(&Request::Shutdown(Shutdown { force }))
            .await?
        {
            Response::ShuttingDown => {}
            other => return Err(unexpected(&other)),
        }
        let deadline = Instant::now() + timeout;
        while self.is_running().await? {
            if Instant::now() >= deadline {
                return Err(Error::DaemonDidNotStop);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Ok(true)
    }

    /// Starts `<program> daemon --detach` in its own session, with its
    /// messages appended to `daemon.log`. If another client started one at
    /// the same time, the second one finds the lock taken and exits.
    fn spawn(&self, cpus: Option<NonZeroU32>) -> Result<(), Error> {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(self.paths.root())
            .map_err(Error::StartDaemon)?;
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.paths.log())
            .map_err(Error::StartDaemon)?;
        let mut command = match &self.launch {
            Launch::Program(program) => {
                let mut command = Command::new(program);
                command
                    .args(["daemon", "--detach"])
                    .arg("--state-dir")
                    .arg(self.paths.root());
                if let Some(cpus) = cpus {
                    command.args(["--cpus", &cpus.to_string()]);
                }
                if let Some(after) = self.exit_when_idle {
                    command.arg("--exit-when-idle");
                    command.arg(format!("{}ms", after.as_millis()));
                }
                command
            }
            Launch::CurrentExe => {
                let mut command =
                    Command::new(std::env::current_exe().map_err(Error::StartDaemon)?);
                let mut mode = DaemonMode::new(self.paths.root(), cpus);
                if let Some(after) = self.exit_when_idle {
                    mode = mode.with_exit_when_idle(after);
                }
                mode.apply(&mut command);
                command
            }
        };
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .map_err(Error::StartDaemon)?;
        Ok(())
    }

    /// Waits for a daemon that was just started to answer.
    async fn connect_started(&self) -> Result<Connection, Error> {
        let deadline = Instant::now() + START_TIMEOUT;
        let mut pause = Duration::from_millis(5);
        loop {
            if let Some(connection) = Connection::open(&self.paths).await? {
                return Ok(connection);
            }
            if Instant::now() >= deadline {
                return Err(Error::DaemonDidNotStart {
                    log: self.paths.log(),
                });
            }
            tokio::time::sleep(pause).await;
            pause = (pause * 2).min(Duration::from_millis(200));
        }
    }

    /// A connection to the daemon, which is started if none listens.
    async fn connect(&self) -> Result<Connection, Error> {
        if let Some(connection) = Connection::open(&self.paths).await? {
            return Ok(connection);
        }
        self.spawn(None)?;
        self.connect_started().await
    }

    async fn call(&self, request: Request) -> Result<Response, Error> {
        self.connect().await?.request(&request).await
    }

    // Requests

    /// Queues `argv` as a job and returns its id.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] when the job needs more CPUs than the budget, and
    /// the errors of any request.
    pub async fn submit(&self, argv: Argv, options: SubmitOptions) -> Result<JobId, Error> {
        self.submit_job(argv, options, Request::Submit).await
    }

    /// Submits a single job that can start even when the CPU budget is full.
    /// Its requested CPUs still count toward the daemon's reservations.
    pub async fn submit_oversubscribed(
        &self,
        argv: Argv,
        options: SubmitOptions,
    ) -> Result<JobId, Error> {
        self.submit_job(argv, options, Request::SubmitOversubscribed)
            .await
    }

    async fn submit_job(
        &self,
        argv: Argv,
        options: SubmitOptions,
        request: fn(Submit) -> Request,
    ) -> Result<JobId, Error> {
        let options = options.resolve().await?;
        let submit = Submit {
            argv,
            cwd: options.cwd,
            env: options.env,
            cpus: options.cpus,
            threads: options.threads,
            label: options.label,
            session: options.session,
            provenance: options.provenance,
        };
        match self.call(request(submit)).await? {
            Response::Submitted { id } => Ok(id),
            other => Err(unexpected(&other)),
        }
    }

    /// Queues `argvs` as the array `name`, all or none of them, and returns
    /// the ids of its jobs in index order. Every job shares `options`.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] when an array of that name exists, and the errors
    /// of any request.
    pub async fn submit_array(
        &self,
        name: ArrayName,
        argvs: Argvs,
        options: SubmitOptions,
    ) -> Result<Vec<JobId>, Error> {
        let options = options.resolve().await?;
        let array = SubmitArray {
            name,
            argvs,
            cwd: options.cwd,
            env: options.env,
            cpus: options.cpus,
            threads: options.threads,
            label: options.label,
            session: options.session,
            provenance: options.provenance,
        };
        match self.call(Request::SubmitArray(array)).await? {
            Response::ArraySubmitted { ids, .. } => Ok(ids),
            other => Err(unexpected(&other)),
        }
    }

    /// The jobs `status` selects, stale jobs first, then by id.
    pub async fn ps(&self, status: Status) -> Result<Vec<JobRecord>, Error> {
        match self.call(Request::Status(status)).await? {
            Response::Jobs { jobs } => Ok(jobs),
            other => Err(unexpected(&other)),
        }
    }

    /// The jobs of a daemon that is running, or `None` when none is; unlike
    /// [`Client::ps`] it never starts one.
    pub async fn ps_if_running(&self) -> Result<Option<Vec<JobRecord>>, Error> {
        let Some(mut connection) = Connection::open(&self.paths).await? else {
            return Ok(None);
        };
        match connection
            .request(&Request::Status(Status::default()))
            .await?
        {
            Response::Jobs { jobs } => Ok(Some(jobs)),
            other => Err(unexpected(&other)),
        }
    }

    /// The record of one job.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] when `target` is unknown or names several jobs.
    pub async fn show(&self, target: Target) -> Result<JobRecord, Error> {
        match self.call(Request::Show(Show { target })).await? {
            Response::Job { job } => Ok(*job),
            other => Err(unexpected(&other)),
        }
    }

    /// Waits until every job of `targets` is final or stale, or `timeout` is
    /// over. A daemon that dies meanwhile is started again and the wait
    /// resumes, with the time that is left.
    pub async fn wait(
        &self,
        targets: Vec<Target>,
        timeout: Option<Duration>,
    ) -> Result<Waited, Error> {
        let deadline = timeout.map(|timeout| Instant::now() + timeout);
        loop {
            let wait = Wait {
                targets: targets.clone(),
                timeout_ms: deadline
                    .map(|deadline| millis(deadline.saturating_duration_since(Instant::now()))),
            };
            match self.call(Request::Wait(wait)).await {
                Ok(Response::Waited { jobs, timed_out }) => return Ok(Waited { jobs, timed_out }),
                Ok(other) => return Err(unexpected(&other)),
                Err(Error::DaemonGone) => {}
                Err(error) => return Err(error),
            }
        }
    }

    /// Cancels `targets` and returns the jobs that were not final yet.
    pub async fn cancel(&self, targets: Vec<Target>) -> Result<Vec<JobId>, Error> {
        match self.call(Request::Cancel(Cancel { targets })).await? {
            Response::Cancelled { ids } => Ok(ids),
            other => Err(unexpected(&other)),
        }
    }

    /// Queues the stale jobs of `targets` again, with the environment of
    /// this process, and returns their ids.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] when a job is not stale.
    pub async fn resubmit(&self, targets: Vec<Target>) -> Result<Vec<JobId>, Error> {
        self.resubmit_with(targets, false).await
    }

    /// Queues every stale job again, with the environment of this process.
    pub async fn resubmit_stale(&self) -> Result<Vec<JobId>, Error> {
        self.resubmit_with(Vec::new(), true).await
    }

    async fn resubmit_with(
        &self,
        targets: Vec<Target>,
        all_stale: bool,
    ) -> Result<Vec<JobId>, Error> {
        let request = Resubmit {
            targets,
            all_stale,
            env: options::current_env(),
        };
        match self.call(Request::Resubmit(request)).await? {
            Response::Resubmitted { ids } => Ok(ids),
            other => Err(unexpected(&other)),
        }
    }

    /// Deletes the finished jobs of `targets` (every one if empty) that
    /// ended at least `older_than` ago, with their directories, and returns
    /// their ids.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] when a named job is not final.
    pub async fn clean(
        &self,
        targets: Vec<Target>,
        older_than: Option<Duration>,
    ) -> Result<Vec<JobId>, Error> {
        let clean = Clean {
            targets,
            older_than_ms: older_than.map(millis),
        };
        match self.call(Request::Clean(clean)).await? {
            Response::Cleaned { ids } => Ok(ids),
            other => Err(unexpected(&other)),
        }
    }

    /// The part of a job's output that `logs` selects.
    pub async fn logs(&self, logs: Logs) -> Result<Chunk, Error> {
        match self.call(Request::Logs(logs)).await? {
            Response::Logs { text, next_offset } => Ok(Chunk { text, next_offset }),
            other => Err(unexpected(&other)),
        }
    }

    /// The part of a job's output that `logs` selects, then everything the
    /// job writes after it, as [`Follow::next`] returns it. The log is read
    /// from the state directory, so this works only where the daemon's
    /// files are. From [`LogRange::Offset`] on, every byte is the file's; the
    /// last lines of [`LogRange::Tail`] come from the daemon as text, with
    /// invalid UTF-8 replaced.
    pub async fn follow(&self, logs: Logs) -> Result<Follow, Error> {
        let (target, stream, range) = (logs.target.clone(), logs.stream, logs.range);
        let (first, offset) = match range {
            LogRange::Offset(offset) => (Vec::new(), offset),
            LogRange::Tail(_) => {
                let chunk = self.logs(logs).await?;
                (chunk.text.into_bytes(), chunk.next_offset)
            }
        };
        let job = self.show(target.clone()).await?;
        let path = follow::log_path(self, stream, job.id());
        Ok(Follow::new(self.clone(), target, path, first, offset))
    }
}

fn unexpected(response: &Response) -> Error {
    Error::Protocol(format!("{response:?}"))
}

/// A duration in the milliseconds the protocol counts in, rounded down.
fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}
