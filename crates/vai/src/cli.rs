use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::{Args, Parser, Subcommand};

use vai_api::{ArrayName, Target, Threads};

/// Parsed `vai` command-line arguments.
#[derive(Debug, Parser)]
#[command(
    name = "vai",
    version,
    styles = crate::style::help(),
    about = "Run argv commands read as JSON Lines, under a shared CPU budget",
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
    /// Run commands read as JSON Lines, one argv array per line, and wait for them.
    Run(RunArgs),
    /// Queue a job with the daemon.
    #[command(alias = "submit")]
    Add(jobs::Add),
    /// Queue stale jobs again, capturing the environment anew.
    #[command(alias = "resubmit")]
    Requeue(jobs::Requeue),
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
    /// Delete finished jobs' directories.
    Clean(jobs::Clean),
    /// Run or control the daemon.
    Daemon(jobs::Daemon),
    /// Serve the daemon's jobs to an agent over MCP on standard input and output.
    Mcp,
    /// Browse the queue in a terminal UI.
    Tui,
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

    /// What each command asks of the daemon.
    #[command(flatten)]
    pub settings: jobs::Settings,
}

/// Where the commands are read from.
#[derive(Clone, Copy, Debug)]
pub enum Input<'a> {
    /// Standard input.
    Stdin,
    /// A file.
    File(&'a Path),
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
}

/// The arguments of the subcommands that talk to the daemon.
pub mod jobs {
    use super::{Args, ArrayName, Duration, NonZeroU32, PathBuf, Subcommand, Target, Threads};

    /// What a job asks of the daemon, for `vai add` and `vai run`.
    #[derive(Debug, Args)]
    pub struct Settings {
        /// CPUs each job reserves from the shared budget.
        #[arg(long, value_name = "N", default_value = "1")]
        pub cpus: NonZeroU32,

        /// Thread variables (`OMP_NUM_THREADS`, …): `auto` (= --cpus), a number, or `off`.
        #[arg(long, value_name = "auto|N|off", default_value = "auto")]
        pub threads: Threads,

        /// Free text shown next to the job.
        #[arg(long, value_name = "L")]
        pub label: Option<String>,

        /// The session that adds the job.
        #[arg(long, value_name = "ID", env = "VAI_SESSION")]
        pub session: Option<String>,
    }

    /// Arguments of `vai add`.
    #[derive(Debug, Args)]
    pub struct Add {
        #[command(flatten)]
        pub settings: Settings,

        /// Start the job even when the shared CPU budget is full.
        #[arg(short = 'O', long, conflicts_with = "array")]
        pub oversubscribe: bool,

        /// Print `{"id": N}` instead of the id.
        #[arg(long)]
        pub json: bool,

        /// Add every line of standard input as one job of this array.
        #[arg(long, value_name = "NAME")]
        pub array: Option<ArrayName>,

        /// The command, after `--`.
        #[arg(
            last = true,
            value_name = "ARGV",
            required_unless_present = "array",
            conflicts_with = "array"
        )]
        pub argv: Vec<String>,
    }

    /// Arguments of `vai requeue`.
    #[derive(Debug, Args)]
    pub struct Requeue {
        /// Jobs or arrays: `<id>`, `<array>.<index>` or `<array>`.
        #[arg(value_name = "TARGET", required_unless_present = "stale")]
        pub targets: Vec<Target>,

        /// Every stale job.
        #[arg(long, conflicts_with = "targets")]
        pub stale: bool,
    }

    /// Arguments of `vai ps`.
    #[derive(Debug, Args)]
    pub struct Ps {
        /// Only this job or array.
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
        /// Jobs or arrays: `<id>`, `<array>.<index>` or `<array>`.
        #[arg(value_name = "TARGET", required = true)]
        pub targets: Vec<Target>,

        /// Return after this long even if jobs are still running: `90s`, `10m`, `2h`.
        #[arg(long, value_name = "DURATION", value_parser = super::duration)]
        pub timeout: Option<Duration>,

        /// Print JSON.
        #[arg(long)]
        pub json: bool,
    }

    /// Jobs or arrays to act on.
    #[derive(Debug, Args)]
    pub struct Targets {
        /// Jobs or arrays: `<id>`, `<array>.<index>` or `<array>`.
        #[arg(value_name = "TARGET", required = true)]
        pub targets: Vec<Target>,
    }

    /// Arguments of `vai clean`.
    #[derive(Debug, Args)]
    pub struct Clean {
        /// Jobs or arrays: `<id>`, `<array>.<index>` or `<array>`. Without any, every finished job.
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

        /// Exit once no job is queued or running and no client is connected for
        /// this long: `500ms`, `90s`, `10m`. By default the daemon never exits on its own.
        #[arg(long, value_name = "DURATION", env = "VAI_DAEMON_EXIT_WHEN_IDLE", value_parser = super::duration)]
        pub exit_when_idle: Option<Duration>,

        /// Leave the terminal's session first; used when a client starts the daemon.
        #[arg(long, hide = true)]
        pub detach: bool,

        /// Keep the daemon's files here, not in the user's state directory; passed by
        /// clients that were given another one.
        #[arg(long, hide = true, value_name = "DIR")]
        pub state_dir: Option<PathBuf>,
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

fn duration(text: &str) -> Result<Duration, String> {
    vai_api::parse_duration(text)
}
