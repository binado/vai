use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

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

/// Where a job came from, captured by the client when it was submitted: the
/// variables of its environment that are on an allowlist, and its checkout.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Provenance {
    #[serde(default)]
    env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    checkout_at_submission: Option<GitRecord>,
}

impl Provenance {
    /// Provenance with `env` and no checkout.
    pub fn new(env: BTreeMap<String, String>) -> Self {
        Self {
            env,
            checkout_at_submission: None,
        }
    }

    /// The checkout the job was submitted from.
    #[must_use]
    pub fn with_checkout(mut self, checkout: GitRecord) -> Self {
        self.checkout_at_submission = Some(checkout);
        self
    }

    /// The recorded environment.
    pub fn env(&self) -> &BTreeMap<String, String> {
        &self.env
    }

    /// The checkout at submission, when the directory was in a git
    /// repository.
    pub fn checkout_at_submission(&self) -> Option<&GitRecord> {
        self.checkout_at_submission.as_ref()
    }
}
