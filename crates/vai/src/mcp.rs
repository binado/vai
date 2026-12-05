//! `vai mcp`: a Model Context Protocol server on standard input and output,
//! built on the official `rmcp` SDK.
//!
//! Each tool is a request to the daemon, tagged with the session this process
//! created. The daemon client is blocking, so every call runs on a blocking
//! thread.

use std::path::PathBuf;
use std::process;
use std::str::FromStr;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::transport::stdio;
use rmcp::{ErrorData, ServerHandler, ServiceExt, schemars, tool, tool_handler, tool_router};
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
use crate::provenance;

/// The longest a `wait` blocks, whatever the caller asks for.
const MAX_WAIT_SECS: u64 = 300;

/// Lines of a log a call returns unless the caller says otherwise.
const DEFAULT_TAIL: u64 = 50;

/// Why a tool call failed: bad arguments, or the daemon's answer.
enum Failure {
    Params(String),
    Tool(String),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Tool(error.to_string())
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct SubmitArgs {
    /// Program and arguments; run directly, not through a shell.
    argv: Vec<String>,
    /// Directory to run in; defaults to the server's.
    cwd: Option<PathBuf>,
    /// CPUs to reserve; default 1.
    cpus: Option<u32>,
    /// `auto` (default), a number, or `off`.
    threads: Option<String>,
    label: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct StatusArgs {
    /// A job id such as `12`; default: every job of the session.
    target: Option<String>,
    /// Jobs of every session, not only this one's.
    #[serde(default)]
    all: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct ShowArgs {
    /// A job id such as `12`.
    target: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct LogsArgs {
    /// A job id such as `12`.
    target: String,
    /// Read standard error instead of standard output.
    #[serde(default)]
    stderr: bool,
    /// The last N lines; default 50. Not with `offset`.
    tail: Option<u64>,
    /// Everything from this byte on, such as a previous `next_offset`.
    offset: Option<u64>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct WaitArgs {
    /// Job ids such as `["12"]`.
    targets: Vec<String>,
    /// Seconds to wait at most, capped at 300.
    timeout_secs: u64,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct CancelArgs {
    /// Job ids such as `["12"]`.
    targets: Vec<String>,
}

/// Serves MCP on standard input until it closes.
pub fn serve() -> Result<Exit, Error> {
    let paths = Paths::from_env()?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(Error::Socket)?;
    runtime.block_on(async {
        let service = Vai::new(paths).serve(stdio()).await.map_err(protocol)?;
        service.waiting().await.map_err(protocol)?;
        Ok(Exit::Success)
    })
}

fn protocol(error: impl std::fmt::Display) -> Error {
    Error::Protocol(error.to_string())
}

/// A label unique to this process: when and by whom it was started.
fn new_session() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis());
    format!("mcp-{:x}-{}", millis, process::id())
}

#[derive(Clone)]
struct Vai {
    daemon: Arc<Daemon>,
}

impl Vai {
    fn new(paths: Paths) -> Self {
        Self {
            daemon: Arc::new(Daemon {
                paths,
                session: new_session(),
            }),
        }
    }

    /// Runs `call` against the daemon on a blocking thread.
    async fn run(
        &self,
        call: impl FnOnce(&Daemon) -> Result<Value, Failure> + Send + 'static,
    ) -> Result<CallToolResult, ErrorData> {
        let daemon = Arc::clone(&self.daemon);
        let result = tokio::task::spawn_blocking(move || call(&daemon))
            .await
            .map_err(|error| ErrorData::internal_error(error.to_string(), None))?;
        match result {
            Ok(value) => Ok(CallToolResult::success(vec![ContentBlock::text(
                value.to_string(),
            )])),
            Err(Failure::Tool(message)) => {
                Ok(CallToolResult::error(vec![ContentBlock::text(message)]))
            }
            Err(Failure::Params(message)) => Err(ErrorData::invalid_params(message, None)),
        }
    }
}

#[tool_router]
impl Vai {
    #[tool(
        description = "Queue a command with the vai daemon. Returns the job id. The command runs directly, not through a shell."
    )]
    async fn submit(
        &self,
        Parameters(args): Parameters<SubmitArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.run(move |daemon| daemon.submit(args)).await
    }

    #[tool(
        description = "List jobs with their state. Only this session's jobs unless `all` is set."
    )]
    async fn status(
        &self,
        Parameters(args): Parameters<StatusArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.run(move |daemon| daemon.status(args)).await
    }

    #[tool(description = "The full record of one job.")]
    async fn show(
        &self,
        Parameters(args): Parameters<ShowArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.run(move |daemon| daemon.show(args)).await
    }

    #[tool(
        description = "A job's output: the last `tail` lines (default 50), or everything from byte `offset`. Returns the text and `next_offset` to continue from."
    )]
    async fn logs(
        &self,
        Parameters(args): Parameters<LogsArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.run(move |daemon| daemon.logs(args)).await
    }

    #[tool(
        description = "Wait until every job is final, at most `timeout_secs` (capped at 300). Returns the jobs and `timed_out`; jobs still running stay `running`."
    )]
    async fn wait(
        &self,
        Parameters(args): Parameters<WaitArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.run(move |daemon| daemon.wait(args)).await
    }

    #[tool(description = "Cancel jobs. A running job gets SIGTERM, then SIGKILL after 5 seconds.")]
    async fn cancel(
        &self,
        Parameters(args): Parameters<CancelArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.run(move |daemon| daemon.cancel(args)).await
    }
}

#[tool_handler(name = "vai")]
impl ServerHandler for Vai {}

/// The daemon and the session this process submits under.
struct Daemon {
    paths: Paths,
    session: String,
}

impl Daemon {
    fn request(&self, request: &Request) -> Result<Response, Failure> {
        Ok(Client::connect_or_start(&self.paths)?.request(request)?)
    }

    fn submit(&self, args: SubmitArgs) -> Result<Value, Failure> {
        let argv = Argv::new(args.argv).map_err(|error| Failure::Params(error.to_string()))?;
        let here = std::env::current_dir().map_err(Error::CurrentDir)?;
        // The daemon resolves nothing: a relative directory is this process's.
        let cwd = match args.cwd {
            Some(cwd) => here.join(cwd),
            None => here,
        };
        let env = environment();
        let mut submit = Submit::new(argv, cwd.clone())
            .with_provenance(provenance::capture(&cwd, &env))
            .with_env(env)
            .with_session(&self.session);
        if let Some(cpus) = args.cpus {
            let cpus = std::num::NonZeroU32::new(cpus)
                .ok_or_else(|| Failure::Params("`cpus` must be at least 1".to_owned()))?;
            submit = submit.with_cpus(cpus);
        }
        if let Some(threads) = args.threads {
            let threads =
                Threads::from_str(&threads).map_err(|error| Failure::Params(error.to_string()))?;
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
            status = status.of(target_of(&target)?);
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
        match self.request(&Request::Show(Show::new(target_of(&args.target)?)))? {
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
        let logs = Logs::new(target_of(&args.target)?)
            .with_stream(stream)
            .with_range(range);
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
        let targets = targets_of(&args.targets)?;
        let timeout = Duration::from_secs(args.timeout_secs.min(MAX_WAIT_SECS));
        let deadline = Instant::now() + timeout;
        let (jobs, timed_out) = loop {
            let wait = Wait::new(targets.clone())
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
        match self.request(&Request::Cancel(Cancel::new(targets_of(&args.targets)?)))? {
            Response::Cancelled { ids } => Ok(json!({ "cancelled": ids })),
            other => Err(unexpected(&other)),
        }
    }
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

fn target_of(text: &str) -> Result<Target, Failure> {
    Target::from_str(text).map_err(|error| Failure::Params(error.to_string()))
}

fn targets_of(texts: &[String]) -> Result<Vec<Target>, Failure> {
    texts.iter().map(|text| target_of(text)).collect()
}
