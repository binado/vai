//! Spawning jobs, signalling their process groups, and recognizing a job's
//! process after the daemon restarts.

use std::collections::BTreeMap;
use std::io;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::Duration;

use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use vai_proto::{Exit, JobRecord, Process, Rusage};
use wait4::Wait4;

use crate::Store;

/// How long a cancelled job has between SIGTERM and SIGKILL.
pub(crate) const GRACE: Duration = Duration::from_secs(5);

/// How often a process group is checked while it should be ending.
const PROBE: Duration = Duration::from_millis(100);

/// Spawns `record`'s command with `env` and then `env_set` on top, leading its own process group, with
/// standard input on `/dev/null` and its output appended to its log files.
pub(crate) fn spawn(
    store: &Store,
    record: &JobRecord,
    env: &BTreeMap<String, String>,
    env_set: &BTreeMap<String, String>,
) -> io::Result<(Child, Process)> {
    let (stdout, stderr) = store
        .open_logs(record.id())
        .map_err(|error| io::Error::other(error.to_string()))?;
    let argv = record.argv();
    let child = Command::new(argv.program())
        .args(argv.args())
        .current_dir(record.cwd())
        .env_clear()
        .envs(env)
        .envs(env_set)
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .process_group(0)
        .spawn()?;
    let pid = child.id();
    // A command that exits at once may be gone before its start time is read:
    // it is then recognized by its group alone.
    let process = Process::new(pid, start_time(pid)).map_err(io::Error::other)?;
    Ok((child, process))
}

/// Reaps `child`, blocking the calling thread until it exits: its exit
/// status, and what it used.
pub(crate) fn reap(mut child: Child) -> io::Result<(ExitStatus, Rusage)> {
    let usage = loop {
        match child.wait4() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            result => break result?,
        }
    };
    let micros = |time: Duration| u64::try_from(time.as_micros()).unwrap_or(u64::MAX);
    let rusage = Rusage::new(
        usage.rusage.maxrss,
        micros(usage.rusage.utime),
        micros(usage.rusage.stime),
    );
    Ok((usage.status, rusage))
}

/// How `status` ended, as recorded.
pub(crate) fn exit(status: ExitStatus) -> Option<Exit> {
    status
        .code()
        .map(Exit::Code)
        .or_else(|| status.signal().map(Exit::Signal))
}

/// Whether `process` still runs as the job that recorded it. The kernel does
/// not reuse a pid while it names a live group, so a group that exists is the
/// job's, even after its leader was reaped and the leader's pid taken by
/// another process.
pub(crate) fn alive(process: &Process) -> bool {
    group_exists(process.pid())
}

/// Whether any process of group `pgid` is left.
pub(crate) fn group_exists(pgid: u32) -> bool {
    // EPERM means the group exists but is not ours to signal.
    group(pgid)
        .is_some_and(|group| matches!(killpg(group, None), Ok(()) | Err(nix::errno::Errno::EPERM)))
}

/// Sends `signal` to group `pgid`. A group that is already gone is not an
/// error; any other failure is logged.
pub(crate) fn signal_group(pgid: u32, signal: Signal) {
    if let Some(group) = group(pgid) {
        match killpg(group, signal) {
            Ok(()) | Err(nix::errno::Errno::ESRCH) => {}
            Err(error) => eprintln!("cannot send {signal} to process group {pgid}: {error}"),
        }
    }
}

/// Sends SIGTERM to group `pgid`, then SIGKILL if it is still there after
/// `grace`.
pub(crate) async fn terminate(pgid: u32, grace: Duration) {
    signal_group(pgid, Signal::SIGTERM);
    let deadline = tokio::time::Instant::now() + grace;
    while tokio::time::Instant::now() < deadline {
        if !group_exists(pgid) {
            return;
        }
        tokio::time::sleep(PROBE).await;
    }
    signal_group(pgid, Signal::SIGKILL);
}

/// Returns once no process of group `pgid` is left.
pub(crate) async fn until_group_gone(pgid: u32) {
    while group_exists(pgid) {
        tokio::time::sleep(PROBE).await;
    }
}

fn group(pgid: u32) -> Option<Pid> {
    // Group 0 and negative ids mean other groups to `killpg`.
    i32::try_from(pgid)
        .ok()
        .filter(|pgid| *pgid > 0)
        .map(Pid::from_raw)
}

/// When process `pid` started, in clock ticks since boot.
#[cfg(target_os = "linux")]
pub(crate) fn start_time(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name, in parentheses, may hold spaces; fields after it are
    // numbered from 3, and the start time is field 22.
    let (_, fields) = stat.rsplit_once(')')?;
    fields.split_whitespace().nth(19)?.parse().ok()
}

/// When process `pid` started, in microseconds since the Unix epoch.
#[cfg(target_os = "macos")]
pub(crate) fn start_time(pid: u32) -> Option<u64> {
    use libproc::bsd_info::BSDInfo;
    use libproc::proc_pid::pidinfo;

    let info = pidinfo::<BSDInfo>(i32::try_from(pid).ok()?, 0).ok()?;
    Some(info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec)
}

/// Unknown on other systems: a recorded process is recognized by its group
/// alone.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) fn start_time(_pid: u32) -> Option<u64> {
    None
}
