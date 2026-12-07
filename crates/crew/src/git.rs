//! Thin async wrappers over the git CLI: worktrees, commits, merges.

use std::fs;
use std::path::Path;

use anyhow::{Result, bail};
use tokio::process::Command;

pub struct GitOut {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

const AUTHOR: [&str; 4] = ["-c", "user.name=Shipyard", "-c", "user.email=shipyard@localhost"];

pub async fn git(cwd: &Path, args: &[&str], allow_fail: bool) -> Result<GitOut> {
    let out = Command::new("git").args(args).current_dir(cwd).kill_on_drop(true).output().await;
    let out = match out {
        Ok(o) => o,
        Err(e) => bail!("could not run git in {}: {e}", cwd.display()),
    };
    let res = GitOut {
        code: out.status.code().unwrap_or(1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    };
    if res.code != 0 && !allow_fail {
        bail!("git {} failed in {}:\n{}", args.join(" "), cwd.display(), if res.stderr.is_empty() { &res.stdout } else { &res.stderr });
    }
    Ok(res)
}

async fn out(cwd: &Path, args: &[&str]) -> Result<String> {
    Ok(git(cwd, args, false).await?.stdout.trim().to_string())
}

pub async fn is_repo(dir: &Path) -> bool {
    matches!(git(dir, &["rev-parse", "--is-inside-work-tree"], true).await, Ok(o) if o.stdout.trim() == "true")
}

pub async fn has_commits(dir: &Path) -> bool {
    matches!(git(dir, &["rev-parse", "--verify", "HEAD"], true).await, Ok(o) if o.code == 0)
}

/// git init + initial commit so worktrees have something to branch from.
pub async fn init_repo(dir: &Path) -> Result<()> {
    if !is_repo(dir).await {
        git(dir, &["init", "-q"], false).await?;
    }
    if !has_commits(dir).await {
        git(dir, &["add", "-A"], false).await?;
        let mut args = AUTHOR.to_vec();
        args.extend(["commit", "-q", "--allow-empty", "-m", "Initial commit"]);
        git(dir, &args, false).await?;
    }
    Ok(())
}

pub async fn current_branch(dir: &Path) -> Result<String> {
    out(dir, &["rev-parse", "--abbrev-ref", "HEAD"]).await
}

pub async fn head_commit(dir: &Path) -> Result<String> {
    out(dir, &["rev-parse", "HEAD"]).await
}

/// The user's own changes: tracked and untracked, ignoring Shipyard's `.orchestrator` folder.
const USER_FILES: [&str; 3] = ["--", ".", ":(exclude).orchestrator"];

/// Dirty means tracked/untracked changes, ignoring the orchestrator's own folder.
pub async fn is_dirty(dir: &Path) -> Result<bool> {
    Ok(!dirty_files(dir).await?.is_empty())
}

/// Paths with uncommitted changes (same scope as `is_dirty`).
pub async fn dirty_files(dir: &Path) -> Result<Vec<String>> {
    let mut args = vec!["status", "--porcelain"];
    args.extend(USER_FILES);
    let s = git(dir, &args, false).await?.stdout;
    Ok(s.lines().filter(|l| l.len() > 3).map(|l| l[3..].trim_matches('"').to_string()).collect())
}

/// Commit the user's changes (same scope as `is_dirty`), authored by the user's own git identity.
pub async fn commit_user_changes(dir: &Path, message: &str) -> Result<()> {
    let mut add = vec!["add", "-A"];
    add.extend(USER_FILES);
    git(dir, &add, false).await?;
    git(dir, &["commit", "-q", "-m", message], false).await?;
    Ok(())
}

/// Put the user's changes aside (including untracked files).
pub async fn stash_user_changes(dir: &Path, message: &str) -> Result<()> {
    let mut args = vec!["stash", "push", "-u", "-q", "-m", message];
    args.extend(USER_FILES);
    git(dir, &args, false).await?;
    Ok(())
}

/// Restore the most recent stash. If it doesn't apply cleanly, the working tree is reset to HEAD
/// and the stash is kept, so nothing is lost: returns false in that case.
pub async fn restore_stash(dir: &Path) -> Result<bool> {
    if git(dir, &["stash", "pop", "-q"], true).await?.code == 0 {
        return Ok(true);
    }
    git(dir, &["reset", "-q", "--hard", "HEAD"], true).await?;
    Ok(false)
}

/// Keep run data out of git without touching the user's tracked .gitignore.
pub async fn exclude_from_git(repo: &Path, pattern: &str) -> Result<()> {
    let git_dir = repo.join(out(repo, &["rev-parse", "--git-common-dir"]).await?);
    let file = git_dir.join("info").join("exclude");
    fs::create_dir_all(file.parent().unwrap())?;
    let existing = fs::read_to_string(&file).unwrap_or_default();
    if !existing.lines().any(|l| l == pattern) {
        let sep = if existing.is_empty() || existing.ends_with('\n') { "" } else { "\n" };
        fs::write(&file, format!("{existing}{sep}{pattern}\n"))?;
    }
    Ok(())
}

pub async fn branch_exists(repo: &Path, branch: &str) -> bool {
    let r = format!("refs/heads/{branch}");
    matches!(git(repo, &["rev-parse", "--verify", "--quiet", &r], true).await, Ok(o) if o.code == 0)
}

pub async fn add_worktree(repo: &Path, dir: &Path, branch: &str, from: &str) -> Result<()> {
    git(repo, &["worktree", "prune"], false).await?;
    if let Some(parent) = dir.parent() {
        fs::create_dir_all(parent)?;
    }
    let d = dir.to_string_lossy();
    if branch_exists(repo, branch).await {
        git(repo, &["worktree", "add", "-f", &d, branch], false).await?;
    } else {
        git(repo, &["worktree", "add", "-f", "-b", branch, &d, from], false).await?;
    }
    Ok(())
}

/// Make sure the run's worktree exists, re-adding it from the existing branch if it was removed.
pub async fn ensure_worktree(repo: &Path, dir: &Path, branch: &str) -> Result<()> {
    if dir.join(".git").exists() {
        return Ok(());
    }
    if !branch_exists(repo, branch).await {
        bail!("branch {branch} no longer exists");
    }
    add_worktree(repo, dir, branch, branch).await
}

pub async fn remove_worktree(repo: &Path, dir: &Path) {
    let _ = git(repo, &["worktree", "remove", "--force", &dir.to_string_lossy()], true).await;
    let _ = fs::remove_dir_all(dir);
    let _ = git(repo, &["worktree", "prune"], true).await;
}

pub async fn delete_branch(repo: &Path, branch: &str) {
    let _ = git(repo, &["branch", "-D", branch], true).await;
}

async fn git_dir(cwd: &Path) -> Result<std::path::PathBuf> {
    Ok(cwd.join(out(cwd, &["rev-parse", "--git-dir"]).await?))
}

/// Commit everything in the worktree. Returns false when there was nothing to commit.
pub async fn commit_all(cwd: &Path, message: &str) -> Result<bool> {
    git(cwd, &["add", "-A"], false).await?;
    let staged = git(cwd, &["diff", "--cached", "--quiet"], true).await?.code != 0;
    let merging = git_dir(cwd).await?.join("MERGE_HEAD").exists();
    if !staged && !merging {
        return Ok(false);
    }
    let mut args = AUTHOR.to_vec();
    args.extend(["commit", "-q", "--no-verify", "-m", message]);
    git(cwd, &args, false).await?;
    Ok(true)
}

pub async fn unmerged_files(cwd: &Path) -> Result<Vec<String>> {
    let s = out(cwd, &["diff", "--name-only", "--diff-filter=U"]).await?;
    Ok(s.lines().filter(|l| !l.is_empty()).map(String::from).collect())
}

pub enum MergeResult {
    Clean,
    Conflicts(Vec<String>),
}

/// Merge `branch` into the worktree at `cwd`. On conflict the merge is left in progress.
pub async fn merge(cwd: &Path, branch: &str, message: &str) -> Result<MergeResult> {
    let mut args = AUTHOR.to_vec();
    args.extend(["merge", "--no-ff", "--no-verify", "-m", message, branch]);
    let r = git(cwd, &args, true).await?;
    if r.code == 0 {
        return Ok(MergeResult::Clean);
    }
    let conflicts = unmerged_files(cwd).await?;
    if conflicts.is_empty() {
        bail!("merge of {branch} failed: {}", if r.stderr.is_empty() { r.stdout } else { r.stderr });
    }
    Ok(MergeResult::Conflicts(conflicts))
}

pub async fn abort_merge(cwd: &Path) {
    let _ = git(cwd, &["merge", "--abort"], true).await;
}

pub async fn diff(repo: &Path, base: &str, branch: &str) -> Result<(String, String)> {
    let range = format!("{base}...{branch}");
    let stat = out(repo, &["diff", "--stat", &range]).await?;
    let patch = git(repo, &["diff", &range], false).await?.stdout;
    Ok((stat, patch))
}
