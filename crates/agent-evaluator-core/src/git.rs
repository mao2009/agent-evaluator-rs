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

/// Run git with bounded stdout and a wall-clock timeout. stderr and stdout are
/// drained on separate threads so a chatty or hung git cannot deadlock or
/// stall the evaluator.
fn run_git_limited(
    repo: &Path,
    args: &[&str],
    limit: usize,
    timeout: std::time::Duration,
) -> Result<Vec<u8>> {
    use std::time::Instant;
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(repo)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Own process group so a timeout can kill grandchildren too.
        command.process_group(0);
    }
    let mut child = command
        .spawn()
        .map_err(|e| EvalError::git(format!("failed to run git: {e}")))?;

    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| EvalError::git("git stdout was not captured"))?;
    let mut stderr = child.stderr.take();
    let out_handle = std::thread::spawn(move || -> std::io::Result<(Vec<u8>, bool)> {
        let mut kept = Vec::new();
        let mut buf = [0u8; 8192];
        let mut overflow = false;
        loop {
            let n = stdout.read(&mut buf)?;
            if n == 0 {
                break;
            }
            if kept.len() <= limit {
                let room = limit + 1 - kept.len();
                kept.extend_from_slice(&buf[..n.min(room)]);
            }
            if kept.len() > limit {
                // Keep draining so git can finish instead of blocking on a
                // full pipe; the caller will treat this as an error.
                overflow = true;
            }
        }
        Ok((kept, overflow))
    });
    let err_handle = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(pipe) = stderr.as_mut() {
            let mut buf = [0u8; 4096];
            let mut kept = 0usize;
            while let Ok(n) = pipe.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if kept < 64 * 1024 {
                    let room = 64 * 1024 - kept;
                    text.push_str(&String::from_utf8_lossy(&buf[..n.min(room)]));
                    kept += n.min(room);
                }
            }
        }
        text
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    #[cfg(unix)]
                    unsafe {
                        // Negative pid = process group created above.
                        libc::kill(-(child.id() as i32), libc::SIGKILL);
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_handle.join();
                    let _ = err_handle.join();
                    return Err(EvalError::git(format!(
                        "git {:?} timed out after {}s",
                        args,
                        timeout.as_secs()
                    )));
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = out_handle.join();
                let _ = err_handle.join();
                return Err(EvalError::git(format!("failed to wait for git: {e}")));
            }
        }
    };
    let (out, overflow) = out_handle
        .join()
        .map_err(|_| EvalError::git("git stdout reader panicked"))?
        .map_err(|e| EvalError::git(format!("failed to read git output: {e}")))?;
    let stderr = err_handle.join().unwrap_or_default();
    if overflow {
        return Err(EvalError::git(format!("git output exceeded {limit} bytes")));
    }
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

fn default_timeout() -> std::time::Duration {
    std::time::Duration::from_secs(30)
}

fn default_limit() -> usize {
    1024 * 1024
}

fn run_git_with(
    repo: &Path,
    args: &[&str],
    limit: usize,
    timeout: std::time::Duration,
) -> Result<Vec<u8>> {
    run_git_limited(repo, args, limit, timeout)
}

fn resolve(repo: &Path, rev: &str, limit: usize, timeout: std::time::Duration) -> Result<String> {
    // `rev` is either "HEAD" or an already validated hex object name.
    let rev = if rev == "HEAD" {
        "HEAD^{commit}".to_string()
    } else {
        format!("{rev}^{{commit}}")
    };
    let out = run_git_with(repo, &["rev-parse", "--verify", &rev], limit, timeout)?;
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
    timeout_seconds: u64,
) -> Result<GitContext> {
    let timeout = std::time::Duration::from_secs(timeout_seconds.max(1));
    let limit = limits.max_input_bytes;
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
    let head_sha = resolve(repo, head.unwrap_or("HEAD"), limit, timeout)?;
    let base_sha = match base {
        Some(base) => Some(resolve(repo, base, limit, timeout)?),
        None => None,
    };
    let branch = run_git_with(repo, &["rev-parse", "--abbrev-ref", "HEAD"], limit, timeout)
        .map(|out| String::from_utf8_lossy(&out).trim().to_string())
        .ok()
        .filter(|b| !b.is_empty() && b != "HEAD");
    let mut changed_files = Vec::new();
    if let Some(base) = &base_sha {
        let out = run_git_limited(
            repo,
            &["diff", "--name-status", "-z", base, &head_sha, "--"],
            limits.max_input_bytes,
            timeout,
        )?;
        let tokens: Vec<&[u8]> = out.split(|b| *b == 0).collect();
        let mut i = 0;
        while i < tokens.len() {
            let status_token = tokens[i];
            if status_token.is_empty() {
                i += 1;
                continue;
            }
            let status = String::from_utf8_lossy(status_token).to_string();
            let status = status.trim().to_string();
            let is_rename_or_copy = status.starts_with('R') || status.starts_with('C');
            // Require UTF-8 status token.
            let _status = std::str::from_utf8(status_token)
                .map_err(|_| EvalError::git("git diff status is not valid UTF-8".to_string()))?;
            let path = if is_rename_or_copy {
                if i + 2 >= tokens.len() {
                    return Err(EvalError::git(
                        "git diff rename/copy record is missing paths".to_string(),
                    ));
                }
                let old_bytes = tokens[i + 1];
                let new_bytes = tokens[i + 2];
                if old_bytes.is_empty() || new_bytes.is_empty() {
                    return Err(EvalError::git(
                        "git diff rename/copy record has empty path".to_string(),
                    ));
                }
                let old_path = std::str::from_utf8(old_bytes).map_err(|_| {
                    EvalError::git("git diff old path is not valid UTF-8".to_string())
                })?;
                let new_path = std::str::from_utf8(new_bytes).map_err(|_| {
                    EvalError::git("git diff new path is not valid UTF-8".to_string())
                })?;
                check_path(old_path)?;
                i += 3;
                new_path.to_string()
            } else {
                if i + 1 >= tokens.len() {
                    return Err(EvalError::git(
                        "git diff record is missing path".to_string(),
                    ));
                }
                let p_bytes = tokens[i + 1];
                if p_bytes.is_empty() {
                    return Err(EvalError::git("git diff record has empty path".to_string()));
                }
                let p = std::str::from_utf8(p_bytes)
                    .map_err(|_| EvalError::git("git diff path is not valid UTF-8".to_string()))?;
                i += 2;
                p.to_string()
            };
            if path.is_empty() {
                return Err(EvalError::git("git diff record has empty path".to_string()));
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
    let tree_sha = run_git_with(
        repo,
        &["rev-parse", &format!("{head_sha}^{{tree}}")],
        limit,
        timeout,
    )
    .map(|out| String::from_utf8_lossy(&out).trim().to_string())
    .ok()
    .filter(|s| !s.is_empty());
    let dirty = run_git_with(repo, &["status", "--porcelain"], limit, timeout)
        .map(|out| !out.is_empty())
        .unwrap_or(true);
    Ok(GitContext {
        head_sha,
        base_sha,
        branch,
        tree_sha,
        dirty,
        changed_files,
    })
}

/// Blob object name of `path` at `head`, used to check FileHash evidence.
pub fn blob_sha(repo: &Path, head: &str, path: &str) -> Result<Option<String>> {
    blob_sha_limited(repo, head, path, default_limit(), default_timeout())
}

/// Blob object name of `path` at `head`, with caller-provided bounds.
pub fn blob_sha_limited(
    repo: &Path,
    head: &str,
    path: &str,
    limit: usize,
    timeout: std::time::Duration,
) -> Result<Option<String>> {
    crate::validate::check_sha("head", head)?;
    check_path(path)?;
    let out = run_git_with(repo, &["ls-tree", "-z", head, "--", path], limit, timeout)?;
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
    verify_file_hash_evidence_limited(repo, head, evidence, default_limit(), default_timeout())
}

/// Downgrade FileHash evidence whose declared artifact hash does not match the
/// blob at HEAD, with caller-provided bounds.
pub fn verify_file_hash_evidence_limited(
    repo: &Path,
    head: &str,
    evidence: &mut [crate::evidence::Evidence],
    limit: usize,
    timeout: std::time::Duration,
) -> Result<()> {
    use crate::evidence::{EvidenceKind, EvidenceState};
    for ev in evidence.iter_mut() {
        if ev.kind != EvidenceKind::FileHash {
            continue;
        }
        let (Some(path), Some(expected)) = (&ev.path, &ev.artifact_hash) else {
            continue;
        };
        if let Some(actual) = blob_sha_limited(repo, head, path, limit, timeout)? {
            if !actual.eq_ignore_ascii_case(expected) && !actual.starts_with(expected) {
                ev.state = Some(EvidenceState::Invalid);
            } else if ev.observed {
                ev.state = Some(EvidenceState::Verified);
            }
        }
    }
    Ok(())
}
