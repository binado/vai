//! What the client records about where a job came from: its environment, with
//! only an allowlist of values kept in full, and its git checkout.

use std::collections::BTreeMap;
use std::path::Path;

use sha2::{Digest, Sha256};
use vai_proto::{EnvEntry, Provenance};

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
    match vai_daemon::git::checkout(cwd, DIFF_CAP) {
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
