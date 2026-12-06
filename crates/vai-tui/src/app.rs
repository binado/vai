use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use vai_api::{JobId, JobRecord, LogStream};

/// What a key asks the event loop to do.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Action {
    Quit,
    /// Open this stream of the job's log.
    Logs(JobId, LogStream),
    Cancel(JobId),
    Resubmit(JobId),
}

/// The jobs on screen, the selected one and the last message.
#[derive(Clone, Debug, Default)]
pub struct App {
    jobs: Vec<JobRecord>,
    selected: usize,
    status: Option<String>,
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
            _ => None,
        }
    }
}
