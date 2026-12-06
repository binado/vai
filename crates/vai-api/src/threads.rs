use std::fmt;
use std::num::NonZeroU32;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::ParseError;

/// How many threads a job's numerical libraries are told to use, through
/// `OMP_NUM_THREADS` and the other thread variables. Written `auto`, `off` or
/// a number.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Threads {
    /// As many as the job's CPUs.
    #[default]
    Auto,
    /// This many, whatever the job's CPUs.
    Count(NonZeroU32),
    /// vai sets no thread variables; the submitted environment is used as is.
    Off,
}

impl FromStr for Threads {
    type Err = ParseError;

    fn from_str(text: &str) -> Result<Self, ParseError> {
        match text {
            "auto" => Ok(Self::Auto),
            "off" => Ok(Self::Off),
            _ if text.bytes().all(|byte| byte.is_ascii_digit()) => text
                .parse()
                .map(Self::Count)
                .map_err(|_| ParseError::Threads(text.to_owned())),
            _ => Err(ParseError::Threads(text.to_owned())),
        }
    }
}

impl TryFrom<String> for Threads {
    type Error = ParseError;

    fn try_from(text: String) -> Result<Self, ParseError> {
        text.parse()
    }
}

impl From<Threads> for String {
    fn from(threads: Threads) -> Self {
        threads.to_string()
    }
}

impl fmt::Display for Threads {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auto => f.write_str("auto"),
            Self::Count(count) => count.fmt(f),
            Self::Off => f.write_str("off"),
        }
    }
}
