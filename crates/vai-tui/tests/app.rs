mod common;

use common::{key, queued, running};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use vai_api::{JobId, LogStream};
use vai_tui::{Action, App};

fn id(n: u64) -> JobId {
    n.to_string().parse().unwrap()
}

fn app() -> App {
    let mut app = App::new();
    app.set_jobs(vec![
        queued(1, &["echo", "a"]),
        running(2, &["echo", "b"]),
        queued(3, &["echo", "c"]),
    ]);
    app
}

#[test]
fn quits_on_q_esc_and_ctrl_c() {
    let mut app = app();
    assert_eq!(app.handle_key(key(KeyCode::Char('q'))), Some(Action::Quit));
    assert_eq!(app.handle_key(key(KeyCode::Esc)), Some(Action::Quit));
    let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(app.handle_key(ctrl_c), Some(Action::Quit));
}

#[test]
fn moves_the_selection_and_stops_at_the_ends() {
    let mut app = app();
    assert_eq!(app.selected().unwrap().id(), id(1));
    app.handle_key(key(KeyCode::Up));
    assert_eq!(app.selected().unwrap().id(), id(1));
    app.handle_key(key(KeyCode::Char('j')));
    app.handle_key(key(KeyCode::Down));
    app.handle_key(key(KeyCode::Down));
    assert_eq!(app.selected().unwrap().id(), id(3));
    app.handle_key(key(KeyCode::Char('k')));
    assert_eq!(app.selected().unwrap().id(), id(2));
}

#[test]
fn actions_apply_to_the_selected_job() {
    let mut app = app();
    app.handle_key(key(KeyCode::Down));
    assert_eq!(
        app.handle_key(key(KeyCode::Char('l'))),
        Some(Action::Logs(id(2), LogStream::Stdout))
    );
    assert_eq!(
        app.handle_key(key(KeyCode::Char('e'))),
        Some(Action::Logs(id(2), LogStream::Stderr))
    );
    assert_eq!(
        app.handle_key(key(KeyCode::Char('c'))),
        Some(Action::Cancel(id(2)))
    );
    assert_eq!(
        app.handle_key(key(KeyCode::Char('r'))),
        Some(Action::Resubmit(id(2)))
    );
}

#[test]
fn job_actions_need_a_job() {
    let mut app = App::new();
    for c in ['l', 'e', 'c', 'r'] {
        assert_eq!(app.handle_key(key(KeyCode::Char(c))), None);
    }
    app.handle_key(key(KeyCode::Down));
    assert!(app.selected().is_none());
}

#[test]
fn ignores_releases_and_other_keys() {
    let mut app = app();
    let mut release = key(KeyCode::Char('q'));
    release.kind = KeyEventKind::Release;
    assert_eq!(app.handle_key(release), None);
    assert_eq!(app.handle_key(key(KeyCode::Char('x'))), None);
}

#[test]
fn refresh_keeps_the_selected_job() {
    let mut app = app();
    app.handle_key(key(KeyCode::Down));
    app.set_jobs(vec![
        queued(0 + 2, &["echo", "b"]),
        queued(3, &["echo", "c"]),
    ]);
    assert_eq!(app.selected().unwrap().id(), id(2));
}

#[test]
fn refresh_clamps_the_selection_when_the_job_is_gone() {
    let mut app = app();
    app.handle_key(key(KeyCode::Down));
    app.handle_key(key(KeyCode::Down));
    app.set_jobs(vec![queued(1, &["echo", "a"])]);
    assert_eq!(app.selected().unwrap().id(), id(1));
    app.set_jobs(Vec::new());
    assert!(app.selected().is_none());
}
