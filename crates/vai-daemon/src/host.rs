use std::process::ExitCode;

use vai_api::{DaemonMode, Paths};

use crate::{Config, DaemonError, serve};

/// For a program that starts the daemon with
/// [`Client::with_current_exe`](vai_api::Client::with_current_exe): call it
/// first thing in `main`. When this process was launched as the daemon it
/// serves until the daemon stops and returns the exit code; otherwise it does
/// nothing and returns `None`.
///
/// ```no_run
/// fn main() -> std::process::ExitCode {
///     if let Some(code) = vai_daemon::run_if_daemon_mode() {
///         return code;
///     }
///     // the program's own CLI
///     std::process::ExitCode::SUCCESS
/// }
/// ```
pub fn run_if_daemon_mode() -> Option<ExitCode> {
    let mode = match DaemonMode::from_env()? {
        Ok(mode) => mode,
        Err(message) => {
            eprintln!("vai: {message}");
            return Some(ExitCode::FAILURE);
        }
    };
    let cpus = mode.cpus().unwrap_or_else(Config::physical_cpus);
    let mut config = Config::new(cpus).detached();
    if let Some(after) = mode.exit_when_idle() {
        config = config.exit_when_idle(after);
    }
    Some(
        match serve(Paths::new(mode.state_dir().to_path_buf()), config) {
            // A client raced another one to start the daemon and lost.
            Ok(()) | Err(DaemonError::AlreadyRunning) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("vai: {error}");
                ExitCode::FAILURE
            }
        },
    )
}
