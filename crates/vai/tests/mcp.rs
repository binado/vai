//! `vai mcp` over its standard input and output, against a daemon the first
//! call starts in a state directory of its own.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tempfile::TempDir;

/// A state directory. Dropping it stops the daemon and its jobs.
struct Home {
    dir: TempDir,
}

impl Home {
    fn new() -> Self {
        // Short, so the socket path fits in `sun_path`.
        let dir = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
        Self { dir }
    }

    fn vai(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_vai"));
        command
            .args(arguments)
            .env("XDG_STATE_HOME", self.dir.path())
            .env("VAI_CPUS", "4")
            .env_remove("VAI_SESSION");
        command
    }

    /// Starts `vai mcp`, one agent session.
    fn session(&self) -> Session {
        let mut child = self
            .vai(&["mcp"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Session {
            child,
            stdin,
            stdout,
            next: 1,
        }
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = self
            .vai(&["daemon", "stop", "--force"])
            .stdin(Stdio::null())
            .output();
    }
}

struct Session {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next: u64,
}

impl Session {
    fn send(&mut self, message: &Value) {
        writeln!(self.stdin, "{message}").unwrap();
    }

    fn read(&mut self) -> Value {
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|_| panic!("not JSON: {line:?}"))
    }

    /// Sends a request and returns its whole answer.
    fn request(&mut self, method: &str, params: &Value) -> Value {
        let id = self.next;
        self.next += 1;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        let answer = self.read();
        assert_eq!(answer["id"], id);
        answer
    }

    /// Calls a tool that must succeed, and returns its JSON text.
    fn tool(&mut self, name: &str, arguments: &Value) -> Value {
        let answer = self.raw_tool(name, arguments);
        assert_eq!(answer["result"]["isError"], false, "{answer}");
        let text = answer["result"]["content"][0]["text"].as_str().unwrap();
        serde_json::from_str(text).unwrap()
    }

    fn raw_tool(&mut self, name: &str, arguments: &Value) -> Value {
        self.request(
            "tools/call",
            &json!({ "name": name, "arguments": arguments }),
        )
    }

    fn initialize(&mut self) -> Value {
        let answer = self.request(
            "initialize",
            &json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "test", "version": "0" }
            }),
        );
        self.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        answer
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn it_initializes_and_lists_its_six_tools() {
    let home = Home::new();
    let mut session = home.session();
    let answer = session.initialize();
    assert_eq!(answer["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(answer["result"]["serverInfo"]["name"], "vai");

    let answer = session.request("tools/list", &json!({}));
    let mut names: Vec<_> = answer["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        ["cancel", "logs", "show", "status", "submit", "wait"]
    );
}

#[test]
fn a_job_is_submitted_waited_for_read_and_listed() {
    let home = Home::new();
    let mut session = home.session();
    session.initialize();

    let submitted = session.tool(
        "submit",
        &json!({ "argv": ["sh", "-c", "echo out"], "label": "greet" }),
    );
    assert_eq!(submitted["id"], 1);

    let waited = session.tool("wait", &json!({ "targets": ["1"], "timeout_secs": 10 }));
    assert_eq!(waited["timed_out"], false);
    assert_eq!(waited["jobs"][0]["state"], "succeeded");
    assert_eq!(waited["jobs"][0]["exit"], json!({ "code": 0 }));

    let logs = session.tool("logs", &json!({ "target": "1" }));
    assert_eq!(logs["text"], "out\n");
    assert_eq!(logs["next_offset"], 4);
    let more = session.tool("logs", &json!({ "target": "1", "offset": 4 }));
    assert_eq!(more["text"], "");

    let listed = session.tool("status", &json!({}));
    assert_eq!(listed[0]["id"], 1);
    assert_eq!(listed[0]["label"], "greet");
    assert_eq!(listed[0]["command"], "sh -c 'echo out'");

    let shown = session.tool("show", &json!({ "target": "1" }));
    assert_eq!(shown["state"], "succeeded");
    assert!(shown["cwd"].is_string());
}

#[test]
fn a_relative_cwd_is_resolved_against_the_servers_directory() {
    let home = Home::new();
    let mut session = home.session();
    session.initialize();

    session.tool("submit", &json!({ "argv": ["true"], "cwd": "." }));
    let shown = session.tool("show", &json!({ "target": "1" }));
    let here = std::env::current_dir().unwrap();
    assert_eq!(shown["cwd"], here.join(".").to_str().unwrap());
}

#[test]
fn status_lists_only_the_sessions_own_jobs_unless_asked_for_all() {
    let home = Home::new();
    let mut first = home.session();
    let mut second = home.session();
    first.initialize();
    second.initialize();

    first.tool("submit", &json!({ "argv": ["true"] }));

    assert_eq!(second.tool("status", &json!({})), json!([]));
    let all = second.tool("status", &json!({ "all": true }));
    assert_eq!(all.as_array().unwrap().len(), 1);
    assert_eq!(
        first.tool("status", &json!({})).as_array().unwrap().len(),
        1
    );
}

#[test]
fn wait_gives_up_at_its_timeout_and_reports_running() {
    let home = Home::new();
    let mut session = home.session();
    session.initialize();
    session.tool("submit", &json!({ "argv": ["sleep", "30"] }));

    let started = Instant::now();
    let waited = session.tool("wait", &json!({ "targets": ["1"], "timeout_secs": 1 }));
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(waited["timed_out"], true);
    assert_eq!(waited["jobs"][0]["state"], "running");

    let cancelled = session.tool("cancel", &json!({ "targets": ["1"] }));
    assert_eq!(cancelled["cancelled"], json!([1]));
}

#[test]
fn bad_arguments_are_errors_and_the_server_keeps_answering() {
    let home = Home::new();
    let mut session = home.session();
    session.initialize();

    for (name, arguments) in [
        ("submit", json!({ "argv": [] })),
        ("submit", json!({ "argv": ["true"], "cpus": 0 })),
        ("submit", json!({ "argv": ["true"], "colour": "red" })),
        ("wait", json!({ "targets": ["1"] })),
        ("logs", json!({ "target": "1", "tail": 5, "offset": 0 })),
        ("show", json!({ "target": "not-a-target!" })),
        ("nonesuch", json!({})),
    ] {
        let answer = session.raw_tool(name, &arguments);
        let rejected = answer["error"].is_object() || answer["result"]["isError"] == true;
        assert!(rejected, "{name} {arguments}: {answer}");
    }
    let answer = session.request("nonesuch/method", &json!({}));
    assert_eq!(answer["error"]["code"], -32601);
    session.send(&json!("not a request"));
    assert_eq!(session.read()["id"], Value::Null);

    // The daemon's refusals are results flagged as errors.
    let answer = session.raw_tool("show", &json!({ "target": "99" }));
    assert_eq!(answer["result"]["isError"], true);
    assert!(
        answer["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("99")
    );

    assert_eq!(session.request("ping", &json!({}))["result"], json!({}));
}
