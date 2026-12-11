//! What the sessions are told and given: the orchestrator's and the agents' prompts, the agents' definitions
//! (`--agents`), their tools and skills, and the outcome schema.

use std::collections::HashMap;
use std::path::Path;

use indexmap::IndexMap;
use serde_json::{Value, json};

use super::{Ctx, Engine, ORCHESTRATOR_TOOLS};
use crate::briefs;
use crate::guides;
use crate::lessons::{self, Lessons};
use crate::library::{load_project_agents, resolve_model};
use crate::models::effective_effort;
use crate::types::*;

impl Engine {
    // ------------------------------------------------------------ prompts

    pub(super) fn agent_model(
        &self,
        ctx: &Ctx,
        run_override: Option<&str>,
        agent: &AgentDef,
    ) -> String {
        resolve_model(
            run_override,
            ctx.config.models.as_ref(),
            &ctx.settings.models,
            &agent.name,
            agent.model.as_deref(),
            ctx.settings.default_model.as_deref(),
        )
    }

    /// What every agent of the run is told about where it works.
    pub(super) fn agent_context(&self, ctx: &Ctx, artifacts: &Path, learned: &Lessons) -> String {
        let mut lines = vec![
            "# Where you work".to_string(),
            "You are one agent of a team, called by an orchestrator. No human is available while you work: do not ask questions — make reasonable assumptions and say what they were.".into(),
            format!("- Your working directory is a git worktree of the project: {}", ctx.worktree.display()),
            format!("- Shared artifacts directory (specs, plans, reports for the other agents): {}", artifacts.display()),
            "- Do not run git commands that change history or branches (commit, merge, rebase, checkout, reset, stash, push). Shipyard commits the work.".into(),
            "- Be quick: read only what the task needs, and write only what someone will use. A document is as short as it can be (decisions and facts, no essays, no restating the brief); nobody reads the long version.".into(),
            "- End with a short report for the orchestrator in this form (one line each, more only for a list), so it can tell at once how the work went; it reads your files when it needs the details:\n  Status: done | partial | blocked\n  Files changed: <paths, or none>\n  Checked: <the command or check you ran, and its result>\n  Open: <what is left or doubtful, or none>".into(),
            "- If you can't finish, stop and report `Status: partial` or `blocked`: what you tried, what stopped you, and the approach you'd try next. Never leave half-done changes without listing them under Open.".into(),
            "- If a skill's advice conflicts with this project's own rules (your part in this project, the lessons, CLAUDE.md), the project's rules win.".into(),
            "- If you had to find out something about this project that would have saved you time (a command, a quirk, a convention), add it as a last line: `Lesson: <one short rule>`.".into(),
        ];
        if let Some(cmd) = ctx
            .config
            .test_command
            .as_ref()
            .filter(|c| !c.trim().is_empty())
        {
            lines.push(format!("- Test command for this project: `{cmd}`"));
        }
        if let Some(notes) = ctx
            .config
            .context
            .as_ref()
            .map(|c| c.trim())
            .filter(|c| !c.is_empty())
        {
            lines.push(format!("\n# Project notes\n{notes}"));
        }
        if !learned.project.is_empty() {
            lines.push(format!(
                "\n# Lessons for the whole team (from earlier runs; follow them)\n{}",
                bullets(&learned.project)
            ));
        }
        lines.join("\n")
    }

    pub(super) fn orchestrator_prompt(
        &self,
        ctx: &Ctx,
        installed: &[String],
        attached: &IndexMap<String, Vec<String>>,
    ) -> String {
        let mut parts = vec![include_str!("../../prompts/orchestrator.md").to_string()];
        let agents = load_project_agents(&ctx.project);
        parts.push(if agents.is_empty() {
            "# Your agents\nYou have no agents of your own yet: use general-purpose.".into()
        } else {
            format!("# Your agents, by group\n{}\n\nLeadership and C-level agents advise: ask them, once and all together, when a task needs a decision on approach, scope, cost or direction, and give their answers to the agents doing the work.", agent_list(&agents, installed, attached))
        });
        let mut notes = vec![format!(
            "- The project's worktree (your working directory): {}",
            ctx.worktree.display()
        )];
        match ctx.config.test_command.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
            Some(cmd) => notes.push(format!("- Test command: `{cmd}`. Shipyard runs it when you finish, and the run fails if it fails.")),
            None => notes.push("- The project has no test command.".into()),
        }
        parts.push(format!("# The run\n{}", notes.join("\n")));
        if let Some(c) = ctx
            .config
            .context
            .as_ref()
            .map(|c| c.trim())
            .filter(|c| !c.is_empty())
        {
            parts.push(format!("# Project notes\n{c}"));
        }
        let learned = lessons::load(&ctx.project.id, Path::new(&ctx.project.path));
        let mut known = vec![if learned.project.is_empty() {
            "## project (every agent)\nNone yet.".to_string()
        } else {
            format!("## project (every agent)\n{}", bullets(&learned.project))
        }];
        for (agent, rules) in learned
            .agents
            .iter()
            .filter(|(a, _)| agents.contains_key(*a))
        {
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
}

/// A random UUID v4, the form `claude --session-id` wants.
pub(super) fn new_session_id() -> String {
    let mut b: [u8; 16] = rand::random();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}

/// The project's agents as Claude Code subagents (`--agents`): each one's role prompt plus where it works.
pub(super) fn agents_json(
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
        let model = models
            .get(&a.name)
            .cloned()
            .unwrap_or_else(|| "inherit".into());
        let brief = briefed
            .agents
            .get(&a.name)
            .map(|b| format!("\n\n# Your part in this project\n{b}"))
            .unwrap_or_default();
        let own = learned.agent(&a.name);
        let own = if own.is_empty() {
            String::new()
        } else {
            format!(
                "\n\n# Your lessons in this project (from earlier runs; follow them)\n{}",
                bullets(own)
            )
        };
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
pub(super) fn agent_skill_names<'a>(
    a: &'a AgentDef,
    installed: &[String],
    attached: &'a IndexMap<String, Vec<String>>,
) -> Vec<&'a str> {
    let mut names: Vec<&str> = a
        .skills
        .iter()
        .map(|s| s.name.as_str())
        .chain(
            attached
                .get(&a.name)
                .into_iter()
                .flatten()
                .map(String::as_str),
        )
        .collect();
    names.retain(|n| installed.iter().any(|i| i == n));
    let mut seen = vec![];
    names.retain(|n| {
        if seen.contains(n) {
            false
        } else {
            seen.push(*n);
            true
        }
    });
    names
}

/// The agent's tools at run time: `Skill` is there exactly when it has a skill to use, whatever its file says.
pub(super) fn agent_tools(
    a: &AgentDef,
    installed: &[String],
    attached: &IndexMap<String, Vec<String>>,
) -> Vec<String> {
    let mut tools: Vec<String> = a.tools.iter().filter(|t| *t != "Skill").cloned().collect();
    if !agent_skill_names(a, installed, attached).is_empty() {
        tools.push("Skill".into());
    }
    tools
}

/// Names of the skills in a project folder (`.claude/skills/<name>/SKILL.md`).
pub(super) fn installed_skills(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir.join(".claude/skills"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join("SKILL.md").exists())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    names.sort();
    names
}

/// The agents as a list under group headings, in the library's group order; ungrouped ones last. Each shows the
/// skills it starts with, so the orchestrator can tell it which one to follow.
pub(super) fn agent_list(
    agents: &IndexMap<String, AgentDef>,
    installed: &[String],
    attached: &IndexMap<String, Vec<String>>,
) -> String {
    let mut groups: Vec<Option<&str>> = vec![];
    for g in agents.values().map(|a| a.group.as_deref()) {
        if !groups.contains(&g) {
            groups.push(g);
        }
    }
    let rank = |g: &Option<&str>| match g {
        Some(g) => crate::library::GROUPS
            .iter()
            .position(|x| x == g)
            .unwrap_or(crate::library::GROUPS.len()),
        None => usize::MAX,
    };
    groups.sort_by_key(rank);
    groups
        .iter()
        .map(|g| {
            let lines: Vec<String> = agents
                .values()
                .filter(|a| a.group.as_deref() == *g)
                .map(|a| match agent_skill_names(a, installed, attached) {
                    s if s.is_empty() => format!("- {}: {}", a.name, a.description),
                    s => format!("- {}: {} (skills: {})", a.name, a.description, s.join(", ")),
                })
                .collect();
            format!("## {}\n{}", g.unwrap_or("Other"), lines.join("\n"))
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The orchestrator's tools plus every agent's: the session's tool list also limits its subagents.
pub(super) fn session_tools(
    agents: &IndexMap<String, AgentDef>,
    installed: &[String],
    attached: &IndexMap<String, Vec<String>>,
) -> Vec<String> {
    let mut tools: Vec<String> = ORCHESTRATOR_TOOLS.iter().map(|s| s.to_string()).collect();
    for t in agents
        .values()
        .flat_map(|a| agent_tools(a, installed, attached))
    {
        if !tools.contains(&t) {
            tools.push(t);
        }
    }
    tools
}

pub(super) fn outcome_schema() -> Value {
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

pub(super) fn bullets(items: &[String]) -> String {
    items
        .iter()
        .map(|i| format!("- {i}"))
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn cut_prompt(cut: &[String]) -> String {
    format!(
        "You ended your turn while these agents were still working, so they were stopped before finishing: {}. Call them again with `run_in_background: false` (pass on what they need), wait for their reports, and finish the task as before.",
        cut.join(", ")
    )
}

pub(super) fn fix_prompt(cmd: &str, tail: &str) -> String {
    format!(
        "Shipyard ran the project's test suite (`{cmd}`) on your finished work, and it fails. Have your agents fix it, check it passes, then finish as before (add a lesson if this taught you something). End of its output:\n```\n{tail}\n```"
    )
}

/// The opening message of a new session: the task, and every follow-up so far when the session is a restart.
pub(super) fn first_prompt(r: &Run, earlier_work: bool) -> String {
    let mut parts = vec![format!("# Task\n{}", r.prompt)];
    if !r.follow_ups.is_empty() {
        let list: Vec<String> = r
            .follow_ups
            .iter()
            .map(|f| format!("{}. {}", f.n, f.message))
            .collect();
        parts.push(format!(
            "# Messages from the user since, oldest first\n{}",
            list.join("\n")
        ));
    }
    if earlier_work {
        parts.push("# Earlier work\nWork from earlier sessions on this task is already committed on this branch (see `git log`). Build on it; don't redo it.".into());
    }
    parts.join("\n\n")
}

pub(super) fn resume_prompt(pending: &[FollowUp]) -> String {
    match pending {
        [] => "You were stopped before you finished. Continue the task where you left off: check what is already done (git status, git diff) before redoing anything.".into(),
        [f] => format!("Message from the user:\n{}", f.message),
        many => format!("Messages from the user, oldest first:\n{}", many.iter().map(|f| format!("- {}", f.message)).collect::<Vec<_>>().join("\n")),
    }
}

pub(super) fn resume_label(pending: &[FollowUp]) -> String {
    match pending.last() {
        Some(f) => format!("Follow-up {}", f.n),
        None => "Resume".into(),
    }
}
