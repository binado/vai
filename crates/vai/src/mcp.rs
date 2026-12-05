//! `vai mcp`: a Model Context Protocol server on standard input and output.
//!
//! One JSON-RPC message per line, answered one at a time. Each tool is a
//! request to the daemon, tagged with the session this process created.

use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::process;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::{Value, json};
use vai_daemon::Paths;
use vai_proto::{
    Argv, Cancel, JobRecord, LogRange, LogStream, Logs, Request, Response, Show, Status, Submit,
    Target, Threads, Wait,
};

use crate::client::Client;
use crate::commands::{environment, shown};
use crate::error::Error;
use crate::execute::Exit;

/// The protocol revision this server speaks.
const PROTOCOL: &str = "2025-06-18";

/// Revisions a client may ask for; any other gets [`PROTOCOL`].
const ACCEPTED: [&str; 3] = ["2025-03-26", "2025-06-18", "2024-11-05"];

/// The longest a `wait` blocks, whatever the caller asks for.
const MAX_WAIT_SECS: u64 = 300;

/// Lines of a log a call returns unless the caller says otherwise.
const DEFAULT_TAIL: u64 = 50;

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// Why a tool call failed: a protocol error, or a result flagged as an error.
enum Failure {
    Params(String),
    Tool(String),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Tool(error.to_string())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SubmitArgs {
    argv: Vec<String>,
    cwd: Option<PathBuf>,
    cpus: Option<std::num::NonZeroU32>,
    threads: Option<Threads>,
    label: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StatusArgs {
    target: Option<Target>,
    #[serde(default)]
    all: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShowArgs {
    target: Target,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LogsArgs {
    target: Target,
    #[serde(default)]
    stderr: bool,
    tail: Option<u64>,
    offset: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WaitArgs {
    targets: Vec<Target>,
    timeout_secs: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CancelArgs {
    targets: Vec<Target>,
}

/// Serves MCP on standard input until it closes.
pub fn serve() -> Result<Exit, Error> {
    let server = Server {
        paths: Paths::from_env()?,
        session: new_session(),
    };
    let mut out = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let line = line.map_err(Error::ReadStdin)?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(answer) = server.handle(&line) {
            writeln!(out, "{answer}")
                .and_then(|()| out.flush())
                .map_err(Error::WriteStdout)?;
        }
    }
    Ok(Exit::Success)
}

/// A label unique to this process: when and by whom it was started.
fn new_session() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis());
    format!("mcp-{:x}-{}", millis, process::id())
}

struct Server {
    paths: Paths,
    session: String,
}

impl Server {
    /// The answer to one line, or `None` for a notification.
    fn handle(&self, line: &str) -> Option<Value> {
        let message: Value = match serde_json::from_str(line) {
            Ok(message) => message,
            Err(error) => return Some(error_reply(Value::Null, PARSE_ERROR, error.to_string())),
        };
        if !message.is_object() {
            return Some(error_reply(
                Value::Null,
                INVALID_REQUEST,
                "not a JSON-RPC message".to_owned(),
            ));
        }
        let id = message.get("id")?.clone();
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        let method = message.get("method").and_then(Value::as_str).unwrap_or("");
        Some(match method {
            "initialize" => reply(id, initialize(&params)),
            "ping" => reply(id, json!({})),
            "tools/list" => reply(id, json!({ "tools": tools() })),
            "tools/call" => match self.call(&params) {
                Ok(result) => reply(id, content(result, false)),
                Err(Failure::Tool(message)) => reply(id, content(Value::String(message), true)),
                Err(Failure::Params(message)) => error_reply(id, INVALID_PARAMS, message),
            },
            other => error_reply(id, METHOD_NOT_FOUND, format!("unknown method `{other}`")),
        })
    }

    fn call(&self, params: &Value) -> Result<Value, Failure> {
        let name = params.get("name").and_then(Value::as_str).unwrap_or("");
        let arguments = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));
        match name {
            "submit" => self.submit(parse(arguments)?),
            "status" => self.status(parse(arguments)?),
            "show" => self.show(parse(arguments)?),
            "logs" => self.logs(parse(arguments)?),
            "wait" => self.wait(parse(arguments)?),
            "cancel" => self.cancel(parse(arguments)?),
            other => Err(Failure::Params(format!("unknown tool `{other}`"))),
        }
    }

    fn request(&self, request: &Request) -> Result<Response, Failure> {
        Ok(Client::connect_or_start(&self.paths)?.request(request)?)
    }

    fn submit(&self, args: SubmitArgs) -> Result<Value, Failure> {
        let argv = Argv::new(args.argv).map_err(|error| Failure::Params(error.to_string()))?;
        let cwd = match args.cwd {
            Some(cwd) => cwd,
            None => std::env::current_dir().map_err(Error::CurrentDir)?,
        };
        let mut submit = Submit::new(argv, cwd)
            .with_env(environment())
            .with_session(&self.session);
        if let Some(cpus) = args.cpus {
            submit = submit.with_cpus(cpus);
        }
        if let Some(threads) = args.threads {
            submit = submit.with_threads(threads);
        }
        if let Some(label) = args.label {
            submit = submit.with_label(label);
        }
        match self.request(&Request::Submit(submit))? {
            Response::Submitted { id } => Ok(json!({ "id": id })),
            other => Err(unexpected(&other)),
        }
    }

    fn status(&self, args: StatusArgs) -> Result<Value, Failure> {
        let mut status = Status::all();
        if let Some(target) = args.target {
            status = status.of(target);
        }
        if !args.all {
            status = status.in_session(&self.session);
        }
        match self.request(&Request::Status(status))? {
            Response::Jobs { jobs } => Ok(summaries(&jobs)),
            other => Err(unexpected(&other)),
        }
    }

    fn show(&self, args: ShowArgs) -> Result<Value, Failure> {
        match self.request(&Request::Show(Show::new(args.target)))? {
            Response::Job { job } => Ok(serde_json::to_value(job).expect("records serialize")),
            other => Err(unexpected(&other)),
        }
    }

    fn logs(&self, args: LogsArgs) -> Result<Value, Failure> {
        let range = match (args.offset, args.tail) {
            (Some(_), Some(_)) => {
                return Err(Failure::Params(
                    "give `tail` or `offset`, not both".to_owned(),
                ));
            }
            (Some(offset), None) => LogRange::Offset(offset),
            (None, tail) => LogRange::Tail(tail.unwrap_or(DEFAULT_TAIL)),
        };
        let stream = if args.stderr {
            LogStream::Stderr
        } else {
            LogStream::Stdout
        };
        let logs = Logs::new(args.target).with_stream(stream).with_range(range);
        match self.request(&Request::Logs(logs))? {
            Response::Logs { text, next_offset } => {
                Ok(json!({ "text": text, "next_offset": next_offset }))
            }
            other => Err(unexpected(&other)),
        }
    }

    /// Waits at most `timeout_secs` (capped), starting the daemon again if it
    /// dies meanwhile.
    fn wait(&self, args: WaitArgs) -> Result<Value, Failure> {
        let timeout = Duration::from_secs(args.timeout_secs.min(MAX_WAIT_SECS));
        let deadline = Instant::now() + timeout;
        let (jobs, timed_out) = loop {
            let wait = Wait::new(args.targets.clone())
                .with_timeout(deadline.saturating_duration_since(Instant::now()));
            let mut client = Client::connect_or_start(&self.paths)?;
            match client.request(&Request::Wait(wait)) {
                Ok(Response::Waited { jobs, timed_out }) => break (jobs, timed_out),
                Ok(other) => return Err(unexpected(&other)),
                Err(Error::DaemonGone) => continue,
                Err(error) => return Err(error.into()),
            }
        };
        Ok(json!({ "jobs": summaries(&jobs), "timed_out": timed_out }))
    }

    fn cancel(&self, args: CancelArgs) -> Result<Value, Failure> {
        match self.request(&Request::Cancel(Cancel::new(args.targets)))? {
            Response::Cancelled { ids } => Ok(json!({ "cancelled": ids })),
            other => Err(unexpected(&other)),
        }
    }
}

fn parse<T: serde::de::DeserializeOwned>(arguments: Value) -> Result<T, Failure> {
    serde_json::from_value(arguments).map_err(|error| Failure::Params(error.to_string()))
}

fn unexpected(response: &Response) -> Failure {
    Error::Protocol(format!("{response:?}")).into()
}

/// Jobs as `{id, state, command, …}`, without the fields only `show` needs.
fn summaries(jobs: &[JobRecord]) -> Value {
    jobs.iter().map(summary).collect()
}

fn summary(job: &JobRecord) -> Value {
    let mut summary = json!({
        "id": job.id(),
        "state": job.state(),
        "command": shown(job.argv()),
    });
    if let Some(label) = job.label() {
        summary["label"] = json!(label);
    }
    if let Some(exit) = job.exit() {
        summary["exit"] = json!(exit);
    }
    summary
}

fn initialize(params: &Value) -> Value {
    let asked = params.get("protocolVersion").and_then(Value::as_str);
    let version = asked
        .filter(|asked| ACCEPTED.contains(asked))
        .unwrap_or(PROTOCOL);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "vai", "version": env!("CARGO_PKG_VERSION") },
    })
}

fn reply(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error_reply(id: Value, code: i64, message: String) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// A tool result: the value as compact JSON text, or an error message.
fn content(value: Value, is_error: bool) -> Value {
    let text = match value {
        Value::String(text) => text,
        value => value.to_string(),
    };
    json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
}

fn tools() -> Value {
    let target = json!({ "type": "string", "description": "A job id such as `12`." });
    let targets = json!({ "type": "array", "items": target, "minItems": 1 });
    json!([
        {
            "name": "submit",
            "description": "Queue a command with the vai daemon. Returns the job id. The command runs directly, not through a shell.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "argv": { "type": "array", "items": { "type": "string" }, "minItems": 1, "description": "Program and arguments." },
                    "cwd": { "type": "string", "description": "Directory to run in; defaults to the server's." },
                    "cpus": { "type": "integer", "minimum": 1, "description": "CPUs to reserve; default 1." },
                    "threads": { "type": "string", "description": "`auto` (default), a number, or `off`." },
                    "label": { "type": "string" }
                },
                "required": ["argv"],
                "additionalProperties": false
            }
        },
        {
            "name": "status",
            "description": "List jobs with their state. Only this session's jobs unless `all` is set.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": target,
                    "all": { "type": "boolean", "description": "Jobs of every session." }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "show",
            "description": "The full record of one job.",
            "inputSchema": {
                "type": "object",
                "properties": { "target": target },
                "required": ["target"],
                "additionalProperties": false
            }
        },
        {
            "name": "logs",
            "description": "A job's output: the last `tail` lines (default 50), or everything from byte `offset`. Returns the text and `next_offset` to continue from.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": target,
                    "stderr": { "type": "boolean", "description": "Read standard error instead of standard output." },
                    "tail": { "type": "integer", "minimum": 0 },
                    "offset": { "type": "integer", "minimum": 0 }
                },
                "required": ["target"],
                "additionalProperties": false
            }
        },
        {
            "name": "wait",
            "description": format!("Wait until every job is final, at most `timeout_secs` (capped at {MAX_WAIT_SECS}). Returns the jobs and `timed_out`; jobs still running stay `running`."),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "targets": targets,
                    "timeout_secs": { "type": "integer", "minimum": 0 }
                },
                "required": ["targets", "timeout_secs"],
                "additionalProperties": false
            }
        },
        {
            "name": "cancel",
            "description": "Cancel jobs. A running job gets SIGTERM, then SIGKILL after 5 seconds.",
            "inputSchema": {
                "type": "object",
                "properties": { "targets": targets },
                "required": ["targets"],
                "additionalProperties": false
            }
        }
    ])
}
