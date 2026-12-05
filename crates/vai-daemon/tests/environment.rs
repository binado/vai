use std::num::NonZeroU32;

use vai_daemon::job_env;
use vai_proto::{Argv, JobId, JobRecord, Submit, Threads};

fn record(cpus: u32, threads: Threads) -> JobRecord {
    let argv = Argv::new(vec!["true".to_owned()]).unwrap();
    let submit = Submit {
        cpus: NonZeroU32::new(cpus).unwrap(),
        threads,
        ..Submit::new(argv, "/".into())
    };
    JobRecord::queued(JobId::new(7), &submit, 0)
}

const THREAD_VARS: [&str; 5] = [
    "OMP_NUM_THREADS",
    "OPENBLAS_NUM_THREADS",
    "MKL_NUM_THREADS",
    "JULIA_NUM_THREADS",
    "RAYON_NUM_THREADS",
];

#[test]
fn auto_sets_the_thread_variables_to_the_cpus() {
    let vars = job_env(&record(3, Threads::Auto));
    for name in THREAD_VARS {
        assert_eq!(vars[name], "3", "{name}");
    }
    assert_eq!(vars["CUDA_VISIBLE_DEVICES"], "");
    assert_eq!(vars["VAI_JOB_ID"], "7");
}

#[test]
fn a_count_sets_them_whatever_the_cpus() {
    let vars = job_env(&record(3, Threads::Count(NonZeroU32::new(5).unwrap())));
    for name in THREAD_VARS {
        assert_eq!(vars[name], "5", "{name}");
    }
}

#[test]
fn off_sets_no_thread_variables_but_still_the_others() {
    let vars = job_env(&record(3, Threads::Off));
    for name in THREAD_VARS {
        assert!(!vars.contains_key(name), "{name}");
    }
    assert_eq!(vars["CUDA_VISIBLE_DEVICES"], "");
    assert_eq!(vars["VAI_JOB_ID"], "7");
}
