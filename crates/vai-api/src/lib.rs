//! The vocabulary shared by the vai daemon and its clients: job ids and
//! states, how a job names its threads, the handshake, the requests and
//! responses sent over the socket as JSON Lines, and the job record kept in
//! `meta.json`.
//!
//! With the default `client` feature it also holds the async [`Client`] of the
//! daemon, which every frontend (the `vai` CLI, its MCP server, other
//! crates) goes through. Without it the crate does no I/O and has no async
//! runtime.
#![warn(missing_docs)]

mod argv;
#[cfg(feature = "client")]
mod client;
mod duration;
mod error;
mod handshake;
mod job;
#[cfg(feature = "client")]
mod paths;
mod provenance;
mod record;
mod request;
mod response;
mod target;
mod threads;

pub use argv::{Argv, Argvs};
#[cfg(feature = "client")]
pub use client::{Chunk, Client, DaemonMode, Error, Follow, SubmitOptions, Waited};
pub use duration::parse_duration;
pub use error::ParseError;
pub use handshake::{Handshake, PROTOCOL_VERSION, VersionMismatch};
pub use job::{JobId, JobState};
#[cfg(feature = "client")]
pub use paths::{Paths, PathsError};
pub use provenance::{GitRecord, Provenance};
pub use record::{Exit, JobRecord, Process, Rusage, TransitionError};
pub use request::{
    Cancel, Clean, LogRange, LogStream, Logs, Request, Resubmit, Show, Shutdown, Status, Submit,
    SubmitArray, Wait,
};
pub use response::{RequestError, Response};
pub use target::{ArrayJob, ArrayName, Target};
pub use threads::Threads;
