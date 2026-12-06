# Agent guidelines

vai is a command runner. It reads JSON Lines, one argv array of strings per line,
from standard input or a file, and runs each line as a command, up to N at once
(`-j`), with each command's output grouped until it finishes. Commands are spawned
directly, never through a shell. It works with any producer of argv arrays (`axes
--json`, `jq -c`, …); do not add behavior specific to one tool. Template expansion
lives in a separate project, [axes](https://github.com/binado/axes), and must not
come back here. `README.md` is the user-facing specification.

Four crates under `crates/`, each with its own `AGENTS.md`:

```text
vai (bin) ──▶ vai-exec    Vec<Command> + Options + Observer ─▶ Report   (`vai run`)
    │
    ├──────▶ vai-daemon  State + schedule() + Store + serve() over a Unix socket (tokio)
    │            │
    └──────▶ vai-proto ◀─┘ ids, states, targets, records, handshake, requests, responses (serde)
```

`DESIGN.md` (local, not tracked) describes the per-user daemon that runs jobs
under a shared CPU budget. Milestone M0 is built: `vai run`, and `submit`, `ps`,
`show`, `logs`, `wait`, `cancel`, `resubmit` and `daemon`, with crash recovery, and `vai mcp`.
Arrays (`submit --array`) are built too; provenance and GPUs are not.
The binary, through `vai-daemon`, is Unix only.

The binary parses the input into `Vec<Command>` and presents the run. `vai-exec` is
free of the input format, clap, indicatif and console. `vai-proto` is free of tokio,
I/O and the CLI crates, so every client can use it. Check with
`cargo tree -p vai-exec` and `cargo tree -p vai-proto`. All share `version.workspace`
and release together.

## Conventions

- Commit messages use conventional commits.
- Code comments should not enforce invariants. Those should be enforced by the code design.
- Keep the fields of public types private, except requests and responses, which are plain data with public fields (never `#[non_exhaustive]`); public error types are `#[non_exhaustive]`.
- Execution never goes through a shell. Commands are shown (logs, failure lines,
  progress) as shell syntax, quoted with the `shlex::try_*` API only (the plain
  quoting APIs are deprecated for security).
- The input contract (JSON Lines of argv arrays, blank lines skipped, every line
  checked before anything runs) is shared with axes; change it only together.
- Do not re-read raw CLI flags in `main.rs`; resolve them in `RunArgs::input` and `RunArgs::mode`.

## Commands

```sh
mise run ci # format-check + lint + test + build + doc

cargo build --workspace
cargo test --workspace
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings

# single test / single file
cargo test -p vai --test cli reads_commands_from_standard_input
cargo test -p vai-exec --test run
cargo test -p vai-daemon --test schedule
cargo test -p vai-daemon --test server
cargo test -p vai --test daemon   # includes the M0 acceptance test

# run the CLI without installing
printf '%s\n' '["echo","a"]' '["echo","b"]' | cargo run -p vai -- run -j2
```

## Testing

Tests are integration tests under each crate's `tests/`, not `#[cfg(test)]` modules
in `src/`. They go through public APIs and assert error paths. Per-crate details are
in each crate's `AGENTS.md`.

## Documentation

`README.md` is the user-facing input format and CLI specification;
`crates/vai-exec/README.md` is checked as a doctest. Any input-format, argv-boundary,
or execution behavior change requires a matching README update.
