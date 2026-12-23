//! Read-only git adapter. Only a fixed set of `git` subcommands is ever run,
//! always with separate argv entries (never through a shell), and object names
//! are validated as hex before use.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::context::{ChangedFile, GitContext};
use crate::error::{EvalError, Result};
use crate::limits::Limits;
use crate::validate::check_path;

/// Run git with bounded stdout. stderr is drained on a separate thread so a
/// chatty git cannot deadlock the pipe. The process is killed if stdout
/// exceeds `limit`.
fn run_git_limited(repo: &Path, args: &[&str], limit: usize) -> Result<Vec<u8>> {
    let mut child = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| EvalError::git(format!("failed to run git: {e}")))?;
    let stderr_handle = {
        let mut stderr = child.stderr.take();
        std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(pipe) = stderr.as_mut() {
                let _ = pipe.take(64 * 1024).read_to_string(&mut text);
            }
            text
        })
    };
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| EvalError::git("git stdout was not captured"))?;
    let mut out = Vec::new();
    stdout
        .by_ref()
        .take(limit as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| EvalError::git(format!("failed to read git output: {e}")))?;
    if out.len() > limit {
        let _ = child.kill();
        let _ = child.wait();
        let _ = stderr_handle.join();
        return Err(EvalError::git(format!("git output exceeded {limit} bytes")));
    }
    let status = child
        .wait()
        .map_err(|e| EvalError::git(format!("failed to wait for git: {e}")))?;
    let stderr = stderr_handle.join().unwrap_or_default();
    if !status.success() {
        let stderr = stderr.chars().take(500).collect::<String>();
        return Err(EvalError::git(format!(
            "git {:?} failed ({}): {}",
            args,
            status,
            stderr.trim()
        )));
    }
    Ok(out)
}

fn run_git(repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
    run_git_limited(repo, args, 1024 * 1024)
}

fn resolve(repo: &Path, rev: &str) -> Result<String> {
    // `rev` is either "HEAD" or an already validated hex object name.
    let rev = if rev == "HEAD" {
        "HEAD^{commit}".to_string()
    } else {
        format!("{rev}^{{commit}}")
    };
    let out = run_git(repo, &["rev-parse", "--verify", &rev])?;
    let sha = String::from_utf8_lossy(&out).trim().to_string();
    if sha.is_empty() || !sha.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(EvalError::git(format!(
            "could not resolve revision {rev:?}"
        )));
    }
    Ok(sha)
}

/// Collect read-only facts for a repository. `base` must be a hex object name;
/// `head` may be a hex object name, "HEAD", or None (HEAD).
pub fn collect(
    repo: &Path,
    base: Option<&str>,
    head: Option<&str>,
    limits: &Limits,
) -> Result<GitContext> {
    if !repo.is_dir() {
        return Err(EvalError::git(format!(
            "repository path {} is not a directory",
            repo.display()
        )));
    }
    if let Some(base) = base {
        crate::validate::check_sha("base", base)?;
    }
    if let Some(head) = head {
        if head != "HEAD" {
            crate::validate::check_sha("head", head)?;
        }
    }
    let head_sha = resolve(repo, head.unwrap_or("HEAD"))?;
    let base_sha = match base {
        Some(base) => Some(resolve(repo, base)?),
        None => None,
    };
    let branch = run_git(repo, &["rev-parse", "--abbrev-ref", "HEAD"])
        .map(|out| String::from_utf8_lossy(&out).trim().to_string())
        .ok()
        .filter(|b| !b.is_empty() && b != "HEAD");
    let mut changed_files = Vec::new();
    if let Some(base) = &base_sha {
        let out = run_git_limited(
            repo,
            &["diff", "--name-status", "-z", base, &head_sha, "--"],
            limits.max_input_bytes,
        )?;
        let tokens: Vec<&[u8]> = out.split(|b| *b == 0).collect();
        let mut i = 0;
        while i < tokens.len() {
            let token = tokens[i];
            if token.is_empty() {
                i += 1;
                continue;
            }
            let token = String::from_utf8_lossy(token).to_string();
            let status = token.chars().next().unwrap_or('?').to_string();
            let mut path = token.chars().skip(1).collect::<String>();
            path = path.trim_start_matches(['\t', ' ']).to_string();
            if path.is_empty() {
                // Rename/copy: status, then old path, then new path.
                if i + 2 < tokens.len() {
                    path = String::from_utf8_lossy(tokens[i + 2]).to_string();
                    i += 2;
                }
            }
            i += 1;
            if path.is_empty() {
                continue;
            }
            check_path(&path)?;
            if changed_files.len() >= limits.max_changed_files {
                return Err(EvalError::git(format!(
                    "more than {} changed files",
                    limits.max_changed_files
                )));
            }
            changed_files.push(ChangedFile {
                path,
                status,
                additions: None,
                deletions: None,
                blob_sha: None,
            });
        }
    }
    Ok(GitContext {
        head_sha,
        base_sha,
        branch,
        changed_files,
    })
}

/// Blob object name of `path` at `head`, used to check FileHash evidence.
pub fn blob_sha(repo: &Path, head: &str, path: &str) -> Result<Option<String>> {
    crate::validate::check_sha("head", head)?;
    check_path(path)?;
    let out = run_git(repo, &["ls-tree", "-z", head, "--", path])?;
    // "<mode> <type> <sha>\t<path>\0"
    let text = String::from_utf8_lossy(&out);
    let Some(record) = text.split('\0').find(|r| !r.is_empty()) else {
        return Ok(None);
    };
    let Some((meta, _path)) = record.split_once('\t') else {
        return Ok(None);
    };
    let sha = meta.split_whitespace().nth(2).map(str::to_string);
    Ok(sha)
}

/// Downgrade FileHash evidence whose declared artifact hash does not match the
/// blob at HEAD. A mismatch is INVALID, not merely unverified: the evidence
/// does not describe what it claims.
pub fn verify_file_hash_evidence(
    repo: &Path,
    head: &str,
    evidence: &mut [crate::evidence::Evidence],
) -> Result<()> {
    use crate::evidence::{EvidenceKind, EvidenceState};
    for ev in evidence.iter_mut() {
        if ev.kind != EvidenceKind::FileHash {
            continue;
        }
        let (Some(path), Some(expected)) = (&ev.path, &ev.artifact_hash) else {
            continue;
        };
        if let Some(actual) = blob_sha(repo, head, path)? {
            if !actual.eq_ignore_ascii_case(expected) && !actual.starts_with(expected) {
                ev.state = Some(EvidenceState::Invalid);
            } else if ev.observed {
                ev.state = Some(EvidenceState::Verified);
            }
        }
    }
    Ok(())
}
