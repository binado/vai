//! The environment variables vai sets for a job, on top of the submitted one.

use std::collections::BTreeMap;

use vai_proto::{JobRecord, Threads};

/// The variables that tell numerical libraries how many threads to use.
const THREAD_VARS: [&str; 5] = [
    "OMP_NUM_THREADS",
    "OPENBLAS_NUM_THREADS",
    "MKL_NUM_THREADS",
    "JULIA_NUM_THREADS",
    "RAYON_NUM_THREADS",
];

/// The variables vai sets for `job`. They override the submitted
/// environment.
///
/// The thread variables follow `job.threads()`; `CUDA_VISIBLE_DEVICES` (empty:
/// there are no GPUs yet) and `VAI_JOB_ID` are always set.
pub fn job_env(job: &JobRecord) -> BTreeMap<String, String> {
    let mut vars = BTreeMap::from([
        ("CUDA_VISIBLE_DEVICES".to_owned(), String::new()),
        ("VAI_JOB_ID".to_owned(), job.id().to_string()),
    ]);
    if let (Some(array), Some(index)) = (job.array(), job.index()) {
        vars.insert("VAI_ARRAY".to_owned(), array.to_string());
        vars.insert("VAI_ARRAY_INDEX".to_owned(), index.to_string());
    }
    let threads = match job.threads() {
        Threads::Auto => Some(job.cpus().get()),
        Threads::Count(count) => Some(count.get()),
        Threads::Off => None,
    };
    if let Some(threads) = threads {
        vars.extend(
            THREAD_VARS
                .iter()
                .map(|name| ((*name).to_owned(), threads.to_string())),
        );
    }
    vars
}
