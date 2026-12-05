use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::json;
use vai_proto::{
    Argv, Cancel, Clean, EnvEntry, Exit, GitRecord, Handshake, JobId, JobRecord, JobState,
    LogRange, LogStream, Logs, ParseError, Pause, Process, Provenance, Request, RequestError,
    Response, Resubmit, Resume, Rusage, Show, Shutdown, Status, Submit, SubmitSweep, SweepJob,
    SweepName, SweepRecord, Target, Threads, Wait,
};

fn argv(words: &[&str]) -> Argv {
    Argv::new(words.iter().map(|word| (*word).to_owned()).collect()).unwrap()
}

fn round_trip(request: &Request) -> serde_json::Value {
    let text = serde_json::to_string(request).unwrap();
    assert!(!text.contains('\n'), "one request per line: {text}");
    let back: Request = serde_json::from_str(&text).unwrap();
    assert_eq!(&back, request);
    serde_json::from_str(&text).unwrap()
}

// Argv

#[test]
fn an_argv_needs_a_program() {
    assert_eq!(Argv::new(Vec::new()), Err(ParseError::EmptyArgv));
    let error = serde_json::from_value::<Argv>(json!([])).unwrap_err();
    assert!(error.to_string().contains("at least a program"), "{error}");
}

#[test]
fn an_argv_splits_program_and_arguments() {
    let argv = argv(&["echo", "a b", "c"]);
    assert_eq!(argv.program(), "echo");
    assert_eq!(argv.args(), ["a b", "c"]);
    assert_eq!(argv.words().len(), 3);
}

// Job ids and states

#[test]
fn job_ids_are_digits_only() {
    assert_eq!("42".parse(), Ok(JobId::new(42)));
    for text in ["", "+1", "-1", "1.0", "x", "18446744073709551616"] {
        assert_eq!(
            text.parse::<JobId>(),
            Err(ParseError::JobId(text.to_owned())),
            "{text:?}"
        );
    }
    assert_eq!(JobId::new(7).next(), Some(JobId::new(8)));
    assert_eq!(json!(JobId::new(7)), json!(7));
}

#[test]
fn final_states_and_reservations_follow_the_state_diagram() {
    use JobState::*;
    let all = [
        Queued, Paused, Running, Succeeded, Failed, Cancelled, Orphaned, Lost, Stale,
    ];
    let finals: Vec<_> = all.into_iter().filter(|state| state.is_final()).collect();
    assert_eq!(finals, [Succeeded, Failed, Cancelled, Lost]);
    let holding: Vec<_> = all
        .into_iter()
        .filter(|state| state.holds_reservation())
        .collect();
    assert_eq!(holding, [Running, Orphaned]);
    assert_eq!(json!(Orphaned), json!("orphaned"));
}

// Targets

#[test]
fn targets_parse_ids_sweep_jobs_and_sweeps() {
    assert_eq!("12".parse(), Ok(Target::Job(JobId::new(12))));

    let Ok(Target::SweepJob(job)) = "grid-1.3".parse() else {
        panic!("not a sweep job");
    };
    assert_eq!(job.sweep().as_str(), "grid-1");
    assert_eq!(job.index(), 3);

    let Ok(Target::Sweep(name)) = "grid_a".parse() else {
        panic!("not a sweep");
    };
    assert_eq!(name.as_str(), "grid_a");

    for text in ["12", "grid-1.3", "grid_a"] {
        let target: Target = text.parse().unwrap();
        assert_eq!(target.to_string(), text);
        assert_eq!(json!(target), json!(text));
    }
}

#[test]
fn malformed_targets_are_errors() {
    for text in [
        "", "grid.", ".3", "grid.x", "grid.+3", "a.b.c", "a/b", "../x", "1.2",
    ] {
        assert_eq!(
            text.parse::<Target>(),
            Err(ParseError::Target(text.to_owned())),
            "{text:?}"
        );
    }
    assert!(serde_json::from_value::<Target>(json!("a/b")).is_err());
}

#[test]
fn sweep_names_are_safe_file_names_and_never_ids() {
    for text in ["", "123", "a.b", "a/b", "..", "a b", "é"] {
        assert_eq!(
            text.parse::<SweepName>(),
            Err(ParseError::SweepName(text.to_owned())),
            "{text:?}"
        );
    }
    assert!("1st-run_2".parse::<SweepName>().is_ok());
}

// Threads

#[test]
fn threads_parse_auto_off_and_counts() {
    assert_eq!("auto".parse(), Ok(Threads::Auto));
    assert_eq!("off".parse(), Ok(Threads::Off));
    assert_eq!("8".parse(), Ok(Threads::Count(NonZeroU32::new(8).unwrap())));
    assert_eq!(Threads::default(), Threads::Auto);
    for text in ["", "0", "-1", "+2", "Auto", "two"] {
        assert_eq!(
            text.parse::<Threads>(),
            Err(ParseError::Threads(text.to_owned())),
            "{text:?}"
        );
    }
    for text in ["auto", "off", "8"] {
        assert_eq!(text.parse::<Threads>().unwrap().to_string(), text);
    }
}

// Handshake

#[test]
fn a_matching_protocol_passes_whatever_the_releases() {
    assert_eq!(Handshake::new("0.4.0").check("0.5.0"), Ok(()));
}

#[test]
fn a_protocol_mismatch_says_how_to_fix_it() {
    let handshake: Handshake =
        serde_json::from_value(json!({"daemon_version": "0.4.0", "protocol": 0})).unwrap();
    let error = handshake.check("0.5.0").unwrap_err();
    assert_eq!(
        error.to_string(),
        "daemon is 0.4.0, client is 0.5.0: run `vai daemon restart`"
    );
}

// Requests

#[test]
fn a_submit_carries_everything_the_client_captured() {
    let env = BTreeMap::from([("PATH".to_owned(), "/bin".to_owned())]);
    let request = Request::Submit(
        Submit::new(argv(&["python", "fit.py"]), PathBuf::from("/work"))
            .with_env(env.clone())
            .with_cpus(NonZeroU32::new(4).unwrap())
            .with_threads(Threads::Off)
            .with_label("fit")
            .with_session("s1"),
    );

    let value = round_trip(&request);

    assert_eq!(value["type"], "submit");
    assert_eq!(value["argv"], json!(["python", "fit.py"]));
    assert_eq!(value["cpus"], 4);
    assert_eq!(value["threads"], "off");
    let Request::Submit(submit) = request else {
        unreachable!()
    };
    assert_eq!(submit.env(), &env);
    assert_eq!(submit.label(), Some("fit"));
    assert_eq!(submit.session(), Some("s1"));
}

#[test]
fn a_submit_defaults_to_one_cpu_and_auto_threads() {
    let submit = Submit::new(argv(&["true"]), PathBuf::from("/"));
    assert_eq!(submit.cpus().get(), 1);
    assert_eq!(submit.threads(), Threads::Auto);
    assert!(submit.env().is_empty());
}

#[test]
fn a_sweep_submit_round_trips_and_makes_one_submit_per_argv() {
    let name: SweepName = "grid".parse().unwrap();
    let request = Request::SubmitSweep(
        SubmitSweep::new(
            name.clone(),
            vec![argv(&["a"]), argv(&["b", "c"])],
            PathBuf::from("/work"),
        )
        .unwrap()
        .with_max_running(NonZeroU32::new(2).unwrap())
        .with_cpus(NonZeroU32::new(3).unwrap())
        .with_label("fit")
        .with_session("s1"),
    );

    let value = round_trip(&request);

    assert_eq!(value["type"], "submit_sweep");
    assert_eq!(value["name"], "grid");
    assert_eq!(value["max_running"], 2);
    assert_eq!(value["argvs"], json!([["a"], ["b", "c"]]));
    let Request::SubmitSweep(sweep) = request else {
        unreachable!()
    };
    let submits = sweep.submits();
    assert_eq!(submits.len(), 2);
    assert_eq!(submits[1].argv(), &argv(&["b", "c"]));
    assert_eq!(submits[1].cpus().get(), 3);
    assert_eq!(submits[1].label(), Some("fit"));
    assert_eq!(submits[1].session(), Some("s1"));
}

#[test]
fn a_sweep_submit_is_uncapped_by_default() {
    let name: SweepName = "grid".parse().unwrap();
    let sweep = SubmitSweep::new(name, vec![argv(&["a"])], PathBuf::from("/")).unwrap();
    assert_eq!(sweep.max_running(), NonZeroU32::MAX);
}

#[test]
fn an_empty_sweep_or_a_bad_name_is_rejected_when_read() {
    let name: SweepName = "grid".parse().unwrap();
    assert_eq!(
        SubmitSweep::new(name, Vec::new(), PathBuf::from("/")),
        Err(ParseError::EmptySweep)
    );
    let base = json!({
        "type": "submit_sweep", "name": "grid", "max_running": 1, "argvs": [["a"]],
        "cwd": "/", "env": {}, "cpus": 1, "threads": "auto",
        "label": null, "session": null,
    });
    assert!(serde_json::from_value::<Request>(base.clone()).is_ok());
    for (field, value) in [
        ("argvs", json!([])),
        ("argvs", json!([[]])),
        ("name", json!("123")),
        ("name", json!("a/b")),
        ("max_running", json!(0)),
    ] {
        let mut bad = base.clone();
        bad[field] = value.clone();
        assert!(
            serde_json::from_value::<Request>(bad).is_err(),
            "{field}: {value}"
        );
    }
}

#[test]
fn a_sweep_record_round_trips_and_needs_jobs() {
    let record = SweepRecord::new(
        "grid".parse().unwrap(),
        NonZeroU32::new(2).unwrap(),
        vec![JobId::new(4), JobId::new(5)],
    )
    .unwrap();
    let text = serde_json::to_string(&record).unwrap();
    assert_eq!(serde_json::from_str::<SweepRecord>(&text).unwrap(), record);
    assert_eq!(record.jobs(), [JobId::new(4), JobId::new(5)]);

    assert_eq!(
        SweepRecord::new("grid".parse().unwrap(), NonZeroU32::MIN, Vec::new()),
        Err(ParseError::EmptySweep)
    );
    for bad in [
        json!({"name": "grid", "max_running": 1, "jobs": []}),
        json!({"name": "1", "max_running": 1, "jobs": [1]}),
        json!({"name": "grid", "max_running": 0, "jobs": [1]}),
        json!({"name": "grid", "max_running": 1, "jobs": [0]}),
    ] {
        assert!(
            serde_json::from_value::<SweepRecord>(bad.clone()).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn a_submit_with_zero_cpus_or_no_program_is_rejected() {
    let base = json!({
        "type": "submit", "argv": ["true"], "cwd": "/", "env": {},
        "cpus": 1, "threads": "auto", "label": null, "session": null,
    });
    assert!(serde_json::from_value::<Request>(base.clone()).is_ok());

    for (field, value) in [("cpus", json!(0)), ("argv", json!([]))] {
        let mut bad = base.clone();
        bad[field] = value;
        assert!(serde_json::from_value::<Request>(bad).is_err(), "{field}");
    }
}

#[test]
fn status_wait_and_cancel_round_trip() {
    let target: Target = "grid.2".parse().unwrap();

    let value = round_trip(&Request::Status(
        Status::all().of(target.clone()).in_session("s1"),
    ));
    assert_eq!(value["type"], "status");
    assert_eq!(value["target"], "grid.2");

    let wait = Wait::new(vec![target.clone()]).with_timeout(Duration::from_secs(600));
    assert_eq!(wait.timeout(), Some(Duration::from_secs(600)));
    let value = round_trip(&Request::Wait(wait));
    assert_eq!(value["timeout_ms"], 600_000);

    assert_eq!(Wait::new(Vec::new()).timeout(), None);

    let value = round_trip(&Request::Cancel(Cancel::new(vec![target])));
    assert_eq!(value["targets"], json!(["grid.2"]));
}

#[test]
fn pause_and_resume_round_trip() {
    let targets = vec![Target::Job(JobId::new(3)), "grid".parse().unwrap()];

    let value = round_trip(&Request::Pause(Pause::new(targets.clone())));
    assert_eq!(value["type"], "pause");
    assert_eq!(value["targets"], json!(["3", "grid"]));

    let value = round_trip(&Request::Resume(Resume::new(targets.clone())));
    assert_eq!(value["type"], "resume");
    assert_eq!(Resume::new(targets.clone()).targets(), targets);
    assert_eq!(Pause::new(targets.clone()).targets(), targets);
}

#[test]
fn clean_round_trips_with_its_age_in_milliseconds() {
    let value = round_trip(&Request::Clean(Clean::all()));
    assert_eq!(value["type"], "clean");
    assert_eq!(value["targets"], json!([]));
    assert_eq!(value["older_than_ms"], json!(null));

    let clean = Clean::of(vec![Target::Job(JobId::new(3))]).older_than(Duration::from_secs(60));
    assert_eq!(clean.older_than_age(), Some(Duration::from_secs(60)));
    let value = round_trip(&Request::Clean(clean));
    assert_eq!(value["targets"], json!(["3"]));
    assert_eq!(value["older_than_ms"], 60_000);
}

#[test]
fn resubmit_show_logs_and_shutdown_round_trip() {
    let env = BTreeMap::from([("PATH".to_owned(), "/bin".to_owned())]);
    let target = Target::Job(JobId::new(3));

    let value = round_trip(&Request::Resubmit(Resubmit::new(
        vec![target.clone()],
        env.clone(),
    )));
    assert_eq!(value["type"], "resubmit");
    assert_eq!(value["targets"], json!(["3"]));
    assert_eq!(value["all_stale"], false);

    let all = Resubmit::all_stale(env);
    assert!(all.is_all_stale() && all.targets().is_empty());
    round_trip(&Request::Resubmit(all));

    let value = round_trip(&Request::Show(Show::new(target.clone())));
    assert_eq!(value, json!({"type": "show", "target": "3"}));

    let logs = Logs::new(target.clone());
    assert_eq!(
        (logs.stream(), logs.range()),
        (LogStream::Stdout, LogRange::Offset(0))
    );
    let value = round_trip(&Request::Logs(
        logs.with_stream(LogStream::Stderr)
            .with_range(LogRange::Tail(10)),
    ));
    assert_eq!(value["stream"], "stderr");
    assert_eq!(value["range"], json!({"tail": 10}));

    let value = round_trip(&Request::Shutdown(Shutdown::new().forced()));
    assert_eq!(value, json!({"type": "shutdown", "force": true}));
    assert!(!Shutdown::new().is_forced());
}

// Records and responses

fn record() -> JobRecord {
    let submit = Submit::new(argv(&["sleep", "1"]), PathBuf::from("/work"))
        .with_cpus(NonZeroU32::new(4).unwrap())
        .with_label("big")
        .with_session("s1");
    JobRecord::queued(JobId::new(5), &submit, 1_000)
}

#[test]
fn a_record_starts_queued_with_what_was_submitted() {
    let record = record();
    assert_eq!(record.state(), JobState::Queued);
    assert_eq!(record.cpus().get(), 4);
    assert_eq!(record.label(), Some("big"));
    assert_eq!(record.session(), Some("s1"));
    assert_eq!(record.started_ms(), None);
    assert_eq!(
        serde_json::to_value(&record).unwrap(),
        json!({
            "id": 5,
            "argv": ["sleep", "1"],
            "cwd": "/work",
            "cpus": 4,
            "threads": "auto",
            "label": "big",
            "session": "s1",
            "state": "queued",
            "submitted_ms": 1000,
        })
    );
}

#[test]
fn a_record_in_a_sweep_round_trips() {
    let job = SweepJob::new("grid".parse().unwrap(), 3);
    let record = record().in_sweep(job);
    assert_eq!(record.sweep().map(SweepName::as_str), Some("grid"));
    assert_eq!(record.index(), Some(3));

    let value = serde_json::to_value(&record).unwrap();
    assert_eq!(
        (&value["sweep"], &value["index"]),
        (&json!("grid"), &json!(3))
    );
    let back: JobRecord = serde_json::from_value(value).unwrap();
    assert_eq!(back, record);
}

#[test]
fn a_record_with_a_sweep_but_no_index_or_the_reverse_is_rejected() {
    let base = serde_json::to_value(record()).unwrap();
    for (field, value) in [("sweep", json!("grid")), ("index", json!(0))] {
        let mut bad = base.clone();
        bad[field] = value;
        assert!(serde_json::from_value::<JobRecord>(bad).is_err(), "{field}");
    }
    let mut bad = base;
    bad["sweep"] = json!("12");
    bad["index"] = json!(0);
    assert!(
        serde_json::from_value::<JobRecord>(bad).is_err(),
        "bad name"
    );
}

#[test]
fn a_finished_record_keeps_its_process_and_exit() {
    let mut record = record();
    record.mark_running().unwrap();
    record
        .record_spawn(
            2_000,
            Process::new(123, Some(99)).unwrap(),
            BTreeMap::from([("OMP_NUM_THREADS".to_owned(), "2".to_owned())]),
        )
        .unwrap();
    record
        .end(JobState::Failed, 3_000, Some(Exit::Signal(15)))
        .unwrap();

    let value = serde_json::to_value(&record).unwrap();
    assert_eq!(value["process"], json!({"pid": 123, "start_time": 99}));
    assert_eq!(value["exit"], json!({"signal": 15}));
    assert_eq!(value["state"], "failed");
    assert_eq!(value["env_set"], json!({"OMP_NUM_THREADS": "2"}));
    let back: JobRecord = serde_json::from_value(value).unwrap();
    assert_eq!(back, record);
    assert_eq!(back.process().unwrap().pid(), 123);
}

fn response_round_trip(response: &Response) -> serde_json::Value {
    let text = serde_json::to_string(response).unwrap();
    assert!(!text.contains('\n'), "one response per line: {text}");
    let back: Response = serde_json::from_str(&text).unwrap();
    assert_eq!(&back, response);
    serde_json::from_str(&text).unwrap()
}

#[test]
fn responses_round_trip() {
    let id = JobId::new(5);
    let value = response_round_trip(&Response::Submitted { id });
    assert_eq!(value, json!({"type": "submitted", "id": 5}));

    let value = response_round_trip(&Response::SweepSubmitted {
        sweep: "grid".parse().unwrap(),
        ids: vec![id, JobId::new(6)],
    });
    assert_eq!(
        value,
        json!({"type": "sweep_submitted", "sweep": "grid", "ids": [5, 6]})
    );
    response_round_trip(&Response::Jobs {
        jobs: vec![record()],
    });
    response_round_trip(&Response::Job {
        job: Box::new(record()),
    });
    let value = response_round_trip(&Response::Logs {
        text: "a\n".to_owned(),
        next_offset: 2,
    });
    assert_eq!(value["next_offset"], 2);
    let value = response_round_trip(&Response::Waited {
        jobs: vec![record()],
        timed_out: true,
    });
    assert_eq!(value["timed_out"], true);
    response_round_trip(&Response::Cancelled { ids: vec![id] });
    response_round_trip(&Response::Paused { ids: vec![id] });
    response_round_trip(&Response::Resumed { ids: vec![id] });
    response_round_trip(&Response::Resubmitted { ids: vec![id] });
    let value = response_round_trip(&Response::Cleaned { ids: vec![id] });
    assert_eq!(value["type"], "cleaned");
    response_round_trip(&Response::ShuttingDown);
}

#[test]
fn errors_travel_with_their_kind_and_say_what_is_wrong() {
    let error = RequestError::NotStale {
        id: JobId::new(2),
        state: JobState::Running,
    };
    assert_eq!(error.to_string(), "job 2 is running, not stale");
    let value = response_round_trip(&error.clone().into());
    assert_eq!(value["type"], "error");
    assert_eq!(value["error"]["kind"], "not_stale");

    let not_final = RequestError::NotFinal {
        id: JobId::new(2),
        state: JobState::Running,
    };
    assert_eq!(not_final.to_string(), "job 2 is running, not finished");
    assert_eq!(
        response_round_trip(&not_final.into())["error"]["kind"],
        "not_final"
    );

    let running = RequestError::StillRunning {
        ids: vec![JobId::new(1), JobId::new(4)],
    };
    assert_eq!(
        running.to_string(),
        "jobs 1, 4 are still running: cancel them or use --force"
    );
    let unknown = RequestError::UnknownTarget {
        target: "grid".parse().unwrap(),
    };
    assert_eq!(unknown.to_string(), "there is no job or sweep `grid`");
    response_round_trip(&unknown.into());
}

#[test]
fn job_ids_start_at_one_and_never_overflow() {
    assert!("0".parse::<JobId>().is_err());
    assert!(serde_json::from_str::<JobId>("0").is_err());
    assert_eq!(serde_json::from_str::<JobId>("7").unwrap(), JobId::new(7));
    assert_eq!(JobId::new(u64::MAX).next(), None);
}

#[test]
fn a_process_needs_a_pid_that_names_one_group() {
    for pid in [0, u32::try_from(i32::MAX).unwrap() + 1, u32::MAX] {
        assert_eq!(Process::new(pid, None), Err(ParseError::Process(pid)));
        let text = format!(r#"{{"pid": {pid}}}"#);
        assert!(serde_json::from_str::<Process>(&text).is_err(), "{text}");
    }
    let process: Process = serde_json::from_str(r#"{"pid": 5}"#).unwrap();
    assert_eq!((process.pid(), process.start_time()), (5, None));
    assert_eq!(serde_json::to_value(process).unwrap(), json!({"pid": 5}));
}

#[test]
fn a_record_whose_fields_contradict_its_state_is_refused() {
    let contradictions = [
        json!({"state": "queued", "ended_ms": 2_000}),
        json!({"state": "stale", "process": {"pid": 5}, "started_ms": 1_500}),
        json!({"state": "queued", "env_set": {"VAI_JOB_ID": "5"}}),
        json!({"state": "running", "env_set": {"VAI_JOB_ID": "5"}}),
        json!({"state": "cancelled", "ended_ms": 2_000, "env_set": {"VAI_JOB_ID": "5"}}),
        json!({"state": "running", "started_ms": 1_500}),
        json!({"state": "succeeded"}),
        json!({"state": "succeeded", "ended_ms": 2_000, "exit": {"signal": 9}}),
        json!({"state": "lost", "ended_ms": 2_000, "exit": {"code": 1}}),
    ];
    for changes in contradictions {
        let mut value = serde_json::to_value(record()).unwrap();
        value
            .as_object_mut()
            .unwrap()
            .extend(changes.as_object().unwrap().clone());
        assert!(
            serde_json::from_value::<JobRecord>(value).is_err(),
            "{changes}"
        );
    }
}

#[test]
fn a_record_moves_only_along_legal_transitions() {
    let mut queued = record();
    assert!(
        queued
            .end(JobState::Succeeded, 1, Some(Exit::Code(0)))
            .is_err()
    );
    assert!(
        queued
            .record_spawn(1, Process::new(5, None).unwrap(), BTreeMap::new())
            .is_err()
    );
    assert!(queued.requeue(None).is_err());
    assert_eq!(queued, record(), "a refused transition changes nothing");

    queued.mark_running().unwrap();
    assert!(
        queued
            .end(JobState::Succeeded, 2, Some(Exit::Signal(9)))
            .is_err(),
        "a succeeded job exited with status 0"
    );
    assert!(queued.end(JobState::Lost, 2, Some(Exit::Code(0))).is_err());
    assert!(queued.end(JobState::Running, 2, None).is_err());
    queued.end(JobState::Cancelled, 2, None).unwrap();
    assert!(queued.mark_running().is_err(), "a final job stays final");
}

// Provenance

const HASH: &str = "1ec1c26b50d5d3c58d9583181af8076655fe00756bf7285940ba3670f99fcba0";

fn provenance(checkout: GitRecord) -> Provenance {
    Provenance::new(BTreeMap::from([
        ("PATH".to_owned(), EnvEntry::Value("/bin".to_owned())),
        ("MY_TOKEN".to_owned(), EnvEntry::sha256(HASH).unwrap()),
    ]))
    .with_checkout(checkout)
}

#[test]
fn provenance_round_trips_through_submit_and_the_record() {
    let dirty = provenance(GitRecord::dirty("abc123", "diff --git", true));
    let submit =
        Submit::new(argv(&["true"]), PathBuf::from("/work")).with_provenance(dirty.clone());
    let value = round_trip(&Request::Submit(submit.clone()));
    assert_eq!(
        value["provenance"]["env"],
        json!({"PATH": {"value": "/bin"}, "MY_TOKEN": {"sha256": HASH}})
    );
    assert_eq!(
        value["provenance"]["checkout_at_submission"],
        json!({"commit": "abc123", "dirty": true, "diff": "diff --git", "truncated": true})
    );

    let record = JobRecord::queued(JobId::new(1), &submit, 0);
    assert_eq!(record.provenance(), Some(&dirty));
    let back: JobRecord = serde_json::from_value(serde_json::to_value(&record).unwrap()).unwrap();
    assert_eq!(back, record);

    let clean = GitRecord::clean("abc123");
    let value = serde_json::to_value(provenance(clean)).unwrap();
    assert_eq!(
        value["checkout_at_submission"],
        json!({"commit": "abc123", "dirty": false})
    );
}

#[test]
fn a_submit_without_provenance_is_accepted() {
    let submit = Submit::new(argv(&["true"]), PathBuf::from("/"));
    let mut value = serde_json::to_value(Request::Submit(submit)).unwrap();
    value.as_object_mut().unwrap().remove("provenance");
    let Request::Submit(back) = serde_json::from_value(value).unwrap() else {
        panic!("a submit");
    };
    assert_eq!(back.provenance(), None);
}

#[test]
fn malformed_provenance_is_refused() {
    assert_eq!(
        EnvEntry::sha256("ABC"),
        Err(ParseError::Sha256("ABC".to_owned()))
    );
    assert!(serde_json::from_value::<EnvEntry>(json!({"sha256": "abc"})).is_err());
    let upper = HASH.to_uppercase();
    assert!(serde_json::from_value::<EnvEntry>(json!({"sha256": upper})).is_err());
    for git in [
        json!({"commit": "", "dirty": false}),
        json!({"commit": "a", "dirty": false, "diff": "x"}),
        json!({"commit": "a", "dirty": true, "truncated": true}),
    ] {
        assert!(serde_json::from_value::<GitRecord>(git).is_err());
    }
}

#[test]
fn a_requeue_records_the_hashed_variables_that_changed() {
    let other = "0".repeat(64);
    let entries = |token: &str, extra: Option<&str>| {
        let mut env = BTreeMap::from([
            ("PATH".to_owned(), EnvEntry::Value("/new".to_owned())),
            ("MY_TOKEN".to_owned(), EnvEntry::sha256(token).unwrap()),
            ("SAME".to_owned(), EnvEntry::sha256(HASH).unwrap()),
            // Hashed at submission, stored in full now: the allowlist changed.
            ("SWITCHED".to_owned(), EnvEntry::Value("v".to_owned())),
        ]);
        if let Some(hash) = extra {
            env.insert("ADDED".to_owned(), EnvEntry::sha256(hash).unwrap());
        }
        Provenance::new(env)
    };
    let submit = Submit::new(argv(&["true"]), PathBuf::from("/")).with_provenance(Provenance::new(
        BTreeMap::from([
            ("PATH".to_owned(), EnvEntry::Value("/old".to_owned())),
            ("MY_TOKEN".to_owned(), EnvEntry::sha256(HASH).unwrap()),
            ("SAME".to_owned(), EnvEntry::sha256(HASH).unwrap()),
            ("GONE".to_owned(), EnvEntry::sha256(HASH).unwrap()),
            ("SWITCHED".to_owned(), EnvEntry::sha256(HASH).unwrap()),
        ]),
    ));
    let mut record = JobRecord::queued(JobId::new(1), &submit, 0);
    record.mark_stale().unwrap();
    record
        .requeue(Some(&entries(&other, Some(&other))))
        .unwrap();
    assert_eq!(
        record.provenance().unwrap().resubmit_changed(),
        ["ADDED", "GONE", "MY_TOKEN"],
        "a variable whose representation changed is not listed"
    );

    record.mark_stale().unwrap();
    record.requeue(None).unwrap();
    assert!(
        record.provenance().unwrap().resubmit_changed().is_empty(),
        "a resubmission that says nothing about its environment reports no change"
    );
}

#[test]
fn a_reaped_record_round_trips_its_rusage() {
    let mut record = record();
    record.mark_running().unwrap();
    record
        .record_spawn(2_000, Process::new(123, None).unwrap(), BTreeMap::new())
        .unwrap();
    let usage = Rusage::new(4096, 1_500, 250);
    record
        .end_with_usage(JobState::Succeeded, 3_000, Some(Exit::Code(0)), Some(usage))
        .unwrap();

    let value = serde_json::to_value(&record).unwrap();
    assert_eq!(
        value["rusage"],
        json!({"max_rss_bytes": 4096, "user_us": 1500, "system_us": 250})
    );
    let back: JobRecord = serde_json::from_value(value).unwrap();
    assert_eq!(back, record);
    assert_eq!(back.rusage(), Some(usage));
}

#[test]
fn a_record_refuses_a_rusage_its_state_cannot_have() {
    let usage = Rusage::new(1, 2, 3);
    let mut queued = record();
    assert!(
        queued
            .end_with_usage(JobState::Cancelled, 1, None, Some(usage))
            .is_err(),
        "a job that never spawned has no usage"
    );
    queued.mark_running().unwrap();
    assert!(
        queued
            .end_with_usage(JobState::Failed, 2, None, Some(usage))
            .is_err(),
        "nor one that was running but not spawned"
    );
    queued
        .record_spawn(1, Process::new(5, None).unwrap(), BTreeMap::new())
        .unwrap();
    assert!(
        queued
            .end_with_usage(JobState::Lost, 2, None, Some(usage))
            .is_err()
    );

    let mut value = serde_json::to_value(record()).unwrap();
    value["rusage"] = json!({"max_rss_bytes": 1, "user_us": 2, "system_us": 3});
    assert!(
        serde_json::from_value::<JobRecord>(value).is_err(),
        "a queued record carries no rusage"
    );
}

fn with_checkout() -> JobRecord {
    let submit = Submit::new(argv(&["true"]), PathBuf::from("/work"))
        .with_provenance(provenance(GitRecord::clean("abc123")));
    JobRecord::queued(JobId::new(1), &submit, 0)
}

#[test]
fn the_checkout_check_round_trips_and_is_set_once_before_the_spawn() {
    let mut record = with_checkout();
    assert_eq!(record.checkout_changed_before_start(), None);
    assert!(
        record.record_checkout_check(true).is_err(),
        "a queued job is not checked"
    );
    record.mark_running().unwrap();
    record.record_checkout_check(true).unwrap();
    assert_eq!(record.checkout_changed_before_start(), Some(true));
    assert!(record.record_checkout_check(false).is_err(), "only once");

    let value = serde_json::to_value(&record).unwrap();
    assert_eq!(value["checkout_changed_before_start"], true);
    let back: JobRecord = serde_json::from_value(value).unwrap();
    assert_eq!(back, record);

    record
        .record_spawn(1, Process::new(5, None).unwrap(), BTreeMap::new())
        .unwrap();
    let mut other = with_checkout();
    other.mark_running().unwrap();
    other
        .record_spawn(1, Process::new(5, None).unwrap(), BTreeMap::new())
        .unwrap();
    assert!(
        other.record_checkout_check(false).is_err(),
        "after the spawn it is too late"
    );
}

#[test]
fn a_job_without_a_checkout_is_never_checked() {
    let mut record = record();
    record.mark_running().unwrap();
    assert!(record.record_checkout_check(false).is_err());
    assert_eq!(record.checkout_changed_before_start(), None);
}

#[test]
fn the_checkout_check_is_refused_on_a_job_that_did_not_start_or_has_no_checkout() {
    let mut value = serde_json::to_value(with_checkout()).unwrap();
    value["checkout_changed_before_start"] = json!(false);
    assert!(
        serde_json::from_value::<JobRecord>(value).is_err(),
        "queued"
    );

    let mut value = serde_json::to_value(record()).unwrap();
    value["state"] = json!("running");
    value["checkout_changed_before_start"] = json!(false);
    assert!(
        serde_json::from_value::<JobRecord>(value).is_err(),
        "no checkout at submission"
    );
}

#[test]
fn a_requeue_replaces_the_checkout_at_submission() {
    let mut record = with_checkout();
    record.mark_stale().unwrap();
    let again = provenance(GitRecord::clean("def456"));
    record.requeue(Some(&again)).unwrap();
    assert_eq!(
        record.provenance().unwrap().checkout_at_submission(),
        again.checkout_at_submission()
    );

    record.mark_stale().unwrap();
    record.requeue(None).unwrap();
    assert_eq!(
        record
            .provenance()
            .unwrap()
            .checkout_at_submission()
            .map(GitRecord::commit),
        Some("def456"),
        "without a recapture the checkout stays"
    );
}
