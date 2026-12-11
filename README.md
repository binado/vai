# vai

[Read the vai Guide](https://binado.github.io/vai/).

<!-- ANCHOR: guide -->
`vai run` runs commands read as JSON Lines, one argv array per line, and waits for them, with each command's output grouped like GNU `parallel`.

It does so through vai's per-user daemon, which queues jobs under a shared CPU budget, so several terminals or agent sessions can add work without oversubscribing the machine. See [The daemon](#the-daemon).

vai used to expand command templates over TOML and JSON files as well. That expander now lives in its own project, [axes](https://github.com/binado/axes), and writes the format vai reads.

## Installation

```sh
cargo install vai
```

## Usage

```text
vai run [INPUT] [--cpus N] [--threads auto|N|off] [--label L] [--session ID]
```

Run `vai run --help` for the options. A bare `vai` prints the list of subcommands and exits 2. Generate the commands with `axes`; the daemon runs as many at once as its CPU budget allows:

```console
$ axes params.toml --json -- cargo build --target '%{file:target/*}' | vai run
```

Any program that writes argv arrays works, for example `jq -c`:

```console
$ jq -c '.targets[] | ["cargo", "build", "--target", .]' targets.json | vai run
$ printf '%s\n' '["echo","a b"]' '["echo","c"]' | vai run
a b
c
```

## Input

vai reads its commands from the file `INPUT`, or from standard input when `INPUT` is absent or `-`. It reads all of it, and checks every line, before running anything.

- The input is [JSON Lines](https://jsonlines.org/): lines are separated by `\n`, and whitespace around a line's array, such as a `\r` before the `\n`, is ignored.
- Each line is one JSON array of strings. The first string is the program, and each other string is one argument, passed to the program as is: it is never split, globbed or expanded, and nothing runs through a shell. JSON escapes such as `\n` and `é` are decoded, so an argument can hold any character but NUL.
- A blank line, empty or holding only whitespace, is skipped. It still counts when lines are numbered.
- Empty input, or only blank lines, runs nothing, does not start the daemon and exits 0.
- These are errors, reported with the 1-based line number; vai then exits 1 and runs nothing, even from earlier lines:
  - `[]`: the line has no program;
  - a line that is not a JSON array, holds an element that is not a string, or is malformed or truncated JSON; the error also gives the column where parsing failed;
  - an argument holding a NUL byte (`\u0000`), which no program can receive.
- An input file that cannot be read is an error too.

## Running

`vai run` is `vai add --array NAME` followed by `vai wait NAME` and the output of each job, under an array name of its own (`run-<pid>-<time>`). It starts the daemon if it is not running, so the commands share its CPU budget with every other job.

- The options are those of `vai add`: `--cpus N` (default 1) is what each command reserves, and the daemon runs as many commands at once as the budget allows, in input order; `--threads`, `--label` and `--session` are as there. There is no `-j`: raise the budget with `vai daemon --cpus N`.
- Each command's output is written when every command has finished, in input order, so the output of different commands never mixes: its stdout to stdout, then its stderr to stderr. A command whose output does not end in a newline gets one. Nothing is shown while the commands run; `vai logs` and `vai ps` show them from another terminal.
- Every command runs, even after a failure. Then vai prints one `✗ <command> (exit status: N)` line per failed command to stderr (`signal: N` when it was killed, `failed` when it could not start, `cancelled` when it was cancelled), and exits with the status of the first failure in input order. A command killed by a signal counts as `128 + signal`; one that could not start counts as 1.
- Ctrl-C, SIGTERM or SIGHUP cancels the array, as `vai cancel` does: running commands get SIGTERM, then SIGKILL after the daemon's grace period. vai then writes the output the commands produced and exits with status 130. A second signal exits at once, leaving the daemon to finish cancelling.
- The jobs stay in the daemon like any other: `vai ps --all` lists them and `vai clean` removes them. If the daemon stops while vai waits, vai starts it again and keeps waiting.
- The commands' standard input is closed, since the daemon runs jobs with it at `/dev/null`.
- Errors, warnings, failure lines, and `--help` are colored when the stream is a terminal. Set `NO_COLOR` (or `CLICOLOR=0`) to turn the colors off; output that is piped or redirected is never colored.

## The daemon

```text
vai add [-O|--oversubscribe] [--cpus N] [--threads auto|N|off] [--label L] [--session ID] [--json] -- ARGV…
vai add --array NAME [--cpus N] … < jobs.jsonl
vai ps [TARGET] [--all | --session ID] [--json]
vai show TARGET
vai logs TARGET [--tail N] [--follow] [--stderr]
vai wait TARGET… [--timeout DURATION] [--json]
vai cancel TARGET…
vai requeue TARGET… | --stale
vai clean [--older-than DURATION] [TARGET…]
vai daemon [--cpus N] [--exit-when-idle DURATION] [start | stop [--force] | restart | status]
```

`vai add` and `vai requeue` were called `vai submit` and `vai resubmit` before; the old names still work as hidden aliases for one release.

`vai add` queues one job with a per-user daemon. Jobs added to the same daemon share a budget of requested CPUs: a job starts once its `--cpus` (default 1) fit in what running jobs leave free. Queued jobs start in queue order, except that a later, smaller job starts while an earlier, larger one waits (FIFO with backfill). A job that needs more CPUs than the whole budget is refused. The budget is the number of physical cores, or `vai daemon --cpus N`, or `$VAI_CPUS`. It is a coordination, not a limit: vai does not stop a job from using more cores, and processes outside the daemon are not counted.

Use `vai add -O -- cargo fmt` (or `--oversubscribe`) to start a single job even when the budget is full. Its requested CPUs still count toward the budget, so ordinary jobs wait until enough CPUs are free. The job uses the usual logs, status and cancellation. Arrays use the shared budget.

- A job runs `ARGV` directly, never through a shell, in the caller's current directory and with the caller's environment, both captured at submission. Environment variables that are not UTF-8 are left out, with a warning. Its standard input is `/dev/null`, and it leads its own process group.
- On top of the captured environment, every job gets `VAI_JOB_ID` (its id) and `CUDA_VISIBLE_DEVICES` (empty: there are no GPUs yet). `--threads` chooses the thread variables `OMP_NUM_THREADS`, `OPENBLAS_NUM_THREADS`, `MKL_NUM_THREADS`, `JULIA_NUM_THREADS` and `RAYON_NUM_THREADS`: `auto` (default) sets them to `--cpus`, `N` sets them to `N` whatever `--cpus`, and `off` sets none, leaving the captured environment as is. The variables vai sets override captured values, and are recorded as `env_set` in the job's record once it starts.
- Each job has a directory under the state directory, `$XDG_STATE_HOME/vai` or `~/.local/state/vai`: `jobs/<id>/meta.json` is its record (the same JSON `vai show` prints), and `stdout.log` and `stderr.log` receive its output directly. The environment is never written to disk in full (see Provenance). Nothing is deleted automatically; `vai clean` deletes directories on request. A job that was spawned by the daemon and ended as `succeeded`, `failed` or `cancelled` also has a `rusage` field in its record, so `vai show` and `ps --json` print it: `max_rss_bytes` (peak resident set size, including the descendants the command waited for) and `user_us` and `system_us` (CPU time in microseconds), from `wait4`. A job that could not start, was cancelled before it started, or was `lost` has none.
- Ids are integers counting from 1, never reused. A `TARGET` is a job id (`12`), a job of an array (`grid.3`) or a whole array (`grid`); an array is a named group of jobs, see below.
- Any of these subcommands starts the daemon in the background when none is running, with its messages in `daemon.log`. `vai daemon` runs it in the foreground instead; `start`, `stop`, `restart` and `status` control the background one. `stop` is refused while jobs run, unless `--force`, which cancels them first. `--exit-when-idle DURATION` (or `$VAI_DAEMON_EXIT_WHEN_IDLE`, such as `500ms`, `90s` or `10m`) makes the daemon exit once no job is queued, running or orphaned and no client is connected for that long, for throwaway state directories such as test runs; finished records stay on disk. A client that connects as it exits starts a new daemon. By default the daemon runs until stopped. A daemon of another protocol version is refused with a hint to run `vai daemon restart`, which always stops the daemon with SIGTERM (its jobs keep running and are recovered) and starts a new one.
- `--session` defaults to `$VAI_SESSION`. Sessions are labels, not access control. `vai ps` lists the caller's session, or every job without a session or with `--all`.

Provenance: the client records where each job came from in its `meta.json`, under `provenance`, and `vai show` prints it.

- `env` has the variables of the environment of `vai add` that are on the allowlist, stored in full: `PATH`, `VIRTUAL_ENV`, the thread variables (`OMP_NUM_THREADS`, `OPENBLAS_NUM_THREADS`, `MKL_NUM_THREADS`, `JULIA_NUM_THREADS`, `RAYON_NUM_THREADS`), and anything starting with `CUDA_`, `CONDA_`, `JULIA_`, `PYTHON`, `LD_` or `DYLD_`. No other variable is stored, neither its value nor its name, so secrets stay off disk. Set `VAI_ENV_ALLOW` to a comma-separated list of further names to store. The job itself always receives the full environment.
- `checkout_at_submission` is present when the current directory is inside a git repository with a commit: `commit` (`git rev-parse HEAD`), `dirty` (tracked files differ from `HEAD`; untracked files do not count), and, when dirty, `diff` (`git diff HEAD`), cut at 1 MiB with `truncated: true`. It is what the tree looked like when the job was queued, not proof of what ran. Untracked and ignored files, such as input data, are not covered. Without a repository, a commit or `git` on `PATH` there is no such field, and no error.
- `vai requeue` keeps the record of the submission.

Job states: `queued`, `running`, then `succeeded` (exit 0), `failed` (another exit status, a signal, or the program could not start) or `cancelled`. `vai cancel` cancels a queued job at once; a running job's process group gets SIGTERM, then SIGKILL after 5 seconds, and its CPUs are released once it exits.

If the daemon dies (or the machine reboots) and starts again:

- A job whose process group is still alive is `orphaned`. It keeps its CPUs, and its logs keep growing, until its whole process group is gone; it is then `lost`, with no exit status.
- A job that was queued is `stale`, because its environment was only in memory. Nothing runs it again by itself. `vai ps` lists stale jobs first, and `vai requeue` queues them again under the same ids with the caller's current environment.

`vai clean` deletes the directories of finished jobs (`succeeded`, `failed`, `cancelled` or `lost`) and forgets them: `vai show` then says the job is unknown. Without targets it cleans every finished job; `--older-than 30d` keeps those that ended more recently. Naming a job that is not finished (queued, running, orphaned or stale) is refused and cleans nothing. Ids are not reused afterwards.

Output:

- `vai add` prints the id, or `{"id": N}` with `--json`.
- `vai ps` prints a table of id, state, CPUs, array target, label and the command as shell syntax; `--json` prints a JSON array of records.
- `vai logs` prints the job's standard output (`--stderr`: its standard error), or only its last `N` lines. `--follow` keeps printing what is written until the job ends.
- `vai wait` returns when every job is final or stale, or when `--timeout` runs out, and prints one `<id> <state>` line per job, or `{"jobs": [records], "timed_out": bool}` with `--json`. If the daemon dies meanwhile, it restarts it and keeps waiting. It exits 0 when every job succeeded, 1 otherwise.
- `vai cancel`, `vai requeue` and `vai clean` print the ids they changed, one per line.
- `vai daemon status` prints `running …` and exits 0, or `not running` and exits 1.

Errors, such as an unknown id or a job larger than the budget, exit 1; usage errors exit 2. `DURATION` is a number of seconds, optionally followed by `s`, `m`, `h` or `d`.

### Arrays

`vai add --array NAME < jobs.jsonl` queues many jobs at once under one name, the local equivalent of a job array. Standard input is the same JSON Lines as `vai run`: one argv array per line, blank lines skipped, every line checked before anything is queued, so a bad line anywhere (named in the error) adds nothing. Empty input is refused, since an array needs a job. Each line is a job of its own, with its own argv; `--cpus`, `--threads`, `--label` and `--session` apply to all of them, and the environment and directory are captured once.

- Job `i` (counting from 0, in input order) is the target `NAME.i`; `NAME` is the whole array. `ps`, `wait`, `cancel`, `pause`, `resume`, `requeue`, `show` and `logs` accept them like job ids (`show` and `logs` need one job). `NAME` uses letters, digits, `-` and `_`, and is not only digits.
- An array name is taken while any of its jobs exists, even when every job has ended; a duplicate is refused. `vai clean` removing the last job frees the name. An array has no file of its own: after a restart it is rebuilt from the `array` and `index` of its jobs' records.
- Array jobs also get `VAI_ARRAY` (the name) and `VAI_ARRAY_INDEX` (the index), and their records have `array` and `index`. `vai ps` shows the target (`grid.3`) in the `ARRAY` column.
- `vai add --array` prints the ids one per line, in index order, or `{"array": NAME, "ids": [...]}` with `--json`.
- After a daemon restart the queued jobs of an array are `stale` like any queued job; `vai requeue NAME` queues them again when every job of the array is stale (otherwise name the stale jobs, such as `NAME.1`).

Not implemented yet: GPUs. The daemon runs on Unix only.

## Terminal UI

`vai tui` shows the queue (id, command, status) and refreshes it every second; statuses are green (succeeded), red (failed, lost) or yellow (queued, running). Keys: `↑`/`↓` or `j`/`k` select, `n` opens a prompt for a new command (split like a shell would, never run through one; Enter adds it from the directory `vai tui` was started in, Esc cancels), `l` opens the job's stdout log in `$VISUAL` or `$EDITOR` (`vi` by default), `e` its stderr log, `c` cancels it, `r` requeues it (stale jobs only), `q` or `Esc` quits.

## MCP

`vai mcp` serves the daemon to an agent over the Model Context Protocol on standard input and output, so a client such as an editor or an agent can run it as a server:

```json
{ "mcpServers": { "vai": { "command": "vai", "args": ["mcp"] } } }
```

Each `vai mcp` process creates its own session id and tags every job it adds with it; `status` lists only that session's jobs unless `all` is set. The tools are:

- `add`: `argv`, and optionally `cwd` (default: the server's), `cpus`, `threads` (`auto|N|off`) and `label`. Returns `{"id": N}`. The environment is the server's, as with `vai add`.
- `status`: optionally `target` and `all`. Returns compact jobs: `id`, `state`, `command`, and `label` and `exit` when there are any.
- `show`: the full record of one job.
- `logs`: the last `tail` lines (default 50) of a job's output, or everything from byte `offset`; `stderr` reads standard error. Returns `{"text", "next_offset"}`.
- `wait`: `targets` and a required `timeout_secs`, capped at 300. Returns `{"jobs", "timed_out"}`; jobs still running stay `running`. If the daemon dies meanwhile, it is restarted and the wait goes on.
- `cancel`: `targets`.

Malformed arguments are rejected as errors, and the daemon's refusals (an unknown id, a job too large) are tool results with `isError` set.

## Caveats

- Commands, as shown in logs and failure lines, contain every argument. Keep secrets out of them.
- vai waits for the end of its input before running anything, so it does not start commands while a producer is still writing.

<!-- ANCHOR_END: guide -->

## Build the documentation

Run `mise run book` to build the guide into `target/book`, or
`mise run serve` to preview it locally. Run `mise run doc` to build the
Rust API reference.

GitHub Pages publishes the guide from `main`. In the repository settings
under **Pages → Build and deployment**, set **Source** to **GitHub Actions**.

## License

Licensed under the MIT License. See [LICENSE](LICENSE) for details.
