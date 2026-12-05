use std::num::NonZeroU32;

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::json;
use vai_daemon::{Cancellation, End, State, StateError, schedule};
use vai_proto::{Argv, Exit, JobId, JobRecord, JobState, Process, Submit, SweepName, Target};

fn cpus(n: u32) -> NonZeroU32 {
    NonZeroU32::new(n).unwrap()
}

fn request(n: u32) -> Submit {
    let argv = Argv::new(vec!["true".to_owned()]).unwrap();
    Submit::new(argv, PathBuf::from("/"))
        .with_cpus(cpus(n))
        .with_env(BTreeMap::from([("A".to_owned(), "1".to_owned())]))
}

fn submit(state: &mut State, n: u32) -> Result<JobId, StateError> {
    state.submit(&request(n), 0)
}

fn state(capacity: u32) -> State {
    State::new(cpus(capacity))
}

fn started(state: &mut State) -> Vec<u64> {
    schedule(state)
        .iter()
        .map(|start| start.id().get())
        .collect()
}

fn job_state(state: &State, id: JobId) -> JobState {
    state.job(id).unwrap().state()
}

#[test]
fn ids_count_from_one() {
    let mut state = state(4);
    assert_eq!(submit(&mut state, 1), Ok(JobId::new(1)));
    assert_eq!(submit(&mut state, 1), Ok(JobId::new(2)));
}

#[test]
fn a_job_that_fits_starts_and_reserves_its_cpus() {
    let mut state = state(4);
    let id = submit(&mut state, 3).unwrap();

    let starts = schedule(&mut state);

    assert_eq!(starts.len(), 1);
    assert_eq!((starts[0].id(), starts[0].cpus()), (id, cpus(3)));
    assert_eq!(job_state(&state, id), JobState::Running);
    assert_eq!(state.free_cpus(), 1);
    assert!(schedule(&mut state).is_empty(), "a job starts once");
}

#[test]
fn a_job_that_does_not_fit_waits() {
    let mut state = state(4);
    submit(&mut state, 4).unwrap();
    let second = submit(&mut state, 4).unwrap();

    assert_eq!(started(&mut state), [1]);
    assert_eq!(job_state(&state, second), JobState::Queued);
    assert_eq!(state.free_cpus(), 0);
}

#[test]
fn jobs_that_fit_start_in_submit_order() {
    let mut state = state(4);
    for _ in 0..6 {
        submit(&mut state, 1).unwrap();
    }
    assert_eq!(started(&mut state), [1, 2, 3, 4]);
}

#[test]
fn a_smaller_later_job_backfills_past_a_larger_waiting_one() {
    let mut state = state(4);
    submit(&mut state, 3).unwrap();
    submit(&mut state, 2).unwrap();
    submit(&mut state, 1).unwrap();

    assert_eq!(started(&mut state), [1, 3]);
    assert_eq!(job_state(&state, JobId::new(2)), JobState::Queued);
}

#[test]
fn finishing_a_job_frees_its_cpus_for_the_next_pass() {
    let mut state = state(4);
    let first = submit(&mut state, 4).unwrap();
    let second = submit(&mut state, 2).unwrap();
    assert_eq!(started(&mut state), [1]);

    state
        .finish(first, End::Succeeded, Some(Exit::Code(0)), None, 0)
        .unwrap();

    assert_eq!(job_state(&state, first), JobState::Succeeded);
    assert_eq!(state.free_cpus(), 4);
    assert_eq!(started(&mut state), [second.get()]);
    assert_eq!(state.free_cpus(), 2);
}

#[test]
fn every_end_is_final() {
    for end in [End::Succeeded, End::Failed, End::Cancelled, End::Lost] {
        assert!(JobState::from(end).is_final(), "{end:?}");
    }
}

#[test]
fn a_job_larger_than_the_budget_is_refused() {
    let mut state = state(4);
    assert_eq!(
        submit(&mut state, 5),
        Err(StateError::TooLarge {
            cpus: cpus(5),
            capacity: cpus(4)
        })
    );
    assert_eq!(
        StateError::TooLarge {
            cpus: cpus(5),
            capacity: cpus(4)
        }
        .to_string(),
        "the job needs 5 CPUs but the budget is 4"
    );
}

#[test]
fn only_a_job_holding_a_reservation_can_finish() {
    let mut state = state(4);
    let queued = submit(&mut state, 1).unwrap();
    assert_eq!(
        state.finish(queued, End::Failed, None, None, 0),
        Err(StateError::NotRunning {
            id: queued,
            state: JobState::Queued
        })
    );

    schedule(&mut state);
    state.finish(queued, End::Failed, None, None, 0).unwrap();
    assert!(matches!(
        state.finish(queued, End::Failed, None, None, 0),
        Err(StateError::NotRunning { .. })
    ));
    assert_eq!(state.free_cpus(), 4, "a reservation is released once");

    assert_eq!(
        state.finish(JobId::new(99), End::Failed, None, None, 0),
        Err(StateError::UnknownJob(JobId::new(99)))
    );
}

// Cancelling

#[test]
fn a_queued_job_is_cancelled_at_once_and_never_starts() {
    let mut state = state(4);
    let id = submit(&mut state, 1).unwrap();

    assert_eq!(state.cancel(id, 5), Ok(Cancellation::Cancelled));

    let job = state.job(id).unwrap();
    assert_eq!(job.state(), JobState::Cancelled);
    assert_eq!(job.record().ended_ms(), Some(5));
    assert!(job.env().is_none(), "the environment is dropped");
    assert!(schedule(&mut state).is_empty());
    assert_eq!(state.cancel(id, 6), Ok(Cancellation::AlreadyFinal));
}

// Pausing

#[test]
fn a_paused_job_is_never_scheduled() {
    let mut state = state(4);
    let id = submit(&mut state, 1).unwrap();

    state.pause(id).unwrap();

    assert_eq!(job_state(&state, id), JobState::Paused);
    assert!(schedule(&mut state).is_empty());
    assert_eq!(state.free_cpus(), 4);
}

#[test]
fn a_resumed_job_goes_back_ahead_of_later_jobs() {
    let mut state = state(1);
    let first = submit(&mut state, 1).unwrap();
    let second = submit(&mut state, 1).unwrap();
    state.pause(first).unwrap();
    let third = submit(&mut state, 1).unwrap();
    assert_eq!(started(&mut state), [second.get()]);
    state
        .finish(second, End::Succeeded, Some(Exit::Code(0)), None, 1)
        .unwrap();

    state.resume(first).unwrap();

    assert_eq!(job_state(&state, first), JobState::Queued);
    assert_eq!(started(&mut state), [first.get()]);
    state
        .finish(first, End::Succeeded, Some(Exit::Code(0)), None, 2)
        .unwrap();
    assert_eq!(started(&mut state), [third.get()]);
}

#[test]
fn only_queued_jobs_can_be_paused_and_only_paused_ones_resumed() {
    let mut state = state(1);
    let running = submit(&mut state, 1).unwrap();
    let queued = submit(&mut state, 1).unwrap();
    let cancelled = submit(&mut state, 1).unwrap();
    state.cancel(cancelled, 0).unwrap();
    started(&mut state);
    state.pause(queued).unwrap();

    for (id, job_state) in [
        (running, JobState::Running),
        (queued, JobState::Paused),
        (cancelled, JobState::Cancelled),
    ] {
        let error = StateError::NotQueued {
            id,
            state: job_state,
        };
        assert_eq!(state.pause(id), Err(error.clone()), "{id}");
        assert_eq!(state.check_pause(id), Err(error));
    }
    for (id, job_state) in [
        (running, JobState::Running),
        (cancelled, JobState::Cancelled),
    ] {
        let error = StateError::NotPaused {
            id,
            state: job_state,
        };
        assert_eq!(state.resume(id), Err(error.clone()), "{id}");
        assert_eq!(state.check_resume(id), Err(error));
    }
    let unknown = JobId::new(99);
    assert_eq!(state.pause(unknown), Err(StateError::UnknownJob(unknown)));
    assert_eq!(state.resume(unknown), Err(StateError::UnknownJob(unknown)));
    assert_eq!(job_state(&state, running), JobState::Running);
    assert_eq!(state.free_cpus(), 0, "pausing never touches a reservation");
}

#[test]
fn a_paused_job_can_be_cancelled() {
    let mut state = state(4);
    let id = submit(&mut state, 1).unwrap();
    state.pause(id).unwrap();

    assert_eq!(state.cancel(id, 5), Ok(Cancellation::Cancelled));

    assert_eq!(job_state(&state, id), JobState::Cancelled);
    assert!(state.resume(id).is_err());
    assert!(schedule(&mut state).is_empty());
}

#[test]
fn a_running_job_keeps_its_cpus_until_its_process_ends() {
    let mut state = state(4);
    let id = submit(&mut state, 4).unwrap();
    schedule(&mut state);
    let process = process(42, 7);
    state.spawned(id, process, BTreeMap::new(), 3).unwrap();
    assert_eq!(state.job(id).unwrap().record().started_ms(), Some(3));

    assert_eq!(state.cancel(id, 4), Ok(Cancellation::Signal(Some(process))));
    assert_eq!(job_state(&state, id), JobState::Running);
    assert_eq!(state.free_cpus(), 0);

    state
        .finish(id, End::Cancelled, Some(Exit::Signal(15)), None, 5)
        .unwrap();
    assert_eq!(job_state(&state, id), JobState::Cancelled);
    assert_eq!(
        state.job(id).unwrap().record().exit(),
        Some(Exit::Signal(15))
    );
    assert_eq!(state.free_cpus(), 4);
}

#[test]
fn cancelling_or_spawning_an_unknown_job_is_an_error() {
    let mut state = state(4);
    let missing = JobId::new(9);
    assert_eq!(
        state.cancel(missing, 0),
        Err(StateError::UnknownJob(missing))
    );
    let id = submit(&mut state, 1).unwrap();
    assert_eq!(
        state.spawned(id, process(1, 1), BTreeMap::new(), 0),
        Err(StateError::NotRunning {
            id,
            state: JobState::Queued
        })
    );
}

// Listing and targets

#[test]
fn listing_puts_stale_jobs_first_and_filters_by_session() {
    let mut records = Vec::new();
    for (id, session, job_state) in [
        (1, "a", JobState::Succeeded),
        (2, "b", JobState::Queued),
        (3, "a", JobState::Queued),
    ] {
        let submit = request(1).with_session(session);
        records.push(record_in(JobId::new(id), &submit, job_state, None));
    }
    let (state, _) = State::restore(cpus(4), [], records, JobId::new(1), 0, |_| true);

    let ids = |records: Vec<&JobRecord>| records.iter().map(|r| r.id().get()).collect::<Vec<_>>();
    assert_eq!(ids(state.list(None)), [2, 3, 1]);
    assert_eq!(ids(state.list(Some("a"))), [3, 1]);
    assert!(state.list(Some("c")).is_empty());
}

#[test]
fn targets_resolve_to_known_jobs_only() {
    let mut state = state(4);
    let id = submit(&mut state, 1).unwrap();
    assert_eq!(state.resolve(&Target::Job(id)), Ok(vec![id]));
    for text in ["7", "grid", "grid.0"] {
        let target: Target = text.parse().unwrap();
        assert_eq!(
            state.resolve(&target),
            Err(StateError::UnknownTarget(target.clone())),
            "{text}"
        );
    }
}

// Restoring after the daemon died

fn record(id: u64, n: u32, job_state: JobState, process: Option<Process>) -> JobRecord {
    record_in(JobId::new(id), &request(n), job_state, process)
}

#[test]
fn restoring_orphans_live_jobs_loses_dead_ones_and_stales_queued_ones() {
    let alive = process(10, 1);
    let dead = process(11, 1);
    let records = [
        record(1, 3, JobState::Running, Some(alive)),
        record(2, 1, JobState::Running, Some(dead)),
        record(3, 1, JobState::Queued, None),
        record(4, 1, JobState::Paused, None),
        record(5, 1, JobState::Succeeded, None),
    ];

    let (state, changed) = State::restore(cpus(4), [], records, JobId::new(3), 9, |process| {
        *process == alive
    });

    let states: Vec<_> = state.jobs().map(|job| job.state()).collect();
    assert_eq!(
        states,
        [
            JobState::Orphaned,
            JobState::Lost,
            JobState::Stale,
            JobState::Stale,
            JobState::Succeeded
        ]
    );
    assert_eq!(changed, [1, 2, 3, 4].map(JobId::new));
    assert_eq!(state.free_cpus(), 1, "the orphan keeps its reservation");
    assert_eq!(
        state.job(JobId::new(2)).unwrap().record().ended_ms(),
        Some(9)
    );
    assert_eq!(state.next_id(), JobId::new(6), "ids are never reused");
    assert!(state.jobs().all(|job| job.env().is_none()));
}

#[test]
fn a_fresh_job_waits_for_an_orphan_and_starts_once_it_is_lost() {
    let orphan = process(10, 1);
    let records = [record(1, 4, JobState::Running, Some(orphan))];
    let (mut state, _) = State::restore(cpus(4), [], records, JobId::new(2), 0, |_| true);
    let fresh = submit(&mut state, 4).unwrap();
    assert_eq!(fresh, JobId::new(2));

    assert!(schedule(&mut state).is_empty());

    state
        .finish(JobId::new(1), End::Lost, None, None, 1)
        .unwrap();
    assert_eq!(job_state(&state, JobId::new(1)), JobState::Lost);
    assert_eq!(started(&mut state), [2]);
}

#[test]
fn orphans_over_a_smaller_budget_block_everything_until_they_end() {
    let records = [record(1, 8, JobState::Running, Some(process(10, 1)))];
    let (mut state, _) = State::restore(cpus(4), [], records, JobId::new(2), 0, |_| true);
    assert_eq!(state.free_cpus(), 0);
    submit(&mut state, 1).unwrap();
    assert!(schedule(&mut state).is_empty());
    state
        .finish(JobId::new(1), End::Lost, None, None, 1)
        .unwrap();
    assert_eq!(started(&mut state), [2]);
}

#[test]
fn a_stale_job_is_queued_again_with_its_new_environment() {
    let records = [record(1, 2, JobState::Queued, None)];
    let (mut state, _) = State::restore(cpus(4), [], records, JobId::new(2), 0, |_| true);
    let id = JobId::new(1);
    let env = BTreeMap::from([("B".to_owned(), "2".to_owned())]);

    state.resubmit(id, env.clone(), None).unwrap();

    assert_eq!(job_state(&state, id), JobState::Queued);
    assert_eq!(state.job(id).unwrap().env(), Some(&env));
    assert_eq!(started(&mut state), [1]);
    assert_eq!(
        state.resubmit(id, env, None),
        Err(StateError::NotStale {
            id,
            state: JobState::Running
        })
    );
}

#[test]
fn a_stale_job_larger_than_a_shrunk_budget_cannot_be_resubmitted() {
    let records = [record(1, 8, JobState::Queued, None)];
    let (mut state, _) = State::restore(cpus(4), [], records, JobId::new(2), 0, |_| true);
    assert_eq!(
        state.resubmit(JobId::new(1), BTreeMap::new(), None),
        Err(StateError::TooLarge {
            cpus: cpus(8),
            capacity: cpus(4)
        })
    );
}

fn process(pid: u32, start_time: u64) -> Process {
    Process::new(pid, Some(start_time)).unwrap()
}

/// A record in any `job_state`, built as it would be read back from disk.
fn record_in(
    id: JobId,
    submit: &Submit,
    job_state: JobState,
    process: Option<Process>,
) -> JobRecord {
    let mut value = serde_json::to_value(JobRecord::queued(id, submit, 0)).unwrap();
    value["state"] = json!(job_state.as_str());
    if let Some(process) = process {
        value["started_ms"] = json!(1);
        value["process"] = serde_json::to_value(process).unwrap();
    }
    if job_state.is_final() {
        value["ended_ms"] = json!(2);
    }
    if job_state == JobState::Succeeded {
        value["exit"] = json!({"code": 0});
    }
    serde_json::from_value(value).unwrap()
}

#[test]
fn a_running_record_without_a_process_is_lost() {
    let records = [record(1, 2, JobState::Running, None)];

    let (state, changed) = State::restore(cpus(4), [], records, JobId::new(2), 9, |_| true);

    assert_eq!(job_state(&state, JobId::new(1)), JobState::Lost);
    assert_eq!(changed, [JobId::new(1)]);
    assert_eq!(state.free_cpus(), 4);
}

#[test]
fn restoring_the_same_job_twice_reserves_its_cpus_once() {
    let orphan = process(10, 1);
    let records = [
        record(1, 3, JobState::Running, Some(orphan)),
        record(1, 3, JobState::Running, Some(orphan)),
    ];

    let (state, _) = State::restore(cpus(4), [], records, JobId::new(2), 0, |_| true);

    assert_eq!(state.jobs().count(), 1);
    assert_eq!(state.free_cpus(), 1);
}

#[test]
fn ids_are_never_reused_even_when_the_stored_next_id_is_behind() {
    let records = [5, 2].map(|id| record(id, 1, JobState::Succeeded, None));

    let (mut state, _) = State::restore(cpus(4), [], records, JobId::new(1), 0, |_| true);

    assert_eq!(submit(&mut state, 1), Ok(JobId::new(6)));
}

#[test]
fn the_last_id_is_never_handed_out() {
    let (mut state, _) = State::restore(cpus(4), [], [], JobId::new(u64::MAX), 0, |_| true);

    assert_eq!(submit(&mut state, 1), Err(StateError::IdsExhausted));
    assert_eq!(state.jobs().count(), 0);
}

#[test]
fn resubmitting_is_refused_before_anything_changes_when_a_job_no_longer_fits() {
    let records = [
        record(1, 1, JobState::Stale, None),
        record(2, 8, JobState::Stale, None),
    ];
    let (state, _) = State::restore(cpus(4), [], records, JobId::new(3), 0, |_| true);

    assert_eq!(state.check_resubmit(JobId::new(1)), Ok(()));
    assert_eq!(
        state.check_resubmit(JobId::new(2)),
        Err(StateError::TooLarge {
            cpus: cpus(8),
            capacity: cpus(4)
        })
    );
    assert_eq!(job_state(&state, JobId::new(1)), JobState::Stale);
}

// Sweeps

fn name(text: &str) -> SweepName {
    text.parse().unwrap()
}

fn submit_sweep(state: &mut State, sweep: &str, max: u32, jobs: usize) -> Vec<JobId> {
    let submits = vec![request(1); jobs];
    state
        .submit_sweep(&name(sweep), cpus(max), &submits, 0)
        .unwrap()
}

#[test]
fn a_sweep_runs_at_most_max_running_jobs_at_once() {
    let mut state = state(4);
    let ids = submit_sweep(&mut state, "grid", 2, 5);

    assert_eq!(started(&mut state), [1, 2]);
    assert!(schedule(&mut state).is_empty(), "the cap holds");
    assert_eq!(state.free_cpus(), 2);

    state
        .finish(ids[0], End::Succeeded, Some(Exit::Code(0)), None, 1)
        .unwrap();
    assert_eq!(started(&mut state), [3]);
    assert!(schedule(&mut state).is_empty());
}

#[test]
fn a_capped_sweep_does_not_block_later_jobs() {
    let mut state = state(4);
    submit_sweep(&mut state, "grid", 1, 3);
    let other = submit(&mut state, 1).unwrap();

    assert_eq!(started(&mut state), [1, other.get()]);
}

#[test]
fn cancelling_a_running_sweep_job_frees_its_slot_once_it_ends() {
    let mut state = state(4);
    let ids = submit_sweep(&mut state, "grid", 1, 2);
    assert_eq!(started(&mut state), [1]);

    assert!(matches!(
        state.cancel(ids[0], 1),
        Ok(Cancellation::Signal(_))
    ));
    assert!(
        schedule(&mut state).is_empty(),
        "the slot is held until it ends"
    );

    state.finish(ids[0], End::Cancelled, None, None, 2).unwrap();
    assert_eq!(started(&mut state), [2]);
}

#[test]
fn cancelling_a_queued_sweep_job_does_not_change_the_cap() {
    let mut state = state(4);
    let ids = submit_sweep(&mut state, "grid", 1, 3);
    assert_eq!(started(&mut state), [1]);
    state.cancel(ids[1], 1).unwrap();
    state
        .finish(ids[0], End::Succeeded, Some(Exit::Code(0)), None, 2)
        .unwrap();
    assert_eq!(started(&mut state), [3]);
}

#[test]
fn a_sweep_job_larger_than_the_budget_is_refused_and_nothing_is_queued() {
    let mut state = state(2);
    let submits = [request(1), request(3)];
    assert_eq!(
        state.submit_sweep(&name("grid"), cpus(1), &submits, 0),
        Err(StateError::TooLarge {
            cpus: cpus(3),
            capacity: cpus(2)
        })
    );
    assert_eq!(state.jobs().count(), 0);
    assert_eq!(state.next_id(), JobId::new(1));
}

#[test]
fn a_sweep_needs_a_new_name_and_at_least_one_job() {
    let mut state = state(2);
    assert_eq!(
        state.submit_sweep(&name("grid"), cpus(1), &[], 0),
        Err(StateError::EmptySweep)
    );
    submit_sweep(&mut state, "grid", 1, 1);
    assert_eq!(
        state.submit_sweep(&name("grid"), cpus(1), &[request(1)], 0),
        Err(StateError::SweepExists(name("grid")))
    );
}

#[test]
fn sweep_targets_resolve_by_index_from_zero() {
    let mut state = state(4);
    let ids = submit_sweep(&mut state, "grid", 2, 3);
    let single = submit(&mut state, 1).unwrap();

    let record = state.job(ids[1]).unwrap().record();
    assert_eq!(
        (record.sweep(), record.index()),
        (Some(&name("grid")), Some(1))
    );
    assert!(state.job(single).unwrap().record().sweep().is_none());

    let resolve = |text: &str| state.resolve(&text.parse().unwrap());
    assert_eq!(resolve("grid"), Ok(ids.clone()));
    assert_eq!(resolve("grid.0"), Ok(vec![ids[0]]));
    assert_eq!(resolve("grid.2"), Ok(vec![ids[2]]));
    assert!(resolve("grid.3").is_err());
    assert!(resolve("nope").is_err());
}

fn sweep_record(id: u64, index: usize, job_state: JobState, process: Option<Process>) -> JobRecord {
    let mut value = serde_json::to_value(record(id, 1, job_state, process)).unwrap();
    value["sweep"] = json!("grid");
    value["index"] = json!(index);
    serde_json::from_value(value).unwrap()
}

#[test]
fn restoring_counts_an_orphaned_sweep_job_against_the_cap() {
    let records = [
        sweep_record(1, 0, JobState::Running, Some(process(10, 1))),
        sweep_record(2, 1, JobState::Stale, None),
        sweep_record(3, 2, JobState::Stale, None),
    ];
    let sweeps = [(name("grid"), cpus(1))];
    let (mut state, _) = State::restore(cpus(4), sweeps, records, JobId::new(4), 0, |_| true);
    assert_eq!(job_state(&state, JobId::new(1)), JobState::Orphaned);

    state
        .resubmit(JobId::new(2), BTreeMap::new(), None)
        .unwrap();
    state
        .resubmit(JobId::new(3), BTreeMap::new(), None)
        .unwrap();
    assert!(
        schedule(&mut state).is_empty(),
        "the orphan holds the only slot"
    );

    state
        .finish(JobId::new(1), End::Lost, None, None, 1)
        .unwrap();
    assert_eq!(started(&mut state), [2]);
    assert_eq!(
        state.resolve(&Target::Sweep(name("grid"))).unwrap().len(),
        3
    );
}

#[test]
fn restoring_a_sweep_without_a_stored_cap_leaves_it_uncapped() {
    let records = [
        sweep_record(1, 0, JobState::Stale, None),
        sweep_record(2, 1, JobState::Stale, None),
    ];
    let (mut state, _) = State::restore(cpus(4), [], records, JobId::new(3), 0, |_| true);
    state
        .resubmit(JobId::new(1), BTreeMap::new(), None)
        .unwrap();
    state
        .resubmit(JobId::new(2), BTreeMap::new(), None)
        .unwrap();
    assert_eq!(started(&mut state), [1, 2]);
}

#[test]
fn restoring_the_same_sweep_job_twice_counts_it_once() {
    let records = [
        sweep_record(1, 0, JobState::Running, Some(process(10, 1))),
        sweep_record(1, 0, JobState::Running, Some(process(10, 1))),
        sweep_record(2, 1, JobState::Stale, None),
    ];
    let sweeps = [(name("grid"), cpus(1))];
    let (mut state, _) = State::restore(cpus(4), sweeps, records, JobId::new(3), 0, |_| true);
    state
        .resubmit(JobId::new(2), BTreeMap::new(), None)
        .unwrap();

    state
        .finish(JobId::new(1), End::Lost, None, None, 1)
        .unwrap();
    assert_eq!(started(&mut state), [2]);
}

// Cleaning

#[test]
fn finished_jobs_are_forgotten_and_their_ids_are_not_reused() {
    let mut state = state(4);
    let done = submit(&mut state, 1).unwrap();
    let kept = submit(&mut state, 1).unwrap();
    started(&mut state);
    state
        .finish(done, End::Succeeded, Some(Exit::Code(0)), None, 10)
        .unwrap();

    assert_eq!(state.finished(None, 20), [done]);
    state.forget(&[done]).unwrap();

    assert!(state.job(done).is_none());
    assert_eq!(job_state(&state, kept), JobState::Running);
    assert_eq!(submit(&mut state, 1).unwrap().get(), 3);
}

#[test]
fn only_final_jobs_can_be_forgotten_and_a_refusal_forgets_nothing() {
    let mut state = state(1);
    let running = submit(&mut state, 1).unwrap();
    let queued = submit(&mut state, 1).unwrap();
    let cancelled = submit(&mut state, 1).unwrap();
    started(&mut state);
    state.cancel(cancelled, 5).unwrap();

    assert_eq!(state.finished(None, 20), [cancelled]);
    assert_eq!(
        state.forget(&[cancelled, running]),
        Err(StateError::NotFinal {
            id: running,
            state: JobState::Running
        })
    );
    assert_eq!(
        state.forget(&[queued]),
        Err(StateError::NotFinal {
            id: queued,
            state: JobState::Queued
        })
    );
    assert!(state.job(cancelled).is_some(), "nothing was forgotten");
    assert_eq!(
        state.forget(&[JobId::new(9)]),
        Err(StateError::UnknownJob(JobId::new(9)))
    );
}

#[test]
fn stale_and_orphaned_jobs_are_not_finished() {
    let queued = record(1, 1, JobState::Queued, None);
    let running = record(2, 1, JobState::Running, Some(process(10, 1)));
    let lost = record(3, 1, JobState::Running, Some(process(11, 1)));
    let (state, _) = State::restore(
        cpus(4),
        [],
        [queued, running, lost],
        JobId::new(4),
        100,
        |process| process.pid() == 10,
    );

    assert_eq!(job_state(&state, JobId::new(1)), JobState::Stale);
    assert_eq!(job_state(&state, JobId::new(2)), JobState::Orphaned);
    assert_eq!(state.finished(None, 100), [JobId::new(3)]);
}

#[test]
fn older_than_compares_with_the_end_time() {
    let mut state = state(4);
    let old = submit(&mut state, 1).unwrap();
    let recent = submit(&mut state, 1).unwrap();
    started(&mut state);
    state.finish(old, End::Failed, None, None, 1_000).unwrap();
    state
        .finish(recent, End::Succeeded, Some(Exit::Code(0)), None, 9_000)
        .unwrap();

    assert_eq!(state.finished(Some(5_000), 10_000), [old]);
    assert_eq!(state.finished(Some(1_000), 10_000), [old, recent]);
    assert_eq!(state.finished(Some(0), 10_000), [old, recent]);
    assert_eq!(state.finished(Some(100_000), 10_000), []);
}

#[test]
fn forgetting_the_last_job_of_a_sweep_forgets_the_sweep() {
    let mut state = state(4);
    let ids = submit_sweep(&mut state, "grid", 2, 2);
    started(&mut state);
    for id in &ids {
        state
            .finish(*id, End::Succeeded, Some(Exit::Code(0)), None, 5)
            .unwrap();
    }

    state.forget(&ids[..1]).unwrap();
    let grid = Target::Sweep(name("grid"));
    assert_eq!(state.resolve(&grid), Ok(vec![ids[1]]));
    assert!(state.resolve(&"grid.0".parse().unwrap()).is_err());

    state.forget(&ids[1..]).unwrap();
    assert_eq!(state.resolve(&grid), Err(StateError::UnknownTarget(grid)));
}
