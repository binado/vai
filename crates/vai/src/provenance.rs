//! What the client records about where a job came from: its environment, with
//! only an allowlist of values kept in full, and its git checkout.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

use sha2::{Digest, Sha256};
use vai_proto::{EnvEntry, GitRecord, Provenance};

/// Variables whose values are stored in full, besides the prefixes below.
const ALLOWED: &[&str] = &[
    "PATH",
    "VIRTUAL_ENV",
    "OMP_NUM_THREADS",
    "OPENBLAS_NUM_THREADS",
    "MKL_NUM_THREADS",
    "JULIA_NUM_THREADS",
    "RAYON_NUM_THREADS",
];

/// Variables with these prefixes are stored in full too.
const ALLOWED_PREFIXES: &[&str] = &["CUDA_", "CONDA_", "JULIA_", "PYTHON", "LD_", "DYLD_"];

/// A comma-separated list of further names to store in full.
const EXTRA_ALLOWED: &str = "VAI_ENV_ALLOW";

/// The most of `git diff HEAD` that is kept.
const DIFF_CAP: usize = 1024 * 1024;

/// The provenance of a job submitted from `cwd` with `env`.
pub fn capture(cwd: &Path, env: &BTreeMap<String, String>) -> Provenance {
    let provenance = Provenance::new(environment(env));
    match checkout(cwd, DIFF_CAP) {
        Some(checkout) => provenance.with_checkout(checkout),
        None => provenance,
    }
}

/// `env` with each value outside the allowlist replaced by its hash.
pub fn environment(env: &BTreeMap<String, String>) -> BTreeMap<String, EnvEntry> {
    let extra: Vec<&str> = env
        .get(EXTRA_ALLOWED)
        .map(|names| names.split(',').map(str::trim).collect())
        .unwrap_or_default();
    env.iter()
        .map(|(name, value)| {
            let in_full = ALLOWED.contains(&name.as_str())
                || ALLOWED_PREFIXES
                    .iter()
                    .any(|prefix| name.starts_with(prefix))
                || extra.contains(&name.as_str());
            let entry = if in_full {
                EnvEntry::Value(value.clone())
            } else {
                let digest = Sha256::digest(value.as_bytes());
                let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
                EnvEntry::sha256(hex).expect("a SHA-256 is 64 hex digits")
            };
            (name.clone(), entry)
        })
        .collect()
}

/// The checkout `cwd` is in, or `None` when it is not in a repository, has
/// no commit, or `git` cannot be run. Untracked files do not make it dirty.
fn checkout(cwd: &Path, cap: usize) -> Option<GitRecord> {
    let commit = git(cwd, &["rev-parse", "HEAD"], usize::MAX)?;
    let commit = String::from_utf8(commit.0).ok()?.trim().to_owned();
    // When these fail the commit is still known: the tree is reported as
    // dirty, with whatever diff could be read.
    let clean = git(
        cwd,
        &["status", "--porcelain", "--untracked-files=no"],
        usize::MAX,
    )
    .is_some_and(|(status, _)| status.iter().all(u8::is_ascii_whitespace));
    if clean {
        return Some(GitRecord::clean(commit));
    }
    let (diff, truncated) =
        git(cwd, &["diff", "HEAD", "--no-ext-diff", "--no-color"], cap).unwrap_or_default();
    Some(GitRecord::dirty(
        commit,
        String::from_utf8_lossy(&diff),
        truncated,
    ))
}

/// Runs `git args` in `cwd` and returns the first `cap` bytes of its output
/// and whether there was more, or `None` when it fails.
fn git(cwd: &Path, args: &[&str], cap: usize) -> Option<(Vec<u8>, bool)> {
    let mut child = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("GIT_OPTIONAL_LOCKS", "0")
        // These would override `cwd` as the place to look.
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut output = Vec::new();
    let limit = u64::try_from(cap).unwrap_or(u64::MAX).saturating_add(1);
    let read = child.stdout.take()?.take(limit).read_to_end(&mut output);
    let truncated = output.len() > cap;
    if truncated {
        // Git may be blocked writing the rest.
        let _ = child.kill();
    }
    let status = child.wait().ok()?;
    read.ok()?;
    if !truncated && !status.success() {
        return None;
    }
    output.truncate(cap);
    Some((output, truncated))
}
