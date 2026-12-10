//! A host program that starts the daemon by re-launching itself. It has no
//! test harness, since the daemon it starts is this same executable.

use std::process::ExitCode;
use std::time::Duration;

use vai_api::{Argv, Client, Paths, SubmitOptions};

fn main() -> ExitCode {
    if let Some(code) = vai_daemon::run_if_daemon_mode() {
        return code;
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(a_client_starts_the_daemon_by_relaunching_its_executable());
    runtime.block_on(an_idle_daemon_of_a_client_exits_and_the_next_call_starts_another());
    println!("test result: ok");
    ExitCode::SUCCESS
}

async fn a_client_starts_the_daemon_by_relaunching_its_executable() {
    // Short, so the socket path fits in `sun_path`.
    let dir = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
    let client = Client::new(Paths::new(dir.path().join("vai"))).with_current_exe();
    assert!(!client.is_running().await.unwrap());

    let argv = Argv::new(vec![
        "sh".into(),
        "-c".into(),
        "echo ${VAI_DAEMON_MODE:-unset}".into(),
    ])
    .unwrap();
    let id = client.submit(argv, SubmitOptions::new()).await.unwrap();
    let waited = client
        .wait(
            vec![vai_api::Target::Job(id)],
            Some(Duration::from_secs(20)),
        )
        .await
        .unwrap();
    assert!(!waited.timed_out);
    assert_eq!(waited.jobs[0].state().to_string(), "succeeded");
    let out = std::fs::read_to_string(client.paths().stdout(id)).unwrap();
    assert_eq!(out.trim(), "unset", "the marker must not reach the jobs");

    assert!(
        client
            .stop_daemon(true, Duration::from_secs(20))
            .await
            .unwrap()
    );
}

async fn an_idle_daemon_of_a_client_exits_and_the_next_call_starts_another() {
    let dir = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
    let client = Client::new(Paths::new(dir.path().join("vai")))
        .with_current_exe()
        .with_exit_when_idle(Duration::from_millis(200));
    assert!(client.start_daemon(None).await.unwrap());
    // Look at the socket, not at the daemon: a probe would count as a client.
    for _ in 0..500 {
        if !client.paths().socket().exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        !client.is_running().await.unwrap(),
        "the daemon never exited"
    );
    // A call after the exit starts a new daemon.
    assert!(client.start_daemon(None).await.unwrap());
    assert!(
        client
            .stop_daemon(true, Duration::from_secs(20))
            .await
            .unwrap()
    );
}
