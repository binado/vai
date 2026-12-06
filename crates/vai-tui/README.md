# vai-tui

The library behind `vai tui`: a terminal UI for the [vai](https://github.com/binado/vai) daemon. It lists the queue
(id, command, status) and refreshes it every second. Statuses are colored like a
traffic light: green for succeeded, yellow for queued and running, red for failed.

```text
vai tui
```

| Key        | Action                                            |
| ---------- | ------------------------------------------------- |
| `↓` / `j`  | select the next job                               |
| `↑` / `k`  | select the previous job                           |
| `n`        | type a command and submit it (Enter, Esc cancels) |
| `l`        | open the job's stdout log in `$VISUAL`/`$EDITOR`  |
| `e`        | open the job's stderr log                         |
| `c`        | cancel the job                                    |
| `r`        | resubmit the job (only stale jobs can be)         |
| `q`, `Esc` | quit                                              |

The daemon is started if none runs, as for any `vai` command; set `XDG_STATE_HOME` to
choose the state directory. Logs are opened from the state directory, so the TUI works
where the daemon's files are.
