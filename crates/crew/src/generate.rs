//! AI-assisted creation of agent and workflow definitions. One model call, no tools, validated with the library parsers.
//! Nothing here writes to the library or a project: the caller saves the result through the normal PUT endpoints.

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::claude::{self, AgentCall, AgentResult};
use crate::error::coded;
use crate::library::{self, ParsedWorkflow};
use crate::models;
use crate::system_agents;
use crate::types::{AgentDef, Layer, Project, WorkflowDef};

pub const DEFAULT_MODEL: &str = "sonnet";
pub const MODELS: [&str; 3] = ["opus", "sonnet", "haiku"];
pub const MAX_DESCRIPTION: usize = 4000;

const DEFAULT_TOOLS: [&str; 10] = ["Read", "Glob", "Grep", "Write", "Edit", "Bash", "Skill", "WebSearch", "WebFetch", "NotebookEdit"];

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum GenKind {
    Agent,
    Workflow,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GenerateRequest {
    pub kind: GenKind,
    #[serde(default)]
    pub description: String,
    pub project_id: Option<String>,
    /// Model alias for the drafting call; overrides the resolved chat model.
    pub model: Option<String>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ReviseRequest {
    pub kind: GenKind,
    pub name: String,
    #[serde(default)]
    pub instruction: String,
    pub project_id: Option<String>,
    /// Model alias for the revising call; overrides the resolved chat model.
    pub model: Option<String>,
}

/// The effective definition being revised (built-in, global or project).
#[derive(Clone, Debug)]
pub enum CurrentDef {
    Agent(AgentDef),
    Workflow(WorkflowDef),
}

#[derive(Clone, Debug)]
pub struct AvailableAgent {
    pub name: String,
    pub description: String,
}

/// A workflow the generator may include, with its stage ids (for `add`/`change`/`remove`).
#[derive(Clone, Debug)]
pub struct ExistingWorkflow {
    pub name: String,
    pub description: String,
    pub stages: Vec<String>,
    pub partial: bool,
}

/// Everything the generator needs besides the description.
#[derive(Clone, Debug)]
pub struct GenContext {
    pub model: String,
    pub agents: Vec<AvailableAgent>,
    pub existing: Vec<String>,
    /// Workflows a generated workflow can include (workflow kind only).
    pub workflows: Vec<ExistingWorkflow>,
    /// The project the result is for; includes are resolved as they will be after saving there.
    pub project_path: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ModelRequest {
    pub system_prompt: String,
    pub prompt: String,
    pub model: String,
    pub json_schema: Value,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedAgent {
    pub name: String,
    pub description: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    pub tools: Vec<String>,
    pub prompt: String,
}

#[derive(Serialize, Debug)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Generated {
    Agent {
        agent: GeneratedAgent,
    },
    Workflow {
        raw: String,
        workflow: ParsedWorkflow,
        #[serde(rename = "missingAgents")]
        missing_agents: Vec<String>,
    },
}

pub fn validate_description(d: &str) -> Result<String> {
    let d = d.trim();
    if d.is_empty() {
        return Err(coded("BAD_REQUEST", "description is required"));
    }
    if d.chars().count() > MAX_DESCRIPTION {
        return Err(coded("BAD_REQUEST", format!("description must be at most {MAX_DESCRIPTION} characters")));
    }
    Ok(d.to_string())
}

pub fn validate_instruction(i: &str) -> Result<String> {
    let i = i.trim();
    if i.is_empty() {
        return Err(coded("BAD_REQUEST", "instruction is required"));
    }
    if i.chars().count() > MAX_DESCRIPTION {
        return Err(coded("BAD_REQUEST", format!("instruction must be at most {MAX_DESCRIPTION} characters")));
    }
    Ok(i.to_string())
}

pub fn validate_model(m: Option<&str>) -> Result<Option<String>> {
    match m {
        None => Ok(None),
        Some(m) if MODELS.contains(&m) => Ok(Some(m.to_string())),
        Some(_) => Err(coded("BAD_REQUEST", format!("model must be one of {}", MODELS.join(", ")))),
    }
}

/// `model` is an already validated override (see `validate_model`).
pub fn context_for(kind: GenKind, project: Option<&Project>, model_override: Option<String>) -> GenContext {
    let (agents, existing) = match project {
        Some(p) => {
            let agents = library::load_project_agents(p);
            let existing = match kind {
                GenKind::Agent => agents.keys().cloned().collect(),
                GenKind::Workflow => library::load_project_workflows(p).0.keys().cloned().collect(),
            };
            (agents, existing)
        }
        None => {
            let agents = library::load_agents(None);
            let existing = match kind {
                GenKind::Agent => agents.keys().cloned().collect(),
                GenKind::Workflow => library::load_workflows(None).0.keys().cloned().collect(),
            };
            (agents, existing)
        }
    };
    let project_path = project.map(|p| p.path.clone());
    let workflows = match kind {
        GenKind::Agent => vec![],
        GenKind::Workflow => library::load_workflows(project_path.as_deref())
            .0
            .into_values()
            .map(|w| ExistingWorkflow { partial: library::is_partial(&w), stages: w.stages.iter().map(|s| s.id.clone()).collect(), name: w.name, description: w.description })
            .collect(),
    };
    GenContext {
        model: model_override.unwrap_or_else(|| system_agents::chat_model(project, None)),
        agents: agents.values().map(|a| AvailableAgent { name: a.name.clone(), description: a.description.clone() }).collect(),
        existing,
        workflows,
        project_path,
    }
}

const AGENT_RULES: &str = "\
Write one agent definition with these fields:
- name: lowercase letters, digits and dashes, starting with a letter or digit (e.g. security-reviewer).
- description: one sentence saying what the agent does.
- model: one of opus, sonnet, haiku. Prefer sonnet.
- effort: optional, one of low, medium, high, xhigh, max. Omit it for haiku.
- tools: a list from Read, Glob, Grep, Write, Edit, Bash, Skill, WebSearch, WebFetch, NotebookEdit. Give every tool unless the request asks to restrict the agent (e.g. read-only reviewers get Read, Glob, Grep). Skill lets the agent use the project's Claude Code skills.
- prompt: a markdown role prompt written in the second person (\"You are ...\"), covering responsibilities and how to report.";

const WORKFLOW_RULES: &str = "\
Write one workflow as YAML in the `yaml` field, in this format:

name: <lowercase-dashes>
description: <one line>
stages:
  - id: <lowercase-dashes, unique>
    type: agent | fanout | verify
    agent: <agent name>            # required for agent and verify stages
    produces: [file.md]            # optional
    output: criteria | tasks | verdict
    approval: true                 # optional: pause for user approval
    optional: true                 # optional
    instructions: <extra text>     # optional
    maxParallel: 3                 # fanout only, 1-16
    fixAgent: <agent name>         # verify only
    maxIterations: 3               # verify only, 1-10

Rules: a fanout stage needs an earlier stage with `output: tasks`; a verify stage needs an earlier stage with `output: criteria`.

Reusing existing workflows: an entry in `stages` can be `- include: <workflow name>` instead of a stage; it is replaced
by that workflow's stages. Then these optional top-level keys edit the combined list, in this order:
  remove: [<stage id>, ...]                     # drop stages
  change:                                       # override fields of a stage, by id; other fields are kept
    <stage id>: { approval: true, instructions: <text> }
  add:                                          # new stages, each before OR after an existing stage id
    - before: <stage id>
      stage: { id: <new id>, type: agent, agent: <agent>, ... }
Example, \"like feature but with a brainstorm first and no review\":
  name: design-first
  description: Feature pipeline with a web-research brainstorm first.
  stages:
    - include: feature
  remove: [review]
  add:
    - before: spec
      stage: { id: brainstorm, type: agent, agent: design-brainstormer, produces: [brainstorm.md] }
When the request builds on an existing workflow (\"like X but\", \"X with an extra step\", \"X without Y\"), include it
and list only the differences: never copy its stages. Several includes can be combined with your own stages. Only
include workflows listed below, and only refer to stage ids they actually have. Stage ids must stay unique: include
the same workflow twice with `as: <prefix>` (its stage ids become <prefix>-<id>). `partial: true` marks a reusable
block that isn't a complete workflow; set it only when asked for a block meant to be included elsewhere.";

fn name_list(names: &[String]) -> String {
    names.join(", ")
}

fn agent_schema() -> Value {
    json!({
        "type": "object",
        "required": ["name", "description", "model", "tools", "prompt"],
        "properties": {
            "name": { "type": "string" },
            "description": { "type": "string" },
            "model": { "type": "string", "enum": ["opus", "sonnet", "haiku"] },
            "effort": { "type": "string", "enum": ["low", "medium", "high", "xhigh", "max"] },
            "tools": { "type": "array", "items": { "type": "string" } },
            "prompt": { "type": "string" }
        },
        "additionalProperties": false
    })
}

fn workflow_schema() -> Value {
    json!({ "type": "object", "required": ["yaml"], "properties": { "yaml": { "type": "string" } } })
}

const INTRO: &str = "You write definitions for Shipyard, a tool that runs Claude Code agents in pipelines. \
Reply with only one JSON object matching the schema, no prose, no code fences.\n\n";

fn push_existing_workflows(system: &mut String, workflows: &[ExistingWorkflow]) {
    system.push_str("\n\nExisting workflows you can include (name: stage ids in order):\n");
    if workflows.is_empty() {
        system.push_str("(none)\n");
    }
    for w in workflows {
        let block = if w.partial { " (partial block)" } else { "" };
        let desc = if w.description.is_empty() { String::new() } else { format!(" — {}", w.description) };
        system.push_str(&format!("- {}{block}: {}{desc}\n", w.name, w.stages.join(", ")));
    }
}

fn push_available_agents(system: &mut String, agents: &[AvailableAgent]) {
    system.push_str("\n\nAvailable agents (prefer these; only invent a new agent name if none fits):\n");
    if agents.is_empty() {
        system.push_str("(none)\n");
    }
    for a in agents {
        system.push_str(&format!("- {}: {}\n", a.name, a.description));
    }
}

pub fn build_request(kind: GenKind, description: &str, ctx: &GenContext) -> ModelRequest {
    let mut system = String::from(INTRO);
    let json_schema = match kind {
        GenKind::Agent => {
            system.push_str(AGENT_RULES);
            agent_schema()
        }
        GenKind::Workflow => {
            system.push_str(WORKFLOW_RULES);
            push_existing_workflows(&mut system, &ctx.workflows);
            push_available_agents(&mut system, &ctx.agents);
            workflow_schema()
        }
    };
    if !ctx.existing.is_empty() {
        system.push_str(&format!("\n\nDo not reuse these names: {}.", name_list(&ctx.existing)));
    }
    ModelRequest { system_prompt: system, prompt: description.to_string(), model: ctx.model.clone(), json_schema }
}

fn strip_fences(s: &str) -> &str {
    let s = s.trim();
    let s = s.strip_prefix("```json").or_else(|| s.strip_prefix("```yaml")).or_else(|| s.strip_prefix("```")).unwrap_or(s);
    s.trim().strip_suffix("```").unwrap_or(s).trim()
}

pub fn extract_json(res: &AgentResult) -> Result<Value> {
    if res.cancelled {
        bail!("generation cancelled");
    }
    if !res.ok {
        bail!("generation failed: {}", res.error.as_deref().unwrap_or("unknown error"));
    }
    if let Some(v) = &res.structured {
        return Ok(v.clone());
    }
    let body = strip_fences(&res.text);
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        return Ok(v);
    }
    if let (Some(a), Some(b)) = (body.find('{'), body.rfind('}'))
        && a < b
        && let Ok(v) = serde_json::from_str::<Value>(&body[a..=b])
    {
        return Ok(v);
    }
    bail!("the model did not return JSON")
}

fn valid_name(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn str_field(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(|s| s.trim().to_string())
}

pub fn parse_agent_output(v: &Value) -> Result<GeneratedAgent> {
    if !v.is_object() {
        bail!("generated agent is invalid: expected a JSON object");
    }
    let name = str_field(v, "name").unwrap_or_default();
    if !valid_name(&name) {
        bail!("generated agent is invalid: name \"{name}\" must be lowercase letters, digits, dashes");
    }
    let prompt = str_field(v, "prompt").unwrap_or_default();
    if prompt.is_empty() {
        bail!("generated agent is invalid: the prompt is empty");
    }
    let model = str_field(v, "model").filter(|m| !m.is_empty()).unwrap_or_else(|| "sonnet".into());
    let effort = str_field(v, "effort").filter(|e| models::is_effort_level(e) && models::supported_efforts(&model).contains(&e.as_str()));
    let raw_tools: Vec<String> = match v.get("tools") {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(|s| s.trim().to_string()).collect(),
        Some(Value::String(s)) => s.split(',').map(|t| t.trim().to_string()).collect(),
        _ => DEFAULT_TOOLS.iter().map(|t| t.to_string()).collect(),
    };
    let mut tools: Vec<String> = Vec::new();
    for t in raw_tools {
        if !t.is_empty() && !tools.contains(&t) {
            tools.push(t);
        }
    }
    Ok(GeneratedAgent { name, description: str_field(v, "description").unwrap_or_default(), model, effort, tools, prompt })
}

pub fn missing_agents(w: &ParsedWorkflow, agents: &[AvailableAgent]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in &w.stages {
        for a in [s.agent.as_ref(), s.fix_agent.as_ref()].into_iter().flatten() {
            if !agents.iter().any(|x| &x.name == a) && !out.contains(a) {
                out.push(a.clone());
            }
        }
    }
    out
}

/// The workflow YAML from the model's reply. Models sometimes return the workflow as a JSON object
/// (in `yaml` or at the top level) or nest it under a `workflow` key instead of a YAML string.
fn workflow_yaml(v: &Value) -> Result<String> {
    let node = v.get("yaml").unwrap_or(v);
    let owned: Value;
    let node = match node.as_str() {
        Some(s) => {
            let text = strip_fences(s);
            if text.is_empty() {
                bail!("generated workflow is invalid: the yaml is empty");
            }
            match serde_yaml::from_str::<Value>(text) {
                Ok(p) if p.get("stages").is_none() && p.get("workflow").is_some_and(Value::is_object) => {
                    owned = p;
                    &owned
                }
                Ok(p) if text.starts_with('{') && p.is_object() => {
                    owned = p;
                    &owned
                }
                _ => return Ok(text.to_string()),
            }
        }
        None => node,
    };
    let node = match node.get("workflow") {
        Some(w) if w.is_object() && node.get("stages").is_none() => w,
        _ => node,
    };
    if !node.is_object() {
        bail!("generated workflow is invalid: the yaml is empty");
    }
    let out = serde_yaml::to_string(node).map_err(|e| anyhow!("generated workflow is invalid: {e}"))?;
    Ok(out.trim().to_string())
}

/// Validate a generated workflow, resolving includes as they will be once saved for `project_path` (or globally).
pub fn parse_workflow_output(v: &Value, agents: &[AvailableAgent], project_path: Option<&str>) -> Result<(String, ParsedWorkflow, Vec<String>)> {
    let yaml = workflow_yaml(v)?;
    let layer = if project_path.is_some() { Layer::Project } else { Layer::Global };
    let parsed = library::parse_workflow_in(&yaml, layer, project_path).map_err(|e| anyhow!("generated workflow is invalid: {e}"))?;
    let missing = missing_agents(&parsed, agents);
    Ok((format!("{yaml}\n"), parsed, missing))
}

pub async fn generate<F, Fut>(kind: GenKind, description: &str, ctx: &GenContext, run: F) -> Result<Generated>
where
    F: FnOnce(ModelRequest) -> Fut,
    Fut: Future<Output = AgentResult>,
{
    let description = validate_description(description)?;
    let res = run(build_request(kind, &description, ctx)).await;
    let v = extract_json(&res)?;
    Ok(match kind {
        GenKind::Agent => Generated::Agent { agent: parse_agent_output(&v)? },
        GenKind::Workflow => {
            let (raw, workflow, missing_agents) = parse_workflow_output(&v, &ctx.agents, ctx.project_path.as_deref())?;
            Generated::Workflow { raw, workflow, missing_agents }
        }
    })
}

/// Looks the definition up the way GET /library does (built-ins included).
pub fn find_current(kind: GenKind, name: &str, project: Option<&Project>) -> Result<CurrentDef> {
    match kind {
        GenKind::Agent => {
            let mut agents = match project {
                Some(p) => library::load_project_agents(p),
                None => library::load_agents(None),
            };
            agents.swap_remove(name).map(CurrentDef::Agent).ok_or_else(|| coded("NOT_FOUND", format!("no agent named \"{name}\"")))
        }
        GenKind::Workflow => {
            let mut workflows = match project {
                Some(p) => library::load_project_workflows(p).0,
                None => library::load_workflows(None).0,
            };
            workflows.swap_remove(name).map(CurrentDef::Workflow).ok_or_else(|| coded("NOT_FOUND", format!("no workflow named \"{name}\"")))
        }
    }
}

pub fn build_revise_request(current: &CurrentDef, instruction: &str, ctx: &GenContext) -> ModelRequest {
    let mut system = String::from(INTRO);
    let (name, current_text, json_schema) = match current {
        CurrentDef::Agent(a) => {
            system.push_str(AGENT_RULES);
            let text = format!(
                "Current agent definition:\nname: {}\ndescription: {}\nmodel: {}\neffort: {}\ntools: {}\nprompt:\n{}",
                a.name,
                a.description,
                a.model.as_deref().unwrap_or("default"),
                a.effort.as_deref().unwrap_or("none"),
                a.tools.join(", "),
                a.prompt
            );
            (a.name.as_str(), text, agent_schema())
        }
        CurrentDef::Workflow(w) => {
            system.push_str(WORKFLOW_RULES);
            push_existing_workflows(&mut system, &ctx.workflows);
            push_available_agents(&mut system, &ctx.agents);
            system.push_str("\nIf the current workflow uses `include`, keep its includes and express changes with `add`/`change`/`remove` rather than writing out the included stages.");
            (w.name.as_str(), format!("Current workflow YAML:\n{}", w.raw), workflow_schema())
        }
    };
    system.push_str(&format!(
        "\n\nYou are revising an existing definition. Return the FULL replacement definition, not a patch. \
Change only what the instruction asks for and keep everything else as it is. Keep the name exactly `{name}`."
    ));
    ModelRequest { system_prompt: system, prompt: format!("{current_text}\n\nInstruction: {instruction}"), model: ctx.model.clone(), json_schema }
}

pub async fn revise<F, Fut>(current: &CurrentDef, instruction: &str, ctx: &GenContext, run: F) -> Result<Generated>
where
    F: FnOnce(ModelRequest) -> Fut,
    Fut: Future<Output = AgentResult>,
{
    let instruction = validate_instruction(instruction)?;
    let res = run(build_revise_request(current, &instruction, ctx)).await;
    let v = extract_json(&res)?;
    Ok(match current {
        CurrentDef::Agent(a) => {
            let mut agent = parse_agent_output(&v)?;
            agent.name = a.name.clone();
            Generated::Agent { agent }
        }
        CurrentDef::Workflow(w) => {
            let (raw, workflow, missing_agents) = parse_workflow_output(&v, &ctx.agents, ctx.project_path.as_deref())?;
            if workflow.name != w.name {
                bail!("generated workflow is invalid: name \"{}\" must stay \"{}\"", workflow.name, w.name);
            }
            Generated::Workflow { raw, workflow, missing_agents }
        }
    })
}

/// The real model call, in a scratch directory that is removed afterwards. Never touches the library or a project.
pub async fn run_model(req: ModelRequest, cancel: CancellationToken) -> AgentResult {
    let tmp: PathBuf = std::env::temp_dir().join(format!("shipyard-generate-{:016x}", rand::random::<u64>()));
    if let Err(e) = std::fs::create_dir_all(&tmp) {
        return AgentResult { error: Some(format!("could not create a scratch directory: {e}")), ..Default::default() };
    }
    let res = claude::run_agent(AgentCall {
        cwd: tmp.clone(),
        system_prompt: req.system_prompt,
        prompt: req.prompt,
        model: req.model,
        effort: None,
        tools: vec![],
        add_dirs: vec![],
        json_schema: Some(req.json_schema),
        setting_sources: "project".into(),
        permission_mode: "default".into(),
        log_file: tmp.join("generate.jsonl"),
        cancel,
        on_activity: Arc::new(|_, _| {}),
        on_spawn: Arc::new(|_| {}),
        env: vec![],
    })
    .await;
    let _ = std::fs::remove_dir_all(&tmp);
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    pub(super) fn ctx() -> GenContext {
        GenContext {
            model: "haiku".into(),
            agents: vec![
                AvailableAgent { name: "spec-writer".into(), description: "Writes specs".into() },
                AvailableAgent { name: "builder".into(), description: "Builds things".into() },
            ],
            existing: vec!["old".into()],
            workflows: vec![ExistingWorkflow { name: "feature".into(), description: "Full pipeline".into(), stages: vec!["spec".into(), "build".into(), "verify".into()], partial: false }],
            project_path: None,
        }
    }

    pub(super) fn structured(v: Value) -> AgentResult {
        AgentResult { ok: true, structured: Some(v), ..Default::default() }
    }

    fn text(t: &str) -> AgentResult {
        AgentResult { ok: true, text: t.into(), ..Default::default() }
    }

    async fn gen_agent(res: AgentResult) -> Result<Generated> {
        generate(GenKind::Agent, "a reviewer", &ctx(), |_| async move { res }).await
    }

    async fn gen_workflow(yaml: &str) -> Result<Generated> {
        let res = structured(json!({ "yaml": yaml }));
        generate(GenKind::Workflow, "plan and build", &ctx(), |_| async move { res }).await
    }

    fn agent_json() -> Value {
        json!({ "name": "security-reviewer", "description": "Reviews code", "model": "sonnet", "effort": "high",
                "tools": ["Read", "Grep"], "prompt": "You are a reviewer." })
    }

    fn agent_of(g: Generated) -> GeneratedAgent {
        match g {
            Generated::Agent { agent } => agent,
            _ => panic!("expected agent"),
        }
    }

    fn tmp_project() -> (PathBuf, Project) {
        let dir = std::env::temp_dir().join(format!("gen-model-{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = Project { id: "p".into(), name: "p".into(), path: dir.to_string_lossy().into(), added_at: String::new() };
        (dir, p)
    }

    async fn model_seen(kind: GenKind, project: Option<&Project>, model: Option<&str>) -> String {
        let ctx = context_for(kind, project, validate_model(model).unwrap());
        let seen = std::sync::Mutex::new(String::new());
        let _ = generate(kind, "a thing", &ctx, |req| {
            *seen.lock().unwrap() = req.model.clone();
            async { AgentResult::default() }
        })
        .await;
        seen.into_inner().unwrap()
    }

    #[tokio::test]
    async fn model_override_and_fallback() {
        let (dir, p) = tmp_project();
        std::fs::create_dir_all(dir.join(".shipyard")).ok();
        for m in ["opus", "haiku", "sonnet"] {
            assert_eq!(model_seen(GenKind::Agent, None, Some(m)).await, m);
            assert_eq!(model_seen(GenKind::Workflow, Some(&p), Some(m)).await, m);
        }
        assert_eq!(model_seen(GenKind::Agent, None, None).await, DEFAULT_MODEL);
        assert_eq!(DEFAULT_MODEL, "sonnet");
        assert_eq!(model_seen(GenKind::Agent, Some(&p), None).await, "sonnet");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn context_model_follows_the_chat_model_resolution() {
        let (dir, p) = tmp_project();
        let model = |project: Option<&Project>, o: Option<&str>| context_for(GenKind::Agent, project, o.map(String::from)).model;
        let mut st = crate::settings::Settings::new(crate::settings::LibraryMode::Full, true);
        crate::settings::with_settings(st.clone(), || assert_eq!(model(None, None), "sonnet"));
        st.default_model = Some("opus".into());
        crate::settings::with_settings(st.clone(), || assert_eq!(model(None, None), "opus"));
        st.models.insert("lead".into(), "custom-lead".into());
        crate::settings::with_settings(st.clone(), || assert_eq!(model(None, None), "custom-lead"));
        st.chat_model = Some("haiku".into());
        crate::settings::with_settings(st.clone(), || {
            assert_eq!(model(None, None), "haiku");
            assert_eq!(model(Some(&p), None), "haiku");
            assert_eq!(model(None, Some("opus")), "opus", "per-call model wins");
            let cfg = std::path::Path::new(&p.path).join(".orchestrator");
            std::fs::create_dir_all(&cfg).unwrap();
            std::fs::write(cfg.join("config.yaml"), "models: {lead: opus}\n").unwrap();
            assert_eq!(model(Some(&p), None), "opus", "project models.lead beats the Settings value");
            assert_eq!(model(Some(&p), Some("sonnet")), "sonnet");
            assert_eq!(model(None, None), "haiku");
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn invalid_model_is_rejected() {
        for m in ["gpt-4", "claude-opus-4", "Opus", "", " opus"] {
            let e = validate_model(Some(m)).unwrap_err().to_string();
            assert!(e.contains("opus, sonnet, haiku"), "{e}");
        }
        assert_eq!(validate_model(None).unwrap(), None);
        assert_eq!(validate_model(Some("sonnet")).unwrap().as_deref(), Some("sonnet"));
    }

    #[tokio::test]
    async fn blank_description_makes_no_call() {
        let called = AtomicBool::new(false);
        for d in ["", "   \n\t"] {
            let r = generate(GenKind::Agent, d, &ctx(), |_| async {
                called.store(true, Ordering::SeqCst);
                AgentResult::default()
            })
            .await;
            assert_eq!(r.unwrap_err().to_string(), "description is required");
        }
        assert!(!called.load(Ordering::SeqCst));
        assert!(validate_description(&"x".repeat(MAX_DESCRIPTION + 1)).is_err());
        assert_eq!(validate_description("  hi ").unwrap(), "hi");
    }

    #[tokio::test]
    async fn valid_agent_is_accepted_and_fits_agent_input() {
        let a = agent_of(gen_agent(structured(agent_json())).await.unwrap());
        assert_eq!(a.name, "security-reviewer");
        assert_eq!(a.effort.as_deref(), Some("high"));
        let input: library::AgentInput = serde_json::from_value(serde_json::to_value(&a).unwrap()).unwrap();
        assert_eq!(input.name, "security-reviewer");
        assert_eq!(input.tools, vec!["Read", "Grep"]);
    }

    #[tokio::test]
    async fn fenced_json_text_is_accepted() {
        let t = format!("```json\n{}\n```", agent_json());
        assert_eq!(agent_of(gen_agent(text(&t)).await.unwrap()).name, "security-reviewer");
        let t = format!("Here you go: {}", agent_json());
        assert!(gen_agent(text(&t)).await.is_ok());
    }

    #[tokio::test]
    async fn non_json_text_is_rejected() {
        let e = gen_agent(text("sorry, I can't")).await.unwrap_err();
        assert_eq!(e.to_string(), "the model did not return JSON");
    }

    #[tokio::test]
    async fn failed_run_is_reported() {
        let res = AgentResult { ok: false, error: Some("boom".into()), ..Default::default() };
        assert_eq!(gen_agent(res).await.unwrap_err().to_string(), "generation failed: boom");
        let res = AgentResult { cancelled: true, ..Default::default() };
        assert_eq!(gen_agent(res).await.unwrap_err().to_string(), "generation cancelled");
    }

    #[test]
    fn bad_name_and_empty_prompt_are_rejected() {
        let mut v = agent_json();
        v["name"] = json!("Security Reviewer");
        assert!(parse_agent_output(&v).unwrap_err().to_string().starts_with("generated agent is invalid"));
        let mut v = agent_json();
        v["prompt"] = json!("  ");
        assert!(parse_agent_output(&v).unwrap_err().to_string().contains("prompt"));
        let mut v = agent_json();
        v.as_object_mut().unwrap().remove("prompt");
        assert!(parse_agent_output(&v).is_err());
    }

    #[test]
    fn effort_is_dropped_unless_supported() {
        let with = |model: &str, effort: &str| {
            let mut v = agent_json();
            v["model"] = json!(model);
            v["effort"] = json!(effort);
            parse_agent_output(&v).unwrap().effort
        };
        assert_eq!(with("sonnet", "turbo"), None);
        assert_eq!(with("haiku", "high"), None);
        assert_eq!(with("opus", "high").as_deref(), Some("high"));
    }

    #[test]
    fn tools_are_cleaned_and_defaulted() {
        let mut v = agent_json();
        v["tools"] = json!(["Read", "", 3, " Read ", "Grep"]);
        assert_eq!(parse_agent_output(&v).unwrap().tools, vec!["Read", "Grep"]);
        v["tools"] = json!("Read, Glob,,Read");
        assert_eq!(parse_agent_output(&v).unwrap().tools, vec!["Read", "Glob"]);
        v.as_object_mut().unwrap().remove("tools");
        let defaulted = parse_agent_output(&v).unwrap().tools;
        assert_eq!(defaulted, DEFAULT_TOOLS);
        assert!(defaulted.iter().any(|t| t == "Skill"), "agents can use the project's skills by default");
        v["model"] = json!(" ");
        let a = parse_agent_output(&v).unwrap();
        assert_eq!(a.model, "sonnet");
    }

    const PIPELINE: &str = "name: fix\ndescription: d\nstages:\n  - id: spec\n    type: agent\n    agent: spec-writer\n    output: criteria\n  - id: build\n    type: agent\n    agent: builder\n  - id: verify\n    type: verify\n    agent: reviewer\n    fixAgent: fixer\n    output: verdict\n";

    #[tokio::test]
    async fn valid_workflow_is_accepted() {
        match gen_workflow(PIPELINE).await.unwrap() {
            Generated::Workflow { raw, workflow, missing_agents } => {
                assert!(raw.ends_with('\n'));
                assert_eq!(library::parse_workflow(&raw).unwrap().stages.len(), 3);
                assert_eq!(workflow.name, "fix");
                assert_eq!(missing_agents, vec!["reviewer", "fixer"]);
            }
            _ => panic!("expected workflow"),
        }
        let fenced = format!("```yaml\n{PIPELINE}```");
        assert!(gen_workflow(&fenced).await.is_ok());
    }

    #[tokio::test]
    async fn invalid_workflows_are_rejected() {
        let no_criteria = "name: x\nstages:\n  - id: a\n    type: agent\n    agent: builder\n  - id: v\n    type: verify\n    agent: builder\n";
        let e = gen_workflow(no_criteria).await.unwrap_err().to_string();
        assert!(e.starts_with("generated workflow is invalid") && e.contains("criteria"), "{e}");
        assert!(gen_workflow("name: [unclosed\n  - : :").await.is_err());
        assert!(gen_workflow("").await.is_err());
        let res = structured(json!({ "nope": 1 }));
        assert!(generate(GenKind::Workflow, "x", &ctx(), |_| async move { res }).await.is_err());
    }

    #[test]
    fn missing_agents_skips_known_and_dedupes() {
        let w = library::parse_workflow(PIPELINE).unwrap();
        assert_eq!(missing_agents(&w, &ctx().agents), vec!["reviewer", "fixer"]);
        let all: Vec<AvailableAgent> = ["spec-writer", "builder", "reviewer", "fixer"]
            .iter()
            .map(|n| AvailableAgent { name: n.to_string(), description: String::new() })
            .collect();
        assert!(missing_agents(&w, &all).is_empty());
    }

    #[test]
    fn workflow_request_lists_agents_and_prefers_them() {
        let r = build_request(GenKind::Workflow, "do it", &ctx());
        assert!(r.system_prompt.contains("- spec-writer: Writes specs"));
        assert!(r.system_prompt.contains("- builder: Builds things"));
        assert!(r.system_prompt.contains("prefer"));
        assert!(r.system_prompt.contains("old"));
        assert_eq!(r.prompt, "do it");
        assert_eq!(r.json_schema["required"][0], "yaml");
        let a = build_request(GenKind::Agent, "do it", &ctx());
        assert!(a.system_prompt.contains("only one JSON object"));
        assert_eq!(a.json_schema["required"].as_array().unwrap().len(), 5);
    }

    #[test]
    fn generated_serializes_with_contract_keys() {
        let a = serde_json::to_value(Generated::Agent { agent: parse_agent_output(&agent_json()).unwrap() }).unwrap();
        assert_eq!(a["kind"], "agent");
        assert_eq!(a["agent"]["name"], "security-reviewer");
        assert!(a["agent"].get("maxBudgetUsd").is_none());
        let w = Generated::Workflow {
            raw: PIPELINE.into(),
            workflow: library::parse_workflow(PIPELINE).unwrap(),
            missing_agents: vec!["x".into()],
        };
        let w = serde_json::to_value(w).unwrap();
        assert_eq!(w["kind"], "workflow");
        assert!(w["raw"].is_string() && w["workflow"]["stages"].is_array());
        assert_eq!(w["missingAgents"][0], "x");
    }

    fn cur_agent() -> AgentDef {
        AgentDef {
            name: "reviewer".into(),
            description: "Reviews code".into(),
            model: Some("sonnet".into()),
            effort: None,
            tools: vec!["Read".into(), "Grep".into()],
            prompt: "You are a reviewer.\nBe thorough.".into(),
            source: crate::types::Layer::Global,
            path: String::new(),
            overrides: vec![],
        }
    }

    fn cur_workflow() -> WorkflowDef {
        WorkflowDef {
            name: "fix".into(),
            description: "d".into(),
            stages: library::parse_workflow(PIPELINE).unwrap().stages,
            source: crate::types::Layer::Global,
            path: String::new(),
            overrides: vec![],
            raw: PIPELINE.into(),
        }
    }

    async fn rev(cur: &CurrentDef, instruction: &str, res: AgentResult) -> Result<Generated> {
        revise(cur, instruction, &ctx(), |_| async move { res }).await
    }

    #[test]
    fn revise_prompt_for_agent() {
        let r = build_revise_request(&CurrentDef::Agent(cur_agent()), "be stricter", &ctx());
        for s in ["name: reviewer", "description: Reviews code", "model: sonnet", "effort: none", "tools: Read, Grep", "You are a reviewer.\nBe thorough."] {
            assert!(r.prompt.contains(s), "{s}");
        }
        assert!(r.prompt.starts_with("Current agent definition:"));
        assert!(r.prompt.ends_with("\n\nInstruction: be stricter"));
        assert!(r.system_prompt.contains("FULL") && r.system_prompt.contains("`reviewer`"));
        assert!(r.system_prompt.contains("only one JSON object"));
        assert!(!r.system_prompt.contains("Do not reuse these names"));
        assert_eq!(r.json_schema["required"].as_array().unwrap().len(), 5);
        assert_eq!(r.model, "haiku");
    }

    #[test]
    fn revise_prompt_for_workflow() {
        let r = build_revise_request(&CurrentDef::Workflow(cur_workflow()), "add a review", &ctx());
        assert!(r.prompt.starts_with("Current workflow YAML:\nname: fix"));
        assert!(r.prompt.contains(PIPELINE));
        assert!(r.prompt.ends_with("Instruction: add a review"));
        assert!(r.system_prompt.contains("- spec-writer: Writes specs"));
        assert!(r.system_prompt.contains("FULL") && r.system_prompt.contains("`fix`"));
        assert!(!r.system_prompt.contains("Do not reuse these names"));
        assert_eq!(r.json_schema["required"][0], "yaml");
    }

    #[test]
    fn instruction_is_validated() {
        assert_eq!(validate_instruction("").unwrap_err().to_string(), "instruction is required");
        assert_eq!(validate_instruction(" \n").unwrap_err().to_string(), "instruction is required");
        assert!(validate_instruction(&"x".repeat(MAX_DESCRIPTION + 1)).unwrap_err().to_string().contains("at most 4000"));
        assert_eq!(validate_instruction("  hi ").unwrap(), "hi");
    }

    #[tokio::test]
    async fn revise_blank_instruction_makes_no_call() {
        let called = AtomicBool::new(false);
        for cur in [CurrentDef::Agent(cur_agent()), CurrentDef::Workflow(cur_workflow())] {
            for i in ["", "  ", &"x".repeat(MAX_DESCRIPTION + 1)] {
                let r = revise(&cur, i, &ctx(), |_| async {
                    called.store(true, Ordering::SeqCst);
                    AgentResult::default()
                })
                .await;
                assert!(r.is_err());
            }
        }
        assert!(!called.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn revise_model_override_and_fallback() {
        let (dir, p) = tmp_project();
        let cur = CurrentDef::Agent(cur_agent());
        let seen = |project: Option<&Project>, model: Option<&str>| {
            let ctx = context_for(GenKind::Agent, project, validate_model(model).unwrap());
            let cell = std::sync::Mutex::new(String::new());
            let cur = cur.clone();
            async move {
                let _ = revise(&cur, "x", &ctx, |req| {
                    *cell.lock().unwrap() = req.model.clone();
                    async { AgentResult::default() }
                })
                .await;
                cell.into_inner().unwrap()
            }
        };
        assert_eq!(seen(None, None).await, DEFAULT_MODEL);
        assert_eq!(seen(None, Some("opus")).await, "opus");
        assert_eq!(seen(Some(&p), None).await, "sonnet");
        assert_eq!(seen(Some(&p), Some("haiku")).await, "haiku");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn revise_agent_validation_and_name_fix() {
        let cur = CurrentDef::Agent(cur_agent());
        let mut v = agent_json();
        v["prompt"] = json!("");
        assert!(rev(&cur, "x", structured(v)).await.is_err());
        let mut v = agent_json();
        v["name"] = json!("Bad Name");
        assert!(rev(&cur, "x", structured(v)).await.is_err());
        assert!(rev(&cur, "x", text("no json here")).await.is_err());
        let a = agent_of(rev(&cur, "x", structured(agent_json())).await.unwrap());
        assert_eq!(a.name, "reviewer");
        assert_eq!(a.prompt, "You are a reviewer.");
    }

    #[tokio::test]
    async fn revise_workflow_validation_and_rename() {
        let cur = CurrentDef::Workflow(cur_workflow());
        let no_criteria = "name: fix\nstages:\n  - id: a\n    type: agent\n    agent: builder\n  - id: v\n    type: verify\n    agent: builder\n";
        let e = rev(&cur, "x", structured(json!({ "yaml": no_criteria }))).await.unwrap_err().to_string();
        assert!(e.starts_with("generated workflow is invalid"), "{e}");
        assert!(rev(&cur, "x", structured(json!({ "yaml": "name: [unclosed\n  - : :" }))).await.is_err());
        let renamed = PIPELINE.replace("name: fix", "name: other");
        let e = rev(&cur, "x", structured(json!({ "yaml": renamed }))).await.unwrap_err().to_string();
        assert_eq!(e, "generated workflow is invalid: name \"other\" must stay \"fix\"");
        match rev(&cur, "x", structured(json!({ "yaml": PIPELINE }))).await.unwrap() {
            Generated::Workflow { workflow, .. } => assert_eq!(workflow.name, "fix"),
            _ => panic!("expected workflow"),
        }
    }

    #[test]
    fn find_current_reports_unknown_and_finds_builtins() {
        let e = find_current(GenKind::Agent, "no-such-agent-xyz", None).unwrap_err();
        assert!(e.to_string().contains("no agent named \"no-such-agent-xyz\""));
        let e = find_current(GenKind::Workflow, "no-such-wf-xyz", None).unwrap_err();
        assert!(e.to_string().contains("no workflow named"));
        let agents = library::load_agents(None);
        if let Some(b) = agents.values().find(|a| a.source == crate::types::Layer::Builtin) {
            match find_current(GenKind::Agent, &b.name, None).unwrap() {
                CurrentDef::Agent(a) => assert_eq!(a.name, b.name),
                _ => panic!("expected agent"),
            }
        }
    }
}

#[cfg(test)]
mod workflow_shape_tests {
    use super::*;
    use super::tests::{ctx, structured};
    use serde_json::json;

    const Y: &str = "name: quick\ndescription: d\nstages:\n  - id: a\n    type: agent\n    agent: dev\n";

    #[test]
    fn accepts_yaml_string_object_and_wrapped_shapes() {
        for v in [
            json!({ "yaml": Y }),
            json!({ "yaml": r#"{"name":"quick","stages":[{"id":"a","type":"agent","agent":"dev"}]}"# }),
            json!({ "yaml": format!("```yaml\n{Y}```") }),
            json!({ "yaml": { "name": "quick", "description": "d", "stages": [{ "id": "a", "type": "agent", "agent": "dev" }] } }),
            json!({ "name": "quick", "description": "d", "stages": [{ "id": "a", "type": "agent", "agent": "dev" }] }),
            json!({ "yaml": { "workflow": { "name": "quick", "stages": [{ "id": "a", "type": "agent", "agent": "dev" }] } } }),
            json!({ "yaml": format!("workflow:\n{}", Y.lines().map(|l| format!("  {l}\n")).collect::<String>()) }),
        ] {
            let (_, w, _) = parse_workflow_output(&v, &[], None).unwrap_or_else(|e| panic!("{v}: {e}"));
            assert_eq!(w.name, "quick");
        }
    }

    #[test]
    fn rejects_empty_and_non_workflow() {
        assert!(parse_workflow_output(&json!({ "yaml": "" }), &[], None).is_err());
        assert!(parse_workflow_output(&json!({ "yaml": 5 }), &[], None).is_err());
        assert!(parse_workflow_output(&json!({ "yaml": "name: x" }), &[], None).is_err());
    }

    #[test]
    fn workflow_prompt_teaches_include_and_lists_what_can_be_included() {
        let req = build_request(GenKind::Workflow, "like feature but with a brainstorm", &ctx());
        assert!(req.system_prompt.contains("- include: <workflow name>") && req.system_prompt.contains("never copy its stages"));
        assert!(req.system_prompt.contains("- feature: spec, build, verify — Full pipeline"), "{}", req.system_prompt);
        let current = CurrentDef::Workflow(WorkflowDef {
            name: "df".into(),
            description: String::new(),
            stages: vec![],
            source: crate::types::Layer::Project,
            path: String::new(),
            overrides: vec![],
            raw: "name: df\nstages:\n  - include: feature\n".into(),
        });
        let req = build_revise_request(&current, "add a review", &ctx());
        assert!(req.system_prompt.contains("keep its includes") && req.system_prompt.contains("- feature: spec, build, verify"));
    }

    #[tokio::test]
    async fn generated_includes_resolve_against_the_library() {
        let yaml = "name: design-first-gen\nstages:\n  - include: feature\nadd:\n  - before: spec\n    stage: { id: brainstorm, type: agent, agent: builder }\n";
        let res = generate(GenKind::Workflow, "like feature with a brainstorm", &ctx(), |_| async move { structured(json!({ "yaml": yaml })) }).await.unwrap();
        let Generated::Workflow { raw, workflow, .. } = res else { panic!("expected a workflow") };
        assert!(raw.contains("include: feature"), "the include is kept as written: {raw}");
        assert_eq!(workflow.includes, ["feature"]);
        assert_eq!(workflow.stages[0].id, "brainstorm");
        assert!(workflow.stages.iter().any(|s| s.id == "spec") && workflow.stages.len() > 2, "feature's stages are expanded");
        let bad = "name: x-gen\nstages:\n  - include: no-such-workflow\n";
        let err = generate(GenKind::Workflow, "d", &ctx(), |_| async move { structured(json!({ "yaml": bad })) }).await.unwrap_err().to_string();
        assert!(err.contains("generated workflow is invalid") && err.contains("no workflow \"no-such-workflow\""), "{err}");
    }
}
