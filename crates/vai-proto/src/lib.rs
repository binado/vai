//! The vocabulary shared by the vai daemon and its clients: job ids and
//! states, how a job names its threads, the handshake, the requests and
//! responses sent over the socket as JSON Lines, and the job record kept in
//! `meta.json`.
//!
//! It does no I/O and has no async runtime, so every client can use it.
#![warn(missing_docs)]
#![forbid(unsafe_code)]

mod argv;
mod error;
mod handshake;
mod job;
mod provenance;
mod record;
mod request;
mod response;
mod sweep;
mod target;
mod threads;

pub use argv::Argv;
pub use error::ParseError;
pub use handshake::{Handshake, PROTOCOL_VERSION, VersionMismatch};
pub use job::{JobId, JobState};
pub use provenance::{EnvEntry, GitRecord, Provenance};
pub use record::{Exit, JobRecord, Process, Rusage, TransitionError};
pub use request::{
    Cancel, Clean, LogRange, LogStream, Logs, Pause, Request, Resubmit, Resume, Show, Shutdown,
    Status, Submit, SubmitSweep, Wait,
};
pub use response::{RequestError, Response};
pub use sweep::SweepRecord;
pub use target::{SweepJob, SweepName, Target};
pub use threads::Threads;
