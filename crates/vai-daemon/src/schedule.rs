use std::collections::BTreeMap;
use std::num::NonZeroU32;

use vai_proto::JobId;

use crate::State;

/// A job the scheduler started, for the daemon to spawn.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Start {
    id: JobId,
    cpus: NonZeroU32,
}

impl Start {
    /// The job.
    pub fn id(&self) -> JobId {
        self.id
    }

    /// The CPUs reserved for it.
    pub fn cpus(&self) -> NonZeroU32 {
        self.cpus
    }
}

/// Starts every queued job that fits, in submit order, and returns them.
///
/// The policy is FIFO with backfill: a later, smaller job starts when an
/// earlier, larger one does not fit yet. A job of a sweep that is at its
/// `max_running` waits, and the jobs after it are still considered. Started jobs are `Running` and hold
/// their CPUs when this returns.
pub fn schedule(state: &mut State) -> Vec<Start> {
    let mut free = state.free_cpus();
    let mut starts = Vec::new();
    let mut picked: BTreeMap<_, u32> = BTreeMap::new();
    for (id, cpus, sweep) in state.queued() {
        if free == 0 {
            break;
        }
        if cpus.get() > free {
            continue;
        }
        if let Some(sweep) = sweep {
            let taken = picked.entry(sweep).or_default();
            if *taken >= state.sweep_slots(sweep) {
                continue;
            }
            *taken += 1;
        }
        free -= cpus.get();
        starts.push(Start { id, cpus });
    }
    for start in &starts {
        state.start(start.id);
    }
    starts
}
