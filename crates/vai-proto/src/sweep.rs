use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};

use crate::{JobId, ParseError, SweepName};

/// What `sweeps/<name>.json` holds: the sweep's cap and its jobs in index
/// order. The jobs' own records hold everything else.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawSweepRecord")]
pub struct SweepRecord {
    name: SweepName,
    max_running: NonZeroU32,
    jobs: Vec<JobId>,
}

#[derive(Deserialize)]
struct RawSweepRecord {
    name: SweepName,
    max_running: NonZeroU32,
    jobs: Vec<JobId>,
}

impl TryFrom<RawSweepRecord> for SweepRecord {
    type Error = ParseError;

    fn try_from(raw: RawSweepRecord) -> Result<Self, ParseError> {
        if raw.jobs.is_empty() {
            return Err(ParseError::EmptySweep);
        }
        Ok(Self {
            name: raw.name,
            max_running: raw.max_running,
            jobs: raw.jobs,
        })
    }
}

impl SweepRecord {
    /// The sweep `name` made of `jobs`, the job at position `i` having index `i`.
    ///
    /// # Errors
    ///
    /// [`ParseError::EmptySweep`] when `jobs` is empty.
    pub fn new(
        name: SweepName,
        max_running: NonZeroU32,
        jobs: Vec<JobId>,
    ) -> Result<Self, ParseError> {
        RawSweepRecord {
            name,
            max_running,
            jobs,
        }
        .try_into()
    }

    /// The sweep's name.
    pub fn name(&self) -> &SweepName {
        &self.name
    }

    /// The cap on running jobs.
    pub fn max_running(&self) -> NonZeroU32 {
        self.max_running
    }

    /// The ids of its jobs, in index order.
    pub fn jobs(&self) -> &[JobId] {
        &self.jobs
    }
}
