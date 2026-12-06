# vai (binary)

The CLI: the daemon's client (every subcommand, `vai run` included), and the `vai daemon` process itself through `vai_daemon::serve`. All
modules are private.

## Modules

- **`cli`** — clap. `Cli` holds a `Command` subcommand. `RunArgs::input` resolves the
  positional (`None` or `-` is `Input::Stdin`). `cli::jobs` holds the daemon
  subcommands' arguments, parsed with `vai-proto`'s `FromStr` types (`Target`,
  `ArrayName`, `Threads`) and the private `duration` parser; `jobs::Settings` (cpus,
  threads, label, session) is flattened into both `submit` and `run`.
  `daemon --cpus` reads `VAI_CPUS`; the hidden `--detach` is what a client passes
  when it starts the daemon.
- **`client`** — `Client`: a blocking `UnixStream`, one JSON line per request and per
  answer. `connect` returns `None` when nothing listens, or when the daemon closes
  the connection before its handshake (it is stopping); it checks the handshake's
  protocol. `connect_or_start` spawns `vai daemon --detach` (stderr appended to
  `daemon.log`) and retries with backoff for 5 s. `request` turns
  `Response::Error` into `Error::Refused`, and a closed connection into
  `Error::DaemonGone`.
- **`commands`** — one function per daemon subcommand. `submit` (with `--array`, it reads stdin with `input::parse`, so a bad line or empty input submits nothing, and sends one `SubmitArray` through `queue_array`, which `run` uses too) and `resubmit`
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
  (names, prefixes, and `VAI_ENV_ALLOW`) decides which variables are kept, in full;
  the others are dropped, and `git` runs as a subprocess in the cwd (`rev-parse HEAD`,
  `status --porcelain --untracked-files=no`, `diff HEAD` capped at 1 MiB). Not a
  repository, no commit or no `git`: no checkout, no error.
- **`input`** — `read` takes the whole input; `parse`: JSON Lines → `Vec<Argv>`. Every line is parsed before any
  command is returned. Each line that is not blank (only ASCII whitespace) must be a
  JSON array of strings with at least one element; each argument must also be
  quotable by `shell::quote`, so a NUL is refused here. `InputError` names the
  1-based line, counting blank lines, and the column for JSON errors.
- **`shell`** — `quote`: argv as shell syntax with `shlex::try_quote`, for display only.
- **`run`** — `vai run`: parse the input (empty: return, without the daemon), queue it as
  the array `run-<pid>-<ms>`, wait on it in slices of 100 ms (reconnecting on
  `DaemonGone`), then print each job's log files, read from the state directory in
  index order, and the failure lines. A `ctrlc` handler counts signals: the first makes
  the loop cancel the array, the second exits 130. The exit status is the first
  failed job's, in index order.
- **`style`** — colors of messages on stderr and of `--help`. Every style goes through
  `console` with `for_stderr`, so `NO_COLOR` and non-terminals get plain text.
- **`error`** — the CLI `Error`: input errors, and the
  client's errors (`Connect`, `StartDaemon`, `DaemonGone`, `Version`, `Refused`, …).
- **`main`** — dispatch on the subcommand. `Exit::Code` carries a subcommand's own exit
  code (`wait` with a job that did not succeed, `daemon status` when none runs, `run`
  with its first failure). It contains no parsing rules.

## CLI surface

```text
vai run [INPUT] [--cpus N] [--threads auto|N|off] [--label L] [--session ID]
vai submit | resubmit | ps | show | logs | wait | cancel | clean | daemon   # see README.md
vai mcp
```

A bare `vai` prints the subcommands and exits 2. `run` has no `-j`, `--keep-going`,
`--progress` or `--log-dir`: how many commands run at once is the daemon's budget,
every command runs, and the output is in the daemon's logs. `run` has no template,
no printing mode and no `--`-delimited trailing argv. The daemon subcommands follow
`DESIGN.md`'s CLI section; their argument errors are usage errors (exit 2), the
daemon's refusals exit 1.

## Behavior

- **Input** is read to the end before anything is queued, so a bad line anywhere
  queues nothing; parse errors exit 1, usage errors 2. Empty input runs nothing, does
  not start the daemon and exits 0.
- **Output** is printed after the whole array is final, in index order: each job's
  stdout file, then its stderr file, a newline added when one is missing. The files
  are read directly, so a job that never started prints nothing. Then one
  `✗ <command> (exit status: N | signal: N | <state>)` per job that did not succeed.
- **Interrupts**: the first SIGINT, SIGTERM or SIGHUP cancels the array (the daemon
  sends SIGTERM, then SIGKILL after its grace), vai prints what was written and exits
  130; a second exits 130 at once.

## Testing

CLI tests (`tests/cli.rs`) spawn the real binary against a `Home` (below) and feed it
JSON Lines on stdin or from a tempfile, covering the input contract and its errors,
argv boundaries, output order, exit statuses, the shared budget, the array `run`
leaves behind, interrupts, and usage errors.

`tests/mcp.rs` spawns `vai mcp` with its own `XDG_STATE_HOME` and speaks JSON-RPC over its pipes, several sessions against one daemon.

`tests/common/mod.rs` gives each test of `cli.rs` and `daemon.rs` a `Home`: its own `XDG_STATE_HOME` under `/tmp`
(short, for the socket path), `VAI_CPUS=4`, and a `Drop` that runs
`vai daemon stop --force`. The first client starts the daemon. It ends with the M0
acceptance test from `DESIGN.md`, which kills the daemon with SIGKILL (its pid is
in `daemon.lock`).
