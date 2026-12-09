//! Run execution. Each run is one orchestrator session (Claude Code) that calls the project's agents as
//! its subagents. The engine only prepares the run's branch and worktree, starts or resumes that session,
//! commits the work, and runs the project's test command at the end.
//!
//! `mod.rs` holds the [`Engine`] and its public API; `runs.rs` the execution loop, `worktree.rs` merge and
//! cleanup, `events.rs` activity and subagent bookkeeping, `prompts.rs` what the sessions are told, and
//! `guards.rs` the orchestrator's tool guard.

mod events;
mod guards;
mod prompts;
mod runs;
#[cfg(test)]
mod tests;
mod worktree;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use parking_lot::Mutex;
use tokio_util::sync::CancellationToken;

use crate::briefs;
use crate::error::coded;
use crate::git;
use crate::library::load_project_agents;
use crate::paths::{clip, now, orch_home, project_runs_dir, worktrees_root};
use crate::projects::{get_project, load_config};
use crate::settings::{self, Settings};
use crate::store::{SharedRun, Store};
use crate::system_agents::resolve_chat_model;
use crate::types::*;

/// Agent name of the run's orchestrator session in invocation records.
pub const ORCHESTRATOR: &str = "orchestrator";
const LEFTOVERS_DIR: &str = "leftovers";
/// Times a failing test suite goes back to the orchestrator before the run fails.
const FIX_ROUNDS: u32 = 2;
/// Longest report kept for a run or an agent call: enough for any real report, while bounding the run file.
const REPORT_MAX: usize = 20_000;
/// Tools the orchestrator itself uses to look at the work. Its session's tool list also caps what its
/// subagents may use, so every agent's tools are added to it.
const ORCHESTRATOR_TOOLS: [&str; 5] = ["Agent", "Read", "Glob", "Grep", "Bash"];

/// Caps running orchestrator sessions across all runs. The limit is read on every wait, so changing the
/// setting applies to the next run without a restart. `ORCH_MAX_AGENTS`, when set, overrides the setting.
#[derive(Default)]
pub(crate) struct GlobalSlots {
    running: Mutex<usize>,
    freed: tokio::sync::Notify,
}

/// A held slot; dropping it frees the slot and wakes waiters.
pub(crate) struct GlobalPermit(Arc<GlobalSlots>);

impl Drop for GlobalPermit {
    fn drop(&mut self) {
        *self.0.running.lock() -= 1;
        self.0.freed.notify_waiters();
    }
}

impl GlobalSlots {
    /// The cap on parallel orchestrator sessions.
    fn limit() -> usize {
        std::env::var("ORCH_MAX_AGENTS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(settings::current().max_parallel_runs as usize)
            .max(1)
    }

    async fn acquire(self: Arc<Self>) -> GlobalPermit {
        loop {
            let freed = self.freed.notified();
            tokio::pin!(freed);
            freed.as_mut().enable();
            {
                let mut n = self.running.lock();
                if *n < Self::limit() {
                    *n += 1;
                    return GlobalPermit(self.clone());
                }
            }
            // Wake now and then too, so a raised limit is noticed while runs are still going.
            let _ = tokio::time::timeout(Duration::from_secs(2), freed).await;
        }
    }
}

/// What one execution of a run needs: the project, its config and the run's worktree.
struct Ctx {
    run_id: String,
    run: SharedRun,
    project: Project,
    config: ProjectConfig,
    settings: Settings,
    worktree: PathBuf,
    token: CancellationToken,
    /// Labels of agent calls still working when the last orchestrator session ended (and so were stopped).
    cut: Mutex<Vec<String>>,
    /// Guides put into the worktree for the session (relative paths); taken out again before each commit.
    placed: Mutex<Vec<String>>,
}

/// Runs and drives all runs: owns the run store, the global agent slots and the per-run cancel state.
pub struct Engine {
    pub store: Arc<Store>,
    global_slots: Arc<GlobalSlots>,
    active: Mutex<HashSet<String>>,
    tokens: Mutex<HashMap<String, CancellationToken>>,
    /// Why a run must stop (user cancel).
    stop_reason: Mutex<HashMap<String, (RunStatus, String)>>,
    last_activity_save: Mutex<HashMap<String, Instant>>,
}

impl Engine {
    /// An engine over `store`; no run starts until [`Engine::create_run`] or [`Engine::resume`].
    pub fn new(store: Arc<Store>) -> Arc<Self> {
        Arc::new(Self {
            store,
            global_slots: Arc::new(GlobalSlots::default()),
            active: Mutex::new(HashSet::new()),
            tokens: Mutex::new(HashMap::new()),
            stop_reason: Mutex::new(HashMap::new()),
            last_activity_save: Mutex::new(HashMap::new()),
        })
    }

    /// Mutate a run and persist + broadcast the result.
    fn update<R>(&self, run: &SharedRun, f: impl FnOnce(&mut Run) -> R) -> R {
        let mut guard = run.lock();
        let out = f(&mut guard);
        let _ = self.store.save(&mut guard);
        out
    }

    fn info(&self, run_id: &str, text: impl Into<String>) {
        self.store.log(run_id, None, LogKind::Info, text);
    }

    /// Execute (or continue) the run in the background.
    pub fn spawn_execute(self: &Arc<Self>, run_id: String) {
        let engine = self.clone();
        tokio::spawn(async move { engine.execute(run_id).await });
    }

    // ---- public API

    /// `uncommitted` says what to do when the project folder has uncommitted changes, which a run can't
    /// see (it starts from the last commit): `None` refuses (code DIRTY), `"commit"` commits them first,
    /// `"ignore"` starts from the last commit without them.
    pub async fn create_run(
        self: &Arc<Self>,
        project_id: &str,
        prompt: &str,
        model_override: Option<String>,
        uncommitted: Option<&str>,
    ) -> Result<Run> {
        let project = get_project(project_id)?;
        let prompt = prompt.trim();
        if prompt.is_empty() {
            bail!("prompt is empty");
        }

        let repo = Path::new(&project.path);
        let dirty = git::dirty_files(repo).await?;
        let mut committed = None;
        if !dirty.is_empty() {
            match uncommitted {
                Some("commit") => {
                    git::commit_user_changes(
                        repo,
                        "Work in progress (saved before starting a Shipyard run)",
                    )
                    .await?;
                    committed = Some(dirty.len());
                }
                Some("ignore") => {}
                Some(other) => bail!(
                    "unknown option \"{other}\" for uncommitted changes (use commit or ignore)"
                ),
                None => {
                    return Err(coded(
                        "DIRTY",
                        format!(
                            "{} has uncommitted changes, and a run only sees committed files: {}",
                            project.path,
                            worktree::dirty_summary(&dirty)
                        ),
                    ));
                }
            }
        }

        let stamp = chrono::Utc::now().format("%Y%m%d%H%M%S");
        let id = format!("{stamp}-{:04x}", rand::random::<u16>());
        let dir = project_runs_dir(&project.path).join(&id);
        let artifacts = dir.join("artifacts");
        tokio::fs::create_dir_all(&artifacts).await?;
        let branch = format!("shipyard/{id}/main");
        let worktree = worktrees_root().join(&project.id).join(&id).join("main");
        let base_commit = git::head_commit(repo).await?;
        let base_dirty = git::is_dirty(repo).await?;
        let run = Run {
            id: id.clone(),
            project_id: project.id.clone(),
            prompt: prompt.to_string(),
            status: RunStatus::Queued,
            created_at: now(),
            updated_at: now(),
            base_branch: git::current_branch(repo).await?,
            base_commit: base_commit.clone(),
            base_dirty,
            branch: branch.clone(),
            worktree: worktree.display().to_string(),
            artifacts_dir: artifacts.display().to_string(),
            model_override: model_override.filter(|m| !m.is_empty()),
            session_id: None,
            summary: None,
            learned: vec![],
            guides: vec![],
            invocations: vec![],
            error: None,
            merged: None,
            activity: None,
            follow_ups: vec![],
        };
        git::add_worktree(repo, &worktree, &branch, &base_commit).await?;
        self.store.create(run.clone(), dir)?;
        if let Some(n) = committed {
            self.info(&id, format!("Committed your {n} uncommitted file(s) in {} before starting, so the run includes them.", project.path));
        }
        if base_dirty {
            self.info(
                &id,
                format!(
                    "Note: {} has uncommitted changes; the run starts from the last commit ({}) and does not include them.",
                    project.path,
                    &base_commit[..8.min(base_commit.len())]
                ),
            );
        }
        self.spawn_execute(id);
        Ok(run)
    }

    /// Continue a stopped run with a user message (also the answer when the run asked a question), on the
    /// same branch and worktree. The orchestrator's session is resumed with the message.
    pub async fn follow_up(self: &Arc<Self>, run_id: &str, message: &str) -> Result<Run> {
        let message = message.trim();
        if message.is_empty() {
            bail!("message is empty");
        }
        let run = self.store.get(run_id)?;
        let (project_id, branch, worktree) = {
            let r = run.lock();
            (
                r.project_id.clone(),
                r.branch.clone(),
                PathBuf::from(&r.worktree),
            )
        };
        // The status turns final just before `active` is cleared; wait out that window.
        for _ in 0..20 {
            if !self.active.lock().contains(run_id) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        follow_up_allowed(run.lock().status, self.active.lock().contains(run_id))?;
        let project = get_project(&project_id)?;
        git::ensure_worktree(Path::new(&project.path), &worktree, &branch).await?;
        let start_commit = git::head_commit(&worktree).await?;
        let n = self.update(&run, |r| {
            follow_up_allowed(r.status, self.active.lock().contains(run_id))?;
            let n = r.follow_ups.len() as u32 + 1;
            r.follow_ups.push(FollowUp {
                n,
                message: message.to_string(),
                created_at: now(),
                start_commit,
                delivered: false,
            });
            r.status = RunStatus::Queued;
            r.error = None;
            Ok::<_, anyhow::Error>(n)
        })?;
        self.info(run_id, format!("Follow-up {n}: {}", clip(message, 200)));
        self.spawn_execute(run_id.to_string());
        self.store.snapshot(run_id)
    }

    /// Stop a run: its sessions are cancelled and it ends as `cancelled`. A finished run is left alone.
    pub fn cancel(&self, run_id: &str) -> Result<()> {
        let run = self.store.get(run_id)?;
        if matches!(
            run.lock().status,
            RunStatus::Completed | RunStatus::Failed | RunStatus::Cancelled
        ) {
            return Ok(());
        }
        self.stop_reason.lock().insert(
            run_id.to_string(),
            (RunStatus::Cancelled, "cancelled by user".into()),
        );
        if let Some(t) = self.tokens.lock().get(run_id) {
            t.cancel();
        }
        if !self.active.lock().contains(run_id) {
            self.update(&run, |r| r.status = RunStatus::Cancelled);
        }
        self.info(run_id, "Run cancelled.");
        Ok(())
    }

    /// Pick a stopped run up again: the orchestrator continues its session where it stopped.
    pub fn resume(self: &Arc<Self>, run_id: &str) -> Result<()> {
        if self.active.lock().contains(run_id) {
            bail!("run is already executing");
        }
        let run = self.store.get(run_id)?;
        self.update(&run, |r| {
            if !matches!(
                r.status,
                RunStatus::Failed | RunStatus::Interrupted | RunStatus::Cancelled
            ) {
                bail!("cannot resume a {} run", status_name(r.status));
            }
            r.error = None;
            Ok(())
        })?;
        self.info(run_id, "Resuming run.");
        self.spawn_execute(run_id.to_string());
        Ok(())
    }

    /// The run branch's changes against its base commit.
    pub async fn run_diff(&self, run_id: &str) -> Result<git::Diff> {
        let snap = self.store.snapshot(run_id)?;
        let project = get_project(&snap.project_id)?;
        git::diff(Path::new(&project.path), &snap.base_commit, &snap.branch).await
    }

    /// Rewrite every enabled agent's brief from the project as it is now.
    pub async fn retailor(&self, project_id: &str) -> Result<briefs::Briefs> {
        let project = get_project(project_id)?;
        let config = load_config(&project);
        let agents = load_project_agents(&project);
        let list: Vec<&AgentDef> = agents.values().collect();
        let model = resolve_chat_model(None, config.models.as_ref(), &settings::current());
        let log = orch_home()
            .join("briefs")
            .join(format!("{project_id}.log.jsonl"));
        let new = briefs::generate(
            Path::new(&project.path),
            &list,
            &model,
            log,
            CancellationToken::new(),
        )
        .await?;
        briefs::save_async(project_id, new).await
    }
}

// ---------------------------------------------------------------- helpers

fn status_name(s: RunStatus) -> String {
    serde_json::to_value(s)
        .ok()
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_default()
}

pub(crate) fn follow_up_allowed(status: RunStatus, active: bool) -> Result<()> {
    if active || matches!(status, RunStatus::Queued | RunStatus::Running) {
        return Err(coded(
            "CONFLICT",
            "the run is still working — wait for it to stop, or cancel it",
        ));
    }
    Ok(())
}
