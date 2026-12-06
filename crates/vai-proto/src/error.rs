use thiserror::Error;

/// A value that does not parse as the type it was meant for.
#[derive(Debug, Error, Clone, Eq, PartialEq)]
#[non_exhaustive]
pub enum ParseError {
    /// Not a job id.
    #[error("`{0}` is not a job id")]
    JobId(String),

    /// Not a job id, `<array>.<index>` or an array name.
    #[error("`{0}` is not a job id, `<array>.<index>` or an array name")]
    Target(String),

    /// Not an array name.
    #[error("`{0}` is not an array name: use letters, digits, `-` and `_`, and not only digits")]
    ArrayName(String),

    /// Not a thread setting.
    #[error("`{0}` is not `auto`, `off` or a positive number of threads")]
    Threads(String),

    /// Not a process id a job can have.
    #[error("`{0}` cannot be the process id of a job")]
    Process(u32),

    /// An argv without a program.
    #[error("a command needs at least a program")]
    EmptyArgv,

    /// An array without jobs.
    #[error("an array needs at least one job")]
    EmptyArray,
}
