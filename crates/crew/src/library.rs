//! Agent and workflow definitions, resolved in layers: built-in < global < project.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_yaml::Value;

use crate::frontmatter;
use crate::paths::{builtin_library, ensure_dir, global_library, project_orch_dir, slugify};
use crate::models::{is_effort_level, validate_effort};
use crate::projects;
use crate::types::{AgentDef, Layer, OutputKind, Project, ProjectConfig, StageDef, StageType, WorkflowDef};

const DEFAULT_TOOLS: [&str; 6] = ["Read", "Glob", "Grep", "Write", "Edit", "Bash"];

fn layer_dirs(project_path: Option<&str>) -> Vec<(Layer, PathBuf)> {
    let mut dirs = vec![(Layer::Builtin, builtin_library()), (Layer::Global, global_library())];
    if let Some(p) = project_path {
        dirs.push((Layer::Project, project_orch_dir(p)));
    }
    dirs
}

fn list_files(dir: &Path, exts: &[&str]) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else { return vec![] };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| exts.iter().any(|e| n.ends_with(e))))
        .collect();
    files.sort();
    files
}

fn stem(p: &Path) -> String {
    p.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string()
}

fn parse_agent(file: &Path, source: Layer) -> Result<AgentDef> {
    Ok(agent_from_markdown(&fs::read_to_string(file)?, file, source))
}

fn agent_from_markdown(src: &str, file: &Path, source: Layer) -> AgentDef {
    let (data, body) = frontmatter::parse(src);
    let get = |k: &str| data.get(Value::String(k.into()));
    let as_string = |v: Option<&Value>| match v {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(Value::Bool(b)) => Some(b.to_string()),
        _ => None,
    };
    let tools = match get("tools") {
        Some(Value::Sequence(items)) => items.iter().filter_map(|v| as_string(Some(v))).collect(),
        Some(Value::String(s)) => s.split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect(),
        _ => DEFAULT_TOOLS.iter().map(|s| s.to_string()).collect(),
    };
    AgentDef {
        name: as_string(get("name")).unwrap_or_else(|| stem(file)),
        description: as_string(get("description")).unwrap_or_default(),
        model: as_string(get("model")),
        // An unknown level is ignored rather than failing the load.
        effort: as_string(get("effort")).filter(|e| is_effort_level(e)),
        tools,
        max_budget_usd: get("maxBudgetUsd").and_then(Value::as_f64),
        prompt: body.trim().to_string(),
        source,
        path: file.display().to_string(),
        overrides: vec![],
        disabled: false,
    }
}

/// Drop agents whose name is in `disabled`. Order of the rest is unchanged.
pub fn without_disabled(agents: IndexMap<String, AgentDef>, disabled: &[String]) -> IndexMap<String, AgentDef> {
    agents.into_iter().filter(|(name, _)| !disabled.contains(name)).collect()
}

/// Set `disabled = true` on the listed names; every agent is kept.
pub fn mark_disabled(mut agents: IndexMap<String, AgentDef>, disabled: &[String]) -> IndexMap<String, AgentDef> {
    for a in agents.values_mut() {
        a.disabled = disabled.contains(&a.name);
    }
    agents
}

/// Project-aware resolution: all layers minus the project's `disabledAgents`.
pub fn load_project_agents(project: &Project) -> IndexMap<String, AgentDef> {
    let cfg = projects::load_config(project);
    without_disabled(load_agents(Some(&project.path)), cfg.disabled_agents())
}

/// First agent of the workflow (a stage's `agent`, then its `fixAgent`) that is disabled.
pub fn workflow_disabled_agent(wf: &WorkflowDef, disabled: &[String]) -> Option<String> {
    wf.stages
        .iter()
        .flat_map(|s| [s.agent.as_ref(), s.fix_agent.as_ref()])
        .flatten()
        .find(|a| disabled.contains(a))
        .cloned()
}

/// Add or remove `name` in the project's `disabledAgents` and write config.yaml. Idempotent; disabling
/// an unknown agent fails and leaves the config untouched. Returns the new list.
pub fn set_agent_disabled(project: &Project, name: &str, disabled: bool) -> Result<Vec<String>> {
    let raw = projects::read_config_raw(project);
    let parsed: Value = serde_yaml::from_str(&raw).map_err(|e| anyhow!("invalid YAML in config.yaml: {e}"))?;
    let cfg: ProjectConfig = match parsed {
        Value::Null => ProjectConfig::default(),
        v => serde_yaml::from_value(v).map_err(|e| anyhow!("invalid setting in config.yaml: {e}"))?,
    };
    let mut list: Vec<String> = cfg.disabled_agents().to_vec();
    if disabled {
        if !load_agents(Some(&project.path)).contains_key(name) {
            bail!("no agent named \"{name}\"");
        }
        if !list.iter().any(|n| n == name) {
            list.push(name.to_string());
        }
    } else {
        list.retain(|n| n != name);
    }
    if list.as_slice() != cfg.disabled_agents() {
        projects::save_config_raw(project, &projects::set_config_list(&raw, "disabledAgents", &list))?;
    }
    Ok(list)
}

#[derive(Deserialize, Serialize, Debug)]
pub struct ParsedWorkflow {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub stages: Vec<StageDef>,
}

fn valid_id(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

pub fn parse_workflow(raw: &str) -> Result<ParsedWorkflow> {
    let w: ParsedWorkflow = serde_yaml::from_str(raw).map_err(|e| anyhow!("{e}"))?;
    if !valid_id(&w.name) {
        bail!("name must be lowercase letters, digits, dashes");
    }
    if w.stages.is_empty() {
        bail!("a workflow needs at least one stage");
    }
    let mut ids = HashSet::new();
    for s in &w.stages {
        if !valid_id(&s.id) {
            bail!("stage id \"{}\" must be lowercase letters, digits, dashes", s.id);
        }
        if !ids.insert(s.id.as_str()) {
            bail!("duplicate stage id \"{}\"", s.id);
        }
        if matches!(s.kind, StageType::Agent | StageType::Verify) && s.agent.is_none() {
            bail!("stage \"{}\" needs an agent", s.id);
        }
        if s.max_parallel.is_some_and(|n| !(1..=16).contains(&n)) {
            bail!("stage \"{}\": maxParallel must be 1–16", s.id);
        }
        if s.max_iterations.is_some_and(|n| !(1..=10).contains(&n)) {
            bail!("stage \"{}\": maxIterations must be 1–10", s.id);
        }
    }
    let has_tasks = w.stages.iter().any(|s| s.output == Some(OutputKind::Tasks));
    if w.stages.iter().any(|s| s.kind == StageType::Fanout) && !has_tasks {
        bail!("a fanout stage needs an earlier stage with `output: tasks`");
    }
    if let Some(v) = w.stages.iter().position(|s| s.kind == StageType::Verify)
        && !w.stages[..v].iter().any(|s| s.output == Some(OutputKind::Criteria)) {
            bail!("a verify stage needs an earlier stage with `output: criteria`");
        }
    Ok(w)
}

pub fn load_agents(project_path: Option<&str>) -> IndexMap<String, AgentDef> {
    let mut out: IndexMap<String, AgentDef> = IndexMap::new();
    for (layer, dir) in layer_dirs(project_path) {
        for file in list_files(&dir.join("agents"), &[".md"]) {
            match parse_agent(&file, layer) {
                Ok(mut a) => {
                    if let Some(prev) = out.get(&a.name) {
                        a.overrides = prev.overrides.clone();
                        a.overrides.push(prev.source);
                    }
                    out.insert(a.name.clone(), a);
                }
                Err(e) => eprintln!("[library] skipping agent {}: {e}", file.display()),
            }
        }
    }
    out
}

#[derive(Serialize, Clone, Debug)]
pub struct WorkflowLoadError {
    pub path: String,
    pub source: Layer,
    pub error: String,
}

pub fn load_workflows(project_path: Option<&str>) -> (IndexMap<String, WorkflowDef>, Vec<WorkflowLoadError>) {
    let mut workflows: IndexMap<String, WorkflowDef> = IndexMap::new();
    let mut errors = vec![];
    for (layer, dir) in layer_dirs(project_path) {
        for file in list_files(&dir.join("workflows"), &[".yaml", ".yml"]) {
            let Ok(raw) = fs::read_to_string(&file) else { continue };
            match parse_workflow(&raw) {
                Ok(w) => {
                    let overrides = workflows.get(&w.name).map(|p| {
                        let mut o = p.overrides.clone();
                        o.push(p.source);
                        o
                    });
                    workflows.insert(
                        w.name.clone(),
                        WorkflowDef {
                            name: w.name,
                            description: w.description,
                            stages: w.stages,
                            source: layer,
                            path: file.display().to_string(),
                            overrides: overrides.unwrap_or_default(),
                            raw,
                        },
                    );
                }
                Err(e) => errors.push(WorkflowLoadError { path: file.display().to_string(), source: layer, error: e.to_string() }),
            }
        }
    }
    (workflows, errors)
}

fn target_dir(layer: Layer, kind: &str, project_path: Option<&str>) -> Result<PathBuf> {
    let dir = match layer {
        Layer::Project => project_orch_dir(project_path.ok_or_else(|| anyhow!("project layer needs a project"))?).join(kind),
        Layer::Global => global_library().join(kind),
        Layer::Builtin => bail!("built-in definitions are read-only"),
    };
    ensure_dir(&dir)?;
    Ok(dir)
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AgentInput {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub tools: Vec<String>,
    pub max_budget_usd: Option<f64>,
    pub prompt: String,
}

pub fn agent_to_markdown(name: &str, description: &str, model: Option<&str>, effort: Option<&str>, tools: Value, max_budget: Option<f64>, prompt: &str) -> String {
    frontmatter::stringify(
        vec![
            ("name", Value::String(name.into())),
            ("description", Value::String(description.into())),
            ("model", model.map(|m| Value::String(m.into())).unwrap_or(Value::Null)),
            ("effort", effort.map(|e| Value::String(e.into())).unwrap_or(Value::Null)),
            ("tools", tools),
            ("maxBudgetUsd", max_budget.map(|b| Value::Number(b.into())).unwrap_or(Value::Null)),
        ],
        prompt,
    )
}

pub fn save_agent(layer: Layer, input: &AgentInput, project_path: Option<&str>) -> Result<PathBuf> {
    let effort = validate_effort(input.effort.as_deref())?;
    let name = slugify(&input.name);
    let file = target_dir(layer, "agents", project_path)?.join(format!("{name}.md"));
    let tools = Value::Sequence(input.tools.iter().map(|t| Value::String(t.clone())).collect());
    fs::write(&file, agent_to_markdown(&name, &input.description, input.model.as_deref(), effort.as_deref(), tools, input.max_budget_usd, &input.prompt))?;
    Ok(file)
}

pub fn save_workflow(layer: Layer, raw: &str, project_path: Option<&str>) -> Result<PathBuf> {
    let w = parse_workflow(raw)?; // readable error on invalid input
    let file = target_dir(layer, "workflows", project_path)?.join(format!("{}.yaml", w.name));
    fs::write(&file, if raw.ends_with('\n') { raw.to_string() } else { format!("{raw}\n") })?;
    Ok(file)
}

/// Delete from one editable layer; lower layers (if any) become visible again.
pub fn delete_from_layer(kind: &str, layer: Layer, name: &str, project_path: Option<&str>) -> Result<()> {
    let dir = target_dir(layer, kind, project_path)?;
    let exts: &[&str] = if kind == "agents" { &["md"] } else { &["yaml", "yml"] };
    let mut removed = false;
    for ext in exts {
        let f = dir.join(format!("{}.{ext}", slugify(name)));
        if f.exists() {
            fs::remove_file(f)?;
            removed = true;
        }
    }
    if !removed {
        bail!("{} \"{name}\" not found in {} layer", kind.trim_end_matches('s'), layer.as_str());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn md(effort: Option<&str>) -> String {
        let tools = Value::Sequence(vec![Value::String("Read".into()), Value::String("Edit".into())]);
        agent_to_markdown("dev", "Does things", Some("claude-opus-4-1"), effort, tools, Some(1.5), "Be careful.\n\nSecond.")
    }

    #[test]
    fn round_trip_with_effort() {
        let out = md(Some("high"));
        assert!(out.contains("\neffort: high\n"));
        let a = agent_from_markdown(&out, Path::new("dev.md"), Layer::Global);
        assert_eq!(a.name, "dev");
        assert_eq!(a.description, "Does things");
        assert_eq!(a.model.as_deref(), Some("claude-opus-4-1"));
        assert_eq!(a.effort.as_deref(), Some("high"));
        assert_eq!(a.tools, vec!["Read", "Edit"]);
        assert_eq!(a.max_budget_usd, Some(1.5));
        assert_eq!(a.prompt, "Be careful.\n\nSecond.");
    }

    #[test]
    fn round_trip_without_effort_matches_old_format() {
        let out = md(None);
        assert!(!out.contains("effort"));
        assert_eq!(
            out,
            "---\nname: dev\ndescription: Does things\nmodel: claude-opus-4-1\ntools:\n- Read\n- Edit\nmaxBudgetUsd: 1.5\n---\nBe careful.\n\nSecond.\n"
        );
        let a = agent_from_markdown(&out, Path::new("dev.md"), Layer::Global);
        assert_eq!(a.effort, None);
        assert_eq!(a.model.as_deref(), Some("claude-opus-4-1"));
        assert_eq!(a.max_budget_usd, Some(1.5));
    }

    #[test]
    fn unknown_effort_in_file_is_ignored() {
        let a = agent_from_markdown("---\nname: x\nmodel: sonnet\neffort: turbo\n---\nhi\n", Path::new("x.md"), Layer::Global);
        assert_eq!(a.effort, None);
        assert_eq!(a.model.as_deref(), Some("sonnet"));
        assert_eq!(a.prompt, "hi");
    }

    #[test]
    fn save_agent_rejects_bad_effort_before_writing() {
        let dir = std::env::temp_dir().join(format!("shipyard-effort-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let input = AgentInput {
            name: "bad".into(),
            description: String::new(),
            model: Some("sonnet".into()),
            effort: Some("turbo".into()),
            tools: vec![],
            max_budget_usd: None,
            prompt: "p".into(),
        };
        let err = save_agent(Layer::Project, &input, Some(dir.to_str().unwrap())).unwrap_err().to_string();
        assert!(err.contains("effort must be one of low, medium, high, xhigh, max"), "{err}");
        assert!(!dir.exists(), "nothing may be created");
    }

    #[test]
    fn builtin_agents_have_no_effort() {
        let agents = load_agents(None);
        assert!(!agents.is_empty());
        assert!(agents.values().all(|a| a.effort.is_none()));
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("shipyard-disable-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn names(m: &IndexMap<String, AgentDef>) -> Vec<String> {
        m.keys().cloned().collect()
    }

    fn fake(name: &str, source: Layer) -> AgentDef {
        AgentDef { name: name.into(), description: String::new(), model: None, effort: None, tools: vec![], max_budget_usd: None, prompt: "p".into(), source, path: String::new(), overrides: vec![], disabled: false }
    }

    fn project_at(dir: &Path) -> Project {
        Project { id: "t".into(), name: "t".into(), path: dir.display().to_string(), added_at: String::new() }
    }

    fn disabled_in(p: &Project) -> Vec<String> {
        projects::load_config(p).disabled_agents().to_vec()
    }

    #[test]
    fn disabling_a_builtin_hides_only_it_and_enabling_restores_it() {
        let dir = tmp("builtin");
        let all = load_agents(Some(dir.to_str().unwrap()));
        assert!(all.contains_key("reviewer"));
        let off = without_disabled(all.clone(), &["reviewer".to_string()]);
        assert!(!off.contains_key("reviewer"));
        assert_eq!(off.len(), all.len() - 1);
        for (n, a) in &off {
            assert_eq!(a.prompt, all[n].prompt);
            assert_eq!(a.source, all[n].source);
        }
        assert_eq!(names(&without_disabled(all.clone(), &[])), names(&all));
        let back = without_disabled(all.clone(), &[]);
        assert_eq!(back["reviewer"].source, all["reviewer"].source);
        assert_eq!(back["reviewer"].prompt, all["reviewer"].prompt);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn disabling_project_and_global_agents() {
        let dir = tmp("layers");
        fs::create_dir_all(dir.join(".orchestrator/agents")).unwrap();
        fs::write(dir.join(".orchestrator/agents/zed.md"), "---\nname: zed\n---\nhi").unwrap();
        let all = load_agents(Some(dir.to_str().unwrap()));
        assert_eq!(all["zed"].source, Layer::Project);
        assert!(!without_disabled(all, &["zed".to_string()]).contains_key("zed"));

        let mut m = IndexMap::new();
        m.insert("g".to_string(), fake("g", Layer::Global));
        m.insert("b".to_string(), fake("b", Layer::Builtin));
        let off = without_disabled(m, &["g".to_string()]);
        assert_eq!(names(&off), ["b"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn disabling_an_overridden_builtin_hides_the_name_entirely() {
        let dir = tmp("override");
        fs::create_dir_all(dir.join(".orchestrator/agents")).unwrap();
        fs::write(dir.join(".orchestrator/agents/reviewer.md"), "---\nname: reviewer\n---\nmine").unwrap();
        let all = load_agents(Some(dir.to_str().unwrap()));
        assert_eq!(all["reviewer"].source, Layer::Project);
        let off = without_disabled(all, &["reviewer".to_string()]);
        assert!(!off.contains_key("reviewer"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_without_local_definitions_uses_builtins() {
        let dir = tmp("empty-project");
        fs::create_dir_all(dir.join(".orchestrator/agents")).unwrap();
        fs::create_dir_all(dir.join(".orchestrator/workflows")).unwrap();
        let p = dir.to_str().unwrap();
        let agents = load_agents(Some(p));
        assert!(!agents.is_empty() && agents.values().all(|a| a.source != Layer::Project));
        let (wfs, _) = load_workflows(Some(p));
        assert!(!wfs.is_empty() && wfs.values().all(|w| w.source != Layer::Project));
        assert!(wfs.contains_key("feature"));
        assert!(agents.contains_key("lead"));
        assert_eq!(fs::read_dir(dir.join(".orchestrator/agents")).unwrap().count(), 0);
        assert_eq!(fs::read_dir(dir.join(".orchestrator/workflows")).unwrap().count(), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mark_disabled_flags_only_listed_names() {
        let mut m = IndexMap::new();
        m.insert("a".to_string(), fake("a", Layer::Builtin));
        m.insert("b".to_string(), fake("b", Layer::Builtin));
        let m = mark_disabled(m, &["b".to_string(), "nope".to_string()]);
        assert_eq!(m.len(), 2);
        assert!(!m["a"].disabled && m["b"].disabled);
    }

    #[test]
    fn workflow_disabled_agent_checks_agent_and_fix_agent() {
        let wf = parse_workflow("name: w\nstages:\n  - id: a\n    type: agent\n    agent: architect\n  - id: b\n    type: agent\n    agent: engineer\n    fixAgent: reviewer\n").unwrap();
        let def = WorkflowDef { name: wf.name, description: String::new(), stages: wf.stages, source: Layer::Builtin, path: String::new(), overrides: vec![], raw: String::new() };
        assert_eq!(workflow_disabled_agent(&def, &[]), None);
        assert_eq!(workflow_disabled_agent(&def, &["architect".to_string()]).as_deref(), Some("architect"));
        assert_eq!(workflow_disabled_agent(&def, &["reviewer".to_string()]).as_deref(), Some("reviewer"));
        assert_eq!(workflow_disabled_agent(&def, &["other".to_string()]), None);
    }

    #[test]
    fn set_agent_disabled_writes_idempotently_and_keeps_the_rest() {
        let dir = tmp("set");
        fs::create_dir_all(dir.join(".orchestrator")).unwrap();
        let cfg = dir.join(".orchestrator/config.yaml");
        fs::write(&cfg, "# my note\nbudgetUsd: 5\n# disabledAgents: []\n").unwrap();
        let p = project_at(&dir);

        assert_eq!(set_agent_disabled(&p, "reviewer", true).unwrap(), ["reviewer"]);
        assert_eq!(set_agent_disabled(&p, "reviewer", true).unwrap(), ["reviewer"]);
        let text = fs::read_to_string(&cfg).unwrap();
        assert!(text.contains("# my note") && text.contains("budgetUsd: 5") && text.contains("# disabledAgents: []"));
        assert_eq!(text.matches("disabledAgents: [").count(), 2, "{text}");
        assert_eq!(disabled_in(&p), ["reviewer"]);
        assert!(!load_project_agents(&p).contains_key("reviewer"));

        assert_eq!(set_agent_disabled(&p, "architect", true).unwrap(), ["reviewer", "architect"]);
        assert_eq!(set_agent_disabled(&p, "reviewer", false).unwrap(), ["architect"]);
        assert!(load_project_agents(&p).contains_key("reviewer"));

        let before = fs::read(&cfg).unwrap();
        assert_eq!(set_agent_disabled(&p, "reviewer", false).unwrap(), ["architect"]);
        assert_eq!(fs::read(&cfg).unwrap(), before, "no-op must not rewrite");

        let err = set_agent_disabled(&p, "ghost", true).unwrap_err().to_string();
        assert_eq!(err, "no agent named \"ghost\"");
        assert_eq!(fs::read(&cfg).unwrap(), before);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_agent_disabled_never_overwrites_a_broken_config() {
        let dir = tmp("broken");
        fs::create_dir_all(dir.join(".orchestrator")).unwrap();
        let cfg = dir.join(".orchestrator/config.yaml");
        fs::write(&cfg, "budgetUsd: [oops\n").unwrap();
        assert!(set_agent_disabled(&project_at(&dir), "reviewer", true).is_err());
        assert_eq!(fs::read_to_string(&cfg).unwrap(), "budgetUsd: [oops\n");
        let _ = fs::remove_dir_all(&dir);
    }
}
