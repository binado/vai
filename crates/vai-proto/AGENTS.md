# vai-proto

The vocabulary shared by the daemon and every client (CLI, `vai mcp`, a later TUI):
ids, states, targets, thread settings, the handshake and the requests. Depends only
on `serde` and `thiserror`: no tokio, no I/O, no CLI crates. `#![forbid(unsafe_code)]`.

## API

- **`Argv`** — a non-empty `Vec<String>`; (de)serializes as a JSON array and
  rejects `[]`.
- **`JobId`** — non-zero `u64` newtype; `FromStr` accepts ASCII digits only (no `+`), and neither it nor
  deserializing accepts 0. `next()` is `None` past `u64::MAX`.
- **`JobState`** — the nine states of `DESIGN.md`'s diagram, `snake_case` in JSON;
  `is_final()` and `holds_reservation()`.
- **`Target`** — `Job(JobId)`, `SweepJob(SweepJob)` or `Sweep(SweepName)`, written
  `<id>`, `<sweep>.<index>`, `<sweep>`; serialized as that string.
- **`SweepName`** — ASCII letters, digits, `-`, `_`, not only digits: it is a file
  name (`sweeps/<name>.json`) and never parses as a job id.
- **`Threads`** — `Auto` (default), `Count(NonZeroU32)`, `Off`; written `auto|N|off`.
- **`Handshake`**, **`PROTOCOL_VERSION`** — `check(client_version)` compares only the
  protocol, never the releases; `VersionMismatch` says to run `vai daemon restart`.
- **`Request`** — internally tagged on `"type"`: `Submit`, `SubmitSweep` (a name, `max_running`, one `Argv` per job and the settings they share; never empty, checked when read; `submits()` gives one `Submit` each), `Status`, `Wait`,
  `Cancel`, `Resubmit`, `Show`, `Logs` (`LogStream`, `LogRange::Tail|Offset`), `Clean` and
  `Shutdown`, each a struct with private fields, a constructor, `with_*` builders and
  accessors. `Wait`'s timeout travels as `timeout_ms`.
- **`Response`** — internally tagged on `"type"`, struct variants. `SweepSubmitted` answers `SubmitSweep` with the ids in index order. `Error` carries a
  `RequestError` (`#[non_exhaustive]`, tagged on `"kind"`), whose messages the CLI
  prints as they are.
- **`JobRecord`** — the `meta.json` schema and what `show`, `ps` and `wait` return:
  one type on disk and on the wire. A job in a sweep has `sweep` and `index` (from 0),
  both or neither; the fields are optional and skipped when absent, so
  `PROTOCOL_VERSION` is unchanged (as it is for `SubmitSweep`, a new request an older daemon refuses as a bad request). Times are Unix milliseconds. Its state moves only
  through transition methods (`mark_running`, `record_spawn`, `end`, …), and one read
  from disk or the socket is refused when its fields contradict its state. `Process`
  holds a pid that names one group (1 to `i32::MAX`, checked when read) and an opaque,
  optional start time; `Exit` is
  `{"code": N}` or `{"signal": N}`. `Rusage` (peak RSS in bytes, user and system CPU
  microseconds) is set with `end_with_usage`, only for a spawned job that ended
  succeeded, failed or cancelled. It never holds the submitted environment, only
  `env_set`, the variables vai set, recorded by `record_spawn` (empty before the spawn).
- **`SweepRecord`** — `sweeps/<name>.json`: name, `max_running` and the job ids in index order (never empty, checked when read). It holds no environment.
- **`Provenance`**, **`EnvEntry`**, **`GitRecord`** — what the client captures at
  submit time, carried by `Submit` and `Resubmit` (optional) and kept in
  `JobRecord::provenance`. `EnvEntry` is `Value` or `Sha256` (64 lowercase hex digits,
  checked); `GitRecord` is the commit, a dirty flag and an optional, possibly
  truncated diff (only when dirty). `JobRecord::checkout_changed_before_start` (optional, so `PROTOCOL_VERSION` is unchanged) is set once by `record_checkout_check` on a running, unspawned job that has a checkout at submission; reading a record refuses it on any other job. `JobRecord::requeue` takes the resubmission's
  provenance, replaces the checkout at submission with its own and records the names added, removed or hash-changed (`resubmit_changed`; a full/hashed mismatch is skipped). The
  proto crate hashes nothing: the client does.
- **`ParseError`** — every `FromStr` and `Argv` error.

## Conventions

- Every value that crosses the socket is checked when it is deserialized
  (`try_from`), not where it is used.
- New fields are added with care for the protocol: an incompatible change bumps
  `PROTOCOL_VERSION`.

## Testing

`tests/proto.rs` round-trips each request through `serde_json`, checks that it is one
line, and covers every parser's errors.
