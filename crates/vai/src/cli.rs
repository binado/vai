use std::num::{NonZeroU32, NonZeroUsize};
use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::{Args, Parser, Subcommand};

use vai_exec::{Cancel, Capture, Options};
use vai_proto::{SweepName, Target, Threads};

/// Parsed `vai` command-line arguments.
#[derive(Debug, Parser)]
#[command(
    name = "vai",
    version,
    styles = crate::style::help(),
    about = "Run argv commands read as JSON Lines",
    arg_required_else_help = true
)]
pub struct Cli {
    /// What to do.
    #[command(subcommand)]
    pub command: Command,
}

/// A `vai` subcommand.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Run commands read as JSON Lines, one argv array per line, here and now.
    #[command(
        override_usage = "vai run [INPUT] [-j <N>] [--keep-going] [--progress] [--log-dir <DIR>]"
    )]
    Run(RunArgs),
    /// Queue a job with the daemon.
    Submit(jobs::Submit),
    /// Queue stale jobs again, capturing the environment anew.
    Resubmit(jobs::Resubmit),
    /// List jobs.
    Ps(jobs::Ps),
    /// Show a job's record.
    Show(jobs::Show),
    /// Show a job's output.
    Logs(jobs::Logs),
    /// Wait for jobs to finish.
    Wait(jobs::Wait),
    /// Cancel jobs.
    Cancel(jobs::Targets),
    /// Hold queued jobs back from starting.
    Pause(jobs::Targets),
    /// Queue paused jobs again.
    Resume(jobs::Targets),
    /// Delete finished jobs' directories.
    Clean(jobs::Clean),
    /// Run or control the daemon.
    Daemon(jobs::Daemon),
    /// Serve the daemon's jobs to an agent over MCP on standard input and output.
    Mcp,
}

/// Arguments of `vai run`.
#[derive(Debug, Args)]
pub struct RunArgs {
    /// JSON Lines file of commands, one array of strings per line. Absent or `-`
    /// reads standard input.
    ///
    /// The first string of each array is the program and the rest are its
    /// arguments; it is run directly, never through a shell. Blank lines are skipped.
    #[arg(value_name = "INPUT")]
    pub input: Option<PathBuf>,

    /// Run up to N commands at once.
    ///
    /// The default, 1, runs them one at a time, in order; the output has the same
    /// form for every N.
    #[arg(short = 'j', long, value_name = "N", default_value = "1")]
    pub jobs: NonZeroUsize,

    /// Run every command even after one fails, then exit with the first failure's status.
    #[arg(long)]
    pub keep_going: bool,

    /// Show a spinner per command instead of its output.
    ///
    /// Output is not shown: it goes to the logs given by --log-dir, else it is discarded.
    #[arg(long, short = 'p')]
    pub progress: bool,

    /// Also write each command's raw output under this directory.
    #[arg(long, value_name = "DIR", env = "VAI_LOG_DIR")]
    pub log_dir: Option<PathBuf>,
}

/// Where the commands are read from.
#[derive(Debug)]
pub enum Input<'a> {
    /// Standard input.
    Stdin,
    /// A file.
    File(&'a Path),
}

/// How the commands are run, with the flag combinations already resolved.
#[derive(Debug)]
pub struct Run {
    workers: NonZeroUsize,
    keep_going: bool,
    progress: bool,
    log_dir: Option<PathBuf>,
    cancel: Cancel,
}

impl Run {
    /// The runner's options, sharing this run's [`Cancel`].
    pub fn options(&self) -> Options {
        Options {
            workers: self.workers,
            keep_going: self.keep_going,
            capture: if self.progress {
                Capture::Log
            } else {
                Capture::Lines
            },
            log_dir: self.log_dir.clone(),
            cancel: self.cancel.clone(),
        }
    }

    /// Show spinners instead of the commands' output.
    pub fn progress(&self) -> bool {
        self.progress
    }

    /// Whether each command's output is also written to a log file.
    pub fn logs(&self) -> bool {
        self.log_dir.is_some()
    }

    /// Ends the run from another thread.
    pub fn cancel(&self) -> &Cancel {
        &self.cancel
    }
}

impl RunArgs {
    /// Where to read the commands: a path of `-`, like no path, is standard input.
    pub fn input(&self) -> Input<'_> {
        match self.input.as_deref() {
            None => Input::Stdin,
            Some(path) if path == Path::new("-") => Input::Stdin,
            Some(path) => Input::File(path),
        }
    }

    /// Resolves the parsed flags into how the commands run.
    pub fn mode(&self) -> Run {
        Run {
            workers: self.jobs,
            keep_going: self.keep_going,
            progress: self.progress,
            log_dir: self.log_dir.clone(),
            cancel: Cancel::new(),
        }
    }
}

/// The arguments of the subcommands that talk to the daemon.
pub mod jobs {
    use super::*;

    /// Arguments of `vai submit`.
    #[derive(Debug, Args)]
    pub struct Submit {
        /// CPUs the job reserves from the shared budget.
        #[arg(long, value_name = "N", default_value = "1")]
        pub cpus: NonZeroU32,

        /// Thread variables (`OMP_NUM_THREADS`, …): `auto` (= --cpus), a number, or `off`.
        #[arg(long, value_name = "auto|N|off", default_value = "auto")]
        pub threads: Threads,

        /// Free text shown next to the job.
        #[arg(long, value_name = "L")]
        pub label: Option<String>,

        /// The session that submits the job.
        #[arg(long, value_name = "ID", env = "VAI_SESSION")]
        pub session: Option<String>,

        /// Print `{"id": N}` instead of the id.
        #[arg(long)]
        pub json: bool,

        /// Submit every line of standard input as one job of this sweep.
        #[arg(long, value_name = "NAME")]
        pub sweep: Option<SweepName>,

        /// Run at most N jobs of the sweep at once.
        #[arg(long, value_name = "N", conflicts_with = "argv")]
        pub max_running: Option<NonZeroUsize>,

        /// The command, after `--`.
        #[arg(
            last = true,
            value_name = "ARGV",
            required_unless_present = "sweep",
            conflicts_with = "sweep"
        )]
        pub argv: Vec<String>,
    }

    /// Arguments of `vai resubmit`.
    #[derive(Debug, Args)]
    pub struct Resubmit {
        /// Jobs or sweeps: `<id>`, `<sweep>.<index>` or `<sweep>`.
        #[arg(value_name = "TARGET", required_unless_present = "stale")]
        pub targets: Vec<Target>,

        /// Every stale job.
        #[arg(long, conflicts_with = "targets")]
        pub stale: bool,
    }

    /// Arguments of `vai ps`.
    #[derive(Debug, Args)]
    pub struct Ps {
        /// Only this job or sweep.
        #[arg(value_name = "TARGET")]
        pub target: Option<Target>,

        /// Jobs of every session, not only the caller's.
        #[arg(long)]
        pub all: bool,

        /// The caller's session; without one, or with `--all`, every job is listed.
        #[arg(long, value_name = "ID", env = "VAI_SESSION")]
        pub session: Option<String>,

        /// Print JSON.
        #[arg(long)]
        pub json: bool,
    }

    /// Arguments of `vai show`.
    #[derive(Debug, Args)]
    pub struct Show {
        /// The job.
        #[arg(value_name = "TARGET")]
        pub target: Target,
    }

    /// Arguments of `vai logs`.
    #[derive(Debug, Args)]
    pub struct Logs {
        /// The job.
        #[arg(value_name = "TARGET")]
        pub target: Target,

        /// Only the last N lines.
        #[arg(long, value_name = "N")]
        pub tail: Option<usize>,

        /// Keep printing output as it is written.
        #[arg(long)]
        pub follow: bool,

        /// Standard error instead of standard output.
        #[arg(long)]
        pub stderr: bool,
    }

    /// Arguments of `vai wait`.
    #[derive(Debug, Args)]
    pub struct Wait {
        /// Jobs or sweeps: `<id>`, `<sweep>.<index>` or `<sweep>`.
        #[arg(value_name = "TARGET", required = true)]
        pub targets: Vec<Target>,

        /// Return after this long even if jobs are still running: `90s`, `10m`, `2h`.
        #[arg(long, value_name = "DURATION", value_parser = super::duration)]
        pub timeout: Option<Duration>,

        /// Print JSON.
        #[arg(long)]
        pub json: bool,
    }

    /// Jobs or sweeps to act on.
    #[derive(Debug, Args)]
    pub struct Targets {
        /// Jobs or sweeps: `<id>`, `<sweep>.<index>` or `<sweep>`.
        #[arg(value_name = "TARGET", required = true)]
        pub targets: Vec<Target>,
    }

    /// Arguments of `vai clean`.
    #[derive(Debug, Args)]
    pub struct Clean {
        /// Jobs or sweeps: `<id>`, `<sweep>.<index>` or `<sweep>`. Without any, every finished job.
        #[arg(value_name = "TARGET")]
        pub targets: Vec<Target>,

        /// Only jobs that ended at least this long ago: `90s`, `10m`, `2h`, `30d`.
        #[arg(long, value_name = "DURATION", value_parser = super::duration)]
        pub older_than: Option<Duration>,
    }

    /// Arguments of `vai daemon`.
    #[derive(Debug, Args)]
    pub struct Daemon {
        /// Without one, run the daemon in the foreground.
        #[command(subcommand)]
        pub action: Option<DaemonAction>,

        /// The CPU budget shared by all jobs. Defaults to the number of physical cores.
        #[arg(long, value_name = "N", env = "VAI_CPUS", global = true)]
        pub cpus: Option<NonZeroU32>,

        /// Leave the terminal's session first; used when a client starts the daemon.
        #[arg(long, hide = true)]
        pub detach: bool,
    }

    /// What `vai daemon` does.
    #[derive(Debug, Subcommand)]
    pub enum DaemonAction {
        /// Start the daemon in the background.
        Start,
        /// Stop the daemon; refused while jobs run, unless --force.
        Stop {
            /// Cancel running jobs first.
            #[arg(long)]
            force: bool,
        },
        /// Stop and start the daemon.
        Restart,
        /// Say whether the daemon runs, and how many jobs it holds.
        Status,
    }
}

/// Parses `<number><unit>` with unit `s`, `m`, `h` or `d`, or plain seconds.
fn duration(text: &str) -> Result<Duration, String> {
    let invalid = || format!("`{text}` is not a duration such as `90s`, `10m` or `2h` or `30d`");
    let (number, scale) = match text.as_bytes().last() {
        Some(b's') => (&text[..text.len() - 1], 1),
        Some(b'm') => (&text[..text.len() - 1], 60),
        Some(b'h') => (&text[..text.len() - 1], 3600),
        Some(b'd') => (&text[..text.len() - 1], 86400),
        _ => (text, 1),
    };
    if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid());
    }
    let seconds: u64 = number.parse().map_err(|_| invalid())?;
    seconds
        .checked_mul(scale)
        .map(Duration::from_secs)
        .ok_or_else(invalid)
}
