//! Shared by the tests that run a real daemon.
#![allow(dead_code)]

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;
use tempfile::TempDir;

/// A state directory, and the daemon a client starts in it. Dropping it
/// stops the daemon and its jobs.
pub struct Home {
    dir: TempDir,
}

impl Home {
    pub fn new() -> Self {
        // Short, so the socket path fits in `sun_path`.
        let dir = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
        Self { dir }
    }

    pub fn state(&self) -> PathBuf {
        self.dir.path().join("vai")
    }

    pub fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_vai"));
        command
            .args(arguments)
            .env("XDG_STATE_HOME", self.dir.path())
            .env("VAI_CPUS", "4")
            .env_remove("VAI_SESSION")
            .stdin(Stdio::null());
        command
    }

    pub fn vai(&self, arguments: &[&str]) -> Output {
        self.command(arguments).output().unwrap()
    }

    /// Runs `arguments` with `input` on standard input.
    pub fn with_input(&self, arguments: &[&str], input: &str) -> Output {
        let mut child = self
            .command(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // vai may exit before reading everything, for example on a usage error.
        let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
        child.wait_with_output().unwrap()
    }

    /// Runs `arguments`, checks that they succeed, and returns stdout.
    pub fn ok(&self, arguments: &[&str]) -> String {
        let output = self.vai(arguments);
        assert!(
            output.status.success(),
            "{arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    pub fn json(&self, arguments: &[&str]) -> Value {
        serde_json::from_str(&self.ok(arguments)).unwrap()
    }

    pub fn submit(&self, arguments: &[&str]) -> u64 {
        let mut all = vec!["submit", "--json"];
        all.extend_from_slice(arguments);
        self.json(&all)["id"].as_u64().unwrap()
    }

    /// Runs `vai submit --array` with `lines` on its standard input.
    pub fn submit_array(&self, arguments: &[&str], lines: &str) -> Output {
        let mut child = self
            .command(&["submit", "--array"])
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

    pub fn state_of(&self, id: u64) -> String {
        self.json(&["show", &id.to_string()])["state"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    // Tests call this as `home.until`, next to the other `Home` helpers.
    #[allow(clippy::unused_self)]
    pub fn until(&self, what: &str, mut done: impl FnMut() -> bool) {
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
