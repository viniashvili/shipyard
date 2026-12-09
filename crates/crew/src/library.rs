//! Agent definitions, resolved in layers: built-in < global < project.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_yaml::Value;

use crate::error::coded;
use crate::frontmatter;
use crate::paths::{builtin_library, ensure_dir, global_library, project_orch_dir, slugify};
use crate::models::{is_effort_level, validate_effort};
use crate::projects;
use crate::settings::{self, LibraryMode};
use crate::types::{AgentDef, AgentSkill, Layer, Project, ProjectConfig};

/// Tools of an agent file without a `tools` list. `Skill` = the project's installed Claude Code skills.
const DEFAULT_TOOLS: [&str; 10] = ["Read", "Glob", "Grep", "Write", "Edit", "Bash", "Skill", "WebSearch", "WebFetch", "NotebookEdit"];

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

fn is_hidden(file: &Path) -> bool {
    let (data, _) = frontmatter::parse(&fs::read_to_string(file).unwrap_or_default());
    data.get(Value::String("hidden".into())).and_then(Value::as_bool) == Some(true)
}

/// Delete an agent for good from the user's library: built-in agents ship with the app, so this writes a
/// `hidden: true` file in the global library, which hides the agent of that name everywhere.
pub fn hide_agent(name: &str) -> Result<PathBuf> {
    let name = slugify(name);
    if name.is_empty() {
        bail!("invalid agent name");
    }
    let file = target_dir(Layer::Global, "agents", None)?.join(format!("{name}.md"));
    fs::create_dir_all(file.parent().expect("has a parent"))?;
    fs::write(&file, format!("---\nname: {name}\nhidden: true\n---\n"))?;
    Ok(file)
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
    // `skills: [a, b]`, or with sources `skills: {impeccable: pbakaus/impeccable}`.
    let skills = match get("skills") {
        Some(Value::Sequence(items)) => items.iter().filter_map(|v| as_string(Some(v))).map(|name| AgentSkill { name, source: None }).collect(),
        Some(Value::Mapping(m)) => m
            .iter()
            .filter_map(|(k, v)| Some(AgentSkill { name: as_string(Some(k))?, source: as_string(Some(v)).filter(|s| !s.trim().is_empty()) }))
            .collect(),
        Some(Value::String(s)) => s.split(',').map(|t| t.trim()).filter(|t| !t.is_empty()).map(|name| AgentSkill { name: name.into(), source: None }).collect(),
        _ => vec![],
    };
    AgentDef {
        name: as_string(get("name")).unwrap_or_else(|| stem(file)),
        description: as_string(get("description")).unwrap_or_default(),
        model: as_string(get("model")),
        // An unknown level is ignored rather than failing the load.
        effort: as_string(get("effort")).filter(|e| is_effort_level(e)),
        tools,
        skills,
        prompt: body.trim().to_string(),
        source,
        path: file.display().to_string(),
        overrides: vec![],
    }
}

/// Keep project-layer items always, and builtin/global items only when named in `enabled`.
/// `None` (legacy, unmigrated config) keeps everything. Unknown names in the list are ignored.
pub fn filter_enabled<T>(all: IndexMap<String, T>, enabled: Option<&[String]>, source: impl Fn(&T) -> Layer) -> IndexMap<String, T> {
    let Some(enabled) = enabled else { return all };
    all.into_iter().filter(|(name, item)| source(item) == Layer::Project || enabled.contains(name)).collect()
}

/// Project-aware resolution: project-layer agents plus the library agents enabled in the config.
pub fn load_project_agents(project: &Project) -> IndexMap<String, AgentDef> {
    migrate_logged(project);
    let cfg = projects::load_config(project);
    filter_enabled(load_agents(Some(&project.path)), cfg.enabled_agents.as_deref(), |a| a.source)
}

fn migrate_logged(project: &Project) {
    if let Err(e) = migrate_project(project) {
        eprintln!("[library] could not migrate {}: {e}", project.name);
    }
}

/// Pure core of the migration: the config text with `enabledAgents` filled in from everything the builtin
/// and global layers offer (minus the old `disabledAgents`) and `disabledAgents` removed. None when the
/// list is already present. Err when the YAML doesn't parse.
pub fn migrated_config(raw: &str) -> Result<Option<String>> {
    let parsed: Value = serde_yaml::from_str(raw).map_err(|e| anyhow!("invalid YAML in config.yaml: {e}"))?;
    let cfg: ProjectConfig = match parsed {
        Value::Null => ProjectConfig::default(),
        v => serde_yaml::from_value(v).map_err(|e| anyhow!("invalid setting in config.yaml: {e}"))?,
    };
    if cfg.enabled_agents.is_some() {
        return Ok(None);
    }
    let disabled = cfg.disabled_agents.clone().unwrap_or_default();
    let agents: Vec<String> = load_agents(None).into_keys().filter(|n| !disabled.contains(n)).collect();
    let out = projects::set_config_list(raw, "enabledAgents", &agents);
    Ok(Some(projects::remove_config_key(&out, "disabledAgents")))
}

/// One-time move of a legacy project config to the enabled-list model. Returns true when config.yaml
/// was rewritten. Never writes when the YAML is broken.
pub fn migrate_project(project: &Project) -> Result<bool> {
    let raw = projects::read_config_raw(project);
    let Some(new_raw) = migrated_config(&raw)? else { return Ok(false) };
    let old = serde_yaml::from_str::<Option<ProjectConfig>>(&raw).ok().flatten().unwrap_or_default();
    let project_layer = load_agents(Some(&project.path));
    for name in old.disabled_agents.iter().flatten() {
        if project_layer.get(name).is_some_and(|a| a.source == Layer::Project) {
            eprintln!("[library] {}: agent \"{name}\" was disabled, but project definitions are always on now", project.name);
        }
    }
    projects::save_config_raw(project, &new_raw)?;
    Ok(true)
}

/// Built-in agents shown in the starter mode.
pub const STARTER_AGENTS: [&str; 6] = ["product-manager", "architect", "designer", "engineer", "reviewer", "tester"];

/// Built-in agent names visible in `mode`, computed from the bundled files.
pub fn visible_builtins(mode: LibraryMode) -> HashSet<String> {
    let all = list_files(&builtin_library().join("agents"), &[".md"]).iter().filter_map(|f| parse_agent(f, Layer::Builtin).ok().map(|a| a.name)).collect::<Vec<_>>();
    match mode {
        LibraryMode::Full => all.into_iter().collect(),
        LibraryMode::Empty => HashSet::new(),
        LibraryMode::Starter => all.into_iter().filter(|n| STARTER_AGENTS.contains(&n.as_str())).collect(),
    }
}

pub fn load_agents(project_path: Option<&str>) -> IndexMap<String, AgentDef> {
    load_agents_in(project_path, settings::library_mode())
}

/// Hidden built-ins are skipped while reading the built-in layer; global and project definitions are
/// never filtered. Nothing on disk changes.
pub fn load_agents_in(project_path: Option<&str>, mode: LibraryMode) -> IndexMap<String, AgentDef> {
    let visible = (mode != LibraryMode::Full).then(|| visible_builtins(mode));
    let mut out: IndexMap<String, AgentDef> = IndexMap::new();
    for (layer, dir) in layer_dirs(project_path) {
        for file in list_files(&dir.join("agents"), &[".md"]) {
            match parse_agent(&file, layer) {
                // A `hidden: true` file deletes the agent of that name, including a built-in one.
                Ok(a) if is_hidden(&file) => {
                    out.shift_remove(&a.name);
                }
                Ok(mut a) => {
                    if layer == Layer::Builtin && visible.as_ref().is_some_and(|v| !v.contains(&a.name)) {
                        continue;
                    }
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
    #[serde(default)]
    pub skills: Vec<AgentSkill>,
    pub prompt: String,
}

pub fn agent_to_markdown(name: &str, description: &str, model: Option<&str>, effort: Option<&str>, tools: Value, skills: &[AgentSkill], prompt: &str) -> String {
    frontmatter::stringify(
        vec![
            ("name", Value::String(name.into())),
            ("description", Value::String(description.into())),
            ("model", model.map(|m| Value::String(m.into())).unwrap_or(Value::Null)),
            ("effort", effort.map(|e| Value::String(e.into())).unwrap_or(Value::Null)),
            ("tools", tools),
            ("skills", skills_value(skills)),
        ],
        prompt,
    )
}

/// A plain list when no skill has a source, else a name → source map (sourceless ones map to null).
fn skills_value(skills: &[AgentSkill]) -> Value {
    if skills.is_empty() {
        return Value::Null;
    }
    if skills.iter().all(|s| s.source.is_none()) {
        return Value::Sequence(skills.iter().map(|s| Value::String(s.name.clone())).collect());
    }
    Value::Mapping(skills.iter().map(|s| (Value::String(s.name.clone()), s.source.clone().map(Value::String).unwrap_or(Value::Null))).collect())
}

pub fn save_agent(layer: Layer, input: &AgentInput, project_path: Option<&str>) -> Result<PathBuf> {
    let effort = validate_effort(input.effort.as_deref())?;
    let name = slugify(&input.name);
    let file = target_dir(layer, "agents", project_path)?.join(format!("{name}.md"));
    let tools = Value::Sequence(input.tools.iter().map(|t| Value::String(t.clone())).collect());
    fs::write(&file, agent_to_markdown(&name, &input.description, input.model.as_deref(), effort.as_deref(), tools, &input.skills, &input.prompt))?;
    Ok(file)
}

/// Delete from one editable layer; lower layers (if any) become visible again.
pub fn delete_from_layer(kind: &str, layer: Layer, name: &str, project_path: Option<&str>) -> Result<()> {
    let dir = target_dir(layer, kind, project_path)?;
    let f = dir.join(format!("{}.md", slugify(name)));
    if f.exists() {
        fs::remove_file(f)?;
    } else {
        bail!("{} \"{name}\" not found in {} layer", kind.trim_end_matches('s'), layer.as_str());
    }
    Ok(())
}

/// Model for `agent`: run override > project models[agent] > settings models[agent] > the agent's own model
/// > settings defaultModel > sonnet.
pub fn resolve_model(
    run_override: Option<&str>,
    project: Option<&IndexMap<String, String>>,
    settings: &IndexMap<String, String>,
    agent: &str,
    agent_model: Option<&str>,
    fallback: Option<&str>,
) -> String {
    run_override
        .or_else(|| project.and_then(|m| m.get(agent)).map(String::as_str))
        .or_else(|| settings.get(agent).map(String::as_str))
        .or(agent_model)
        .or(fallback)
        .unwrap_or("sonnet")
        .to_string()
}

/// What each library mode enables, for the Settings page: {empty|starter|full: {agents}}, names sorted.
pub fn mode_preview() -> serde_json::Value {
    let mut out = serde_json::Map::new();
    for mode in [LibraryMode::Empty, LibraryMode::Starter, LibraryMode::Full] {
        let mut agents: Vec<String> = visible_builtins(mode).into_iter().collect();
        agents.sort();
        out.insert(mode.as_str().to_string(), serde_json::json!({"agents": agents}));
    }
    serde_json::Value::Object(out)
}

/// (library names, project-layer names) of the agents.
fn agent_names(project: &Project) -> (Vec<String>, Vec<String>) {
    (
        load_agents(None).into_keys().collect(),
        load_agents(Some(&project.path)).into_values().filter(|a| a.source == Layer::Project).map(|a| a.name).collect(),
    )
}

/// Enable (`enabled`) or un-enable library agents for the project by writing config.yaml.
/// All names are validated before anything is written; idempotent; project-layer names are a no-op;
/// definition files are never touched. Returns the new list.
pub fn set_enabled(project: &Project, names: &[String], enabled: bool) -> Result<Vec<String>> {
    if names.is_empty() {
        return Err(coded("BAD_REQUEST", "no agent names given"));
    }
    migrate_project(project)?;
    let raw = projects::read_config_raw(project);
    let cfg: ProjectConfig = serde_yaml::from_str::<Option<ProjectConfig>>(&raw).map_err(|e| anyhow!("invalid YAML in config.yaml: {e}"))?.unwrap_or_default();
    let current = cfg.enabled_agents.unwrap_or_default();
    let (library, project_layer) = agent_names(project);
    for n in names {
        let known = library.contains(n) || project_layer.contains(n) || (!enabled && current.contains(n));
        if !known {
            return Err(coded("BAD_REQUEST", format!("no agent named \"{n}\" in the library")));
        }
    }
    let mut list = current.clone();
    for n in names {
        if enabled {
            if library.contains(n) && !list.contains(n) {
                list.push(n.clone());
            }
        } else {
            list.retain(|x| x != n);
        }
    }
    if list != current {
        projects::save_config_raw(project, &projects::set_config_list(&raw, "enabledAgents", &list))?;
    }
    Ok(list)
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CatalogItem {
    pub name: String,
    pub description: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub source: Layer,
    pub added: bool,
}

/// Every builtin/global agent, flagged with whether the project has it.
pub fn catalog(project: &Project) -> Vec<CatalogItem> {
    migrate_logged(project);
    let enabled = projects::load_config(project).enabled_agents.unwrap_or_default();
    let (_, project_layer) = agent_names(project);
    let added = |name: &str| enabled.iter().any(|n| n == name) || project_layer.iter().any(|n| n == name);
    load_agents(None)
        .into_values()
        .map(|a| CatalogItem { added: added(&a.name), name: a.name, description: a.description, model: a.model, effort: a.effort, source: a.source })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn md(effort: Option<&str>) -> String {
        let tools = Value::Sequence(vec![Value::String("Read".into()), Value::String("Edit".into())]);
        agent_to_markdown("dev", "Does things", Some("claude-opus-4-1"), effort, tools, &[], "Be careful.\n\nSecond.")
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
        assert_eq!(a.prompt, "Be careful.\n\nSecond.");
    }

    #[test]
    fn skills_round_trip_as_a_list_or_with_sources() {
        let tools = Value::Sequence(vec![]);
        let plain = [AgentSkill { name: "polish".into(), source: None }];
        let out = agent_to_markdown("d", "", None, None, tools.clone(), &plain, "p");
        assert!(out.contains("skills:\n- polish\n"), "{out}");
        assert_eq!(agent_from_markdown(&out, Path::new("d.md"), Layer::Global).skills, plain);
        let sourced = [AgentSkill { name: "impeccable".into(), source: Some("pbakaus/impeccable".into()) }, AgentSkill { name: "polish".into(), source: None }];
        let out = agent_to_markdown("d", "", None, None, tools, &sourced, "p");
        assert!(out.contains("skills:\n  impeccable: pbakaus/impeccable\n  polish: null\n"), "{out}");
        assert_eq!(agent_from_markdown(&out, Path::new("d.md"), Layer::Global).skills, sourced);
        assert!(agent_from_markdown("---\nname: d\n---\np", Path::new("d.md"), Layer::Global).skills.is_empty());
    }

    #[test]
    fn builtin_designer_uses_impeccable() {
        let d = load_agents_in(None, LibraryMode::Full).swap_remove("designer").unwrap();
        assert_eq!(d.skills, [AgentSkill { name: "impeccable".into(), source: Some("pbakaus/impeccable".into()) }]);
    }

    #[test]
    fn round_trip_without_effort_matches_old_format() {
        let out = md(None);
        assert!(!out.contains("effort"));
        assert_eq!(
            out,
            "---\nname: dev\ndescription: Does things\nmodel: claude-opus-4-1\ntools:\n- Read\n- Edit\n---\nBe careful.\n\nSecond.\n"
        );
        let a = agent_from_markdown(&out, Path::new("dev.md"), Layer::Global);
        assert_eq!(a.effort, None);
        assert_eq!(a.model.as_deref(), Some("claude-opus-4-1"));
    }

    #[test]
    fn old_agent_file_with_max_budget_still_loads_and_is_not_written_back() {
        let raw = "---\nname: dev\ndescription: Does things\nmodel: sonnet\ntools:\n- Read\nmaxBudgetUsd: 1.5\n---\nBe careful.\n";
        let a = agent_from_markdown(raw, Path::new("dev.md"), Layer::Global);
        assert_eq!(a.name, "dev");
        assert_eq!(a.tools, vec!["Read"]);
        assert_eq!(a.prompt, "Be careful.");
        let tools = Value::Sequence(vec![Value::String("Read".into())]);
        let out = agent_to_markdown(&a.name, &a.description, a.model.as_deref(), a.effort.as_deref(), tools, &a.skills, &a.prompt);
        assert!(!out.contains("maxBudgetUsd"));
        assert!(!md(Some("high")).contains("maxBudgetUsd"));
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
            skills: vec![],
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
        // only the bundled layer: the machine's global library may legitimately set effort
        assert!(agents.values().filter(|a| a.source == Layer::Builtin).all(|a| a.effort.is_none()));
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("shipyard-disable-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn names<T>(m: &IndexMap<String, T>) -> Vec<String> {
        m.keys().cloned().collect()
    }

    fn fake(name: &str, source: Layer) -> AgentDef {
        AgentDef { name: name.into(), description: String::new(), model: None, effort: None, tools: vec![], skills: vec![], prompt: "p".into(), source, path: String::new(), overrides: vec![] }
    }

    fn project_at(dir: &Path) -> Project {
        Project { id: "t".into(), name: "t".into(), path: dir.display().to_string(), added_at: String::new() }
    }

    fn project_with_config(tag: &str, config: &str) -> (PathBuf, Project) {
        let dir = tmp(tag);
        fs::create_dir_all(dir.join(".orchestrator")).unwrap();
        fs::write(dir.join(".orchestrator/config.yaml"), config).unwrap();
        let p = project_at(&dir);
        (dir, p)
    }

    fn cfg_path(dir: &Path) -> PathBuf {
        dir.join(".orchestrator/config.yaml")
    }

    fn lib_hash() -> String {
        let mut files = vec![];
        files.extend(list_files(&builtin_library().join("agents"), &["md"]));
        let mut all = String::new();
        for f in files {
            all.push_str(&f.display().to_string());
            all.push_str(&fs::read_to_string(f).unwrap());
        }
        sha1_smol::Sha1::from(&all).digest().to_string()
    }

    const LEGACY: &str = "# my note\nbudgetUsd: 5\ndisabledAgents: [reviewer]\n# trailing comment\nmodels: {}\n";

    #[test]
    fn filter_enabled_cases() {
        let mut m = IndexMap::new();
        m.insert("p".to_string(), fake("p", Layer::Project));
        m.insert("a".to_string(), fake("a", Layer::Builtin));
        m.insert("b".to_string(), fake("b", Layer::Global));
        let src = |a: &AgentDef| a.source;
        assert_eq!(names(&filter_enabled(m.clone(), None, src)), ["p", "a", "b"]);
        assert_eq!(names(&filter_enabled(m.clone(), Some(&[]), src)), ["p"]);
        assert_eq!(names(&filter_enabled(m.clone(), Some(&["b".to_string(), "ghost".to_string()]), src)), ["p", "b"]);
    }

    #[test]
    fn fresh_config_resolves_to_nothing() {
        let (dir, p) = project_with_config("fresh", projects::DEFAULT_CONFIG_YAML);
        assert!(load_project_agents(&p).is_empty());
        assert_eq!(fs::read_to_string(cfg_path(&dir)).unwrap(), projects::DEFAULT_CONFIG_YAML, "no migration write");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_model_precedence() {
        let map = |k: &str, v: &str| IndexMap::from([(k.to_string(), v.to_string())]);
        let (proj, sett) = (map("eng", "opus"), map("eng", "haiku"));
        assert_eq!(resolve_model(Some("x"), Some(&proj), &sett, "eng", Some("sonnet"), None), "x");
        assert_eq!(resolve_model(None, Some(&proj), &sett, "eng", Some("sonnet"), None), "opus");
        assert_eq!(resolve_model(None, None, &sett, "eng", Some("sonnet"), None), "haiku");
        assert_eq!(resolve_model(None, Some(&proj), &sett, "other", Some("fable"), None), "fable");
        assert_eq!(resolve_model(None, None, &IndexMap::new(), "other", None, None), "sonnet");
        assert_eq!(resolve_model(None, None, &IndexMap::new(), "other", None, Some("haiku")), "haiku");
        // The fallback never beats an agent's own model or any explicit setting.
        assert_eq!(resolve_model(None, None, &IndexMap::new(), "other", Some("opus"), Some("haiku")), "opus");
        assert_eq!(resolve_model(None, None, &sett, "eng", None, Some("opus")), "haiku");
    }

    #[test]
    fn mode_preview_lists_what_each_mode_enables() {
        let v = mode_preview();
        assert_eq!(v["empty"], serde_json::json!({"agents": []}));
        let mut starter = STARTER_AGENTS.to_vec();
        starter.sort();
        assert_eq!(v["starter"]["agents"], serde_json::json!(starter));
        for mode in ["empty", "starter", "full"] {
            for n in v[mode]["agents"].as_array().unwrap() {
                assert!(!["lead", "harbormaster", "orchestrator"].contains(&n.as_str().unwrap()), "{mode} {n}");
            }
        }
        assert_eq!(v["full"]["agents"].as_array().unwrap().len(), list_files(&builtin_library().join("agents"), &[".md"]).len());
    }

    #[test]
    fn a_hidden_file_deletes_the_agent_including_a_builtin() {
        let (dir, _) = project_with_config("hidden", "enabledAgents: [architect]\n");
        let path = dir.display().to_string();
        assert!(load_agents_in(Some(&path), LibraryMode::Full).contains_key("architect"));
        fs::create_dir_all(dir.join(".orchestrator/agents")).unwrap();
        fs::write(dir.join(".orchestrator/agents/architect.md"), "---\nname: architect\nhidden: true\n---\n").unwrap();
        assert!(!load_agents_in(Some(&path), LibraryMode::Full).contains_key("architect"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_layer_is_always_on_and_overrides_library() {
        let (dir, p) = project_with_config("layer", "enabledAgents: [reviewer]\n");
        fs::create_dir_all(dir.join(".orchestrator/agents")).unwrap();
        fs::write(dir.join(".orchestrator/agents/zed.md"), "---\nname: zed\n---\nhi").unwrap();
        fs::write(dir.join(".orchestrator/agents/reviewer.md"), "---\nname: reviewer\n---\nmine").unwrap();
        let agents = load_project_agents(&p);
        assert_eq!(names(&agents), ["reviewer", "zed"]);
        assert_eq!(agents.len(), 2);
        assert_eq!(agents["reviewer"].source, Layer::Project);
        assert_eq!(agents["reviewer"].prompt, "mine");
        assert_eq!(agents["zed"].source, Layer::Project);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn enabled_library_agents_resolve_and_unknown_names_are_ignored() {
        let (dir, p) = project_with_config("enabled", "enabledAgents: [engineer, ghost]\n");
        assert_eq!(names(&load_project_agents(&p)), ["engineer"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn migration_enables_what_resolved_before_and_drops_disabled_agents() {
        let (dir, p) = project_with_config("migrate", LEGACY);
        let mut before = names(&load_agents(Some(&p.path)));
        before.retain(|n| n != "reviewer");
        assert!(migrate_project(&p).unwrap());
        let text = fs::read_to_string(cfg_path(&dir)).unwrap();
        assert!(!text.contains("disabledAgents"), "{text}");
        assert!(text.contains("# my note") && text.contains("# trailing comment") && text.contains("budgetUsd: 5") && text.contains("models: {}"));
        assert_eq!(names(&load_project_agents(&p)), before);
        assert!(!migrate_project(&p).unwrap());
        assert_eq!(fs::read_to_string(cfg_path(&dir)).unwrap(), text, "second run is a no-op");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn migration_handles_block_style_disabled_agents() {
        let (dir, p) = project_with_config("block", "budgetUsd: 5\ndisabledAgents:\n  - reviewer\n  - architect\n# end\n");
        assert!(migrate_project(&p).unwrap());
        let agents = load_project_agents(&p);
        assert!(!agents.contains_key("reviewer") && !agents.contains_key("architect") && agents.contains_key("engineer"));
        let text = fs::read_to_string(cfg_path(&dir)).unwrap();
        assert!(!text.contains("disabledAgents") && !text.contains("- reviewer") && text.contains("# end"), "{text}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn migration_never_touches_broken_yaml() {
        let (dir, p) = project_with_config("broken", "budgetUsd: [oops\n");
        assert!(migrate_project(&p).is_err());
        assert_eq!(fs::read_to_string(cfg_path(&dir)).unwrap(), "budgetUsd: [oops\n");
        assert!(migrated_config("budgetUsd: [oops\n").is_err());
        // Resolution falls back to keeping everything.
        assert!(load_project_agents(&p).contains_key("engineer"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn migrated_config_is_none_when_lists_exist() {
        assert_eq!(migrated_config(projects::DEFAULT_CONFIG_YAML).unwrap(), None);
        assert_eq!(migrated_config("enabledAgents: []\n").unwrap(), None);
        assert!(migrated_config("models: {}\n").unwrap().unwrap().contains("enabledAgents: ["));
    }

    #[test]
    fn set_enabled_adds_many_removes_and_is_idempotent() {
        let (dir, p) = project_with_config("set", "# note\nenabledAgents: []\nbudgetUsd: 5\n");
        let before_lib = lib_hash();
        let two = vec!["engineer".to_string(), "reviewer".to_string()];
        assert_eq!(set_enabled(&p, &two, true).unwrap(), two);
        let text = fs::read(cfg_path(&dir)).unwrap();
        assert_eq!(set_enabled(&p, &two, true).unwrap(), two);
        assert_eq!(fs::read(cfg_path(&dir)).unwrap(), text, "re-add must not rewrite");
        assert_eq!(names(&load_project_agents(&p)), ["engineer", "reviewer"]);
        assert_eq!(set_enabled(&p, &["engineer".to_string()], false).unwrap(), ["reviewer"]);
        let s = fs::read_to_string(cfg_path(&dir)).unwrap();
        assert!(s.contains("# note") && s.contains("budgetUsd: 5"));
        assert_eq!(lib_hash(), before_lib, "builtin library untouched");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_enabled_rejects_unknown_and_empty_without_writing() {
        let (dir, p) = project_with_config("setbad", "enabledAgents: []\n");
        let before = fs::read(cfg_path(&dir)).unwrap();
        let err = set_enabled(&p, &["engineer".to_string(), "ghost".to_string()], true).unwrap_err();
        assert_eq!(err.to_string(), "no agent named \"ghost\" in the library");
        assert_eq!(err.downcast_ref::<crate::error::Coded>().unwrap().code, "BAD_REQUEST");
        assert!(set_enabled(&p, &[], true).is_err());
        assert_eq!(fs::read(cfg_path(&dir)).unwrap(), before);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_enabled_on_a_project_layer_name_is_a_noop_and_keeps_the_file() {
        let (dir, p) = project_with_config("setproj", "enabledAgents: []\n");
        fs::create_dir_all(dir.join(".orchestrator/agents")).unwrap();
        let file = dir.join(".orchestrator/agents/zed.md");
        fs::write(&file, "---\nname: zed\n---\nhi").unwrap();
        let before = fs::read(cfg_path(&dir)).unwrap();
        assert!(set_enabled(&p, &["zed".to_string()], true).unwrap().is_empty());
        assert!(set_enabled(&p, &["zed".to_string()], false).unwrap().is_empty());
        assert_eq!(fs::read(cfg_path(&dir)).unwrap(), before);
        assert!(file.exists());
        assert!(load_project_agents(&p).contains_key("zed"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_enabled_never_overwrites_a_broken_config() {
        let (dir, p) = project_with_config("setbroken", "budgetUsd: [oops\n");
        assert!(set_enabled(&p, &["engineer".to_string()], true).is_err());
        assert_eq!(fs::read_to_string(cfg_path(&dir)).unwrap(), "budgetUsd: [oops\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn catalog_flags_added_items() {
        let (dir, p) = project_with_config("catalog", "enabledAgents: [engineer]\n");
        fs::create_dir_all(dir.join(".orchestrator/agents")).unwrap();
        fs::write(dir.join(".orchestrator/agents/architect.md"), "---\nname: architect\n---\nmine").unwrap();
        let agents = catalog(&p);
        let added = |n: &str| agents.iter().find(|a| a.name == n).unwrap().added;
        assert!(added("engineer") && added("architect") && !added("reviewer"));
        assert!(agents.iter().all(|a| a.source != Layer::Project));
        let json = serde_json::to_value(&agents[0]).unwrap();
        assert!(json.get("added").is_some() && json.get("source").is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    fn dir_hash(dir: &Path) -> String {
        fn walk(d: &Path, out: &mut Vec<PathBuf>) {
            let Ok(rd) = fs::read_dir(d) else { return };
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() { walk(&p, out) } else { out.push(p) }
            }
        }
        let mut files = vec![];
        walk(dir, &mut files);
        files.sort();
        let mut h = sha1_smol::Sha1::new();
        for f in files {
            h.update(f.display().to_string().as_bytes());
            h.update(&fs::read(&f).unwrap());
        }
        h.digest().to_string()
    }

    fn builtin_names<T>(m: &IndexMap<String, T>, src: impl Fn(&T) -> Layer) -> HashSet<String> {
        m.iter().filter(|(_, v)| src(v) == Layer::Builtin).map(|(k, _)| k.clone()).collect()
    }

    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn modes_filter_builtins() {
        let full = load_agents_in(None, LibraryMode::Full);
        assert_eq!(builtin_names(&full, |a| a.source).len(), list_files(&builtin_library().join("agents"), &[".md"]).len());
        let starter = load_agents_in(None, LibraryMode::Starter);
        assert_eq!(builtin_names(&starter, |a| a.source), set(&STARTER_AGENTS));
        assert!(builtin_names(&load_agents_in(None, LibraryMode::Empty), |a| a.source).is_empty());
    }

    #[test]
    fn user_layers_are_present_in_every_mode() {
        let (dir, p) = project_with_config("usermodes", "enabledAgents: []\n");
        fs::create_dir_all(dir.join(".orchestrator/agents")).unwrap();
        fs::write(dir.join(".orchestrator/agents/zed.md"), "---\nname: zed\n---\nhi").unwrap();
        for mode in [LibraryMode::Full, LibraryMode::Starter, LibraryMode::Empty] {
            assert!(load_agents_in(Some(&p.path), mode).contains_key("zed"), "{mode:?}");
        }
        // switching is immediate
        assert!(settings::with_mode(LibraryMode::Empty, || !load_agents(None).contains_key("engineer")));
        assert!(load_agents(None).contains_key("engineer"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn system_agents_never_listed_and_user_files_are_ordinary_agents() {
        let (dir, p) = project_with_config("sysnames", "enabledAgents: []\n");
        for mode in [LibraryMode::Full, LibraryMode::Starter, LibraryMode::Empty] {
            for loaded in [load_agents_in(Some(&p.path), mode), load_agents_in(None, mode)] {
                for n in ["lead", "harbormaster", "pilot"] {
                    assert!(!loaded.contains_key(n), "{mode:?} {n}");
                }
            }
        }
        assert!(builtin_names(&load_agents_in(None, LibraryMode::Empty), |a| a.source).is_empty());
        fs::create_dir_all(dir.join(".orchestrator/agents")).unwrap();
        for n in ["lead", "harbormaster", "pilot"] {
            fs::write(dir.join(format!(".orchestrator/agents/{n}.md")), format!("---\nname: {n}\n---\nmine")).unwrap();
        }
        for mode in [LibraryMode::Full, LibraryMode::Starter, LibraryMode::Empty] {
            let loaded = load_agents_in(Some(&p.path), mode);
            for n in ["lead", "harbormaster", "pilot"] {
                assert_eq!((loaded[n].source, loaded[n].prompt.as_str()), (Layer::Project, "mine"), "{mode:?} {n}");
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mode_changes_never_touch_files() {
        let (dir, p) = project_with_config("hash", "enabledAgents: [lead]\n");
        let (lib_before, proj_before) = (dir_hash(&builtin_library()), dir_hash(&dir.join(".orchestrator")));
        let home = std::env::temp_dir().join(format!("shipyard-settings-hash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).unwrap();
        for mode in [LibraryMode::Full, LibraryMode::Starter, LibraryMode::Empty, LibraryMode::Starter] {
            settings::update_in(&home, &serde_json::json!({"libraryMode": mode.as_str()})).unwrap();
            settings::reset_in(&home).unwrap();
            let _ = load_agents_in(Some(&p.path), mode);
        }
        let migrated = std::env::temp_dir().join(format!("shipyard-settings-hash2-{}", std::process::id()));
        let _ = fs::remove_dir_all(&migrated);
        fs::create_dir_all(&migrated).unwrap();
        fs::write(migrated.join("projects.json"), "[]").unwrap();
        settings::resolve_in(&migrated);
        assert_eq!(dir_hash(&builtin_library()), lib_before);
        assert_eq!(dir_hash(&dir.join(".orchestrator")), proj_before);
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&home);
        let _ = fs::remove_dir_all(&migrated);
    }

}
