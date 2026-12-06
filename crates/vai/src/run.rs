//! `vai run`: queue the commands as an array, wait for it and print what the
//! jobs wrote.

use std::fs;
use std::io::{self, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use vai_api::{Argvs, ArrayName, Exit as JobExit, JobRecord, JobState, Target};

use crate::cli::RunArgs;
use crate::commands::{client, options, shown};
use crate::error::Error;
use crate::input;
use crate::style;

/// The shell convention for termination by SIGINT.
pub const INTERRUPTED: i32 = 130;

/// How often the wait is interrupted to look for a signal.
const POLL: Duration = Duration::from_millis(100);

/// How a command ended, as far as the exit status is concerned.
#[derive(Debug)]
pub enum Exit {
    /// Every command succeeded.
    Success,
    /// The process exits with this code.
    Code(i32),
}

/// Signals received so far; the first cancels the array, the second exits.
static SIGNALS: AtomicUsize = AtomicUsize::new(0);

/// Queues the commands as an array named for this run, waits for every job,
/// then prints each job's output in input order, stdout and then stderr, so the
/// output of different commands never mixes. The first SIGINT, SIGTERM or
/// SIGHUP cancels the array; a second exits at once and leaves the daemon to
/// finish the cancelling.
///
/// Exits with the status of the first failed command in input order.
pub async fn run(args: &RunArgs) -> Result<Exit, Error> {
    let argvs = input::parse(&input::read(args.input())?)?;
    if argvs.is_empty() {
        return Ok(Exit::Success);
    }
    let client = client()?;
    let name = array_name();
    install_signal_handler();
    client
        .submit_array(name.clone(), Argvs::new(argvs)?, options(&args.settings))
        .await?;
    let target = Target::Array(name);

    let mut cancelled = false;
    let jobs = loop {
        if SIGNALS.load(Ordering::SeqCst) > 0 && !cancelled {
            cancelled = true;
            client.cancel(vec![target.clone()]).await?;
        }
        let waited = client.wait(vec![target.clone()], Some(POLL)).await?;
        if !waited.timed_out {
            break waited.jobs;
        }
    };

    let mut jobs = jobs;
    jobs.sort_by_key(|job| job.index());
    for job in &jobs {
        copy(&client.paths().stdout(job.id()), &mut io::stdout().lock())
            .map_err(Error::WriteStdout)?;
        copy(&client.paths().stderr(job.id()), &mut io::stderr().lock())
            .map_err(Error::WriteStdout)?;
    }
    if cancelled {
        return Ok(Exit::Code(INTERRUPTED));
    }
    let failed: Vec<_> = jobs
        .iter()
        .filter(|job| job.state() != JobState::Succeeded)
        .collect();
    for job in &failed {
        let how = match job.exit() {
            Some(JobExit::Code(code)) => format!("exit status: {code}"),
            Some(JobExit::Signal(signal)) => format!("signal: {signal}"),
            None => job.state().to_string(),
        };
        let line = format!("✗ {} ({how})", shown(job.argv()));
        eprintln!("{}", style::failure().apply_to(line));
    }
    Ok(match failed.first() {
        None => Exit::Success,
        Some(job) => Exit::Code(status(job)),
    })
}

/// A name no other `vai run` of this user has: the process and the moment.
fn array_name() -> ArrayName {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis());
    format!("run-{}-{millis}", std::process::id())
        .parse()
        .expect("letters, digits and `-`, not only digits")
}

/// The exit status a failed job gives vai: its own, `128 + signal` when it was
/// killed, and 1 when it has none, as when it could not start.
fn status(job: &JobRecord) -> i32 {
    match job.exit() {
        Some(JobExit::Code(code)) if code != 0 => code,
        Some(JobExit::Signal(signal)) => 128 + signal,
        _ => 1,
    }
}

/// Writes the file at `path` to `out`, ending with a newline, or nothing when
/// the job wrote nothing or never started.
fn copy(path: &std::path::Path, out: &mut impl Write) -> io::Result<()> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    out.write_all(&bytes)?;
    if bytes.last().is_some_and(|byte| *byte != b'\n') {
        out.write_all(b"\n")?;
    }
    out.flush()
}

/// The first SIGINT, SIGTERM or SIGHUP is noted, so the array is cancelled; the
/// second exits at once.
fn install_signal_handler() {
    // Without the handler, a signal keeps its default effect of ending vai at once.
    let _ = ctrlc::set_handler(|| {
        if SIGNALS.fetch_add(1, Ordering::SeqCst) > 0 {
            std::process::exit(INTERRUPTED);
        }
    });
}
