use serde::{Deserialize, Serialize};

use crate::ParseError;

/// A command as a program and its arguments, run directly, never through a
/// shell. It always has a program.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Vec<String>", into = "Vec<String>")]
pub struct Argv(Vec<String>);

impl Argv {
    /// Checks that `words` has a program.
    ///
    /// # Errors
    ///
    /// [`ParseError::EmptyArgv`] when `words` is empty.
    pub fn new(words: Vec<String>) -> Result<Self, ParseError> {
        if words.is_empty() {
            return Err(ParseError::EmptyArgv);
        }
        Ok(Self(words))
    }

    /// The program.
    pub fn program(&self) -> &str {
        &self.0[0]
    }

    /// The arguments after the program.
    pub fn args(&self) -> &[String] {
        &self.0[1..]
    }

    /// The program followed by its arguments.
    pub fn words(&self) -> &[String] {
        &self.0
    }
}

impl TryFrom<Vec<String>> for Argv {
    type Error = ParseError;

    fn try_from(words: Vec<String>) -> Result<Self, ParseError> {
        Self::new(words)
    }
}

impl From<Argv> for Vec<String> {
    fn from(argv: Argv) -> Self {
        argv.0
    }
}

/// The commands of an array: at least one.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Vec<Argv>", into = "Vec<Argv>")]
pub struct Argvs(Vec<Argv>);

impl Argvs {
    /// Checks that `argvs` is not empty.
    ///
    /// # Errors
    ///
    /// [`ParseError::EmptyArray`] when `argvs` is empty.
    pub fn new(argvs: Vec<Argv>) -> Result<Self, ParseError> {
        if argvs.is_empty() {
            return Err(ParseError::EmptyArray);
        }
        Ok(Self(argvs))
    }

    /// The commands, in order.
    // `IntoIterator` for `&Argvs` would add to the public API.
    #[allow(clippy::iter_without_into_iter)]
    pub fn iter(&self) -> std::slice::Iter<'_, Argv> {
        self.0.iter()
    }
}

impl TryFrom<Vec<Argv>> for Argvs {
    type Error = ParseError;

    fn try_from(argvs: Vec<Argv>) -> Result<Self, ParseError> {
        Self::new(argvs)
    }
}

impl From<Argvs> for Vec<Argv> {
    fn from(argvs: Argvs) -> Self {
        argvs.0
    }
}
