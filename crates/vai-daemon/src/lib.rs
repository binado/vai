//! The vai daemon: the jobs it knows about, the policy that decides which
//! queued jobs start, where it keeps its files, and the process that serves
//! clients over a Unix socket ([`serve`]).
//!
//! [`schedule`] is a pure function over [`State`], so the policy is tested
//! without sockets, processes or an async runtime. The daemon is Unix only.
#![warn(missing_docs)]
#![forbid(unsafe_code)]

mod environment;
pub mod git;
mod paths;
mod process;
mod schedule;
mod server;
mod state;
mod store;
mod watch;

pub use environment::job_env;
pub use paths::{Paths, PathsError};
pub use schedule::{Start, schedule};
pub use server::{Config, DaemonError, run, serve, signal_stop};
pub use state::{Cancellation, End, Job, State, StateError};
pub use store::{Scan, Store, StoreError};
