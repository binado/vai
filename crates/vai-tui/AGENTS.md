# vai-tui

A ratatui terminal UI over `vai_api::Client`; a library, run by `vai tui` (the `vai` crate
calls `run` with its own client, so the daemon is started with that binary). No behavior of its own beyond display and key handling.

## Modules

- **`app`** — `App` (jobs, selection, status line) and `Action`. `handle_key` is pure:
  it moves the selection or returns the `Action` to perform. `n` opens a one-line
  prompt (`input`) that takes over the keys; Enter splits the line with `shlex` into
  `Action::Submit` (a parse error goes to the status line), Esc closes it. `set_jobs` keeps the
  selection on the same job id across refreshes.
- **`ui`** — `render(frame, &App)`: the queue table (id, command, status; semaphore
  colors in `status_color`), the status line and the keymap bar.
- **`runner`** — `run(client)`: the terminal and event loop. Refreshes with
  `Client::ps` every second, performs `Action`s through the client, and opens logs
  by suspending the terminal and running `$VISUAL`, `$EDITOR` or `vi` on the job's
  log file (split with `shlex`, never through a shell).

## Testing

`tests/app.rs` covers key handling and selection; `tests/ui.rs` renders into
ratatui's `TestBackend` and asserts on the buffer (text and colors). The event loop
and the editor are not tested.
