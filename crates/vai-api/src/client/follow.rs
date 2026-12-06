use std::io::{self, SeekFrom};
use std::path::PathBuf;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncSeekExt};

use super::{Client, Error};
use crate::{JobState, LogStream, Target};

/// How often a followed log is looked at for new output.
const EVERY: Duration = Duration::from_millis(200);

/// A job's output as it is written, until the job ends. See
/// [`Client::follow`].
#[derive(Debug)]
pub struct Follow {
    client: Client,
    target: Target,
    path: PathBuf,
    offset: u64,
    first: Vec<u8>,
    finished: bool,
}

impl Follow {
    pub(super) fn new(
        client: Client,
        target: Target,
        path: PathBuf,
        first: Vec<u8>,
        offset: u64,
    ) -> Self {
        Self {
            client,
            target,
            path,
            offset,
            first,
            finished: false,
        }
    }

    /// The next bytes of output, waiting for them to be written, or `None`
    /// once the job has ended and everything was returned. A daemon that
    /// dies meanwhile is started again.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] when the job is cleaned meanwhile, and the errors
    /// of any request.
    pub async fn next(&mut self) -> Result<Option<Vec<u8>>, Error> {
        if !self.first.is_empty() {
            return Ok(Some(std::mem::take(&mut self.first)));
        }
        while !self.finished {
            // Asked first: output written after it is seen in the next round.
            let ended = self.ended().await?;
            match read_from(&self.path, self.offset).await? {
                Some(bytes) => {
                    self.offset += bytes.len() as u64;
                    if ended {
                        self.finished = true;
                    }
                    if !bytes.is_empty() {
                        return Ok(Some(bytes));
                    }
                }
                // A job that never started has no log. Otherwise the log is
                // gone because the job was cleaned, which `show` reports.
                None if ended => {
                    self.client.show(self.target.clone()).await?;
                }
                None => {}
            }
            if ended {
                self.finished = true;
            } else {
                tokio::time::sleep(EVERY).await;
            }
        }
        Ok(None)
    }

    /// Whether the job's output can no longer grow.
    async fn ended(&self) -> Result<bool, Error> {
        loop {
            match self.client.show(self.target.clone()).await {
                Ok(job) => return Ok(job.state().is_final() || job.state() == JobState::Stale),
                // The daemon died: the next request starts another one.
                Err(Error::DaemonGone) => {}
                Err(error) => return Err(error),
            }
        }
    }
}

pub(super) fn log_path(client: &Client, stream: LogStream, id: crate::JobId) -> PathBuf {
    match stream {
        LogStream::Stdout => client.paths().stdout(id),
        LogStream::Stderr => client.paths().stderr(id),
    }
}

/// The log at `path` from `offset` on, or `None` when there is no such file.
async fn read_from(path: &std::path::Path, offset: u64) -> Result<Option<Vec<u8>>, Error> {
    let read_error = |source| Error::ReadLog {
        path: path.to_owned(),
        source,
    };
    let mut file = match tokio::fs::File::open(path).await {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(read_error(error)),
    };
    file.seek(SeekFrom::Start(offset))
        .await
        .map_err(read_error)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).await.map_err(read_error)?;
    Ok(Some(bytes))
}
