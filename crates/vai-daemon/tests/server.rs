use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::task::JoinHandle;
use vai_api::Paths;
use vai_api::{
    Argv, Argvs, Cancel, Exit, Handshake, JobId, JobRecord, JobState, LogRange, LogStream, Logs,
    Process, Request, RequestError, Response, Resubmit, Show, Shutdown, Status, Submit,
    SubmitArray, Target, Threads, Wait,
};
use vai_daemon::{Config, DaemonError, Store, run};

struct Daemon {
    dir: tempfile::TempDir,
    paths: Paths,
    task: JoinHandle<Result<(), DaemonError>>,
}

fn temp() -> (tempfile::TempDir, Paths) {
    // Short, so the socket path fits in `sun_path`.
    let dir = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
    let paths = Paths::new(dir.path().join("vai"));
    (dir, paths)
}

fn config(cpus: u32) -> Config {
    Config::new(NonZeroU32::new(cpus).unwrap())
        .with_grace(Duration::from_millis(500))
        .with_group_probe(Duration::from_millis(50))
}

async fn start(cpus: u32) -> Daemon {
    let (dir, paths) = temp();
    start_in(dir, paths, cpus).await
}

async fn start_in(dir: tempfile::TempDir, paths: Paths, cpus: u32) -> Daemon {
    let task = tokio::spawn(run(paths.clone(), config(cpus)));
    for _ in 0..200 {
        if UnixStream::connect(paths.socket()).await.is_ok() {
            return Daemon { dir, paths, task };
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the daemon did not start: {:?}", task.await);
}

impl Daemon {
    async fn send_line(&self, line: &str) -> (Handshake, Response) {
        let stream = UnixStream::connect(self.paths.socket()).await.unwrap();
        let (read, mut write) = stream.into_split();
        let mut lines = BufReader::new(read).lines();
        let handshake = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        write
            .write_all(format!("{line}\n").as_bytes())
            .await
            .unwrap();
        let response = lines.next_line().await.unwrap().unwrap();
        (handshake, serde_json::from_str(&response).unwrap())
    }

    async fn request(&self, request: Request) -> Response {
        self.send_line(&serde_json::to_string(&request).unwrap())
            .await
            .1
    }

    async fn submit(&self, cpus: u32, words: &[&str]) -> JobId {
        let words = words.iter().map(|word| (*word).to_owned()).collect();
        let submit = Submit {
            cpus: NonZeroU32::new(cpus).unwrap(),
            env: BTreeMap::from([("PATH".to_owned(), std::env::var("PATH").unwrap())]),
            ..Submit::new(Argv::new(words).unwrap(), PathBuf::from("/"))
        };
        match self.request(Request::Submit(submit)).await {
            Response::Submitted { id } => id,
            other => panic!("not submitted: {other:?}"),
        }
    }

    async fn submit_env(&self, cpus: u32, threads: Threads) -> JobId {
        let argv = Argv::new(vec!["env".to_owned()]).unwrap();
        let submit = Submit {
            cpus: NonZeroU32::new(cpus).unwrap(),
            threads,
            env: BTreeMap::from([
                ("PATH".to_owned(), std::env::var("PATH").unwrap()),
                ("OMP_NUM_THREADS".to_owned(), "99".to_owned()),
            ]),
            ..Submit::new(argv, PathBuf::from("/"))
        };
        match self.request(Request::Submit(submit)).await {
            Response::Submitted { id } => id,
            other => panic!("not submitted: {other:?}"),
        }
    }

    async fn wait(&self, ids: &[JobId], timeout: Option<Duration>) -> (Vec<JobRecord>, bool) {
        let wait = Wait {
            targets: ids.iter().copied().map(Target::Job).collect(),
            timeout_ms: timeout.map(|timeout| u64::try_from(timeout.as_millis()).unwrap()),
        };
        match self.request(Request::Wait(wait)).await {
            Response::Waited { jobs, timed_out } => (jobs, timed_out),
            other => panic!("not waited: {other:?}"),
        }
    }

    async fn show(&self, id: JobId) -> JobRecord {
        match self
            .request(Request::Show(Show {
                target: Target::Job(id),
            }))
            .await
        {
            Response::Job { job } => *job,
            other => panic!("not shown: {other:?}"),
        }
    }

    async fn logs(&self, logs: Logs) -> (String, u64) {
        match self.request(Request::Logs(logs)).await {
            Response::Logs { text, next_offset } => (text, next_offset),
            other => panic!("no logs: {other:?}"),
        }
    }

    async fn until_state(&self, id: JobId, state: JobState) {
        for _ in 0..1000 {
            if self.show(id).await.state() == state {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("job {id} never became {state}");
    }

    /// Stops the daemon, returning its directory for a look after.
    async fn shut_down(self) -> tempfile::TempDir {
        let response = self
            .request(Request::Shutdown(Shutdown { force: true }))
            .await;
        assert_eq!(response, Response::ShuttingDown);
        self.task.await.unwrap().unwrap();
        assert!(!self.paths.socket().exists(), "the socket is removed");
        self.dir
    }
}

fn group_exists(pid: u32) -> bool {
    let group = nix::unistd::Pid::from_raw(i32::try_from(pid).unwrap());
    nix::sys::signal::killpg(group, None).is_ok()
}

/// Polls `done` until it holds, failing after ten seconds.
async fn until(what: &str, mut done: impl FnMut() -> bool) {
    for _ in 0..1000 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for {what}");
}

/// A script whose leader dies on SIGTERM while a child ignores it, and that
/// creates `ready` once the child does.
fn stubborn(ready: &std::path::Path) -> String {
    format!(
        r#"sh -c 'trap "" TERM; touch {}; sleep 30' & sleep 30"#,
        ready.display()
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn the_handshake_comes_first_and_bad_lines_are_refused() {
    let daemon = start(1).await;
    let (handshake, response) = daemon.send_line("{\"type\":\"launch\"}").await;
    assert_eq!(handshake, Handshake::new(env!("CARGO_PKG_VERSION")));
    assert!(
        matches!(
            response,
            Response::Error {
                error: RequestError::BadRequest { .. }
            }
        ),
        "{response:?}"
    );
    daemon.shut_down().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_runs_to_success_with_its_output_in_its_logs() {
    let daemon = start(2).await;
    let id = daemon
        .submit(1, &["sh", "-c", "echo out; echo err >&2"])
        .await;

    let (jobs, timed_out) = daemon.wait(&[id], None).await;

    assert!(!timed_out);
    assert_eq!(jobs[0].state(), JobState::Succeeded);
    assert_eq!(jobs[0].exit(), Some(Exit::Code(0)));
    assert!(jobs[0].process().is_some() && jobs[0].ended_ms().is_some());
    assert!(jobs[0].rusage().is_some());
    assert_eq!(daemon.logs(Logs::new(Target::Job(id))).await.0, "out\n");
    let stderr = Logs {
        stream: LogStream::Stderr,
        ..Logs::new(Target::Job(id))
    };
    assert_eq!(daemon.logs(stderr).await.0, "err\n");
    let store = Store::open(daemon.paths.clone()).unwrap();
    assert_eq!(store.read(id).unwrap(), jobs[0], "meta.json is up to date");
    assert_eq!(store.next_id().unwrap(), JobId::new(2));
    daemon.shut_down().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_records_its_peak_memory_and_cpu_time() {
    let daemon = start(1).await;
    // Sorting one 50 MB line holds it in memory and costs CPU time.
    let script = "head -c 50000000 /dev/zero | tr '\\0' a | sort >/dev/null";
    let id = daemon.submit(1, &["sh", "-c", script]).await;

    let (jobs, _) = daemon.wait(&[id], None).await;

    assert_eq!(jobs[0].state(), JobState::Succeeded);
    let usage = jobs[0].rusage().expect("a reaped job has a usage");
    assert!(usage.max_rss_bytes() >= 50_000_000, "{usage:?}");
    assert!(usage.user_us() + usage.system_us() > 0, "{usage:?}");
    let store = Store::open(daemon.paths.clone()).unwrap();
    assert_eq!(store.read(id).unwrap().rusage(), Some(usage));
    daemon.shut_down().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_or_unstartable_job_fails() {
    let daemon = start(1).await;
    let exits = daemon.submit(1, &["sh", "-c", "exit 3"]).await;
    let missing = daemon.submit(1, &["/no/such/program"]).await;

    let (jobs, _) = daemon.wait(&[exits, missing], None).await;

    assert_eq!(jobs[0].state(), JobState::Failed);
    assert_eq!(jobs[0].exit(), Some(Exit::Code(3)));
    assert!(jobs[0].rusage().is_some(), "a failed job was reaped too");
    assert_eq!(jobs[1].state(), JobState::Failed);
    assert_eq!(jobs[1].rusage(), None, "a job that did not start has none");
    let stderr = Logs {
        stream: LogStream::Stderr,
        ..Logs::new(Target::Job(missing))
    };
    let (text, _) = daemon.logs(stderr).await;
    assert!(text.starts_with("vai: failed to start:"), "{text}");
    assert!(
        text.contains("/no/such/program: command not found"),
        "{text}"
    );
    daemon.shut_down().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn jobs_share_the_cpu_budget() {
    let daemon = start(2).await;
    let first = daemon.submit(2, &["sleep", "0.5"]).await;
    let second = daemon.submit(2, &["true"]).await;
    daemon.until_state(first, JobState::Running).await;

    let Response::Jobs { jobs } = daemon.request(Request::Status(Status::default())).await else {
        panic!("no jobs");
    };
    let states: Vec<_> = jobs.iter().map(JobRecord::state).collect();
    assert_eq!(states, [JobState::Running, JobState::Queued]);

    let (jobs, _) = daemon.wait(&[first, second], None).await;
    assert!(jobs[1].started_ms() >= jobs[0].ended_ms(), "{jobs:?}");
    daemon.shut_down().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_larger_than_the_budget_or_an_unknown_job_is_refused() {
    let daemon = start(2).await;
    let submit = Submit {
        cpus: NonZeroU32::new(3).unwrap(),
        ..Submit::new(Argv::new(vec!["true".to_owned()]).unwrap(), "/".into())
    };
    let response = daemon.request(Request::Submit(submit)).await;
    assert_eq!(
        response,
        RequestError::TooLarge {
            cpus: NonZeroU32::new(3).unwrap(),
            capacity: NonZeroU32::new(2).unwrap()
        }
        .into()
    );
    let response = daemon
        .request(Request::Show(Show {
            target: "9".parse().unwrap(),
        }))
        .await;
    assert_eq!(
        response,
        RequestError::UnknownTarget {
            target: "9".parse().unwrap()
        }
        .into()
    );
    daemon.shut_down().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wait_returns_current_states_when_it_times_out() {
    let daemon = start(1).await;
    let id = daemon.submit(1, &["sleep", "5"]).await;

    let (jobs, timed_out) = daemon.wait(&[id], Some(Duration::from_millis(100))).await;

    assert!(timed_out);
    assert_eq!(jobs[0].state(), JobState::Running);
    daemon.shut_down().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_kills_the_whole_process_group() {
    let daemon = start(2).await;
    let ready = daemon.dir.path().join("ready");
    let script = format!("sleep 30 & touch {}; sleep 30", ready.display());
    let running = daemon.submit(1, &["sh", "-c", &script]).await;
    let queued = daemon.submit(2, &["true"]).await;
    until("the background sleep", || ready.exists()).await;
    let pid = daemon.show(running).await.process().unwrap().pid();
    assert!(group_exists(pid));

    let targets = vec![Target::Job(running), Target::Job(queued)];
    let response = daemon.request(Request::Cancel(Cancel { targets })).await;
    assert_eq!(
        response,
        Response::Cancelled {
            ids: vec![running, queued]
        }
    );

    let (jobs, _) = daemon.wait(&[running, queued], None).await;
    assert_eq!(jobs[0].state(), JobState::Cancelled);
    assert_eq!(jobs[0].exit(), Some(Exit::Signal(15)));
    assert!(
        jobs[0].rusage().is_some(),
        "a cancelled running job was reaped"
    );
    assert_eq!(jobs[1].state(), JobState::Cancelled);
    assert_eq!(jobs[1].rusage(), None);
    assert_eq!(
        jobs[1].started_ms(),
        None,
        "a cancelled queued job never starts"
    );
    assert!(!group_exists(pid), "the background sleep is gone too");
    daemon.shut_down().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn tail_of_a_log_larger_than_one_chunk_returns_the_last_lines() {
    let daemon = start(1).await;
    let id = daemon.submit(1, &["sh", "-c", "seq 1 5000"]).await;
    daemon.wait(&[id], None).await;
    let (text, _) = daemon
        .logs(Logs {
            range: LogRange::Tail(3),
            ..Logs::new(Target::Job(id))
        })
        .await;
    assert_eq!(text, "4998\n4999\n5000\n");
    daemon.shut_down().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn logs_are_read_by_tail_or_offset() {
    let daemon = start(1).await;
    let id = daemon
        .submit(1, &["sh", "-c", "printf 'a\\nb\\nc\\n'"])
        .await;
    daemon.wait(&[id], None).await;
    let logs = |range| Logs {
        range,
        ..Logs::new(Target::Job(id))
    };

    assert_eq!(
        daemon.logs(logs(LogRange::default())).await,
        ("a\nb\nc\n".to_owned(), 6)
    );
    assert_eq!(
        daemon.logs(logs(LogRange::Tail(2))).await,
        ("b\nc\n".to_owned(), 6)
    );
    assert_eq!(daemon.logs(logs(LogRange::Tail(10))).await.0, "a\nb\nc\n");
    assert_eq!(
        daemon.logs(logs(LogRange::Offset(4))).await,
        ("c\n".to_owned(), 6)
    );
    assert_eq!(
        daemon.logs(logs(LogRange::Offset(6))).await,
        (String::new(), 6)
    );
    daemon.shut_down().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_job_holds_its_cpus_until_its_whole_group_is_gone() {
    let daemon = start(1).await;
    // The leader dies on SIGTERM; its child ignores it, and only SIGKILL after
    // the grace ends it.
    let ready = daemon.dir.path().join("ready");
    let script = stubborn(&ready);
    let id = daemon.submit(1, &["sh", "-c", &script]).await;
    until("the child to ignore SIGTERM", || ready.exists()).await;
    let pid = daemon.show(id).await.process().unwrap().pid();
    daemon
        .request(Request::Cancel(Cancel {
            targets: vec![Target::Job(id)],
        }))
        .await;

    let (jobs, timed_out) = daemon.wait(&[id], Some(Duration::from_millis(200))).await;
    assert!(timed_out, "still running: {:?}", jobs[0].state());
    assert!(group_exists(pid));

    let (jobs, _) = daemon.wait(&[id], None).await;
    assert_eq!(jobs[0].state(), JobState::Cancelled);
    assert!(!group_exists(pid), "the stubborn child was killed");
    daemon.shut_down().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_forced_shutdown_starts_nothing_while_it_waits() {
    let daemon = start(2).await;
    let marker = daemon.dir.path().join("started");
    let ready = daemon.dir.path().join("ready");
    let slow = daemon.submit(1, &["sh", "-c", &stubborn(&ready)]).await;
    let quick = daemon.submit(1, &["sleep", "30"]).await;
    let queued = daemon.submit(1, &["touch", marker.to_str().unwrap()]).await;
    daemon.until_state(slow, JobState::Running).await;
    daemon.until_state(quick, JobState::Running).await;
    until("the child to ignore SIGTERM", || ready.exists()).await;

    let store = Store::open(daemon.paths.clone()).unwrap();
    let _dir = daemon.shut_down().await;
    assert!(!marker.exists(), "the queued job never started");
    assert_eq!(store.read(queued).unwrap().state(), JobState::Queued);
}

#[tokio::test(flavor = "multi_thread")]
async fn shutdown_is_refused_while_jobs_run_unless_forced() {
    let daemon = start(1).await;
    let id = daemon.submit(1, &["sleep", "30"]).await;
    daemon.until_state(id, JobState::Running).await;

    let response = daemon.request(Request::Shutdown(Shutdown::default())).await;
    assert_eq!(
        response,
        RequestError::StillRunning { ids: vec![id] }.into()
    );

    let store = Store::open(daemon.paths.clone()).unwrap();
    let _dir = daemon.shut_down().await;
    assert_eq!(store.read(id).unwrap().state(), JobState::Cancelled);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_daemon_on_the_same_directory_refuses_to_start() {
    let daemon = start(1).await;
    let error = run(daemon.paths.clone(), config(1)).await.unwrap_err();
    assert!(matches!(error, DaemonError::AlreadyRunning), "{error}");
    daemon.shut_down().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restarted_daemon_orphans_live_jobs_and_stales_queued_ones() {
    let (dir, paths) = temp();
    let store = Store::open(paths.clone()).unwrap();
    // A job left running by a daemon that died. Its leader is gone (and
    // reaped), but the group lives on in a background `sleep`.
    let mut leader = std::process::Command::new("sh")
        .args(["-c", "sleep 1 &"])
        .process_group(0)
        .spawn()
        .unwrap();
    let pid = leader.id();
    leader.wait().unwrap();
    assert!(group_exists(pid));
    let argv = Argv::new(vec!["true".to_owned()]).unwrap();
    let submit = Submit {
        cpus: NonZeroU32::new(2).unwrap(),
        ..Submit::new(argv, "/".into())
    };
    let mut orphan = JobRecord::queued(JobId::new(1), &submit, 0);
    orphan.mark_running().unwrap();
    orphan
        .record_spawn(1, Process::new(pid).unwrap(), BTreeMap::new())
        .unwrap();
    store.write(&orphan).unwrap();
    store
        .write(&JobRecord::queued(JobId::new(2), &submit, 0))
        .unwrap();
    store.set_next_id(JobId::new(3)).unwrap();

    let daemon = start_in(dir, paths, 2).await;
    assert_eq!(daemon.show(JobId::new(1)).await.state(), JobState::Orphaned);
    assert_eq!(daemon.show(JobId::new(2)).await.state(), JobState::Stale);
    let fresh = daemon.submit(1, &["true"]).await;
    assert_eq!(fresh, JobId::new(3));
    assert_eq!(daemon.show(fresh).await.state(), JobState::Queued);

    let (jobs, _) = daemon.wait(&[JobId::new(1), fresh], None).await;
    assert_eq!(jobs[0].state(), JobState::Lost);
    assert_eq!(jobs[0].exit(), None);
    assert_eq!(jobs[0].rusage(), None, "a lost job was not reaped by us");
    assert!(!group_exists(pid), "lost only once the whole group ended");
    assert_eq!(jobs[1].state(), JobState::Succeeded);

    let resubmit = Resubmit {
        all_stale: true,
        ..Resubmit::default()
    };
    let response = daemon.request(Request::Resubmit(resubmit)).await;
    assert_eq!(
        response,
        Response::Resubmitted {
            ids: vec![JobId::new(2)]
        }
    );
    let (jobs, _) = daemon.wait(&[JobId::new(2)], None).await;
    assert_eq!(jobs[0].state(), JobState::Succeeded);
    let response = daemon
        .request(Request::Resubmit(Resubmit {
            targets: vec![Target::Job(fresh)],
            ..Resubmit::default()
        }))
        .await;
    assert_eq!(
        response,
        RequestError::NotStale {
            id: fresh,
            state: JobState::Succeeded
        }
        .into()
    );
    daemon.shut_down().await;
}

fn stale_job(store: &Store, id: u64, cpus: u32) {
    let argv = Argv::new(vec!["true".to_owned()]).unwrap();
    let submit = Submit {
        cpus: NonZeroU32::new(cpus).unwrap(),
        ..Submit::new(argv, "/".into())
    };
    let mut record = JobRecord::queued(JobId::new(id), &submit, 0);
    record.mark_stale().unwrap();
    store.write(&record).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn ids_are_not_reused_when_the_stored_next_id_is_behind() {
    let (dir, paths) = temp();
    let store = Store::open(paths.clone()).unwrap();
    for id in 1..=5 {
        stale_job(&store, id, 1);
    }
    store.set_next_id(JobId::new(2)).unwrap();

    let daemon = start_in(dir, paths, 1).await;

    assert_eq!(daemon.submit(1, &["true"]).await, JobId::new(6));
    daemon.shut_down().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resubmit_that_cannot_queue_every_job_queues_none() {
    let (dir, paths) = temp();
    let store = Store::open(paths.clone()).unwrap();
    stale_job(&store, 1, 1);
    stale_job(&store, 2, 2);
    store.set_next_id(JobId::new(3)).unwrap();
    let daemon = start_in(dir, paths, 1).await;

    let response = daemon
        .request(Request::Resubmit(Resubmit {
            all_stale: true,
            ..Resubmit::default()
        }))
        .await;

    assert_eq!(
        response,
        RequestError::TooLarge {
            cpus: NonZeroU32::new(2).unwrap(),
            capacity: NonZeroU32::new(1).unwrap()
        }
        .into()
    );
    assert_eq!(daemon.show(JobId::new(1)).await.state(), JobState::Stale);
    assert_eq!(
        Store::open(daemon.paths.clone())
            .unwrap()
            .read(JobId::new(1))
            .unwrap()
            .state(),
        JobState::Stale
    );
    daemon.shut_down().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_submission_that_cannot_be_stored_is_refused_and_never_runs() {
    let daemon = start(1).await;
    // A directory where `next_id` goes: it cannot be replaced by a file.
    std::fs::create_dir(daemon.paths.next_id()).unwrap();
    let marker = daemon.dir.path().join("started");
    let argv = Argv::new(vec![
        "touch".to_owned(),
        marker.to_str().unwrap().to_owned(),
    ])
    .unwrap();
    let submit = Submit {
        env: BTreeMap::from([("PATH".to_owned(), std::env::var("PATH").unwrap())]),
        ..Submit::new(argv, "/".into())
    };

    let response = daemon.request(Request::Submit(submit)).await;

    assert!(
        matches!(
            response,
            Response::Error {
                error: RequestError::Internal { .. }
            }
        ),
        "{response:?}"
    );
    let Response::Jobs { jobs } = daemon.request(Request::Status(Status::default())).await else {
        panic!("no jobs");
    };
    assert!(jobs.is_empty(), "{jobs:?}");
    let _dir = daemon.shut_down().await;
    assert!(!marker.exists(), "the refused job never started");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_whose_record_cannot_be_written_before_it_starts_fails_without_running() {
    let daemon = start(1).await;
    let blocker = daemon.submit(1, &["sleep", "30"]).await;
    daemon.until_state(blocker, JobState::Running).await;
    let marker = daemon.dir.path().join("started");
    let victim = daemon.submit(1, &["touch", marker.to_str().unwrap()]).await;
    // A directory where `meta.json` goes: it cannot be replaced by a file.
    let meta = daemon.paths.meta(victim);
    std::fs::remove_file(&meta).unwrap();
    std::fs::create_dir(&meta).unwrap();

    daemon
        .request(Request::Cancel(Cancel {
            targets: vec![Target::Job(blocker)],
        }))
        .await;
    let (jobs, _) = daemon.wait(&[victim], None).await;

    assert_eq!(jobs[0].state(), JobState::Failed);
    let stderr = Logs {
        stream: LogStream::Stderr,
        ..Logs::new(Target::Job(victim))
    };
    let (text, _) = daemon.logs(stderr).await;
    assert!(text.starts_with("vai: failed to start:"), "{text}");
    let _dir = daemon.shut_down().await;
    assert!(!marker.exists(), "the job never started");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_gets_the_variables_vai_sets_over_the_submitted_ones() {
    let daemon = start(4).await;
    let auto = daemon.submit_env(2, Threads::Auto).await;
    let off = daemon.submit_env(2, Threads::Off).await;
    let (jobs, _) = daemon.wait(&[auto, off], None).await;

    for (job, omp) in jobs.iter().zip(["2", "99"]) {
        let (log, _) = daemon.logs(Logs::new(Target::Job(job.id()))).await;
        assert!(
            log.lines().any(|l| l == format!("OMP_NUM_THREADS={omp}")),
            "{log}"
        );
        assert!(log.lines().any(|l| l == "CUDA_VISIBLE_DEVICES="), "{log}");
        assert!(
            log.lines().any(|l| l == format!("VAI_JOB_ID={}", job.id())),
            "{log}"
        );
    }
    assert_eq!(jobs[0].env_set().get("OMP_NUM_THREADS").unwrap(), "2");
    assert!(!jobs[1].env_set().contains_key("OMP_NUM_THREADS"));
    assert_eq!(jobs[1].env_set()["VAI_JOB_ID"], off.to_string());
    let store = Store::open(daemon.paths.clone()).unwrap();
    assert_eq!(store.read(auto).unwrap(), jobs[0], "meta.json lists them");
    daemon.shut_down().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_queued_job_has_set_no_variables() {
    let daemon = start(1).await;
    let running = daemon.submit(1, &["sleep", "30"]).await;
    let queued = daemon.submit(1, &["true"]).await;
    let job = daemon.show(queued).await;
    assert_eq!(job.state(), JobState::Queued);
    assert!(job.env_set().is_empty());
    daemon
        .request(Request::Cancel(Cancel {
            targets: vec![Target::Job(running)],
        }))
        .await;
    daemon.shut_down().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_array_that_cannot_be_stored_leaves_nothing_on_disk() {
    let (dir, paths) = temp();
    let daemon = start_in(dir, paths, 1).await;
    // A file where the second job's directory goes makes storing it fail
    // after the first job was written.
    let blocker = daemon.paths.job(JobId::new(2));
    std::fs::write(&blocker, "").unwrap();
    let array = |name: &str| {
        let argvs = vec![Argv::new(vec!["true".to_owned()]).unwrap(); 2];
        Request::SubmitArray(SubmitArray {
            name: name.parse().unwrap(),
            argvs: Argvs::new(argvs).unwrap(),
            cwd: PathBuf::from("/"),
            env: BTreeMap::from([("PATH".to_owned(), std::env::var("PATH").unwrap())]),
            cpus: NonZeroU32::MIN,
            threads: Threads::Auto,
            label: None,
            session: None,
            provenance: None,
        })
    };

    let response = daemon.request(array("grid")).await;
    assert!(
        matches!(
            response,
            Response::Error {
                error: RequestError::Internal { .. }
            }
        ),
        "{response:?}"
    );
    let left: Vec<_> = std::fs::read_dir(daemon.paths.jobs())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(
        left,
        std::slice::from_ref(&blocker),
        "the first job was deleted"
    );

    std::fs::remove_file(&blocker).unwrap();
    let Response::ArraySubmitted { ids, .. } = daemon.request(array("grid")).await else {
        panic!("the retry was refused");
    };
    assert_eq!(ids, [JobId::new(3), JobId::new(4)], "ids are not reused");
    let dir = daemon.shut_down().await;
    let scan = Store::open(Paths::new(dir.path().join("vai")))
        .unwrap()
        .scan()
        .unwrap();
    assert_eq!(scan.records().len(), 2, "only the retry's jobs exist");
}

async fn start_idle(after: Duration) -> Daemon {
    let (dir, paths) = temp();
    let task = tokio::spawn(run(paths.clone(), config(1).exit_when_idle(after)));
    for _ in 0..200 {
        if UnixStream::connect(paths.socket()).await.is_ok() {
            return Daemon { dir, paths, task };
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the daemon did not start: {:?}", task.await);
}

async fn exits_within(task: JoinHandle<Result<(), DaemonError>>, limit: Duration) -> bool {
    match tokio::time::timeout(limit, task).await {
        Ok(result) => {
            result.unwrap().unwrap();
            true
        }
        Err(_) => false,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_idle_daemon_exits_and_frees_its_socket_and_lock() {
    let daemon = start_idle(Duration::from_millis(100)).await;
    let paths = daemon.paths.clone();
    // The probe connection above closes, then the grace period runs.
    assert!(exits_within(daemon.task, Duration::from_secs(10)).await);
    assert!(!paths.socket().exists());
    // Its lock is free: another daemon can take over the state directory.
    let next = tokio::spawn(run(paths.clone(), config(1)));
    for _ in 0..200 {
        if UnixStream::connect(paths.socket()).await.is_ok() {
            next.abort();
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no new daemon: {:?}", next.await);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_daemon_with_a_running_job_does_not_exit_until_it_ends() {
    let daemon = start_idle(Duration::from_millis(100)).await;
    let id = daemon.submit(1, &["sleep", "1"]).await;
    daemon.until_state(id, JobState::Running).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!daemon.task.is_finished(), "exited with a job running");
    daemon.until_state(id, JobState::Succeeded).await;
    assert!(exits_within(daemon.task, Duration::from_secs(10)).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_daemon_with_a_connected_client_does_not_exit() {
    let daemon = start_idle(Duration::from_millis(100)).await;
    let stream = UnixStream::connect(daemon.paths.socket()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!daemon.task.is_finished(), "exited with a client connected");
    drop(stream);
    assert!(exits_within(daemon.task, Duration::from_secs(10)).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_daemon_exits_after_its_only_job_failed_to_start() {
    let daemon = start_idle(Duration::from_millis(100)).await;
    daemon.submit(1, &["/no/such/program"]).await;
    assert!(exits_within(daemon.task, Duration::from_secs(10)).await);
}
