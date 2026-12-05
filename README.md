# vai

`vai run` runs commands read as JSON Lines, one argv array per line, up to N at once, with each command's output grouped like GNU `parallel`.

vai also runs a per-user daemon that queues jobs under a shared CPU budget, so several terminals or agent sessions can submit work without oversubscribing the machine. See [The daemon](#the-daemon).

vai used to expand command templates over TOML and JSON files as well. That expander now lives in its own project, [axes](https://github.com/binado/axes), and writes the format vai reads.

## Installation

```sh
cargo install vai
```

## Usage

```text
vai run [INPUT] [-j N] [--keep-going] [--progress] [--log-dir DIR]
```

Run `vai run --help` for the options. A bare `vai` prints the list of subcommands and exits 2. Generate the commands with `axes` and run four at a time:

```console
$ axes params.toml --json -- cargo build --target '%{file:target/*}' | vai run -j4
```

Any program that writes argv arrays works, for example `jq -c`:

```console
$ jq -c '.targets[] | ["cargo", "build", "--target", .]' targets.json | vai run -j4
$ printf '%s\n' '["echo","a b"]' '["echo","c"]' | vai run
a b
c
```

## Input

vai reads its commands from the file `INPUT`, or from standard input when `INPUT` is absent or `-`. It reads all of it, and checks every line, before running anything.

- The input is [JSON Lines](https://jsonlines.org/): lines are separated by `\n`, and whitespace around a line's array, such as a `\r` before the `\n`, is ignored.
- Each line is one JSON array of strings. The first string is the program, and each other string is one argument, passed to the program as is: it is never split, globbed or expanded, and nothing runs through a shell. JSON escapes such as `\n` and `é` are decoded, so an argument can hold any character but NUL.
- A blank line, empty or holding only whitespace, is skipped. It still counts when lines are numbered.
- Empty input, or only blank lines, runs nothing and exits 0.
- These are errors, reported with the 1-based line number; vai then exits 1 and runs nothing, even from earlier lines:
  - `[]`: the line has no program;
  - a line that is not a JSON array, holds an element that is not a string, or is malformed or truncated JSON; the error also gives the column where parsing failed;
  - an argument holding a NUL byte (`\u0000`), which no program can receive.
- An input file that cannot be read is an error too.

Since vai's own standard input carries the command list, the commands' standard input is closed.

## Running

- `--jobs N` (`-j N`) runs up to N commands at once. The default is 1: one at a time, in input order. The output has the same form for every N.
- Like GNU `parallel`, vai groups output: each command's output is held in unnamed temporary files until it finishes, then written unprefixed, its stdout to stdout and then its stderr to stderr, so the output of different commands never mixes. If a temporary file cannot be created or written, vai warns once and writes that output as it arrives instead, after what was already held, so nothing is lost but commands may mix. Commands appear in the order they finish, which for `-j 1` is the order they run, and nothing is shown for a command while it runs; use `--progress` to watch progress. A command whose output does not end in a newline gets one. A line longer than 64 KiB is shown in pieces, one line each.
- A command's output ends when its stdout and stderr close, so a background process that inherits them keeps the command's slot busy, and its output held, until it exits; redirect its output (`server >/dev/null 2>&1 &`) to avoid that.
- Nothing is written to disk unless you pass `--log-dir DIR` or set `$VAI_LOG_DIR` (the flag wins): then each command's raw output also goes to its own file under `<DIR>/<UTC time>/`, numbered in input order and starting with `$ ` and the command as shell syntax, and vai prints `logs: <DIR>/<UTC time>/` on stderr. Empty input creates no directory.
- After a failure, counted from the moment the failed command exits, no new command starts and running ones finish; vai then prints one `✗ <command> (<status>)` line per failed command to stderr and exits with the status of the first failure, meaning the first to finish. A command killed by a signal counts as `128 + signal`; a program that cannot be started is a failure with status 1.
- `--keep-going` runs every command even after a failure, then exits with the status of the first failure.
- `--progress` (`-p`) replaces the commands' output with a spinner per running command, which becomes ✓ or ✗ with its elapsed time; without a terminal one plain line is printed per finished command. Output is not shown: it goes to the logs when `--log-dir` or `$VAI_LOG_DIR` is set, and vai then repeats the last lines of each failed log. Without a log directory the output is discarded, vai warns about it on stderr before starting, and after a failure it suggests rerunning with `--log-dir`.
- On unix each command runs in its own process group. Ctrl-C, SIGTERM or SIGHUP stops new commands, sends SIGTERM to every running command's process group (so grandchildren are reached too), waits up to 5 seconds, then sends SIGKILL to what is left, and vai exits with status 130; the output the commands produced is written as each one ends. A second signal sends SIGKILL at once and exits after writing the held output, or after one second if that takes longer; a third exits at once. A command in its own process group that opens `/dev/tty` is stopped by SIGTTIN; vai already closes standard input and pipes the output, so this is rare.
- Errors, warnings, failure lines, and `--help` are colored when the stream is a terminal. Set `NO_COLOR` (or `CLICOLOR=0`) to turn the colors off; output that is piped or redirected is never colored.

## The daemon

```text
vai submit [--cpus N] [--threads auto|N|off] [--label L] [--session ID] [--json] -- ARGV…
vai submit --sweep NAME [--max-running N] [--cpus N] … < jobs.jsonl
vai ps [TARGET] [--all | --session ID] [--json]
vai show TARGET
vai logs TARGET [--tail N] [--follow] [--stderr]
vai wait TARGET… [--timeout DURATION] [--json]
vai cancel TARGET…
vai pause TARGET…
vai resume TARGET…
vai resubmit TARGET… | --stale
vai clean [--older-than DURATION] [TARGET…]
vai daemon [--cpus N] [start | stop [--force] | restart | status]
```

`vai submit` queues one job with a per-user daemon. Jobs submitted to the same daemon share a budget of requested CPUs: a job starts once its `--cpus` (default 1) fit in what running jobs leave free. Queued jobs start in submit order, except that a later, smaller job starts while an earlier, larger one waits (FIFO with backfill). A job that needs more CPUs than the whole budget is refused. The budget is the number of physical cores, or `vai daemon --cpus N`, or `$VAI_CPUS`. It is a coordination, not a limit: vai does not stop a job from using more cores, and processes outside the daemon are not counted.

- A job runs `ARGV` directly, never through a shell, in the caller's current directory and with the caller's environment, both captured at submission. Environment variables that are not UTF-8 are left out, with a warning. Its standard input is `/dev/null`, and it leads its own process group.
- On top of the captured environment, every job gets `VAI_JOB_ID` (its id) and `CUDA_VISIBLE_DEVICES` (empty: there are no GPUs yet). `--threads` chooses the thread variables `OMP_NUM_THREADS`, `OPENBLAS_NUM_THREADS`, `MKL_NUM_THREADS`, `JULIA_NUM_THREADS` and `RAYON_NUM_THREADS`: `auto` (default) sets them to `--cpus`, `N` sets them to `N` whatever `--cpus`, and `off` sets none, leaving the captured environment as is. The variables vai sets override captured values, and are recorded as `env_set` in the job's record once it starts.
- Each job has a directory under the state directory, `$XDG_STATE_HOME/vai` or `~/.local/state/vai`: `jobs/<id>/meta.json` is its record (the same JSON `vai show` prints), and `stdout.log` and `stderr.log` receive its output directly. The environment is never written to disk in full (see Provenance). Nothing is deleted automatically; `vai clean` deletes directories on request. A job that was spawned by the daemon and ended as `succeeded`, `failed` or `cancelled` also has a `rusage` field in its record, so `vai show` and `ps --json` print it: `max_rss_bytes` (peak resident set size, including the descendants the command waited for) and `user_us` and `system_us` (CPU time in microseconds), from `wait4`. A job that could not start, was cancelled before it started, or was `lost` has none.
- Ids are integers counting from 1, never reused. A `TARGET` is a job id (`12`), a job of a sweep (`grid.3`) or a whole sweep (`grid`); a sweep is a named group of jobs, see below.
- Any of these subcommands starts the daemon in the background when none is running, with its messages in `daemon.log`. `vai daemon` runs it in the foreground instead; `start`, `stop`, `restart` and `status` control the background one. `stop` is refused while jobs run, unless `--force`, which cancels them first. A daemon of another protocol version is refused with a hint to run `vai daemon restart`, which always stops the daemon with SIGTERM (its jobs keep running and are recovered) and starts a new one.
- `--session` defaults to `$VAI_SESSION`. Sessions are labels, not access control. `vai ps` lists the caller's session, or every job without a session or with `--all`.

Provenance: the client records where each job came from in its `meta.json`, under `provenance`, and `vai show` prints it.

- `env` has every variable of the submitting environment. Those on the allowlist are stored in full, as `{"value": …}`: `PATH`, `VIRTUAL_ENV`, the thread variables (`OMP_NUM_THREADS`, `OPENBLAS_NUM_THREADS`, `MKL_NUM_THREADS`, `JULIA_NUM_THREADS`, `RAYON_NUM_THREADS`), and anything starting with `CUDA_`, `CONDA_`, `JULIA_`, `PYTHON`, `LD_` or `DYLD_`. Every other variable is stored as `{"sha256": …}`, the hex SHA-256 of its value, so a change is detectable without secrets on disk. Set `VAI_ENV_ALLOW` to a comma-separated list of further names to store in full. The job itself always receives the full environment.
- `checkout_at_submission` is present when the current directory is inside a git repository with a commit: `commit` (`git rev-parse HEAD`), `dirty` (tracked files differ from `HEAD`; untracked files do not count), and, when dirty, `diff` (`git diff HEAD`), cut at 1 MiB with `truncated: true`. It is what the tree looked like when the job was queued, not proof of what ran. Untracked and ignored files, such as input data, are not covered. Without a repository, a commit or `git` on `PATH` there is no such field, and no error.
- `checkout_changed_before_start` is a field of the record itself, next to `provenance`. When a job that has a `checkout_at_submission` is about to start, the daemon reads `HEAD` and the dirty flag again in the job's directory (before the process is spawned) and records `true` if either differs from the submission, `false` if not. It is `true` too when the checkout can no longer be read (the repository is gone). It flags a commit, or an edit to tracked files, made while the job waited; two different edits of an already dirty tree look the same, and untracked and ignored files are not covered. A job without a checkout at submission runs no git at start and has no such field, nor has one that was cancelled before it started.
- `vai resubmit` keeps the record of the submission, replaces `checkout_at_submission` with the one captured in the directory `resubmit` runs in (so the check at start compares against the resubmission; run it from the jobs' repository), and adds `resubmit_changed`: the names of the variables that were added or removed since then, and of the hashed ones whose value changed (a variable that moved on or off the allowlist is not listed for that alone).

Job states: `queued` (or `paused`), `running`, then `succeeded` (exit 0), `failed` (another exit status, a signal, or the program could not start) or `cancelled`. `vai cancel` cancels a queued job at once; a running job's process group gets SIGTERM, then SIGKILL after 5 seconds, and its CPUs are released once it exits.

If the daemon dies (or the machine reboots) and starts again:

- A job whose process group is still alive is `orphaned`. It keeps its CPUs, and its logs keep growing, until its whole process group is gone; it is then `lost`, with no exit status.
- A job that was queued is `stale`, because its environment was only in memory. Nothing runs it again by itself. `vai ps` lists stale jobs first, and `vai resubmit` queues them again under the same ids with the caller's current environment.

`vai clean` deletes the directories of finished jobs (`succeeded`, `failed`, `cancelled` or `lost`) and forgets them: `vai show` then says the job is unknown. Without targets it cleans every finished job; `--older-than 30d` keeps those that ended more recently. Naming a job that is not finished (queued, running, orphaned or stale) is refused and cleans nothing. Ids are not reused afterwards.

Output:

- `vai submit` prints the id, or `{"id": N}` with `--json`.
- `vai ps` prints a table of id, state, CPUs, sweep target, label and the command as shell syntax; `--json` prints a JSON array of records.
- `vai logs` prints the job's standard output (`--stderr`: its standard error), or only its last `N` lines. `--follow` keeps printing what is written until the job ends.
- `vai wait` returns when every job is final or stale, or when `--timeout` runs out, and prints one `<id> <state>` line per job, or `{"jobs": [records], "timed_out": bool}` with `--json`. If the daemon dies meanwhile, it restarts it and keeps waiting. It exits 0 when every job succeeded, 1 otherwise.
- `vai pause` holds queued jobs back from starting, and `vai resume` queues them again at their original place in the submit order (a resumed job starts ahead of jobs submitted after it, when it fits). Only a queued job can be paused and only a paused one resumed; anything else is refused and nothing changes. A paused job holds no CPUs, can be cancelled, and does not end a `vai wait`. A daemon that stops while jobs are paused leaves them `stale`, like queued ones. Running jobs are never paused or signalled.
- `vai cancel`, `vai pause`, `vai resume`, `vai resubmit` and `vai clean` print the ids they changed, one per line.
- `vai daemon status` prints `running …` and exits 0, or `not running` and exits 1.

Errors, such as an unknown id or a job larger than the budget, exit 1; usage errors exit 2. `DURATION` is a number of seconds, optionally followed by `s`, `m`, `h` or `d`.

### Sweeps

`vai submit --sweep NAME [--max-running N] < jobs.jsonl` queues many jobs at once under one name, the local equivalent of a job array. Standard input is the same JSON Lines as `vai run`: one argv array per line, blank lines skipped, every line checked before anything is queued, so a bad line anywhere (named in the error) submits nothing. Empty input is refused, since a sweep needs a job. Each line is a job of its own, with its own argv; `--cpus`, `--threads`, `--label` and `--session` apply to all of them, and the environment and directory are captured once.

- Job `i` (counting from 0, in input order) is the target `NAME.i`; `NAME` is the whole sweep. `ps`, `wait`, `cancel`, `pause`, `resume`, `resubmit`, `show` and `logs` accept them like job ids (`show` and `logs` need one job). `NAME` uses letters, digits, `-` and `_`, and is not only digits.
- `--max-running N` caps how many jobs of the sweep run at once, on top of the shared CPU budget; without it the sweep is uncapped. Jobs of other sweeps and single jobs backfill past a sweep that is at its cap.
- A sweep name is never reused, even when every job has ended; a duplicate is refused. The sweep is stored as `sweeps/<name>.json` (its name, cap and job ids in order), after its jobs' `meta.json`. If the daemon dies between the two, the jobs are still valid but run without the cap.
- Sweep jobs also get `VAI_SWEEP` (the name) and `VAI_SWEEP_INDEX` (the index), and their records have `sweep` and `index`. `vai ps` shows the target (`grid.3`) in the `SWEEP` column.
- `vai submit --sweep` prints the ids one per line, in index order, or `{"sweep": NAME, "ids": [...]}` with `--json`.
- After a daemon restart the queued jobs of a sweep are `stale` like any queued job; `vai resubmit NAME` queues them again when every job of the sweep is stale (otherwise name the stale jobs, such as `NAME.1`), and the cap still holds, orphaned jobs of the sweep included.

Not implemented yet: GPUs. The daemon runs on Unix only.

## MCP

`vai mcp` serves the daemon to an agent over the Model Context Protocol on standard input and output, so a client such as an editor or an agent can run it as a server:

```json
{ "mcpServers": { "vai": { "command": "vai", "args": ["mcp"] } } }
```

Each `vai mcp` process creates its own session id and tags every job it submits with it; `status` lists only that session's jobs unless `all` is set. The tools are:

- `submit`: `argv`, and optionally `cwd` (default: the server's), `cpus`, `threads` (`auto|N|off`) and `label`. Returns `{"id": N}`. The environment is the server's, as with `vai submit`.
- `status`: optionally `target` and `all`. Returns compact jobs: `id`, `state`, `command`, and `label` and `exit` when there are any.
- `show`: the full record of one job.
- `logs`: the last `tail` lines (default 50) of a job's output, or everything from byte `offset`; `stderr` reads standard error. Returns `{"text", "next_offset"}`.
- `wait`: `targets` and a required `timeout_secs`, capped at 300. Returns `{"jobs", "timed_out"}`; jobs still running stay `running`. If the daemon dies meanwhile, it is restarted and the wait goes on.
- `cancel`: `targets`.

Malformed arguments are rejected as errors, and the daemon's refusals (an unknown id, a job too large) are tool results with `isError` set.

## Caveats

- Commands, as shown in logs and failure lines, contain every argument. Keep secrets out of them.
- vai waits for the end of its input before running anything, so it does not start commands while a producer is still writing.

## Library

The runner is published separately as [`vai-exec`](crates/vai-exec). This crate is the command line around it.

## License

Licensed under the MIT License. See [LICENSE](LICENSE) for details.
