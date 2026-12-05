use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use thiserror::Error;
use vai_proto::{JobId, JobRecord, SweepName, SweepRecord};

use crate::Paths;

/// The job records and logs under the state directory. Files on disk are the
/// source of truth: each record is replaced atomically, so a crash leaves
/// either the old record or the new one.
#[derive(Clone, Debug)]
pub struct Store {
    paths: Paths,
}

/// A file of the state directory could not be read or written.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum StoreError {
    /// Reading or writing failed.
    #[error("`{}`: {source}", path.display())]
    Io {
        /// The file or directory.
        path: PathBuf,
        /// Why.
        #[source]
        source: io::Error,
    },

    /// The file does not hold what it should.
    #[error("`{}` is corrupt: {message}", path.display())]
    Corrupt {
        /// The file.
        path: PathBuf,
        /// What is wrong with it.
        message: String,
    },
}

/// The records read back from disk.
#[derive(Debug, Default)]
pub struct Scan {
    records: Vec<JobRecord>,
    sweeps: Vec<SweepRecord>,
    skipped: Vec<StoreError>,
}

impl Scan {
    /// The records that could be read, by id.
    pub fn records(&self) -> &[JobRecord] {
        &self.records
    }

    /// The sweeps read.
    pub fn sweeps(&self) -> &[SweepRecord] {
        &self.sweeps
    }

    /// Takes the job records and the sweeps out.
    pub fn into_parts(self) -> (Vec<JobRecord>, Vec<SweepRecord>) {
        (self.records, self.sweeps)
    }

    /// The job directories whose record could not be read.
    pub fn skipped(&self) -> &[StoreError] {
        &self.skipped
    }
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> StoreError + '_ {
    move |source| StoreError::Io {
        path: path.to_owned(),
        source,
    }
}

impl Store {
    /// The store under `paths`, creating its directories, private to the
    /// user, if they are missing.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`] when a directory cannot be created.
    pub fn open(paths: Paths) -> Result<Self, StoreError> {
        let jobs = paths.jobs();
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&jobs)
            .map_err(io_error(&jobs))?;
        Ok(Self { paths })
    }

    /// Where its files are.
    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    /// Writes `record` as its job's `meta.json`, replacing the old one
    /// atomically.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`].
    pub fn write(&self, record: &JobRecord) -> Result<(), StoreError> {
        let dir = self.paths.job(record.id());
        fs::create_dir_all(&dir).map_err(io_error(&dir))?;
        let mut bytes = serde_json::to_vec_pretty(record).expect("records serialize");
        bytes.push(b'\n');
        replace(&self.paths.meta(record.id()), &bytes)
    }

    /// Writes `sweep` to `sweeps/<name>.json`, replacing the file atomically.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`].
    pub fn write_sweep(&self, sweep: &SweepRecord) -> Result<(), StoreError> {
        let path = self.paths.sweep(sweep.name());
        if let Some(dir) = path.parent() {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)
                .map_err(io_error(dir))?;
        }
        let mut bytes = serde_json::to_vec_pretty(sweep).expect("sweeps serialize");
        bytes.push(b'\n');
        replace(&path, &bytes)
    }

    /// The id the next job gets: 1 when none was stored.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`], or [`StoreError::Corrupt`] when the file is not
    /// an id.
    pub fn next_id(&self) -> Result<JobId, StoreError> {
        let path = self.paths.next_id();
        match fs::read_to_string(&path) {
            Ok(text) => text.trim().parse().map_err(|_| StoreError::Corrupt {
                path,
                message: format!("`{}` is not a job id", text.trim()),
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(JobId::new(1)),
            Err(source) => Err(StoreError::Io { path, source }),
        }
    }

    /// Stores `id` as the id the next job gets.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`].
    pub fn set_next_id(&self, id: JobId) -> Result<(), StoreError> {
        replace(&self.paths.next_id(), format!("{id}\n").as_bytes())
    }

    /// Reads every job's record. A job directory whose record is missing or
    /// unreadable is skipped and reported, so one bad file never stops the
    /// daemon.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`] when the jobs directory itself cannot be read.
    pub fn scan(&self) -> Result<Scan, StoreError> {
        let jobs = self.paths.jobs();
        let mut scan = Scan::default();
        for entry in fs::read_dir(&jobs).map_err(io_error(&jobs))? {
            let entry = entry.map_err(io_error(&jobs))?;
            let Some(id) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<JobId>().ok())
            else {
                continue;
            };
            match self.read(id) {
                Ok(record) => scan.records.push(record),
                Err(error) => scan.skipped.push(error),
            }
        }
        scan.records.sort_by_key(JobRecord::id);
        self.scan_sweeps(&mut scan)?;
        Ok(scan)
    }

    fn scan_sweeps(&self, scan: &mut Scan) -> Result<(), StoreError> {
        let dir = self.paths.root().join("sweeps");
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(io_error(&dir)(error)),
        };
        for entry in entries {
            let path = entry.map_err(io_error(&dir))?.path();
            let Some(name) = path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_suffix(".json"))
                .and_then(|name| name.parse::<SweepName>().ok())
            else {
                continue;
            };
            match self.read_sweep(&name) {
                Ok(sweep) => scan.sweeps.push(sweep),
                Err(error) => scan.skipped.push(error),
            }
        }
        scan.sweeps.sort_by(|a, b| a.name().cmp(b.name()));
        Ok(())
    }

    /// Reads the sweep `name`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`], or [`StoreError::Corrupt`] when it is not a record
    /// of that sweep.
    pub fn read_sweep(&self, name: &SweepName) -> Result<SweepRecord, StoreError> {
        let path = self.paths.sweep(name);
        let bytes = fs::read(&path).map_err(io_error(&path))?;
        let sweep: SweepRecord =
            serde_json::from_slice(&bytes).map_err(|error| StoreError::Corrupt {
                path: path.clone(),
                message: error.to_string(),
            })?;
        if sweep.name() != name {
            return Err(StoreError::Corrupt {
                path,
                message: format!("it records sweep {}", sweep.name()),
            });
        }
        Ok(sweep)
    }

    /// Reads job `id`'s record.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`], or [`StoreError::Corrupt`] when it is not a record
    /// of that job.
    pub fn read(&self, id: JobId) -> Result<JobRecord, StoreError> {
        let path = self.paths.meta(id);
        let bytes = fs::read(&path).map_err(io_error(&path))?;
        let record: JobRecord =
            serde_json::from_slice(&bytes).map_err(|error| StoreError::Corrupt {
                path: path.clone(),
                message: error.to_string(),
            })?;
        if record.id() != id {
            return Err(StoreError::Corrupt {
                path,
                message: format!("it records job {}", record.id()),
            });
        }
        Ok(record)
    }

    /// Deletes job `id`'s directory. The record goes first, so a job whose
    /// deletion was interrupted is never read back half there.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`]; a directory that is already gone is not an error.
    pub fn remove(&self, id: JobId) -> Result<(), StoreError> {
        let meta = self.paths.meta(id);
        let dir = self.paths.job(id);
        for result in [fs::remove_file(&meta), fs::remove_dir_all(&dir)] {
            match result {
                Err(error) if error.kind() != io::ErrorKind::NotFound => {
                    return Err(StoreError::Io {
                        path: dir,
                        source: error,
                    });
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Deletes the sweep file of `name`; one that is already gone is not an
    /// error.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`].
    pub fn remove_sweep(&self, name: &SweepName) -> Result<(), StoreError> {
        let path = self.paths.sweep(name);
        match fs::remove_file(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(StoreError::Io {
                path,
                source: error,
            }),
            _ => Ok(()),
        }
    }

    /// Opens job `id`'s standard output and standard error for appending,
    /// creating them.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`].
    pub fn open_logs(&self, id: JobId) -> Result<(File, File), StoreError> {
        let dir = self.paths.job(id);
        fs::create_dir_all(&dir).map_err(io_error(&dir))?;
        let open = |path: PathBuf| {
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .map_err(io_error(&path))
        };
        Ok((open(self.paths.stdout(id))?, open(self.paths.stderr(id))?))
    }
}

/// Writes `bytes` to `path` through a `.partial` file and a rename, and syncs
/// the directory so the rename survives a crash. A failed write leaves no
/// `.partial` behind.
fn replace(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let mut partial = path.as_os_str().to_owned();
    partial.push(".partial");
    let partial = PathBuf::from(partial);
    let written = write_partial(&partial, bytes)
        .and_then(|()| fs::rename(&partial, path).map_err(io_error(path)));
    if written.is_err() {
        let _ = fs::remove_file(&partial);
        return written;
    }
    if let Some(parent) = path.parent() {
        File::open(parent)
            .and_then(|dir| dir.sync_all())
            .map_err(io_error(parent))?;
    }
    Ok(())
}

fn write_partial(partial: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let mut file = File::create(partial).map_err(io_error(partial))?;
    file.write_all(bytes).map_err(io_error(partial))?;
    file.sync_all().map_err(io_error(partial))
}
