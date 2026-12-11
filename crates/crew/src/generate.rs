//! AI-assisted creation of agent definitions. One model call, no tools, validated before it is returned.
//! Nothing here writes to the library or a project: the caller saves the result through the normal PUT endpoints.

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::claude::{self, AgentCall, AgentResult};
use crate::error::coded;
use crate::fsutil::asyncfs;
use crate::library;
use crate::models;
use crate::system_agents;
use crate::types::{AgentDef, Project};

/// Model used for drafting when nothing else is set.
pub const DEFAULT_MODEL: &str = "sonnet";
/// Models a caller may ask for.
pub const MODELS: [&str; 3] = ["opus", "sonnet", "haiku"];
/// Longest description or instruction accepted, in characters.
pub const MAX_DESCRIPTION: usize = 4000;

const DEFAULT_TOOLS: [&str; 9] = [
    "Read",
    "Glob",
    "Grep",
    "Write",
    "Edit",
    "Bash",
    "WebSearch",
    "WebFetch",
    "NotebookEdit",
];

/// Body of a request to draft an agent.
#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GenerateRequest {
    #[serde(default)]
    pub description: String,
    pub project_id: Option<String>,
    /// Model alias for the drafting call; overrides the resolved chat model.
    pub model: Option<String>,
}

/// Body of a request to revise an existing agent.
#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ReviseRequest {
    pub name: String,
    #[serde(default)]
    pub instruction: String,
    pub project_id: Option<String>,
    /// Model alias for the revising call; overrides the resolved chat model.
    pub model: Option<String>,
}

/// Everything the generator needs besides the description.
#[derive(Clone, Debug)]
pub struct GenContext {
    pub model: String,
    /// Agent names already taken.
    pub existing: Vec<String>,
}

/// One model call: prompts, model alias and the JSON schema the reply must match.
#[derive(Clone, Debug)]
pub struct ModelRequest {
    pub system_prompt: String,
    pub prompt: String,
    pub model: String,
    pub json_schema: Value,
}

/// A validated, unsaved agent definition.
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

/// What generate and revise return.
#[derive(Serialize, Debug)]
pub struct Generated {
    pub agent: GeneratedAgent,
}

/// A trimmed description; empty or too long is BAD_REQUEST.
pub fn validate_description(d: &str) -> Result<String> {
    let d = d.trim();
    if d.is_empty() {
        return Err(coded("BAD_REQUEST", "description is required"));
    }
    if d.chars().count() > MAX_DESCRIPTION {
        return Err(coded(
            "BAD_REQUEST",
            format!("description must be at most {MAX_DESCRIPTION} characters"),
        ));
    }
    Ok(d.to_string())
}

/// A trimmed instruction; empty or too long is BAD_REQUEST.
pub fn validate_instruction(i: &str) -> Result<String> {
    let i = i.trim();
    if i.is_empty() {
        return Err(coded("BAD_REQUEST", "instruction is required"));
    }
    if i.chars().count() > MAX_DESCRIPTION {
        return Err(coded(
            "BAD_REQUEST",
            format!("instruction must be at most {MAX_DESCRIPTION} characters"),
        ));
    }
    Ok(i.to_string())
}

/// An optional model override; only the known aliases pass.
pub fn validate_model(m: Option<&str>) -> Result<Option<String>> {
    match m {
        None => Ok(None),
        Some(m) if MODELS.contains(&m) => Ok(Some(m.to_string())),
        Some(_) => Err(coded(
            "BAD_REQUEST",
            format!("model must be one of {}", MODELS.join(", ")),
        )),
    }
}

/// `model` is an already validated override (see `validate_model`).
pub fn context_for(project: Option<&Project>, model_override: Option<String>) -> GenContext {
    let agents = match project {
        Some(p) => library::load_project_agents(p),
        None => library::load_agents(None),
    };
    GenContext {
        model: model_override.unwrap_or_else(|| system_agents::chat_model(project, None)),
        existing: agents.keys().cloned().collect(),
    }
}

const AGENT_RULES: &str = "\
Write one agent definition with these fields:
- name: lowercase letters, digits and dashes, starting with a letter or digit (e.g. security-reviewer).
- description: one sentence saying what the agent does.
- model: one of opus, sonnet, haiku. Prefer sonnet.
- effort: optional, one of low, medium, high, xhigh, max. Omit it for haiku.
- tools: a list from Read, Glob, Grep, Write, Edit, Bash, Skill, WebSearch, WebFetch, NotebookEdit. Give every tool unless the request asks to restrict the agent (e.g. read-only reviewers get Read, Glob, Grep). Skill lets the agent use the project's Claude Code skills.
- prompt: a markdown role prompt written in the second person (\"You are ...\"), covering: its responsibilities; when its work counts as done (the checks it runs); the exact form of what it hands back (e.g. a file with file:line, severity and fix per finding, or a short report); and what to do when it is blocked (say what it tried and what stopped it, never leave half-done changes unflagged). Keep it self-contained: the agent sees only its brief, not earlier conversation.";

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

const INTRO: &str = "You write agent definitions for Shipyard, where an orchestrator runs a team of Claude Code agents. \
Reply with only one JSON object matching the schema, no prose, no code fences.\n\n";

/// The model call that drafts a new agent.
pub fn build_request(description: &str, ctx: &GenContext) -> ModelRequest {
    let mut system = format!("{INTRO}{AGENT_RULES}");
    if !ctx.existing.is_empty() {
        system.push_str(&format!(
            "\n\nDo not reuse these names: {}.",
            name_list(&ctx.existing)
        ));
    }
    ModelRequest {
        system_prompt: system,
        prompt: description.to_string(),
        model: ctx.model.clone(),
        json_schema: agent_schema(),
    }
}

fn strip_fences(s: &str) -> &str {
    let s = s.trim();
    let s = s
        .strip_prefix("```json")
        .or_else(|| s.strip_prefix("```"))
        .unwrap_or(s);
    s.trim().strip_suffix("```").unwrap_or(s).trim()
}

/// The JSON object in a model result: structured output first, else the text (fences stripped).
pub fn extract_json(res: &AgentResult) -> Result<Value> {
    if res.cancelled {
        bail!("generation cancelled");
    }
    if !res.ok {
        bail!(
            "generation failed: {}",
            res.error.as_deref().unwrap_or("unknown error")
        );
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
    chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn str_field(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
}

/// Check and normalise a model-produced agent definition.
pub fn parse_agent_output(v: &Value) -> Result<GeneratedAgent> {
    if !v.is_object() {
        bail!("generated agent is invalid: expected a JSON object");
    }
    let name = str_field(v, "name").unwrap_or_default();
    if !valid_name(&name) {
        bail!(
            "generated agent is invalid: name \"{name}\" must be lowercase letters, digits, dashes"
        );
    }
    let prompt = str_field(v, "prompt").unwrap_or_default();
    if prompt.is_empty() {
        bail!("generated agent is invalid: the prompt is empty");
    }
    let model = str_field(v, "model")
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| "sonnet".into());
    let effort = str_field(v, "effort").filter(|e| {
        models::is_effort_level(e) && models::supported_efforts(&model).contains(&e.as_str())
    });
    let raw_tools: Vec<String> = match v.get("tools") {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(Value::as_str)
            .map(|s| s.trim().to_string())
            .collect(),
        Some(Value::String(s)) => s.split(',').map(|t| t.trim().to_string()).collect(),
        _ => DEFAULT_TOOLS.iter().map(|t| t.to_string()).collect(),
    };
    let mut tools: Vec<String> = Vec::new();
    for t in raw_tools {
        if !t.is_empty() && !tools.contains(&t) {
            tools.push(t);
        }
    }
    Ok(GeneratedAgent {
        name,
        description: str_field(v, "description").unwrap_or_default(),
        model,
        effort,
        tools,
        prompt,
    })
}

/// Draft an agent from a description; `run` makes the model call.
pub async fn generate<F, Fut>(description: &str, ctx: &GenContext, run: F) -> Result<Generated>
where
    F: FnOnce(ModelRequest) -> Fut,
    Fut: Future<Output = AgentResult>,
{
    let description = validate_description(description)?;
    let res = run(build_request(&description, ctx)).await;
    Ok(Generated {
        agent: parse_agent_output(&extract_json(&res)?)?,
    })
}

/// Looks the agent up the way GET /library does (built-ins included).
/// The current agent of that name.
pub fn find_current(name: &str, project: Option<&Project>) -> Result<AgentDef> {
    let mut agents = match project {
        Some(p) => library::load_project_agents(p),
        None => library::load_agents(None),
    };
    agents
        .swap_remove(name)
        .ok_or_else(|| coded("NOT_FOUND", format!("no agent named \"{name}\"")))
}

/// The model call that revises `a` as `instruction` asks.
pub fn build_revise_request(a: &AgentDef, instruction: &str, ctx: &GenContext) -> ModelRequest {
    let current = format!(
        "Current agent definition:\nname: {}\ndescription: {}\nmodel: {}\neffort: {}\ntools: {}\nprompt:\n{}",
        a.name,
        a.description,
        a.model.as_deref().unwrap_or("default"),
        a.effort.as_deref().unwrap_or("none"),
        a.tools.join(", "),
        a.prompt
    );
    let system = format!(
        "{INTRO}{AGENT_RULES}\n\nYou are revising an existing definition. Return the FULL replacement definition, not a patch. \
Change only what the instruction asks for and keep everything else as it is. Keep the name exactly `{}`.",
        a.name
    );
    ModelRequest {
        system_prompt: system,
        prompt: format!("{current}\n\nInstruction: {instruction}"),
        model: ctx.model.clone(),
        json_schema: agent_schema(),
    }
}

/// Revise an agent; the name is kept. `run` makes the model call.
pub async fn revise<F, Fut>(
    current: &AgentDef,
    instruction: &str,
    ctx: &GenContext,
    run: F,
) -> Result<Generated>
where
    F: FnOnce(ModelRequest) -> Fut,
    Fut: Future<Output = AgentResult>,
{
    let instruction = validate_instruction(instruction)?;
    let res = run(build_revise_request(current, &instruction, ctx)).await;
    let mut agent = parse_agent_output(&extract_json(&res)?)?;
    agent.name = current.name.clone();
    Ok(Generated { agent })
}

/// The real model call, in a scratch directory that is removed afterwards. Never touches the library or a project.
pub async fn run_model(req: ModelRequest, cancel: CancellationToken) -> AgentResult {
    let tmp: PathBuf =
        std::env::temp_dir().join(format!("shipyard-generate-{:016x}", rand::random::<u64>()));
    if let Err(e) = tokio::fs::create_dir_all(&tmp).await {
        return AgentResult {
            error: Some(format!("could not create a scratch directory: {e}")),
            ..Default::default()
        };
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
        session: None,
        agents_file: None,
        settings_file: None,
        on_subagent: None,
    })
    .await;
    let _ = asyncfs::remove_path(&tmp).await;
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn ctx() -> GenContext {
        GenContext {
            model: "haiku".into(),
            existing: vec!["old".into()],
        }
    }

    fn structured(v: Value) -> AgentResult {
        AgentResult {
            ok: true,
            structured: Some(v),
            ..Default::default()
        }
    }

    fn text(t: &str) -> AgentResult {
        AgentResult {
            ok: true,
            text: t.into(),
            ..Default::default()
        }
    }

    async fn gen_agent(res: AgentResult) -> Result<Generated> {
        generate("a reviewer", &ctx(), |_| async move { res }).await
    }

    fn agent_json() -> Value {
        json!({ "name": "security-reviewer", "description": "Reviews code", "model": "sonnet", "effort": "high",
                "tools": ["Read", "Grep"], "prompt": "You are a reviewer." })
    }

    fn agent_of(g: Generated) -> GeneratedAgent {
        g.agent
    }

    fn tmp_project() -> (PathBuf, Project) {
        let dir = std::env::temp_dir().join(format!(
            "gen-model-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let p = Project {
            id: "p".into(),
            name: "p".into(),
            path: dir.to_string_lossy().into(),
            added_at: String::new(),
        };
        (dir, p)
    }

    async fn model_seen(project: Option<&Project>, model: Option<&str>) -> String {
        let ctx = context_for(project, validate_model(model).unwrap());
        let seen = std::sync::Mutex::new(String::new());
        let _ = generate("a thing", &ctx, |req| {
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
            assert_eq!(model_seen(None, Some(m)).await, m);
            assert_eq!(model_seen(Some(&p), Some(m)).await, m);
        }
        assert_eq!(model_seen(None, None).await, DEFAULT_MODEL);
        assert_eq!(DEFAULT_MODEL, "sonnet");
        assert_eq!(model_seen(Some(&p), None).await, "sonnet");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn context_model_follows_the_chat_model_resolution() {
        let (dir, p) = tmp_project();
        let model = |project: Option<&Project>, o: Option<&str>| {
            context_for(project, o.map(String::from)).model
        };
        let mut st = crate::settings::Settings::default();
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
            assert_eq!(
                model(Some(&p), None),
                "opus",
                "project models.lead beats the Settings value"
            );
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
        assert_eq!(
            validate_model(Some("sonnet")).unwrap().as_deref(),
            Some("sonnet")
        );
    }

    #[tokio::test]
    async fn blank_description_makes_no_call() {
        let called = AtomicBool::new(false);
        for d in ["", "   \n\t"] {
            let r = generate(d, &ctx(), |_| async {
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
        let input: library::AgentInput =
            serde_json::from_value(serde_json::to_value(&a).unwrap()).unwrap();
        assert_eq!(input.name, "security-reviewer");
        assert_eq!(input.tools, vec!["Read", "Grep"]);
    }

    #[tokio::test]
    async fn fenced_json_text_is_accepted() {
        let t = format!("```json\n{}\n```", agent_json());
        assert_eq!(
            agent_of(gen_agent(text(&t)).await.unwrap()).name,
            "security-reviewer"
        );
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
        let res = AgentResult {
            ok: false,
            error: Some("boom".into()),
            ..Default::default()
        };
        assert_eq!(
            gen_agent(res).await.unwrap_err().to_string(),
            "generation failed: boom"
        );
        let res = AgentResult {
            cancelled: true,
            ..Default::default()
        };
        assert_eq!(
            gen_agent(res).await.unwrap_err().to_string(),
            "generation cancelled"
        );
    }

    #[test]
    fn bad_name_and_empty_prompt_are_rejected() {
        let mut v = agent_json();
        v["name"] = json!("Security Reviewer");
        assert!(
            parse_agent_output(&v)
                .unwrap_err()
                .to_string()
                .starts_with("generated agent is invalid")
        );
        let mut v = agent_json();
        v["prompt"] = json!("  ");
        assert!(
            parse_agent_output(&v)
                .unwrap_err()
                .to_string()
                .contains("prompt")
        );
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
        assert!(
            !defaulted.iter().any(|t| t == "Skill"),
            "Skill is added at run time, not stored"
        );
        v["model"] = json!(" ");
        let a = parse_agent_output(&v).unwrap();
        assert_eq!(a.model, "sonnet");
    }

    #[test]
    fn request_names_taken_names() {
        let a = build_request("do it", &ctx());
        assert!(a.system_prompt.contains("only one JSON object"));
        assert!(a.system_prompt.contains("Do not reuse these names: old."));
        assert_eq!(a.prompt, "do it");
        assert_eq!(a.json_schema["required"].as_array().unwrap().len(), 5);
    }

    #[test]
    fn generated_serializes_with_contract_keys() {
        let a = serde_json::to_value(Generated {
            agent: parse_agent_output(&agent_json()).unwrap(),
        })
        .unwrap();
        assert_eq!(a["agent"]["name"], "security-reviewer");
        assert!(a["agent"].get("maxBudgetUsd").is_none());
    }

    fn cur_agent() -> AgentDef {
        AgentDef {
            name: "reviewer".into(),
            description: "Reviews code".into(),
            model: Some("sonnet".into()),
            effort: None,
            tools: vec!["Read".into(), "Grep".into()],
            skills: vec![],
            group: None,
            prompt: "You are a reviewer.\nBe thorough.".into(),
            source: crate::types::Layer::Global,
            path: String::new(),
            overrides: vec![],
        }
    }

    async fn rev(cur: &AgentDef, instruction: &str, res: AgentResult) -> Result<Generated> {
        revise(cur, instruction, &ctx(), |_| async move { res }).await
    }

    #[test]
    fn revise_prompt_for_agent() {
        let r = build_revise_request(&cur_agent(), "be stricter", &ctx());
        for s in [
            "name: reviewer",
            "description: Reviews code",
            "model: sonnet",
            "effort: none",
            "tools: Read, Grep",
            "You are a reviewer.\nBe thorough.",
        ] {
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
    fn instruction_is_validated() {
        assert_eq!(
            validate_instruction("").unwrap_err().to_string(),
            "instruction is required"
        );
        assert_eq!(
            validate_instruction(" \n").unwrap_err().to_string(),
            "instruction is required"
        );
        assert!(
            validate_instruction(&"x".repeat(MAX_DESCRIPTION + 1))
                .unwrap_err()
                .to_string()
                .contains("at most 4000")
        );
        assert_eq!(validate_instruction("  hi ").unwrap(), "hi");
    }

    #[tokio::test]
    async fn revise_blank_instruction_makes_no_call() {
        let called = AtomicBool::new(false);
        let cur = cur_agent();
        for i in ["", "  ", &"x".repeat(MAX_DESCRIPTION + 1)] {
            let r = revise(&cur, i, &ctx(), |_| async {
                called.store(true, Ordering::SeqCst);
                AgentResult::default()
            })
            .await;
            assert!(r.is_err());
        }
        assert!(!called.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn revise_model_override_and_fallback() {
        let (dir, p) = tmp_project();
        let cur = cur_agent();
        let seen = |project: Option<&Project>, model: Option<&str>| {
            let ctx = context_for(project, validate_model(model).unwrap());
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
        let cur = cur_agent();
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

    #[test]
    fn find_current_reports_unknown_and_finds_builtins() {
        let e = find_current("no-such-agent-xyz", None).unwrap_err();
        assert!(
            e.to_string()
                .contains("no agent named \"no-such-agent-xyz\"")
        );
        let agents = library::load_agents(None);
        if let Some(b) = agents
            .values()
            .find(|a| a.source == crate::types::Layer::Builtin)
        {
            assert_eq!(find_current(&b.name, None).unwrap().name, b.name);
        }
    }
}
