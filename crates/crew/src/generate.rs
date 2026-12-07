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
use crate::projects;
use crate::types::Project;

pub const DEFAULT_MODEL: &str = "sonnet";
pub const MODELS: [&str; 3] = ["opus", "sonnet", "haiku"];
pub const BUDGET_USD: f64 = 1.0;
pub const MAX_DESCRIPTION: usize = 4000;

const DEFAULT_TOOLS: [&str; 6] = ["Read", "Glob", "Grep", "Write", "Edit", "Bash"];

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
    /// Model alias for the drafting call; overrides the project's lead model and the default.
    pub model: Option<String>,
}

#[derive(Clone, Debug)]
pub struct AvailableAgent {
    pub name: String,
    pub description: String,
}

/// Everything the generator needs besides the description.
#[derive(Clone, Debug)]
pub struct GenContext {
    pub model: String,
    pub agents: Vec<AvailableAgent>,
    pub existing: Vec<String>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_budget_usd: Option<f64>,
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

pub fn validate_model(m: Option<&str>) -> Result<Option<String>> {
    match m {
        None => Ok(None),
        Some(m) if MODELS.contains(&m) => Ok(Some(m.to_string())),
        Some(_) => Err(coded("BAD_REQUEST", format!("model must be one of {}", MODELS.join(", ")))),
    }
}

/// `model` is an already validated override (see `validate_model`).
pub fn context_for(kind: GenKind, project: Option<&Project>, model_override: Option<String>) -> GenContext {
    let (model, agents, existing) = match project {
        Some(p) => {
            let agents = library::load_project_agents(p);
            let existing = match kind {
                GenKind::Agent => agents.keys().cloned().collect(),
                GenKind::Workflow => library::load_project_workflows(p).0.keys().cloned().collect(),
            };
            (library::lead_model(p, &projects::load_config(p)), agents, existing)
        }
        None => {
            let agents = library::load_agents(None);
            let existing = match kind {
                GenKind::Agent => agents.keys().cloned().collect(),
                GenKind::Workflow => library::load_workflows(None).0.keys().cloned().collect(),
            };
            (DEFAULT_MODEL.to_string(), agents, existing)
        }
    };
    GenContext {
        model: model_override.unwrap_or(model),
        agents: agents.values().map(|a| AvailableAgent { name: a.name.clone(), description: a.description.clone() }).collect(),
        existing,
    }
}

const AGENT_RULES: &str = "\
Write one agent definition with these fields:
- name: lowercase letters, digits and dashes, starting with a letter or digit (e.g. security-reviewer).
- description: one sentence saying what the agent does.
- model: one of opus, sonnet, haiku. Prefer sonnet.
- effort: optional, one of low, medium, high, xhigh, max. Omit it for haiku.
- tools: a list from Read, Glob, Grep, Write, Edit, Bash, WebSearch, WebFetch, NotebookEdit. Read-only roles get Read, Glob, Grep.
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

Rules: a fanout stage needs an earlier stage with `output: tasks`; a verify stage needs an earlier stage with `output: criteria`.";

fn name_list(names: &[String]) -> String {
    names.join(", ")
}

pub fn build_request(kind: GenKind, description: &str, ctx: &GenContext) -> ModelRequest {
    let mut system = String::from(
        "You write definitions for Shipyard, a tool that runs Claude Code agents in pipelines. \
Reply with only one JSON object matching the schema, no prose, no code fences.\n\n",
    );
    let json_schema = match kind {
        GenKind::Agent => {
            system.push_str(AGENT_RULES);
            json!({
                "type": "object",
                "required": ["name", "description", "model", "tools", "prompt"],
                "properties": {
                    "name": { "type": "string" },
                    "description": { "type": "string" },
                    "model": { "type": "string", "enum": ["opus", "sonnet", "haiku"] },
                    "effort": { "type": "string", "enum": ["low", "medium", "high", "xhigh", "max"] },
                    "tools": { "type": "array", "items": { "type": "string" } },
                    "maxBudgetUsd": { "type": "number" },
                    "prompt": { "type": "string" }
                },
                "additionalProperties": false
            })
        }
        GenKind::Workflow => {
            system.push_str(WORKFLOW_RULES);
            system.push_str("\n\nAvailable agents (prefer these; only invent a new agent name if none fits):\n");
            if ctx.agents.is_empty() {
                system.push_str("(none)\n");
            }
            for a in &ctx.agents {
                system.push_str(&format!("- {}: {}\n", a.name, a.description));
            }
            json!({ "type": "object", "required": ["yaml"], "properties": { "yaml": { "type": "string" } } })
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
    let max_budget_usd = v.get("maxBudgetUsd").and_then(Value::as_f64).filter(|n| *n > 0.0);
    Ok(GeneratedAgent { name, description: str_field(v, "description").unwrap_or_default(), model, effort, tools, max_budget_usd, prompt })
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

pub fn parse_workflow_output(v: &Value, agents: &[AvailableAgent]) -> Result<(String, ParsedWorkflow, Vec<String>)> {
    let yaml = v.get("yaml").and_then(Value::as_str).map(strip_fences).unwrap_or("");
    if yaml.is_empty() {
        bail!("generated workflow is invalid: the yaml is empty");
    }
    let parsed = library::parse_workflow(yaml).map_err(|e| anyhow!("generated workflow is invalid: {e}"))?;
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
            let (raw, workflow, missing_agents) = parse_workflow_output(&v, &ctx.agents)?;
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
        max_budget_usd: Some(BUDGET_USD),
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

    fn ctx() -> GenContext {
        GenContext {
            model: "haiku".into(),
            agents: vec![
                AvailableAgent { name: "spec-writer".into(), description: "Writes specs".into() },
                AvailableAgent { name: "builder".into(), description: "Builds things".into() },
            ],
            existing: vec!["old".into()],
        }
    }

    fn structured(v: Value) -> AgentResult {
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
        let lead = library::lead_model(&p, &projects::load_config(&p));
        assert_eq!(model_seen(GenKind::Agent, Some(&p), None).await, lead);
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
        assert_eq!(parse_agent_output(&v).unwrap().tools.len(), 6);
        v["model"] = json!(" ");
        v["maxBudgetUsd"] = json!(-1);
        let a = parse_agent_output(&v).unwrap();
        assert_eq!(a.model, "sonnet");
        assert_eq!(a.max_budget_usd, None);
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
}
