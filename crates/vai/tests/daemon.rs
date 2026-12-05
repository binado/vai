//! The daemon subcommands, against a real daemon started by the client in a
//! state directory of its own.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tempfile::TempDir;

/// A state directory, and the daemon a client starts in it. Dropping it
/// stops the daemon and its jobs.
struct Home {
    dir: TempDir,
    /// A directory searched before `PATH`.
    shim: Option<PathBuf>,
}

impl Home {
    fn new() -> Self {
        // Short, so the socket path fits in `sun_path`.
        let dir = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
        Self { dir, shim: None }
    }

    fn state(&self) -> PathBuf {
        self.dir.path().join("vai")
    }

    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_vai"));
        command
            .args(arguments)
            .env("XDG_STATE_HOME", self.dir.path())
            .env("VAI_CPUS", "4")
            .env_remove("VAI_SESSION")
            .stdin(Stdio::null());
        if let Some(shim) = &self.shim {
            let path = std::env::var_os("PATH").unwrap_or_default();
            let paths = std::iter::once(shim.clone()).chain(std::env::split_paths(&path));
            command.env("PATH", std::env::join_paths(paths).unwrap());
        }
        command
    }

    fn vai(&self, arguments: &[&str]) -> Output {
        self.command(arguments).output().unwrap()
    }

    /// Runs `arguments`, checks that they succeed, and returns stdout.
    fn ok(&self, arguments: &[&str]) -> String {
        let output = self.vai(arguments);
        assert!(
            output.status.success(),
            "{arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    fn json(&self, arguments: &[&str]) -> Value {
        serde_json::from_str(&self.ok(arguments)).unwrap()
    }

    fn submit(&self, arguments: &[&str]) -> u64 {
        let mut all = vec!["submit", "--json"];
        all.extend_from_slice(arguments);
        self.json(&all)["id"].as_u64().unwrap()
    }

    /// Runs `vai submit --sweep` with `lines` on its standard input.
    fn submit_sweep(&self, arguments: &[&str], lines: &str) -> Output {
        let mut child = self
            .command(&["submit", "--sweep"])
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(lines.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }

    fn state_of(&self, id: u64) -> String {
        self.json(&["show", &id.to_string()])["state"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// Waits until job `id` is running with its process recorded: a job is
    /// `running` for a moment before it is spawned (its checkout is checked
    /// first), and a daemon killed in that gap loses it.
    fn until_spawned(&self, id: impl std::fmt::Display) {
        self.until(&format!("job {id} to be spawned"), || {
            let record = self.json(&["show", &id.to_string()]);
            record["state"] == "running" && record.get("process").is_some()
        });
    }

    fn until(&self, what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = self.vai(&["daemon", "stop", "--force"]);
    }
}

fn assert_failure(output: &Output, code: i32, message: &str) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(code), "{stderr}");
    assert!(stderr.contains(message), "{message:?} not in {stderr:?}");
}

#[test]
fn a_submitted_job_runs_and_its_record_and_output_can_be_read() {
    let home = Home::new();
    let id = home.submit(&[
        "--label",
        "greet",
        "--",
        "sh",
        "-c",
        "echo out; echo err >&2",
    ]);
    assert_eq!(id, 1);

    let waited = home.json(&["wait", "1", "--json"]);
    assert_eq!(waited["timed_out"], false);
    assert_eq!(waited["jobs"][0]["state"], "succeeded");
    assert_eq!(waited["jobs"][0]["exit"], serde_json::json!({"code": 0}));

    assert_eq!(home.ok(&["logs", "1"]), "out\n");
    assert_eq!(home.ok(&["logs", "1", "--stderr"]), "err\n");
    let shown = home.json(&["show", "1"]);
    assert_eq!(shown["label"], "greet");
    assert_eq!(
        shown["cwd"],
        std::env::current_dir().unwrap().to_str().unwrap()
    );
    let on_disk = home.state().join("jobs/1/meta.json");
    let on_disk: Value = serde_json::from_slice(&std::fs::read(on_disk).unwrap()).unwrap();
    assert_eq!(on_disk, shown);

    let listed = home.json(&["ps", "--json"]);
    assert_eq!(listed.as_array().unwrap().len(), 1);
    let table = home.ok(&["ps"]);
    assert!(table.starts_with("ID  STATE"), "{table}");
    assert!(
        table.contains("greet  sh -c 'echo out; echo err >&2'"),
        "{table}"
    );
    assert_eq!(home.ok(&["wait", "1"]), "1 succeeded\n");
}

#[test]
fn the_submitted_environment_and_directory_are_the_callers() {
    let home = Home::new();
    let dir = TempDir::new().unwrap();
    let mut command = home.command(&["submit", "--", "sh", "-c", "echo $GREETING; pwd"]);
    command.env("GREETING", "hello").current_dir(dir.path());
    assert!(command.output().unwrap().status.success());
    home.ok(&["wait", "1"]);
    let pwd = dir.path().canonicalize().unwrap();
    assert_eq!(
        home.ok(&["logs", "1"]),
        format!("hello\n{}\n", pwd.display())
    );
}

#[test]
fn listing_defaults_to_the_callers_session() {
    let home = Home::new();
    home.submit(&["--session", "a", "--", "true"]);
    home.submit(&["--session", "b", "--", "true"]);

    let ids = |listed: Value| {
        listed
            .as_array()
            .unwrap()
            .iter()
            .map(|job| job["id"].as_u64().unwrap())
            .collect::<Vec<_>>()
    };
    let mut in_a = home.command(&["ps", "--json"]);
    in_a.env("VAI_SESSION", "a");
    let output = in_a.output().unwrap();
    assert_eq!(ids(serde_json::from_slice(&output.stdout).unwrap()), [1]);
    assert_eq!(ids(home.json(&["ps", "--json", "--session", "b"])), [2]);
    assert_eq!(ids(home.json(&["ps", "--json", "--all"])), [1, 2]);
}

#[test]
fn following_logs_ends_when_the_reader_goes_away() {
    let home = Home::new();
    let id = home
        .submit(&["--", "sh", "-c", "while :; do echo tick; sleep 0.05; done"])
        .to_string();
    home.until("output", || home.ok(&["logs", &id]).contains("tick"));

    let mut follower = home
        .command(&["logs", "--follow", &id])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut first = String::new();
    BufReader::new(follower.stdout.take().unwrap())
        .read_line(&mut first)
        .unwrap();
    assert_eq!(first, "tick\n");
    // The pipe closes with the reader.
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = follower.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            follower.kill().unwrap();
            panic!("`logs --follow` kept running after its reader went away");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success());
    let mut stderr = String::new();
    std::io::Read::read_to_string(&mut follower.stderr.take().unwrap(), &mut stderr).unwrap();
    assert_eq!(stderr, "", "a closed pipe is not an error");
}

#[test]
fn a_failed_job_makes_wait_fail() {
    let home = Home::new();
    home.submit(&["--", "sh", "-c", "exit 3"]);
    let output = home.vai(&["wait", "1"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "1 failed\n");
}

#[test]
fn a_wait_that_times_out_says_so() {
    let home = Home::new();
    home.submit(&["--", "sleep", "30"]);
    let output = home.vai(&["wait", "1", "--timeout", "1s", "--json"]);
    assert_eq!(output.status.code(), Some(1));
    let waited: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(waited["timed_out"], true);
    assert_eq!(waited["jobs"][0]["state"], "running");
}

#[test]
fn cancel_stops_a_running_job_and_a_queued_one() {
    let home = Home::new();
    home.submit(&["--cpus", "4", "--", "sleep", "30"]);
    home.submit(&["--cpus", "4", "--", "true"]);
    home.until_spawned(1);

    assert_eq!(home.ok(&["cancel", "1", "2"]), "1\n2\n");
    home.vai(&["wait", "1", "2"]);
    assert_eq!(home.state_of(1), "cancelled");
    assert_eq!(home.state_of(2), "cancelled");
    assert_eq!(home.ok(&["cancel", "1"]), "", "nothing left to cancel");
}

#[test]
fn a_paused_job_stays_paused_until_resumed() {
    let home = Home::new();
    let blocker = home.submit(&["--cpus", "4", "--", "sleep", "30"]);
    let held = home.submit(&["--cpus", "4", "--", "true"]);
    home.until_spawned(blocker);

    assert_eq!(home.ok(&["pause", "2"]), "2\n");
    assert_eq!(home.state_of(held), "paused");
    assert_eq!(home.ok(&["cancel", "1"]), "1\n");
    home.vai(&["wait", "1"]);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(home.state_of(held), "paused", "freed CPUs do not start it");
    assert!(home.ok(&["ps"]).contains("paused"));

    assert_eq!(home.ok(&["resume", "2"]), "2\n");
    home.ok(&["wait", "2"]);
    assert_eq!(home.state_of(held), "succeeded");

    let again = home.submit(&["--cpus", "4", "--", "sleep", "30"]);
    let other = home.submit(&["--cpus", "4", "--", "true"]);
    home.until_spawned(again);
    home.ok(&["pause", &other.to_string()]);
    assert_eq!(
        home.ok(&["cancel", &other.to_string()]),
        format!("{other}\n")
    );
    assert_eq!(home.state_of(other), "cancelled");
}

#[test]
fn pause_and_resume_refusals_name_the_problem() {
    let home = Home::new();
    home.submit(&["--", "true"]);
    home.ok(&["wait", "1"]);
    assert_failure(
        &home.vai(&["pause", "1"]),
        1,
        "job 1 is succeeded, not queued",
    );
    assert_failure(
        &home.vai(&["resume", "1"]),
        1,
        "job 1 is succeeded, not paused",
    );
    assert_failure(
        &home.vai(&["pause", "9"]),
        1,
        "there is no job or sweep `9`",
    );
}

#[test]
fn refusals_name_the_problem() {
    let home = Home::new();
    assert_failure(&home.vai(&["show", "9"]), 1, "there is no job or sweep `9`");
    assert_failure(
        &home.vai(&["wait", "grid"]),
        1,
        "there is no job or sweep `grid`",
    );
    assert_failure(
        &home.vai(&["submit", "--cpus", "5", "--", "true"]),
        1,
        "the job needs 5 CPUs but the budget is 4",
    );
    home.submit(&["--", "true"]);
    home.ok(&["wait", "1"]);
    assert_failure(
        &home.vai(&["resubmit", "1"]),
        1,
        "job 1 is succeeded, not stale",
    );
}

const THREE_JOBS: &str = concat!(
    r#"["sh", "-c", "echo zero; sleep 0.2"]"#,
    "\n\n",
    r#"["sh", "-c", "echo one; sleep 0.2"]"#,
    "\n",
    r#"["sh", "-c", "echo two; sleep 0.2"]"#,
    "\n",
);

#[test]
fn a_sweep_runs_its_jobs_under_its_cap_and_answers_to_its_targets() {
    let home = Home::new();
    let output = home.submit_sweep(&["grid", "--max-running", "1", "--json"], THREE_JOBS);
    assert!(output.status.success());
    let submitted: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        submitted,
        serde_json::json!({"sweep": "grid", "ids": [1, 2, 3]})
    );

    let mut most_running = 0;
    home.until("the sweep to finish", || {
        let jobs = home.json(&["ps", "grid", "--json"]);
        let jobs = jobs.as_array().unwrap();
        assert_eq!(jobs.len(), 3);
        let running = jobs.iter().filter(|job| job["state"] == "running").count();
        most_running = most_running.max(running);
        jobs.iter().all(|job| job["state"] == "succeeded")
    });
    assert_eq!(most_running, 1, "the cap holds, and the sweep does run");
    assert_eq!(
        home.ok(&["wait", "grid"]),
        "1 succeeded\n2 succeeded\n3 succeeded\n"
    );

    assert_eq!(home.ok(&["logs", "grid.1"]), "one\n");
    let shown = home.json(&["show", "grid.2"]);
    assert_eq!(shown["id"], 3);
    assert!(
        shown["provenance"].is_object(),
        "sweep jobs record provenance"
    );
    assert_eq!(
        (shown["sweep"].as_str(), shown["index"].as_u64()),
        (Some("grid"), Some(2))
    );
    let table = home.ok(&["ps", "grid"]);
    assert!(
        table.contains("grid.0") && table.contains("grid.2"),
        "{table}"
    );
    let record = std::fs::read(home.state().join("sweeps/grid.json")).unwrap();
    let record: Value = serde_json::from_slice(&record).unwrap();
    assert_eq!(record["jobs"], serde_json::json!([1, 2, 3]));
    assert_eq!(record["max_running"], 1);
}

#[test]
fn a_sweep_job_sees_its_sweep_and_index() {
    let home = Home::new();
    let lines = "[\"env\"]\n[\"env\"]\n";
    let output = home.submit_sweep(&["grid"], lines);
    assert_eq!(String::from_utf8_lossy(&output.stdout), "1\n2\n");
    home.ok(&["wait", "grid"]);
    for index in 0..2 {
        let logs = home.ok(&["logs", &format!("grid.{index}")]);
        assert!(logs.contains("VAI_SWEEP=grid\n"), "{logs}");
        assert!(
            logs.contains(&format!("VAI_SWEEP_INDEX={index}\n")),
            "{logs}"
        );
    }
    let single = home.submit(&["--", "env"]);
    home.ok(&["wait", &single.to_string()]);
    assert!(
        !home
            .ok(&["logs", &single.to_string()])
            .contains("VAI_SWEEP")
    );
}

#[test]
fn cleaning_a_whole_sweep_frees_its_name() {
    let home = Home::new();
    home.submit_sweep(&["grid"], "[\"true\"]\n[\"true\"]\n");
    home.ok(&["wait", "grid"]);
    let file = home.state().join("sweeps/grid.json");

    home.ok(&["clean", "grid.0"]);
    assert!(file.exists(), "the sweep still has a job");
    assert_failure(
        &home.submit_sweep(&["grid"], "[\"true\"]\n"),
        1,
        "there is a sweep named `grid` already",
    );

    home.ok(&["clean", "grid"]);
    assert!(!file.exists());
    let output = home.submit_sweep(&["grid"], "[\"true\"]\n");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "3\n");
}

#[test]
fn a_sweep_job_can_be_cancelled_by_its_target() {
    let home = Home::new();
    home.submit_sweep(
        &["grid", "--max-running", "1"],
        "[\"sleep\", \"30\"]\n[\"sleep\", \"30\"]\n[\"sleep\", \"30\"]\n",
    );
    home.until_spawned(1);

    assert_eq!(home.ok(&["cancel", "grid.2"]), "3\n");

    assert_eq!(home.state_of(3), "cancelled");
    assert_eq!(home.state_of(2), "queued", "the cap keeps it waiting");
    home.ok(&["cancel", "grid"]);
}

#[test]
fn a_bad_sweep_submits_nothing() {
    let home = Home::new();
    let output = home.submit_sweep(&["grid"], "[\"true\"]\n\n[\"true\", 1]\n");
    assert_failure(&output, 1, "line 3");
    let output = home.submit_sweep(&["grid"], "\n  \n");
    assert_failure(&output, 1, "a sweep needs at least one job");
    assert_eq!(
        home.ok(&["ps", "--all", "--json"]),
        "[]\n",
        "nothing was queued"
    );

    assert!(
        home.submit_sweep(&["grid"], "[\"true\"]\n")
            .status
            .success()
    );
    let output = home.submit_sweep(&["grid"], "[\"true\"]\n");
    assert_failure(&output, 1, "there is a sweep named `grid` already");
    assert_eq!(
        home.json(&["ps", "--all", "--json"])
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn a_sweep_keeps_its_cap_across_a_daemon_crash() {
    let home = Home::new();
    home.submit_sweep(
        &["grid", "--max-running", "1"],
        "[\"sleep\", \"30\"]\n[\"echo\", \"one\"]\n[\"echo\", \"two\"]\n",
    );
    home.until_spawned(1);
    let lock = std::fs::read_to_string(home.state().join("daemon.lock")).unwrap();
    let killed = Command::new("kill")
        .args(["-KILL", lock.trim()])
        .status()
        .unwrap();
    assert!(killed.success());

    // The next client starts a new daemon.
    assert_eq!(home.state_of(1), "orphaned");
    assert_eq!(home.state_of(2), "stale");
    assert_eq!(home.state_of(3), "stale");

    assert_eq!(home.ok(&["resubmit", "grid.1", "grid.2"]), "2\n3\n");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        (home.state_of(2), home.state_of(3)),
        ("queued".to_owned(), "queued".to_owned()),
        "the orphan holds the sweep's only slot"
    );
    home.ok(&["cancel", "1"]);
    assert_eq!(home.ok(&["wait", "2", "3"]), "2 succeeded\n3 succeeded\n");
}

#[test]
fn the_daemon_starts_on_demand_and_stops_on_request() {
    let home = Home::new();
    let status = home.vai(&["daemon", "status"]);
    assert_eq!(status.status.code(), Some(1));
    assert_eq!(String::from_utf8_lossy(&status.stdout), "not running\n");

    home.ok(&["daemon", "start"]);
    assert!(home.ok(&["daemon", "status"]).starts_with("running"));
    let socket = home.state().join("vai.sock");
    let mode = std::os::unix::fs::PermissionsExt::mode(
        &std::fs::metadata(home.state()).unwrap().permissions(),
    );
    assert_eq!(mode & 0o777, 0o700, "the state directory is private");

    home.submit(&["--", "sleep", "30"]);
    home.until_spawned(1);
    assert_failure(
        &home.vai(&["daemon", "stop"]),
        1,
        "job 1 is still running: cancel them or use --force",
    );
    home.ok(&["daemon", "stop", "--force"]);
    assert!(!socket.exists());
    assert_eq!(home.vai(&["daemon", "status"]).status.code(), Some(1));
    let record = home.state().join("jobs/1/meta.json");
    let record: Value = serde_json::from_slice(&std::fs::read(record).unwrap()).unwrap();
    assert_eq!(record["state"], "cancelled");
}

#[test]
fn a_second_foreground_daemon_refuses_to_start() {
    let home = Home::new();
    home.ok(&["daemon", "start"]);
    assert_failure(&home.vai(&["daemon"]), 1, "a daemon is already running");
}

#[test]
fn a_daemon_of_another_protocol_is_refused_with_a_hint() {
    let home = Home::new();
    std::fs::create_dir_all(home.state()).unwrap();
    let listener = UnixListener::bind(home.state().join("vai.sock")).unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .write_all(b"{\"daemon_version\":\"9.9.9\",\"protocol\":999}\n")
            .unwrap();
        let _ = BufReader::new(stream).read_line(&mut String::new());
    });

    let output = home.vai(&["ps"]);

    let client = env!("CARGO_PKG_VERSION");
    assert_failure(
        &output,
        1,
        &format!("daemon is 9.9.9, client is {client}: run `vai daemon restart`"),
    );
    server.join().unwrap();
    std::fs::remove_file(home.state().join("vai.sock")).unwrap();
}

/// The M0 acceptance test: with a budget of 4, two sessions submit
/// jobs that each need 4 CPUs while a third waits on them; the daemon is
/// killed while one job holds the whole budget, and a fresh submit starts a
/// new daemon.
#[test]
fn m0_jobs_share_a_budget_and_survive_a_daemon_crash() {
    let home = Home::new();
    let counter = "i=0; while [ $i -lt 20 ]; do echo $i; i=$((i+1)); sleep 0.1; done";
    let mut first = home.command(&["submit", "--cpus", "4", "--", "sh", "-c", counter]);
    first.env("VAI_SESSION", "a");
    assert!(first.output().unwrap().status.success());
    let mut second = home.command(&["submit", "--cpus", "4", "--", "echo", "queued"]);
    second.env("VAI_SESSION", "b");
    assert!(second.output().unwrap().status.success());
    let waiter = home
        .command(&["wait", "1", "2", "--json"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let log = home.state().join("jobs/1/stdout.log");
    let log_size = || std::fs::metadata(&log).map_or(0, |meta| meta.len());
    home.until("job 1 to print", || log_size() > 0);
    assert_eq!(home.state_of(2), "queued", "one job holds the whole budget");

    let lock = std::fs::read_to_string(home.state().join("daemon.lock")).unwrap();
    let killed = Command::new("kill")
        .args(["-KILL", lock.trim()])
        .status()
        .unwrap();
    assert!(killed.success());
    let size_at_crash = log_size();

    // The next client starts a new daemon.
    let fresh = home.submit(&["--cpus", "4", "--", "echo", "fresh"]);
    assert_eq!(fresh, 3);
    assert_eq!(home.state_of(1), "orphaned");
    assert_eq!(home.state_of(2), "stale");
    assert_eq!(home.state_of(3), "queued", "the orphan keeps its CPUs");

    let listed = home.json(&["ps", "--json", "--all"]);
    let order: Vec<_> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|job| job["id"].as_u64().unwrap())
        .collect();
    assert_eq!(order, [2, 1, 3], "stale jobs are listed first");
    let ps = home.vai(&["ps", "--all"]);
    let hint = String::from_utf8_lossy(&ps.stderr);
    assert!(hint.contains("`vai resubmit 2`"), "{hint}");

    home.until("the orphan's log to grow", || log_size() > size_at_crash);

    assert_eq!(home.ok(&["wait", "3"]), "3 succeeded\n");
    let orphan = home.json(&["show", "1"]);
    let started = home.json(&["show", "3"]);
    assert_eq!(orphan["state"], "lost");
    assert_eq!(orphan.get("exit"), None, "a lost job's exit is unknown");
    assert!(started["started_ms"].as_u64() >= orphan["ended_ms"].as_u64());

    let waited = waiter.wait_with_output().unwrap();
    assert_eq!(waited.status.code(), Some(1), "not every job succeeded");
    let waited: Value = serde_json::from_slice(&waited.stdout).unwrap();
    assert_eq!(waited["timed_out"], false);
    assert_eq!(waited["jobs"][0]["state"], "lost");
    assert_eq!(waited["jobs"][1]["state"], "stale");

    let expected: String = (0..20).map(|i| format!("{i}\n")).collect();
    assert_eq!(
        home.ok(&["logs", "1"]),
        expected,
        "output from before and after the crash"
    );

    assert_eq!(home.ok(&["resubmit", "--stale"]), "2\n");
    assert_eq!(home.ok(&["wait", "2"]), "2 succeeded\n");
    assert_eq!(home.ok(&["logs", "2"]), "queued\n");
}

#[test]
fn restarting_the_daemon_keeps_its_running_jobs() {
    let home = Home::new();
    let id = home.submit(&["--", "sleep", "30"]);
    home.until_spawned(id);

    home.ok(&["daemon", "restart"]);

    assert_eq!(home.state_of(id), "orphaned", "the job outlived its daemon");
    home.ok(&["cancel", &id.to_string()]);
    home.until("the orphan to be cancelled", || {
        home.state_of(id) == "cancelled"
    });
}

// Provenance

fn git(dir: &std::path::Path, arguments: &[&str]) {
    let status = Command::new("git")
        .args([
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(arguments)
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(status.success(), "git {arguments:?}");
}

/// A repository with one commit of `tracked.txt`.
fn repository() -> TempDir {
    let dir = TempDir::new().unwrap();
    git(dir.path(), &["init", "-q"]);
    std::fs::write(dir.path().join("tracked.txt"), "one\n").unwrap();
    git(dir.path(), &["add", "tracked.txt"]);
    git(dir.path(), &["commit", "-q", "-m", "first"]);
    dir
}

fn head(dir: &std::path::Path) -> String {
    let output = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(dir)
        .output()
        .unwrap();
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// Submits `true` from `dir` and returns its record.
fn submit_from(home: &Home, dir: &std::path::Path, env: &[(&str, &str)]) -> Value {
    let mut command = home.command(&["submit", "--json", "--", "true"]);
    command.current_dir(dir).envs(env.iter().copied());
    let output = command.output().unwrap();
    assert!(output.status.success());
    let id = serde_json::from_slice::<Value>(&output.stdout).unwrap()["id"].to_string();
    home.json(&["show", &id])
}

#[test]
fn a_job_submitted_from_a_clean_checkout_records_its_commit() {
    let home = Home::new();
    let repo = repository();
    let record = submit_from(&home, repo.path(), &[]);
    let checkout = &record["provenance"]["checkout_at_submission"];
    assert_eq!(checkout["commit"], head(repo.path()));
    assert_eq!(checkout["dirty"], false);
    assert_eq!(checkout.get("diff"), None);
}

#[test]
fn git_environment_variables_do_not_redirect_the_checkout() {
    let home = Home::new();
    let repo = repository();
    let elsewhere = TempDir::new().unwrap();
    let record = submit_from(
        &home,
        repo.path(),
        &[("GIT_DIR", elsewhere.path().to_str().unwrap())],
    );
    assert_eq!(
        record["provenance"]["checkout_at_submission"]["commit"],
        head(repo.path())
    );
}

#[test]
fn a_dirty_checkout_records_its_diff_but_untracked_files_do_not_count() {
    let home = Home::new();
    let repo = repository();
    std::fs::write(repo.path().join("untracked.txt"), "new\n").unwrap();
    let record = submit_from(&home, repo.path(), &[]);
    assert_eq!(
        record["provenance"]["checkout_at_submission"]["dirty"],
        false
    );

    std::fs::write(repo.path().join("tracked.txt"), "two\n").unwrap();
    let record = submit_from(&home, repo.path(), &[]);
    let checkout = &record["provenance"]["checkout_at_submission"];
    assert_eq!(checkout["dirty"], true);
    let diff = checkout["diff"].as_str().unwrap();
    assert!(diff.contains("-one") && diff.contains("+two"), "{diff}");
    assert_eq!(checkout.get("truncated"), None);
}

#[test]
fn a_diff_over_the_cap_is_truncated_and_marked() {
    let home = Home::new();
    let repo = repository();
    let big = "x".repeat(2 * 1024 * 1024);
    std::fs::write(repo.path().join("tracked.txt"), big).unwrap();
    let record = submit_from(&home, repo.path(), &[]);
    let checkout = &record["provenance"]["checkout_at_submission"];
    assert_eq!(checkout["truncated"], true);
    assert_eq!(checkout["diff"].as_str().unwrap().len(), 1024 * 1024);
}

#[test]
fn outside_a_repository_there_is_no_checkout() {
    let home = Home::new();
    let dir = TempDir::new().unwrap();
    let record = submit_from(&home, dir.path(), &[]);
    assert!(record["provenance"].is_object());
    assert_eq!(record["provenance"].get("checkout_at_submission"), None);
}

#[test]
fn only_allowlisted_variables_are_stored_in_full() {
    let home = Home::new();
    let dir = TempDir::new().unwrap();
    let record = submit_from(
        &home,
        dir.path(),
        &[
            ("MY_TOKEN", "s3cret"),
            ("CUDA_VISIBLE_DEVICES", "0,1"),
            ("OMP_NUM_THREADS", "3"),
            ("KEPT", "visible"),
            ("VAI_ENV_ALLOW", "KEPT, OTHER"),
        ],
    );
    let env = &record["provenance"]["env"];
    assert_eq!(env["CUDA_VISIBLE_DEVICES"], json!({"value": "0,1"}));
    assert_eq!(env["OMP_NUM_THREADS"], json!({"value": "3"}));
    assert_eq!(env["KEPT"], json!({"value": "visible"}));
    // SHA-256 of "s3cret".
    assert_eq!(
        env["MY_TOKEN"],
        json!({"sha256": "1ec1c26b50d5d3c58d9583181af8076655fe00756bf7285940ba3670f99fcba0"})
    );

    for entry in walk(&home.state()) {
        let bytes = std::fs::read(&entry).unwrap();
        assert!(
            !String::from_utf8_lossy(&bytes).contains("s3cret"),
            "{} holds the secret",
            entry.display()
        );
    }
}

fn walk(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(walk(&path));
        } else if path.is_file() {
            files.push(path);
        }
    }
    files
}

#[test]
fn resubmitting_records_which_hashed_variables_changed() {
    let home = Home::new();
    let mut hold = home.command(&["submit", "--cpus", "4", "--", "sleep", "3"]);
    assert!(hold.output().unwrap().status.success());
    let mut queued = home.command(&["submit", "--cpus", "4", "--", "true"]);
    queued.env("MY_TOKEN", "a").env("STEADY", "same");
    assert!(queued.output().unwrap().status.success());

    let lock = std::fs::read_to_string(home.state().join("daemon.lock")).unwrap();
    assert!(
        Command::new("kill")
            .args(["-KILL", lock.trim()])
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(home.state_of(2), "stale");

    let mut resubmit = home.command(&["resubmit", "2"]);
    resubmit.env("MY_TOKEN", "b").env("STEADY", "same");
    assert!(resubmit.output().unwrap().status.success());
    let record = home.json(&["show", "2"]);
    let changed = record["provenance"]["resubmit_changed"].as_array().unwrap();
    assert!(changed.contains(&json!("MY_TOKEN")), "{changed:?}");
    assert!(!changed.contains(&json!("STEADY")), "{changed:?}");
}

#[test]
fn stopping_the_daemon_with_a_signal_does_not_wait_for_its_jobs() {
    let home = Home::new();
    let id = home.submit(&["--", "sleep", "30"]);
    home.until_spawned(id);
    let lock = std::fs::read_to_string(home.state().join("daemon.lock")).unwrap();
    let pid = lock.trim();

    let sent = Command::new("kill").args(["-TERM", pid]).status().unwrap();
    assert!(sent.success());

    home.until("the daemon to exit", || {
        !Command::new("kill")
            .args(["-0", pid])
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    });
    assert_eq!(home.state_of(id), "orphaned", "the job outlived its daemon");
}

#[test]
fn clean_deletes_finished_jobs_and_never_reuses_their_ids() {
    let home = Home::new();
    let done = home.submit(&["--", "true"]);
    home.ok(&["wait", &done.to_string()]);
    let running = home.submit(&["--", "sleep", "30"]);
    home.until_spawned(running);
    let dir = |id: u64| home.state().join("jobs").join(id.to_string());
    assert!(dir(done).is_dir());

    assert_eq!(home.ok(&["clean", "--older-than", "1h"]), "", "too recent");
    assert!(dir(done).is_dir());

    assert_failure(
        &home.vai(&["clean", &running.to_string()]),
        1,
        "job 2 is running, not finished",
    );
    assert_eq!(home.ok(&["clean"]), "1\n");
    assert!(!dir(done).exists());
    assert!(dir(running).is_dir(), "a running job is kept");
    assert_failure(&home.vai(&["show", "1"]), 1, "there is no job or sweep `1`");
    assert_eq!(home.ok(&["clean"]), "", "nothing left to clean");

    home.ok(&["cancel", &running.to_string()]);
    home.vai(&["wait", &running.to_string()]);
    assert_eq!(home.ok(&["clean", "2"]), "2\n");
    home.ok(&["daemon", "restart"]);
    assert_eq!(
        home.submit(&["--", "true"]),
        3,
        "ids survive cleaning and restarts"
    );
}

#[test]
fn a_wait_for_a_job_that_is_cleaned_meanwhile_is_an_error() {
    let home = Home::new();
    let failed = home.submit(&["--", "false"]);
    home.vai(&["wait", &failed.to_string()]);
    let running = home.submit(&["--", "sleep", "30"]);
    home.until_spawned(running);

    let wait = home
        .command(&["wait", &failed.to_string(), &running.to_string()])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    home.ok(&["clean", &failed.to_string()]);
    home.ok(&["cancel", &running.to_string()]);

    let output = wait.wait_with_output().unwrap();
    assert_failure(&output, 1, "there is no job or sweep `1`");
}

// Checkout check at start

/// Fills the whole budget with a job that runs until `release` exists, then
/// queues `true` from `dir` behind it. Returns the queued job's id and the
/// file that releases the first one.
fn queue_behind_holder(home: &Home, dir: &std::path::Path) -> (String, PathBuf) {
    let release = home.dir.path().join("release");
    let wait = format!("while [ ! -e {} ]; do sleep 0.05; done", release.display());
    home.submit(&["--cpus", "4", "--", "sh", "-c", &wait]);
    let mut command = home.command(&["submit", "--json", "--cpus", "4", "--", "true"]);
    command.current_dir(dir);
    let output = command.output().unwrap();
    assert!(output.status.success());
    let id = serde_json::from_slice::<Value>(&output.stdout).unwrap()["id"].to_string();
    assert_eq!(home.json(&["show", &id])["state"], "queued");
    (id, release)
}

/// The record of a job queued from `dir` that ran after `change`.
fn run_after(dir: &std::path::Path, change: impl FnOnce()) -> Value {
    let home = Home::new();
    let (id, release) = queue_behind_holder(&home, dir);
    change();
    std::fs::write(release, "").unwrap();
    home.ok(&["wait", &id]);
    home.json(&["show", &id])
}

#[test]
fn a_commit_before_the_job_starts_is_flagged() {
    let repo = repository();
    let record = run_after(repo.path(), || {
        std::fs::write(repo.path().join("tracked.txt"), "two\n").unwrap();
        git(repo.path(), &["commit", "-q", "-am", "second"]);
    });
    assert_eq!(record["checkout_changed_before_start"], true);
}

#[test]
fn an_edit_to_a_tracked_file_before_the_job_starts_is_flagged() {
    let repo = repository();
    let record = run_after(repo.path(), || {
        std::fs::write(repo.path().join("tracked.txt"), "edited\n").unwrap();
    });
    assert_eq!(record["checkout_changed_before_start"], true);
}

#[test]
fn an_unchanged_checkout_is_not_flagged_and_untracked_files_do_not_count() {
    let repo = repository();
    let record = run_after(repo.path(), || {});
    assert_eq!(record["checkout_changed_before_start"], false);

    let record = run_after(repo.path(), || {
        std::fs::write(repo.path().join("input.dat"), "data").unwrap();
    });
    assert_eq!(record["checkout_changed_before_start"], false);
}

#[test]
fn a_repository_that_is_gone_at_start_counts_as_changed() {
    let repo = repository();
    let record = run_after(repo.path(), || {
        std::fs::remove_dir_all(repo.path().join(".git")).unwrap();
    });
    assert_eq!(record["checkout_changed_before_start"], true);
}

#[test]
fn a_job_without_a_checkout_has_nothing_to_check() {
    let dir = TempDir::new().unwrap();
    let record = run_after(dir.path(), || {});
    assert_eq!(record["state"], "succeeded");
    assert_eq!(record.get("checkout_changed_before_start"), None);
}

#[test]
fn a_job_cancelled_while_queued_is_never_checked() {
    let repo = repository();
    let home = Home::new();
    let (id, release) = queue_behind_holder(&home, repo.path());
    home.ok(&["cancel", &id]);
    std::fs::write(release, "").unwrap();
    let record = home.json(&["show", &id]);
    assert_eq!(record["state"], "cancelled");
    assert_eq!(record.get("checkout_changed_before_start"), None);
}

#[test]
fn resubmitting_a_stale_job_records_the_new_checkout_to_compare_with() {
    let repo = repository();
    let home = Home::new();
    let (id, release) = queue_behind_holder(&home, repo.path());
    let first = head(repo.path());

    let lock = std::fs::read_to_string(home.state().join("daemon.lock")).unwrap();
    assert!(
        Command::new("kill")
            .args(["-KILL", lock.trim()])
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(home.state_of(id.parse().unwrap()), "stale");

    std::fs::write(repo.path().join("tracked.txt"), "two\n").unwrap();
    git(repo.path(), &["commit", "-q", "-am", "second"]);
    let second = head(repo.path());
    assert_ne!(first, second);

    let mut resubmit = home.command(&["resubmit", &id]);
    resubmit.current_dir(repo.path());
    assert!(resubmit.output().unwrap().status.success());
    // The holder survived the crash as an orphan and still has the budget.
    std::fs::write(release, "").unwrap();
    home.ok(&["wait", &id]);
    let record = home.json(&["show", &id]);
    assert_eq!(
        record["provenance"]["checkout_at_submission"]["commit"],
        second
    );
    assert_eq!(record["checkout_changed_before_start"], false);
}

#[test]
fn a_status_that_fails_at_start_counts_as_changed_even_when_dirty_before() {
    let repo = repository();
    std::fs::write(repo.path().join("tracked.txt"), "edited\n").unwrap();
    let record = run_after(repo.path(), || {
        std::fs::write(repo.path().join(".git/index"), "corrupt").unwrap();
    });
    assert_eq!(
        record["provenance"]["checkout_at_submission"]["dirty"],
        true
    );
    assert_eq!(record["checkout_changed_before_start"], true);
}

/// A home whose `git` hangs for 30 s while the file `hang` exists.
fn home_with_hanging_git() -> (Home, PathBuf) {
    use std::os::unix::fs::PermissionsExt;

    let mut home = Home::new();
    let real = Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .unwrap()
        .stdout;
    let real = String::from_utf8(real).unwrap().trim().to_owned();
    let hang = home.dir.path().join("hang");
    let bin = home.dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let script = format!(
        "#!/bin/sh\nif [ -e {} ]; then sleep 30; fi\nexec {real} \"$@\"\n",
        hang.display()
    );
    std::fs::write(bin.join("git"), script).unwrap();
    std::fs::set_permissions(bin.join("git"), std::fs::Permissions::from_mode(0o755)).unwrap();
    home.shim = Some(bin);
    (home, hang)
}

#[test]
fn a_job_cancelled_while_its_checkout_is_read_is_not_spawned() {
    let repo = repository();
    let (home, hang) = home_with_hanging_git();
    let (id, release) = queue_behind_holder(&home, repo.path());
    std::fs::write(hang, "").unwrap();
    std::fs::write(release, "").unwrap();
    // Running, with git hanging: no process yet.
    home.until("the job to start", || {
        home.state_of(id.parse().unwrap()) == "running"
    });
    home.ok(&["cancel", &id]);
    let record = home.json(&["show", &id]);
    assert_eq!(record["state"], "cancelled");
    assert_eq!(record.get("process"), None);
    assert_eq!(record.get("checkout_changed_before_start"), None);

    // Its CPUs are free again, and the daemon stops without waiting for git.
    std::fs::remove_file(home.dir.path().join("hang")).unwrap();
    let next = home.submit(&["--cpus", "4", "--", "true"]);
    home.ok(&["wait", &next.to_string()]);
}

#[test]
fn stopping_the_daemon_while_a_checkout_is_read_cancels_the_job() {
    let repo = repository();
    let (home, hang) = home_with_hanging_git();
    let (id, release) = queue_behind_holder(&home, repo.path());
    std::fs::write(&hang, "").unwrap();
    std::fs::write(release, "").unwrap();
    home.until("the job to start", || {
        home.state_of(id.parse().unwrap()) == "running"
    });

    let lock = std::fs::read_to_string(home.state().join("daemon.lock")).unwrap();
    assert!(
        Command::new("kill")
            .args(["-TERM", lock.trim()])
            .status()
            .unwrap()
            .success()
    );
    home.until("the daemon to stop", || {
        !home.vai(&["daemon", "status"]).status.success()
    });
    std::fs::remove_file(hang).unwrap();
    // The next client starts a new daemon, which reads the record back.
    assert_eq!(home.state_of(id.parse().unwrap()), "cancelled");
}
