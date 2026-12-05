# vai (binary)

The CLI around `vai-exec` (`vai run`) and the daemon's client (every other
subcommand), and the `vai daemon` process itself through `vai_daemon::serve`. All
modules are private.

## Modules

- **`cli`** — clap. `Cli` holds a `Command` subcommand. `RunArgs::input` resolves the
  positional (`None` or `-` is `Input::Stdin`), and `RunArgs::mode` resolves the flags
  into `Run` (private fields), which builds `vai_exec::Options`. It does not walk
  paths. `cli::jobs` holds the daemon subcommands' arguments, parsed with
  `vai-proto`'s `FromStr` types (`Target`, `SweepName`, `Threads`) and the private
  `duration` parser. `daemon --cpus` reads `VAI_CPUS`; the hidden `--detach` is
  what a client passes when it starts the daemon.
- **`client`** — `Client`: a blocking `UnixStream`, one JSON line per request and per
  answer. `connect` returns `None` when nothing listens, or when the daemon closes
  the connection before its handshake (it is stopping); it checks the handshake's
  protocol. `connect_or_start` spawns `vai daemon --detach` (stderr appended to
  `daemon.log`) and retries with backoff for 5 s. `request` turns
  `Response::Error` into `Error::Refused`, and a closed connection into
  `Error::DaemonGone`.
- **`commands`** — one function per daemon subcommand. `submit` (with `--sweep`, it reads stdin with `input::parse`, so a bad line or empty input submits nothing, and sends one `SubmitSweep`) and `resubmit`
  capture the UTF-8 environment and the current directory, and `submit` its provenance. `wait` reconnects and
  resends with the remaining timeout on `DaemonGone`; `logs --follow` asks the
  daemon for the job's state and reads the log file itself every 200 ms.
- **`mcp`** — `vai mcp`: a server on the official `rmcp` SDK over stdio (`#[tool_router]`,
  one tool per daemon request). Tokio runs only here, as a current-thread runtime;
  the blocking `Client` is used from `spawn_blocking`. It creates a session id
  (`mcp-<ms hex>-<pid>`), tags every submit with it and filters `status` by it.
  `wait` caps its timeout, reconnects on `DaemonGone` and resumes. Targets arrive as
  strings and are parsed with `vai-proto`. Bad arguments and daemon refusals are both
  `isError` results (rmcp reports malformed arguments that way); our own checks
  (`cpus`, targets, `tail` with `offset`) are JSON-RPC invalid-params errors.
- **`provenance`** — `capture` builds the `Provenance` of a submission: the allowlist
  (names, prefixes, and `VAI_ENV_ALLOW`) decides which values are kept in full and
  which are SHA-256 hashed, and `git` runs as a subprocess in the cwd (`rev-parse HEAD`,
  `status --porcelain --untracked-files=no`, `diff HEAD` capped at 1 MiB). Not a
  repository, no commit or no `git`: no checkout, no error. `resubmit` sends only the
  environment part.
- **`input`** — `parse`: JSON Lines → `Vec<Command>`. Every line is parsed before any
  command is returned. Each line that is not blank (only ASCII whitespace) must be a
  JSON array of strings with at least one element; each argument is also checked with
  `render_shell`, since `Command` hides a NUL from rendering. `InputError` names the
  1-based line, counting blank lines, and the column for JSON errors.
- **`execute`** — takes the commands, returns at once when there are none, picks the observer, installs the `ctrlc` handler (first signal `terminate`;
  second `kill`, then exit 130 after a short grace so held output can be written;
  third exit at once), runs, and prints the failure report.
- **`ui`** — observers and reports: `Stream` (holds a command's output in temporary
  files until it finishes, then writes it whole), `Progress` (indicatif), and
  `report_failures`/`tail`.
- **`style`** — colors of messages on stderr and of `--help`. Every style goes through
  `console` with `for_stderr`, so `NO_COLOR` and non-terminals get plain text.
- **`error`** — the CLI `Error`: input and run errors, and the
  client's errors (`Connect`, `StartDaemon`, `DaemonGone`, `Version`, `Refused`, …).
- **`main`** — dispatch on the subcommand. For `run`: read the whole input once,
  parse once, then run. `Exit::Code` carries a daemon subcommand's own exit code
  (`wait` with a job that did not succeed, `daemon status` when none runs). It
  contains no parsing rules.

## CLI surface

```text
vai run [INPUT] [-j N] [--keep-going] [--progress] [--log-dir DIR]
vai submit | resubmit | ps | show | logs | wait | cancel | clean | daemon   # see README.md
vai mcp
```

A bare `vai` prints the subcommands and exits 2. `-j`
defaults to 1 (sequential, in input order). Every `run` flag combination is valid;
`--log-dir` and `VAI_LOG_DIR` (both clap) are the only way to get a log directory,
and there is no default one. `run` has no template, no printing mode and no
`--`-delimited trailing argv. The daemon subcommands follow `DESIGN.md`'s CLI
section; their argument errors are usage errors (exit 2), the daemon's refusals
exit 1.

## Behavior

- **Input** is read to the end before anything runs, so a bad line anywhere runs
  nothing; parse errors exit 1, usage errors 2. Empty input runs nothing, creates no
  log directory and exits 0. The commands' stdin is closed (`vai-exec`), which also
  keeps them off vai's own input.
- **Output** is grouped by the `Stream` observer. Each stream of each command is a
  `Slot`: empty, held in an unnamed `tempfile`, or direct. On `Finished` the held files
  are written, stdout then stderr, under the `output` lock, which is separate from the
  lock on the files so other commands keep appending. When a file cannot be created or
  written, vai warns once and the slot turns direct, after writing what it held. At the
  end one `✗ <line> (<status>)`, or `✗ <line>: <error>` when it could not run, per
  failed command goes to stderr.
- **Interrupts**: the first SIGINT, SIGTERM or SIGHUP calls `Cancel::terminate`, and
  `run` reports `Outcome::Interrupted` (exit 130). A second calls `Cancel::kill`: the
  pipes close, `Finished` writes the held output and `run` returns, with a thread that
  exits 130 after `FLUSH_GRACE` in case it does not. A third exits 130 at once.
- **`--progress`** is the other, exclusive presentation: an indicatif `MultiProgress`
  on stderr (plain `✓`/`✗` lines when hidden) and no command output. Output goes to
  the log files, or to null with a start-up warning when no log directory is set;
  failed logs get their tail repeated, and a hint follows when output was discarded.

## Testing

CLI tests spawn the real binary with `env!("CARGO_BIN_EXE_vai")` and feed it JSON
Lines (built with `serde_json`) on stdin or from a tempfile, covering the input
contract and its errors, argv boundaries, output grouping, logs, exit statuses,
signals, and usage errors. `command()` prepends `run`; `bare()` runs `vai` with
exactly the given arguments, for the subcommand tests.

`tests/mcp.rs` spawns `vai mcp` with its own `XDG_STATE_HOME` and speaks JSON-RPC over its pipes, several sessions against one daemon.

`tests/daemon.rs` gives each test a `Home`: its own `XDG_STATE_HOME` under `/tmp`
(short, for the socket path), `VAI_CPUS=4`, and a `Drop` that runs
`vai daemon stop --force`. The first client starts the daemon. It ends with the M0
acceptance test from `DESIGN.md`, which kills the daemon with SIGKILL (its pid is
in `daemon.lock`).
