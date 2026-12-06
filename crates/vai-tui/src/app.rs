use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use vai_api::{Argv, JobId, JobRecord, LogStream};

/// What a key asks the event loop to do.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Action {
    Quit,
    /// Open this stream of the job's log.
    Logs(JobId, LogStream),
    Cancel(JobId),
    Resubmit(JobId),
    /// Submit a new command.
    Submit(Argv),
}

/// The jobs on screen, the selected one and the last message.
#[derive(Clone, Debug, Default)]
pub struct App {
    jobs: Vec<JobRecord>,
    selected: usize,
    status: Option<String>,
    /// The command being typed, while the prompt is open.
    input: Option<String>,
}

impl App {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn jobs(&self) -> &[JobRecord] {
        &self.jobs
    }

    pub fn selected(&self) -> Option<&JobRecord> {
        self.jobs.get(self.selected)
    }

    /// The index of the selected job, if there is one.
    pub fn selected_index(&self) -> Option<usize> {
        (self.selected < self.jobs.len()).then_some(self.selected)
    }

    pub fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }

    /// The text of the open prompt, if there is one.
    pub fn input(&self) -> Option<&str> {
        self.input.as_deref()
    }

    pub fn set_status(&mut self, message: impl Into<String>) {
        self.status = Some(message.into());
    }

    /// Replaces the jobs, keeping the selection on the same job when it is still there.
    pub fn set_jobs(&mut self, jobs: Vec<JobRecord>) {
        let id = self.selected().map(JobRecord::id);
        self.jobs = jobs;
        self.selected = id
            .and_then(|id| self.jobs.iter().position(|job| job.id() == id))
            .unwrap_or(self.selected)
            .min(self.jobs.len().saturating_sub(1));
    }

    /// Moves the selection or returns what to do.
    pub fn handle_key(&mut self, key: KeyEvent) -> Option<Action> {
        if key.kind == KeyEventKind::Release {
            return None;
        }
        if self.input.is_some() {
            return self.handle_input_key(key);
        }
        let id = self.selected().map(JobRecord::id);
        match key.code {
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                Some(Action::Quit)
            }
            KeyCode::Char('q') | KeyCode::Esc => Some(Action::Quit),
            KeyCode::Down | KeyCode::Char('j') => {
                self.selected = (self.selected + 1).min(self.jobs.len().saturating_sub(1));
                None
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.selected = self.selected.saturating_sub(1);
                None
            }
            KeyCode::Char('l') => id.map(|id| Action::Logs(id, LogStream::Stdout)),
            KeyCode::Char('e') => id.map(|id| Action::Logs(id, LogStream::Stderr)),
            KeyCode::Char('c') => id.map(Action::Cancel),
            KeyCode::Char('r') => id.map(Action::Resubmit),
            KeyCode::Char('n') => {
                self.input = Some(String::new());
                None
            }
            _ => None,
        }
    }

    /// A key while the prompt is open: Enter submits the line, Esc closes it.
    fn handle_input_key(&mut self, key: KeyEvent) -> Option<Action> {
        let input = self.input.as_mut()?;
        match key.code {
            KeyCode::Esc => self.input = None,
            KeyCode::Backspace => {
                input.pop();
            }
            KeyCode::Char(c) => input.push(c),
            KeyCode::Enter => {
                let line = self.input.take()?;
                return match parse_command(&line) {
                    Ok(argv) => Some(Action::Submit(argv)),
                    Err(message) => {
                        self.status = Some(message);
                        None
                    }
                };
            }
            _ => {}
        }
        None
    }
}

/// Splits `line` like a shell would, without running one.
fn parse_command(line: &str) -> Result<Argv, String> {
    let words = shlex::split(line).ok_or("cannot parse the command: unbalanced quotes")?;
    Argv::new(words).map_err(|_| "empty command".to_owned())
}
