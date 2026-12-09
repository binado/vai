//! `vai_api::Client` against a real daemon, which the first request starts
//! with the `vai` binary, in a state directory of its own.

use std::process::{Command, Stdio};
use std::time::Duration;

use tempfile::TempDir;
use vai_api::{
    Argv, Argvs, ArrayName, Client, Error, JobId, JobRecord, JobState, LogRange, LogStream, Logs,
    Paths, Status, SubmitOptions, Target,
};

/// A state directory, and the daemon a client starts in it. Dropping it
/// stops the daemon and its jobs.
struct Home {
    dir: TempDir,
}

impl Home {
    fn new() -> Self {
        // Short, so the socket path fits in `sun_path`.
        let dir = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
        Self { dir }
    }

    fn client(&self) -> Client {
        Client::new(Paths::new(self.dir.path().join("vai"))).with_program(env!("CARGO_BIN_EXE_vai"))
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = Command::new(env!("CARGO_BIN_EXE_vai"))
            .args(["daemon", "stop", "--force"])
            .env("XDG_STATE_HOME", self.dir.path())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

fn argv(words: &[&str]) -> Argv {
    Argv::new(words.iter().map(|word| (*word).to_owned()).collect()).unwrap()
}

fn sh(script: &str) -> Argv {
    argv(&["sh", "-c", script])
}

fn job(id: JobId) -> Target {
    Target::Job(id)
}

const LONG: Duration = Duration::from_secs(20);

#[tokio::test]
async fn a_request_starts_the_daemon_and_a_job_runs_to_the_end() {
    let home = Home::new();
    let client = home.client();
    assert!(!client.is_running().await.unwrap());

    let id = client
        .submit(
            sh("echo hi; echo oops >&2"),
            SubmitOptions::new().label("greet"),
        )
        .await
        .unwrap();
    assert!(client.is_running().await.unwrap());

    let waited = client.wait(vec![job(id)], Some(LONG)).await.unwrap();
    assert!(!waited.timed_out);
    assert_eq!(waited.jobs[0].state(), JobState::Succeeded);

    let stdout = client.logs(Logs::new(job(id))).await.unwrap();
    assert_eq!(stdout.text, "hi\n");
    assert_eq!(stdout.next_offset, 3);
    let stderr = client
        .logs(Logs {
            stream: LogStream::Stderr,
            range: LogRange::Tail(1),
            ..Logs::new(job(id))
        })
        .await
        .unwrap();
    assert_eq!(stderr.text, "oops\n");

    let listed = client.ps(Status::default()).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].label(), Some("greet"));
    let shown = client.show(job(id)).await.unwrap();
    assert_eq!(shown.id(), id);
    assert!(shown.provenance().is_some(), "captured by default");
}

#[tokio::test]
async fn an_array_is_submitted_and_waited_for_by_name() {
    let home = Home::new();
    let client = home.client();
    let name: ArrayName = "grid".parse().unwrap();
    let argvs = Argvs::new(vec![argv(&["true"]), argv(&["false"]), argv(&["true"])]).unwrap();

    let ids = client
        .submit_array(
            name.clone(),
            argvs.clone(),
            SubmitOptions::new().no_provenance(),
        )
        .await
        .unwrap();
    assert_eq!(ids.len(), 3);
    let waited = client
        .wait(vec![Target::Array(name.clone())], Some(LONG))
        .await
        .unwrap();
    let states: Vec<_> = waited.jobs.iter().map(JobRecord::state).collect();
    assert_eq!(
        states
            .iter()
            .filter(|state| **state == JobState::Failed)
            .count(),
        1
    );
    assert!(waited.jobs.iter().all(|job| job.provenance().is_none()));

    let again = client.submit_array(name, argvs, SubmitOptions::new()).await;
    assert!(matches!(again, Err(Error::Refused(_))), "{again:?}");
}

#[tokio::test]
async fn a_wait_can_time_out_and_a_job_can_be_cancelled() {
    let home = Home::new();
    let client = home.client();
    let id = client
        .submit(argv(&["sleep", "60"]), SubmitOptions::new())
        .await
        .unwrap();

    let waited = client
        .wait(vec![job(id)], Some(Duration::from_millis(100)))
        .await
        .unwrap();
    assert!(waited.timed_out);

    assert_eq!(client.cancel(vec![job(id)]).await.unwrap(), vec![id]);
    let waited = client.wait(vec![job(id)], Some(LONG)).await.unwrap();
    assert_eq!(waited.jobs[0].state(), JobState::Cancelled);
}

#[tokio::test]
async fn finished_jobs_are_cleaned_and_then_unknown() {
    let home = Home::new();
    let client = home.client();
    let id = client
        .submit(argv(&["true"]), SubmitOptions::new())
        .await
        .unwrap();
    client.wait(vec![job(id)], Some(LONG)).await.unwrap();

    assert_eq!(client.clean(Vec::new(), None).await.unwrap(), vec![id]);
    let shown = client.show(job(id)).await;
    assert!(matches!(shown, Err(Error::Refused(_))), "{shown:?}");
}

#[tokio::test]
async fn following_a_log_returns_the_output_as_it_is_written_until_the_job_ends() {
    let home = Home::new();
    let client = home.client();
    let id = client
        .submit(sh("echo one; sleep 0.5; echo two"), SubmitOptions::new())
        .await
        .unwrap();

    let mut follow = client.follow(Logs::new(job(id))).await.unwrap();
    let mut chunks = Vec::new();
    while let Some(bytes) = follow.next().await.unwrap() {
        chunks.push(String::from_utf8(bytes).unwrap());
    }
    assert_eq!(chunks.concat(), "one\ntwo\n");
    assert!(chunks.len() >= 2, "arrived as written: {chunks:?}");
    assert_eq!(follow.next().await.unwrap(), None, "and stays ended");
}

#[tokio::test]
async fn following_a_job_that_never_wrote_ends_with_it() {
    let home = Home::new();
    let client = home.client();
    let id = client
        .submit(argv(&["true"]), SubmitOptions::new())
        .await
        .unwrap();
    let mut follow = client.follow(Logs::new(job(id))).await.unwrap();
    assert_eq!(follow.next().await.unwrap(), None);
}

#[tokio::test]
async fn the_daemon_is_started_and_stopped_on_request() {
    let home = Home::new();
    let client = home.client();
    assert!(!client.stop_daemon(false, LONG).await.unwrap());

    assert!(
        client
            .start_daemon(Some(2.try_into().unwrap()))
            .await
            .unwrap()
    );
    assert!(client.is_running().await.unwrap());
    assert!(!client.start_daemon(None).await.unwrap(), "already running");

    assert!(client.stop_daemon(false, LONG).await.unwrap());
    assert!(!client.is_running().await.unwrap());
}

#[tokio::test]
async fn a_daemon_with_running_jobs_is_stopped_only_when_forced() {
    let home = Home::new();
    let client = home.client();
    let id = client
        .submit(argv(&["sleep", "60"]), SubmitOptions::new())
        .await
        .unwrap();
    client
        .wait(vec![job(id)], Some(Duration::from_millis(100)))
        .await
        .unwrap();

    let refused = client.stop_daemon(false, LONG).await;
    assert!(matches!(refused, Err(Error::Refused(_))), "{refused:?}");
    assert!(client.stop_daemon(true, LONG).await.unwrap());
}

#[tokio::test]
async fn a_missing_program_is_a_start_error() {
    let home = Home::new();
    let client = home.client().with_program("/nonexistent/vai");
    let result = client.submit(argv(&["true"]), SubmitOptions::new()).await;
    assert!(matches!(result, Err(Error::StartDaemon(_))), "{result:?}");
}

#[tokio::test]
async fn ps_if_running_never_starts_the_daemon() {
    let home = Home::new();
    let client = home.client();
    assert_eq!(client.ps_if_running().await.unwrap(), None);
    assert!(!client.is_running().await.unwrap());

    client.start_daemon(None).await.unwrap();
    assert_eq!(client.ps_if_running().await.unwrap(), Some(Vec::new()));
}

#[tokio::test]
async fn following_from_an_offset_returns_the_files_bytes() {
    let home = Home::new();
    let client = home.client();
    let id = client
        .submit(sh("printf 'ab\\377cd'"), SubmitOptions::new())
        .await
        .unwrap();
    client.wait(vec![job(id)], Some(LONG)).await.unwrap();

    let logs = Logs {
        range: LogRange::Offset(1),
        ..Logs::new(job(id))
    };
    let mut follow = client.follow(logs).await.unwrap();
    let mut bytes = Vec::new();
    while let Some(chunk) = follow.next().await.unwrap() {
        bytes.extend(chunk);
    }
    assert_eq!(bytes, b"b\xffcd");
}
