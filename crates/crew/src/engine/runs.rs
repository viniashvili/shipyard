//! The run loop: start or resume the orchestrator session, commit its work, run the project's tests and send
//! failures back.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Result, bail};
use indexmap::IndexMap;
use parking_lot::Mutex;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::events::{CallIds, new_invocation};
use super::guards::write_guard;
use super::prompts::*;
use super::worktree::{link_dependencies, shared_cargo_target};
use super::{Ctx, Engine, FIX_ROUNDS, ORCHESTRATOR, REPORT_MAX};
use crate::briefs;
use crate::checks;
use crate::claude::{self, ActivityKind, AgentCall, AgentResult, Session};
use crate::fsutil::asyncfs;
use crate::git;
use crate::guides;
use crate::lessons;
use crate::library::load_project_agents;
use crate::paths::{clip, now};
use crate::projects::{get_project, load_config};
use crate::settings;
use crate::skills::global;
use crate::store::SharedRun;
use crate::system_agents::resolve_chat_model;
use crate::types::*;

impl Engine {
    pub(super) async fn execute(self: Arc<Self>, run_id: String) {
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
                let message = reason
                    .as_ref()
                    .map(|r| r.1.clone())
                    .unwrap_or_else(|| e.to_string());
                self.update(&run, |r| {
                    r.status = reason.map(|r| r.0).unwrap_or(RunStatus::Failed);
                    r.error = Some(message.clone());
                    for inv in r
                        .invocations
                        .iter_mut()
                        .filter(|i| i.status == InvocationStatus::Running)
                    {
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

    async fn execute_inner(
        self: &Arc<Self>,
        run_id: &str,
        run: SharedRun,
        token: CancellationToken,
    ) -> Result<()> {
        let project = get_project(&run.lock().project_id)?;
        let mut config = load_config(&project);
        // No testCommand set (an empty one means "none"): use one detected from the project's files.
        if config.test_command.is_none() {
            let dir = PathBuf::from(&project.path);
            config.test_command =
                tokio::task::spawn_blocking(move || checks::detect_test_command(&dir))
                    .await
                    .unwrap_or_default();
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
        let ctx = Ctx {
            run_id: run_id.to_string(),
            run,
            project,
            config,
            settings: settings::current(),
            worktree,
            token,
            cut: Mutex::default(),
            placed: Mutex::default(),
        };
        self.set_aside_leftovers(&ctx).await?;
        link_dependencies(Path::new(&ctx.project.path), &ctx.worktree).await;
        let start = git::head_commit(&ctx.worktree).await?;

        self.tailor_missing(&ctx).await;

        let title = ctx
            .run
            .lock()
            .prompt
            .lines()
            .next()
            .unwrap_or_default()
            .to_string();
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
                bail!(
                    "the orchestrator stopped: {}",
                    res.error.unwrap_or_default()
                );
            }
            let out = res.structured.unwrap_or(Value::Null);
            let question = out.get("status").and_then(Value::as_str) == Some("question");
            let summary = out
                .get("summary")
                .and_then(Value::as_str)
                .map(String::from)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(res.text);
            if let Some(changes) = out.get("lessons").filter(|v| v.is_array()) {
                let changes: Vec<lessons::Change> =
                    serde_json::from_value(changes.clone()).unwrap_or_default();
                self.save_lessons(&ctx, &changes)?;
            }
            if let Some(changes) = out.get("guides").filter(|v| v.is_array()) {
                let changes: Vec<guides::Change> =
                    serde_json::from_value(changes.clone()).unwrap_or_default();
                self.save_guides(&ctx, &changes)?;
            }
            self.take_guides_out(&ctx).await;

            git::commit_all(&ctx.worktree, &format!("[shipyard] {}", clip(&title, 60))).await?;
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
                self.info(
                    run_id,
                    "⏸ The orchestrator has a question for you. Answer it below to continue.",
                );
                return Ok(());
            }
            let Some((cmd, tail)) = self.run_tests(&ctx).await? else {
                self.update(&ctx.run, |r| r.status = RunStatus::Completed);
                self.info(
                    run_id,
                    format!("✔ Run completed. Review branch {branch} and merge when ready."),
                );
                return Ok(());
            };
            if round < FIX_ROUNDS {
                self.info(run_id, format!("The test suite fails; sending it back to the orchestrator to fix (round {} of {FIX_ROUNDS}).", round + 1));
                fix = Some(fix_prompt(&cmd, &tail));
                continue;
            }
            let error = format!(
                "The test suite (`{cmd}`) still fails after {FIX_ROUNDS} rounds of fixes. Send a follow-up to fix it, or resume after fixing it yourself. End of its output:\n{tail}"
            );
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
        self.info(
            &ctx.run_id,
            format!("Updated the how-to guides: {}.", done.join(", ")),
        );
        Ok(())
    }

    /// Put the project's current guides into the worktree as skills, for the session about to start.
    async fn put_guides_in(&self, ctx: &Ctx) {
        let (worktree, id, repo) = (
            ctx.worktree.clone(),
            ctx.project.id.clone(),
            PathBuf::from(&ctx.project.path),
        );
        match tokio::task::spawn_blocking(move || {
            guides::place(&worktree, &guides::list(&id, &repo))
        })
        .await
        {
            Ok(Ok(paths)) => ctx.placed.lock().extend(paths),
            Ok(Err(e)) => self.info(
                &ctx.run_id,
                format!("Couldn't put the how-to guides in place: {e}"),
            ),
            Err(e) => self.info(
                &ctx.run_id,
                format!("Couldn't put the how-to guides in place: {e}"),
            ),
        }
    }

    /// Copy the global library skills the run's agents use into the worktree (a project skill of the same name wins).
    async fn put_library_skills_in(
        &self,
        ctx: &Ctx,
        agents: &IndexMap<String, AgentDef>,
        attached: &IndexMap<String, Vec<String>>,
    ) {
        let mut names: Vec<String> = vec![];
        let own = agents
            .values()
            .flat_map(|a| a.skills.iter().map(|s| s.name.clone()));
        for n in own.chain(
            attached
                .iter()
                .filter(|(a, _)| agents.contains_key(*a))
                .flat_map(|(_, v)| v.iter().cloned()),
        ) {
            if !names.contains(&n) {
                names.push(n);
            }
        }
        let worktree = ctx.worktree.clone();
        let placed = tokio::task::spawn_blocking(move || {
            let paths = global::place_into(&worktree, &names);
            let missing: Vec<String> = names
                .into_iter()
                .filter(|n| {
                    !worktree
                        .join(".claude/skills")
                        .join(n)
                        .join("SKILL.md")
                        .is_file()
                })
                .collect();
            (paths, missing)
        })
        .await;
        let Ok((paths, missing)) = placed else { return };
        ctx.placed.lock().extend(paths);
        for n in missing {
            self.info(&ctx.run_id, format!("The skill \"{n}\" isn't in the project or the library, so its agents start without it."));
        }
    }

    /// Brief the project's agents that have no brief yet (the first run, or newly added agents).
    async fn tailor_missing(&self, ctx: &Ctx) {
        let agents = load_project_agents(&ctx.project);
        let have = briefs::load_async(&ctx.project.id).await;
        let missing: Vec<&AgentDef> = agents
            .values()
            .filter(|a| !have.agents.contains_key(&a.name))
            .collect();
        if missing.is_empty() {
            return;
        }
        self.info(
            &ctx.run_id,
            format!(
                "Tailoring {} agent{} to this project…",
                missing.len(),
                if missing.len() == 1 { "" } else { "s" }
            ),
        );
        let model = resolve_chat_model(None, ctx.config.models.as_ref(), &ctx.settings);
        let log = match self.store.dir(&ctx.run_id) {
            Ok(d) => d.join("logs").join("tailor.jsonl"),
            Err(_) => return,
        };
        let written = match briefs::generate(
            &ctx.worktree,
            &missing,
            &model,
            log,
            ctx.token.child_token(),
        )
        .await
        {
            Ok(b) => {
                let n = b.len();
                briefs::save_async(&ctx.project.id, b).await.map(|_| n)
            }
            Err(e) => Err(e),
        };
        match written {
            Ok(n) => self.info(
                &ctx.run_id,
                format!(
                    "Tailored {n} agent{} to this project.",
                    if n == 1 { "" } else { "s" }
                ),
            ),
            Err(e) => self.info(
                &ctx.run_id,
                format!("Couldn't tailor the agents (they work without it): {e}"),
            ),
        }
    }

    /// Apply the orchestrator's lesson changes (for the project or its own agents) and note what was added.
    fn save_lessons(&self, ctx: &Ctx, changes: &[lessons::Change]) -> Result<()> {
        let agents = load_project_agents(&ctx.project);
        let known: Vec<lessons::Change> = changes
            .iter()
            .filter(|c| c.scope == lessons::PROJECT || agents.contains_key(c.scope.trim()))
            .cloned()
            .collect();
        if known.is_empty() {
            return Ok(());
        }
        let removed: usize = known.iter().map(|c| c.remove.len()).sum();
        let added = lessons::apply(&ctx.project.id, Path::new(&ctx.project.path), &known)?;
        self.update(&ctx.run, |r| {
            for (scope, rule) in &added {
                let l = Learned {
                    agent: (scope != lessons::PROJECT).then(|| scope.clone()),
                    rule: rule.clone(),
                };
                if !r.learned.contains(&l) {
                    r.learned.push(l);
                }
            }
        });
        if !added.is_empty() || removed > 0 {
            self.info(
                &ctx.run_id,
                format!(
                    "Updated what the team learned: {} new, {removed} removed.",
                    added.len()
                ),
            );
        }
        Ok(())
    }

    /// Start the run's orchestrator session, or continue it with the undelivered follow-ups (or "continue"
    /// after a stop), or with `fix` (failing tests to fix). Its subagent calls are recorded as invocations of their own.
    async fn orchestrate(self: &Arc<Self>, ctx: &Ctx, fix: Option<String>) -> Result<AgentResult> {
        let agents = load_project_agents(&ctx.project);
        let (model_override, session_id, artifacts, pending) = {
            let r = ctx.run.lock();
            let pending: Vec<FollowUp> = r
                .follow_ups
                .iter()
                .filter(|f| !f.delivered)
                .cloned()
                .collect();
            (
                r.model_override.clone(),
                r.session_id.clone(),
                PathBuf::from(&r.artifacts_dir),
                pending,
            )
        };
        let models: HashMap<String, String> = agents
            .values()
            .map(|a| {
                (
                    a.name.clone(),
                    self.agent_model(ctx, model_override.as_deref(), a),
                )
            })
            .collect();
        let agents_file = self.store.dir(&ctx.run_id)?.join("agents.json");
        let learned = lessons::load(&ctx.project.id, Path::new(&ctx.project.path));
        let briefed = briefs::load_async(&ctx.project.id).await;
        self.put_guides_in(ctx).await;
        let attached = ctx.config.agent_skills.clone().unwrap_or_default();
        self.put_library_skills_in(ctx, &agents, &attached).await;
        let installed = {
            let dir = ctx.worktree.clone();
            tokio::task::spawn_blocking(move || installed_skills(&dir))
                .await
                .unwrap_or_default()
        };
        let context = self.agent_context(ctx, &artifacts, &learned);
        let defs = serde_json::to_string_pretty(&agents_json(
            &agents, &models, &context, &learned, &briefed, &installed, &attached,
        ))?;
        asyncfs::write_atomic(&agents_file, defs.into_bytes()).await?;
        let model = model_override
            .clone()
            .unwrap_or_else(|| resolve_chat_model(None, ctx.config.models.as_ref(), &ctx.settings));
        let tools = session_tools(&agents, &installed, &attached);
        let system_prompt = self.orchestrator_prompt(ctx, &installed, &attached);

        let base_commit = ctx.run.lock().base_commit.clone();
        let earlier_work = git::head_commit(&ctx.worktree).await? != base_commit;
        let (session, prompt, label) = match (&session_id, fix) {
            (Some(id), Some(fix)) => {
                let label = if fix.starts_with("Shipyard ran") {
                    "Fix failing tests"
                } else {
                    "Finish the stopped work"
                };
                (Session::Resume(id.clone()), fix, label.to_string())
            }
            (Some(id), None) => (
                Session::Resume(id.clone()),
                resume_prompt(&pending),
                resume_label(&pending),
            ),
            (None, _) => (
                Session::New(new_session_id()),
                first_prompt(&ctx.run.lock(), earlier_work),
                "Task".to_string(),
            ),
        };
        let res = self
            .run_orchestrator(
                ctx,
                &model,
                &system_prompt,
                &tools,
                &agents_file,
                &models,
                &artifacts,
                session,
                prompt,
                label,
            )
            .await?;
        // A session Claude Code no longer has (cleaned up, or from another machine) starts over with the whole story.
        let res = if session_id.is_some()
            && !res.ok
            && !res.cancelled
            && res
                .error
                .as_deref()
                .is_some_and(|e| e.contains("No conversation found"))
        {
            self.info(
                &ctx.run_id,
                "The earlier orchestrator session is gone; starting a new one with the whole task.",
            );
            self.update(&ctx.run, |r| r.session_id = None);
            let prompt = first_prompt(&ctx.run.lock(), true);
            self.run_orchestrator(
                ctx,
                &model,
                &system_prompt,
                &tools,
                &agents_file,
                &models,
                &artifacts,
                Session::New(new_session_id()),
                prompt,
                "Task".into(),
            )
            .await?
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
        system_prompt: &str,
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
            r.invocations
                .push(new_invocation(&id, ORCHESTRATOR, model, None, &label));
            id
        });
        self.store.log(
            &ctx.run_id,
            Some(&inv_id),
            LogKind::Info,
            format!("Orchestrator ({model}) started: {label}"),
        );

        let on_activity: claude::ActivityFn = {
            let engine = self.clone();
            let (run, run_id, inv_id) = (ctx.run.clone(), ctx.run_id.clone(), inv_id.clone());
            Arc::new(move |kind, text: String| {
                engine.store.log(
                    &run_id,
                    Some(&inv_id),
                    if kind == ActivityKind::Tool {
                        LogKind::Tool
                    } else {
                        LogKind::Text
                    },
                    text.clone(),
                );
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
        let guard_file = {
            let dir = self.store.dir(&ctx.run_id)?;
            tokio::task::spawn_blocking(move || write_guard(&dir)).await??
        };
        let res = claude::run_agent(AgentCall {
            system_prompt: system_prompt.to_string(),
            cwd: ctx.worktree.clone(),
            prompt,
            model: model.to_string(),
            effort: None,
            tools: tools.to_vec(),
            add_dirs: vec![artifacts.to_path_buf()],
            json_schema: Some(outcome_schema()),
            setting_sources: ctx
                .config
                .setting_sources
                .clone()
                .unwrap_or_else(|| "project".into()),
            permission_mode: ctx
                .config
                .permission_mode
                .clone()
                .unwrap_or_else(|| "acceptEdits".into()),
            log_file: self
                .store
                .dir(&ctx.run_id)?
                .join("logs")
                .join(format!("{inv_id}.jsonl")),
            cancel: ctx.token.child_token(),
            on_activity,
            on_spawn,
            env: vec![(
                "CARGO_TARGET_DIR".into(),
                shared_cargo_target(&ctx.project.id).display().to_string(),
            )],
            session: Some(session),
            agents_file: Some(agents_file.to_path_buf()),
            settings_file: Some(guard_file),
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
        let summary = res
            .structured
            .as_ref()
            .and_then(|v| v.get("summary"))
            .and_then(Value::as_str)
            .map(String::from)
            .unwrap_or_else(|| res.text.clone());
        let cut = &ctx.cut;
        self.update(&ctx.run, |r| {
            if let Some(id) = &res.session_id {
                r.session_id = Some(id.clone());
            }
            *cut.lock() = r
                .invocations
                .iter()
                .filter(|i| i.status == InvocationStatus::Running && i.id != inv_id)
                .map(|i| format!("{} ({})", i.agent, i.label))
                .collect();
            for inv in r
                .invocations
                .iter_mut()
                .filter(|i| i.status == InvocationStatus::Running)
            {
                let me = inv.id == inv_id;
                inv.pid = None;
                inv.activity = None;
                inv.ended_at = Some(now());
                // A subagent still running when its orchestrator stops was stopped with it.
                inv.status = if me {
                    status
                } else {
                    InvocationStatus::Cancelled
                };
                if me {
                    inv.summary = Some(clip(&summary, REPORT_MAX));
                    inv.error = res.error.clone();
                }
            }
        });
        let (kind, text) = if res.ok {
            (LogKind::Result, "Orchestrator finished".to_string())
        } else {
            (
                LogKind::Error,
                format!(
                    "Orchestrator failed: {}",
                    res.error.clone().unwrap_or_default()
                ),
            )
        };
        self.store.log(&ctx.run_id, Some(&inv_id), kind, text);
        Ok(res)
    }

    /// The project's test command, once, on the finished work. `None` when it passes (or there is none),
    /// else the command and the end of its output.
    async fn run_tests(&self, ctx: &Ctx) -> Result<Option<(String, String)>> {
        let Some(cmd) = ctx
            .config
            .test_command
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
        else {
            return Ok(None);
        };
        self.info(
            &ctx.run_id,
            format!("Running the test suite (`{cmd}`) on the finished work…"),
        );
        let env = vec![(
            "CARGO_TARGET_DIR".to_string(),
            shared_cargo_target(&ctx.project.id).display().to_string(),
        )];
        let log = self.store.dir(&ctx.run_id)?.join("logs").join(format!(
            "final-suite-{}.log",
            chrono::Utc::now().format("%Y%m%d%H%M%S")
        ));
        let Some(suite) = checks::run_suite(cmd, &ctx.worktree, &env, &log, &ctx.token).await
        else {
            bail!("cancelled");
        };
        if suite.ok {
            self.info(
                &ctx.run_id,
                format!("✔ Test suite passed in {}s.", suite.secs),
            );
            return Ok(None);
        }
        self.store.log(
            &ctx.run_id,
            None,
            LogKind::Error,
            format!(
                "The test suite (`{cmd}`) fails. End of its output:\n{}",
                suite.tail
            ),
        );
        Ok(Some((cmd.to_string(), suite.tail)))
    }
}
