//! Run the commands and show what happens.

use std::process::{Command, ExitStatus};
use std::thread;
use std::time::Duration;

use crate::error::Error;
use crate::style;
use crate::ui::{self, Progress, Stream};
use vai_exec::{Finished, Observer, Outcome};

/// The shell convention for termination by SIGINT.
pub const INTERRUPTED: i32 = 130;

/// How long a second signal waits for the killed commands' held output to be
/// written before vai exits anyway.
const FLUSH_GRACE: Duration = Duration::from_secs(1);

/// How the run ended, as far as the exit status is concerned.
#[derive(Debug)]
pub enum Exit {
    /// Every command that ran exited successfully.
    Success,
    /// A command exited unsuccessfully; this is the first such status.
    Failed(ExitStatus),
    /// The run was interrupted by Ctrl-C, SIGTERM or SIGHUP.
    Interrupted,
    /// A daemon subcommand ended with this exit code.
    Code(i32),
}

/// Runs the commands, up to the requested number at once. Without commands
/// nothing happens: no warning, no log directory.
///
/// Output is grouped per command and written when it finishes, or with `--progress`
/// replaced by a spinner per command.
pub fn execute(commands: Vec<Command>, run: crate::cli::Run) -> Result<Exit, Error> {
    if commands.is_empty() {
        return Ok(Exit::Success);
    }
    let progress = run.progress();

    install_signal_handler(run.cancel());
    if progress && !run.logs() {
        style::warning(
            "no log directory set, command output is discarded; use --log-dir to keep it",
        );
    }

    let observer: Box<dyn Observer> = if progress {
        Box::new(Progress::new())
    } else {
        Box::new(Stream::new())
    };
    let report = vai_exec::run(commands, &run.options(), observer.as_ref())?;
    // Release the spinners before anything else is written to stderr.
    drop(observer);

    let interrupted = report.outcome == Outcome::Interrupted;
    if !interrupted {
        ui::report_failures(&report.finished, progress);
        let failed = report.finished.iter().any(Finished::failed);
        if progress && report.run_dir.is_none() && failed {
            ui::discarded_hint();
        }
    }
    if let Some(dir) = &report.run_dir {
        eprintln!("logs: {}/", dir.display());
    }

    if interrupted {
        return Ok(Exit::Interrupted);
    }
    // Every failure was listed above; the first decides the exit status.
    match report.finished.into_iter().find(Finished::failed) {
        None => Ok(Exit::Success),
        Some(first) => match first.result {
            Ok(status) => Ok(Exit::Failed(status)),
            Err(error) => Err(error.into()),
        },
    }
}

/// The first SIGINT, SIGTERM or SIGHUP stops new commands and terminates the
/// running ones. The second kills them, so their pipes close and their held
/// output is written as the run ends, and exits after [`FLUSH_GRACE`] if the run
/// has not ended by then. A third exits at once.
fn install_signal_handler(cancel: &vai_exec::Cancel) {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let cancel = cancel.clone();
    let signals = AtomicUsize::new(0);
    // Without the handler, a signal keeps its default effect of ending vai at once.
    let _ = ctrlc::set_handler(move || match signals.fetch_add(1, Ordering::SeqCst) {
        0 => cancel.terminate(),
        1 => {
            cancel.kill();
            // The handler thread must stay free for a third signal.
            thread::spawn(|| {
                thread::sleep(FLUSH_GRACE);
                std::process::exit(INTERRUPTED);
            });
        }
        _ => std::process::exit(INTERRUPTED),
    });
}
