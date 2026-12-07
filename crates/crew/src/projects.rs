//! Registered projects and their `.orchestrator/config.yaml`.

use std::fs;
use std::path::Path;

use anyhow::{Result, anyhow, bail};
use serde_yaml::Value;

use crate::error::coded;
use crate::git;
use crate::paths::{ensure_dir, expand_home, now, project_orch_dir, projects_file, read_json, slugify, write_json};
use crate::types::{Project, ProjectConfig};

pub const DEFAULT_CONFIG_YAML: &str = r#"# Shipyard — per-project settings.
# Agents and workflows placed in .orchestrator/agents and .orchestrator/workflows
# override the global and built-in ones with the same name, for this project only.

# Facts every agent should know about this project (stack, conventions, gotchas).
context: |

# Command agents should use to run the test suite (optional).
testCommand:

# Workflow used when you don't pick one: auto | feature | bugfix | quick | <your own>
defaultWorkflow: auto

# Per-agent model overrides, e.g.  architect: opus
models: {}

# Stop a run when its total cost passes this many USD.
budgetUsd: 20

# Max agents running at the same time for one run.
maxParallelAgents: 3

# Which Claude Code settings agents load: "project" keeps your personal plugins/hooks out.
settingSources: project
"#;

pub fn list_projects() -> Vec<Project> {
    read_json(&projects_file()).unwrap_or_default()
}

pub fn get_project(id: &str) -> Result<Project> {
    list_projects().into_iter().find(|p| p.id == id).ok_or_else(|| anyhow!("unknown project {id}"))
}

/// Register a directory. `init_git` must be true to turn a non-repo into one.
pub async fn add_project(dir: &str, init_git: bool, name: Option<String>) -> Result<(Project, bool)> {
    let abs = expand_home(dir);
    let abs = if abs.is_absolute() { abs } else { std::env::current_dir()?.join(abs) };
    let abs = abs.canonicalize().map_err(|_| anyhow!("not a directory: {}", abs.display()))?;
    if !abs.is_dir() {
        bail!("not a directory: {}", abs.display());
    }

    let mut created_git = false;
    if !git::is_repo(&abs).await || !git::has_commits(&abs).await {
        if !init_git {
            return Err(coded("NEEDS_GIT", format!("{} is not a git repository with at least one commit", abs.display())));
        }
        git::init_repo(&abs).await?;
        created_git = true;
    }

    let path = abs.display().to_string();
    let orch = project_orch_dir(&path);
    ensure_dir(&orch.join("agents"))?;
    ensure_dir(&orch.join("workflows"))?;
    let cfg = orch.join("config.yaml");
    if !cfg.exists() {
        fs::write(&cfg, DEFAULT_CONFIG_YAML)?;
    }
    git::exclude_from_git(&abs, ".orchestrator/runs/").await?;

    let mut projects = list_projects();
    if let Some(existing) = projects.iter().find(|p| p.path == path) {
        return Ok((existing.clone(), created_git));
    }
    let name = name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| abs.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    let hash = sha1_smol::Sha1::from(&path).digest().to_string();
    let project = Project { id: format!("{}-{}", slugify(&name), &hash[..6]), name, path, added_at: now() };
    projects.push(project.clone());
    write_json(&projects_file(), &projects)?;
    Ok((project, created_git))
}

pub fn remove_project(id: &str) -> Result<()> {
    let projects: Vec<Project> = list_projects().into_iter().filter(|p| p.id != id).collect();
    write_json(&projects_file(), &projects)
}

pub fn config_path(project: &Project) -> std::path::PathBuf {
    project_orch_dir(&project.path).join("config.yaml")
}

pub fn read_config_raw(project: &Project) -> String {
    fs::read_to_string(config_path(project)).unwrap_or_else(|_| DEFAULT_CONFIG_YAML.to_string())
}

pub fn load_config(project: &Project) -> ProjectConfig {
    serde_yaml::from_str::<Option<ProjectConfig>>(&read_config_raw(project)).ok().flatten().unwrap_or_default()
}

pub fn save_config_raw(project: &Project, raw: &str) -> Result<()> {
    let parsed: Value = serde_yaml::from_str(raw).map_err(|e| anyhow!("invalid YAML: {e}"))?;
    if !matches!(parsed, Value::Null | Value::Mapping(_)) {
        bail!("config must be a YAML mapping");
    }
    serde_yaml::from_value::<ProjectConfig>(parsed).map_err(|e| anyhow!("invalid setting: {e}"))?;
    ensure_dir(&project_orch_dir(&project.path))?;
    fs::write(config_path(project), raw)?;
    Ok(())
}

pub fn exists(project: &Project) -> bool {
    Path::new(&project.path).is_dir()
}
