//! Commands as shell syntax. It is only for showing them: nothing runs through a shell.

use std::borrow::Cow;

use thiserror::Error;

/// An argument that cannot be written as shell syntax, such as one holding NUL.
#[derive(Debug, Error)]
#[error("argument cannot be represented in shell syntax: {0:?}")]
pub struct Unquotable(String);

/// Writes `words` as shell syntax that keeps each one an argument.
pub fn quote(words: &[String]) -> Result<String, Unquotable> {
    words
        .iter()
        .map(|word| {
            shlex::try_quote(word)
                .map(Cow::into_owned)
                .map_err(|_| Unquotable(word.clone()))
        })
        .collect::<Result<Vec<_>, _>>()
        .map(|parts| parts.join(" "))
}
