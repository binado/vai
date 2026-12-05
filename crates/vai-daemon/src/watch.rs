//! Waiting for an orphaned job to end. The daemon did not spawn it, so it
//! cannot `wait` for it: it waits for the leader's exit event, then probes the
//! process group until the leader's children are gone too.

use std::time::Duration;

use vai_proto::Process;

use crate::process::group_exists;

/// How often a process group that outlived its leader is probed.
const GROUP_PROBE: Duration = Duration::from_secs(5);

/// Returns once no process of `process`'s group is left.
pub(crate) async fn until_gone(process: Process, group_probe: Option<Duration>) {
    leader_exit(process.pid()).await;
    while group_exists(process.pid()) {
        tokio::time::sleep(group_probe.unwrap_or(GROUP_PROBE)).await;
    }
}

/// How often the blocking wait checks whether the daemon is stopping.
#[cfg(any(target_os = "linux", target_os = "macos"))]
const STOP_CHECK: Duration = Duration::from_millis(200);

/// Sets its flag when dropped, which is when the waiting task is cancelled.
#[cfg(any(target_os = "linux", target_os = "macos"))]
struct StopOnDrop(std::sync::Arc<std::sync::atomic::AtomicBool>);

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Returns when process `pid` exits, or at once when it cannot be watched,
/// for example because it is already gone. The wait blocks one thread of the
/// blocking pool; orphans are few. Dropping the future ends the wait within
/// [`STOP_CHECK`], so a stopping runtime does not wait for the orphan.
#[cfg(any(target_os = "linux", target_os = "macos"))]
async fn leader_exit(pid: u32) {
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let _stop_on_drop = StopOnDrop(stop.clone());
    let _ = tokio::task::spawn_blocking(move || block_until_exit(pid, &stop)).await;
}

#[cfg(target_os = "macos")]
fn block_until_exit(pid: u32, stop: &std::sync::atomic::AtomicBool) {
    use std::sync::atomic::Ordering;

    use nix::libc::timespec;
    use nix::sys::event::{EvFlags, EventFilter, FilterFlag, KEvent, Kqueue};

    let Ok(kqueue) = Kqueue::new() else { return };
    let Ok(ident) = usize::try_from(pid) else {
        return;
    };
    let exit = KEvent::new(
        ident,
        EventFilter::EVFILT_PROC,
        EvFlags::EV_ADD | EvFlags::EV_ONESHOT,
        FilterFlag::NOTE_EXIT,
        0,
        0,
    );
    let timeout = timespec {
        tv_sec: 0,
        tv_nsec: i64::try_from(STOP_CHECK.as_nanos()).unwrap_or(0),
    };
    // Registers on the first call. A process that is already gone makes it
    // return at once with an `EV_ERROR` event (ESRCH).
    let mut changes: &[KEvent] = &[exit];
    let mut events = [exit];
    while !stop.load(Ordering::Relaxed) {
        match kqueue.kevent(changes, &mut events, Some(timeout)) {
            Ok(0) => changes = &[],
            _ => return,
        }
    }
}

#[cfg(target_os = "linux")]
fn block_until_exit(pid: u32, stop: &std::sync::atomic::AtomicBool) {
    use std::sync::atomic::Ordering;

    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use rustix::process::{Pid, PidfdFlags, pidfd_open};

    let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
        return;
    };
    // Without pidfd (Linux before 5.3), fall back to probing the group.
    let Ok(fd) = pidfd_open(pid, PidfdFlags::empty()) else {
        return;
    };
    let timeout = Timespec {
        tv_sec: 0,
        tv_nsec: i64::try_from(STOP_CHECK.as_nanos()).unwrap_or(0),
    };
    let mut fds = [PollFd::new(&fd, PollFlags::IN)];
    while !stop.load(Ordering::Relaxed) {
        match poll(&mut fds, Some(&timeout)) {
            Ok(0) | Err(rustix::io::Errno::INTR) => {}
            _ => return,
        }
    }
}

/// Other systems probe the group from the start.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
async fn leader_exit(_pid: u32) {}
