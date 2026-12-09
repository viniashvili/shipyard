//! A run's project copy (git worktree): merging it into the base branch, cleaning it up, and keeping it
//! free of what must not be committed.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

use super::{Ctx, Engine, LEFTOVERS_DIR};
use crate::error::coded;
use crate::fsutil::asyncfs;
use crate::git::{self, MergeResult};
use crate::guides;
use crate::lessons;
use crate::paths::{clip, worktrees_root};
use crate::projects::get_project;
use crate::types::*;

/// Up to eight changed paths for a message, then "and N more".
pub(super) fn dirty_summary(dirty: &[String]) -> String {
    let shown: Vec<&str> = dirty.iter().take(8).map(String::as_str).collect();
    let more = if dirty.len() > 8 {
        format!(" and {} more", dirty.len() - 8)
    } else {
        String::new()
    };
    format!("{}{more}", shown.join(", "))
}

impl Engine {
    /// Merge a completed run into its base branch in the project folder.
    /// If the folder has uncommitted changes, `uncommitted` says what to do with them:
    /// `None` refuses (code DIRTY), `"commit"` commits them first, `"stash"` sets them aside and
    /// restores them after the merge. Returns a note for the user when something needs attention.
    pub async fn merge_run(
        &self,
        run_id: &str,
        uncommitted: Option<&str>,
        message: Option<String>,
    ) -> Result<Option<String>> {
        let snap = self.store.snapshot(run_id)?;
        let project = get_project(&snap.project_id)?;
        let repo = Path::new(&project.path);
        if snap.status != RunStatus::Completed {
            bail!("only completed runs can be merged — resume or fix it first");
        }
        if snap.merged == Some(true) {
            bail!("already merged");
        }
        let current = git::current_branch(repo).await?;
        if current != snap.base_branch {
            bail!(
                "check out \"{}\" in {} first (currently on \"{current}\")",
                snap.base_branch,
                project.path
            );
        }

        let dirty = git::dirty_files(repo).await?;
        let mut stashed = false;
        if !dirty.is_empty() {
            match uncommitted {
                Some("commit") => {
                    let message = message
                        .map(|m| m.trim().to_string())
                        .filter(|m| !m.is_empty())
                        .unwrap_or_else(|| {
                            format!(
                                "Work in progress (saved before merging Shipyard run {})",
                                snap.id
                            )
                        });
                    git::commit_user_changes(repo, &message).await?;
                    self.info(
                        run_id,
                        format!(
                            "Committed your {} uncommitted file(s) before merging: \"{message}\"",
                            dirty.len()
                        ),
                    );
                }
                Some("stash") => {
                    git::stash_user_changes(
                        repo,
                        &format!("Shipyard: before merging run {}", snap.id),
                    )
                    .await?;
                    stashed = true;
                }
                Some(other) => bail!(
                    "unknown option \"{other}\" for uncommitted changes (use commit or stash)"
                ),
                None => {
                    return Err(coded(
                        "DIRTY",
                        format!(
                            "{} has uncommitted changes: {}",
                            project.path,
                            dirty_summary(&dirty)
                        ),
                    ));
                }
            }
        }

        let first_line = snap.prompt.lines().next().unwrap_or_default();
        let msg = format!("Merge Shipyard run {}: {}", snap.id, clip(first_line, 60));
        let merged = git::merge(repo, &snap.branch, &msg).await;
        if !matches!(merged, Ok(MergeResult::Clean)) {
            git::abort_merge(repo).await;
            if stashed {
                git::restore_stash(repo).await?;
            }
            return match merged {
                Ok(MergeResult::Conflicts(files)) => bail!(
                    "merge conflicts in: {} — merge {} manually",
                    files.join(", "),
                    snap.branch
                ),
                Err(e) => Err(e),
                Ok(MergeResult::Clean) => Ok(None),
            };
        }

        // What the team has learned (from every run, merged or not) goes into the project's skills too.
        let learned = lessons::load(&project.id, repo);
        let written = lessons::write_skills(repo, &learned).and_then(|mut paths| {
            paths.extend(guides::write_to_repo(
                repo,
                &guides::list(&project.id, repo),
            )?);
            Ok(paths)
        });
        match written {
            Ok(paths) if !paths.is_empty() => {
                if let Err(e) =
                    git::commit_paths(repo, &paths, "Shipyard: update what the agents learned")
                        .await
                {
                    self.info(run_id, format!("Couldn't commit the learned lessons: {e}"));
                }
            }
            Ok(_) => {}
            Err(e) => self.info(run_id, format!("Couldn't write the learned lessons: {e}")),
        }

        let note = if stashed && !git::restore_stash(repo).await? {
            Some("Merged. Your uncommitted changes clash with the merged work, so they were not put back: they're safe in `git stash` (run `git stash pop` in the project folder and resolve).".to_string())
        } else {
            None
        };
        let run = self.store.get(run_id)?;
        self.update(&run, |r| r.merged = Some(true));
        self.info(
            run_id,
            format!(
                "Merged {} into {}.{}",
                snap.branch,
                snap.base_branch,
                if stashed && note.is_none() {
                    " Your uncommitted changes were set aside and restored."
                } else {
                    ""
                }
            ),
        );
        // The work is in the base branch now: free the run's project copy (it's recreated for follow-ups).
        git::remove_worktree(repo, Path::new(&snap.worktree)).await;
        if let Some(n) = &note {
            self.store.log(run_id, None, LogKind::Error, n.clone());
        }
        Ok(note)
    }

    /// Remove a stopped run: its worktree, branch and files.
    pub async fn delete_run(&self, run_id: &str) -> Result<()> {
        if self.active.lock().contains(run_id) {
            bail!("cancel the run first");
        }
        let snap = self.store.snapshot(run_id)?;
        let project = get_project(&snap.project_id)?;
        let repo = Path::new(&project.path);
        let run_wt = worktrees_root().join(&project.id).join(&snap.id);
        git::remove_worktree(repo, Path::new(&snap.worktree)).await;
        git::delete_branch(repo, &snap.branch).await;
        let _ = asyncfs::remove_path(&run_wt).await;
        let _ = asyncfs::remove_path(&self.store.dir(run_id)?).await;
        self.store.forget(run_id);
        Ok(())
    }

    /// Free the project copy of every merged run that isn't running.
    pub async fn prune_merged_worktrees(&self) {
        for run in self.store.list(None) {
            if run.merged != Some(true)
                || self.active.lock().contains(&run.id)
                || !Path::new(&run.worktree).exists()
            {
                continue;
            }
            if let Ok(project) = get_project(&run.project_id) {
                git::remove_worktree(Path::new(&project.path), Path::new(&run.worktree)).await;
            }
        }
    }

    /// An agent stopped mid-step leaves uncommitted edits in the worktree; the next commit would pick
    /// them up unchecked. Save them as a patch in the artifacts and start from HEAD.
    pub(super) async fn set_aside_leftovers(&self, ctx: &Ctx) -> Result<()> {
        let Some(patch) = git::set_aside(&ctx.worktree).await? else {
            return Ok(());
        };
        let dir = PathBuf::from(&ctx.run.lock().artifacts_dir).join(LEFTOVERS_DIR);
        let file = dir.join(format!(
            "run-{}.patch",
            chrono::Utc::now().format("%Y%m%d%H%M%S")
        ));
        asyncfs::write_atomic(&file, patch.into_bytes()).await?;
        self.info(
            &ctx.run_id,
            format!("Set aside unfinished changes left by a stopped agent: {}. They are not on the run's branch; apply them with `git apply` if you want them.", file.display()),
        );
        Ok(())
    }

    /// Take the guides out again before committing, so they never go into a run's branch (merges write them).
    pub(super) async fn take_guides_out(&self, ctx: &Ctx) {
        let placed = std::mem::take(&mut *ctx.placed.lock());
        for rel in placed {
            let restored = git::git(&ctx.worktree, &["checkout", "HEAD", "--", &rel], true)
                .await
                .is_ok_and(|o| o.code == 0);
            if !restored {
                let file = ctx.worktree.join(&rel);
                let _ = asyncfs::remove_path(&file).await;
                if let Some(dir) = file.parent() {
                    // Only an emptied folder goes; `remove_dir` refuses one with files in it.
                    let _ = tokio::fs::remove_dir(dir).await;
                }
            }
        }
    }
}

/// Folders (relative to `project`) with a package.json and an installed node_modules, a few levels deep.
pub(super) fn node_module_dirs(project: &Path) -> Vec<PathBuf> {
    const SKIP: [&str; 6] = [
        ".git",
        "node_modules",
        "target",
        "dist",
        ".orchestrator",
        ".next",
    ];
    let mut out = vec![];
    let mut stack = vec![(PathBuf::new(), 0usize)];
    while let Some((rel, depth)) = stack.pop() {
        let dir = project.join(&rel);
        if dir.join("package.json").is_file() && dir.join("node_modules").is_dir() {
            out.push(rel.clone());
        }
        if depth >= 3 {
            continue;
        }
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if e.file_type().is_ok_and(|t| t.is_dir())
                && !SKIP.contains(&name.as_str())
                && !name.starts_with('.')
            {
                stack.push((rel.join(&name), depth + 1));
            }
        }
    }
    out.sort();
    out
}

/// A run's worktree is a fresh checkout without installed packages, so builds and tests there fail (e.g. tsc can't
/// find @types/node). Link each node_modules the project has installed into the worktree, and keep the links out of
/// git (`node_modules/` in a .gitignore matches folders, not links).
pub(super) async fn link_dependencies(project: &Path, worktree: &Path) {
    let (p, w) = (project.to_path_buf(), worktree.to_path_buf());
    let dirs = tokio::task::spawn_blocking(move || node_module_dirs(&p))
        .await
        .unwrap_or_default();
    if dirs.is_empty() {
        return;
    }
    let _ = git::exclude_from_git(project, "node_modules").await;
    let p = project.to_path_buf();
    let _ = tokio::task::spawn_blocking(move || {
        for rel in dirs {
            let at = w.join(&rel).join("node_modules");
            if !w.join(&rel).join("package.json").is_file()
                || std::fs::symlink_metadata(&at).is_ok()
            {
                continue;
            }
            #[cfg(unix)]
            let _ = std::os::unix::fs::symlink(p.join(&rel).join("node_modules"), &at);
        }
    })
    .await;
}

/// One Rust build cache per project, shared by every run's worktree, so builds aren't repeated per run.
pub(super) fn shared_cargo_target(project_id: &str) -> PathBuf {
    crate::paths::orch_home()
        .join("cache")
        .join(project_id)
        .join("cargo-target")
}
