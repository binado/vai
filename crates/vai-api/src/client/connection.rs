//! One connection to the daemon, past the handshake.

use std::io;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

use super::Error;
use crate::{Handshake, Paths, Request, Response};

pub(super) struct Connection {
    reader: BufReader<OwnedReadHalf>,
    writer: OwnedWriteHalf,
}

impl Connection {
    /// Connects to a running daemon; `None` when none listens, or when the
    /// one listening resets or closes the connection before its handshake
    /// because it is stopping.
    pub(super) async fn open(paths: &Paths) -> Result<Option<Self>, Error> {
        let socket = paths.socket();
        let stream = match UnixStream::connect(&socket).await {
            Ok(stream) => stream,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound
                        | io::ErrorKind::ConnectionRefused
                        | io::ErrorKind::ConnectionReset
                ) =>
            {
                return Ok(None);
            }
            Err(source) => {
                return Err(Error::Connect {
                    path: socket,
                    source,
                });
            }
        };
        let (reader, writer) = stream.into_split();
        let mut connection = Self {
            reader: BufReader::new(reader),
            writer,
        };
        let handshake: Handshake = match connection.receive().await {
            Err(Error::DaemonGone) => return Ok(None),
            handshake => handshake?,
        };
        handshake.check(env!("CARGO_PKG_VERSION"))?;
        Ok(Some(connection))
    }

    /// Sends `request` and returns the answer. A refusal is an
    /// [`Error::Refused`].
    pub(super) async fn request(&mut self, request: &Request) -> Result<Response, Error> {
        let mut line =
            serde_json::to_vec(request).map_err(|error| Error::Protocol(error.to_string()))?;
        line.push(b'\n');
        self.writer.write_all(&line).await.map_err(gone)?;
        match self.receive().await? {
            Response::Error { error } => Err(error.into()),
            response => Ok(response),
        }
    }

    async fn receive<T: serde::de::DeserializeOwned>(&mut self) -> Result<T, Error> {
        let mut line = String::new();
        if self.reader.read_line(&mut line).await.map_err(gone)? == 0 {
            return Err(Error::DaemonGone);
        }
        serde_json::from_str(&line).map_err(|error| Error::Protocol(error.to_string()))
    }
}

/// A broken connection means the daemon went away.
fn gone(error: io::Error) -> Error {
    match error.kind() {
        io::ErrorKind::BrokenPipe
        | io::ErrorKind::ConnectionReset
        | io::ErrorKind::UnexpectedEof => Error::DaemonGone,
        _ => Error::Socket(error),
    }
}
