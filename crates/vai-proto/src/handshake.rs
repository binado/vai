use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The version of the requests and responses. It changes only when they
/// change incompatibly, so a client and a daemon of different releases still
/// work together while it matches.
pub const PROTOCOL_VERSION: u32 = 2;

/// The first message the daemon sends on every connection.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Handshake {
    daemon_version: String,
    protocol: u32,
}

impl Handshake {
    /// The handshake of a daemon of release `daemon_version` speaking
    /// [`PROTOCOL_VERSION`].
    pub fn new(daemon_version: impl Into<String>) -> Self {
        Self {
            daemon_version: daemon_version.into(),
            protocol: PROTOCOL_VERSION,
        }
    }

    /// The daemon's release.
    pub fn daemon_version(&self) -> &str {
        &self.daemon_version
    }

    /// The protocol the daemon speaks.
    pub fn protocol(&self) -> u32 {
        self.protocol
    }

    /// Checks that a client of release `client_version` can talk to this
    /// daemon.
    ///
    /// # Errors
    ///
    /// [`VersionMismatch`] when the daemon speaks another protocol.
    pub fn check(&self, client_version: &str) -> Result<(), VersionMismatch> {
        if self.protocol == PROTOCOL_VERSION {
            return Ok(());
        }
        Err(VersionMismatch {
            daemon: self.daemon_version.clone(),
            client: client_version.to_owned(),
        })
    }
}

/// The daemon speaks another protocol than the client.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
#[non_exhaustive]
#[error("daemon is {daemon}, client is {client}: run `vai daemon restart`")]
pub struct VersionMismatch {
    daemon: String,
    client: String,
}
