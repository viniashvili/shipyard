//! Pipeline execution: triage, stages, parallel fan-out in worktrees, verify/fix loop,
//! approvals and cancel/resume.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use indexmap::IndexMap;
use parking_lot::Mutex;
use serde_json::Value;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use crate::checks::{self, Kind};
use crate::claude::{self, ActivityKind, AgentCall, AgentResult};
use crate::error::coded;
use crate::git::{self, MergeResult};
use crate::library::{GENERALIST, SKILL_SETUP, add_code_workflows, check_workflow_runnable, is_partial, generalist_agent, resolve_model, load_project_agents, load_project_workflows, workflow_missing_agent};
use crate::models::effective_effort;
use crate::paths::{clip, ensure_dir, now, project_runs_dir, worktrees_root};
use crate::projects::{get_project, load_config};
use crate::schemas;
use crate::settings::{self, Settings};
use crate::store::{SharedRun, Store};
use crate::system_agents;
use crate::types::*;

/// Ends a run outright (cancel, broken setup) rather than failing one stage.
#[derive(Debug)]
pub struct StopRun(pub String);

impl fmt::Display for StopRun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StopRun {}

struct Ctx {
    run_id: String,
    run: SharedRun,
    project: Project,
    config: ProjectConfig,
    agents: IndexMap<String, AgentDef>,
    workflows: IndexMap<String, WorkflowDef>,
    slots: Arc<Semaphore>,
    token: CancellationToken,
    settings: Settings,
}

/// One tester's share of a verification round.
struct TesterPlan {
    ids: Vec<String>,
    /// Prompt sections for this tester: the suite result, the app and browser, or "check with code".
    extra: String,
    env: Vec<(String, String)>,
}

/// The testers' plans plus the app and browser started for them; dropping it stops those.
struct Prepared {
    plans: Vec<TesterPlan>,
    _procs: Vec<checks::Proc>,
}

fn browser_help(bin: &str) -> String {
    format!(
        "# Browser\nA headless Chrome (1440×1000) is already running for you. Drive it with `{bin} browser <command>`; \
         the page stays open between commands:\n\
         - `open <url or /path>`: load a page (a /path is relative to the app's URL) and wait until it's loaded\n\
         - `text [selector]`: the visible text of the page or of an element\n\
         - `style <selector> [property…]`: computed styles, size and position of the first match\n\
         - `eval '<js>'`: run JavaScript in the page and print the result as JSON (e.g. count elements, read attributes)\n\
         - `click <selector>`, `type <selector> <text>`, `key <Tab|Enter|Escape|ArrowDown|…> [--shift]`\n\
         - `viewport <width> <height>`; `media prefers-color-scheme=dark` (or prefers-reduced-motion=reduce; `media` alone resets)\n\
         - `shot [file.png] [--full]`: a screenshot; look at it with Read only for criteria about how something looks\n\
         Prefer `text`, `style` and `eval` (exact and fast) over screenshots. Don't start another Chrome."
    )
}

#[derive(Clone)]
struct InvokeOpts {
    agent: String,
    stage_id: String,
    task_id: Option<String>,
    label: String,
    cwd: PathBuf,
    prompt: String,
    schema: Option<Value>,
    /// Extra environment for this agent only.
    env: Vec<(String, String)>,
    /// A built-in system agent (triage only). It is not part of `Ctx::agents`.
    system_agent: Option<AgentDef>,
}

/// Caps agents across all runs. The limit is read on every wait, so changing the setting applies
/// to the next agent without a restart. `ORCH_MAX_AGENTS`, when set, overrides the setting.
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
            // Wake now and then too, so a raised limit is noticed while agents are still running.
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), freed).await;
        }
    }
}

pub struct Engine {
    pub store: Arc<Store>,
    /// Caps agents across all runs on this machine.
    global_slots: Arc<GlobalSlots>,
    active: Mutex<HashSet<String>>,
    tokens: Mutex<HashMap<String, CancellationToken>>,
    /// Why a run must stop (user cancel). Checked before every agent starts.
    stop_reason: Mutex<HashMap<String, (RunStatus, String)>>,
    last_activity_save: Mutex<HashMap<String, Instant>>,
}

fn stage_mut<'a>(r: &'a mut Run, id: &str) -> &'a mut StageState {
    r.stages.iter_mut().find(|s| s.id == id).expect("stage exists")
}

fn task_mut<'a>(r: &'a mut Run, id: &str) -> &'a mut Task {
    r.tasks.iter_mut().find(|t| t.id == id).expect("task exists")
}

fn summary_of(structured: &Option<Value>) -> Option<String> {
    structured.as_ref()?.get("summary")?.as_str().filter(|s| !s.is_empty()).map(String::from)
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

    fn stop_run(&self, run_id: &str, status: RunStatus, message: &str) {
        self.stop_reason.lock().insert(run_id.to_string(), (status, message.to_string()));
        if let Some(t) = self.tokens.lock().get(run_id) {
            t.cancel();
        }
    }

    pub fn spawn_execute(self: &Arc<Self>, run_id: String) {
        let engine = self.clone();
        tokio::spawn(async move { engine.execute(run_id).await });
    }

    // ------------------------------------------------------------ public API

    /// `uncommitted` says what to do when the project folder has uncommitted changes, which a run can't
    /// see (it starts from the last commit): `None` refuses (code DIRTY), `"commit"` commits them first,
    /// `"ignore"` starts from the last commit without them.
    pub async fn create_run(self: &Arc<Self>, project_id: &str, prompt: &str, workflow: Option<String>, model_override: Option<String>, uncommitted: Option<&str>) -> Result<Run> {
        let project = get_project(project_id)?;
        let config = load_config(&project);
        let global = settings::current();
        let explicit = workflow.filter(|w| !w.is_empty());
        let project_default = config.default_workflow.clone().filter(|w| !w.is_empty());
        let requested = resolve_requested_workflow(explicit.clone(), project_default.clone(), &global.default_workflow, |w| check_workflow_runnable(&project, w).is_ok());
        let settings_default_dropped = explicit.is_none() && project_default.is_none() && global.default_workflow != "auto" && requested == "auto";
        if requested != "auto" && (explicit.is_some() || project_default.is_some()) {
            check_workflow_runnable(&project, &requested)?;
        }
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
            requested_workflow: requested.clone(),
            workflow: if requested == "auto" { String::new() } else { requested },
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
            triage: None,
            stages: vec![],
            tasks: vec![],
            criteria: vec![],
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
        if settings_default_dropped {
            self.info(&id, format!("Default workflow \"{}\" isn't available, so auto-triage is used.", global.default_workflow));
        }
        self.spawn_execute(id);
        Ok(run)
    }

    /// Continue a run with a user message, on the same branch and worktree. Its stages are added when it's
    /// routed at the start of execution: small or full (`size`; None = let the router decide).
    pub async fn follow_up(self: &Arc<Self>, run_id: &str, message: &str, size: Option<FollowUpSize>) -> Result<Run> {
        let message = message.trim();
        if message.is_empty() {
            bail!("message is empty");
        }
        let run = self.store.get(run_id)?;
        let (status, workflow, project_id, branch, worktree) = {
            let r = run.lock();
            (r.status, r.workflow.clone(), r.project_id.clone(), r.branch.clone(), PathBuf::from(&r.worktree))
        };
        // The status turns terminal just before `active` is cleared; wait out that window.
        for _ in 0..20 {
            if !self.active.lock().contains(run_id) || !matches!(status, RunStatus::Completed | RunStatus::Failed | RunStatus::Cancelled) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        follow_up_allowed(status, self.active.lock().contains(run_id), &workflow)?;
        let project = get_project(&project_id)?;
        git::ensure_worktree(Path::new(&project.path), &worktree, &branch).await?;
        let start_commit = git::head_commit(&worktree).await?;
        let n = self.update(&run, |r| {
            follow_up_allowed(r.status, self.active.lock().contains(run_id), &r.workflow)?;
            if r.stages.is_empty() {
                return Err(coded("CONFLICT", "run has no stages yet — resume it instead"));
            }
            let n = r.follow_ups.len() as u32 + 1;
            // Unfinished stages are kept: the router decides at the start of execution whether they
            // run again (with this message as a note), are skipped, and what new work follows.
            reset_for_resume(r, false);
            r.follow_ups.push(FollowUp {
                n,
                message: message.to_string(),
                created_at: now(),
                start_commit,
                large: None,
                stage_ids: vec![],
                route: None,
                requested_size: size,
                builder: None,
            });
            r.status = RunStatus::Queued;
            r.error = None;
            Ok::<_, anyhow::Error>(n)
        })?;
        self.info(run_id, format!("Follow-up {n}: {}", clip(message, 200)));
        self.spawn_execute(run_id.to_string());
        self.store.snapshot(run_id)
    }

    pub fn approve(self: &Arc<Self>, run_id: &str) -> Result<()> {
        let run = self.store.get(run_id)?;
        let id = self.update(&run, |r| {
            let open: Vec<String> = r.criteria.iter().filter(|c| !c.resolved()).map(|c| c.id.clone()).collect();
            let st = r.stages.iter_mut().find(|s| s.status == StageStatus::AwaitingApproval).ok_or_else(|| anyhow!("nothing is waiting for approval"))?;
            if st.kind == StageType::Verify && !open.is_empty() {
                bail!("decide these criteria first (confirm, waive or send back): {}", open.join(", "));
            }
            st.status = StageStatus::Done;
            st.ended_at = Some(now());
            Ok::<_, anyhow::Error>(st.id.clone())
        })?;
        self.info(run_id, format!("Stage \"{id}\" approved."));
        self.spawn_execute(run_id.to_string());
        Ok(())
    }

    pub fn reject(self: &Arc<Self>, run_id: &str, feedback: &str) -> Result<()> {
        let feedback = feedback.trim();
        if feedback.is_empty() {
            bail!("say what should change");
        }
        let run = self.store.get(run_id)?;
        let id = self.update(&run, |r| {
            let st = r.stages.iter_mut().find(|s| s.status == StageStatus::AwaitingApproval).ok_or_else(|| anyhow!("nothing is waiting for approval"))?;
            st.feedback.push(feedback.to_string());
            st.status = StageStatus::Pending;
            if st.kind == StageType::Verify {
                // Sent back from review: a fresh set of verify/fix rounds.
                st.iterations = Some(0);
            }
            Ok::<_, anyhow::Error>(st.id.clone())
        })?;
        self.info(run_id, format!("Stage \"{id}\" sent back with feedback: {feedback}"));
        self.spawn_execute(run_id.to_string());
        Ok(())
    }

    /// The user's decision on acceptance criteria: `confirm` (it passes, checked by hand),
    /// `waive` (drop it, e.g. it was wrong) or `reopen` (undo a decision so it's verified again).
    /// `ids` empty = every criterion that is still open (for confirm/waive) or decided (for reopen).
    pub fn review_criteria(&self, run_id: &str, ids: &[String], action: &str, note: Option<String>) -> Result<Vec<Criterion>> {
        if self.active.lock().contains(run_id) {
            bail!("wait until the run is paused or finished");
        }
        if !matches!(action, "confirm" | "waive" | "reopen") {
            bail!("unknown action \"{action}\" (use confirm, waive or reopen)");
        }
        let run = self.store.get(run_id)?;
        let note = note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        let updated = self.update(&run, |r| {
            for id in ids {
                if !r.criteria.iter().any(|c| c.id.eq_ignore_ascii_case(id)) {
                    bail!("unknown criterion {id}");
                }
            }
            let mut changed = vec![];
            for c in r.criteria.iter_mut() {
                let chosen = if ids.is_empty() {
                    if action == "reopen" { c.reviewed.is_some() } else { !c.resolved() }
                } else {
                    ids.iter().any(|id| c.id.eq_ignore_ascii_case(id))
                };
                if !chosen {
                    continue;
                }
                match action {
                    "confirm" => {
                        c.status = CriterionStatus::Pass;
                        c.reviewed = Some("confirmed".into());
                        c.evidence = Some(format!("Confirmed by you{}", note.as_ref().map(|n| format!(": {n}")).unwrap_or_default()));
                    }
                    "waive" => {
                        c.status = CriterionStatus::Waived;
                        c.reviewed = Some("waived".into());
                    }
                    _ => {
                        c.status = CriterionStatus::Pending;
                        c.reviewed = None;
                    }
                }
                c.review_note = if action == "reopen" { None } else { note.clone() };
                changed.push(c.clone());
            }
            Ok::<_, anyhow::Error>(changed)
        })?;
        let verb = match action {
            "confirm" => "confirmed",
            "waive" => "waived",
            _ => "reopened",
        };
        let list = if updated.len() > 6 { format!("{} criteria", updated.len()) } else { updated.iter().map(|c| c.id.as_str()).collect::<Vec<_>>().join(", ") };
        if !updated.is_empty() {
            self.info(run_id, format!("{list} {verb} by you{}", note.map(|n| format!(": {n}")).unwrap_or_default()));
        }
        Ok(updated)
    }

    pub fn review_criterion(&self, run_id: &str, criterion_id: &str, action: &str, note: Option<String>) -> Result<Criterion> {
        self.review_criteria(run_id, &[criterion_id.to_string()], action, note)?.pop().ok_or_else(|| anyhow!("unknown criterion {criterion_id}"))
    }

    pub fn cancel(&self, run_id: &str) -> Result<()> {
        let run = self.store.get(run_id)?;
        if matches!(run.lock().status, RunStatus::Completed | RunStatus::Failed | RunStatus::Cancelled) {
            return Ok(());
        }
        self.stop_run(run_id, RunStatus::Cancelled, "cancelled by user");
        if !self.active.lock().contains(run_id) {
            self.update(&run, |r| r.status = RunStatus::Cancelled);
        }
        self.info(run_id, "Run cancelled.");
        Ok(())
    }

    pub fn resume(self: &Arc<Self>, run_id: &str) -> Result<()> {
        if self.active.lock().contains(run_id) {
            bail!("run is already executing");
        }
        let run = self.store.get(run_id)?;
        self.update(&run, |r| {
            resumable(r.status)?;
            reset_for_resume(r, true);
            r.error = None;
            Ok::<_, anyhow::Error>(())
        })?;
        self.info(run_id, "Resuming run.");
        self.spawn_execute(run_id.to_string());
        Ok(())
    }

    /// Skip one unfinished stage of a stopped run and resume from the next one.
    pub fn skip_stage(self: &Arc<Self>, run_id: &str, stage_id: &str) -> Result<()> {
        if self.active.lock().contains(run_id) {
            bail!("run is already executing");
        }
        let run = self.store.get(run_id)?;
        let project = get_project(&run.lock().project_id)?;
        let mut workflows = load_project_workflows(&project).0;
        add_code_workflows(&mut workflows);
        self.update(&run, |r| {
            resumable(r.status)?;
            let st = r.stages.iter().find(|s| s.id == stage_id).ok_or_else(|| anyhow!("unknown stage \"{stage_id}\""))?;
            if matches!(st.status, StageStatus::Done | StageStatus::Skipped) {
                bail!("stage \"{stage_id}\" is already {}", if st.status == StageStatus::Done { "done" } else { "skipped" });
            }
            let wf = workflows.get(&r.workflow).ok_or_else(|| anyhow!("workflow \"{}\" no longer exists", r.workflow))?;
            let plan = full_plan(wf, &r.follow_ups);
            if let Some(p) = skip_problems(r, &plan, &[stage_id.to_string()]).into_iter().next() {
                return Err(coded("CONFLICT", p));
            }
            mark_skipped(r, stage_id, "Skipped by you.");
            reset_for_resume(r, true);
            r.error = None;
            Ok(())
        })?;
        self.info(run_id, format!("Stage \"{stage_id}\" skipped by you. Resuming from the next stage."));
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
                    let message = message.map(|m| m.trim().to_string()).filter(|m| !m.is_empty())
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
        for t in &snap.tasks {
            git::remove_worktree(repo, &run_wt.join(format!("t-{}", t.id))).await;
            git::delete_branch(repo, &format!("orch/{}/t-{}", snap.id, t.id)).await;
        }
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

    fn context(&self, run_id: &str, run: SharedRun, token: CancellationToken) -> Result<Ctx> {
        let project = get_project(&run.lock().project_id).map_err(|e| StopRun(e.to_string()))?;
        let config = load_config(&project);
        let slots = Arc::new(Semaphore::new(config.max_parallel_agents.unwrap_or(3).max(1) as usize));
        // The generalist is the fallback and needs no enabling. System agents are never in this map.
        let mut agents = load_project_agents(&project);
        if !agents.contains_key(GENERALIST) {
            agents.insert(GENERALIST.into(), generalist_agent(system_agents::chat_model(Some(&project), None)));
        }
        let mut workflows = load_project_workflows(&project).0;
        add_code_workflows(&mut workflows);
        Ok(Ctx {
            run_id: run_id.to_string(),
            agents,
            workflows,
            run,
            project,
            config,
            slots,
            token,
            settings: settings::current(),
        })
    }

    async fn execute_inner(self: &Arc<Self>, run_id: &str, run: SharedRun, token: CancellationToken) -> Result<()> {
        let ctx = Arc::new(self.context(run_id, run, token)?);
        // A merged run's project copy is freed; recreate it from the run's branch to keep working.
        let (worktree, branch) = { let r = ctx.run.lock(); (PathBuf::from(&r.worktree), r.branch.clone()) };
        if !worktree.exists() {
            git::add_worktree(Path::new(&ctx.project.path), &worktree, &branch, &branch).await?;
            self.info(run_id, "Recreated this run's project copy from its branch.");
        }
        self.set_aside_leftovers(&ctx, &worktree).await?;
        link_dependencies(Path::new(&ctx.project.path), &worktree).await;
        self.triage(&ctx).await?;
        let wf_name = ctx.run.lock().workflow.clone();
        let wf = ctx.workflows.get(&wf_name).cloned().ok_or_else(|| StopRun(format!("workflow \"{wf_name}\" no longer exists")))?;
        self.update(&ctx.run, |r| sync_stages(r, &wf));
        self.route_follow_up(&ctx, &wf).await?;

        let mut idx = 0;
        loop {
            let def = {
                let plan = full_plan(&wf, &ctx.run.lock().follow_ups);
                let Some(def) = plan.into_iter().nth(idx) else { break };
                def
            };
            let def = &def;
            idx += 1;
            let status = ctx.run.lock().stages.iter().find(|s| s.id == def.id).map(|s| s.status);
            match status {
                Some(StageStatus::Done | StageStatus::Skipped) => continue,
                Some(StageStatus::AwaitingApproval) => {
                    self.update(&ctx.run, |r| r.status = RunStatus::AwaitingApproval);
                    return Ok(());
                }
                _ => {}
            }
            self.update(&ctx.run, |r| {
                let st = stage_mut(r, &def.id);
                st.status = StageStatus::Running;
                st.awaiting_since = None;
                st.started_at = Some(now());
                st.error = None;
            });
            let kind = serde_json::to_value(def.kind).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
            let agent = def.agent.as_ref().map(|a| format!(": {a}")).unwrap_or_default();
            self.info(run_id, format!("▶ Stage \"{}\" ({kind}{agent})", def.id));

            let mut needs_review = false;
            let res = match def.kind {
                StageType::Agent => self.agent_stage(&ctx, def).await,
                StageType::Fanout => self.fanout_stage(&ctx, def).await,
                StageType::Verify => self.verify_stage(&ctx, def).await.map(|review| needs_review = review),
            };
            self.note_commits(&ctx, def).await;
            if let Err(e) = res {
                self.update(&ctx.run, |r| {
                    let st = stage_mut(r, &def.id);
                    st.status = StageStatus::Failed;
                    st.ended_at = Some(now());
                    st.error = Some(e.to_string());
                });
                return Err(e);
            }
            if def.approval == Some(true) || needs_review {
                self.update(&ctx.run, |r| {
                    let st = stage_mut(r, &def.id);
                    st.status = StageStatus::AwaitingApproval;
                    st.awaiting_since = Some(now());
                    r.status = RunStatus::AwaitingApproval;
                });
                if !needs_review {
                    self.info(run_id, format!("⏸ Stage \"{}\" is waiting for your approval.", def.id));
                }
                return Ok(());
            }
            self.update(&ctx.run, |r| {
                let st = stage_mut(r, &def.id);
                st.status = StageStatus::Done;
                st.ended_at = Some(now());
            });
        }

        if !self.final_suite(&ctx, &wf).await? {
            return Ok(());
        }

        let completed = self.update(&ctx.run, |r| {
            let unmet: Vec<String> = r.criteria.iter().filter(|c| !c.resolved()).map(|c| c.id.clone()).collect();
            if unmet.is_empty() {
                r.status = RunStatus::Completed;
                true
            } else {
                r.status = RunStatus::Failed;
                r.error = Some(format!("unverified acceptance criteria: {}", unmet.join(", ")));
                false
            }
        });
        if completed {
            let branch = ctx.run.lock().branch.clone();
            self.info(run_id, format!("✔ Run completed. Review branch {branch} and merge when ready."));
        }
        Ok(())
    }

    /// When nothing verified the work (no verify stage ran), run the project's `testCommand` once on the
    /// finished work. A failure fails the run with the end of the output. Returns whether the run may complete.
    async fn final_suite(&self, ctx: &Arc<Ctx>, wf: &WorkflowDef) -> Result<bool> {
        let Some(cmd) = ctx.config.test_command.as_deref().map(str::trim).filter(|c| !c.is_empty()) else { return Ok(true) };
        let (needed, worktree) = {
            let r = ctx.run.lock();
            (needs_final_suite(&r, &full_plan(wf, &r.follow_ups)), PathBuf::from(&r.worktree))
        };
        if !needed {
            return Ok(true);
        }
        self.info(&ctx.run_id, format!("No verification step ran, so running the test suite (`{cmd}`) on the finished work…"));
        let env = vec![("CARGO_TARGET_DIR".to_string(), shared_cargo_target(&ctx.project.id).display().to_string())];
        let log = self.store.dir(&ctx.run_id)?.join("logs").join(format!("final-suite-{}.log", chrono::Utc::now().format("%Y%m%d%H%M%S")));
        let Some(suite) = checks::run_suite(cmd, &worktree, &env, &log, &ctx.token).await else {
            bail!("cancelled");
        };
        if suite.ok {
            self.info(&ctx.run_id, format!("✔ Test suite passed in {}s.", suite.secs));
            return Ok(true);
        }
        let error = format!(
            "The test suite (`{cmd}`) fails on the finished work. Send a follow-up to fix it, or resume after fixing it yourself. End of its output:\n{}",
            suite.tail
        );
        self.update(&ctx.run, |r| {
            r.status = RunStatus::Failed;
            r.error = Some(error.clone());
        });
        self.store.log(&ctx.run_id, None, LogKind::Error, error);
        Ok(false)
    }

    async fn triage(self: &Arc<Self>, ctx: &Arc<Ctx>) -> Result<()> {
        let (requested, prompt, worktree) = {
            let r = ctx.run.lock();
            if r.triage.is_some() || (!r.workflow.is_empty() && !r.stages.is_empty()) {
                return Ok(());
            }
            (r.requested_workflow.clone(), r.prompt.clone(), PathBuf::from(&r.worktree))
        };
        let project_agents = load_project_agents(&ctx.project);
        let candidates: Vec<&WorkflowDef> = match pick_candidates(&ctx.workflows, &project_agents, &requested).map_err(StopRun)? {
            Pick::Candidates(c) => c,
            Pick::Generalist { reason } => {
                let model = ctx.agents.get(GENERALIST).and_then(|a| a.model.clone()).unwrap_or_else(|| settings::current().default_model.unwrap_or_else(|| "sonnet".into()));
                self.info(
                    &ctx.run_id,
                    format!("No runnable workflow is enabled for this project ({reason}), so this task runs with the default generalist: one build step on {model}."),
                );
                self.update(&ctx.run, |r| {
                    r.workflow = GENERALIST.into();
                    r.triage = Some(Triage { workflow: GENERALIST.into(), skip_stages: vec![], reasoning: format!("default generalist used: {reason}") });
                });
                return Ok(());
            }
        };
        let mut optional: Vec<String> = vec![];
        for s in candidates.iter().flat_map(|w| w.stages.iter()).filter(|s| s.is_optional()) {
            if !optional.contains(&s.id) {
                optional.push(s.id.clone());
            }
        }
        if requested != "auto" && optional.is_empty() {
            self.update(&ctx.run, |r| r.workflow = requested.clone());
            return Ok(());
        }
        let list = candidates
            .iter()
            .map(|w| {
                let stages: Vec<String> = w.stages.iter().map(|s| format!("{}{}", s.id, if s.is_optional() { " (optional)" } else { "" })).collect();
                format!("- **{}** — {}\n  stages: {}", w.name, w.description, stages.join(" → "))
            })
            .collect::<Vec<_>>()
            .join("\n");
        let names: Vec<String> = candidates.iter().map(|w| w.name.clone()).collect();
        let res = self.invoke(ctx, triage_opts(worktree, schemas::triage(&names, &optional), &prompt, &list)).await?;
        if !res.ok {
            return Err(StopRun(format!("triage failed: {}", res.error.unwrap_or_default())).into());
        }
        let out = res.structured.unwrap_or(Value::Null);
        let picked = out.get("workflow").and_then(Value::as_str).unwrap_or_default();
        let chosen = candidates.iter().find(|w| w.name == picked).copied().unwrap_or(candidates[0]);
        let allowed: HashSet<&str> = chosen.stages.iter().filter(|s| s.is_optional()).map(|s| s.id.as_str()).collect();
        let skip: Vec<String> = out
            .get("skipStages")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).filter(|s| allowed.contains(s)).map(String::from).collect())
            .unwrap_or_default();
        let reasoning = out.get("reasoning").and_then(Value::as_str).unwrap_or_default().to_string();
        let skip = merge_skip(chosen, skip, &ctx.settings.skip_stages);
        let skipping = if skip.is_empty() { String::new() } else { format!(", skipping {}", skip.join(", ")) };
        self.info(&ctx.run_id, format!("Triage chose workflow \"{}\"{skipping}. {reasoning}", chosen.name));
        self.update(&ctx.run, |r| {
            r.workflow = chosen.name.clone();
            r.triage = Some(Triage { workflow: chosen.name.clone(), skip_stages: skip, reasoning });
        });
        Ok(())
    }

    /// An agent stopped mid-step leaves uncommitted edits in the worktree; the next commit would pick
    /// them up as another stage's work. Save them as a patch in the artifacts and start from HEAD.
    async fn set_aside_leftovers(&self, ctx: &Arc<Ctx>, worktree: &Path) -> Result<()> {
        let Some(patch) = git::set_aside(worktree).await? else { return Ok(()) };
        let (dir, stage) = {
            let r = ctx.run.lock();
            let stage = r.invocations.iter().rev().find(|i| i.task_id.is_none() && i.stage_id != "triage").map(|i| i.stage_id.clone()).unwrap_or_else(|| "run".into());
            (PathBuf::from(&r.artifacts_dir).join(LEFTOVERS_DIR), stage)
        };
        ensure_dir(&dir)?;
        let file = dir.join(format!("{stage}-{}.patch", chrono::Utc::now().format("%Y%m%d%H%M%S")));
        fs::write(&file, patch)?;
        self.info(
            &ctx.run_id,
            format!("Set aside unfinished changes left by a stopped agent: {}. They are not on the run's branch; apply them with `git apply` if you want them.", file.display()),
        );
        Ok(())
    }

    /// A new follow-up: ask the router whether unfinished stages resume or are skipped, whether the message
    /// asks for new work, and whether that work is small or runs the full workflow (unless the user chose).
    /// Then add the follow-up's stages. Runs once per follow-up.
    async fn route_follow_up(self: &Arc<Self>, ctx: &Arc<Ctx>, wf: &WorkflowDef) -> Result<()> {
        let (n, message, unfinished, listing, prompt, worktree, requested) = {
            let r = ctx.run.lock();
            // Follow-ups from before routing existed already have their stages: nothing to decide.
            let Some(f) = r.follow_ups.last().filter(|f| f.route.is_none() && f.stage_ids.is_empty()) else { return Ok(()) };
            let unfinished = unfinished_stages(&r, f.n);
            let listing: Vec<String> = unfinished
                .iter()
                .filter_map(|id| r.stages.iter().find(|s| &s.id == id))
                .map(|s| {
                    let last = r.invocations.iter().rev().find(|i| i.stage_id == s.id && i.task_id.is_none()).and_then(|i| i.summary.clone()).filter(|t| !t.is_empty());
                    format!(
                        "- **{}** ({}){}{}",
                        s.id,
                        s.agent.as_deref().unwrap_or("parallel tasks"),
                        s.error.as_ref().map(|e| format!(" — stopped: {}", clip(e, 300))).unwrap_or_default(),
                        last.map(|t| format!("\n  last message from its agent: {}", clip(&t, 400))).unwrap_or_default()
                    )
                })
                .collect();
            (f.n, f.message.clone(), unfinished, listing.join("\n"), clip(&r.prompt, 1500), PathBuf::from(&r.worktree), f.requested_size)
        };
        let (skip, new_work, size, reasoning) = if unfinished.is_empty() && requested.is_some() {
            (vec![], true, requested, String::new())
        } else {
            let stages: Vec<String> = wf.stages.iter().map(|s| format!("{} ({})", s.id, s.agent.as_deref().unwrap_or("parallel tasks"))).collect();
            let opts = InvokeOpts {
                agent: system_agents::PILOT.into(),
                stage_id: "triage".into(),
                task_id: None,
                label: format!("Read follow-up {n}"),
                cwd: worktree,
                schema: Some(schemas::follow_up_route(&unfinished, requested.is_none())),
                env: vec![],
                prompt: format!(
                    "# Original request\n{prompt}\n\n# Workflow \"{}\"\n{}\n\n# Unfinished stages, in order\n{}\n\n# The user's message (follow-up {n})\n{message}\n\nReturn structured output.",
                    wf.name,
                    stages.join(" → "),
                    if listing.is_empty() { "(none: the run had finished)".to_string() } else { listing },
                ),
                system_agent: Some(system_agents::router()),
            };
            let res = self.invoke(ctx, opts).await?;
            match res.structured.filter(|_| res.ok) {
                Some(o) => (
                    o.get("skipStages").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).filter(|s| unfinished.iter().any(|u| u == s)).map(String::from).collect()).unwrap_or_default(),
                    o.get("newWork").and_then(Value::as_bool).unwrap_or(true),
                    requested.or_else(|| match o.get("size").and_then(Value::as_str) {
                        Some("small") => Some(FollowUpSize::Small),
                        _ => Some(FollowUpSize::Full),
                    }),
                    o.get("reasoning").and_then(Value::as_str).unwrap_or_default().to_string(),
                ),
                // Never drop what the user asked for: resume everything, then do the message in full.
                None => (vec![], true, requested, format!("couldn't read the message ({}), so it runs as a full follow-up", res.error.unwrap_or_default())),
            }
        };
        // A follow-up on a finished run is always new work.
        let new_work = new_work || unfinished.is_empty();
        let size = size.unwrap_or(FollowUpSize::Full);
        let (skip, dropped) = self.update(&ctx.run, |r| {
            let plan = full_plan(wf, &r.follow_ups);
            // Keep stages whose output a later stage needs (criteria for verify, tasks for a fan-out).
            let mut skip: Vec<String> = skip;
            let mut dropped = vec![];
            while let Some(p) = skip_problems(r, &plan, &skip).into_iter().next() {
                let Some(pos) = skip.iter().rposition(|s| p.starts_with(&format!("skipping \"{s}\""))) else { break };
                dropped.push(skip.remove(pos));
            }
            apply_route(r, wf, n, skip.clone(), new_work.then_some(size), reasoning.clone());
            (skip, dropped)
        });
        let resumed: Vec<&String> = unfinished.iter().filter(|u| !skip.contains(u)).collect();
        let mut parts = vec![];
        if !resumed.is_empty() {
            parts.push(format!("resuming {}", resumed.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
        }
        if !skip.is_empty() {
            parts.push(format!("skipping {}", skip.join(", ")));
        }
        if !dropped.is_empty() {
            parts.push(format!("keeping {} because later stages need its output", dropped.join(", ")));
        }
        let chosen = if requested.is_some() { " (your choice)" } else { "" };
        parts.push(match (new_work, size) {
            (false, _) => "no new work".into(),
            (true, FollowUpSize::Full) => format!("{}the full \"{}\" workflow for the new request{chosen}", if resumed.is_empty() { "running " } else { "then " }, wf.name),
            (true, FollowUpSize::Small) => format!("{}a small follow-up (spec, build, verify){chosen}", if resumed.is_empty() { "running " } else { "then " }),
        });
        let mut line = parts.join(", ");
        if let Some(c) = line.get(..1) {
            line = c.to_uppercase() + &line[1..];
        }
        self.info(&ctx.run_id, format!("Follow-up {n}: {line}. {reasoning}"));
        Ok(())
    }

    // ------------------------------------------------------------ stages

    async fn agent_stage(self: &Arc<Self>, ctx: &Arc<Ctx>, def: &StageDef) -> Result<()> {
        let agent = def.agent.clone().unwrap_or_default();
        let implementers = implementers_of(&ctx.agents);
        let schema = match def.output {
            Some(OutputKind::Criteria) => Some(schemas::criteria()),
            Some(OutputKind::Tasks) => Some(schemas::tasks(&implementers.iter().map(|a| a.name.clone()).collect::<Vec<_>>())),
            Some(OutputKind::Verdict) => Some(schemas::verdict()),
            Some(OutputKind::Followup) => Some(schemas::follow_up_criteria()),
            None => None,
        };
        let worktree = PathBuf::from(&ctx.run.lock().worktree);
        let scope = follow_up_of(&def.id);

        let max_criteria = ctx.config.max_criteria.unwrap_or(10).max(1) as usize;
        let mut problems: Vec<String> = vec![];
        // A follow-up's required files may exist from earlier steps: they must be written during this one.
        let since = scope.map(|_| std::time::SystemTime::now() - Duration::from_secs(2));
        for attempt in 1..=3 {
            let mut extra = vec![];
            if def.output == Some(OutputKind::Tasks) {
                extra.push(implementer_list(&implementers));
            }
            if !problems.is_empty() {
                extra.push(format!("# Your previous attempt was rejected\nFix these problems:\n{}", bullets(&problems)));
            }
            let res = self
                .invoke(
                    ctx,
                    InvokeOpts {
                        agent: agent.clone(),
                        stage_id: def.id.clone(),
                        task_id: None,
                        label: if attempt > 1 { format!("{} (retry {})", def.id, attempt - 1) } else { def.id.clone() },
                        cwd: worktree.clone(),
                        prompt: self.stage_prompt(ctx, Some(def), extra),
                        schema: schema.clone(),
                        env: vec![],
                        system_agent: None,
                    },
                )
                .await?;
            if !res.ok {
                bail!("{agent} failed: {}", res.error.unwrap_or_default());
            }
            let summary = summary_of(&res.structured).unwrap_or_else(|| res.text.clone());
            problems = self.update(&ctx.run, |r| {
                let mut p = missing_artifacts(r, def, since);
                match def.output {
                    Some(OutputKind::Criteria) => p.extend(apply_criteria(r, &res.structured, max_criteria)),
                    Some(OutputKind::Tasks) => p.extend(apply_tasks(r, &ctx.agents, &res.structured, scope)),
                    Some(OutputKind::Verdict) => apply_verdict(r, &res.structured, false),
                    Some(OutputKind::Followup) => {
                        let n = scope.unwrap_or_default();
                        p.extend(append_criteria(r, n, &res.structured, max_criteria.div_ceil(2)));
                        if p.is_empty() {
                            shape_follow_up(r, n);
                        }
                    }
                    None => {}
                }
                stage_mut(r, &def.id).summary = Some(clip(&summary, 3000));
                p
            });
            if problems.is_empty() {
                break;
            }
            self.store.log(&ctx.run_id, None, LogKind::Error, format!("Stage \"{}\" output rejected:\n- {}", def.id, problems.join("\n- ")));
            if attempt == 3 {
                bail!("stage output still invalid after 3 attempts: {}", problems.join("; "));
            }
        }
        git::commit_all(&worktree, &format!("[orch] {} ({agent})", def.id)).await?;
        Ok(())
    }

    async fn fanout_stage(self: &Arc<Self>, ctx: &Arc<Ctx>, def: &StageDef) -> Result<()> {
        let scope = follow_up_of(&def.id);
        if !ctx.run.lock().tasks.iter().any(|t| t.follow_up == scope) {
            bail!("no tasks to run — an earlier stage must produce `output: tasks`");
        }
        let cap = def.max_parallel.or(ctx.config.max_parallel_agents).unwrap_or(3).max(1) as usize;
        self.update(&ctx.run, |r| {
            for t in r.tasks.iter_mut().filter(|t| t.follow_up == scope && t.status != TaskStatus::Done) {
                t.status = TaskStatus::Pending;
            }
        });

        let merge_lock = Arc::new(tokio::sync::Mutex::new(()));
        let mut set = JoinSet::new();
        let mut running = 0usize;
        loop {
            let start: Vec<String> = self.update(&ctx.run, |r| {
                let status: HashMap<String, TaskStatus> = r.tasks.iter().map(|t| (t.id.clone(), t.status)).collect();
                for t in r.tasks.iter_mut().filter(|t| t.follow_up == scope && t.status == TaskStatus::Pending) {
                    if t.depends_on.iter().any(|d| matches!(status.get(d), Some(TaskStatus::Failed | TaskStatus::Blocked))) {
                        t.status = TaskStatus::Blocked;
                        t.error = Some("a dependency failed".into());
                    }
                }
                let status: HashMap<String, TaskStatus> = r.tasks.iter().map(|t| (t.id.clone(), t.status)).collect();
                let ready: Vec<String> = r
                    .tasks
                    .iter()
                    .filter(|t| t.follow_up == scope && t.status == TaskStatus::Pending && t.depends_on.iter().all(|d| status.get(d) == Some(&TaskStatus::Done)))
                    .map(|t| t.id.clone())
                    .take(cap.saturating_sub(running))
                    .collect();
                for id in &ready {
                    task_mut(r, id).status = TaskStatus::Running;
                }
                ready
            });
            for id in start {
                running += 1;
                set.spawn(self.clone().run_task(ctx.clone(), id, def.id.clone(), merge_lock.clone()));
            }
            if running == 0 {
                break;
            }
            if set.join_next().await.is_some() {
                running -= 1;
            }
        }

        let bad = self.update(&ctx.run, |r| {
            let scoped = r.tasks.iter().filter(|t| t.follow_up == scope).count();
            let bad: Vec<String> = r
                .tasks
                .iter()
                .filter(|t| t.follow_up == scope && t.status != TaskStatus::Done)
                .map(|t| {
                    let st = serde_json::to_value(t.status).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
                    format!("{} ({st}{})", t.id, t.error.as_ref().map(|e| format!(": {e}")).unwrap_or_default())
                })
                .collect();
            stage_mut(r, &def.id).summary = Some(format!("{}/{scoped} tasks merged into {}", scoped - bad.len(), r.branch));
            bad
        });
        if !bad.is_empty() {
            bail!("tasks not completed: {}", bad.join(", "));
        }
        Ok(())
    }

    async fn run_task(self: Arc<Self>, ctx: Arc<Ctx>, task_id: String, stage_id: String, merge_lock: Arc<tokio::sync::Mutex<()>>) {
        let (task, others, run_worktree) = {
            let r = ctx.run.lock();
            let task = r.tasks.iter().find(|t| t.id == task_id).cloned().expect("task exists");
            let scope = task.follow_up;
            let others: Vec<Task> = r.tasks.iter().filter(|t| t.id != task_id && t.follow_up == scope).cloned().collect();
            (task, others, PathBuf::from(&r.worktree))
        };
        let repo = PathBuf::from(&ctx.project.path);
        let branch = format!("orch/{}/t-{}", ctx.run_id, task.id);
        let wt = worktrees_root().join(&ctx.project.id).join(&ctx.run_id).join(format!("t-{}", task.id));

        let outcome: Result<()> = async {
            git::remove_worktree(&repo, &wt).await;
            git::delete_branch(&repo, &branch).await;
            git::add_worktree(&repo, &wt, &branch, &git::head_commit(&run_worktree).await?).await?;
            link_dependencies(&repo, &wt).await;
            self.update(&ctx.run, |r| task_mut(r, &task.id).branch = Some(branch.clone()));

            let mut section = vec![format!("# Your task: {} — {}", task.id, task.title), task.description.clone()];
            if !task.covers.is_empty() {
                section.push(format!("Acceptance criteria this task covers: {}", task.covers.join(", ")));
            }
            if !task.depends_on.is_empty() {
                section.push(format!("Already merged into your branch (dependencies): {}", task.depends_on.join(", ")));
            }
            if !others.is_empty() {
                let list: Vec<String> = others.iter().map(|t| format!("- {}: {} ({})", t.id, t.title, t.agent)).collect();
                section.push(format!("Other tasks owned by other agents — do not do their work or edit their files:\n{}", list.join("\n")));
            }
            let section = section.join("\n\n");

            let artifacts_dir = ctx.run.lock().artifacts_dir.clone();
            let note_path = task_note_path(&artifacts_dir, &task.id);
            if let Some(dir) = note_path.parent() {
                let _ = fs::create_dir_all(dir);
            }

            let mut last: Option<AgentResult> = None;
            loop {
                let attempt = self.update(&ctx.run, |r| {
                    let t = task_mut(r, &task.id);
                    if t.attempts >= 2 {
                        return None;
                    }
                    t.attempts += 1;
                    Some(t.attempts)
                });
                let Some(attempt) = attempt else { break };
                let mut extra = vec![section.clone()];
                if let Some(n) = task.follow_up {
                    extra.insert(0, self.follow_up_section(&ctx, n));
                }
                if let Some(prev) = previous_attempt_section(fs::read_to_string(&note_path).ok().as_deref()) {
                    extra.push(prev);
                }
                if attempt > 1
                    && let Some(err) = last.as_ref().and_then(|r| r.error.clone()) {
                        extra.push(format!("# Previous attempt failed\n{err}\nContinue from the current state of the worktree."));
                    }
                extra.push(progress_note_instruction(&note_path));
                let res = self
                    .invoke(
                        &ctx,
                        InvokeOpts {
                            agent: task.agent.clone(),
                            stage_id: stage_id.clone(),
                            task_id: Some(task.id.clone()),
                            label: if attempt > 1 { format!("{} (retry)", task.id) } else { task.id.clone() },
                            cwd: wt.clone(),
                            prompt: self.stage_prompt(&ctx, None, extra),
                            schema: None,
                            env: vec![],
                            system_agent: None,
                        },
                    )
                    .await?;
                let stop = res.ok || res.cancelled;
                last = Some(res);
                if stop {
                    break;
                }
            }
            let res = match last {
                Some(r) if r.ok => r,
                Some(r) => bail!("{}", r.error.unwrap_or_else(|| "agent failed".into())),
                None => bail!("agent failed"),
            };
            self.update(&ctx.run, |r| task_mut(r, &task.id).summary = Some(clip(&res.text, 2000)));
            git::commit_all(&wt, &format!("[orch] task {}: {}", task.id, task.title)).await?;

            self.update(&ctx.run, |r| task_mut(r, &task.id).status = TaskStatus::Merging);
            {
                let _guard = merge_lock.lock().await;
                self.merge_task(&ctx, &task, &stage_id, &branch, &run_worktree).await?;
            }
            git::remove_worktree(&repo, &wt).await;
            self.update(&ctx.run, |r| {
                let t = task_mut(r, &task.id);
                t.status = TaskStatus::Done;
                t.error = None;
            });
            self.info(&ctx.run_id, format!("✔ Task \"{}\" merged.", task.id));
            Ok(())
        }
        .await;

        if let Err(e) = outcome {
            let msg = e.to_string();
            self.update(&ctx.run, |r| {
                let t = task_mut(r, &task.id);
                t.status = TaskStatus::Failed;
                t.error = Some(msg.clone());
            });
            self.store.log(&ctx.run_id, None, LogKind::Error, format!("Task \"{}\" failed: {msg}", task.id));
        }
    }

    async fn merge_task(self: &Arc<Self>, ctx: &Arc<Ctx>, task: &Task, stage_id: &str, branch: &str, run_worktree: &Path) -> Result<()> {
        let conflicts = match git::merge(run_worktree, branch, &format!("[orch] merge task {}", task.id)).await? {
            MergeResult::Clean => return Ok(()),
            MergeResult::Conflicts(files) => files,
        };
        self.info(&ctx.run_id, format!("Merge conflict for \"{}\" in {} — handing to integrator.", task.id, conflicts.join(", ")));
        let fixer = if ctx.agents.contains_key("integrator") { "integrator" } else { "engineer" };
        let res = self
            .invoke(
                ctx,
                InvokeOpts {
                    agent: fixer.into(),
                    stage_id: stage_id.into(),
                    task_id: Some(task.id.clone()),
                    label: format!("resolve conflicts: {}", task.id),
                    cwd: run_worktree.to_path_buf(),
                    schema: None,
                    env: vec![],
                    system_agent: None,
                    prompt: self.stage_prompt(
                        ctx,
                        None,
                        vec![format!(
                            "# Resolve merge conflicts\nBranch `{branch}` (task \"{}: {}\") is being merged into this worktree and conflicts in:\n{}\n\nTask description:\n{}\n\nKeep the intent of both sides. Remove every conflict marker. Do not commit — the orchestrator commits the merge.",
                            task.id,
                            task.title,
                            bullets(&conflicts),
                            task.description
                        )],
                    ),
                },
            )
            .await;
        let markers: Vec<&String> = conflicts
            .iter()
            .filter(|f| fs::read_to_string(run_worktree.join(f)).is_ok_and(|s| s.lines().any(|l| l.starts_with("<<<<<<< ") || l.starts_with(">>>>>>> "))))
            .collect();
        let failure = match &res {
            Err(e) => Some(e.to_string()),
            Ok(r) if !r.ok => Some(r.error.clone().unwrap_or_default()),
            _ if !markers.is_empty() => Some(format!("markers left in {}", markers.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "))),
            _ => None,
        };
        if let Some(why) = failure {
            git::abort_merge(run_worktree).await;
            bail!("could not resolve merge conflicts ({why})");
        }
        git::commit_all(run_worktree, &format!("[orch] merge task {} (conflicts resolved)", task.id)).await?;
        Ok(())
    }

    /// Verify → fix loop. Returns `true` when the run must pause for the user's review:
    /// criteria the tester couldn't check (or thinks are wrong), or failures left after the last round.
    async fn verify_stage(self: &Arc<Self>, ctx: &Arc<Ctx>, def: &StageDef) -> Result<bool> {
        if ctx.run.lock().criteria.is_empty() {
            bail!("no acceptance criteria to verify — an earlier stage must produce `output: criteria`");
        }
        let max = def.max_iterations.unwrap_or(3);
        let worktree = PathBuf::from(&ctx.run.lock().worktree);
        let checker = def.agent.clone().unwrap_or_default();
        loop {
            let (round, ids, passed, decided) = self.update(&ctx.run, |r| {
                let st = stage_mut(r, &def.id);
                let round = st.iterations.unwrap_or(0) + 1;
                st.iterations = Some(round);
                let already = std::mem::take(&mut st.partial_verdicts);
                if round == 1 {
                    for c in r.criteria.iter_mut().filter(|c| c.reviewed.as_deref() == Some("auto")) {
                        c.reviewed = None;
                        c.status = CriterionStatus::Pending;
                    }
                }
                // The user's review decisions stick. Round 1 checks everything else; later rounds
                // only re-check what is not passing, so earlier passes keep their status and evidence.
                let mut selected = select_for_round(&r.criteria, round);
                if let (Some(n), 1) = (follow_up_of(&def.id), round) {
                    // Follow-ups verify their own new criteria; earlier passes are covered by the regression test run.
                    let marker = follow_up_marker(n);
                    selected.retain(|id| r.criteria.iter().any(|c| &c.id == id && (c.covered_by.contains(&marker) || c.status != CriterionStatus::Pass)));
                }
                // Resuming after a tester crashed: keep the verdicts the other testers already gave.
                selected.retain(|id| !already.contains(id));
                for c in r.criteria.iter_mut().filter(|c| selected.contains(&c.id)) {
                    c.status = CriterionStatus::Pending;
                }
                let ids: Vec<&str> = selected.iter().map(String::as_str).collect();
                let passed: Vec<&str> = if round > 1 {
                    r.criteria.iter().filter(|c| c.reviewed.is_none() && c.status == CriterionStatus::Pass).map(|c| c.id.as_str()).collect()
                } else {
                    vec![]
                };
                let decided: Vec<String> = r
                    .criteria
                    .iter()
                    .filter_map(|c| c.reviewed.as_ref().map(|how| format!("- {} ({how} by the user{})", c.id, c.review_note.as_ref().map(|n| format!(": {n}")).unwrap_or_default())))
                    .collect();
                (round, ids.join(", "), passed.join(", "), decided)
            });
            if ids.is_empty() {
                return Ok(false);
            }
            let mut ask = format!(
                "# Verification round {round} of {max}\nReturn a verdict for **every** one of these acceptance criteria: {{IDS}}.\n\
                 - `pass` / `fail`: only with evidence you produced (a command and its output, a test, a screenshot you looked at).\n\
                 - `needs_review`: you could not verify it automatically, or the criterion itself is wrong or impossible \
                 (contradicts the request, wrong maths, demands something no code can do). Say exactly what a human should check, or why it's wrong. \
                 Never mark a correct implementation `fail` because the criterion is wrong."
            );
            if round > 1 && !passed.is_empty() {
                let regression = if ctx.config.test_command.is_some() { "Shipyard's test-suite run below is the regression check" } else { "Run the project's existing test suite once as a regression check" };
                ask.push_str(&format!(
                    "\n\nThese criteria passed in an earlier round and are NOT being re-checked: {passed}. \
                     {regression}. If it shows a regression related to one of them, \
                     you may also return that criterion with `fail` and the evidence, so it goes back to the fix agent."
                ));
            }
            if !decided.is_empty() {
                ask.push_str(&format!("\n\nAlready decided by the user — do not verify these:\n{}", decided.join("\n")));
            }
            let id_list: Vec<String> = ids.split(", ").map(String::from).collect();
            let prepared = self.prepare_checks(ctx, def, round, &worktree, &id_list).await?;
            let tested = self.run_testers(ctx, def, round, &checker, &worktree, &ask, &prepared.plans).await;
            drop(prepared); // stop the app and browser before any fixing
            let (structured, summary) = tested?;
            let (failing, review) = self.update(&ctx.run, |r| {
                apply_verdict(r, &structured, true);
                stage_mut(r, &def.id).summary = Some(clip(&summary, 3000));
                failing_and_review(r)
            });
            git::commit_all(&worktree, &format!("[orch] {} #{round}", def.id)).await?;
            if failing.is_empty() || round >= max {
                if failing.is_empty() && review == 0 {
                    return Ok(false);
                }
                if ctx.config.review_mode.as_deref() != Some("pause") {
                    // Don't stop the run: drop criteria the tester says are wrong, mark the rest as not verified.
                    let open = self.update(&ctx.run, auto_resolve);
                    self.info(&ctx.run_id, format!("Finished verification without stopping. Not verified, check before launching: {}", open.join(", ")));
                    return Ok(false);
                }
                let mut why = vec![];
                if !failing.is_empty() {
                    why.push(format!("{} still failing after {round} round(s)", failing.len()));
                }
                if review > 0 {
                    why.push(format!("{review} the tester couldn't verify or thinks are wrong"));
                }
                self.info(&ctx.run_id, format!("⏸ Verification needs your review: {}. Confirm, waive or send back each one.", why.join("; ")));
                return Ok(true);
            }

            let fixer = def.fix_agent.clone().unwrap_or_else(|| "engineer".into());
            let details: Vec<String> = failing.iter().map(|c| format!("## {}: {}\nEvidence: {}", c.id, c.text, c.evidence.as_deref().unwrap_or("(none)"))).collect();
            let feedback = ctx.run.lock().stages.iter().find(|s| s.id == def.id).map(|s| s.feedback.clone()).unwrap_or_default();
            let feedback = if feedback.is_empty() { String::new() } else { format!("\n\n# Feedback from the user — address it\n{}", bullets(&feedback)) };
            let fix = self
                .invoke(
                    ctx,
                    InvokeOpts {
                        agent: fixer.clone(),
                        stage_id: def.id.clone(),
                        task_id: None,
                        label: format!("fix #{round}"),
                        cwd: worktree.clone(),
                        schema: None,
                        env: vec![],
                        system_agent: None,
                        prompt: self.stage_prompt(
                            ctx,
                            None,
                            vec![
                                follow_up_of(&def.id).map(|n| self.follow_up_section(ctx, n)).unwrap_or_default(),
                                format!(
                                    "# Fix failed verification (round {round})\nThe tester reported these acceptance criteria as failing:\n\n{}\n\nFix the root causes in the code. Re-run the failing checks yourself before finishing.{feedback}",
                                    details.join("\n\n")
                                ),
                            ],
                        ),
                    },
                )
                .await?;
            if !fix.ok {
                bail!("{fixer} failed while fixing: {}", fix.error.unwrap_or_default());
            }
            git::commit_all(&worktree, &format!("[orch] fix #{round} ({fixer})")).await?;
        }
    }

    /// Before the testers start: run the test suite once, start the app and a browser if some criteria need them
    /// (and the change touches the UI), and split the criteria between testers by how they are checked.
    async fn prepare_checks(self: &Arc<Self>, ctx: &Arc<Ctx>, def: &StageDef, round: u32, worktree: &Path, ids: &[String]) -> Result<Prepared> {
        let (kinds, base) = {
            let r = ctx.run.lock();
            let kinds: Vec<(String, Kind)> = ids.iter().map(|id| (id.clone(), r.criteria.iter().find(|c| &c.id == id).map(checks::kind_of).unwrap_or(Kind::Code))).collect();
            let base = follow_up_of(&def.id).and_then(|n| r.follow_ups.iter().find(|f| f.n == n).map(|f| f.start_commit.clone())).unwrap_or_else(|| r.base_commit.clone());
            (kinds, base)
        };
        let ui = checks::touches_ui(&checks::changed_files(worktree, &base).await, ctx.config.ui_paths.as_deref());
        let skipped_ui = !ui && kinds.iter().any(|(_, k)| *k == Kind::Ui);
        // No UI files changed: UI criteria are about data the UI already shows, so they're checked without a browser.
        let kinds: Vec<(String, Kind)> = kinds.into_iter().map(|(id, k)| (id, if k == Kind::Ui && !ui { Kind::Service } else { k })).collect();
        let wants_browser = kinds.iter().any(|(_, k)| *k == Kind::Ui);
        let groups = checks::tester_groups(&kinds, ctx.config.parallel_verify_from.unwrap_or(8) as usize);
        let wants_app = groups.iter().any(|g| g.app);

        let logs = self.store.dir(&ctx.run_id)?.join("logs");
        let tag = format!("{}-{round}", def.id);
        let env = vec![("CARGO_TARGET_DIR".to_string(), shared_cargo_target(&ctx.project.id).display().to_string())];
        let set = |c: &Option<String>| c.as_deref().map(str::trim).filter(|c| !c.is_empty()).map(String::from);
        let (test_cmd, preview_cmd) = (set(&ctx.config.test_command), set(&ctx.config.preview_command).filter(|_| wants_app));
        let suite = async {
            match &test_cmd {
                Some(cmd) => checks::run_suite(cmd, worktree, &env, &logs.join(format!("{tag}-suite.log")), &ctx.token).await,
                None => None,
            }
        };
        let preview = async {
            match &preview_cmd {
                Some(cmd) => Some(checks::start_preview(cmd, worktree, &env, &logs.join(format!("{tag}-app.log")), &ctx.token).await),
                None => None,
            }
        };
        let browser = async { if wants_browser { Some(checks::start_browser(&logs.join(format!("{tag}-chrome.log"))).await) } else { None } };
        let started = Instant::now();
        let (suite, preview, browser) = tokio::join!(suite, preview, browser);
        if ctx.token.is_cancelled() {
            bail!("cancelled");
        }

        let mut notes = vec![];
        let mut procs = vec![];
        let (mut app_parts, mut app_env) = (vec![], vec![]);
        if skipped_ui {
            notes.push("no UI files changed, so no browser checks".to_string());
            app_parts.push("No UI files changed in this change, so don't open a browser: check the UI-related criteria through the API, the code and tests.".to_string());
        }
        match preview {
            Some(Ok((proc, port))) => {
                notes.push(format!("app running at http://127.0.0.1:{port}"));
                app_parts.push(format!(
                    "# The app\nShipyard started the app from this worktree at http://127.0.0.1:{port} (`previewCommand`). \
                     Use it for your checks; don't start another copy of it and don't stop it."
                ));
                app_env.push(("SHIPYARD_APP_URL".to_string(), format!("http://127.0.0.1:{port}")));
                procs.push(proc);
            }
            Some(Err(e)) => {
                notes.push("the app didn't start (previewCommand)".into());
                app_parts.push(format!("# The app\nShipyard couldn't start the app with `previewCommand`: {e}\nIf a criterion needs it running, start it yourself."));
            }
            None => {}
        }
        match browser {
            Some(Ok((proc, port))) => {
                notes.push("browser ready".into());
                app_parts.push(browser_help(&checks::cli_bin()));
                app_env.push(("SHIPYARD_CDP_PORT".to_string(), port.to_string()));
                procs.push(proc);
            }
            Some(Err(e)) => {
                notes.push(format!("no browser ({})", e.lines().next().unwrap_or_default()));
                app_parts.push(format!("No browser was prepared ({}): take screenshots with headless Chrome as described in your instructions.", e.lines().next().unwrap_or_default()));
            }
            None => {}
        }
        let suite_note = match &suite {
            Some(s) => {
                notes.push(format!("test suite {} in {}s", if s.ok { "passed" } else { "FAILED" }, s.secs));
                if s.ok {
                    format!("# Test suite\nShipyard already ran the test suite (`{}`) on this version and it passed. Don't run the full suite again; run only the specific tests your criteria need.", s.command)
                } else {
                    format!(
                        "# Test suite\nShipyard already ran the test suite (`{}`) on this version and it FAILED. End of its output:\n```\n{}\n```\n\
                         Report each regression as `fail` on the most related of your criteria. Don't run the full suite again; run only the specific tests you need.",
                        s.command, s.tail
                    )
                }
            }
            None => String::new(),
        };
        if !notes.is_empty() {
            self.info(&ctx.run_id, format!("Prepared verification in {}s: {}.", started.elapsed().as_secs(), notes.join(", ")));
        }

        let k = groups.len();
        // Without a test command, exactly one tester runs the full suite: a code-only one if there is one.
        let suite_runner = if suite.is_some() || k == 1 { None } else { Some(groups.iter().position(|g| !g.app).unwrap_or(0)) };
        let plans = groups
            .into_iter()
            .enumerate()
            .map(|(i, g)| {
                let mut parts = vec![suite_note.clone()];
                match suite_runner {
                    Some(r) if r == i => parts.push("Run the project's full test suite once as a regression check.".into()),
                    Some(_) => parts.push("Another tester runs the full test suite: don't run it.".into()),
                    None => {}
                }
                if g.app {
                    parts.extend(app_parts.iter().cloned());
                } else if k > 1 {
                    parts.push("# How to check\nYour criteria can be proven with code: unit tests, commands and reading the code. Don't start the app, a server or a browser.".into());
                }
                TesterPlan { ids: g.ids, extra: parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("\n\n"), env: if g.app { app_env.clone() } else { vec![] } }
            })
            .collect();
        Ok(Prepared { plans, _procs: procs })
    }

    /// Run the tester (or several in parallel, one per group of criteria) and merge their verdicts.
    #[allow(clippy::too_many_arguments)]
    async fn run_testers(
        self: &Arc<Self>, ctx: &Arc<Ctx>, def: &StageDef, round: u32, checker: &str, worktree: &Path, ask: &str, plans: &[TesterPlan],
    ) -> Result<(Option<Value>, String)> {
        let k = plans.len();
        if k > 1 {
            self.info(&ctx.run_id, format!("Verifying {} criteria with {k} testers in parallel.", plans.iter().map(|p| p.ids.len()).sum::<usize>()));
        }
        let runs = plans.iter().enumerate().map(|(i, plan)| {
            let n = i + 1;
            let group = &plan.ids;
            let mut prompt = ask.replace("{IDS}", &group.join(", "));
            if !plan.extra.is_empty() {
                prompt.push_str("\n\n");
                prompt.push_str(&plan.extra);
            }
            if k > 1 {
                let base = 4400 + 100 * n;
                prompt.push_str(&format!(
                    "\n\n# You are tester {n} of {k}\nOther testers are checking the other criteria in this same worktree at the same time. \
                     Return verdicts only for: {}. To avoid clashing with them: if you start servers use ports {base}–{}, use your own temp \
                     directories, give any new test files a `-t{n}` suffix, write your report to `test-report-{n}.md` instead of test-report.md, \
                     and don't edit files you didn't create. Stop only processes you started yourself, by PID (save `$!` when you start them) — \
                     never `pkill`, `killall` or kill by name or pattern: that also kills the other testers.",
                    group.join(", "),
                    base + 9
                ));
            }
            let label = if k > 1 { format!("verify #{round} · tester {n}/{k}") } else { format!("verify #{round}") };
            let opts = InvokeOpts {
                agent: checker.to_string(),
                stage_id: def.id.clone(),
                task_id: None,
                label,
                cwd: worktree.to_path_buf(),
                schema: Some(schemas::verdict()),
                env: plan.env.clone(),
                system_agent: None,
                prompt: self.stage_prompt(ctx, Some(def), vec![prompt]),
            };
            async move {
                let first = self.invoke(ctx, opts.clone()).await?;
                if first.ok || first.cancelled || !killed_by_signal(&first) {
                    return Ok(first);
                }
                // Killed from outside (e.g. another agent's cleanup): one retry instead of failing the run.
                self.info(&ctx.run_id, format!("{} was stopped unexpectedly; retrying it once.", opts.label));
                self.invoke(ctx, InvokeOpts { label: format!("{} (retry)", opts.label), ..opts }).await
            }
        });
        let results = futures_util::future::join_all(runs).await;
        let (mut verdicts, mut summaries) = (vec![], vec![]);
        let mut failure: Option<anyhow::Error> = None;
        for (i, res) in results.into_iter().enumerate() {
            let res = match res {
                Ok(r) if r.ok => r,
                Ok(r) => {
                    failure.get_or_insert(anyhow!("{checker}{} failed: {}", if k > 1 { format!(" (tester {})", i + 1) } else { String::new() }, r.error.unwrap_or_default()));
                    continue;
                }
                Err(e) => {
                    failure.get_or_insert(e);
                    continue;
                }
            };
            if let Some(list) = res.structured.as_ref().and_then(|o| o.get("criteria")).and_then(Value::as_array) {
                verdicts.extend(list.iter().cloned());
            }
            let summary = summary_of(&res.structured).unwrap_or_else(|| res.text.clone());
            summaries.push(if k > 1 { format!("Tester {}: {summary}", i + 1) } else { summary });
        }
        if let Some(e) = failure {
            // Keep what the testers that finished found, so a resume only re-checks the rest.
            let saved = self.update(&ctx.run, |r| {
                let ids = apply_verdicts_for(r, &verdicts);
                stage_mut(r, &def.id).partial_verdicts = ids.clone();
                ids.len()
            });
            if saved > 0 {
                self.info(&ctx.run_id, format!("Kept {saved} verdicts from the testers that finished; resuming will only re-check the rest."));
            }
            return Err(e);
        }
        Ok((Some(serde_json::json!({ "criteria": verdicts })), summaries.join("\n\n")))
    }

    /// Free the project copies of merged runs that aren't running (branches and history stay).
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

    // ------------------------------------------------------------ prompts

    fn stage_prompt(&self, ctx: &Ctx, def: Option<&StageDef>, extra: Vec<String>) -> String {
        let r = ctx.run.lock();
        let mut parts = vec![format!("# Request\n{}", r.prompt), format!("# Artifacts from earlier steps (read the ones relevant to you)\n{}", list_artifacts(&r))];
        if !r.criteria.is_empty() && !matches!(def.and_then(|d| d.output), Some(OutputKind::Criteria | OutputKind::Followup)) {
            let list: Vec<String> = r.criteria.iter().map(|c| format!("- {}: {}", c.id, c.text)).collect();
            parts.push(format!("# Acceptance criteria\n{}", list.join("\n")));
        }
        if let Some(def) = def {
            parts.push(format!("# Your step: {}{}", def.id, def.instructions.as_ref().map(|i| format!("\n{i}")).unwrap_or_default()));
            if let Some(produces) = def.produces.as_ref().filter(|p| !p.is_empty()) {
                parts.push(format!("# Required outputs\nWrite these files into the artifacts directory ({}):\n{}", r.artifacts_dir, bullets(produces)));
            }
            match def.output {
                Some(OutputKind::Criteria) => parts.push("When done, return the acceptance criteria as structured output. They must match the ones in your spec.".into()),
                Some(OutputKind::Tasks) if follow_up_of(&def.id).is_some() => parts.push("When done, return the task breakdown for the follow-up as structured output. Every NEW acceptance criterion (the ones added by this follow-up) must be covered by at least one task; use only the new criterion ids in `covers`.".into()),
                Some(OutputKind::Tasks) => parts.push("When done, return the task breakdown as structured output. Every acceptance criterion must be covered by at least one task.".into()),
                Some(OutputKind::Followup) => parts.push(follow_up_spec_prompt(&r, follow_up_of(&def.id).unwrap_or_default())),
                _ => {}
            }
            if let Some(n) = follow_up_of(&def.id) {
                parts.insert(1, follow_up_text(&r, n));
                if follow_up_size(&r, n) == Some(FollowUpSize::Full) {
                    parts.insert(
                        2,
                        format!(
                            "# This step is part of follow-up {n}\nThe request above was already done and is on this branch; the whole workflow now runs again for the follow-up message. \
                             Do your step for the follow-up, building on the existing work and the earlier artifacts. Required output files replace their earlier versions."
                        ),
                    );
                }
            }
            if let Some(st) = r.stages.iter().find(|s| s.id == def.id).filter(|s| !s.feedback.is_empty()) {
                parts.push(format!("# Feedback from the human reviewer on your previous version — address all of it\n{}", bullets(&st.feedback)));
            }
            if def.kind == StageType::Agent {
                parts.extend(resume_sections(&r, &def.id));
            }
        }
        parts.extend(extra);
        parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("\n\n")
    }

    fn follow_up_section(&self, ctx: &Ctx, n: u32) -> String {
        follow_up_text(&ctx.run.lock(), n)
    }

    /// A follow-up that ends with new commits means the user has something new to merge.
    async fn note_commits(&self, ctx: &Arc<Ctx>, def: &StageDef) {
        let Some(n) = follow_up_of(&def.id) else { return };
        let (start, merged, wt) = {
            let r = ctx.run.lock();
            (r.follow_ups.iter().find(|f| f.n == n).map(|f| f.start_commit.clone()), r.merged, PathBuf::from(&r.worktree))
        };
        if merged != Some(true) {
            return;
        }
        if let (Some(start), Ok(head)) = (start, git::head_commit(&wt).await)
            && head != start {
                self.update(&ctx.run, |r| r.merged = Some(false));
            }
    }

    fn system_prompt(&self, ctx: &Ctx, agent: &AgentDef, cwd: &Path) -> String {
        let artifacts = ctx.run.lock().artifacts_dir.clone();
        let mut lines = vec![
            agent.prompt.clone(),
            "# Orchestration context".into(),
            format!("You are the \"{}\" agent in an automated multi-agent pipeline. No human is available during your step: do not ask questions — make reasonable assumptions and write them down.", agent.name),
            format!("- Your working directory is a git worktree of the project: {}", cwd.display()),
            format!("- Shared artifacts directory (specs, designs, reports from other agents): {artifacts}. Write documents you are asked for there, with exactly the requested file names."),
            "- Do not run git commands that change history or branches (commit, merge, rebase, checkout, reset, stash, push). The orchestrator commits your work when you finish.".into(),
        ];
        if let Some(cmd) = ctx.config.test_command.as_ref().filter(|c| !c.trim().is_empty()) {
            lines.push(format!("- Test command for this project: `{cmd}`"));
        }
        if let Some(notes) = ctx.config.context.as_ref().map(|c| c.trim()).filter(|c| !c.is_empty()) {
            lines.push(format!("\n# Project notes\n{notes}"));
        }
        lines.join("\n")
    }

    // ------------------------------------------------------------ invocation

    fn note_activity(&self, run: &SharedRun, inv_id: &str, name: &str, text: &str) {
        let mut guard = run.lock();
        guard.activity = Some(clip(&format!("{name} · {text}"), 120));
        if let Some(inv) = guard.invocations.iter_mut().find(|i| i.id == inv_id) {
            inv.activity = Some(clip(text, 120));
        }
        let mut last = self.last_activity_save.lock();
        let due = last.get(&guard.id).is_none_or(|t| t.elapsed() > Duration::from_secs(2));
        if due {
            last.insert(guard.id.clone(), Instant::now());
            let _ = self.store.save(&mut guard);
        }
    }

    async fn invoke(self: &Arc<Self>, ctx: &Arc<Ctx>, o: InvokeOpts) -> Result<AgentResult> {
        let mut o = o;
        if !ctx.agents.contains_key(&o.agent) && follow_up_of(&o.stage_id).is_some() {
            self.info(&ctx.run_id, format!("agent \"{}\" isn't enabled; using the default generalist for this step", o.agent));
            o.agent = GENERALIST.into();
        }
        if o.system_agent.is_none() && stage_uses_system_name(&ctx.agents, &o.agent) {
            self.info(&ctx.run_id, format!("stage \"{}\" names a built-in role that can't run stages; using the default generalist for this step", o.stage_id));
            o.agent = GENERALIST.into();
        }
        let agent = match &o.system_agent {
            Some(def) => def.clone(),
            None => resolve_agent(&ctx.agents, &o.agent)?,
        };
        let display = if o.system_agent.is_some() { "Triage".to_string() } else { agent.name.clone() };
        if let Some((_, msg)) = self.stop_reason.lock().get(&ctx.run_id).cloned() {
            return Err(StopRun(msg).into());
        }
        let run_override = ctx.run.lock().model_override.clone();
        let model = if o.system_agent.is_some() {
            triage_model(run_override.as_deref(), ctx.config.models.as_ref(), &ctx.settings)
        } else {
            resolve_model(run_override.as_deref(), ctx.config.models.as_ref(), &ctx.settings.models, &agent.name, agent.model.as_deref(), ctx.settings.default_model.as_deref())
        };
        let claude_effort = effective_effort(&model, agent.effort.as_deref());

        let run_permit = ctx.slots.clone().acquire_owned().await?;
        let global_permit = self.global_slots.clone().acquire().await;
        let cancel = ctx.token.child_token();
        if self.stop_reason.lock().contains_key(&ctx.run_id) {
            cancel.cancel();
        }

        let inv_id = self.update(&ctx.run, |r| {
            let id = format!("{}{}-{}", o.stage_id, o.task_id.as_ref().map(|t| format!("-{t}")).unwrap_or_default(), r.invocations.len() + 1);
            r.invocations.push(Invocation {
                id: id.clone(),
                agent: agent.name.clone(),
                model: model.clone(),
                effort: claude_effort.clone(),
                stage_id: o.stage_id.clone(),
                task_id: o.task_id.clone(),
                label: o.label.clone(),
                status: InvocationStatus::Running,
                started_at: now(),
                ended_at: None,
                summary: None,
                error: None,
                pid: None,
                activity: None,
            });
            id
        });
        self.store.log(&ctx.run_id, Some(&inv_id), LogKind::Info, format!("{} ({model}{}) started: {}", display, claude_effort.as_ref().map(|e| format!(" · {e}")).unwrap_or_default(), o.label));

        let on_activity: claude::ActivityFn = {
            let engine = self.clone();
            let (run, run_id, inv_id, name) = (ctx.run.clone(), ctx.run_id.clone(), inv_id.clone(), display.clone());
            Arc::new(move |kind, text: String| {
                let log_kind = if kind == ActivityKind::Tool { LogKind::Tool } else { LogKind::Text };
                engine.store.log(&run_id, Some(&inv_id), log_kind, text.clone());
                if kind == ActivityKind::Tool {
                    engine.note_activity(&run, &inv_id, &name, &text);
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
        let artifacts = PathBuf::from(&ctx.run.lock().artifacts_dir);
        let res = claude::run_agent(AgentCall {
            system_prompt: self.system_prompt(ctx, &agent, &o.cwd),
            cwd: o.cwd,
            prompt: o.prompt,
            model,
            effort: agent.effort.clone(),
            tools: agent.tools.clone(),
            add_dirs: vec![artifacts],
            json_schema: o.schema,
            setting_sources: ctx.config.setting_sources.clone().unwrap_or_else(|| "project".into()),
            permission_mode: ctx.config.permission_mode.clone().unwrap_or_else(|| "acceptEdits".into()),
            log_file: self.store.dir(&ctx.run_id)?.join("logs").join(format!("{inv_id}.jsonl")),
            cancel,
            on_activity,
            on_spawn,
            env: [vec![("CARGO_TARGET_DIR".into(), shared_cargo_target(&ctx.project.id).display().to_string())], o.env].concat(),
        })
        .await;
        drop(global_permit);
        drop(run_permit);

        self.update(&ctx.run, |r| {
            if let Some(inv) = r.invocations.iter_mut().find(|i| i.id == inv_id) {
                inv.pid = None;
                inv.activity = None;
                inv.status = if res.cancelled {
                    InvocationStatus::Cancelled
                } else if res.ok {
                    InvocationStatus::Done
                } else {
                    InvocationStatus::Failed
                };
                inv.ended_at = Some(now());
                inv.summary = Some(clip(&res.text, 2000));
                inv.error = res.error.clone();
            }
        });
        let (kind, text) = if res.ok {
            (LogKind::Result, format!("{} finished", display))
        } else {
            (LogKind::Error, format!("{} failed: {}", display, res.error.clone().unwrap_or_default()))
        };
        self.store.log(&ctx.run_id, Some(&inv_id), kind, text);

        if let Some((_, msg)) = self.stop_reason.lock().get(&ctx.run_id).cloned() {
            return Err(StopRun(msg).into());
        }
        Ok(res)
    }
}

// ---------------------------------------------------------------- helpers

/// Agents that may take tasks: everything except the synthetic generalist, which is the fallback when
/// nothing else is enabled. System agents are never in `agents`.
fn implementers_of(agents: &IndexMap<String, AgentDef>) -> Vec<&AgentDef> {
    let real: Vec<&AgentDef> = agents.values().filter(|a| a.name != GENERALIST).collect();
    if real.is_empty() { agents.values().filter(|a| a.name == GENERALIST).collect() } else { real }
}

/// A workflow stage naming `harbormaster` or `pilot` with no user agent of that name can't run them.
fn stage_uses_system_name(agents: &IndexMap<String, AgentDef>, agent: &str) -> bool {
    !agents.contains_key(agent) && system_agents::is_system_agent(agent)
}

/// Triage model: the run's own override, else the chat model resolution (project `models.lead`, Settings).
fn triage_model(run_override: Option<&str>, project_models: Option<&IndexMap<String, String>>, settings: &Settings) -> String {
    run_override
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(String::from)
        .unwrap_or_else(|| system_agents::resolve_chat_model(None, project_models, settings))
}

/// The triage invocation: always the built-in pilot, whatever user agents exist.
fn triage_opts(cwd: PathBuf, schema: Value, prompt: &str, workflow_list: &str) -> InvokeOpts {
    InvokeOpts {
        agent: system_agents::PILOT.into(),
        stage_id: "triage".into(),
        task_id: None,
        label: "Triage request".into(),
        cwd,
        schema: Some(schema),
        env: vec![],
        prompt: format!(
            "# Request\n{prompt}\n\n# Workflows you can choose from\n{workflow_list}\n\nPick the workflow and list the optional stages to skip (only ones marked optional). Return structured output."
        ),
        system_agent: Some(system_agents::pilot()),
    }
}

/// The workflow a new run asks for: non-empty explicit, else non-empty project default, else the settings
/// default when it is not "auto" and `usable`, else "auto".
pub(crate) fn resolve_requested_workflow(explicit: Option<String>, project: Option<String>, settings: &str, usable: impl Fn(&str) -> bool) -> String {
    explicit
        .filter(|w| !w.is_empty())
        .or_else(|| project.filter(|w| !w.is_empty()))
        .or_else(|| (settings != "auto" && !settings.is_empty() && usable(settings)).then(|| settings.to_string()))
        .unwrap_or_else(|| "auto".into())
}

/// Triage's skip list plus the settings' skip list, limited to `wf`'s optional stages. Triage order first, no duplicates.
pub(crate) fn merge_skip(wf: &WorkflowDef, triage_skip: Vec<String>, settings_skip: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for id in triage_skip.iter().chain(settings_skip) {
        if wf.stages.iter().any(|s| s.id == *id && s.is_optional()) && !out.contains(id) {
            out.push(id.clone());
        }
    }
    out
}

fn sync_stages(r: &mut Run, wf: &WorkflowDef) {
    let skip: HashSet<String> = r.triage.as_ref().map(|t| t.skip_stages.iter().cloned().collect()).unwrap_or_default();
    let previous = std::mem::take(&mut r.stages);
    r.stages = wf
        .stages
        .iter()
        .map(|def| {
            previous.iter().find(|s| s.id == def.id).cloned().unwrap_or_else(|| {
                new_stage(def, if def.is_optional() && skip.contains(&def.id) { StageStatus::Skipped } else { StageStatus::Pending })
            })
        })
        .collect();
    r.stages.extend(previous.into_iter().filter(|s| follow_up_of(&s.id).is_some()));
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

/// The run's work hasn't been through a verify stage: none in its plan, or all of them skipped.
fn needs_final_suite(r: &Run, plan: &[StageDef]) -> bool {
    !plan.iter().any(|d| d.kind == StageType::Verify && r.stages.iter().any(|s| s.id == d.id && s.status != StageStatus::Skipped))
}

/// Where unfinished changes of a stopped agent are saved, inside the run's artifacts directory.
const LEFTOVERS_DIR: &str = "leftovers";

fn resumable(status: RunStatus) -> Result<()> {
    if !matches!(status, RunStatus::Failed | RunStatus::Interrupted | RunStatus::Cancelled) {
        bail!("cannot resume a {} run", serde_json::to_value(status).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default());
    }
    Ok(())
}

/// Stopped or failed stages and unfinished tasks go back to pending. `clear_errors` false keeps
/// each stage's error so the follow-up router can see why it stopped (it's cleared when the stage starts).
fn reset_for_resume(r: &mut Run, clear_errors: bool) {
    for s in r.stages.iter_mut().filter(|s| matches!(s.status, StageStatus::Failed | StageStatus::Running)) {
        s.status = StageStatus::Pending;
        if clear_errors {
            s.error = None;
        }
        s.iterations = Some(0);
    }
    for t in r.tasks.iter_mut().filter(|t| t.status != TaskStatus::Done) {
        t.status = TaskStatus::Pending;
        t.error = None;
        t.attempts = 0;
    }
}

/// Stages that haven't finished, outside follow-up `n`'s own stages, in pipeline order.
fn unfinished_stages(r: &Run, n: u32) -> Vec<String> {
    r.stages
        .iter()
        .filter(|s| follow_up_of(&s.id) != Some(n))
        .filter(|s| matches!(s.status, StageStatus::Pending | StageStatus::Running | StageStatus::Failed | StageStatus::AwaitingApproval))
        .map(|s| s.id.clone())
        .collect()
}

fn mark_skipped(r: &mut Run, stage_id: &str, why: &str) {
    if let Some(st) = r.stages.iter_mut().find(|s| s.id == stage_id) {
        st.status = StageStatus::Skipped;
        st.awaiting_since = None;
        st.ended_at = Some(now());
        st.error = None;
        st.summary = Some(why.to_string());
    }
}

/// Why skipping `ids` would break a later stage: verify needs criteria, a fan-out needs tasks.
/// Each problem starts with `skipping "<id>"`.
fn skip_problems(r: &Run, plan: &[StageDef], ids: &[String]) -> Vec<String> {
    let skipped = |id: &str| ids.iter().any(|s| s == id) || r.stages.iter().any(|s| s.id == id && s.status == StageStatus::Skipped);
    let mut problems = vec![];
    for id in ids {
        let Some(pos) = plan.iter().position(|d| &d.id == id) else { continue };
        let scope = follow_up_of(id);
        let (needs, missing) = match plan[pos].output {
            Some(OutputKind::Criteria) => (StageType::Verify, r.criteria.is_empty()),
            Some(OutputKind::Tasks) => (StageType::Fanout, !r.tasks.iter().any(|t| t.follow_up == scope)),
            _ => continue,
        };
        if !missing {
            continue;
        }
        if let Some(later) = plan[pos + 1..].iter().find(|d| d.kind == needs && follow_up_of(&d.id) == scope && !skipped(&d.id)) {
            let what = if needs == StageType::Verify { "acceptance criteria to check" } else { "tasks to build" };
            problems.push(format!("skipping \"{id}\" would leave \"{}\" with no {what}; skip \"{}\" as well, or keep \"{id}\"", later.id, later.id));
        }
    }
    problems
}

/// Apply the router's decision for follow-up `n`: skip the chosen unfinished stages and, for new work
/// (`size` Some), add the follow-up's stages: a small spec/build/verify, or the whole workflow again.
fn apply_route(r: &mut Run, wf: &WorkflowDef, n: u32, skipped: Vec<String>, size: Option<FollowUpSize>, reasoning: String) {
    let unfinished = unfinished_stages(r, n);
    for id in &skipped {
        mark_skipped(r, id, &format!("Skipped at your request (follow-up {n})."));
    }
    let builder = main_builder(r);
    let triage_skip: Vec<String> = r.triage.as_ref().map(|t| t.skip_stages.clone()).unwrap_or_default();
    let defs = match size {
        Some(FollowUpSize::Full) => full_follow_up_defs(n, wf),
        Some(FollowUpSize::Small) => follow_up_defs(n, None, builder.as_deref()),
        None => vec![],
    };
    // A full follow-up skips the optional stages triage skipped for the original request.
    let prefix = format!("follow-up-{n}-");
    let states: Vec<StageState> = defs
        .iter()
        .map(|d| {
            let original = d.id.strip_prefix(&prefix).unwrap_or(&d.id);
            let skip = size == Some(FollowUpSize::Full) && d.is_optional() && triage_skip.iter().any(|s| s == original);
            new_stage(d, if skip { StageStatus::Skipped } else { StageStatus::Pending })
        })
        .collect();
    r.stages.extend(states);
    let resumed = unfinished.into_iter().filter(|id| !skipped.contains(id)).collect();
    if let Some(f) = r.follow_ups.iter_mut().find(|f| f.n == n) {
        f.stage_ids = defs.into_iter().map(|d| d.id).collect();
        f.builder = builder;
        f.route = Some(FollowUpRoute { resumed, skipped, new_work: size.is_some(), size, reasoning });
    }
}

/// The agent that built most of the run's tasks: a small follow-up's builder. None = the default engineer.
fn main_builder(r: &Run) -> Option<String> {
    let mut counts: IndexMap<&str, usize> = IndexMap::new();
    for t in &r.tasks {
        *counts.entry(t.agent.as_str()).or_default() += 1;
    }
    counts.into_iter().max_by_key(|(_, c)| *c).map(|(a, _)| a.to_string())
}

fn follow_up_size(r: &Run, n: u32) -> Option<FollowUpSize> {
    r.follow_ups.iter().find(|f| f.n == n).and_then(|f| f.route.as_ref()).and_then(|rt| rt.size)
}

/// For a stage running again after a stop: the user's notes sent since, and what its stopped attempt said.
fn resume_sections(r: &Run, stage_id: &str) -> Vec<String> {
    let mut parts = vec![];
    let notes: Vec<String> = r
        .follow_ups
        .iter()
        .filter(|f| f.route.as_ref().is_some_and(|rt| rt.resumed.iter().any(|s| s == stage_id)))
        .map(|f| format!("- {}", f.message))
        .collect();
    if !notes.is_empty() {
        parts.push(format!("# Note from the user, sent after this run was stopped\n{}", notes.join("\n")));
    }
    let last = r.invocations.iter().rev().find(|i| i.stage_id == stage_id && i.task_id.is_none());
    if let Some(inv) = last.filter(|i| matches!(i.status, InvocationStatus::Cancelled | InvocationStatus::Failed)) {
        let leftovers = fs::read_dir(Path::new(&r.artifacts_dir).join(LEFTOVERS_DIR))
            .map(|d| d.flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&format!("{stage_id}-")))).max())
            .ok()
            .flatten();
        let mut s = "# Your previous attempt at this step was stopped before it finished\nStart the step again from the current state of the worktree.".to_string();
        if let Some(text) = inv.summary.as_ref().filter(|t| !t.trim().is_empty()) {
            s.push_str(&format!(" Its last message, for context:\n> {}", clip(text, 1500).replace('\n', "\n> ")));
        }
        if let Some(p) = leftovers {
            s.push_str(&format!("\nIts unfinished file changes were not kept; they are saved as a patch in {} if anything there is worth reusing.", p.display()));
        }
        parts.push(s);
    }
    parts
}

fn new_stage(def: &StageDef, status: StageStatus) -> StageState {
    StageState { id: def.id.clone(), kind: def.kind, agent: def.agent.clone(), status, started_at: None, ended_at: None, error: None, feedback: vec![], iterations: None, summary: None, awaiting_since: None, partial_verdicts: vec![] }
}

/// The follow-up number encoded in a stage id like `follow-up-2-build`.
fn follow_up_of(stage_id: &str) -> Option<u32> {
    stage_id.strip_prefix("follow-up-")?.split('-').next()?.parse().ok()
}

/// A small follow-up's stages. `builder` builds and fixes (default: engineer).
pub(crate) fn follow_up_defs(n: u32, large: Option<bool>, builder: Option<&str>) -> Vec<StageDef> {
    let builder = builder.unwrap_or("engineer");
    let def = |suffix: &str, kind: StageType, agent: Option<&str>| StageDef {
        id: format!("follow-up-{n}-{suffix}"),
        kind,
        agent: agent.map(String::from),
        fix_agent: None,
        produces: None,
        output: None,
        approval: None,
        optional: None,
        instructions: None,
        max_parallel: None,
        max_iterations: None,
    };
    let mut spec = def("spec", StageType::Agent, Some("product-manager"));
    spec.output = Some(OutputKind::Followup);
    spec.instructions = Some("Turn the user's follow-up message into NEW acceptance criteria. Do not repeat or change existing criteria.".into());
    let mut plan = def("plan", StageType::Agent, Some("architect"));
    plan.output = Some(OutputKind::Tasks);
    plan.instructions = Some("Break only the follow-up into parallel tasks. Existing code is already built and merged on this branch.".into());
    let mut build = if large == Some(true) { def("build", StageType::Fanout, None) } else { def("build", StageType::Agent, Some(builder)) };
    if large != Some(true) {
        build.instructions = Some("Implement the follow-up described below on top of the existing work. Make the new acceptance criteria — and any criteria that are currently failing — pass. Run the tests before finishing.".into());
    }
    let mut verify = def("verify", StageType::Verify, Some("tester"));
    verify.fix_agent = Some(builder.into());
    verify.max_iterations = Some(3);
    vec![spec, plan, build, verify]
}

/// A full follow-up's stages: the workflow's own, prefixed with `follow-up-N-`. Its criteria stage appends
/// new criteria for the follow-up instead of replacing the run's.
pub(crate) fn full_follow_up_defs(n: u32, wf: &WorkflowDef) -> Vec<StageDef> {
    wf.stages
        .iter()
        .map(|d| {
            let mut d = d.clone();
            d.id = format!("follow-up-{n}-{}", d.id);
            if d.output == Some(OutputKind::Criteria) {
                d.output = Some(OutputKind::Followup);
            }
            d
        })
        .collect()
}

/// The stages of follow-up `f` as created when it was routed (none before that, or when it had no new work).
fn follow_up_stage_defs(f: &FollowUp, wf: &WorkflowDef) -> Vec<StageDef> {
    let mut defs = match f.route.as_ref().and_then(|rt| rt.size) {
        Some(FollowUpSize::Full) => full_follow_up_defs(f.n, wf),
        _ => follow_up_defs(f.n, f.large, f.builder.as_deref()),
    };
    defs.retain(|d| f.stage_ids.contains(&d.id));
    defs
}

fn full_plan(wf: &WorkflowDef, follow_ups: &[FollowUp]) -> Vec<StageDef> {
    let mut plan = wf.stages.clone();
    for f in follow_ups {
        plan.extend(follow_up_stage_defs(f, wf));
    }
    plan
}

pub(crate) fn follow_up_allowed(status: RunStatus, active: bool, workflow: &str) -> Result<()> {
    if active || !matches!(status, RunStatus::Completed | RunStatus::Failed | RunStatus::Cancelled) {
        return Err(coded("CONFLICT", "a follow-up can only be sent once the run has completed, failed or been cancelled"));
    }
    if workflow.is_empty() {
        return Err(coded("CONFLICT", "this run never got a workflow — resume it instead"));
    }
    Ok(())
}

pub(crate) fn next_criterion_ids(existing: &[Criterion], count: usize) -> Vec<String> {
    let max = existing.iter().filter_map(|c| c.id.trim().to_uppercase().strip_prefix("AC-")?.parse::<usize>().ok()).max();
    let start = max.unwrap_or(existing.len()) + 1;
    (start..start + count).map(|i| format!("AC-{i}")).collect()
}

fn follow_up_marker(n: u32) -> String {
    format!("follow-up-{n}")
}

/// Append the PM's new criteria after the existing ones. Returns problems; changes nothing if any.
pub(crate) fn append_criteria(r: &mut Run, n: u32, out: &Option<Value>, max_new: usize) -> Vec<String> {
    let texts: Vec<(String, Option<String>)> = out
        .as_ref()
        .and_then(|o| o.get("acceptanceCriteria"))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|c| Some((c.get("text")?.as_str()?.trim().to_string(), check_of(c))).filter(|(t, _)| !t.is_empty())).collect())
        .unwrap_or_default();
    if texts.is_empty() {
        return vec!["no new acceptance criteria returned".into()];
    }
    if texts.len() > max_new {
        return vec![format!("{} new criteria is too many for a follow-up: keep only must-haves, at most {max_new}", texts.len())];
    }
    // Validate superseded ids before changing anything, so a rejected output leaves the run untouched.
    let superseded: Vec<(String, String)> = out
        .as_ref()
        .and_then(|o| o.get("superseded"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|s| Some((s.get("id")?.as_str()?.trim().to_uppercase(), s.get("reason").and_then(Value::as_str).unwrap_or("").trim().to_string())))
                .collect()
        })
        .unwrap_or_default();
    let unknown: Vec<&str> = superseded.iter().filter(|(id, _)| !r.criteria.iter().any(|c| &c.id == id)).map(|(id, _)| id.as_str()).collect();
    if !unknown.is_empty() {
        return vec![format!("`superseded` lists criteria that don't exist: {}", unknown.join(", "))];
    }
    let ids = next_criterion_ids(&r.criteria, texts.len());
    let new_ids = ids.join(", ");
    r.criteria.extend(ids.into_iter().zip(texts).map(|(id, (text, check))| Criterion { check, ..Criterion::new(id, text, vec![follow_up_marker(n)]) }));
    for (id, reason) in &superseded {
        // Never override a decision the user made; only verifier-owned criteria can be superseded.
        if let Some(c) = r.criteria.iter_mut().find(|c| &c.id == id && c.reviewed.is_none()) {
            c.status = CriterionStatus::Waived;
            c.reviewed = Some("superseded".into());
            c.review_note = Some(format!("Superseded by follow-up {n} ({new_ids}){}", if reason.is_empty() { String::new() } else { format!(": {reason}") }));
        }
    }
    let large = out.as_ref().and_then(|o| o.get("large")).and_then(Value::as_bool).unwrap_or(false);
    if let Some(f) = r.follow_ups.iter_mut().find(|f| f.n == n) {
        f.large = Some(large);
    }
    vec![]
}

/// After the spec stage: plan is only needed for large follow-ups; build becomes agent or fanout.
fn shape_follow_up(r: &mut Run, n: u32) {
    if follow_up_size(r, n) == Some(FollowUpSize::Full) {
        return;
    }
    let f = r.follow_ups.iter().find(|f| f.n == n);
    let (large, builder) = (f.and_then(|f| f.large), f.and_then(|f| f.builder.clone()));
    let defs = follow_up_defs(n, large, builder.as_deref());
    for st in r.stages.iter_mut() {
        if st.id == defs[1].id {
            if large != Some(true) {
                st.status = StageStatus::Skipped;
            } else if st.status == StageStatus::Skipped {
                st.status = StageStatus::Pending;
            }
        } else if st.id == defs[2].id {
            st.kind = defs[2].kind;
            st.agent = defs[2].agent.clone();
        }
    }
}

/// Criteria added by follow-up `n` (still unplanned, or planned into `fN-` tasks).
fn new_criteria(r: &Run, n: u32) -> Vec<String> {
    let prefix = format!("f{n}-");
    r.criteria.iter().filter(|c| c.covered_by.contains(&follow_up_marker(n)) || c.covered_by.iter().any(|t| t.starts_with(&prefix))).map(|c| c.id.clone()).collect()
}

fn follow_up_text(r: &Run, n: u32) -> String {
    let msg = r.follow_ups.iter().find(|f| f.n == n).map(|f| f.message.as_str()).unwrap_or_default();
    format!("# Follow-up {n} (from the user)\n{msg}")
}

fn follow_up_spec_prompt(r: &Run, n: u32) -> String {
    let earlier: Vec<String> = r.follow_ups.iter().filter(|f| f.n < n).map(|f| format!("- Follow-up {}: {}", f.n, f.message)).collect();
    let criteria: Vec<String> = r
        .criteria
        .iter()
        .map(|c| format!("- {} [{}]: {}{}", c.id, serde_json::to_value(c.status).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default(), c.text, c.evidence.as_ref().map(|e| format!("\n  evidence: {}", clip(e, 400))).unwrap_or_default()))
        .collect();
    let mut errors: Vec<String> = r.stages.iter().filter(|s| follow_up_of(&s.id).is_none()).filter_map(|s| s.error.as_ref().map(|e| format!("- stage \"{}\": {}", s.id, clip(e, 600)))).collect();
    if let Some(e) = &r.error {
        errors.push(format!("- run: {}", clip(e, 600)));
    }
    let mut parts = vec![];
    if !earlier.is_empty() {
        parts.push(format!("# Earlier follow-ups\n{}", earlier.join("\n")));
    }
    parts.push(format!("# Existing acceptance criteria (status and evidence from the last verification)\n{}", if criteria.is_empty() { "(none)".into() } else { criteria.join("\n") }));
    if !errors.is_empty() {
        parts.push(format!("# The run previously failed — treat follow-up {n} as the user's hint on how to continue\n{}", errors.join("\n")));
    }
    parts.push(format!("Write NEW acceptance criteria only for what follow-up {n} asks for — at most 5, must-haves only (they are numbered by the orchestrator; never repeat or rewrite existing ones). \
         If follow-up {n} changes or removes something an existing criterion requires, list that criterion in `superseded` with the reason — \
         otherwise it would still be verified and contradict the new criteria. Only list criteria that truly conflict; everything else stays and is re-checked. \
         Set `large` to true only if the change needs several independent parallel tasks; otherwise false. Return structured output."));
    parts.join("\n\n")
}

fn bullets(items: &[String]) -> String {
    items.iter().map(|i| format!("- {i}")).collect::<Vec<_>>().join("\n")
}

fn implementer_list(agents: &[&AgentDef]) -> String {
    format!("# Agents you can assign tasks to\n{}", agents.iter().map(|a| format!("- {}: {}", a.name, a.description)).collect::<Vec<_>>().join("\n"))
}

fn list_artifacts(r: &Run) -> String {
    let mut files: Vec<String> = fs::read_dir(&r.artifacts_dir)
        .map(|d| d.flatten().map(|e| e.path().display().to_string()).collect())
        .unwrap_or_default();
    files.sort();
    if files.is_empty() { "(none yet)".into() } else { bullets(&files) }
}

/// Required files that aren't in the artifacts dir, or (with `since`) weren't written since then.
fn missing_artifacts(r: &Run, def: &StageDef, since: Option<std::time::SystemTime>) -> Vec<String> {
    def.produces
        .iter()
        .flatten()
        .filter_map(|f| {
            let path = Path::new(&r.artifacts_dir).join(f);
            let modified = fs::metadata(&path).and_then(|m| m.modified()).ok();
            match (modified, since) {
                (None, _) => Some(format!("required artifact \"{f}\" was not written to {}", r.artifacts_dir)),
                (Some(m), Some(t)) if m < t => Some(format!("required artifact \"{f}\" in {} is the earlier version: write it again for this follow-up", r.artifacts_dir)),
                _ => None,
            }
        })
        .collect()
}

fn apply_criteria(r: &mut Run, out: &Option<Value>, max: usize) -> Vec<String> {
    let list = out.as_ref().and_then(|o| o.get("acceptanceCriteria")).and_then(Value::as_array).cloned().unwrap_or_default();
    if list.is_empty() {
        return vec!["no acceptance criteria returned".into()];
    }
    if list.len() > max {
        return vec![format!("{} acceptance criteria is too many: merge related ones and keep only must-haves, at most {max}", list.len())];
    }
    let mut seen = HashSet::new();
    let mut problems = vec![];
    r.criteria = list
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let raw = c.get("id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(String::from).unwrap_or_else(|| format!("AC-{}", i + 1));
            let mut id = raw.to_uppercase();
            if !seen.insert(id.clone()) {
                problems.push(format!("duplicate criterion id {id}"));
                id = format!("{id}-{}", i + 1);
                seen.insert(id.clone());
            }
            Criterion { check: check_of(c), ..Criterion::new(id, c.get("text").and_then(Value::as_str).unwrap_or_default().to_string(), vec![]) }
        })
        .collect();
    problems
}

/// The `check` label of a criterion in an agent's output, if it is a known one.
fn check_of(c: &Value) -> Option<String> {
    c.get("check").and_then(Value::as_str).map(str::to_lowercase).filter(|k| ["code", "service", "ui"].contains(&k.as_str()))
}

fn task_slug(s: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in s.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() || c == '-' {
            out.push(c);
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

/// Look up an agent for a stage.
fn resolve_agent(agents: &IndexMap<String, AgentDef>, name: &str) -> Result<AgentDef> {
    agents.get(name).cloned().ok_or_else(|| anyhow!("agent \"{name}\" is not enabled for this project"))
}

enum Pick<'a> {
    /// Workflows triage may choose from (exactly one for an explicit request).
    Candidates(Vec<&'a WorkflowDef>),
    /// Nothing runnable is enabled: run the synthesized generalist. `reason` says why.
    Generalist { reason: String },
}

/// Choose the workflows a run may use. `workflows` are the enabled ones plus the synthetic generalist;
/// `project_agents` are the enabled agents without the generalist extra.
fn pick_candidates<'a>(workflows: &'a IndexMap<String, WorkflowDef>, project_agents: &IndexMap<String, AgentDef>, requested: &str) -> std::result::Result<Pick<'a>, String> {
    let synthetic = |w: &WorkflowDef| (w.name == GENERALIST || w.name == SKILL_SETUP) && w.path.is_empty();
    if requested != "auto" {
        let wf = workflows.get(requested).ok_or_else(|| format!("workflow \"{requested}\" no longer exists"))?;
        if is_partial(wf) {
            return Err(format!("workflow \"{requested}\" is a partial building block: include it in a workflow and run that"));
        }
        if !synthetic(wf)
            && let Some(a) = workflow_missing_agent(wf, project_agents)
        {
            return Err(format!("workflow \"{requested}\" needs agent \"{a}\", which is not enabled for this project"));
        }
        return Ok(Pick::Candidates(vec![wf]));
    }
    let real: Vec<&WorkflowDef> = workflows.values().filter(|w| !synthetic(w) && !is_partial(w)).collect();
    let candidates: Vec<&WorkflowDef> = real.iter().copied().filter(|w| workflow_missing_agent(w, project_agents).is_none()).collect();
    if !candidates.is_empty() {
        return Ok(Pick::Candidates(candidates));
    }
    let reason = if real.is_empty() && project_agents.is_empty() {
        "no agents or workflows enabled".to_string()
    } else if real.is_empty() {
        "no workflows enabled".to_string()
    } else {
        real.iter().filter_map(|w| workflow_missing_agent(w, project_agents).map(|a| format!("{} needs {a}", w.name))).collect::<Vec<_>>().join(", ")
    };
    Ok(Pick::Generalist { reason })
}

fn apply_tasks(r: &mut Run, agents: &IndexMap<String, AgentDef>, out: &Option<Value>, scope: Option<u32>) -> Vec<String> {
    let prefix = scope.map(|n| format!("f{n}-")).unwrap_or_default();
    let raw = out.as_ref().and_then(|o| o.get("tasks")).and_then(Value::as_array).cloned().unwrap_or_default();
    if raw.is_empty() {
        return vec!["no tasks returned".into()];
    }
    let str_list = |v: Option<&Value>| -> Vec<String> { v.and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default() };
    let mut problems = vec![];
    let mut ids = HashSet::new();
    let tasks: Vec<Task> = raw
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let mut id = task_slug(t.get("id").and_then(Value::as_str).unwrap_or_default());
            if id.is_empty() {
                id = format!("task-{}", i + 1);
            }
            id = format!("{prefix}{id}");
            if !ids.insert(id.clone()) {
                problems.push(format!("duplicate task id \"{id}\""));
            }
            let agent = t.get("agent").and_then(Value::as_str).unwrap_or_default().to_string();
            if !agents.contains_key(&agent) {
                problems.push(format!("task \"{id}\" uses unknown agent \"{agent}\""));
            }
            Task {
                title: t.get("title").and_then(Value::as_str).map(String::from).unwrap_or_else(|| id.clone()),
                description: t.get("description").and_then(Value::as_str).unwrap_or_default().to_string(),
                agent: if agent.is_empty() { "engineer".into() } else { agent },
                depends_on: str_list(t.get("dependsOn")).iter().map(|d| d.to_lowercase()).map(|d| if d.starts_with(&prefix) { d } else { format!("{prefix}{d}") }).collect(),
                covers: str_list(t.get("covers")).iter().map(|c| c.to_uppercase()).collect(),
                status: TaskStatus::Pending,
                branch: None,
                attempts: 0,
                error: None,
                summary: None,
                follow_up: scope,
                id,
            }
        })
        .collect();
    for t in &tasks {
        for d in &t.depends_on {
            if !ids.contains(d) {
                problems.push(format!("task \"{}\" depends on unknown task \"{d}\"", t.id));
            }
        }
        for c in &t.covers {
            if !r.criteria.iter().any(|x| &x.id == c) {
                problems.push(format!("task \"{}\" covers unknown criterion \"{c}\"", t.id));
            }
        }
    }
    // Cycle check (DFS): 1 = visiting, 2 = done.
    fn visit(id: &str, tasks: &[Task], state: &mut HashMap<String, u8>) -> bool {
        match state.get(id) {
            Some(1) => return true,
            Some(2) => return false,
            _ => {}
        }
        state.insert(id.to_string(), 1);
        let deps = tasks.iter().find(|t| t.id == id).map(|t| t.depends_on.clone()).unwrap_or_default();
        let cyclic = deps.iter().any(|d| visit(d, tasks, state));
        state.insert(id.to_string(), 2);
        cyclic
    }
    let mut state = HashMap::new();
    if tasks.iter().any(|t| visit(&t.id, &tasks, &mut state)) {
        problems.push("task dependencies contain a cycle".into());
    }
    let required: Vec<String> = match scope {
        Some(n) => new_criteria(r, n),
        None => r.criteria.iter().map(|c| c.id.clone()).collect(),
    };
    let uncovered: Vec<String> = required.iter().filter(|id| !tasks.iter().any(|t| t.covers.contains(id))).cloned().collect();
    if !uncovered.is_empty() {
        problems.push(format!("acceptance criteria not covered by any task: {}", uncovered.join(", ")));
    }
    if problems.is_empty() {
        for c in r.criteria.iter_mut().filter(|c| scope.is_none() || required.contains(&c.id)) {
            c.covered_by = tasks.iter().filter(|t| t.covers.contains(&c.id)).map(|t| t.id.clone()).collect();
        }
        if scope.is_some() {
            r.tasks.retain(|t| t.follow_up != scope);
            r.tasks.extend(tasks);
        } else {
            r.tasks = tasks;
        }
    }
    problems
}

/// Ids of the criteria the tester must check this round: round 1 takes every criterion the user
/// hasn't decided; later rounds only those not passing (fail, needs review, stray pending).
fn select_for_round(criteria: &[Criterion], round: u32) -> Vec<String> {
    criteria
        .iter()
        .filter(|c| c.reviewed.is_none() && (round <= 1 || c.status != CriterionStatus::Pass))
        .map(|c| c.id.clone())
        .collect()
}

/// With `partial`, criteria that are not Pending (not selected this round) and have no verdict keep their status.
fn failing_and_review(r: &Run) -> (Vec<Criterion>, usize) {
    let failing: Vec<Criterion> = r.criteria.iter().filter(|c| c.status == CriterionStatus::Fail).cloned().collect();
    let review = r.criteria.iter().filter(|c| c.status == CriterionStatus::NeedsReview).count();
    (failing, review)
}

fn apply_verdict(r: &mut Run, out: &Option<Value>, partial: bool) {
    let verdicts = out.as_ref().and_then(|o| o.get("criteria")).and_then(Value::as_array).cloned().unwrap_or_default();
    for c in r.criteria.iter_mut().filter(|c| c.reviewed.is_none()) {
        let v = verdicts.iter().find(|v| v.get("id").and_then(Value::as_str).is_some_and(|id| id.to_uppercase() == c.id));
        match v {
            None if partial && c.status != CriterionStatus::Pending => {}
            None => {
                c.status = CriterionStatus::Fail;
                c.evidence = Some("no verdict returned by the verifier for this criterion".into());
            }
            Some(v) => {
                c.status = match v.get("status").and_then(Value::as_str) {
                    Some("pass") => CriterionStatus::Pass,
                    Some("needs_review") => CriterionStatus::NeedsReview,
                    _ => CriterionStatus::Fail,
                };
                c.evidence = v.get("evidence").and_then(Value::as_str).map(String::from);
                c.review_reason = (c.status == CriterionStatus::NeedsReview).then(|| v.get("reason").and_then(Value::as_str).map(String::from)).flatten();
            }
        }
    }
}


/// Resolve every open criterion without the user: wrong criteria are dropped, everything else is marked
/// "not verified" (status waived, reviewed = "auto") with the tester's evidence. Returns the ids.
fn auto_resolve(r: &mut Run) -> Vec<String> {
    let mut ids = vec![];
    for c in r.criteria.iter_mut().filter(|c| !c.resolved()) {
        let why = match (c.status, c.review_reason.as_deref()) {
            (CriterionStatus::NeedsReview, Some("criterion_wrong")) => "dropped: the tester found this criterion wrong",
            (CriterionStatus::Fail, _) => "still failing after the fix rounds",
            _ => "couldn't be verified automatically",
        };
        c.review_note = Some(format!("Not verified ({why}){}", c.evidence.as_ref().map(|e| format!(": {}", clip(e, 300))).unwrap_or_default()));
        c.status = CriterionStatus::Waived;
        c.reviewed = Some("auto".into());
        ids.push(c.id.clone());
    }
    ids
}

/// Apply only the verdicts given (no "missing verdict" failures); returns the ids that got one.
fn apply_verdicts_for(r: &mut Run, verdicts: &[Value]) -> Vec<String> {
    let given: Vec<String> = verdicts.iter().filter_map(|v| v.get("id").and_then(Value::as_str)).map(str::to_uppercase).collect();
    let mut only = r.clone();
    only.criteria.retain(|c| given.contains(&c.id));
    apply_verdict(&mut only, &Some(serde_json::json!({ "criteria": verdicts })), false);
    for c in only.criteria {
        if let Some(slot) = r.criteria.iter_mut().find(|x| x.id == c.id) {
            *slot = c;
        }
    }
    r.criteria.iter().filter(|c| given.contains(&c.id) && c.reviewed.is_none()).map(|c| c.id.clone()).collect()
}

/// The agent process was terminated by a signal (SIGTERM/SIGKILL), not by its own failure.
fn killed_by_signal(res: &AgentResult) -> bool {
    res.error.as_deref().is_some_and(|e| e.starts_with("claude exited with code 143") || e.starts_with("claude exited with code 137"))
}

/// One Rust build cache per project, shared by every agent's worktree, so builds aren't repeated per run.
fn shared_cargo_target(project_id: &str) -> PathBuf {
    crate::paths::orch_home().join("cache").join(project_id).join("cargo-target")
}

/// Max bytes of a task's progress note injected into a retried/resumed prompt.
pub(crate) const TASK_NOTE_MAX: usize = 4 * 1024;

/// Per-task progress note: `<artifacts_dir>/handoff/<task_id>.md`. Overwrite-only; resume never deletes it.
pub(crate) fn task_note_path(artifacts_dir: &str, task_id: &str) -> PathBuf {
    Path::new(artifacts_dir).join("handoff").join(format!("{task_id}.md"))
}

pub(crate) fn progress_note_instruction(path: &Path) -> String {
    format!(
        "## Progress note\nKeep a progress note at {}. Always overwrite it (never append) after each meaningful step, \
         and keep it under 4 KB. Use the sections: Done so far · Files touched · What remains · Blockers.\n\
         If this note already exists, a previous attempt wrote it — continue from it.",
        path.display()
    )
}

pub(crate) fn previous_attempt_section(note: Option<&str>) -> Option<String> {
    let note = note?.trim();
    if note.is_empty() {
        return None;
    }
    let body = if note.len() > TASK_NOTE_MAX {
        let mut end = TASK_NOTE_MAX;
        while !note.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}\n… [note truncated]", &note[..end])
    } else {
        note.to_string()
    };
    Some(format!(
        "# Previous attempt\nA previous attempt at this task stopped before finishing. Its progress note is below. \
         Continue from it; do not redo finished work. The worktree may have been recreated since, so check that the \
         changes it lists actually exist before skipping them.\n\n{body}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn previous_attempt_section_skips_missing_or_blank() {
        assert!(previous_attempt_section(None).is_none());
        assert!(previous_attempt_section(Some("")).is_none());
        assert!(previous_attempt_section(Some("  \n")).is_none());
    }

    #[test]
    fn previous_attempt_section_includes_note() {
        let s = previous_attempt_section(Some("Done so far: x")).unwrap();
        assert!(s.starts_with("# Previous attempt\n"));
        assert!(s.contains("Done so far: x"));
    }

    #[test]
    fn previous_attempt_section_clips_long_note_at_char_boundary() {
        let s = previous_attempt_section(Some(&"é".repeat(5000))).unwrap();
        let body = s.split("\n\n").last().unwrap();
        let note = body.strip_suffix("\n… [note truncated]").expect("truncation marker");
        assert!(note.len() <= TASK_NOTE_MAX);
        let s = previous_attempt_section(Some(&"a".repeat(10 * 1024))).unwrap();
        assert!(s.contains("[note truncated]"));
    }

    #[test]
    fn task_note_path_and_instruction() {
        let p = task_note_path("/tmp/a", "t1");
        assert!(p.ends_with("handoff/t1.md"));
        let i = progress_note_instruction(&p);
        assert!(i.starts_with("## Progress note"));
        assert!(i.contains(&p.display().to_string()));
        assert!(i.contains("overwrite"));
    }

    #[test]
    fn note_file_survives_untouched_and_is_read_back() {
        let dir = std::env::temp_dir().join(format!("crew-note-{}", std::process::id()));
        let p = task_note_path(&dir.display().to_string(), "t1");
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, "remaining: tests").unwrap();
        let s = previous_attempt_section(fs::read_to_string(&p).ok().as_deref()).unwrap();
        assert!(s.contains("remaining: tests"));
        assert!(p.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    fn crit(id: &str, status: CriterionStatus) -> Criterion {
        Criterion { status, ..Criterion::new(id.into(), format!("text {id}"), vec![]) }
    }

    fn run_json() -> Value {
        json!({
            "id": "r1", "projectId": "p", "prompt": "do it", "requestedWorkflow": "feature", "workflow": "feature",
            "status": "completed", "createdAt": "t", "updatedAt": "t", "baseBranch": "main", "baseCommit": "abc",
            "branch": "orch/r1/main", "worktree": "/tmp/wt", "artifactsDir": "/tmp/a",
            "stages": [{ "id": "spec", "type": "agent", "status": "done" }],
            "tasks": [{ "id": "t1", "title": "T", "description": "d", "agent": "engineer", "status": "done" }],
            "criteria": [{ "id": "AC-1", "text": "x", "status": "pass" }]
        })
    }

    fn run() -> Run {
        serde_json::from_value(run_json()).unwrap()
    }

    #[test]
    fn old_run_json_roundtrips_without_new_keys() {
        let r = run();
        assert!(r.follow_ups.is_empty());
        let out = serde_json::to_value(&r).unwrap();
        assert!(out.get("followUps").is_none());
        assert!(out["tasks"][0].get("followUp").is_none());
        let cfg: ProjectConfig = serde_json::from_value(json!({ "budgetUsd": 1 })).unwrap();
        assert_eq!(cfg.chat_auto_start, None);
        let cfg: ProjectConfig = serde_json::from_value(json!({ "chatAutoStart": true })).unwrap();
        assert_eq!(cfg.chat_auto_start, Some(true));
    }

    #[test]
    fn old_run_json_with_cost_loads_and_is_not_written_back() {
        let mut v = serde_json::to_value(run()).unwrap();
        assert!(v.get("costUsd").is_none(), "a serialised run has no cost");
        v["costUsd"] = json!(1.23);
        let inv = json!({
            "id": "i1", "agent": "engineer", "model": "sonnet", "stageId": "build", "label": "build",
            "status": "done", "startedAt": "2026-01-01T00:00:00Z", "costUsd": 0.5
        });
        v["invocations"] = json!([inv]);
        let loaded: Run = serde_json::from_value(v).expect("old run with costUsd loads");
        assert_eq!(loaded.invocations.len(), 1);
        let out = serde_json::to_string(&loaded).unwrap();
        assert!(!out.contains("costUsd"), "{out}");
    }

    #[test]
    fn old_config_with_budget_loads_and_new_template_has_none() {
        let cfg: ProjectConfig = serde_yaml::from_str("budgetUsd: 20\nmaxParallelAgents: 2\n").unwrap();
        assert_eq!(cfg.max_parallel_agents, Some(2));
        assert!(!crate::projects::DEFAULT_CONFIG_YAML.contains("budgetUsd"));
        assert!(!crate::projects::DEFAULT_CONFIG_YAML.to_lowercase().contains("cost"));
    }

    #[test]
    fn follow_up_defs_small_and_large() {
        for large in [None, Some(false)] {
            let d = follow_up_defs(2, large, None);
            let ids: Vec<&str> = d.iter().map(|s| s.id.as_str()).collect();
            assert_eq!(ids, ["follow-up-2-spec", "follow-up-2-plan", "follow-up-2-build", "follow-up-2-verify"]);
            assert_eq!((d[0].agent.as_deref(), d[0].output, d[0].produces.is_none()), (Some("product-manager"), Some(OutputKind::Followup), true));
            assert_eq!((d[1].agent.as_deref(), d[1].output), (Some("architect"), Some(OutputKind::Tasks)));
            assert_eq!((d[2].kind, d[2].agent.as_deref()), (StageType::Agent, Some("engineer")));
            assert_eq!((d[3].kind, d[3].agent.as_deref(), d[3].fix_agent.as_deref(), d[3].max_iterations), (StageType::Verify, Some("tester"), Some("engineer"), Some(3)));
            assert!(d.iter().all(|s| s.approval.is_none()));
        }
        let d = follow_up_defs(1, Some(true), None);
        assert_eq!(d[2].kind, StageType::Fanout);
        assert_eq!(d[2].agent, None);
    }

    #[test]
    fn criterion_ids_continue_numbering() {
        let c: Vec<Criterion> = (1..=5).map(|i| crit(&format!("AC-{i}"), CriterionStatus::Pass)).collect();
        assert_eq!(next_criterion_ids(&c, 2), ["AC-6", "AC-7"]);
        let mixed = vec![crit("AC-2", CriterionStatus::Pass), crit("foo", CriterionStatus::Pass), crit("ac-10", CriterionStatus::Pass), crit("AC-3-4", CriterionStatus::Pass)];
        assert_eq!(next_criterion_ids(&mixed, 1), ["AC-11"]);
        let none = vec![crit("x", CriterionStatus::Pass), crit("y", CriterionStatus::Pass)];
        assert_eq!(next_criterion_ids(&none, 2), ["AC-3", "AC-4"]);
        assert_eq!(next_criterion_ids(&[], 1), ["AC-1"]);
    }

    #[test]
    fn append_criteria_keeps_existing_and_sets_large() {
        let mut r = run();
        r.criteria.push(crit("AC-2", CriterionStatus::Fail));
        r.follow_ups.push(FollowUp { n: 1, message: "m".into(), created_at: "t".into(), start_commit: "c".into(), large: None, stage_ids: vec![], route: None, requested_size: None, builder: None });
        let before: Vec<String> = r.criteria.iter().map(|c| c.id.clone()).collect();
        let out = Some(json!({ "acceptanceCriteria": [{ "text": "new a", "id": "AC-1" }, { "text": " new b " }, { "text": "  " }], "large": true }));
        assert!(append_criteria(&mut r, 1, &out, 5).is_empty());
        let ids: Vec<&str> = r.criteria.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["AC-1", "AC-2", "AC-3", "AC-4"]);
        assert_eq!(r.criteria[0].status, CriterionStatus::Pass);
        assert_eq!(r.criteria[1].status, CriterionStatus::Fail);
        assert_eq!(r.criteria[3].text, "new b");
        assert_eq!(r.follow_ups[0].large, Some(true));
        assert_eq!(before.len(), 2);
        let n = r.criteria.len();
        assert!(!append_criteria(&mut r, 1, &Some(json!({ "acceptanceCriteria": [] })), 5).is_empty());
        assert_eq!(r.criteria.len(), n);
    }

    #[test]
    fn follow_up_allowed_matrix() {
        use RunStatus::*;
        for st in [Queued, Running, AwaitingApproval, Completed, Failed, Cancelled, Interrupted] {
            let ok = matches!(st, Completed | Failed | Cancelled);
            assert_eq!(follow_up_allowed(st, false, "feature").is_ok(), ok, "{st:?}");
            assert!(follow_up_allowed(st, true, "feature").is_err(), "{st:?} active");
            assert!(follow_up_allowed(st, false, "").is_err(), "{st:?} no workflow");
        }
        let e = follow_up_allowed(Running, false, "feature").unwrap_err();
        assert_eq!(e.downcast_ref::<crate::error::Coded>().unwrap().code, "CONFLICT");
    }

    #[test]
    fn sync_stages_keeps_follow_up_stages() {
        let mut r = run();
        r.stages = vec![new_stage(&follow_up_defs(1, None, None)[0], StageStatus::Done), new_stage(&follow_up_defs(1, None, None)[3], StageStatus::Pending)];
        let wf = WorkflowDef {
            name: "feature".into(),
            description: String::new(),
            stages: vec![follow_up_defs(9, None, None).remove(2)],
            source: Layer::Builtin,
            path: String::new(),
            overrides: vec![],
            raw: String::new(),
        };
        let mut wf = wf;
        wf.stages[0].id = "build".into();
        sync_stages(&mut r, &wf);
        let ids: Vec<&str> = r.stages.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["build", "follow-up-1-spec", "follow-up-1-verify"]);
        assert_eq!(r.stages[1].status, StageStatus::Done);
    }

    /// A design-first run stopped in "brainstorm", then follow-up 1 sent (not routed yet, so no stages of its own).
    fn stopped_design_run() -> (Run, WorkflowDef) {
        let mut r = run();
        r.criteria.clear();
        r.tasks.clear();
        r.status = RunStatus::Cancelled;
        let mk = |id: &str, kind: StageType, output: Option<OutputKind>, optional: bool| {
            let mut d = follow_up_defs(1, None, None).remove(2);
            d.id = id.into();
            d.kind = kind;
            d.output = output;
            d.optional = optional.then_some(true);
            d
        };
        let stages = vec![
            mk("brainstorm", StageType::Agent, None, false),
            mk("spec", StageType::Agent, Some(OutputKind::Criteria), false),
            mk("plan", StageType::Agent, Some(OutputKind::Tasks), false),
            mk("build", StageType::Fanout, None, false),
            mk("review", StageType::Agent, None, true),
            mk("verify", StageType::Verify, None, false),
        ];
        let wf = WorkflowDef { name: "design-first".into(), description: String::new(), stages, source: Layer::Project, path: String::new(), overrides: vec![], raw: String::new() };
        r.stages = wf.stages.iter().map(|d| new_stage(d, StageStatus::Pending)).collect();
        stage_mut(&mut r, "brainstorm").status = StageStatus::Failed;
        stage_mut(&mut r, "brainstorm").error = Some("cancelled by user".into());
        r.follow_ups.push(FollowUp { n: 1, message: "write access is on, continue".into(), created_at: "t".into(), start_commit: "c".into(), large: None, stage_ids: vec![], route: None, requested_size: None, builder: None });
        (r, wf)
    }

    /// The same run, finished, with tasks built mostly by frontend-engineer and review skipped by triage.
    fn finished_design_run() -> (Run, WorkflowDef) {
        let (mut r, wf) = stopped_design_run();
        r.status = RunStatus::Completed;
        for st in r.stages.iter_mut() {
            st.status = if st.id == "review" { StageStatus::Skipped } else { StageStatus::Done };
        }
        r.triage = Some(Triage { workflow: wf.name.clone(), skip_stages: vec!["review".into()], reasoning: String::new() });
        let task = |id: &str, agent: &str| -> Task { serde_json::from_value(json!({ "id": id, "title": id, "description": "", "agent": agent, "status": "done" })).unwrap() };
        r.tasks = vec![task("a", "frontend-engineer"), task("b", "frontend-engineer"), task("c", "backend-engineer")];
        (r, wf)
    }

    fn status_of(r: &Run, id: &str) -> StageStatus {
        r.stages.iter().find(|s| s.id == id).unwrap().status
    }

    fn ids_of(r: &Run, prefix: &str) -> Vec<String> {
        r.stages.iter().filter(|s| s.id.starts_with(prefix)).map(|s| s.id.clone()).collect()
    }

    #[test]
    fn unfinished_stages_exclude_the_follow_ups_own() {
        let (r, _) = stopped_design_run();
        assert_eq!(unfinished_stages(&r, 1), ["brainstorm", "spec", "plan", "build", "review", "verify"]);
    }

    #[test]
    fn reset_for_resume_can_keep_errors_for_the_router() {
        let (mut r, _) = stopped_design_run();
        reset_for_resume(&mut r, false);
        assert_eq!(status_of(&r, "brainstorm"), StageStatus::Pending);
        assert_eq!(r.stages[0].error.as_deref(), Some("cancelled by user"));
        reset_for_resume(&mut r, true);
        assert_eq!(r.stages[0].error.as_deref(), Some("cancelled by user"), "already pending: kept until the stage starts");
        stage_mut(&mut r, "brainstorm").status = StageStatus::Failed;
        stage_mut(&mut r, "brainstorm").error = Some("x".into());
        reset_for_resume(&mut r, true);
        assert_eq!(r.stages[0].error, None);
    }

    #[test]
    fn route_resume_only_adds_no_stages() {
        let (mut r, wf) = stopped_design_run();
        apply_route(&mut r, &wf, 1, vec![], None, "just continue".into());
        assert_eq!(status_of(&r, "brainstorm"), StageStatus::Failed, "routing leaves the resumed stage as it was");
        assert!(ids_of(&r, "follow-up-1-").is_empty());
        let f = &r.follow_ups[0];
        assert!(f.stage_ids.is_empty());
        let route = f.route.clone().unwrap();
        assert_eq!(route.resumed, ["brainstorm", "spec", "plan", "build", "review", "verify"]);
        assert!(route.skipped.is_empty() && !route.new_work && route.size.is_none());
        assert_eq!(full_plan(&wf, &r.follow_ups).len(), wf.stages.len());
    }

    #[test]
    fn route_skip_then_small_follow_up() {
        let (mut r, wf) = stopped_design_run();
        apply_route(&mut r, &wf, 1, vec!["brainstorm".into()], Some(FollowUpSize::Small), "skip it, then add X".into());
        assert_eq!(status_of(&r, "brainstorm"), StageStatus::Skipped);
        assert_eq!(r.stages[0].summary.as_deref(), Some("Skipped at your request (follow-up 1)."));
        assert_eq!(status_of(&r, "spec"), StageStatus::Pending);
        assert_eq!(ids_of(&r, "follow-up-1-"), ["follow-up-1-spec", "follow-up-1-plan", "follow-up-1-build", "follow-up-1-verify"]);
        let route = r.follow_ups[0].route.clone().unwrap();
        assert_eq!(route.skipped, ["brainstorm"]);
        assert!(!route.resumed.contains(&"brainstorm".to_string()) && route.new_work);
        assert_eq!(route.size, Some(FollowUpSize::Small));
        let plan: Vec<String> = full_plan(&wf, &r.follow_ups).into_iter().map(|d| d.id).collect();
        assert_eq!(plan[wf.stages.len()..], ["follow-up-1-spec", "follow-up-1-plan", "follow-up-1-build", "follow-up-1-verify"]);
    }

    #[test]
    fn full_follow_up_reruns_the_workflow_with_appended_criteria() {
        let (mut r, wf) = finished_design_run();
        apply_route(&mut r, &wf, 1, vec![], Some(FollowUpSize::Full), "a new visual direction needs design".into());
        assert_eq!(
            ids_of(&r, "follow-up-1-"),
            ["follow-up-1-brainstorm", "follow-up-1-spec", "follow-up-1-plan", "follow-up-1-build", "follow-up-1-review", "follow-up-1-verify"]
        );
        assert_eq!(status_of(&r, "follow-up-1-review"), StageStatus::Skipped, "optional stages triage skipped stay skipped");
        assert_eq!(status_of(&r, "follow-up-1-brainstorm"), StageStatus::Pending);
        let plan = full_plan(&wf, &r.follow_ups);
        let spec = plan.iter().find(|d| d.id == "follow-up-1-spec").unwrap();
        assert_eq!(spec.output, Some(OutputKind::Followup), "appends criteria instead of replacing the run's");
        assert_eq!(plan.iter().find(|d| d.id == "follow-up-1-plan").unwrap().output, Some(OutputKind::Tasks));
        assert_eq!(plan.iter().find(|d| d.id == "follow-up-1-build").unwrap().kind, StageType::Fanout);
        assert_eq!(follow_up_size(&r, 1), Some(FollowUpSize::Full));
        // The small-follow-up reshaping never touches a full follow-up's stages.
        r.follow_ups[0].large = Some(false);
        shape_follow_up(&mut r, 1);
        assert_eq!(status_of(&r, "follow-up-1-plan"), StageStatus::Pending);
        assert_eq!(r.stages.iter().find(|s| s.id == "follow-up-1-build").unwrap().kind, StageType::Fanout);
    }

    #[test]
    fn small_follow_up_builds_with_the_runs_main_builder() {
        let (mut r, wf) = finished_design_run();
        assert_eq!(main_builder(&r).as_deref(), Some("frontend-engineer"));
        apply_route(&mut r, &wf, 1, vec![], Some(FollowUpSize::Small), String::new());
        assert_eq!(r.follow_ups[0].builder.as_deref(), Some("frontend-engineer"));
        let plan = full_plan(&wf, &r.follow_ups);
        let build = plan.iter().find(|d| d.id == "follow-up-1-build").unwrap();
        let verify = plan.iter().find(|d| d.id == "follow-up-1-verify").unwrap();
        assert_eq!((build.agent.as_deref(), verify.fix_agent.as_deref()), (Some("frontend-engineer"), Some("frontend-engineer")));
        r.tasks.clear();
        assert_eq!(main_builder(&r), None);
        assert_eq!(follow_up_defs(2, None, None)[2].agent.as_deref(), Some("engineer"));
    }

    #[test]
    fn legacy_follow_ups_keep_their_stages_and_are_not_rerouted() {
        // Before routing existed: stages created up front, no route, no size.
        let (mut r, wf) = finished_design_run();
        let fu = follow_up_defs(1, None, None);
        r.stages.extend(fu.iter().map(|d| new_stage(d, StageStatus::Done)));
        r.follow_ups[0].stage_ids = fu.iter().map(|d| d.id.clone()).collect();
        let plan: Vec<String> = full_plan(&wf, &r.follow_ups).into_iter().map(|d| d.id).collect();
        assert_eq!(plan[wf.stages.len()..], ["follow-up-1-spec", "follow-up-1-plan", "follow-up-1-build", "follow-up-1-verify"]);
    }

    #[tokio::test]
    async fn worktrees_get_the_projects_installed_packages_linked_and_ignored() {
        let base = std::env::temp_dir().join(format!("crew-deps-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (project, wt) = (base.join("project"), base.join("wt"));
        for d in [&project, &wt] {
            fs::create_dir_all(d.join("web")).unwrap();
            fs::write(d.join("package.json"), "{}").unwrap();
            fs::write(d.join("web/package.json"), "{}").unwrap();
        }
        fs::create_dir_all(project.join("node_modules/@types/node")).unwrap();
        fs::create_dir_all(project.join("web/node_modules/react")).unwrap();
        fs::create_dir_all(project.join("docs/node_modules")).unwrap(); // no package.json: not a package
        git::git(&project, &["init", "-q"], false).await.unwrap();
        assert_eq!(node_module_dirs(&project), [PathBuf::new(), PathBuf::from("web")]);

        link_dependencies(&project, &wt).await;
        assert!(wt.join("node_modules/@types/node").is_dir(), "linked to the project's install");
        assert!(wt.join("web/node_modules/react").is_dir());
        assert!(fs::symlink_metadata(wt.join("node_modules")).unwrap().file_type().is_symlink());
        let exclude = fs::read_to_string(project.join(".git/info/exclude")).unwrap();
        assert!(exclude.lines().any(|l| l == "node_modules"), "links stay out of commits");
        // An existing node_modules in the worktree is left alone.
        link_dependencies(&project, &wt).await;
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn final_suite_runs_only_when_nothing_verified() {
        // A workflow with a verify stage that ran: the testers already ran the suite.
        let (mut r, wf) = finished_design_run();
        assert!(!needs_final_suite(&r, &wf.stages));
        // Verify skipped, or no verify stage at all (e.g. the generalist's single build step).
        stage_mut(&mut r, "verify").status = StageStatus::Skipped;
        assert!(needs_final_suite(&r, &wf.stages));
        let generalist = crate::library::generalist_workflow();
        r.stages = generalist.stages.iter().map(|d| new_stage(d, StageStatus::Done)).collect();
        assert!(needs_final_suite(&r, &generalist.stages));
        // A small follow-up brings its own verify stage.
        r.follow_ups.push(FollowUp { n: 1, message: "m".into(), created_at: "t".into(), start_commit: "c".into(), large: None, stage_ids: vec![], route: None, requested_size: None, builder: None });
        apply_route(&mut r, &generalist, 1, vec![], Some(FollowUpSize::Small), String::new());
        assert!(!needs_final_suite(&r, &full_plan(&generalist, &r.follow_ups)));
    }

    #[test]
    fn missing_artifacts_requires_a_fresh_write_for_follow_ups() {
        let (mut r, wf) = finished_design_run();
        let dir = std::env::temp_dir().join(format!("crew-fresh-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        r.artifacts_dir = dir.display().to_string();
        let mut def = wf.stages[0].clone();
        def.produces = Some(vec!["brainstorm.md".into()]);
        assert_eq!(missing_artifacts(&r, &def, None).len(), 1);
        fs::write(dir.join("brainstorm.md"), "old").unwrap();
        assert!(missing_artifacts(&r, &def, None).is_empty());
        let later = std::time::SystemTime::now() + Duration::from_secs(60);
        let p = missing_artifacts(&r, &def, Some(later));
        assert!(p.len() == 1 && p[0].contains("earlier version"), "{p:?}");
        let earlier = std::time::SystemTime::now() - Duration::from_secs(60);
        assert!(missing_artifacts(&r, &def, Some(earlier)).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn skip_problems_guard_outputs_later_stages_need() {
        let (r, wf) = stopped_design_run();
        let plan = wf.stages.clone();
        assert!(skip_problems(&r, &plan, &["brainstorm".into()]).is_empty());
        let p = skip_problems(&r, &plan, &["spec".into()]);
        assert_eq!(p.len(), 1);
        assert!(p[0].starts_with("skipping \"spec\"") && p[0].contains("\"verify\""), "{}", p[0]);
        assert!(skip_problems(&r, &plan, &["spec".into(), "verify".into()]).is_empty());
        let p = skip_problems(&r, &plan, &["plan".into()]);
        assert!(p[0].contains("\"build\"") && p[0].contains("tasks"), "{}", p[0]);
        // Output that already exists can be skipped.
        let mut r2 = r.clone();
        r2.criteria.push(crit("AC-1", CriterionStatus::Pending));
        assert!(skip_problems(&r2, &plan, &["spec".into()]).is_empty());
    }

    #[test]
    fn resume_sections_carry_the_note_and_the_stopped_attempt() {
        let (mut r, wf) = stopped_design_run();
        let dir = std::env::temp_dir().join(format!("crew-resume-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(LEFTOVERS_DIR)).unwrap();
        fs::write(dir.join(LEFTOVERS_DIR).join("brainstorm-20260101000000.patch"), "diff").unwrap();
        r.artifacts_dir = dir.display().to_string();
        assert!(resume_sections(&r, "brainstorm").is_empty(), "no route, no invocation yet");
        r.invocations.push(serde_json::from_value(json!({
            "id": "brainstorm-1", "agent": "design-brainstormer", "model": "sonnet", "stageId": "brainstorm", "label": "brainstorm",
            "status": "cancelled", "startedAt": "t", "summary": "I could not write brainstorm.md"
        })).unwrap());
        apply_route(&mut r, &wf, 1, vec![], None, String::new());
        let s = resume_sections(&r, "brainstorm").join("\n\n");
        assert!(s.contains("# Note from the user") && s.contains("write access is on, continue"), "{s}");
        assert!(s.contains("stopped before it finished") && s.contains("> I could not write brainstorm.md"), "{s}");
        assert!(s.contains("brainstorm-20260101000000.patch"), "{s}");
        // A stage that wasn't resumed by the follow-up and never ran gets nothing.
        assert!(resume_sections(&r, "follow-up-1-build").is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn follow_up_route_serializes_and_old_runs_load() {
        let (mut r, wf) = stopped_design_run();
        r.follow_ups[0].requested_size = Some(FollowUpSize::Full);
        apply_route(&mut r, &wf, 1, vec!["brainstorm".into()], Some(FollowUpSize::Full), "why".into());
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["followUps"][0]["route"]["newWork"], json!(true));
        assert_eq!(v["followUps"][0]["route"]["size"], json!("full"));
        assert_eq!(v["followUps"][0]["requestedSize"], json!("full"));
        assert_eq!(v["followUps"][0]["route"]["skipped"], json!(["brainstorm"]));
        let mut old = v.clone();
        old["followUps"][0].as_object_mut().unwrap().remove("route");
        let loaded: Run = serde_json::from_value(old).unwrap();
        assert_eq!(loaded.follow_ups[0].route, None);
    }

    fn staged_wf(stages: &[(&str, bool)]) -> WorkflowDef {
        let mut wf = WorkflowDef { name: "w".into(), description: String::new(), stages: vec![], source: Layer::Builtin, path: String::new(), overrides: vec![], raw: String::new() };
        wf.stages = stages
            .iter()
            .map(|(id, optional)| {
                let mut d = follow_up_defs(1, None, None).remove(2);
                d.id = (*id).into();
                d.optional = Some(*optional);
                d
            })
            .collect();
        wf
    }

    #[test]
    fn resolve_requested_workflow_precedence() {
        let always = |_: &str| true;
        let never = |_: &str| false;
        let some = |s: &str| Some(s.to_string());
        assert_eq!(resolve_requested_workflow(some("quick"), some("feature"), "bugfix", always), "quick");
        assert_eq!(resolve_requested_workflow(some(""), some("feature"), "bugfix", always), "feature");
        assert_eq!(resolve_requested_workflow(None, some(""), "bugfix", always), "bugfix");
        assert_eq!(resolve_requested_workflow(None, None, "bugfix", always), "bugfix");
        assert_eq!(resolve_requested_workflow(None, None, "auto", always), "auto");
        // A settings workflow that doesn't exist or is hidden falls back to auto; explicit/project values are kept.
        assert_eq!(resolve_requested_workflow(None, None, "ghost", never), "auto");
        assert_eq!(resolve_requested_workflow(some("ghost"), None, "bugfix", never), "ghost");
        assert_eq!(resolve_requested_workflow(None, some("ghost"), "bugfix", never), "ghost");
    }

    #[test]
    fn merge_skip_unions_and_only_keeps_optional_stages() {
        let wf = staged_wf(&[("design", true), ("build", false), ("review", true)]);
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(merge_skip(&wf, s(&["review"]), &s(&["design", "review"])), ["review", "design"]);
        assert_eq!(merge_skip(&wf, vec![], &s(&["design"])), ["design"]);
        assert!(merge_skip(&wf, vec![], &[]).is_empty());
        assert_eq!(merge_skip(&wf, s(&["build", "nope"]), &s(&["build"])), Vec::<String>::new());
        let required = staged_wf(&[("design", false), ("review", false)]);
        assert!(merge_skip(&required, s(&["design"]), &s(&["review"])).is_empty());
    }

    #[test]
    fn sync_stages_skips_optional_stages_in_the_triage_skip_list_only() {
        let triage = |skip: &[&str]| Triage { workflow: "w".into(), skip_stages: skip.iter().map(|s| s.to_string()).collect(), reasoning: String::new() };
        let mut r = run();
        r.triage = Some(triage(&["design", "review"]));
        sync_stages(&mut r, &staged_wf(&[("design", true), ("build", false), ("review", true)]));
        let status: Vec<StageStatus> = r.stages.iter().map(|s| s.status).collect();
        assert_eq!(status, [StageStatus::Skipped, StageStatus::Pending, StageStatus::Skipped]);

        let mut r = run();
        r.triage = Some(triage(&["design"]));
        sync_stages(&mut r, &staged_wf(&[("design", false)]));
        assert_eq!(r.stages[0].status, StageStatus::Pending);
    }

    #[test]
    fn follow_up_plan_appends_scoped_tasks() {
        let mut r = run();
        r.follow_ups.push(FollowUp { n: 1, message: "m".into(), created_at: "t".into(), start_commit: "c".into(), large: None, stage_ids: vec![], route: None, requested_size: None, builder: None });
        assert!(append_criteria(&mut r, 1, &Some(json!({ "acceptanceCriteria": [{ "text": "n" }], "large": true })), 5).is_empty());
        assert_eq!(new_criteria(&r, 1), ["AC-2"]);
        let agents: IndexMap<String, AgentDef> = IndexMap::from([(
            "engineer".to_string(),
            AgentDef { name: "engineer".into(), description: String::new(), model: None, effort: None, tools: vec![], prompt: String::new(), source: Layer::Builtin, path: String::new(), overrides: vec![] },
        )]);
        let task = |id: &str, deps: Vec<&str>, covers: Vec<&str>| json!({ "id": id, "title": id, "description": "d", "agent": "engineer", "dependsOn": deps, "covers": covers });
        let uncovered = Some(json!({ "tasks": [task("a", vec![], vec!["AC-1"])] }));
        assert!(!apply_tasks(&mut r, &agents, &uncovered, Some(1)).is_empty());
        let out = Some(json!({ "tasks": [task("a", vec![], vec!["AC-2"]), task("b", vec!["a"], vec![])] }));
        assert!(apply_tasks(&mut r, &agents, &out, Some(1)).is_empty());
        let ids: Vec<(&str, Option<u32>)> = r.tasks.iter().map(|t| (t.id.as_str(), t.follow_up)).collect();
        assert_eq!(ids, [("t1", None), ("f1-a", Some(1)), ("f1-b", Some(1))]);
        assert_eq!(r.tasks[2].depends_on, ["f1-a"]);
        assert_eq!(r.criteria[1].covered_by, ["f1-a"]);
        assert!(r.criteria[0].covered_by.is_empty());
        assert_eq!(follow_up_of("follow-up-12-build"), Some(12));
        assert_eq!(follow_up_of("build"), None);
    }

    #[test]
    fn verdict_needs_review_and_user_decisions_stick() {
        let mut r = run();
        r.criteria = vec![
            crit("AC-1", CriterionStatus::Pending),
            crit("AC-2", CriterionStatus::Pending),
            Criterion { status: CriterionStatus::Waived, reviewed: Some("waived".into()), ..Criterion::new("AC-3".into(), "t".into(), vec![]) },
        ];
        let out = Some(json!({ "criteria": [
            { "id": "AC-1", "status": "pass", "evidence": "ok" },
            { "id": "AC-2", "status": "needs_review", "evidence": "check the UI" },
            { "id": "AC-3", "status": "fail", "evidence": "ignored: user waived it" }
        ]}));
        apply_verdict(&mut r, &out, true);
        assert_eq!(r.criteria[0].status, CriterionStatus::Pass);
        assert_eq!(r.criteria[1].status, CriterionStatus::NeedsReview);
        assert_eq!(r.criteria[2].status, CriterionStatus::Waived);
        assert!(r.criteria[0].resolved() && !r.criteria[1].resolved() && r.criteria[2].resolved());
    }

    fn mixed() -> Vec<Criterion> {
        vec![
            crit("AC-1", CriterionStatus::Pass),
            crit("AC-2", CriterionStatus::Fail),
            crit("AC-3", CriterionStatus::NeedsReview),
            crit("AC-4", CriterionStatus::Pending),
            Criterion { status: CriterionStatus::Pass, reviewed: Some("confirmed".into()), ..Criterion::new("AC-5".into(), "t".into(), vec![]) },
            Criterion { status: CriterionStatus::Waived, reviewed: Some("waived".into()), ..Criterion::new("AC-6".into(), "t".into(), vec![]) },
        ]
    }

    #[test]
    fn round_one_selects_all_undecided() {
        assert_eq!(select_for_round(&mixed(), 1), ["AC-1", "AC-2", "AC-3", "AC-4"]);
    }

    #[test]
    fn later_rounds_skip_passed_and_user_decided() {
        for round in [2, 3] {
            assert_eq!(select_for_round(&mixed(), round), ["AC-2", "AC-3", "AC-4"]);
        }
        let all_pass = vec![crit("AC-1", CriterionStatus::Pass)];
        assert!(select_for_round(&all_pass, 2).is_empty());
    }

    #[test]
    fn partial_verdict_keeps_unlisted_and_regression_reenters() {
        let mut r = run();
        r.criteria = mixed();
        let selected = select_for_round(&r.criteria, 2);
        for c in r.criteria.iter_mut().filter(|c| selected.contains(&c.id)) {
            c.status = CriterionStatus::Pending;
        }
        r.criteria[0].evidence = Some("old evidence".into());
        let out = Some(json!({ "criteria": [{ "id": "AC-2", "status": "pass", "evidence": "fixed" }] }));
        apply_verdict(&mut r, &out, true);
        assert_eq!((r.criteria[0].status, r.criteria[0].evidence.as_deref()), (CriterionStatus::Pass, Some("old evidence")));
        assert_eq!(r.criteria[1].status, CriterionStatus::Pass);
        // selected but unlisted -> fail
        assert_eq!(r.criteria[2].status, CriterionStatus::Fail);
        assert_eq!(r.criteria[3].status, CriterionStatus::Fail);
        // user-decided untouched
        assert_eq!((r.criteria[4].status, r.criteria[5].status), (CriterionStatus::Pass, CriterionStatus::Waived));

        // regression: an earlier-passed criterion marked fail is picked up next round
        let out = Some(json!({ "criteria": [{ "id": "AC-1", "status": "fail", "evidence": "suite broke" }] }));
        apply_verdict(&mut r, &out, true);
        assert_eq!((r.criteria[0].status, r.criteria[0].evidence.as_deref()), (CriterionStatus::Fail, Some("suite broke")));
        assert!(select_for_round(&r.criteria, 3).contains(&"AC-1".to_string()));
    }




    #[test]
    fn crashed_tester_keeps_other_testers_verdicts() {
        let mut r = run();
        r.criteria = vec![crit("AC-1", CriterionStatus::Pending), crit("AC-2", CriterionStatus::Pending), crit("AC-3", CriterionStatus::Pending)];
        let ids = apply_verdicts_for(&mut r, &[json!({ "id": "AC-1", "status": "pass", "evidence": "ok" }), json!({ "id": "AC-2", "status": "fail", "evidence": "x" })]);
        assert_eq!(ids, vec!["AC-1", "AC-2"]);
        assert_eq!(r.criteria[0].status, CriterionStatus::Pass);
        assert_eq!(r.criteria[1].status, CriterionStatus::Fail);
        assert_eq!(r.criteria[2].status, CriterionStatus::Pending, "no verdict from the crashed tester: untouched");
    }


    #[test]
    fn follow_up_supersedes_conflicting_criteria_but_not_user_decisions() {
        let mut r = run();
        r.follow_ups.push(FollowUp { n: 1, message: "remove aliases".into(), created_at: "t".into(), start_commit: "c".into(), large: None, stage_ids: vec![], route: None, requested_size: None, builder: None });
        r.criteria = vec![crit("AC-1", CriterionStatus::Pass), Criterion { reviewed: Some("confirmed".into()), ..crit("AC-2", CriterionStatus::Pass) }];
        let out = Some(json!({ "acceptanceCriteria": [{ "text": "no aliases" }], "large": false,
            "superseded": [{ "id": "ac-1", "reason": "aliases removed" }, { "id": "AC-2", "reason": "x" }] }));
        assert!(append_criteria(&mut r, 1, &out, 5).is_empty());
        assert_eq!((r.criteria[0].status, r.criteria[0].reviewed.as_deref()), (CriterionStatus::Waived, Some("superseded")));
        assert_eq!(r.criteria[1].reviewed.as_deref(), Some("confirmed"), "user decisions are never overridden");
        assert_eq!(r.criteria[2].id, "AC-3");
        let bad = Some(json!({ "acceptanceCriteria": [{ "text": "t" }], "large": false, "superseded": [{ "id": "AC-99", "reason": "" }] }));
        assert_eq!(append_criteria(&mut r, 1, &bad, 5).len(), 1, "unknown ids are rejected");
        assert_eq!(r.criteria.len(), 3, "a rejected output changes nothing");
    }


    #[test]
    fn auto_mode_resolves_open_criteria_and_caps_are_enforced() {
        let mut r = run();
        r.criteria = vec![
            crit("AC-1", CriterionStatus::Pass),
            Criterion { review_reason: Some("criterion_wrong".into()), ..crit("AC-2", CriterionStatus::NeedsReview) },
            crit("AC-3", CriterionStatus::Fail),
        ];
        assert_eq!(auto_resolve(&mut r), vec!["AC-2", "AC-3"]);
        assert!(r.criteria.iter().all(Criterion::resolved));
        assert!(r.criteria[1].review_note.as_deref().unwrap().contains("criterion wrong"));
        let eleven = Some(json!({ "acceptanceCriteria": (1..=11).map(|i| json!({ "id": format!("AC-{i}"), "text": "t" })).collect::<Vec<_>>() }));
        assert_eq!(apply_criteria(&mut r, &eleven, 10).len(), 1, "more than 10 criteria are rejected");
    }

    fn def(name: &str) -> AgentDef {
        AgentDef { name: name.into(), description: String::new(), model: None, effort: None, tools: vec![], prompt: String::new(), source: Layer::Builtin, path: String::new(), overrides: vec![] }
    }

    fn agents(names: &[&str]) -> IndexMap<String, AgentDef> {
        names.iter().map(|n| (n.to_string(), def(n))).collect()
    }

    fn workflow(name: &str, agent: &str, fix: Option<&str>) -> WorkflowDef {
        let fix = fix.map(|f| format!("    fixAgent: {f}\n")).unwrap_or_default();
        let raw = format!("name: {name}\nstages:\n  - id: build\n    type: agent\n    agent: {agent}\n{fix}");
        let w = crate::library::parse_workflow(&raw).unwrap();
        WorkflowDef { name: w.name, description: String::new(), stages: w.stages, source: Layer::Builtin, path: format!("{name}.yaml"), overrides: vec![], raw }
    }

    fn wfs(list: Vec<WorkflowDef>) -> IndexMap<String, WorkflowDef> {
        let mut m: IndexMap<String, WorkflowDef> = list.into_iter().map(|w| (w.name.clone(), w)).collect();
        m.insert(GENERALIST.into(), crate::library::generalist_workflow());
        m
    }

    #[test]
    fn resolve_agent_reports_missing_and_ok() {
        let a = agents(&["engineer"]);
        assert_eq!(resolve_agent(&a, "engineer").unwrap().name, "engineer");
        assert_eq!(resolve_agent(&a, "ghost").unwrap_err().to_string(), "agent \"ghost\" is not enabled for this project");
    }

    #[test]
    fn zero_agents_and_workflows_pick_the_generalist() {
        let w = wfs(vec![]);
        match pick_candidates(&w, &agents(&[]), "auto").unwrap() {
            Pick::Generalist { reason } => assert_eq!(reason, "no agents or workflows enabled"),
            Pick::Candidates(_) => panic!("expected generalist"),
        }
        let w = wfs(vec![]);
        match pick_candidates(&w, &agents(&["engineer"]), "auto").unwrap() {
            Pick::Generalist { reason } => assert_eq!(reason, "no workflows enabled"),
            Pick::Candidates(_) => panic!("expected generalist"),
        }
    }

    #[test]
    fn auto_skips_workflows_with_missing_agents() {
        let w = wfs(vec![workflow("feature", "tester", None), workflow("quick", "engineer", None), workflow("fix", "engineer", Some("reviewer"))]);
        let a = agents(&["engineer"]);
        match pick_candidates(&w, &a, "auto").unwrap() {
            Pick::Candidates(c) => assert_eq!(c.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["quick"]),
            Pick::Generalist { .. } => panic!("expected candidates"),
        }
        let w = wfs(vec![workflow("feature", "tester", None), workflow("fix", "engineer", Some("reviewer"))]);
        match pick_candidates(&w, &a, "auto").unwrap() {
            Pick::Generalist { reason } => assert_eq!(reason, "feature needs tester, fix needs reviewer"),
            Pick::Candidates(_) => panic!("expected generalist"),
        }
    }

    #[test]
    fn skill_setup_runs_only_when_asked_for() {
        let mut w = wfs(vec![workflow("quick", "engineer", None)]);
        add_code_workflows(&mut w);
        let a = agents(&["engineer", GENERALIST]);
        match pick_candidates(&w, &a, "auto").unwrap() {
            Pick::Candidates(c) => assert_eq!(c.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["quick"]),
            Pick::Generalist { .. } => panic!("expected candidates"),
        }
        match pick_candidates(&w, &a, SKILL_SETUP).unwrap() {
            Pick::Candidates(c) => {
                let st = &c[0].stages[0];
                assert_eq!((c[0].name.as_str(), st.agent.as_deref(), st.approval), (SKILL_SETUP, Some(GENERALIST), Some(true)));
                assert_eq!(st.produces.as_deref(), Some(&["setup.md".to_string()][..]));
            }
            Pick::Generalist { .. } => panic!("expected the setup workflow"),
        }
    }

    #[test]
    fn partial_blocks_are_never_picked_for_a_run() {
        let mut block = workflow("design-phase", "engineer", None);
        block.raw = format!("partial: true\n{}", block.raw);
        let w = wfs(vec![block, workflow("quick", "engineer", None)]);
        let a = agents(&["engineer"]);
        match pick_candidates(&w, &a, "auto").unwrap() {
            Pick::Candidates(c) => assert_eq!(c.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["quick"]),
            Pick::Generalist { .. } => panic!("expected candidates"),
        }
        let e = pick_candidates(&w, &a, "design-phase").err().unwrap();
        assert!(e.contains("partial building block"), "{e}");
    }

    #[test]
    fn explicit_request_errors_on_missing_agent_and_accepts_generalist() {
        let w = wfs(vec![workflow("feature", "tester", None), workflow("quick", "engineer", None)]);
        let a = agents(&["engineer"]);
        let Err(e) = pick_candidates(&w, &a, "feature") else { panic!("expected error") };
        assert_eq!(e, "workflow \"feature\" needs agent \"tester\", which is not enabled for this project");
        assert!(matches!(pick_candidates(&w, &a, "quick"), Ok(Pick::Candidates(c)) if c.len() == 1));
        assert!(matches!(pick_candidates(&w, &agents(&[]), GENERALIST), Ok(Pick::Candidates(c)) if c[0].name == GENERALIST));
        assert!(pick_candidates(&w, &a, "ghost").is_err());
    }

    #[test]
    fn apply_tasks_rejects_a_task_for_an_agent_that_is_not_enabled() {
        let mut r = run();
        let out = Some(json!({ "tasks": [{ "id": "a", "title": "a", "description": "d", "agent": "engineer", "dependsOn": [] }] }));
        let problems = apply_tasks(&mut r, &agents(&[]), &out, None);
        assert!(problems.iter().any(|p| p.contains("uses unknown agent \"engineer\"")), "{problems:?}");
    }

    #[test]
    fn old_runs_with_a_lead_triage_still_load_and_round_trip() {
        let mut j = run_json();
        j["stages"] = json!([{ "id": "triage", "type": "agent", "agent": "lead", "status": "done" }]);
        j["invocations"] = json!([{
            "id": "triage-1", "agent": "lead", "model": "haiku", "stageId": "triage", "label": "Triage request",
            "status": "done", "startedAt": "t"
        }]);
        j["triage"] = json!({ "workflow": "feature", "skipStages": [], "reasoning": "no lead agent defined; default workflow used" });
        let r: Run = serde_json::from_value(j).unwrap();
        assert_eq!(r.invocations[0].agent, "lead");
        assert_eq!(r.stages[0].agent.as_deref(), Some("lead"));
        let back = serde_json::to_value(&r).unwrap();
        assert_eq!(back["invocations"][0]["agent"], "lead");
        assert_eq!(back["stages"][0]["agent"], "lead");
        assert_eq!(back["triage"]["reasoning"], "no lead agent defined; default workflow used");
    }

    #[test]
    fn triage_always_invokes_the_builtin_pilot() {
        let o = triage_opts(PathBuf::from("/wt"), json!({}), "do it", "- **feature**");
        assert_eq!((o.agent.as_str(), o.stage_id.as_str()), (system_agents::PILOT, "triage"));
        let sys = o.system_agent.expect("system agent");
        assert_eq!(sys.prompt, system_agents::pilot().prompt);
        assert!(o.prompt.contains("# Request\ndo it") && o.prompt.contains("- **feature**"));
    }

    #[test]
    fn triage_model_resolves_run_override_then_chat_model() {
        let mut st = Settings::new(settings::LibraryMode::Full, true);
        let proj = IndexMap::from([("lead".to_string(), "opus".to_string())]);
        assert_eq!(triage_model(Some("haiku"), Some(&proj), &st), "haiku");
        assert_eq!(triage_model(Some("  "), Some(&proj), &st), "opus");
        assert_eq!(triage_model(None, None, &st), "sonnet");
        st.chat_model = Some("haiku".into());
        assert_eq!(triage_model(None, None, &st), "haiku");
        assert_eq!(triage_model(None, Some(&proj), &st), "opus");
    }

    #[test]
    fn pilot_is_never_an_implementer_and_a_user_lead_is_ordinary() {
        let mut a = agents(&["lead", "engineer", "pilot"]);
        a.insert(GENERALIST.into(), def(GENERALIST));
        let names: Vec<&str> = implementers_of(&a).iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["lead", "engineer", "pilot"], "user agents with these names are ordinary");
        let only_fallback = agents(&[]);
        assert!(implementers_of(&only_fallback).is_empty());
        let mut g = agents(&[]);
        g.insert(GENERALIST.into(), def(GENERALIST));
        assert_eq!(implementers_of(&g).len(), 1);
        // the system agents themselves are never added to ctx.agents
        assert!(!a.contains_key(system_agents::HARBORMASTER));
    }

    #[test]
    fn workflow_stage_naming_a_system_agent_falls_back_to_the_generalist() {
        let a = agents(&["engineer"]);
        assert!(stage_uses_system_name(&a, "pilot") && stage_uses_system_name(&a, "harbormaster"));
        assert!(!stage_uses_system_name(&a, "engineer") && !stage_uses_system_name(&a, "ghost"));
        assert!(!stage_uses_system_name(&agents(&["pilot"]), "pilot"), "a user agent of that name runs normally");
    }

    #[test]
    fn workflows_that_used_lead_stages_with_pilot_are_candidates() {
        let w = wfs(vec![workflow("triaged", "pilot", Some("harbormaster")), workflow("plain", "engineer", None)]);
        let a = agents(&["engineer"]);
        match pick_candidates(&w, &a, "auto").unwrap() {
            Pick::Candidates(c) => assert_eq!(c.len(), 2),
            Pick::Generalist { reason } => panic!("{reason}"),
        }
        assert!(matches!(pick_candidates(&w, &agents(&[]), "triaged"), Ok(Pick::Candidates(c)) if c.len() == 1));
    }

    #[test]
    fn nothing_runnable_falls_back_to_the_generalist_without_triage() {
        let w = wfs(vec![workflow("needs", "ghost", None)]);
        assert!(matches!(pick_candidates(&w, &agents(&[]), "auto"), Ok(Pick::Generalist { .. })));
    }
}
