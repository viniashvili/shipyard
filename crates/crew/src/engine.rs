//! Run execution. Each run is one orchestrator session (Claude Code) that calls the project's agents as
//! its subagents. The engine only prepares the run's branch and worktree, starts or resumes that session,
//! commits the work, and runs the project's test command at the end.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use indexmap::IndexMap;
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::checks;
use crate::claude::{self, ActivityKind, AgentCall, AgentResult, Session, SubagentEvent};
use crate::error::coded;
use crate::git::{self, MergeResult};
use crate::library::{load_project_agents, resolve_model};
use crate::models::effective_effort;
use crate::paths::{clip, ensure_dir, now, orch_home, project_runs_dir, worktrees_root};
use crate::projects::{get_project, load_config};
use crate::settings::{self, Settings};
use crate::store::{SharedRun, Store};
use crate::system_agents::resolve_chat_model;
use crate::briefs;
use crate::global_skills;
use crate::guides;
use crate::lessons::{self, Lessons};
use crate::types::*;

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

pub(crate) struct GlobalPermit(Arc<GlobalSlots>);

impl Drop for GlobalPermit {
    fn drop(&mut self) {
        *self.0.running.lock() -= 1;
        self.0.freed.notify_waiters();
    }
}

impl GlobalSlots {
    fn limit() -> usize {
        std::env::var("ORCH_MAX_AGENTS").ok().and_then(|v| v.parse().ok()).unwrap_or(settings::current().max_parallel_runs as usize).max(1)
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

/// Agent tool call id → (invocation id, agent name).
type CallIds = HashMap<String, (String, String)>;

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

    pub fn spawn_execute(self: &Arc<Self>, run_id: String) {
        let engine = self.clone();
        tokio::spawn(async move { engine.execute(run_id).await });
    }

    // ------------------------------------------------------------ public API

    /// `uncommitted` says what to do when the project folder has uncommitted changes, which a run can't
    /// see (it starts from the last commit): `None` refuses (code DIRTY), `"commit"` commits them first,
    /// `"ignore"` starts from the last commit without them.
    pub async fn create_run(self: &Arc<Self>, project_id: &str, prompt: &str, model_override: Option<String>, uncommitted: Option<&str>) -> Result<Run> {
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
                    git::commit_user_changes(repo, "Work in progress (saved before starting a Shipyard run)").await?;
                    committed = Some(dirty.len());
                }
                Some("ignore") => {}
                Some(other) => bail!("unknown option \"{other}\" for uncommitted changes (use commit or ignore)"),
                None => {
                    let shown: Vec<&str> = dirty.iter().take(8).map(String::as_str).collect();
                    let more = if dirty.len() > 8 { format!(" and {} more", dirty.len() - 8) } else { String::new() };
                    return Err(coded(
                        "DIRTY",
                        format!("{} has uncommitted changes, and a run only sees committed files: {}{more}", project.path, shown.join(", ")),
                    ));
                }
            }
        }

        let stamp = chrono::Utc::now().format("%Y%m%d%H%M%S");
        let id = format!("{stamp}-{:04x}", rand::random::<u16>());
        let dir = project_runs_dir(&project.path).join(&id);
        let artifacts = dir.join("artifacts");
        ensure_dir(&artifacts)?;
        let branch = format!("orch/{id}/main");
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
            (r.project_id.clone(), r.branch.clone(), PathBuf::from(&r.worktree))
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
            r.follow_ups.push(FollowUp { n, message: message.to_string(), created_at: now(), start_commit, delivered: false });
            r.status = RunStatus::Queued;
            r.error = None;
            Ok::<_, anyhow::Error>(n)
        })?;
        self.info(run_id, format!("Follow-up {n}: {}", clip(message, 200)));
        self.spawn_execute(run_id.to_string());
        self.store.snapshot(run_id)
    }

    pub fn cancel(&self, run_id: &str) -> Result<()> {
        let run = self.store.get(run_id)?;
        if matches!(run.lock().status, RunStatus::Completed | RunStatus::Failed | RunStatus::Cancelled) {
            return Ok(());
        }
        self.stop_reason.lock().insert(run_id.to_string(), (RunStatus::Cancelled, "cancelled by user".into()));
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
            if !matches!(r.status, RunStatus::Failed | RunStatus::Interrupted | RunStatus::Cancelled) {
                bail!("cannot resume a {} run", status_name(r.status));
            }
            r.error = None;
            Ok(())
        })?;
        self.info(run_id, "Resuming run.");
        self.spawn_execute(run_id.to_string());
        Ok(())
    }

    /// Merge a completed run into its base branch in the project folder.
    /// If the folder has uncommitted changes, `uncommitted` says what to do with them:
    /// `None` refuses (code DIRTY), `"commit"` commits them first, `"stash"` sets them aside and
    /// restores them after the merge. Returns a note for the user when something needs attention.
    pub async fn merge_run(&self, run_id: &str, uncommitted: Option<&str>, message: Option<String>) -> Result<Option<String>> {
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
            bail!("check out \"{}\" in {} first (currently on \"{current}\")", snap.base_branch, project.path);
        }

        let dirty = git::dirty_files(repo).await?;
        let mut stashed = false;
        if !dirty.is_empty() {
            match uncommitted {
                Some("commit") => {
                    let message = message
                        .map(|m| m.trim().to_string())
                        .filter(|m| !m.is_empty())
                        .unwrap_or_else(|| format!("Work in progress (saved before merging Shipyard run {})", snap.id));
                    git::commit_user_changes(repo, &message).await?;
                    self.info(run_id, format!("Committed your {} uncommitted file(s) before merging: \"{message}\"", dirty.len()));
                }
                Some("stash") => {
                    git::stash_user_changes(repo, &format!("Shipyard: before merging run {}", snap.id)).await?;
                    stashed = true;
                }
                Some(other) => bail!("unknown option \"{other}\" for uncommitted changes (use commit or stash)"),
                None => {
                    let shown: Vec<&str> = dirty.iter().take(8).map(String::as_str).collect();
                    let more = if dirty.len() > 8 { format!(" and {} more", dirty.len() - 8) } else { String::new() };
                    return Err(coded("DIRTY", format!("{} has uncommitted changes: {}{more}", project.path, shown.join(", "))));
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
                Ok(MergeResult::Conflicts(files)) => bail!("merge conflicts in: {} — merge {} manually", files.join(", "), snap.branch),
                Err(e) => Err(e),
                Ok(MergeResult::Clean) => unreachable!(),
            };
        }

        // What the team has learned (from every run, merged or not) goes into the project's skills too.
        let learned = lessons::load(&project.id, repo);
        let written = lessons::write_skills(repo, &learned).and_then(|mut paths| {
            paths.extend(guides::write_to_repo(repo, &guides::list(&project.id, repo))?);
            Ok(paths)
        });
        match written {
            Ok(paths) if !paths.is_empty() => {
                if let Err(e) = git::commit_paths(repo, &paths, "Shipyard: update what the agents learned").await {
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
        self.info(run_id, format!("Merged {} into {}.{}", snap.branch, snap.base_branch, if stashed && note.is_none() { " Your uncommitted changes were set aside and restored." } else { "" }));
        // The work is in the base branch now: free the run's project copy (it's recreated for follow-ups).
        git::remove_worktree(repo, Path::new(&snap.worktree)).await;
        if let Some(n) = &note {
            self.store.log(run_id, None, LogKind::Error, n.clone());
        }
        Ok(note)
    }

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
        let _ = fs::remove_dir_all(&run_wt);
        let _ = fs::remove_dir_all(self.store.dir(run_id)?);
        self.store.forget(run_id);
        Ok(())
    }

    pub async fn run_diff(&self, run_id: &str) -> Result<git::Diff> {
        let snap = self.store.snapshot(run_id)?;
        let project = get_project(&snap.project_id)?;
        git::diff(Path::new(&project.path), &snap.base_commit, &snap.branch).await
    }

    pub async fn prune_merged_worktrees(&self) {
        for run in self.store.list(None) {
            if run.merged != Some(true) || self.active.lock().contains(&run.id) || !Path::new(&run.worktree).exists() {
                continue;
            }
            if let Ok(project) = get_project(&run.project_id) {
                git::remove_worktree(Path::new(&project.path), Path::new(&run.worktree)).await;
            }
        }
    }

    // ------------------------------------------------------------ execution

    async fn execute(self: Arc<Self>, run_id: String) {
        if !self.active.lock().insert(run_id.clone()) {
            return;
        }
        self.stop_reason.lock().remove(&run_id);
        let token = CancellationToken::new();
        self.tokens.lock().insert(run_id.clone(), token.clone());

        if let Ok(run) = self.store.get(&run_id) {
            self.update(&run, |r| {
                r.status = RunStatus::Running;
                r.error = None;
            });
            if let Err(e) = self.execute_inner(&run_id, run.clone(), token).await {
                let reason = self.stop_reason.lock().get(&run_id).cloned();
                let message = reason.as_ref().map(|r| r.1.clone()).unwrap_or_else(|| e.to_string());
                self.update(&run, |r| {
                    r.status = reason.map(|r| r.0).unwrap_or(RunStatus::Failed);
                    r.error = Some(message.clone());
                    for inv in r.invocations.iter_mut().filter(|i| i.status == InvocationStatus::Running) {
                        inv.status = InvocationStatus::Cancelled;
                    }
                });
                self.store.log(&run_id, None, LogKind::Error, message);
            }
            let mut guard = run.lock();
            if guard.activity.is_some() {
                guard.activity = None;
                let _ = self.store.save(&mut guard);
            }
        }
        self.tokens.lock().remove(&run_id);
        self.active.lock().remove(&run_id);
    }

    async fn execute_inner(self: &Arc<Self>, run_id: &str, run: SharedRun, token: CancellationToken) -> Result<()> {
        let project = get_project(&run.lock().project_id)?;
        let mut config = load_config(&project);
        // No testCommand set (an empty one means "none"): use one detected from the project's files.
        if config.test_command.is_none() {
            config.test_command = checks::detect_test_command(Path::new(&project.path));
        }
        let (worktree, branch) = {
            let r = run.lock();
            (PathBuf::from(&r.worktree), r.branch.clone())
        };
        // A merged run's project copy is freed; recreate it from the run's branch to keep working.
        if !worktree.exists() {
            git::add_worktree(Path::new(&project.path), &worktree, &branch, &branch).await?;
            self.info(run_id, "Recreated this run's project copy from its branch.");
        }
        let ctx = Ctx { run_id: run_id.to_string(), run, project, config, settings: settings::current(), worktree, token, cut: Mutex::default(), placed: Mutex::default() };
        self.set_aside_leftovers(&ctx).await?;
        link_dependencies(Path::new(&ctx.project.path), &ctx.worktree).await;
        let start = git::head_commit(&ctx.worktree).await?;

        self.tailor_missing(&ctx).await;

        let title = ctx.run.lock().prompt.lines().next().unwrap_or_default().to_string();
        self.update(&ctx.run, |r| {
            r.learned.clear();
            r.guides.clear();
        });
        let mut fix: Option<String> = None;
        for round in 0..=FIX_ROUNDS {
            let mut res = self.orchestrate(&ctx, fix.take()).await?;
            // It ended its turn while agents were still working, which stopped them: send it back once to finish.
            let cut = std::mem::take(&mut *ctx.cut.lock());
            if res.ok && !cut.is_empty() && !self.stop_reason.lock().contains_key(run_id) {
                self.info(run_id, format!("The orchestrator finished while {} still worked; sending it back to finish.", cut.join(", ")));
                res = self.orchestrate(&ctx, Some(cut_prompt(&cut))).await?;
            }
            if let Some((_, msg)) = self.stop_reason.lock().get(run_id).cloned() {
                bail!(msg);
            }
            if !res.ok {
                bail!("the orchestrator stopped: {}", res.error.unwrap_or_default());
            }
            let out = res.structured.unwrap_or(Value::Null);
            let question = out.get("status").and_then(Value::as_str) == Some("question");
            let summary = out.get("summary").and_then(Value::as_str).map(String::from).filter(|s| !s.trim().is_empty()).unwrap_or(res.text);
            if let Some(changes) = out.get("lessons").filter(|v| v.is_array()) {
                let changes: Vec<lessons::Change> = serde_json::from_value(changes.clone()).unwrap_or_default();
                self.save_lessons(&ctx, &changes)?;
            }
            if let Some(changes) = out.get("guides").filter(|v| v.is_array()) {
                let changes: Vec<guides::Change> = serde_json::from_value(changes.clone()).unwrap_or_default();
                self.save_guides(&ctx, &changes)?;
            }
            self.take_guides_out(&ctx).await;

            git::commit_all(&ctx.worktree, &format!("[orch] {}", clip(&title, 60))).await?;
            if git::head_commit(&ctx.worktree).await? != start {
                // New work on a merged run is something new to merge.
                self.update(&ctx.run, |r| {
                    if r.merged == Some(true) {
                        r.merged = Some(false);
                    }
                });
            }
            self.update(&ctx.run, |r| r.summary = Some(clip(&summary, REPORT_MAX)));
            if question {
                self.update(&ctx.run, |r| r.status = RunStatus::AwaitingApproval);
                self.info(run_id, "⏸ The orchestrator has a question for you. Answer it below to continue.");
                return Ok(());
            }
            let Some((cmd, tail)) = self.run_tests(&ctx).await? else {
                self.update(&ctx.run, |r| r.status = RunStatus::Completed);
                self.info(run_id, format!("✔ Run completed. Review branch {branch} and merge when ready."));
                return Ok(());
            };
            if round < FIX_ROUNDS {
                self.info(run_id, format!("The test suite fails; sending it back to the orchestrator to fix (round {} of {FIX_ROUNDS}).", round + 1));
                fix = Some(fix_prompt(&cmd, &tail));
                continue;
            }
            let error = format!("The test suite (`{cmd}`) still fails after {FIX_ROUNDS} rounds of fixes. Send a follow-up to fix it, or resume after fixing it yourself. End of its output:\n{tail}");
            self.update(&ctx.run, |r| {
                r.status = RunStatus::Failed;
                r.error = Some(error.clone());
            });
            self.store.log(run_id, None, LogKind::Error, error);
        }
        Ok(())
    }

    /// Write, update or remove how-to guides, as the orchestrator asked.
    fn save_guides(&self, ctx: &Ctx, changes: &[guides::Change]) -> Result<()> {
        let done = guides::apply(&ctx.project.id, Path::new(&ctx.project.path), changes)?;
        if done.is_empty() {
            return Ok(());
        }
        self.update(&ctx.run, |r| {
            for name in &done {
                if !r.guides.contains(name) {
                    r.guides.push(name.clone());
                }
            }
        });
        self.info(&ctx.run_id, format!("Updated the how-to guides: {}.", done.join(", ")));
        Ok(())
    }

    /// Put the project's current guides into the worktree as skills, for the session about to start.
    fn put_guides_in(&self, ctx: &Ctx) {
        match guides::place(&ctx.worktree, &guides::list(&ctx.project.id, Path::new(&ctx.project.path))) {
            Ok(paths) => ctx.placed.lock().extend(paths),
            Err(e) => self.info(&ctx.run_id, format!("Couldn't put the how-to guides in place: {e}")),
        }
    }

    /// Copy the global library skills the run's agents use into the worktree (a project skill of the same name wins).
    fn put_library_skills_in(&self, ctx: &Ctx, agents: &IndexMap<String, AgentDef>, attached: &IndexMap<String, Vec<String>>) {
        let mut names: Vec<String> = vec![];
        let own = agents.values().flat_map(|a| a.skills.iter().map(|s| s.name.clone()));
        for n in own.chain(attached.iter().filter(|(a, _)| agents.contains_key(*a)).flat_map(|(_, v)| v.iter().cloned())) {
            if !names.contains(&n) {
                names.push(n);
            }
        }
        ctx.placed.lock().extend(global_skills::place_into(&ctx.worktree, &names));
        for n in names.iter().filter(|n| !ctx.worktree.join(".claude/skills").join(n).join("SKILL.md").is_file()) {
            self.info(&ctx.run_id, format!("The skill \"{n}\" isn't in the project or the library, so its agents start without it."));
        }
    }

    /// Take the guides out again before committing, so they never go into a run's branch (merges write them).
    async fn take_guides_out(&self, ctx: &Ctx) {
        let placed = std::mem::take(&mut *ctx.placed.lock());
        for rel in placed {
            let restored = git::git(&ctx.worktree, &["checkout", "HEAD", "--", &rel], true).await.is_ok_and(|o| o.code == 0);
            if !restored {
                let file = ctx.worktree.join(&rel);
                if file.is_dir() {
                    let _ = fs::remove_dir_all(&file);
                }
                let _ = fs::remove_file(&file);
                if let Some(dir) = file.parent() {
                    let _ = fs::remove_dir(dir);
                }
            }
        }
    }

    /// Brief the project's agents that have no brief yet (the first run, or newly added agents).
    async fn tailor_missing(&self, ctx: &Ctx) {
        let agents = load_project_agents(&ctx.project);
        let have = briefs::load(&ctx.project.id);
        let missing: Vec<&AgentDef> = agents.values().filter(|a| !have.agents.contains_key(&a.name)).collect();
        if missing.is_empty() {
            return;
        }
        self.info(&ctx.run_id, format!("Tailoring {} agent{} to this project…", missing.len(), if missing.len() == 1 { "" } else { "s" }));
        let model = resolve_chat_model(None, ctx.config.models.as_ref(), &ctx.settings);
        let log = match self.store.dir(&ctx.run_id) {
            Ok(d) => d.join("logs").join("tailor.jsonl"),
            Err(_) => return,
        };
        match briefs::generate(&ctx.worktree, &missing, &model, log, ctx.token.child_token()).await.and_then(|b| briefs::save(&ctx.project.id, &b).map(|_| b.len())) {
            Ok(n) => self.info(&ctx.run_id, format!("Tailored {n} agent{} to this project.", if n == 1 { "" } else { "s" })),
            Err(e) => self.info(&ctx.run_id, format!("Couldn't tailor the agents (they work without it): {e}")),
        }
    }

    /// Rewrite every enabled agent's brief from the project as it is now.
    pub async fn retailor(&self, project_id: &str) -> Result<briefs::Briefs> {
        let project = get_project(project_id)?;
        let config = load_config(&project);
        let agents = load_project_agents(&project);
        let list: Vec<&AgentDef> = agents.values().collect();
        let model = resolve_chat_model(None, config.models.as_ref(), &settings::current());
        let log = orch_home().join("briefs").join(format!("{project_id}.log.jsonl"));
        let new = briefs::generate(Path::new(&project.path), &list, &model, log, CancellationToken::new()).await?;
        briefs::save(project_id, &new)
    }

    /// Apply the orchestrator's lesson changes (for the project or its own agents) and note what was added.
    fn save_lessons(&self, ctx: &Ctx, changes: &[lessons::Change]) -> Result<()> {
        let agents = load_project_agents(&ctx.project);
        let known: Vec<lessons::Change> = changes.iter().filter(|c| c.scope == lessons::PROJECT || agents.contains_key(c.scope.trim())).cloned().collect();
        if known.is_empty() {
            return Ok(());
        }
        let removed: usize = known.iter().map(|c| c.remove.len()).sum();
        let added = lessons::apply(&ctx.project.id, Path::new(&ctx.project.path), &known)?;
        self.update(&ctx.run, |r| {
            for (scope, rule) in &added {
                let l = Learned { agent: (scope != lessons::PROJECT).then(|| scope.clone()), rule: rule.clone() };
                if !r.learned.contains(&l) {
                    r.learned.push(l);
                }
            }
        });
        if !added.is_empty() || removed > 0 {
            self.info(&ctx.run_id, format!("Updated what the team learned: {} new, {removed} removed.", added.len()));
        }
        Ok(())
    }

    /// Start the run's orchestrator session, or continue it with the undelivered follow-ups (or "continue"
    /// after a stop), or with `fix` (failing tests to fix). Its subagent calls are recorded as invocations of their own.
    async fn orchestrate(self: &Arc<Self>, ctx: &Ctx, fix: Option<String>) -> Result<AgentResult> {
        let agents = load_project_agents(&ctx.project);
        let (model_override, session_id, artifacts, pending) = {
            let r = ctx.run.lock();
            let pending: Vec<FollowUp> = r.follow_ups.iter().filter(|f| !f.delivered).cloned().collect();
            (r.model_override.clone(), r.session_id.clone(), PathBuf::from(&r.artifacts_dir), pending)
        };
        let models: HashMap<String, String> = agents.values().map(|a| (a.name.clone(), self.agent_model(ctx, model_override.as_deref(), a))).collect();
        let agents_file = self.store.dir(&ctx.run_id)?.join("agents.json");
        let learned = lessons::load(&ctx.project.id, Path::new(&ctx.project.path));
        let briefed = briefs::load(&ctx.project.id);
        self.put_guides_in(ctx);
        let attached = ctx.config.agent_skills.clone().unwrap_or_default();
        self.put_library_skills_in(ctx, &agents, &attached);
        let installed = installed_skills(&ctx.worktree);
        let context = self.agent_context(ctx, &artifacts, &learned);
        fs::write(&agents_file, serde_json::to_string_pretty(&agents_json(&agents, &models, &context, &learned, &briefed, &installed, &attached))?)?;
        let model = model_override.clone().unwrap_or_else(|| resolve_chat_model(None, ctx.config.models.as_ref(), &ctx.settings));
        let tools = session_tools(&agents, &installed, &attached);

        let base_commit = ctx.run.lock().base_commit.clone();
        let earlier_work = git::head_commit(&ctx.worktree).await? != base_commit;
        let (session, prompt, label) = match (&session_id, fix) {
            (Some(id), Some(fix)) => {
                let label = if fix.starts_with("Shipyard ran") { "Fix failing tests" } else { "Finish the stopped work" };
                (Session::Resume(id.clone()), fix, label.to_string())
            }
            (Some(id), None) => (Session::Resume(id.clone()), resume_prompt(&pending), resume_label(&pending)),
            (None, _) => (Session::New(new_session_id()), first_prompt(&ctx.run.lock(), earlier_work), "Task".to_string()),
        };
        let res = self.run_orchestrator(ctx, &model, &tools, &agents_file, &models, &artifacts, session, prompt, label).await?;
        // A session Claude Code no longer has (cleaned up, or from another machine) starts over with the whole story.
        let res = if session_id.is_some() && !res.ok && !res.cancelled && res.error.as_deref().is_some_and(|e| e.contains("No conversation found")) {
            self.info(&ctx.run_id, "The earlier orchestrator session is gone; starting a new one with the whole task.");
            self.update(&ctx.run, |r| r.session_id = None);
            let prompt = first_prompt(&ctx.run.lock(), true);
            self.run_orchestrator(ctx, &model, &tools, &agents_file, &models, &artifacts, Session::New(new_session_id()), prompt, "Task".into()).await?
        } else {
            res
        };
        Ok(res)
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_orchestrator(
        self: &Arc<Self>,
        ctx: &Ctx,
        model: &str,
        tools: &[String],
        agents_file: &Path,
        models: &HashMap<String, String>,
        artifacts: &Path,
        session: Session,
        prompt: String,
        label: String,
    ) -> Result<AgentResult> {
        let permit = self.global_slots.clone().acquire().await;
        if let Some((_, msg)) = self.stop_reason.lock().get(&ctx.run_id).cloned() {
            bail!(msg);
        }
        if let Session::New(id) = &session {
            self.update(&ctx.run, |r| r.session_id = Some(id.clone()));
        }
        let inv_id = self.update(&ctx.run, |r| {
            for f in r.follow_ups.iter_mut() {
                f.delivered = true;
            }
            let id = format!("{ORCHESTRATOR}-{}", r.invocations.len() + 1);
            r.invocations.push(new_invocation(&id, ORCHESTRATOR, model, None, &label));
            id
        });
        self.store.log(&ctx.run_id, Some(&inv_id), LogKind::Info, format!("Orchestrator ({model}) started: {label}"));

        let on_activity: claude::ActivityFn = {
            let engine = self.clone();
            let (run, run_id, inv_id) = (ctx.run.clone(), ctx.run_id.clone(), inv_id.clone());
            Arc::new(move |kind, text: String| {
                engine.store.log(&run_id, Some(&inv_id), if kind == ActivityKind::Tool { LogKind::Tool } else { LogKind::Text }, text.clone());
                if kind == ActivityKind::Tool {
                    engine.note_activity(&run, &inv_id, "Orchestrator", &text);
                } else {
                    engine.note_alive(&run, &inv_id);
                }
            })
        };
        let on_spawn = {
            let engine = self.clone();
            let (run, inv_id) = (ctx.run.clone(), inv_id.clone());
            Arc::new(move |pid: u32| {
                engine.update(&run, |r| {
                    if let Some(inv) = r.invocations.iter_mut().find(|i| i.id == inv_id) {
                        inv.pid = Some(pid);
                    }
                });
            })
        };
        let on_subagent: claude::SubagentFn = {
            let engine = self.clone();
            let (run, run_id, models) = (ctx.run.clone(), ctx.run_id.clone(), models.clone());
            let ids: Arc<Mutex<CallIds>> = Arc::default();
            Arc::new(move |ev| engine.on_subagent(&run, &run_id, &models, &ids, ev))
        };
        let res = claude::run_agent(AgentCall {
            system_prompt: self.orchestrator_prompt(ctx),
            cwd: ctx.worktree.clone(),
            prompt,
            model: model.to_string(),
            effort: None,
            tools: tools.to_vec(),
            add_dirs: vec![artifacts.to_path_buf()],
            json_schema: Some(outcome_schema()),
            setting_sources: ctx.config.setting_sources.clone().unwrap_or_else(|| "project".into()),
            permission_mode: ctx.config.permission_mode.clone().unwrap_or_else(|| "acceptEdits".into()),
            log_file: self.store.dir(&ctx.run_id)?.join("logs").join(format!("{inv_id}.jsonl")),
            cancel: ctx.token.child_token(),
            on_activity,
            on_spawn,
            env: vec![("CARGO_TARGET_DIR".into(), shared_cargo_target(&ctx.project.id).display().to_string())],
            session: Some(session),
            agents_file: Some(agents_file.to_path_buf()),
            settings_file: Some(write_guard(&self.store.dir(&ctx.run_id)?)?),
            on_subagent: Some(on_subagent),
        })
        .await;
        drop(permit);

        let status = if res.cancelled {
            InvocationStatus::Cancelled
        } else if res.ok {
            InvocationStatus::Done
        } else {
            InvocationStatus::Failed
        };
        let summary = res.structured.as_ref().and_then(|v| v.get("summary")).and_then(Value::as_str).map(String::from).unwrap_or_else(|| res.text.clone());
        let cut = &ctx.cut;
        self.update(&ctx.run, |r| {
            if let Some(id) = &res.session_id {
                r.session_id = Some(id.clone());
            }
            *cut.lock() = r.invocations.iter().filter(|i| i.status == InvocationStatus::Running && i.id != inv_id).map(|i| format!("{} ({})", i.agent, i.label)).collect();
            for inv in r.invocations.iter_mut().filter(|i| i.status == InvocationStatus::Running) {
                let me = inv.id == inv_id;
                inv.pid = None;
                inv.activity = None;
                inv.ended_at = Some(now());
                // A subagent still running when its orchestrator stops was stopped with it.
                inv.status = if me { status } else { InvocationStatus::Cancelled };
                if me {
                    inv.summary = Some(clip(&summary, REPORT_MAX));
                    inv.error = res.error.clone();
                }
            }
        });
        let (kind, text) = if res.ok { (LogKind::Result, "Orchestrator finished".to_string()) } else { (LogKind::Error, format!("Orchestrator failed: {}", res.error.clone().unwrap_or_default())) };
        self.store.log(&ctx.run_id, Some(&inv_id), kind, text);
        Ok(res)
    }

    /// Record a subagent call of the orchestrator as an invocation.
    fn on_subagent(&self, run: &SharedRun, run_id: &str, models: &HashMap<String, String>, ids: &Mutex<CallIds>, ev: SubagentEvent) {
        match ev {
            SubagentEvent::Started { id, agent, label } => {
                if ids.lock().contains_key(&id) {
                    return;
                }
                let model = models.get(&agent).cloned().unwrap_or_else(|| "inherit".into());
                let inv_id = self.update(run, |r| {
                    let inv_id = format!("{}-{}", slug(&agent), r.invocations.len() + 1);
                    r.invocations.push(new_invocation(&inv_id, &agent, &model, None, &label));
                    inv_id
                });
                self.store.log(run_id, Some(&inv_id), LogKind::Info, format!("{agent} ({model}) started: {label}"));
                ids.lock().insert(id, (inv_id, agent));
            }
            SubagentEvent::Activity { id, kind, text } => {
                let Some((inv_id, agent)) = ids.lock().get(&id).cloned() else { return };
                self.store.log(run_id, Some(&inv_id), if kind == ActivityKind::Tool { LogKind::Tool } else { LogKind::Text }, text.clone());
                if kind == ActivityKind::Tool {
                    self.note_activity(run, &inv_id, &agent, &text);
                } else {
                    self.note_alive(run, &inv_id);
                }
            }
            SubagentEvent::Finished { id, ok, summary } => {
                let Some((inv_id, agent)) = ids.lock().get(&id).cloned() else { return };
                self.update(run, |r| {
                    if let Some(inv) = r.invocations.iter_mut().find(|i| i.id == inv_id) {
                        inv.status = if ok { InvocationStatus::Done } else { InvocationStatus::Failed };
                        inv.ended_at = Some(now());
                        inv.activity = None;
                        inv.summary = Some(clip(&summary, REPORT_MAX));
                    }
                });
                let (kind, text) = if ok { (LogKind::Result, format!("{agent} finished")) } else { (LogKind::Error, format!("{agent} failed: {}", clip(&summary, 300))) };
                self.store.log(run_id, Some(&inv_id), kind, text);
            }
        }
    }

    /// The project's test command, once, on the finished work. `None` when it passes (or there is none),
    /// else the command and the end of its output.
    async fn run_tests(&self, ctx: &Ctx) -> Result<Option<(String, String)>> {
        let Some(cmd) = ctx.config.test_command.as_deref().map(str::trim).filter(|c| !c.is_empty()) else { return Ok(None) };
        self.info(&ctx.run_id, format!("Running the test suite (`{cmd}`) on the finished work…"));
        let env = vec![("CARGO_TARGET_DIR".to_string(), shared_cargo_target(&ctx.project.id).display().to_string())];
        let log = self.store.dir(&ctx.run_id)?.join("logs").join(format!("final-suite-{}.log", chrono::Utc::now().format("%Y%m%d%H%M%S")));
        let Some(suite) = checks::run_suite(cmd, &ctx.worktree, &env, &log, &ctx.token).await else {
            bail!("cancelled");
        };
        if suite.ok {
            self.info(&ctx.run_id, format!("✔ Test suite passed in {}s.", suite.secs));
            return Ok(None);
        }
        self.store.log(&ctx.run_id, None, LogKind::Error, format!("The test suite (`{cmd}`) fails. End of its output:\n{}", suite.tail));
        Ok(Some((cmd.to_string(), suite.tail)))
    }

    /// An agent stopped mid-step leaves uncommitted edits in the worktree; the next commit would pick
    /// them up unchecked. Save them as a patch in the artifacts and start from HEAD.
    async fn set_aside_leftovers(&self, ctx: &Ctx) -> Result<()> {
        let Some(patch) = git::set_aside(&ctx.worktree).await? else { return Ok(()) };
        let dir = PathBuf::from(&ctx.run.lock().artifacts_dir).join(LEFTOVERS_DIR);
        ensure_dir(&dir)?;
        let file = dir.join(format!("run-{}.patch", chrono::Utc::now().format("%Y%m%d%H%M%S")));
        fs::write(&file, patch)?;
        self.info(
            &ctx.run_id,
            format!("Set aside unfinished changes left by a stopped agent: {}. They are not on the run's branch; apply them with `git apply` if you want them.", file.display()),
        );
        Ok(())
    }

    // ------------------------------------------------------------ prompts

    fn agent_model(&self, ctx: &Ctx, run_override: Option<&str>, agent: &AgentDef) -> String {
        resolve_model(run_override, ctx.config.models.as_ref(), &ctx.settings.models, &agent.name, agent.model.as_deref(), ctx.settings.default_model.as_deref())
    }

    /// What every agent of the run is told about where it works.
    fn agent_context(&self, ctx: &Ctx, artifacts: &Path, learned: &Lessons) -> String {
        let mut lines = vec![
            "# Where you work".to_string(),
            "You are one agent of a team, called by an orchestrator. No human is available while you work: do not ask questions — make reasonable assumptions and say what they were.".into(),
            format!("- Your working directory is a git worktree of the project: {}", ctx.worktree.display()),
            format!("- Shared artifacts directory (specs, plans, reports for the other agents): {}", artifacts.display()),
            "- Do not run git commands that change history or branches (commit, merge, rebase, checkout, reset, stash, push). Shipyard commits the work.".into(),
            "- Be quick: read only what the task needs, and write only what someone will use. A document is as short as it can be (decisions and facts, no essays, no restating the brief); nobody reads the long version.".into(),
            "- End with a short report for the orchestrator, a few lines: what you did, how you checked it, and anything left open. It reads your files when it needs the details.".into(),
            "- If a skill's advice conflicts with this project's own rules (your part in this project, the lessons, CLAUDE.md), the project's rules win.".into(),
            "- If you had to find out something about this project that would have saved you time (a command, a quirk, a convention), add it as a last line: `Lesson: <one short rule>`.".into(),
        ];
        if let Some(cmd) = ctx.config.test_command.as_ref().filter(|c| !c.trim().is_empty()) {
            lines.push(format!("- Test command for this project: `{cmd}`"));
        }
        if let Some(notes) = ctx.config.context.as_ref().map(|c| c.trim()).filter(|c| !c.is_empty()) {
            lines.push(format!("\n# Project notes\n{notes}"));
        }
        if !learned.project.is_empty() {
            lines.push(format!("\n# Lessons for the whole team (from earlier runs; follow them)\n{}", bullets(&learned.project)));
        }
        lines.join("\n")
    }

    fn orchestrator_prompt(&self, ctx: &Ctx) -> String {
        let mut parts = vec![include_str!("../prompts/orchestrator.md").to_string()];
        let agents = load_project_agents(&ctx.project);
        parts.push(if agents.is_empty() {
            "# Your agents\nYou have no agents of your own yet: use general-purpose.".into()
        } else {
            format!("# Your agents, by group\n{}\n\nLeadership and C-level agents advise: ask them, once and all together, when a task needs a decision on approach, scope, cost or direction, and give their answers to the agents doing the work.", agent_list(&agents))
        });
        let mut notes = vec![format!("- The project's worktree (your working directory): {}", ctx.worktree.display())];
        match ctx.config.test_command.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
            Some(cmd) => notes.push(format!("- Test command: `{cmd}`. Shipyard runs it when you finish, and the run fails if it fails.")),
            None => notes.push("- The project has no test command.".into()),
        }
        parts.push(format!("# The run\n{}", notes.join("\n")));
        if let Some(c) = ctx.config.context.as_ref().map(|c| c.trim()).filter(|c| !c.is_empty()) {
            parts.push(format!("# Project notes\n{c}"));
        }
        let learned = lessons::load(&ctx.project.id, Path::new(&ctx.project.path));
        let mut known = vec![if learned.project.is_empty() { "## project (every agent)\nNone yet.".to_string() } else { format!("## project (every agent)\n{}", bullets(&learned.project)) }];
        for (agent, rules) in learned.agents.iter().filter(|(a, _)| agents.contains_key(*a)) {
            known.push(format!("## {agent}\n{}", bullets(rules)));
        }
        parts.push(format!("# What the team has learned (current lessons; each agent already gets the project's and its own)\n{}", known.join("\n\n")));
        let guides = guides::list(&ctx.project.id, Path::new(&ctx.project.path));
        parts.push(if guides.is_empty() {
            "# How-to guides\nNone yet.".into()
        } else {
            let list: Vec<String> = guides.iter().map(|g| format!("- {} ({}): {}", g.name, guides::rel_path(&g.name), g.description)).collect();
            format!("# How-to guides (project skills every agent can load; read one before updating it)\n{}", list.join("\n"))
        });
        parts.join("\n\n")
    }

    // ------------------------------------------------------------ activity

    /// The call said something (no tool call): it's alive. Saved with the next activity save.
    fn note_alive(&self, run: &SharedRun, inv_id: &str) {
        if let Some(inv) = run.lock().invocations.iter_mut().find(|i| i.id == inv_id) {
            inv.activity_at = Some(now());
        }
    }

        fn note_activity(&self, run: &SharedRun, inv_id: &str, name: &str, text: &str) {
        let mut guard = run.lock();
        guard.activity = Some(clip(&format!("{name} · {text}"), 120));
        if let Some(inv) = guard.invocations.iter_mut().find(|i| i.id == inv_id) {
            inv.activity = Some(clip(text, 120));
            inv.activity_at = Some(now());
        }
        let mut last = self.last_activity_save.lock();
        let due = last.get(&guard.id).is_none_or(|t| t.elapsed() > Duration::from_secs(2));
        if due {
            last.insert(guard.id.clone(), Instant::now());
            let _ = self.store.save(&mut guard);
        }
    }
}

// ---------------------------------------------------------------- helpers

fn status_name(s: RunStatus) -> String {
    serde_json::to_value(s).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default()
}

pub(crate) fn follow_up_allowed(status: RunStatus, active: bool) -> Result<()> {
    if active || matches!(status, RunStatus::Queued | RunStatus::Running) {
        return Err(coded("CONFLICT", "the run is still working — wait for it to stop, or cancel it"));
    }
    Ok(())
}

fn new_invocation(id: &str, agent: &str, model: &str, effort: Option<String>, label: &str) -> Invocation {
    Invocation {
        id: id.into(),
        agent: agent.into(),
        model: model.into(),
        effort,
        label: label.into(),
        status: InvocationStatus::Running,
        started_at: now(),
        ended_at: None,
        summary: None,
        error: None,
        pid: None,
        activity: None,
        activity_at: None,
    }
}

fn slug(s: &str) -> String {
    let out: String = s.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    if out.trim_matches('-').is_empty() { "agent".into() } else { out }
}

/// A random UUID v4, the form `claude --session-id` wants.
fn new_session_id() -> String {
    let mut b: [u8; 16] = rand::random();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

/// The project's agents as Claude Code subagents (`--agents`): each one's role prompt plus where it works.
fn agents_json(
    agents: &IndexMap<String, AgentDef>,
    models: &HashMap<String, String>,
    context: &str,
    learned: &Lessons,
    briefed: &briefs::Briefs,
    installed: &[String],
    attached: &IndexMap<String, Vec<String>>,
) -> Value {
    let mut out = serde_json::Map::new();
    for a in agents.values() {
        let model = models.get(&a.name).cloned().unwrap_or_else(|| "inherit".into());
        let brief = briefed.agents.get(&a.name).map(|b| format!("\n\n# Your part in this project\n{b}")).unwrap_or_default();
        let own = learned.agent(&a.name);
        let own = if own.is_empty() { String::new() } else { format!("\n\n# Your lessons in this project (from earlier runs; follow them)\n{}", bullets(own)) };
        let mut def = json!({
            "description": if a.description.trim().is_empty() { a.name.clone() } else { a.description.clone() },
            "prompt": format!("{}\n\n{context}{brief}{own}", a.prompt),
            "tools": agent_tools(a, installed, attached),
            "model": model,
        });
        if let Some(e) = effective_effort(&model, a.effort.as_deref()) {
            def["effort"] = json!(e);
        }
        // Its skills (its own, plus the ones this project gives it) that the project has: loaded when it starts.
        let preload = agent_skill_names(a, installed, attached);
        if !preload.is_empty() {
            def["skills"] = json!(preload);
        }
        out.insert(a.name.clone(), def);
    }
    Value::Object(out)
}

/// An agent's skills (its own, plus the ones this project gives it) that the project has, once each.
fn agent_skill_names<'a>(a: &'a AgentDef, installed: &[String], attached: &'a IndexMap<String, Vec<String>>) -> Vec<&'a str> {
    let mut names: Vec<&str> = a.skills.iter().map(|s| s.name.as_str()).chain(attached.get(&a.name).into_iter().flatten().map(String::as_str)).collect();
    names.retain(|n| installed.iter().any(|i| i == n));
    let mut seen = vec![];
    names.retain(|n| if seen.contains(n) { false } else { seen.push(*n); true });
    names
}

/// The agent's tools at run time: `Skill` is there exactly when it has a skill to use, whatever its file says.
fn agent_tools(a: &AgentDef, installed: &[String], attached: &IndexMap<String, Vec<String>>) -> Vec<String> {
    let mut tools: Vec<String> = a.tools.iter().filter(|t| *t != "Skill").cloned().collect();
    if !agent_skill_names(a, installed, attached).is_empty() {
        tools.push("Skill".into());
    }
    tools
}

/// Names of the skills in a project folder (`.claude/skills/<name>/SKILL.md`).
fn installed_skills(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir.join(".claude/skills"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join("SKILL.md").exists())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    names.sort();
    names
}

/// The agents as a list under group headings, in the library's group order; ungrouped ones last.
fn agent_list(agents: &IndexMap<String, AgentDef>) -> String {
    let mut groups: Vec<Option<&str>> = vec![];
    for g in agents.values().map(|a| a.group.as_deref()) {
        if !groups.contains(&g) {
            groups.push(g);
        }
    }
    let rank = |g: &Option<&str>| match g {
        Some(g) => crate::library::GROUPS.iter().position(|x| x == g).unwrap_or(crate::library::GROUPS.len()),
        None => usize::MAX,
    };
    groups.sort_by_key(rank);
    groups
        .iter()
        .map(|g| {
            let lines: Vec<String> = agents.values().filter(|a| a.group.as_deref() == *g).map(|a| format!("- {}: {}", a.name, a.description)).collect();
            format!("## {}\n{}", g.unwrap_or("Other"), lines.join("\n"))
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The orchestrator's tools plus every agent's: the session's tool list also limits its subagents.
fn session_tools(agents: &IndexMap<String, AgentDef>, installed: &[String], attached: &IndexMap<String, Vec<String>>) -> Vec<String> {
    let mut tools: Vec<String> = ORCHESTRATOR_TOOLS.iter().map(|s| s.to_string()).collect();
    for t in agents.values().flat_map(|a| agent_tools(a, installed, attached)) {
        if !tools.contains(&t) {
            tools.push(t);
        }
    }
    tools
}

fn outcome_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "status": { "type": "string", "enum": ["done", "question"] },
            "summary": { "type": "string", "description": "For done: what changed, how it was checked, anything left open. For question: the question for the user." },
            "guides": {
                "type": "array",
                "description": "Only when this run showed how a repeatable kind of change is done here: how-to guides to write, update (send the whole new guide) or remove. Omit otherwise.",
                "items": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "description": "Short kebab-case name of the kind of change, e.g. add-api-endpoint." },
                        "description": { "type": "string", "description": "One sentence: what the guide covers and when to use it (agents pick guides by it)." },
                        "body": { "type": "string", "description": "Markdown: conventions, steps, how to check, common mistakes. Under about 60 lines." },
                        "remove": { "type": "boolean", "description": "True to delete the guide (description and body can then be empty)." }
                    },
                    "required": ["name", "description", "body"],
                    "additionalProperties": false
                }
            },
            "lessons": {
                "type": "array",
                "description": "Only when this run taught something or proved a lesson wrong: changes to the lessons. Omit otherwise.",
                "items": {
                    "type": "object",
                    "properties": {
                        "for": { "type": "string", "description": "\"project\" for a rule every agent needs, or the name of the one agent it is for." },
                        "add": { "type": "array", "items": { "type": "string" }, "description": "New rules, one short line each." },
                        "remove": { "type": "array", "items": { "type": "string" }, "description": "Existing rules to drop (wrong, outdated or merged into a new one), copied exactly." }
                    },
                    "required": ["for"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["status", "summary"],
        "additionalProperties": false
    })
}

fn bullets(items: &[String]) -> String {
    items.iter().map(|i| format!("- {i}")).collect::<Vec<_>>().join("\n")
}

/// The orchestrator's guard: a PreToolUse hook that stops it from changing files itself, so the work goes to its
/// agents (and through their checks). Their tool calls carry an `agent_id`; its own don't. Bash stays open for
/// reading, tests and builds; only commands that plainly write files are stopped. Returns the settings file.
fn write_guard(run_dir: &Path) -> Result<PathBuf> {
    let script = run_dir.join("guard.sh");
    fs::write(&script, GUARD)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755))?;
    }
    let quoted = format!("'{}'", script.display().to_string().replace('\'', "'\\''"));
    let settings = json!({ "hooks": { "PreToolUse": [
        { "matcher": "Edit|Write|MultiEdit|NotebookEdit|Bash", "hooks": [{ "type": "command", "command": quoted }] }
    ] } });
    let file = run_dir.join("guard.json");
    fs::write(&file, serde_json::to_string_pretty(&settings)?)?;
    Ok(file)
}

const GUARD: &str = r#"#!/bin/sh
# Shipyard: a run's orchestrator coordinates and its agents change the files. Agents' tool calls carry an agent_id.
input=$(cat)
case "$input" in *'"agent_id"'*) exit 0 ;; esac
if printf '%s' "$input" | grep -q '"tool_name": *"Bash"'; then
  # Reading, tests and builds pass; output thrown away or kept in /tmp is fine.
  cmd=$(printf '%s' "$input" | sed -E -e 's#[0-9&]*>>? *(/dev/null|/tmp/[^ "]*)##g' -e 's#[0-9]*>&[0-9]##g')
  printf '%s' "$cmd" | grep -Eq '(sed|perl) +-[a-zA-Z]*i|(^|[^a-zA-Z_-])tee |[^0-9<>=&-]>>? *[A-Za-z0-9_./~"$\]' || exit 0
fi
echo "Blocked: you are the orchestrator, so you don't change files yourself. Call the agent that fits (e.g. an engineer) with a short brief of the change." >&2
exit 2
"#;

fn cut_prompt(cut: &[String]) -> String {
    format!(
        "You ended your turn while these agents were still working, so they were stopped before finishing: {}. Call them again with `run_in_background: false` (pass on what they need), wait for their reports, and finish the task as before.",
        cut.join(", ")
    )
}

fn fix_prompt(cmd: &str, tail: &str) -> String {
    format!(
        "Shipyard ran the project's test suite (`{cmd}`) on your finished work, and it fails. Have your agents fix it, check it passes, then finish as before (add a lesson if this taught you something). End of its output:\n```\n{tail}\n```"
    )
}

/// The opening message of a new session: the task, and every follow-up so far when the session is a restart.
fn first_prompt(r: &Run, earlier_work: bool) -> String {
    let mut parts = vec![format!("# Task\n{}", r.prompt)];
    if !r.follow_ups.is_empty() {
        let list: Vec<String> = r.follow_ups.iter().map(|f| format!("{}. {}", f.n, f.message)).collect();
        parts.push(format!("# Messages from the user since, oldest first\n{}", list.join("\n")));
    }
    if earlier_work {
        parts.push("# Earlier work\nWork from earlier sessions on this task is already committed on this branch (see `git log`). Build on it; don't redo it.".into());
    }
    parts.join("\n\n")
}

fn resume_prompt(pending: &[FollowUp]) -> String {
    match pending {
        [] => "You were stopped before you finished. Continue the task where you left off: check what is already done (git status, git diff) before redoing anything.".into(),
        [f] => format!("Message from the user:\n{}", f.message),
        many => format!("Messages from the user, oldest first:\n{}", many.iter().map(|f| format!("- {}", f.message)).collect::<Vec<_>>().join("\n")),
    }
}

fn resume_label(pending: &[FollowUp]) -> String {
    match pending.last() {
        Some(f) => format!("Follow-up {}", f.n),
        None => "Resume".into(),
    }
}

/// Folders (relative to `project`) with a package.json and an installed node_modules, a few levels deep.
fn node_module_dirs(project: &Path) -> Vec<PathBuf> {
    const SKIP: [&str; 6] = [".git", "node_modules", "target", "dist", ".orchestrator", ".next"];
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
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if e.file_type().is_ok_and(|t| t.is_dir()) && !SKIP.contains(&name.as_str()) && !name.starts_with('.') {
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
async fn link_dependencies(project: &Path, worktree: &Path) {
    let dirs = node_module_dirs(project);
    if dirs.is_empty() {
        return;
    }
    let _ = git::exclude_from_git(project, "node_modules").await;
    for rel in dirs {
        let at = worktree.join(&rel).join("node_modules");
        if !worktree.join(&rel).join("package.json").is_file() || fs::symlink_metadata(&at).is_ok() {
            continue;
        }
        #[cfg(unix)]
        let _ = std::os::unix::fs::symlink(project.join(&rel).join("node_modules"), &at);
    }
}

/// One Rust build cache per project, shared by every run's worktree, so builds aren't repeated per run.
fn shared_cargo_target(project_id: &str) -> PathBuf {
    crate::paths::orch_home().join("cache").join(project_id).join("cargo-target")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Layer;

    fn agent(name: &str, tools: &[&str]) -> AgentDef {
        AgentDef {
            name: name.into(),
            description: format!("{name} role"),
            model: None,
            effort: None,
            tools: tools.iter().map(|s| s.to_string()).collect(),
            skills: vec![],
            group: None,
            prompt: format!("You are {name}."),
            source: Layer::Builtin,
            path: String::new(),
            overrides: vec![],
        }
    }

    fn run() -> Run {
        serde_json::from_value(json!({
            "id": "r1", "projectId": "p", "prompt": "Add a button", "status": "completed", "createdAt": "", "updatedAt": "",
            "baseBranch": "main", "baseCommit": "abc", "branch": "orch/r1/main", "worktree": "/w", "artifactsDir": "/a"
        }))
        .unwrap()
    }

    fn follow_up(n: u32, message: &str) -> FollowUp {
        FollowUp { n, message: message.into(), created_at: String::new(), start_commit: String::new(), delivered: false }
    }

    #[test]
    fn follow_ups_wait_for_a_stopped_run() {
        assert!(follow_up_allowed(RunStatus::Running, false).is_err());
        assert!(follow_up_allowed(RunStatus::Queued, false).is_err());
        assert!(follow_up_allowed(RunStatus::Completed, true).is_err());
        for s in [RunStatus::Completed, RunStatus::Failed, RunStatus::Cancelled, RunStatus::Interrupted, RunStatus::AwaitingApproval] {
            assert!(follow_up_allowed(s, false).is_ok(), "{s:?}");
        }
    }

    #[test]
    fn session_tools_include_every_agents_tools_once() {
        let mut agents = IndexMap::new();
        agents.insert("eng".into(), agent("eng", &["Read", "Edit", "Write"]));
        agents.insert("web".into(), agent("web", &["Edit", "WebFetch"]));
        assert_eq!(session_tools(&agents, &[], &IndexMap::new()), ["Agent", "Read", "Glob", "Grep", "Bash", "Edit", "Write", "WebFetch"]);
    }

    #[test]
    fn skill_tool_follows_the_agents_skills() {
        let mut agents = IndexMap::new();
        agents.insert("eng".into(), agent("eng", &["Skill", "Edit"]));
        let none = IndexMap::new();
        let have = ["brand".to_string()];
        assert_eq!(agent_tools(&agents["eng"], &have, &none), ["Edit"], "no skills: a stored Skill is dropped");
        let attached: IndexMap<String, Vec<String>> = [("eng".to_string(), vec!["brand".to_string(), "missing".to_string()])].into_iter().collect();
        assert_eq!(agent_tools(&agents["eng"], &have, &attached), ["Edit", "Skill"]);
        assert_eq!(agent_tools(&agents["eng"], &[], &attached), ["Edit"], "attached but not installed");
        assert!(session_tools(&agents, &have, &attached).contains(&"Skill".to_string()));
        agents["eng"].skills = vec![AgentSkill { name: "brand".into(), source: None }];
        assert_eq!(agent_tools(&agents["eng"], &have, &none), ["Edit", "Skill"]);
    }

    #[test]
    fn agents_json_carries_prompt_context_tools_and_model() {
        let mut agents = IndexMap::new();
        agents.insert("eng".into(), agent("eng", &["Edit"]));
        let models = HashMap::from([("eng".to_string(), "opus".to_string())]);
        let none = briefs::Briefs::default();
        let v = agents_json(&agents, &models, "# Where you work", &Lessons::default(), &none, &[], &IndexMap::new());
        assert_eq!(v["eng"]["description"], "eng role");
        assert_eq!(v["eng"]["prompt"], "You are eng.\n\n# Where you work");
        let learned = Lessons { agents: [("eng".to_string(), vec!["Use pnpm".to_string()])].into_iter().collect(), ..Default::default() };
        let v = agents_json(&agents, &models, "# Where you work", &learned, &none, &[], &IndexMap::new());
        assert_eq!(v["eng"]["prompt"], "You are eng.\n\n# Where you work\n\n# Your lessons in this project (from earlier runs; follow them)\n- Use pnpm");
        assert!(v["eng"].get("skills").is_none());
        // Its brief comes before its lessons; its skills the project has are preloaded, missing ones aren't.
        let briefed = briefs::Briefs { agents: [("eng".to_string(), "- Owns src/api".to_string())].into_iter().collect() };
        let mut with_skills = agents.clone();
        with_skills["eng"].skills = vec![AgentSkill { name: "add-endpoint".into(), source: None }, AgentSkill { name: "absent".into(), source: None }];
        let v = agents_json(&with_skills, &models, "# Where you work", &learned, &briefed, &["add-endpoint".to_string(), "other".to_string()], &IndexMap::new());
        assert!(v["eng"]["prompt"].as_str().unwrap().contains("# Where you work\n\n# Your part in this project\n- Owns src/api\n\n# Your lessons"));
        assert_eq!(v["eng"]["skills"], json!(["add-endpoint"]));
        // The project can give it more skills (each once), without touching its file.
        let attached: IndexMap<String, Vec<String>> = [("eng".to_string(), vec!["other".to_string(), "add-endpoint".to_string(), "absent".to_string()])].into_iter().collect();
        let v = agents_json(&with_skills, &models, "# Where you work", &learned, &briefed, &["add-endpoint".to_string(), "other".to_string()], &attached);
        assert_eq!(v["eng"]["skills"], json!(["add-endpoint", "other"]));
        assert_eq!(v["eng"]["tools"], json!(["Edit", "Skill"]));
        assert_eq!(v["eng"]["model"], "opus");
        assert!(v["eng"].get("effort").is_none());
    }

    #[test]
    fn first_prompt_tells_a_restarted_session_everything() {
        let mut r = run();
        assert_eq!(first_prompt(&r, false), "# Task\nAdd a button");
        r.follow_ups = vec![follow_up(1, "make it blue"), follow_up(2, "and round")];
        let p = first_prompt(&r, true);
        assert!(p.contains("1. make it blue\n2. and round"), "{p}");
        assert!(p.contains("already committed on this branch"), "{p}");
    }

    #[test]
    fn resume_prompt_and_label_follow_the_pending_messages() {
        assert!(resume_prompt(&[]).starts_with("You were stopped"));
        assert_eq!(resume_label(&[]), "Resume");
        let one = [follow_up(3, "make it blue")];
        assert_eq!(resume_prompt(&one), "Message from the user:\nmake it blue");
        assert_eq!(resume_label(&one), "Follow-up 3");
        let two = [follow_up(1, "a"), follow_up(2, "b")];
        assert_eq!(resume_prompt(&two), "Messages from the user, oldest first:\n- a\n- b");
    }

    #[test]
    fn agents_are_listed_by_group_in_library_order() {
        let mut agents = IndexMap::new();
        for (n, g) in [("cto", Some("C-level")), ("helper", None), ("engineer", Some("Engineering")), ("tester", Some("Quality")), ("frontend", Some("Engineering"))] {
            let mut a = agent(n, &[]);
            a.group = g.map(String::from);
            agents.insert(n.to_string(), a);
        }
        assert_eq!(
            agent_list(&agents),
            "## Engineering\n- engineer: engineer role\n- frontend: frontend role\n\n## Quality\n- tester: tester role\n\n## C-level\n- cto: cto role\n\n## Other\n- helper: helper role"
        );
    }

    #[test]
    fn outcome_schema_allows_optional_lessons() {
        let s = outcome_schema();
        assert_eq!(s["required"], json!(["status", "summary"]));
        assert_eq!(s["properties"]["lessons"]["items"]["required"], json!(["for"]));
    }

    #[test]
    fn guard_stops_only_the_orchestrators_own_changes() {
        let dir = std::env::temp_dir().join(format!("shipyard-guard-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let settings: Value = serde_json::from_str(&fs::read_to_string(write_guard(&dir).unwrap()).unwrap()).unwrap();
        assert!(settings["hooks"]["PreToolUse"][0]["matcher"].as_str().unwrap().contains("Write"));
        let run = |input: Value| {
            let mut child = std::process::Command::new(dir.join("guard.sh")).stdin(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap();
            use std::io::Write;
            child.stdin.take().unwrap().write_all(input.to_string().as_bytes()).unwrap();
            child.wait().unwrap().code()
        };
        let bash = |cmd: &str| json!({ "tool_name": "Bash", "tool_input": { "command": cmd } });
        assert_eq!(run(json!({ "tool_name": "Write", "tool_input": { "file_path": "a.txt" } })), Some(2));
        assert_eq!(run(json!({ "tool_name": "Write", "agent_id": "x", "agent_type": "engineer", "tool_input": { "file_path": "a.txt" } })), Some(0));
        for ok in ["npm test 2>&1 | tail -20", "cargo build > /dev/null 2>&1", "git log --format='%h -> %s'", "npm test > /tmp/out.log", "cat package.json", "ls -la src"] {
            assert_eq!(run(bash(ok)), Some(0), "{ok}");
        }
        for blocked in ["echo hi > a.txt", "cat >> notes.md <<EOF", "sed -i '' 's/a/b/' x.js", "echo x | tee out.txt", "perl -pi -e 's/a/b/' f"] {
            assert_eq!(run(bash(blocked)), Some(2), "{blocked}");
        }
        assert_eq!(run(json!({ "tool_name": "Bash", "agent_id": "y", "tool_input": { "command": "echo hi > a.txt" } })), Some(0));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_ids_are_uuid_v4() {
        let id = new_session_id();
        assert_eq!(id.len(), 36);
        assert_eq!(id.split('-').map(str::len).collect::<Vec<_>>(), [8, 4, 4, 4, 12]);
        assert_eq!(&id[14..15], "4");
        assert_ne!(id, new_session_id());
    }

    #[test]
    fn old_run_files_still_load() {
        let v = json!({
            "id": "r1", "projectId": "p", "prompt": "x", "requestedWorkflow": "auto", "workflow": "feature", "status": "completed",
            "createdAt": "", "updatedAt": "", "baseBranch": "main", "baseCommit": "abc", "branch": "b", "worktree": "/w", "artifactsDir": "/a",
            "stages": [{"id": "spec", "type": "agent", "status": "done"}], "criteria": [], "tasks": [],
            "invocations": [{"id": "spec-1", "agent": "pm", "model": "opus", "stageId": "spec", "label": "spec", "status": "done", "startedAt": ""}],
            "followUps": [{"n": 1, "message": "m", "createdAt": "", "startCommit": "abc", "stageIds": []}]
        });
        let r: Run = serde_json::from_value(v).unwrap();
        assert_eq!(r.invocations[0].agent, "pm");
        assert!(!r.follow_ups[0].delivered);
        assert!(r.session_id.is_none());
    }

    #[test]
    fn node_module_dirs_finds_installed_packages() {
        let d = std::env::temp_dir().join(format!("shipyard-nm-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        for p in ["node_modules", "web/node_modules", "web/node_modules/x/node_modules", "api"] {
            fs::create_dir_all(d.join(p)).unwrap();
        }
        for p in ["package.json", "web/package.json", "api/package.json"] {
            fs::write(d.join(p), "{}").unwrap();
        }
        assert_eq!(node_module_dirs(&d), [PathBuf::new(), PathBuf::from("web")]);
        let _ = fs::remove_dir_all(&d);
    }
}
