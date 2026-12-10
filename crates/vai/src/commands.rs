//! The subcommands that talk to the daemon.

use std::io::{self, Write};
use std::time::Duration;

use serde_json::json;
use vai_api::{
    Argv, Argvs, ArrayName, Client, JobId, JobRecord, JobState, LogRange, LogStream, Logs, Paths,
    Status, SubmitOptions,
};
use vai_daemon::{Config, DaemonError, serve, signal_stop};

use crate::cli::{Input, jobs};
use crate::error::Error;
use crate::input;
use crate::run::Exit;
use crate::shell;
use crate::style;

/// How long `daemon stop` waits for the daemon to go.
const STOP_TIMEOUT: Duration = Duration::from_secs(30);

/// The client of the daemon of this user, which starts it with this binary.
pub(crate) fn client() -> Result<Client, Error> {
    let program = std::env::current_exe().map_err(vai_api::Error::StartDaemon)?;
    Ok(Client::from_env()?.with_program(program))
}

/// What the commands that queue jobs submit them with. Variables of the
/// environment that are not UTF-8 cannot cross the socket and are left out,
/// with a warning.
pub(crate) fn options(settings: &jobs::Settings) -> SubmitOptions {
    warn_about_environment();
    let mut options = SubmitOptions::new()
        .cpus(settings.cpus)
        .threads(settings.threads);
    if let Some(label) = &settings.label {
        options = options.label(label);
    }
    if let Some(session) = &settings.session {
        options = options.session(session);
    }
    options
}

fn warn_about_environment() {
    for (name, value) in std::env::vars_os() {
        if name.to_str().is_none() || value.to_str().is_none() {
            style::warning(format!(
                "leaving out `{}`, which is not UTF-8",
                name.to_string_lossy()
            ));
        }
    }
}

/// The command as shell syntax, for listings.
pub(crate) fn shown(argv: &Argv) -> String {
    shell::quote(argv.words()).unwrap_or_else(|_| format!("{:?}", argv.words()))
}

pub async fn submit(args: &jobs::Submit) -> Result<Exit, Error> {
    if let Some(name) = &args.array {
        return submit_array(args, name).await;
    }
    let argv = Argv::new(args.argv.clone())?;
    let client = client()?;
    let options = options(&args.settings);
    let id = if args.oversubscribe {
        client.submit_oversubscribed(argv, options).await?
    } else {
        client.submit(argv, options).await?
    };
    if args.json {
        println!("{}", json!({ "id": id }));
    } else {
        println!("{id}");
    }
    Ok(Exit::Success)
}

async fn submit_array(args: &jobs::Submit, name: &ArrayName) -> Result<Exit, Error> {
    let argvs = Argvs::new(input::parse(&input::read(Input::Stdin)?)?)?;
    let ids = client()?
        .submit_array(name.clone(), argvs, options(&args.settings))
        .await?;
    if args.json {
        println!("{}", json!({ "array": name, "ids": ids }));
    } else {
        print_ids(&ids);
    }
    Ok(Exit::Success)
}

pub async fn ps(args: &jobs::Ps) -> Result<Exit, Error> {
    let status = Status {
        target: args.target.clone(),
        session: args.session.clone().filter(|_| !args.all),
    };
    let jobs = client()?.ps(status).await?;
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
                match (job.array(), job.index()) {
                    (Some(array), Some(index)) => format!("{array}.{index}"),
                    _ => String::new(),
                },
                job.label().unwrap_or("").to_owned(),
                shown(job.argv()),
            ]
        })
        .collect();
    let header = ["ID", "STATE", "CPUS", "ARRAY", "LABEL", "COMMAND"].map(str::to_owned);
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

pub async fn show(args: &jobs::Show) -> Result<Exit, Error> {
    let job = client()?.show(args.target.clone()).await?;
    println!(
        "{}",
        serde_json::to_string_pretty(&job).expect("records serialize")
    );
    Ok(Exit::Success)
}

pub async fn logs(args: &jobs::Logs) -> Result<Exit, Error> {
    let client = client()?;
    let range = match args.tail {
        Some(lines) => LogRange::Tail(lines as u64),
        None => LogRange::Offset(0),
    };
    let logs = Logs {
        target: args.target.clone(),
        stream: if args.stderr {
            LogStream::Stderr
        } else {
            LogStream::Stdout
        },
        range,
    };
    if !args.follow {
        write_stdout(client.logs(logs).await?.text.as_bytes())?;
        return Ok(Exit::Success);
    }
    let mut follow = client.follow(logs).await?;
    while let Some(bytes) = follow.next().await? {
        write_stdout(&bytes)?;
    }
    Ok(Exit::Success)
}

/// Writes `bytes` to standard output, reporting a reader that went away.
fn write_stdout(bytes: &[u8]) -> Result<(), Error> {
    let mut out = io::stdout().lock();
    out.write_all(bytes)
        .and_then(|()| out.flush())
        .map_err(Error::WriteStdout)
}

pub async fn wait(args: &jobs::Wait) -> Result<Exit, Error> {
    let waited = client()?.wait(args.targets.clone(), args.timeout).await?;
    let jobs = waited.jobs;
    if args.json {
        #[derive(serde::Serialize)]
        struct Waited<'a> {
            jobs: &'a [JobRecord],
            timed_out: bool,
        }
        let waited = Waited {
            jobs: &jobs,
            timed_out: waited.timed_out,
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

pub async fn cancel(args: &jobs::Targets) -> Result<Exit, Error> {
    print_ids(&client()?.cancel(args.targets.clone()).await?);
    Ok(Exit::Success)
}

pub async fn clean(args: &jobs::Clean) -> Result<Exit, Error> {
    let ids = client()?
        .clean(args.targets.clone(), args.older_than)
        .await?;
    print_ids(&ids);
    Ok(Exit::Success)
}

pub async fn resubmit(args: &jobs::Resubmit) -> Result<Exit, Error> {
    warn_about_environment();
    let client = client()?;
    let ids = if args.stale {
        client.resubmit_stale().await?
    } else {
        client.resubmit(args.targets.clone()).await?
    };
    print_ids(&ids);
    Ok(Exit::Success)
}

fn print_ids(ids: &[JobId]) {
    for id in ids {
        println!("{id}");
    }
}

/// `vai daemon` without an action: the daemon itself, in this process.
pub fn serve_daemon(args: &jobs::Daemon) -> Result<Exit, Error> {
    let paths = match &args.state_dir {
        Some(dir) => Paths::new(dir.clone()),
        None => client()?.paths().clone(),
    };
    let cpus = args.cpus.unwrap_or_else(Config::physical_cpus);
    let mut config = Config::new(cpus);
    if args.detach {
        config = config.detached();
    }
    if let Some(after) = args.exit_when_idle {
        config = config.exit_when_idle(after);
    }
    match serve(paths, config) {
        // A client raced another one to start the daemon and lost.
        Err(DaemonError::AlreadyRunning) if args.detach => Ok(Exit::Success),
        result => result.map(|()| Exit::Success).map_err(Error::from),
    }
}

/// `vai daemon <action>`.
pub async fn daemon(action: &jobs::DaemonAction, args: &jobs::Daemon) -> Result<Exit, Error> {
    let mut client = client()?;
    if let Some(after) = args.exit_when_idle {
        client = client.with_exit_when_idle(after);
    }
    match action {
        jobs::DaemonAction::Start => {
            if !client.start_daemon(args.cpus).await? {
                eprintln!("the daemon is already running");
            }
        }
        jobs::DaemonAction::Stop { force } => {
            if !client.stop_daemon(*force, STOP_TIMEOUT).await? {
                eprintln!("the daemon is not running");
            }
        }
        jobs::DaemonAction::Restart => {
            // A signal works whatever protocol the daemon speaks, and leaves
            // its jobs running for the next daemon to recover.
            signal_stop(client.paths(), STOP_TIMEOUT)?;
            client.start_daemon(args.cpus).await?;
        }
        jobs::DaemonAction::Status => return status(&client).await,
    }
    Ok(Exit::Success)
}

async fn status(client: &Client) -> Result<Exit, Error> {
    let Some(jobs) = client.ps_if_running().await? else {
        println!("not running");
        return Ok(Exit::Code(1));
    };
    let count = |state| jobs.iter().filter(|job| job.state() == state).count();
    println!(
        "running ({}): {} running, {} orphaned, {} queued, {} stale",
        client.paths().socket().display(),
        count(JobState::Running),
        count(JobState::Orphaned),
        count(JobState::Queued),
        count(JobState::Stale),
    );
    Ok(Exit::Success)
}

/// `vai tui`: the terminal UI over this user's daemon.
pub(crate) async fn tui() -> Result<Exit, Error> {
    vai_tui::run(client()?).await.map_err(Error::Tui)?;
    Ok(Exit::Success)
}
