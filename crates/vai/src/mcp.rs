//! `vai mcp`: a Model Context Protocol server on standard input and output,
//! built on the official `rmcp` SDK.
//!
//! Each tool is a request to the daemon through `vai_api::Client`, tagged
//! with the session this process created.

use std::path::PathBuf;
use std::process;
use std::str::FromStr;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::transport::stdio;
use rmcp::{ErrorData, ServerHandler, ServiceExt, schemars, tool, tool_handler, tool_router};
use serde::Deserialize;
use serde_json::{Value, json};
use vai_api::{
    Argv, Client, JobRecord, LogRange, LogStream, Logs, Status, SubmitOptions, Target, Threads,
};

use crate::commands::{client, shown};
use crate::error::Error;
use crate::run::Exit;

/// The longest a `wait` blocks, whatever the caller asks for.
const MAX_WAIT_SECS: u64 = 300;

/// Lines of a log a call returns unless the caller says otherwise.
const DEFAULT_TAIL: u64 = 50;

/// Why a tool call failed: bad arguments, or the daemon's answer.
enum Failure {
    Params(String),
    Tool(String),
}

impl From<vai_api::Error> for Failure {
    fn from(error: vai_api::Error) -> Self {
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
pub async fn serve() -> Result<Exit, Error> {
    let service = Vai::new(client()?).serve(stdio()).await.map_err(protocol)?;
    service.waiting().await.map_err(protocol)?;
    Ok(Exit::Success)
}

fn protocol(error: impl std::fmt::Display) -> Error {
    Error::Mcp(error.to_string())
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
    fn new(client: Client) -> Self {
        Self {
            daemon: Arc::new(Daemon {
                client,
                session: new_session(),
            }),
        }
    }

    /// Turns what a tool produced into its result.
    fn done(result: Result<Value, Failure>) -> Result<CallToolResult, ErrorData> {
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
        Self::done(self.daemon.submit(args).await)
    }

    #[tool(
        description = "List jobs with their state. Only this session's jobs unless `all` is set."
    )]
    async fn status(
        &self,
        Parameters(args): Parameters<StatusArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        Self::done(self.daemon.status(args).await)
    }

    #[tool(description = "The full record of one job.")]
    async fn show(
        &self,
        Parameters(args): Parameters<ShowArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        Self::done(self.daemon.show(args).await)
    }

    #[tool(
        description = "A job's output: the last `tail` lines (default 50), or everything from byte `offset`. Returns the text and `next_offset` to continue from."
    )]
    async fn logs(
        &self,
        Parameters(args): Parameters<LogsArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        Self::done(self.daemon.logs(args).await)
    }

    #[tool(
        description = "Wait until every job is final, at most `timeout_secs` (capped at 300). Returns the jobs and `timed_out`; jobs still running stay `running`."
    )]
    async fn wait(
        &self,
        Parameters(args): Parameters<WaitArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        Self::done(self.daemon.wait(args).await)
    }

    #[tool(description = "Cancel jobs. A running job gets SIGTERM, then SIGKILL after 5 seconds.")]
    async fn cancel(
        &self,
        Parameters(args): Parameters<CancelArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        Self::done(self.daemon.cancel(args).await)
    }
}

// `tool_handler` emits an async impl that does not await. The lint is newer than the MSRV.
#[allow(unknown_lints, clippy::unused_async_trait_impl)]
#[tool_handler(name = "vai")]
impl ServerHandler for Vai {}

/// The daemon and the session this process submits under.
struct Daemon {
    client: Client,
    session: String,
}

impl Daemon {
    async fn submit(&self, args: SubmitArgs) -> Result<Value, Failure> {
        let argv = Argv::new(args.argv).map_err(|error| Failure::Params(error.to_string()))?;
        let mut options = SubmitOptions::new().session(&self.session);
        if let Some(cwd) = args.cwd {
            options = options.cwd(cwd);
        }
        if let Some(label) = args.label {
            options = options.label(label);
        }
        if let Some(cpus) = args.cpus {
            let cpus = std::num::NonZeroU32::new(cpus)
                .ok_or_else(|| Failure::Params("`cpus` must be at least 1".to_owned()))?;
            options = options.cpus(cpus);
        }
        if let Some(threads) = args.threads {
            let threads =
                Threads::from_str(&threads).map_err(|error| Failure::Params(error.to_string()))?;
            options = options.threads(threads);
        }
        let id = self.client.submit(argv, options).await?;
        Ok(json!({ "id": id }))
    }

    async fn status(&self, args: StatusArgs) -> Result<Value, Failure> {
        let status = Status {
            target: args.target.map(|target| target_of(&target)).transpose()?,
            session: (!args.all).then(|| self.session.clone()),
        };
        Ok(summaries(&self.client.ps(status).await?))
    }

    async fn show(&self, args: ShowArgs) -> Result<Value, Failure> {
        let job = self.client.show(target_of(&args.target)?).await?;
        Ok(serde_json::to_value(job).expect("records serialize"))
    }

    async fn logs(&self, args: LogsArgs) -> Result<Value, Failure> {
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
        let logs = Logs {
            target: target_of(&args.target)?,
            stream,
            range,
        };
        let chunk = self.client.logs(logs).await?;
        Ok(json!({ "text": chunk.text, "next_offset": chunk.next_offset }))
    }

    /// Waits at most `timeout_secs` (capped).
    async fn wait(&self, args: WaitArgs) -> Result<Value, Failure> {
        let targets = targets_of(&args.targets)?;
        let timeout = Duration::from_secs(args.timeout_secs.min(MAX_WAIT_SECS));
        let waited = self.client.wait(targets, Some(timeout)).await?;
        Ok(json!({ "jobs": summaries(&waited.jobs), "timed_out": waited.timed_out }))
    }

    async fn cancel(&self, args: CancelArgs) -> Result<Value, Failure> {
        let ids = self.client.cancel(targets_of(&args.targets)?).await?;
        Ok(json!({ "cancelled": ids }))
    }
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
