use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use std::num::NonZeroU32;
use vai_daemon::{Paths, Store, StoreError};
use vai_proto::{Argv, JobId, JobRecord, Submit, SweepRecord};

fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(Paths::new(dir.path().join("vai"))).unwrap();
    (dir, store)
}

fn record(id: u64) -> JobRecord {
    let argv = Argv::new(vec!["echo".to_owned(), "hi".to_owned()]).unwrap();
    JobRecord::queued(JobId::new(id), &Submit::new(argv, PathBuf::from("/")), 0)
}

#[test]
fn opening_creates_private_directories() {
    let (_dir, store) = store();
    let mode = fs::metadata(store.paths().root())
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
    assert!(store.paths().jobs().is_dir());
}

#[test]
fn a_record_is_written_atomically_and_read_back() {
    let (_dir, store) = store();
    let mut job = record(3);
    store.write(&job).unwrap();
    job.mark_running().unwrap();
    store.write(&job).unwrap();

    assert_eq!(store.read(JobId::new(3)).unwrap(), job);
    let files: Vec<_> = fs::read_dir(store.paths().job(JobId::new(3)))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(files, ["meta.json"], "no .partial file is left behind");
}

#[test]
fn the_next_id_starts_at_one_and_persists() {
    let (_dir, store) = store();
    assert_eq!(store.next_id().unwrap(), JobId::new(1));
    store.set_next_id(JobId::new(12)).unwrap();
    assert_eq!(store.next_id().unwrap(), JobId::new(12));

    fs::write(store.paths().next_id(), "twelve").unwrap();
    let error = store.next_id().unwrap_err();
    assert!(matches!(error, StoreError::Corrupt { .. }), "{error}");
    assert!(
        error.to_string().contains("`twelve` is not a job id"),
        "{error}"
    );
}

#[test]
fn scanning_reads_every_record_in_id_order_and_skips_bad_ones() {
    let (_dir, store) = store();
    for id in [10, 2, 7] {
        store.write(&record(id)).unwrap();
    }
    fs::create_dir(store.paths().job(JobId::new(4))).unwrap();
    fs::create_dir(store.paths().jobs().join("notes")).unwrap();
    fs::create_dir(store.paths().job(JobId::new(5))).unwrap();
    fs::write(store.paths().meta(JobId::new(5)), "{").unwrap();
    fs::create_dir(store.paths().job(JobId::new(6))).unwrap();
    let mut wrong = serde_json::to_vec(&record(9)).unwrap();
    wrong.push(b'\n');
    fs::write(store.paths().meta(JobId::new(6)), wrong).unwrap();

    let scan = store.scan().unwrap();

    let ids: Vec<_> = scan.records().iter().map(|r| r.id().get()).collect();
    assert_eq!(ids, [2, 7, 10]);
    let mut skipped: Vec<_> = scan.skipped().iter().map(ToString::to_string).collect();
    skipped.sort();
    assert_eq!(skipped.len(), 3, "{skipped:?}");
    assert!(
        skipped.iter().any(|e| e.contains("it records job 9")),
        "{skipped:?}"
    );
}

#[test]
fn logs_are_opened_for_appending() {
    let (_dir, store) = store();
    let id = JobId::new(1);
    for line in ["a\n", "b\n"] {
        let (mut stdout, _stderr) = store.open_logs(id).unwrap();
        stdout.write_all(line.as_bytes()).unwrap();
    }
    assert_eq!(
        fs::read_to_string(store.paths().stdout(id)).unwrap(),
        "a\nb\n"
    );
    assert_eq!(fs::read_to_string(store.paths().stderr(id)).unwrap(), "");
}

#[test]
fn sweeps_are_written_atomically_and_scanned_back() {
    let (_dir, store) = store();
    let sweep = SweepRecord::new(
        "grid".parse().unwrap(),
        NonZeroU32::new(2).unwrap(),
        vec![JobId::new(1), JobId::new(2)],
    )
    .unwrap();
    store.write_sweep(&sweep).unwrap();
    store.write(&record(1)).unwrap();

    assert_eq!(store.read_sweep(sweep.name()).unwrap(), sweep);
    let scan = store.scan().unwrap();
    assert_eq!(scan.sweeps(), [sweep]);
    assert!(scan.skipped().is_empty());
    let files: Vec<_> = fs::read_dir(store.paths().root().join("sweeps"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(files, ["grid.json"], "no .partial file is left behind");
}

#[test]
fn a_corrupt_sweep_file_is_skipped_and_reported() {
    let (_dir, store) = store();
    let good = SweepRecord::new(
        "good".parse().unwrap(),
        NonZeroU32::MIN,
        vec![JobId::new(1)],
    )
    .unwrap();
    store.write_sweep(&good).unwrap();
    let sweeps = store.paths().root().join("sweeps");
    fs::write(sweeps.join("broken.json"), "{not json").unwrap();
    fs::write(
        sweeps.join("other.json"),
        r#"{"name": "good", "max_running": 1, "jobs": [1]}"#,
    )
    .unwrap();
    fs::write(sweeps.join("notes.txt"), "ignored").unwrap();

    let scan = store.scan().unwrap();

    assert_eq!(scan.sweeps(), [good]);
    assert_eq!(scan.skipped().len(), 2, "{:?}", scan.skipped());
    let errors: Vec<_> = scan.skipped().iter().map(ToString::to_string).collect();
    assert!(errors.iter().any(|error| error.contains("broken.json")));
    assert!(
        errors
            .iter()
            .any(|error| error.contains("it records sweep good"))
    );
}
