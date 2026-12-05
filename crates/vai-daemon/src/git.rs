//! Reads the git checkout a directory is in, by running `git`.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

use vai_proto::GitRecord;

/// The commit `HEAD` names in the checkout `cwd` is in, or `None` when `cwd`
/// is not in a repository, it has no commit, or `git` cannot be run.
pub fn commit(cwd: &Path) -> Option<String> {
    let commit = run(cwd, &["rev-parse", "HEAD"], usize::MAX)?;
    Some(String::from_utf8(commit.0).ok()?.trim().to_owned())
}

/// Whether tracked files of the checkout `cwd` is in differ from `HEAD`
/// (untracked files do not count), or `None` when `git status` fails.
pub fn dirty(cwd: &Path) -> Option<bool> {
    let (status, _) = run(
        cwd,
        &["status", "--porcelain", "--untracked-files=no"],
        usize::MAX,
    )?;
    Some(!status.iter().all(u8::is_ascii_whitespace))
}

/// The checkout `cwd` is in, with `git diff HEAD` cut at `cap` bytes when it
/// is dirty, or `None` as [`commit`]. When only `git status` fails, the
/// checkout is reported as dirty.
pub fn checkout(cwd: &Path, cap: usize) -> Option<GitRecord> {
    let commit = commit(cwd)?;
    if !dirty(cwd).unwrap_or(true) {
        return Some(GitRecord::clean(commit));
    }
    // The commit is known even when the diff cannot be read.
    let (diff, truncated) =
        run(cwd, &["diff", "HEAD", "--no-ext-diff", "--no-color"], cap).unwrap_or_default();
    Some(GitRecord::dirty(
        commit,
        String::from_utf8_lossy(&diff),
        truncated,
    ))
}

/// Runs `git args` in `cwd` and returns the first `cap` bytes of its output
/// and whether there was more, or `None` when it fails.
fn run(cwd: &Path, args: &[&str], cap: usize) -> Option<(Vec<u8>, bool)> {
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
