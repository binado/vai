use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{JobId, JobRecord, JobState, SweepName, Target};

/// What the daemon answers to one request, one per line on the socket.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Response {
    /// The job was queued.
    Submitted {
        /// Its id.
        id: JobId,
    },
    /// The sweep was queued.
    SweepSubmitted {
        /// Its name.
        sweep: SweepName,
        /// The ids of its jobs, in index order.
        ids: Vec<JobId>,
    },
    /// The jobs asked for, stale jobs first, then by id.
    Jobs {
        /// Their records.
        jobs: Vec<JobRecord>,
    },
    /// One job.
    Job {
        /// Its record.
        job: Box<JobRecord>,
    },
    /// Part of a job's output.
    Logs {
        /// The bytes read, with invalid UTF-8 replaced.
        text: String,
        /// Where to read next with [`crate::LogRange::Offset`].
        next_offset: u64,
    },
    /// The jobs waited for, final or not.
    Waited {
        /// Their records, as they are when the wait ended.
        jobs: Vec<JobRecord>,
        /// Whether the wait ran out before every job was final or stale.
        timed_out: bool,
    },
    /// The jobs being cancelled. Queued and stale jobs are already
    /// `cancelled`; running ones are being signalled.
    Cancelled {
        /// The jobs that were not final yet.
        ids: Vec<JobId>,
    },
    /// The queued jobs now paused.
    Paused {
        /// Their ids.
        ids: Vec<JobId>,
    },
    /// The paused jobs queued again.
    Resumed {
        /// Their ids.
        ids: Vec<JobId>,
    },
    /// The stale jobs queued again.
    Resubmitted {
        /// Their ids, unchanged.
        ids: Vec<JobId>,
    },
    /// The finished jobs whose directories were deleted. Their ids are not
    /// used again.
    Cleaned {
        /// Their ids.
        ids: Vec<JobId>,
    },
    /// The daemon is stopping.
    ShuttingDown,
    /// The request was refused.
    Error {
        /// Why.
        error: RequestError,
    },
}

/// Why the daemon refused a request.
#[derive(Clone, Debug, Error, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum RequestError {
    /// The line is not a request.
    #[error("not a request: {message}")]
    BadRequest {
        /// What is wrong with it.
        message: String,
    },

    /// No job or sweep has this name.
    #[error("there is no job or sweep `{target}`")]
    UnknownTarget {
        /// The name.
        target: Target,
    },

    /// The request names one job, and this names several.
    #[error("`{target}` names more than one job")]
    NotOneJob {
        /// The name.
        target: Target,
    },

    /// A sweep with this name exists already, even if all its jobs are done.
    #[error("there is a sweep named `{name}` already")]
    SweepExists {
        /// The name.
        name: SweepName,
    },

    /// The job needs more CPUs than the whole budget, so it could never start.
    #[error("the job needs {cpus} CPUs but the budget is {capacity}")]
    TooLarge {
        /// CPUs requested.
        cpus: NonZeroU32,
        /// The whole budget.
        capacity: NonZeroU32,
    },

    /// Only queued jobs can be paused.
    #[error("job {id} is {state}, not queued")]
    NotQueued {
        /// The job.
        id: JobId,
        /// Its state.
        state: JobState,
    },

    /// Only paused jobs can be resumed.
    #[error("job {id} is {state}, not paused")]
    NotPaused {
        /// The job.
        id: JobId,
        /// Its state.
        state: JobState,
    },

    /// Only stale jobs can be resubmitted.
    #[error("job {id} is {state}, not stale")]
    NotStale {
        /// The job.
        id: JobId,
        /// Its state.
        state: JobState,
    },

    /// Only final jobs can be cleaned.
    #[error("job {id} is {state}, not finished")]
    NotFinal {
        /// The job.
        id: JobId,
        /// Its state.
        state: JobState,
    },

    /// The daemon does not stop while jobs hold CPUs, unless forced.
    #[error("{} still running: cancel them or use --force", running(ids))]
    StillRunning {
        /// The jobs that hold CPUs.
        ids: Vec<JobId>,
    },

    /// The daemon failed to do it.
    #[error("the daemon failed: {message}")]
    Internal {
        /// What failed.
        message: String,
    },
}

fn list(ids: &[JobId]) -> String {
    ids.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

fn running(ids: &[JobId]) -> String {
    match ids {
        [id] => format!("job {id} is"),
        _ => format!("jobs {} are", list(ids)),
    }
}

impl From<RequestError> for Response {
    fn from(error: RequestError) -> Self {
        Self::Error { error }
    }
}
