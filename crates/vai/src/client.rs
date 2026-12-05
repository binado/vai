//! Talking to the daemon over its socket, starting it when none answers.

use std::fs::{DirBuilder, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use vai_daemon::Paths;
use vai_proto::{Handshake, Request, Response};

use crate::error::Error;

/// How long a client waits for a daemon it started to answer.
const START_TIMEOUT: Duration = Duration::from_secs(5);

/// One connection to the daemon, past the handshake.
pub struct Client {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
}

impl Client {
    /// Connects to a running daemon; `None` when none listens, or when the
    /// one listening closes the connection before its handshake because it
    /// is stopping.
    pub fn connect(paths: &Paths) -> Result<Option<Self>, Error> {
        let socket = paths.socket();
        let stream = match UnixStream::connect(&socket) {
            Ok(stream) => stream,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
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
        let writer = stream.try_clone().map_err(Error::Socket)?;
        let mut client = Self {
            reader: BufReader::new(stream),
            writer,
        };
        let handshake: Handshake = match client.receive() {
            Err(Error::DaemonGone) => return Ok(None),
            handshake => handshake?,
        };
        handshake.check(env!("CARGO_PKG_VERSION"))?;
        Ok(Some(client))
    }

    /// Connects to the daemon, starting it first if none listens.
    pub fn connect_or_start(paths: &Paths) -> Result<Self, Error> {
        if let Some(client) = Self::connect(paths)? {
            return Ok(client);
        }
        start(paths, &[])?;
        Self::await_start(paths)
    }

    /// Waits for a daemon that was just started to answer.
    pub fn await_start(paths: &Paths) -> Result<Self, Error> {
        let deadline = Instant::now() + START_TIMEOUT;
        let mut pause = Duration::from_millis(5);
        loop {
            if let Some(client) = Self::connect(paths)? {
                return Ok(client);
            }
            if Instant::now() >= deadline {
                return Err(Error::DaemonDidNotStart { log: paths.log() });
            }
            thread::sleep(pause);
            pause = (pause * 2).min(Duration::from_millis(200));
        }
    }

    /// Sends `request` and returns the answer. A refusal is an
    /// [`Error::Refused`].
    pub fn request(&mut self, request: &Request) -> Result<Response, Error> {
        let mut line =
            serde_json::to_vec(request).map_err(|error| Error::Protocol(error.to_string()))?;
        line.push(b'\n');
        self.writer.write_all(&line).map_err(gone)?;
        match self.receive()? {
            Response::Error { error } => Err(error.into()),
            response => Ok(response),
        }
    }

    fn receive<T: serde::de::DeserializeOwned>(&mut self) -> Result<T, Error> {
        let mut line = String::new();
        if self.reader.read_line(&mut line).map_err(gone)? == 0 {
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

/// Starts `vai daemon` in the background, in its own session, with its
/// messages appended to `daemon.log`. If another client started one at the
/// same time, the second one finds the lock taken and exits.
pub fn start(paths: &Paths, arguments: &[String]) -> Result<(), Error> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(paths.root())
        .map_err(Error::StartDaemon)?;
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(paths.log())
        .map_err(Error::StartDaemon)?;
    let program = std::env::current_exe().map_err(Error::StartDaemon)?;
    Command::new(program)
        .args(["daemon", "--detach"])
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log)
        .spawn()
        .map_err(Error::StartDaemon)?;
    Ok(())
}
