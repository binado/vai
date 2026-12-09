# vai-api

The API of the daemon, for every client (CLI, `vai mcp`, a later TUI, other crates):
the vocabulary (ids, states, targets, thread settings, the handshake and the
requests) and, behind the default `client` feature, the async `Client`. Without
`client` it depends only on `serde` and `thiserror`: no tokio, no I/O. With it, on
tokio, `serde_json` and `etcetera`. No CLI crates either way. The workspace lints forbid `unsafe_code`.

## API

- **`Argv`** — a non-empty `Vec<String>`; (de)serializes as a JSON array and
  rejects `[]`.
- **`Argvs`** — a non-empty `Vec<Argv>` (an array's commands); rejects `[]` with `EmptyArray`.
- **`JobId`** — non-zero `u64` newtype; `FromStr` accepts ASCII digits only (no `+`), and neither it nor
  deserializing accepts 0. `next()` is `None` past `u64::MAX`.
- **`JobState`** — the nine states of `DESIGN.md`'s diagram, `snake_case` in JSON;
  `is_final()` and `holds_reservation()`.
- **`Target`** — `Job(JobId)`, `ArrayJob(ArrayJob)` or `Array(ArrayName)`, written
  `<id>`, `<array>.<index>`, `<array>`; serialized as that string.
- **`ArrayName`** — ASCII letters, digits, `-`, `_`, not only digits, so it never
  parses as a job id.
- **`Threads`** — `Auto` (default), `Count(NonZeroU32)`, `Off`; written `auto|N|off`.
- **`Handshake`**, **`PROTOCOL_VERSION`** — `check(client_version)` compares only the
  protocol, never the releases; `VersionMismatch` says to run `vai daemon restart`.
- **`Request`** — internally tagged on `"type"`: `Submit`, `SubmitArray` (a name, an `Argvs` (at least one `Argv`, checked when read) and the settings they share; `submits()` gives one `Submit` each), `Status`, `Wait`,
  `Cancel`, `Resubmit`, `Show`, `Logs` (`LogStream`, `LogRange::Tail|Offset`), `Clean` and
  `Shutdown`. Requests and responses are plain data: public fields, no builders or
  accessors, serde defaults for optional fields (`cpus` 1, `threads` auto). `Submit::new`
  and `Logs::new` fill in those defaults. `Wait`'s timeout and `Clean`'s age travel as `timeout_ms` and `older_than_ms`.
- **`Response`** — internally tagged on `"type"`, struct variants. `ArraySubmitted` answers `SubmitArray` with the ids in index order. `Error` carries a
  `RequestError` (`#[non_exhaustive]`, tagged on `"kind"`), whose messages the CLI
  prints as they are.
- **`JobRecord`** — the `meta.json` schema and what `show`, `ps` and `wait` return:
  one type on disk and on the wire. A job in an array has `array` and `index` (from 0),
  both or neither; the fields are optional and skipped when absent, so
  `PROTOCOL_VERSION` is unchanged (as it is for `SubmitArray`, a new request an older daemon refuses as a bad request). Times are Unix milliseconds. Its state moves only
  through transition methods (`mark_running`, `record_spawn`, `end`, …), and one read
  from disk or the socket is refused when its fields contradict its state. `Process`
  holds a pid that names one group (1 to `i32::MAX`, checked when read); `Exit` is
  `{"code": N}` or `{"signal": N}`. `Rusage` (peak RSS in bytes, user and system CPU
  microseconds) is set with `end_with_usage`, only for a spawned job that ended
  succeeded, failed or cancelled. It never holds the submitted environment, only
  `env_set`, the variables vai set, recorded by `record_spawn` (empty before the spawn).
- **`Provenance`**, **`GitRecord`** — what the client captures at submit time,
  carried by `Submit` (optional) and kept in `JobRecord::provenance`. `Provenance`
  holds the allowlisted environment as a plain name-to-value map (the client decides
  which; nothing is hashed) and the checkout; `GitRecord` is the commit, a dirty flag
  and an optional, possibly truncated diff (only when dirty). `JobRecord::requeue`
  keeps the provenance of the submission.
- **`ParseError`** — every `FromStr` and `Argv` error.

## The client (feature `client`)

- **`Paths`** — `$XDG_STATE_HOME/vai` or `~/.local/state/vai` and the files under it
  (`vai.sock`, `daemon.lock`, `daemon.log`, `next_id`, `jobs/<id>/…`); `from_env` or
  `new(root)`. The daemon uses it too, so it lives here.
- **`Client`** — `Client::new(paths)` / `from_env()`, `with_program(path)` (the `vai`
  that starts the daemon; `vai` on `PATH` by default). It holds no connection: every
  call opens its own, past the handshake, and starts `<program> daemon --detach
  --state-dir <root>` (stderr appended to `daemon.log`, retried with backoff for 5 s) when
  none listens (or, with `with_current_exe()`, re-launches the current executable with
  the `DaemonMode` environment: `VAI_DAEMON_MODE`, `VAI_DAEMON_STATE_DIR`,
  `VAI_DAEMON_CPUS`; the host calls `vai_daemon::run_if_daemon_mode()` first in `main`.
  Jobs get only the environment they were submitted with, so the marker never reaches
  them). So a client is `Clone`, methods take `&self`, and a call that outlives a
  daemon meets the next one: `wait` resends with the time left on `DaemonGone`. One
  method per request: `submit`, `submit_array`, `ps`, `show`, `wait`, `cancel`,
  `resubmit`, `resubmit_stale`, `clean`, `logs`, `follow`; and `is_running`,
  `start_daemon`, `stop_daemon` for the daemon itself. Requests and answers that are
  already plain data (`Status`, `Logs`, `Target`) are used as they are; `Waited` and
  `Chunk` are the answers that needed a type.
- **`SubmitOptions`** — what a job or array is submitted with besides its command:
  `cwd`, `env`, `cpus`, `threads`, `label`, `session`, `no_provenance`. What is not
  set comes from the calling process (current directory, environment), and so does
  the provenance, captured at submit time (allowlist of names, prefixes and
  `VAI_ENV_ALLOW`, kept in full; `git` run in the cwd: `rev-parse HEAD`, `status
  --porcelain --untracked-files=no`, `diff HEAD` capped at 1 MiB; not a repository,
  no commit or no `git` means no checkout, not an error). A relative `cwd` is
  resolved against the current directory, since the daemon resolves nothing.
- **`Follow`** — `follow(logs)` returns the part `logs` selects, then `next()` yields
  new output as the job writes it and `None` once it ended. It reads the log file
  itself (every 200 ms), so it works only where the daemon's files are, asking the
  daemon for the job's state before each read.
- **`Error`** — `#[non_exhaustive]`: connection, start, protocol, version, refusal
  (`Refused(RequestError)`), `DaemonGone` and file errors in one enum.

## Conventions

- Every value that crosses the socket is checked when it is deserialized
  (`try_from`), not where it is used.
- New fields are added with care for the protocol: an incompatible change bumps
  `PROTOCOL_VERSION`.

## Testing

`tests/proto.rs` round-trips each request and response through `serde_json`, checks that it is one
line, and covers every parser's errors. `tests/paths.rs` covers `Paths`. `tests/client.rs`
runs the client against a fake daemon in a tokio task (handshake, refusals, closed
connections, what `submit` sends, provenance against a throwaway git repository). The
client against the real daemon is tested in `crates/vai/tests/client.rs`, which has the
binary that starts it.
