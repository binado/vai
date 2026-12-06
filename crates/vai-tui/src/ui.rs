use ratatui::Frame;
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Cell, Paragraph, Row, Table, TableState};
use vai_api::{Argv, JobState};

use crate::App;

const KEYS: &[(&str, &str)] = &[
    ("q", "quit"),
    ("↑↓/jk", "select"),
    ("n", "new"),
    ("l", "logs"),
    ("e", "stderr"),
    ("c", "cancel"),
    ("r", "resubmit"),
];

/// Traffic-light colors: green for success, red for failure, yellow for
/// queued and running; everything else is gray.
pub fn status_color(state: JobState) -> Color {
    match state {
        JobState::Succeeded => Color::Green,
        JobState::Failed | JobState::Lost => Color::Red,
        JobState::Queued | JobState::Running | JobState::Orphaned => Color::Yellow,
        _ => Color::DarkGray,
    }
}

fn command(argv: &Argv) -> String {
    shlex::try_join(argv.words().iter().map(String::as_str))
        .unwrap_or_else(|_| argv.words().join(" "))
}

/// Draws the queue, the status line and the keymap bar.
pub fn render(frame: &mut Frame, app: &App) {
    let [table_area, status_area, keys_area] = Layout::vertical([
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    let header = Row::new(["ID", "COMMAND", "STATUS"]).style(Style::new().bold().cyan());
    let rows = app.jobs().iter().map(|job| {
        Row::new([
            Cell::from(job.id().to_string()),
            Cell::from(command(job.argv())),
            Cell::from(job.state().to_string())
                .style(Style::new().fg(status_color(job.state())).bold()),
        ])
    });
    let table = Table::new(
        rows,
        [
            Constraint::Length(8),
            Constraint::Fill(1),
            Constraint::Length(10),
        ],
    )
    .header(header)
    .block(Block::bordered().title(" vai "))
    .row_highlight_style(Style::new().add_modifier(Modifier::REVERSED))
    .highlight_symbol("▶ ");
    let mut state = TableState::default().with_selected(app.selected_index());
    frame.render_stateful_widget(table, table_area, &mut state);

    let status = match app.input() {
        Some(input) => Line::from(vec![
            Span::styled("run: ", Style::new().cyan().bold()),
            Span::raw(input.to_owned()),
            Span::styled("█", Style::new().cyan()),
        ]),
        None => Line::from(app.status().unwrap_or("").to_owned()),
    };
    frame.render_widget(Paragraph::new(status), status_area);

    let mut spans = Vec::new();
    for (key, what) in KEYS {
        spans.push(Span::styled(
            format!(" {key} "),
            Style::new().black().on_cyan().bold(),
        ));
        spans.push(Span::raw(format!(" {what} ")));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), keys_area);
}
