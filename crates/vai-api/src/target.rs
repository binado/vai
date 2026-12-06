use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::{JobId, ParseError};

/// What a command acts on: one job, by id or by its place in an array, or a
/// whole array. Written `<id>`, `<array>.<index>` or `<array>`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Target {
    /// One job, by id.
    Job(JobId),
    /// One job, by its place in an array.
    ArrayJob(ArrayJob),
    /// Every job of an array.
    Array(ArrayName),
}

/// A job named by its array and its index there, counting from 0.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct ArrayJob {
    array: ArrayName,
    index: usize,
}

impl ArrayJob {
    /// The job at `index` in `array`.
    pub fn new(array: ArrayName, index: usize) -> Self {
        Self { array, index }
    }

    /// The array.
    pub fn array(&self) -> &ArrayName {
        &self.array
    }

    /// The job's position in the array.
    pub fn index(&self) -> usize {
        self.index
    }
}

/// An array's name: ASCII letters, digits, `-` and `_`, not only digits, so it
/// is never mistaken for a job id and is safe as a file name.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ArrayName(String);

impl ArrayName {
    /// The name as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for ArrayName {
    type Err = ParseError;

    fn from_str(text: &str) -> Result<Self, ParseError> {
        let allowed = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_';
        let only_digits = text.bytes().all(|byte| byte.is_ascii_digit());
        if text.is_empty() || only_digits || !text.bytes().all(allowed) {
            return Err(ParseError::ArrayName(text.to_owned()));
        }
        Ok(Self(text.to_owned()))
    }
}

impl TryFrom<String> for ArrayName {
    type Error = ParseError;

    fn try_from(text: String) -> Result<Self, ParseError> {
        text.parse()
    }
}

impl From<ArrayName> for String {
    fn from(name: ArrayName) -> Self {
        name.0
    }
}

impl fmt::Display for ArrayName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for Target {
    type Err = ParseError;

    fn from_str(text: &str) -> Result<Self, ParseError> {
        let invalid = || ParseError::Target(text.to_owned());
        if let Ok(id) = text.parse::<JobId>() {
            return Ok(Self::Job(id));
        }
        match text.split_once('.') {
            Some((array, index)) => {
                let array = array.parse().map_err(|_| invalid())?;
                // Digits only: `usize::from_str` accepts a leading `+`.
                if index.is_empty() || !index.bytes().all(|byte| byte.is_ascii_digit()) {
                    return Err(invalid());
                }
                let index = index.parse::<usize>().map_err(|_| invalid())?;
                Ok(Self::ArrayJob(ArrayJob::new(array, index)))
            }
            None => text.parse().map(Self::Array).map_err(|_| invalid()),
        }
    }
}

impl TryFrom<String> for Target {
    type Error = ParseError;

    fn try_from(text: String) -> Result<Self, ParseError> {
        text.parse()
    }
}

impl From<Target> for String {
    fn from(target: Target) -> Self {
        target.to_string()
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Job(id) => id.fmt(f),
            Self::ArrayJob(job) => write!(f, "{}.{}", job.array, job.index),
            Self::Array(name) => name.fmt(f),
        }
    }
}
