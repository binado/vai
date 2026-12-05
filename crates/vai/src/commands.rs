//! The subcommands that talk to the daemon.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::num::NonZeroU32;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::json;
use vai_daemon::{Config, DaemonError, Paths, serve, signal_stop};
use vai_proto::{
    Argv, Cancel, Clean, JobRecord, JobState, LogRange, LogStream, Logs, Pause, Request, Response,
    Resubmit, Resume, Show, Shutdown, Status, Submit, SubmitSweep, SweepName, Target, Wait,
};

use crate::cli::jobs;
use crate::client::{self, Client};
use crate::error::Error;
use crate::execute::Exit;
use crate::input;
use crate::provenance;
use crate::style;

/// How often `logs --follow` looks for new output.
const FOLLOW_EVERY: Duration = Duration::from_millis(200);

/// How long `daemon stop` waits for the daemon to go.
const STOP_TIMEOUT: Duration = Duration::from_secs(30);

fn paths() -> Result<Paths, Error> {
    Ok(Paths::from_env()?)
}

fn unexpected(response: &Response) -> Error {
    Error::Protocol(format!("{response:?}"))
}

/// The caller's environment, as the job will see it. Variables that are not
/// UTF-8 cannot cross the socket and are left out, with a warning.
pub(crate) fn environment() -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for (name, value) in std::env::vars_os() {
        match (name.into_string(), value.into_string()) {
            (Ok(name), Ok(value)) => {
                env.insert(name, value);
            }
            (name, _) => style::warning(format!(
                "leaving out `{}`, which is not UTF-8",
                name.unwrap_or_else(|name| name.to_string_lossy().into_owned())
            )),
        }
    }
    env
}

/// The command as shell syntax, for listings.
pub(crate) fn shown(argv: &Argv) -> String {
    vai_exec::render_shell(argv.words()).unwrap_or_else(|_| format!("{:?}", argv.words()))
}

pub fn submit(args: &jobs::Submit) -> Result<Exit, Error> {
    if let Some(name) = &args.sweep {
        return submit_sweep(args, name);
    }
    let argv = Argv::new(args.argv.clone())?;
    let cwd = std::env::current_dir().map_err(Error::CurrentDir)?;
    let env = environment();
    let mut submit = Submit::new(argv, cwd.clone())
        .with_provenance(provenance::capture(&cwd, &env))
        .with_env(env)
        .with_cpus(args.cpus)
        .with_threads(args.threads);
    if let Some(label) = &args.label {
        submit = submit.with_label(label);
    }
    if let Some(session) = &args.session {
        submit = submit.with_session(session);
    }
    let mut client = Client::connect_or_start(&paths()?)?;
    match client.request(&Request::Submit(submit))? {
        Response::Submitted { id } if args.json => println!("{}", json!({ "id": id })),
        Response::Submitted { id } => println!("{id}"),
        other => return Err(unexpected(&other)),
    }
    Ok(Exit::Success)
}

fn submit_sweep(args: &jobs::Submit, name: &SweepName) -> Result<Exit, Error> {
    let mut bytes = Vec::new();
    io::stdin()
        .lock()
        .read_to_end(&mut bytes)
        .map_err(Error::ReadStdin)?;
    let argvs = input::parse(&bytes)?
        .iter()
        .map(|command| {
            let words = std::iter::once(command.get_program())
                .chain(command.get_args())
                .map(|word| word.to_string_lossy().into_owned())
                .collect();
            Argv::new(words)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let cwd = std::env::current_dir().map_err(Error::CurrentDir)?;
    let env = environment();
    let mut sweep = SubmitSweep::new(name.clone(), argvs, cwd.clone())?
        .with_provenance(provenance::capture(&cwd, &env))
        .with_env(env)
        .with_cpus(args.cpus)
        .with_threads(args.threads);
    if let Some(max_running) = args.max_running {
        let max_running = u32::try_from(max_running.get()).unwrap_or(u32::MAX);
        sweep = sweep.with_max_running(NonZeroU32::new(max_running).expect("not zero"));
    }
    if let Some(label) = &args.label {
        sweep = sweep.with_label(label);
    }
    if let Some(session) = &args.session {
        sweep = sweep.with_session(session);
    }
    let mut client = Client::connect_or_start(&paths()?)?;
    match client.request(&Request::SubmitSweep(sweep))? {
        Response::SweepSubmitted { sweep, ids } if args.json => {
            println!("{}", json!({ "sweep": sweep, "ids": ids }));
        }
        Response::SweepSubmitted { ids, .. } => {
            for id in ids {
                println!("{id}");
            }
        }
        other => return Err(unexpected(&other)),
    }
    Ok(Exit::Success)
}

pub fn ps(args: &jobs::Ps) -> Result<Exit, Error> {
    let mut status = Status::all();
    if let Some(target) = &args.target {
        status = status.of(target.clone());
    }
    if let (false, Some(session)) = (args.all, &args.session) {
        status = status.in_session(session);
    }
    let mut client = Client::connect_or_start(&paths()?)?;
    let jobs = match client.request(&Request::Status(status))? {
        Response::Jobs { jobs } => jobs,
        other => return Err(unexpected(&other)),
    };
    if args.json {
        println!(
            "{}",
            serde_json::to_string(&jobs).expect("records serialize")
        );
        return Ok(Exit::Success);
    }
    print_table(&jobs)?;
    let stale: Vec<_> = jobs
        .iter()
        .filter(|job| job.state() == JobState::Stale)
        .map(|job| job.id().to_string())
        .collect();
    if !stale.is_empty() {
        style::hint(format!(
            "stale jobs were queued when the daemon stopped; run them again with `vai resubmit {}` or `vai resubmit --stale`",
            stale.join(" ")
        ));
    }
    Ok(Exit::Success)
}

fn print_table(jobs: &[JobRecord]) -> Result<(), Error> {
    let rows: Vec<[String; 6]> = jobs
        .iter()
        .map(|job| {
            [
                job.id().to_string(),
                job.state().to_string(),
                job.cpus().to_string(),
                match (job.sweep(), job.index()) {
                    (Some(sweep), Some(index)) => format!("{sweep}.{index}"),
                    _ => String::new(),
                },
                job.label().unwrap_or("").to_owned(),
                shown(job.argv()),
            ]
        })
        .collect();
    let header = ["ID", "STATE", "CPUS", "SWEEP", "LABEL", "COMMAND"].map(str::to_owned);
    let mut widths = [0; 5];
    for row in std::iter::once(&header).chain(&rows) {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }
    let mut out = io::stdout().lock();
    for row in std::iter::once(&header).chain(&rows) {
        writeln!(
            out,
            "{:>w0$}  {:<w1$}  {:>w2$}  {:<w3$}  {:<w4$}  {}",
            row[0],
            row[1],
            row[2],
            row[3],
            row[4],
            row[5],
            w0 = widths[0],
            w1 = widths[1],
            w2 = widths[2],
            w3 = widths[3],
            w4 = widths[4],
        )
        .map_err(Error::WriteStdout)?;
    }
    Ok(())
}

pub fn show(args: &jobs::Show) -> Result<Exit, Error> {
    let mut client = Client::connect_or_start(&paths()?)?;
    let job = show_job(&mut client, &args.target)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&job).expect("records serialize")
    );
    Ok(Exit::Success)
}

fn show_job(client: &mut Client, target: &Target) -> Result<JobRecord, Error> {
    match client.request(&Request::Show(Show::new(target.clone())))? {
        Response::Job { job } => Ok(*job),
        other => Err(unexpected(&other)),
    }
}

pub fn logs(args: &jobs::Logs) -> Result<Exit, Error> {
    let paths = paths()?;
    let mut client = Client::connect_or_start(&paths)?;
    let stream = if args.stderr {
        LogStream::Stderr
    } else {
        LogStream::Stdout
    };
    let range = match args.tail {
        Some(lines) => LogRange::Tail(lines as u64),
        None => LogRange::Offset(0),
    };
    let request = Logs::new(args.target.clone())
        .with_stream(stream)
        .with_range(range);
    let mut offset = match client.request(&Request::Logs(request))? {
        Response::Logs { text, next_offset } => {
            write_stdout(text.as_bytes())?;
            next_offset
        }
        other => return Err(unexpected(&other)),
    };
    if !args.follow {
        return Ok(Exit::Success);
    }
    let job = show_job(&mut client, &args.target)?;
    let path = match stream {
        LogStream::Stdout => paths.stdout(job.id()),
        LogStream::Stderr => paths.stderr(job.id()),
    };
    loop {
        let state = match show_job(&mut client, &args.target) {
            Ok(job) => job.state(),
            // The daemon died: start another one and keep following.
            Err(Error::DaemonGone) => {
                client = Client::connect_or_start(&paths)?;
                continue;
            }
            Err(error) => return Err(error),
        };
        match copy_from(&path, offset)? {
            Some(next) => offset = next,
            // A job that never started has no log. Otherwise the log is gone
            // because the job was cleaned, which `show_job` reports.
            None if ended(state) => {
                show_job(&mut client, &args.target)?;
            }
            None => {}
        }
        if ended(state) {
            return Ok(Exit::Success);
        }
        thread::sleep(FOLLOW_EVERY);
    }
}

/// Whether a job's output can no longer grow.
fn ended(state: JobState) -> bool {
    state.is_final() || state == JobState::Stale
}

/// Prints the log at `path` from `offset` on, and returns the offset after it,
/// or `None` when there is no such file.
fn copy_from(path: &std::path::Path, offset: u64) -> Result<Option<u64>, Error> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(read_error(path, error)),
    };
    file.seek(SeekFrom::Start(offset))
        .map_err(|error| read_error(path, error))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|error| read_error(path, error))?;
    write_stdout(&bytes)?;
    Ok(Some(offset + bytes.len() as u64))
}

/// Writes `bytes` to standard output, reporting a reader that went away.
fn write_stdout(bytes: &[u8]) -> Result<(), Error> {
    let mut out = io::stdout().lock();
    out.write_all(bytes)
        .and_then(|()| out.flush())
        .map_err(Error::WriteStdout)
}

fn read_error(path: &std::path::Path, source: io::Error) -> Error {
    Error::ReadFile {
        path: path.to_owned(),
        source,
    }
}

pub fn wait(args: &jobs::Wait) -> Result<Exit, Error> {
    let paths = paths()?;
    let deadline = args.timeout.map(|timeout| Instant::now() + timeout);
    let (jobs, timed_out) = loop {
        let mut wait = Wait::new(args.targets.clone());
        if let Some(deadline) = deadline {
            wait = wait.with_timeout(deadline.saturating_duration_since(Instant::now()));
        }
        let mut client = Client::connect_or_start(&paths)?;
        // A daemon that dies while we wait is restarted, and the wait resumes.
        match client.request(&Request::Wait(wait)) {
            Ok(Response::Waited { jobs, timed_out }) => break (jobs, timed_out),
            Ok(other) => return Err(unexpected(&other)),
            Err(Error::DaemonGone) => continue,
            Err(error) => return Err(error),
        }
    };
    if args.json {
        #[derive(serde::Serialize)]
        struct Waited<'a> {
            jobs: &'a [JobRecord],
            timed_out: bool,
        }
        let waited = Waited {
            jobs: &jobs,
            timed_out,
        };
        println!(
            "{}",
            serde_json::to_string(&waited).expect("records serialize")
        );
    } else {
        for job in &jobs {
            println!("{} {}", job.id(), job.state());
        }
    }
    let succeeded = jobs.iter().all(|job| job.state() == JobState::Succeeded);
    Ok(if succeeded {
        Exit::Success
    } else {
        Exit::Code(1)
    })
}

pub fn cancel(args: &jobs::Targets) -> Result<Exit, Error> {
    let mut client = Client::connect_or_start(&paths()?)?;
    match client.request(&Request::Cancel(Cancel::new(args.targets.clone())))? {
        Response::Cancelled { ids } => print_ids(&ids),
        other => return Err(unexpected(&other)),
    }
    Ok(Exit::Success)
}

pub fn pause(args: &jobs::Targets) -> Result<Exit, Error> {
    let mut client = Client::connect_or_start(&paths()?)?;
    match client.request(&Request::Pause(Pause::new(args.targets.clone())))? {
        Response::Paused { ids } => print_ids(&ids),
        other => return Err(unexpected(&other)),
    }
    Ok(Exit::Success)
}

pub fn resume(args: &jobs::Targets) -> Result<Exit, Error> {
    let mut client = Client::connect_or_start(&paths()?)?;
    match client.request(&Request::Resume(Resume::new(args.targets.clone())))? {
        Response::Resumed { ids } => print_ids(&ids),
        other => return Err(unexpected(&other)),
    }
    Ok(Exit::Success)
}

pub fn clean(args: &jobs::Clean) -> Result<Exit, Error> {
    let mut clean = if args.targets.is_empty() {
        Clean::all()
    } else {
        Clean::of(args.targets.clone())
    };
    if let Some(age) = args.older_than {
        clean = clean.older_than(age);
    }
    let mut client = Client::connect_or_start(&paths()?)?;
    match client.request(&Request::Clean(clean))? {
        Response::Cleaned { ids } => print_ids(&ids),
        other => return Err(unexpected(&other)),
    }
    Ok(Exit::Success)
}

pub fn resubmit(args: &jobs::Resubmit) -> Result<Exit, Error> {
    let env = environment();
    let provenance =
        provenance::capture(&std::env::current_dir().map_err(Error::CurrentDir)?, &env);
    let request = if args.stale {
        Resubmit::all_stale(env)
    } else {
        Resubmit::new(args.targets.clone(), env)
    }
    .with_provenance(provenance);
    let mut client = Client::connect_or_start(&paths()?)?;
    match client.request(&Request::Resubmit(request))? {
        Response::Resubmitted { ids } => print_ids(&ids),
        other => return Err(unexpected(&other)),
    }
    Ok(Exit::Success)
}

fn print_ids(ids: &[vai_proto::JobId]) {
    for id in ids {
        println!("{id}");
    }
}

pub fn daemon(args: &jobs::Daemon) -> Result<Exit, Error> {
    let paths = paths()?;
    let cpus_argument = || {
        args.cpus
            .map(|cpus| vec!["--cpus".to_owned(), cpus.to_string()])
            .unwrap_or_default()
    };
    match &args.action {
        None => {
            let cpus = args.cpus.unwrap_or_else(Config::physical_cpus);
            let config = if args.detach {
                Config::new(cpus).detached()
            } else {
                Config::new(cpus)
            };
            match serve(paths, config) {
                // A client raced another one to start the daemon and lost.
                Err(DaemonError::AlreadyRunning) if args.detach => Ok(Exit::Success),
                result => result.map(|()| Exit::Success).map_err(Error::from),
            }
        }
        Some(jobs::DaemonAction::Start) => {
            if Client::connect(&paths)?.is_some() {
                eprintln!("the daemon is already running");
                return Ok(Exit::Success);
            }
            client::start(&paths, &cpus_argument())?;
            Client::await_start(&paths)?;
            Ok(Exit::Success)
        }
        Some(jobs::DaemonAction::Stop { force }) => {
            stop(&paths, *force)?;
            Ok(Exit::Success)
        }
        Some(jobs::DaemonAction::Restart) => {
            // A signal works whatever protocol the daemon speaks, and leaves
            // its jobs running for the next daemon to recover.
            signal_stop(&paths, STOP_TIMEOUT)?;
            client::start(&paths, &cpus_argument())?;
            Client::await_start(&paths)?;
            Ok(Exit::Success)
        }
        Some(jobs::DaemonAction::Status) => status(&paths),
    }
}

fn stop(paths: &Paths, force: bool) -> Result<(), Error> {
    let Some(mut client) = Client::connect(paths)? else {
        eprintln!("the daemon is not running");
        return Ok(());
    };
    let shutdown = if force {
        Shutdown::new().forced()
    } else {
        Shutdown::new()
    };
    match client.request(&Request::Shutdown(shutdown))? {
        Response::ShuttingDown => {}
        other => return Err(unexpected(&other)),
    }
    let deadline = Instant::now() + STOP_TIMEOUT;
    while Client::connect(paths)?.is_some() {
        if Instant::now() >= deadline {
            return Err(Error::Protocol("the daemon did not stop".to_owned()));
        }
        thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

fn status(paths: &Paths) -> Result<Exit, Error> {
    let Some(mut client) = Client::connect(paths)? else {
        println!("not running");
        return Ok(Exit::Code(1));
    };
    let jobs = match client.request(&Request::Status(Status::all()))? {
        Response::Jobs { jobs } => jobs,
        other => return Err(unexpected(&other)),
    };
    let count = |state| jobs.iter().filter(|job| job.state() == state).count();
    println!(
        "running ({}): {} running, {} orphaned, {} queued, {} stale",
        paths.socket().display(),
        count(JobState::Running),
        count(JobState::Orphaned),
        count(JobState::Queued),
        count(JobState::Stale),
    );
    Ok(Exit::Success)
}
