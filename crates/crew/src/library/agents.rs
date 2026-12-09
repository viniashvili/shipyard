//! Agent files: loading them layer by layer, saving, hiding and the markdown format.

use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};
use indexmap::IndexMap;
use serde::Deserialize;
use serde_yaml::Value;

use super::config::migrate_logged;
use crate::frontmatter;
use crate::fsutil;
use crate::models::{is_effort_level, validate_effort};
use crate::paths::{builtin_library, ensure_dir, global_library, project_orch_dir, slugify};
use crate::projects;
use crate::types::{AgentDef, AgentSkill, Layer, Project};

/// Tools of an agent file without a `tools` list. `Skill` = the project's installed Claude Code skills.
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

fn layer_dirs(project_path: Option<&str>) -> Vec<(Layer, PathBuf)> {
    let mut dirs = vec![
        (Layer::Builtin, builtin_library()),
        (Layer::Global, global_library()),
    ];
    if let Some(p) = project_path {
        dirs.push((Layer::Project, project_orch_dir(p)));
    }
    dirs
}

pub(super) fn list_files(dir: &Path, exts: &[&str]) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| exts.iter().any(|e| n.ends_with(e)))
        })
        .collect();
    files.sort();
    files
}

fn stem(p: &Path) -> String {
    p.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_string()
}

fn is_hidden(src: &str) -> bool {
    let (data, _) = frontmatter::parse(src);
    data.get(Value::String("hidden".into()))
        .and_then(Value::as_bool)
        == Some(true)
}

/// Delete an agent for good from the user's library: built-in agents ship with the app, so this writes a
/// `hidden: true` file in the global library, which hides the agent of that name everywhere.
pub fn hide_agent(name: &str) -> Result<PathBuf> {
    let name = slugify(name);
    if name.is_empty() {
        bail!("invalid agent name");
    }
    let file = target_dir(Layer::Global, "agents", None)?.join(format!("{name}.md"));
    fsutil::write_atomic(
        &file,
        format!("---\nname: {name}\nhidden: true\n---\n").as_bytes(),
    )?;
    Ok(file)
}

pub(super) fn agent_from_markdown(src: &str, file: &Path, source: Layer) -> AgentDef {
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
        Some(Value::String(s)) => s
            .split(',')
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect(),
        _ => DEFAULT_TOOLS.iter().map(|s| s.to_string()).collect(),
    };
    // `skills: [a, b]`, or with sources `skills: {impeccable: pbakaus/impeccable}`.
    let skills = match get("skills") {
        Some(Value::Sequence(items)) => items
            .iter()
            .filter_map(|v| as_string(Some(v)))
            .map(|name| AgentSkill { name, source: None })
            .collect(),
        Some(Value::Mapping(m)) => m
            .iter()
            .filter_map(|(k, v)| {
                Some(AgentSkill {
                    name: as_string(Some(k))?,
                    source: as_string(Some(v)).filter(|s| !s.trim().is_empty()),
                })
            })
            .collect(),
        Some(Value::String(s)) => s
            .split(',')
            .map(|t| t.trim())
            .filter(|t| !t.is_empty())
            .map(|name| AgentSkill {
                name: name.into(),
                source: None,
            })
            .collect(),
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
        group: as_string(get("group"))
            .map(|g| g.trim().to_string())
            .filter(|g| !g.is_empty()),
        prompt: body.trim().to_string(),
        source,
        path: file.display().to_string(),
        overrides: vec![],
    }
}

/// Keep project-layer items always, and builtin/global items only when named in `enabled`.
/// `None` (legacy, unmigrated config) keeps everything. Unknown names in the list are ignored.
pub fn filter_enabled<T>(
    all: IndexMap<String, T>,
    enabled: Option<&[String]>,
    source: impl Fn(&T) -> Layer,
) -> IndexMap<String, T> {
    let Some(enabled) = enabled else { return all };
    all.into_iter()
        .filter(|(name, item)| source(item) == Layer::Project || enabled.contains(name))
        .collect()
}

/// Project-aware resolution: project-layer agents plus the library agents enabled in the config.
pub fn load_project_agents(project: &Project) -> IndexMap<String, AgentDef> {
    migrate_logged(project);
    let cfg = projects::load_config(project);
    filter_enabled(
        load_agents(Some(&project.path)),
        cfg.enabled_agents.as_deref(),
        |a| a.source,
    )
}

/// The built-in groups, in the order they are shown. Agents of other groups follow, then ungrouped ones.
pub const GROUPS: [&str; 6] = [
    "Engineering",
    "Product & design",
    "Quality",
    "Leadership",
    "C-level",
    "Marketing & growth",
];

/// Groups whose agents a new project starts with.
pub const DEFAULT_GROUPS: [&str; 3] = ["Engineering", "Product & design", "Quality"];

/// Library agents of the default groups: what a new project starts with.
pub fn default_agents() -> Vec<String> {
    load_agents(None)
        .into_values()
        .filter(|a| {
            a.group
                .as_deref()
                .is_some_and(|g| DEFAULT_GROUPS.contains(&g))
        })
        .map(|a| a.name)
        .collect()
}

/// Every agent of the layers, later layers overriding earlier ones by name. A `hidden: true` file hides the
/// agent of that name in lower layers.
pub fn load_agents(project_path: Option<&str>) -> IndexMap<String, AgentDef> {
    let mut out: IndexMap<String, AgentDef> = IndexMap::new();
    for (layer, dir) in layer_dirs(project_path) {
        for file in list_files(&dir.join("agents"), &[".md"]) {
            let Some(src) = fsutil::read_text(&file) else {
                eprintln!("[library] skipping agent {}: unreadable", file.display());
                continue;
            };
            let mut a = agent_from_markdown(&src, &file, layer);
            // A `hidden: true` file deletes the agent of that name, including a built-in one.
            if is_hidden(&src) {
                out.shift_remove(&a.name);
                continue;
            }
            if let Some(prev) = out.get(&a.name) {
                a.overrides = prev.overrides.clone();
                a.overrides.push(prev.source);
            }
            out.insert(a.name.clone(), a);
        }
    }
    out
}

fn target_dir(layer: Layer, kind: &str, project_path: Option<&str>) -> Result<PathBuf> {
    let dir = match layer {
        Layer::Project => {
            project_orch_dir(project_path.ok_or_else(|| anyhow!("project layer needs a project"))?)
                .join(kind)
        }
        Layer::Global => global_library().join(kind),
        Layer::Builtin => bail!("built-in definitions are read-only"),
    };
    ensure_dir(&dir)?;
    Ok(dir)
}

/// An agent as the API receives it for saving.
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
    #[serde(default)]
    pub group: Option<String>,
    pub prompt: String,
}

/// The agent file text: front matter (empty values dropped) plus the prompt as body.
#[allow(clippy::too_many_arguments)]
pub fn agent_to_markdown(
    name: &str,
    description: &str,
    group: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
    tools: Value,
    skills: &[AgentSkill],
    prompt: &str,
) -> String {
    frontmatter::stringify(
        vec![
            ("name", Value::String(name.into())),
            ("description", Value::String(description.into())),
            (
                "group",
                group
                    .map(|g| Value::String(g.into()))
                    .unwrap_or(Value::Null),
            ),
            (
                "model",
                model
                    .map(|m| Value::String(m.into()))
                    .unwrap_or(Value::Null),
            ),
            (
                "effort",
                effort
                    .map(|e| Value::String(e.into()))
                    .unwrap_or(Value::Null),
            ),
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
        return Value::Sequence(
            skills
                .iter()
                .map(|s| Value::String(s.name.clone()))
                .collect(),
        );
    }
    Value::Mapping(
        skills
            .iter()
            .map(|s| {
                (
                    Value::String(s.name.clone()),
                    s.source.clone().map(Value::String).unwrap_or(Value::Null),
                )
            })
            .collect(),
    )
}

/// Write an agent file into an editable layer; returns its path. Validates the effort before touching disk.
pub fn save_agent(layer: Layer, input: &AgentInput, project_path: Option<&str>) -> Result<PathBuf> {
    let effort = validate_effort(input.effort.as_deref())?;
    let name = slugify(&input.name);
    let file = target_dir(layer, "agents", project_path)?.join(format!("{name}.md"));
    let tools = Value::Sequence(
        input
            .tools
            .iter()
            .filter(|t| *t != "Skill")
            .map(|t| Value::String(t.clone()))
            .collect(),
    );
    let md = agent_to_markdown(
        &name,
        &input.description,
        input.group.as_deref(),
        input.model.as_deref(),
        effort.as_deref(),
        tools,
        &input.skills,
        &input.prompt,
    );
    fsutil::write_atomic(&file, md.as_bytes())?;
    Ok(file)
}

/// Delete from one editable layer; lower layers (if any) become visible again.
pub fn delete_from_layer(
    kind: &str,
    layer: Layer,
    name: &str,
    project_path: Option<&str>,
) -> Result<()> {
    let dir = target_dir(layer, kind, project_path)?;
    let f = dir.join(format!("{}.md", slugify(name)));
    if f.exists() {
        fsutil::remove_path(&f)?;
    } else {
        bail!(
            "{} \"{name}\" not found in {} layer",
            kind.trim_end_matches('s'),
            layer.as_str()
        );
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

/// (library names, project-layer names) of the agents.
pub(super) fn agent_names(project: &Project) -> (Vec<String>, Vec<String>) {
    (
        load_agents(None).into_keys().collect(),
        load_agents(Some(&project.path))
            .into_values()
            .filter(|a| a.source == Layer::Project)
            .map(|a| a.name)
            .collect(),
    )
}
