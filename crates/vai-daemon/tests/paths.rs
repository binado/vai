use std::ffi::OsStr;
use std::path::Path;

use vai_daemon::Paths;
use vai_proto::JobId;

#[test]
fn the_environment_gives_a_vai_directory() {
    // Reads the real environment, which tests do not mutate, so it checks only the shape.
    let paths = Paths::from_env().unwrap();
    assert!(paths.root().is_absolute());
    assert_eq!(paths.root().file_name(), Some(OsStr::new("vai")));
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
}
