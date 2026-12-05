use std::ffi::OsStr;
use std::path::Path;

use vai_daemon::{Paths, PathsError};
use vai_proto::JobId;

fn from(xdg: Option<&str>, home: Option<&str>) -> Result<Paths, PathsError> {
    Paths::from_vars(xdg.map(OsStr::new), home.map(OsStr::new))
}

#[test]
fn xdg_state_home_wins_over_home() {
    let paths = from(Some("/xdg"), Some("/home/u")).unwrap();
    assert_eq!(paths.root(), Path::new("/xdg/vai"));
}

#[test]
fn home_is_the_fallback() {
    let paths = from(None, Some("/home/u")).unwrap();
    assert_eq!(paths.root(), Path::new("/home/u/.local/state/vai"));
}

#[test]
fn a_relative_or_empty_xdg_state_home_is_ignored() {
    for xdg in ["relative", ""] {
        let paths = from(Some(xdg), Some("/home/u")).unwrap();
        assert_eq!(
            paths.root(),
            Path::new("/home/u/.local/state/vai"),
            "{xdg:?}"
        );
    }
}

#[test]
fn without_an_absolute_directory_it_is_an_error() {
    for (xdg, home) in [(None, None), (Some("x"), Some("y")), (None, Some(""))] {
        assert_eq!(from(xdg, home), Err(PathsError::NoHome), "{xdg:?} {home:?}");
    }
}

#[test]
fn files_live_under_the_root() {
    let paths = Paths::new("/s".into());
    assert_eq!(paths.socket(), Path::new("/s/vai.sock"));
    assert_eq!(paths.lock(), Path::new("/s/daemon.lock"));
    assert_eq!(paths.log(), Path::new("/s/daemon.log"));
    assert_eq!(paths.next_id(), Path::new("/s/next_id"));
    assert_eq!(paths.jobs(), Path::new("/s/jobs"));
    assert_eq!(paths.job(JobId::new(42)), Path::new("/s/jobs/42"));
    assert_eq!(
        paths.meta(JobId::new(42)),
        Path::new("/s/jobs/42/meta.json")
    );
    assert_eq!(
        paths.stdout(JobId::new(42)),
        Path::new("/s/jobs/42/stdout.log")
    );
    assert_eq!(
        paths.stderr(JobId::new(42)),
        Path::new("/s/jobs/42/stderr.log")
    );
    assert_eq!(
        paths.sweep(&"grid".parse().unwrap()),
        Path::new("/s/sweeps/grid.json")
    );
}
