use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ParseError;

/// One variable of the environment a job was submitted with, as it is
/// recorded: its value in full, or a SHA-256 hash of it, so that a change is
/// detectable without the value being written to disk.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", try_from = "RawEnvEntry")]
pub enum EnvEntry {
    /// The value.
    Value(String),
    /// The SHA-256 of the value, as 64 lowercase hexadecimal digits.
    Sha256(String),
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum RawEnvEntry {
    Value(String),
    Sha256(String),
}

impl TryFrom<RawEnvEntry> for EnvEntry {
    type Error = ParseError;

    fn try_from(raw: RawEnvEntry) -> Result<Self, ParseError> {
        match raw {
            RawEnvEntry::Value(value) => Ok(Self::Value(value)),
            RawEnvEntry::Sha256(hash) => Self::sha256(hash),
        }
    }
}

impl EnvEntry {
    /// A variable recorded by its hash.
    ///
    /// # Errors
    ///
    /// [`ParseError::Sha256`] unless `hash` is 64 lowercase hexadecimal
    /// digits.
    pub fn sha256(hash: impl Into<String>) -> Result<Self, ParseError> {
        let hash = hash.into();
        let valid =
            hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if !valid {
            return Err(ParseError::Sha256(hash));
        }
        Ok(Self::Sha256(hash))
    }
}

/// What the client saw of the checkout its working directory is in when the
/// job was queued. It is not proof of what ran.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawGitRecord")]
pub struct GitRecord {
    commit: String,
    dirty: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    diff: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    truncated: bool,
}

#[derive(Deserialize)]
struct RawGitRecord {
    commit: String,
    dirty: bool,
    #[serde(default)]
    diff: Option<String>,
    #[serde(default)]
    truncated: bool,
}

impl TryFrom<RawGitRecord> for GitRecord {
    type Error = String;

    fn try_from(raw: RawGitRecord) -> Result<Self, String> {
        if raw.commit.is_empty() {
            return Err("a checkout has a commit".to_owned());
        }
        if (raw.diff.is_some() || raw.truncated) && !raw.dirty {
            return Err("only a dirty checkout has a diff".to_owned());
        }
        if raw.truncated && raw.diff.is_none() {
            return Err("a diff that was truncated is there".to_owned());
        }
        Ok(Self {
            commit: raw.commit,
            dirty: raw.dirty,
            diff: raw.diff,
            truncated: raw.truncated,
        })
    }
}

impl GitRecord {
    /// A clean checkout at `commit`.
    pub fn clean(commit: impl Into<String>) -> Self {
        Self {
            commit: commit.into(),
            dirty: false,
            diff: None,
            truncated: false,
        }
    }

    /// A checkout at `commit` with tracked changes, whose `git diff HEAD` is
    /// `diff`; `truncated` says it was cut short.
    pub fn dirty(commit: impl Into<String>, diff: impl Into<String>, truncated: bool) -> Self {
        Self {
            commit: commit.into(),
            dirty: true,
            diff: Some(diff.into()),
            truncated,
        }
    }

    /// The commit `HEAD` named.
    pub fn commit(&self) -> &str {
        &self.commit
    }

    /// Whether tracked files differed from `HEAD`.
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// `git diff HEAD`, when dirty.
    pub fn diff(&self) -> Option<&str> {
        self.diff.as_deref()
    }

    /// Whether [`GitRecord::diff`] was cut short.
    pub fn is_truncated(&self) -> bool {
        self.truncated
    }
}

/// Where a job came from, captured by the client when it was submitted: its
/// environment, with only some values in full, and its checkout.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Provenance {
    #[serde(default)]
    env: BTreeMap<String, EnvEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    checkout_at_submission: Option<GitRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    resubmit_changed: Vec<String>,
}

impl Provenance {
    /// Provenance with `env` and no checkout.
    pub fn new(env: BTreeMap<String, EnvEntry>) -> Self {
        Self {
            env,
            checkout_at_submission: None,
            resubmit_changed: Vec::new(),
        }
    }

    /// The checkout the job was submitted from.
    #[must_use]
    pub fn with_checkout(mut self, checkout: GitRecord) -> Self {
        self.checkout_at_submission = Some(checkout);
        self
    }

    /// The recorded environment.
    pub fn env(&self) -> &BTreeMap<String, EnvEntry> {
        &self.env
    }

    /// The checkout at submission, when the directory was in a git
    /// repository.
    pub fn checkout_at_submission(&self) -> Option<&GitRecord> {
        self.checkout_at_submission.as_ref()
    }

    /// The names of the variables added or removed by the latest
    /// resubmission, and of the hashed ones whose hash differs, sorted.
    pub fn resubmit_changed(&self) -> &[String] {
        &self.resubmit_changed
    }

    /// Notes that a resubmission captured `env`: records the variables that
    /// were added or removed, and the hashed ones whose hash differs. A
    /// variable stored in full on one side and hashed on the other (the
    /// allowlist changed) cannot be compared without hashing, so it is not
    /// listed. The checkout at submission is replaced by the resubmission's,
    /// so the check at start compares against it. Without a resubmission's
    /// provenance, nothing is known about it, so no change is recorded and the
    /// checkout stays.
    pub(crate) fn resubmitted(&mut self, resubmitted: Option<&Provenance>) {
        let Some(resubmitted) = resubmitted else {
            self.resubmit_changed.clear();
            return;
        };
        self.checkout_at_submission = resubmitted.checkout_at_submission.clone();
        let env = &resubmitted.env;
        let changed = |name: &String| match (self.env.get(name), env.get(name)) {
            (Some(EnvEntry::Sha256(old)), Some(EnvEntry::Sha256(new))) => old != new,
            (Some(_), Some(_)) => false,
            _ => true,
        };
        self.resubmit_changed = self
            .env
            .keys()
            .chain(env.keys())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .filter(|name| changed(name))
            .cloned()
            .collect();
    }
}
