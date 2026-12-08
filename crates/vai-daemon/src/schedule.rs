use std::num::NonZeroU32;

use vai_api::JobId;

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

/// Starts every queued job that fits or bypasses the budget, in submit order.
///
/// The policy is FIFO with backfill: a later, smaller job starts when an
/// earlier, larger one does not fit yet. Started jobs are `Running` and hold their CPUs when this
/// returns.
pub fn schedule(state: &mut State) -> Vec<Start> {
    let mut free = state.free_cpus();
    let mut starts = Vec::new();
    for (id, cpus, oversubscribe) in state.queued() {
        if !oversubscribe && cpus.get() > free {
            continue;
        }
        free = free.saturating_sub(cpus.get());
        starts.push(Start { id, cpus });
    }
    for start in &starts {
        state.start(start.id);
    }
    starts
}
