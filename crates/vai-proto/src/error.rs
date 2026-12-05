use thiserror::Error;

/// A value that does not parse as the type it was meant for.
#[derive(Debug, Error, Clone, Eq, PartialEq)]
#[non_exhaustive]
pub enum ParseError {
    /// Not a job id.
    #[error("`{0}` is not a job id")]
    JobId(String),

    /// Not a job id, `<sweep>.<index>` or a sweep name.
    #[error("`{0}` is not a job id, `<sweep>.<index>` or a sweep name")]
    Target(String),

    /// Not a sweep name.
    #[error("`{0}` is not a sweep name: use letters, digits, `-` and `_`, and not only digits")]
    SweepName(String),

    /// Not a thread setting.
    #[error("`{0}` is not `auto`, `off` or a positive number of threads")]
    Threads(String),

    /// Not a process id a job can have.
    #[error("`{0}` cannot be the process id of a job")]
    Process(u32),

    /// Not a SHA-256 hash.
    #[error("`{0}` is not a SHA-256 hash: use 64 lowercase hexadecimal digits")]
    Sha256(String),

    /// An argv without a program.
    #[error("a command needs at least a program")]
    EmptyArgv,

    /// A sweep without jobs.
    #[error("a sweep needs at least one job")]
    EmptySweep,
}
