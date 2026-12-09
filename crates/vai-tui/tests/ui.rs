mod common;

use common::{failed, key, queued, running, succeeded};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
use ratatui::style::Color;
use vai_api::JobState;
use vai_tui::{App, render, status_color};

fn draw(app: &App) -> Buffer {
    let mut terminal = Terminal::new(TestBackend::new(80, 10)).unwrap();
    terminal.draw(|frame| render(frame, app)).unwrap();
    terminal.backend().buffer().clone()
}

fn row(buffer: &Buffer, y: u16) -> String {
    (0..buffer.area.width)
        .map(|x| buffer[(x, y)].symbol())
        .collect()
}

/// The foreground of the first cell of `word` on line `y`.
fn color_of(buffer: &Buffer, y: u16, word: &str) -> Color {
    let x = row(buffer, y).find(word).expect("word on the line");
    // Rows are `u16` cells wide, so a prefix on one row fits in `u16`.
    #[allow(clippy::cast_possible_truncation)]
    let x = row(buffer, y)[..x].chars().count() as u16;
    buffer[(x, y)].fg
}

fn app() -> App {
    let mut app = App::new();
    app.set_jobs(vec![
        queued(1, &["echo", "a b"]),
        running(2, &["sleep", "5"]),
        succeeded(3, &["true"]),
        failed(4, &["false"]),
    ]);
    app
}

#[test]
fn lists_id_command_and_status() {
    let buffer = draw(&app());
    assert!(row(&buffer, 1).contains("ID"));
    assert!(row(&buffer, 1).contains("COMMAND"));
    assert!(row(&buffer, 1).contains("STATUS"));
    let first = row(&buffer, 2);
    assert!(first.contains('1'), "{first}");
    assert!(first.contains("echo 'a b'"), "{first}");
    assert!(first.contains("queued"), "{first}");
    assert!(row(&buffer, 3).contains("running"));
    assert!(row(&buffer, 4).contains("succeeded"));
    assert!(row(&buffer, 5).contains("failed"));
}

#[test]
fn statuses_use_semaphore_colors() {
    let buffer = draw(&app());
    assert_eq!(color_of(&buffer, 2, "queued"), Color::Yellow);
    assert_eq!(color_of(&buffer, 3, "running"), Color::Yellow);
    assert_eq!(color_of(&buffer, 4, "succeeded"), Color::Green);
    assert_eq!(color_of(&buffer, 5, "failed"), Color::Red);
    assert_eq!(status_color(JobState::Cancelled), Color::DarkGray);
}

#[test]
fn the_keymap_is_at_the_bottom() {
    let buffer = draw(&app());
    let last = row(&buffer, 9);
    for word in ["logs", "cancel", "resubmit", "quit"] {
        assert!(last.contains(word), "{last}");
    }
    assert!(!last.contains("pause"));
}

#[test]
fn highlights_the_selected_row() {
    let mut app = app();
    let before = draw(&app);
    assert!(row(&before, 2).contains('▶'));
    app.handle_key(key(KeyCode::Down));
    let after = draw(&app);
    assert!(!row(&after, 2).contains('▶'));
    assert!(row(&after, 3).contains('▶'));
}

#[test]
fn shows_the_status_message_above_the_keymap() {
    let mut app = app();
    app.set_status("cancelled 2");
    assert!(row(&draw(&app), 8).contains("cancelled 2"));
}

#[test]
fn an_empty_queue_still_renders() {
    let buffer = draw(&App::new());
    assert!(row(&buffer, 1).contains("COMMAND"));
    assert!(row(&buffer, 9).contains("quit"));
}

#[test]
fn shows_the_prompt_while_typing() {
    let mut app = app();
    app.handle_key(key(KeyCode::Char('n')));
    app.handle_key(key(KeyCode::Char('l')));
    app.handle_key(key(KeyCode::Char('s')));
    assert!(row(&draw(&app), 8).contains("run: ls"));
}
