use std::io;
use std::process::Command;
use std::time::{Duration, Instant};

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event};
use vai_api::{Client, JobId, LogStream, Status, SubmitOptions, Target};

use crate::{Action, App, render};

const REFRESH: Duration = Duration::from_secs(1);
const POLL: Duration = Duration::from_millis(100);

/// Runs the TUI until the user quits, restoring the terminal on the way out.
pub async fn run(client: Client) -> io::Result<()> {
    let mut terminal = ratatui::init();
    let result = event_loop(&mut terminal, &client).await;
    ratatui::restore();
    result
}

async fn event_loop(terminal: &mut DefaultTerminal, client: &Client) -> io::Result<()> {
    let mut app = App::new();
    refresh(&mut app, client).await;
    let mut last = Instant::now();
    loop {
        terminal.draw(|frame| render(frame, &app))?;
        if event::poll(POLL)?
            && let Event::Key(key) = event::read()?
            && let Some(action) = app.handle_key(key)
        {
            match action {
                Action::Quit => return Ok(()),
                Action::Logs(id, stream) => {
                    ratatui::restore();
                    let result = open_log(client, id, stream);
                    *terminal = ratatui::init();
                    if let Err(error) = result {
                        app.set_status(error.to_string());
                    }
                }
                Action::Cancel(id) => {
                    let result = client.cancel(vec![Target::Job(id)]).await;
                    report(&mut app, result.map(|_| format!("cancelled {id}")));
                }
                Action::Submit(argv) => {
                    let result = client.submit(argv, SubmitOptions::new()).await;
                    report(&mut app, result.map(|id| format!("submitted {id}")));
                }
                Action::Resubmit(id) => {
                    let result = client.resubmit(vec![Target::Job(id)]).await;
                    report(&mut app, result.map(|_| format!("resubmitted {id}")));
                }
            }
            // Backdate the refresh so the next iteration reloads at once.
            #[allow(clippy::unchecked_time_subtraction)]
            {
                last = Instant::now() - REFRESH;
            }
        }
        if last.elapsed() >= REFRESH {
            refresh(&mut app, client).await;
            last = Instant::now();
        }
    }
}

fn report<E: std::fmt::Display>(app: &mut App, result: Result<String, E>) {
    app.set_status(result.unwrap_or_else(|error| error.to_string()));
}

async fn refresh(app: &mut App, client: &Client) {
    match client.ps(Status::default()).await {
        Ok(jobs) => app.set_jobs(jobs),
        Err(error) => app.set_status(error.to_string()),
    }
}

/// Runs `$VISUAL`, `$EDITOR` or `vi` on the job's log file, without a shell.
fn open_log(client: &Client, id: JobId, stream: LogStream) -> io::Result<()> {
    let paths = client.paths();
    let file = match stream {
        LogStream::Stdout => paths.stdout(id),
        LogStream::Stderr => paths.stderr(id),
    };
    let editor = ["VISUAL", "EDITOR"]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()))
        .unwrap_or_else(|| "vi".to_owned());
    let mut words = shlex::split(&editor)
        .filter(|words| !words.is_empty())
        .ok_or_else(|| io::Error::other(format!("cannot parse the editor {editor:?}")))?;
    let program = words.remove(0);
    let status = Command::new(&program).args(words).arg(&file).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("{program} failed: {status}")))
    }
}
