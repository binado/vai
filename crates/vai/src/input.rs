//! The command list: JSON Lines, one array of strings per line.

use std::io::Read;

use thiserror::Error;
use vai_proto::Argv;

use crate::cli::Input;
use crate::error::Error;
use crate::shell::{self, Unquotable};

/// A line of the input that is not a command.
#[derive(Debug, Error)]
#[error("line {line}: {problem}")]
pub struct InputError {
    line: usize,
    problem: Problem,
}

#[derive(Debug, Error)]
enum Problem {
    #[error("not a JSON array of strings: {message}")]
    Json { message: String },

    #[error("no program: the array is empty")]
    Empty,

    #[error(transparent)]
    Unquotable(Unquotable),
}

/// Reads the whole command list, so every line can be checked before anything
/// is queued.
pub fn read(input: Input<'_>) -> Result<Vec<u8>, Error> {
    match input {
        Input::Stdin => {
            let mut bytes = Vec::new();
            std::io::stdin()
                .lock()
                .read_to_end(&mut bytes)
                .map_err(Error::ReadStdin)?;
            Ok(bytes)
        }
        Input::File(path) => std::fs::read(path).map_err(|source| Error::ReadFile {
            path: path.to_owned(),
            source,
        }),
    }
}

/// Parses every line before returning any command, so a bad line anywhere
/// means nothing is queued.
///
/// Each line that is not blank is one JSON array of strings: the program, then
/// its arguments, each of which stays one argument. Every argument must also be
/// writable as shell syntax, since that is how commands are shown, so a NUL byte
/// is refused here and not when the job starts.
pub fn parse(input: &[u8]) -> Result<Vec<Argv>, InputError> {
    input
        .split(|&byte| byte == b'\n')
        .enumerate()
        .filter(|(_, text)| !text.iter().all(u8::is_ascii_whitespace))
        .map(|(index, text)| {
            command(text).map_err(|problem| InputError {
                line: index + 1,
                problem,
            })
        })
        .collect()
}

fn command(text: &[u8]) -> Result<Argv, Problem> {
    let argv: Vec<String> = serde_json::from_slice(text).map_err(|error| {
        // serde_json counts lines within this one line; keep only the column.
        let full = error.to_string();
        let position = format!(" at line {} column {}", error.line(), error.column());
        let reason = full.strip_suffix(&position).unwrap_or(&full);
        let message = match error.column() {
            0 => reason.to_owned(),
            column => format!("{reason} at column {column}"),
        };
        Problem::Json { message }
    })?;
    shell::quote(&argv).map_err(Problem::Unquotable)?;
    Argv::new(argv).map_err(|_| Problem::Empty)
}
