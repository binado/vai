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
    app.set_jobs(vec![queued(2, &["echo", "b"]), queued(3, &["echo", "c"])]);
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

fn type_line(app: &mut App, line: &str) -> Option<Action> {
    app.handle_key(key(KeyCode::Char('n')));
    for c in line.chars() {
        app.handle_key(key(KeyCode::Char(c)));
    }
    app.handle_key(key(KeyCode::Enter))
}

#[test]
fn n_opens_a_prompt_that_swallows_other_keys() {
    let mut app = app();
    assert_eq!(app.input(), None);
    app.handle_key(key(KeyCode::Char('n')));
    assert_eq!(app.input(), Some(""));
    assert_eq!(app.handle_key(key(KeyCode::Char('q'))), None);
    assert_eq!(app.handle_key(key(KeyCode::Down)), None);
    assert_eq!(app.input(), Some("q"));
    assert_eq!(app.selected().unwrap().id(), id(1));
}

#[test]
fn enter_submits_the_line_split_like_a_shell() {
    let mut app = app();
    let action = type_line(&mut app, "echo 'a b'  \"c\"");
    let Some(Action::Submit(argv)) = action else {
        panic!("{action:?}");
    };
    assert_eq!(argv.words(), ["echo", "a b", "c"]);
    assert_eq!(app.input(), None);
}

#[test]
fn backspace_edits_and_esc_cancels() {
    let mut app = app();
    app.handle_key(key(KeyCode::Char('n')));
    app.handle_key(key(KeyCode::Char('a')));
    app.handle_key(key(KeyCode::Char('b')));
    app.handle_key(key(KeyCode::Backspace));
    assert_eq!(app.input(), Some("a"));
    assert_eq!(app.handle_key(key(KeyCode::Esc)), None);
    assert_eq!(app.input(), None);
}

#[test]
fn bad_lines_close_the_prompt_with_a_message() {
    let mut app = app();
    assert_eq!(type_line(&mut app, "echo 'oops"), None);
    assert!(app.status().unwrap().contains("quotes"));
    assert_eq!(app.input(), None);
    assert_eq!(type_line(&mut app, "   "), None);
    assert_eq!(app.status(), Some("empty command"));
}
