# vai-daemon

The daemon, built bottom-up from `DESIGN.md`: the state and the scheduling policy
(pure, tested with plain `#[test]`s), the store, process handling, and the tokio
server. Unix only. `#![forbid(unsafe_code)]`: platform calls go through `nix`,
`rustix` (Linux), `libproc` (macOS) and `wait4` (reaping a job's leader with its rusage;
neither `nix` nor `rustix` exposes `wait4`).

## Modules

- **`state`** — `State`: CPU capacity, ids counting from 1, jobs by id (a
  `JobRecord` plus, in memory only, the environment), and a set of queued ids so a
  scheduling pass never walks finished jobs. Pure: callers pass `now_ms`.
  `submit` refuses a job larger than the whole budget (`StateError::TooLarge`);
  `finish(id, End, exit, now)` releases the reservation of a `Running` or `Orphaned`
  job. `cancel` cancels a job that has not started, or returns
  `Cancellation::Signal` for one that holds CPUs. `restore(capacity, sweeps, records,
  next_id, now, alive)` rebuilds the state after a restart (running → orphaned or
  lost, queued/paused → stale) and returns the ids whose record changed;
  `pause` takes a queued job out of the queued set and `resume` puts it back (the set is ordered by id, so it keeps its submit position); `check_pause`/`check_resume` refuse without changing anything. `check_resubmit` and `resubmit` queue a stale job again, and `withdraw` forgets a job
  that was just submitted and could not be stored. `submit_sweep(name, max_running,
  submits, now)` queues a sweep's jobs together (indexed from 0, all or nothing; a
  name is never reused); `State` keeps per sweep its `max_running`, its jobs by index
  and how many hold a reservation (orphans included), and `resolve` answers sweep
  targets. `restore` takes each sweep's stored `max_running` (a sweep not listed is
  uncapped) and rebuilds the counts. `finished(older_than_ms, now)` lists the final
  jobs (by end time) and `forget` drops final ones, and a sweep left without jobs,
  refusing the whole set when one is not final (`StateError::NotFinal`). Only `restore` can leave the reserved
  CPUs above a shrunk capacity; `start` asserts that scheduling never does.
- **`schedule`** — `schedule(&mut State) -> Vec<Start>`: FIFO with backfill over the
  queued jobs; a job whose sweep is at `max_running` is skipped, not blocking. It decides with a local free-CPU count, then calls the crate-private
  `State::start` for each job it picked.
- **`environment`** — `job_env(&JobRecord)`: the variables vai sets for a job (thread variables per `threads`, `CUDA_VISIBLE_DEVICES`, `VAI_JOB_ID`); pure. The server computes them at spawn, `process::spawn` applies them over the submitted environment, and they are recorded in the job's `env_set` with the process. It also sets `VAI_SWEEP` and `VAI_SWEEP_INDEX` for a sweep job.
- **`git`** — `commit(cwd)` (`rev-parse HEAD`) and `dirty(cwd)` (`status --porcelain --untracked-files=no`; `None` when it fails; both with `GIT_OPTIONAL_LOCKS=0`, `GIT_DIR`/`GIT_WORK_TREE`/`GIT_INDEX_FILE` removed) and `checkout(cwd, cap)`, which adds `diff HEAD` cut at `cap`. Public because the client captures the checkout at submission with it; the daemon compares `commit` and `dirty` at start.
- **`paths`** — `Paths`: `$XDG_STATE_HOME/vai` (absolute only) or
  `~/.local/state/vai`, and the files under it (`vai.sock`, `daemon.lock`,
  `daemon.log`, `next_id`, `jobs/<id>/{meta.json,stdout.log,stderr.log}`,
  `sweeps/<name>.json`). `from_vars` is pure; `from_env` reads the process
  environment.
- **`store`** — `Store`: creates the directories (0700), writes `meta.json`, `sweeps/<name>.json` and
  `next_id` atomically (`.partial`, fsync, rename), `scan`s records and sweeps back (skipping
  and reporting bad ones), `remove`s a job's directory (record first) and `remove_sweep`s a sweep file (`clean` does so, under the lock, for a sweep that lost its last job), and opens the logs for appending.
- **`process`** (private) — spawns a job (a `std` child, reaped by `reap` on a blocking thread with `wait4`) in its own process group with output on its
  log files; reads a process's start time (`/proc/<pid>/stat` on Linux, `libproc` on
  macOS); `alive`, `terminate` (SIGTERM, then SIGKILL after the grace).
- **`watch`** (private) — waits for an orphan: the leader's exit on a blocking
  thread (kqueue on macOS, pidfd + poll on Linux, both with a short timeout so a
  stopping runtime is not held up), then probes the group.
- **`server`** — `serve`/`run` with `Config` (`cpus`, `detached`, and test knobs
  `with_grace`, `with_group_probe`). It takes the `flock` on `daemon.lock` (and
  writes its pid), restores the state, binds the socket, and runs the connection
  loop, the scheduler loop and the signal handler under `try_join!`. `Shared`
  (`State`, `Store`, a `watch::Sender<JobState>` per job, the ids being cancelled)
  sits in a `std::sync::Mutex`, locked once per request or scheduling pass and never
  across an `.await`. A `Notify` wakes the scheduler; each spawned job gets a task
  that waits for its child, each orphan one that waits for its group; a panic in one
  ends its job as failed (`spawn_job_task`). `SubmitSweep` writes `next_id`, every job's record, then the sweep file (jobs first: a crash between leaves jobs naming a sweep with no file, which restore runs uncapped, whereas a sweep file ahead of its jobs would reserve the name for nothing), and withdraws the whole sweep (state and files) if any write fails; `run` restores with the scanned sweeps' caps. A job's record is written as running before its process is spawned, then again with the process; a job with a checkout at submission is checked first: `start_jobs` persists it under the lock and gives it its own task (`start_checked`), which reads git on a blocking thread with the lock released, then records `checkout_changed_before_start` (git failing counts as changed) and spawns; cancelling such a job ends it at once (no process to wait for) and the task leaves it alone, and a stop signal ends the pending ones as cancelled (`cancel_checking`, before the daemon returns) without waiting for git; a failed first write ends the job as failed without spawning it. A cancelled job keeps its CPUs until its whole group is gone, and a
  shutdown stops scheduling before it cancels. SIGTERM and SIGINT stop the daemon
  and leave jobs running; `signal_stop` does the same to a daemon of any protocol.

## Not yet

GPUs. Add each with its tests, following `DESIGN.md`.

## Testing

`tests/schedule.rs` drives `State` and `schedule` directly, `restore` with a fake
`alive`; `tests/paths.rs` calls `Paths::from_vars`, never mutating the process
environment; `tests/store.rs` uses a tempdir. `tests/server.rs` runs `run` in-process
on a tempdir under `/tmp` (short socket paths) with a short grace and group probe,
and talks to it over the socket; its restart test writes the records a dead daemon
would have left.
