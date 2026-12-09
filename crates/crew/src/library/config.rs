//! A project's `config.yaml` as the library sees it: the enabled-agents list, its migration from the
//! legacy `disabledAgents`, and per-project agent skills.

use anyhow::{Result, anyhow};
use indexmap::IndexMap;
use serde_yaml::Value;

use super::agents::{agent_names, load_agents};
use crate::error::coded;
use crate::frontmatter;
use crate::projects;
use crate::types::{Layer, Project, ProjectConfig};

pub(super) fn migrate_logged(project: &Project) {
    if let Err(e) = migrate_project(project) {
        eprintln!("[library] could not migrate {}: {e}", project.name);
    }
}

/// Pure core of the migration: the config text with `enabledAgents` filled in from everything the builtin
/// and global layers offer (minus the old `disabledAgents`) and `disabledAgents` removed. None when the
/// list is already present. Err when the YAML doesn't parse.
pub fn migrated_config(raw: &str) -> Result<Option<String>> {
    let parsed: Value =
        serde_yaml::from_str(raw).map_err(|e| anyhow!("invalid YAML in config.yaml: {e}"))?;
    let cfg: ProjectConfig = match parsed {
        Value::Null => ProjectConfig::default(),
        v => {
            serde_yaml::from_value(v).map_err(|e| anyhow!("invalid setting in config.yaml: {e}"))?
        }
    };
    if cfg.enabled_agents.is_some() {
        return Ok(None);
    }
    let disabled = cfg.disabled_agents.clone().unwrap_or_default();
    let agents: Vec<String> = load_agents(None)
        .into_keys()
        .filter(|n| !disabled.contains(n))
        .collect();
    let out = projects::set_config_list(raw, "enabledAgents", &agents);
    Ok(Some(projects::remove_config_key(&out, "disabledAgents")))
}

/// One-time move of a legacy project config to the enabled-list model. Returns true when config.yaml
/// was rewritten. Never writes when the YAML is broken.
pub fn migrate_project(project: &Project) -> Result<bool> {
    let raw = projects::read_config_raw(project);
    let Some(new_raw) = migrated_config(&raw)? else {
        return Ok(false);
    };
    let old = frontmatter::parse_config_lenient(&raw);
    let project_layer = load_agents(Some(&project.path));
    for name in old.disabled_agents.iter().flatten() {
        if project_layer
            .get(name)
            .is_some_and(|a| a.source == Layer::Project)
        {
            eprintln!(
                "[library] {}: agent \"{name}\" was disabled, but project definitions are always on now",
                project.name
            );
        }
    }
    projects::save_config_raw(project, &new_raw)?;
    Ok(true)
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
    let current = frontmatter::parse_config(&raw)?
        .enabled_agents
        .unwrap_or_default();
    let (library, project_layer) = agent_names(project);
    for n in names {
        let known =
            library.contains(n) || project_layer.contains(n) || (!enabled && current.contains(n));
        if !known {
            return Err(coded(
                "BAD_REQUEST",
                format!("no agent named \"{n}\" in the library"),
            ));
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
        projects::save_config_raw(
            project,
            &projects::set_config_list(&raw, "enabledAgents", &list),
        )?;
    }
    Ok(list)
}

/// Make an agent start (or stop starting) with a skill in this project only; its own file is left alone.
pub fn set_agent_skill(
    project: &Project,
    agent: &str,
    skill: &str,
    on: bool,
) -> Result<IndexMap<String, Vec<String>>> {
    if agent.trim().is_empty() || skill.trim().is_empty() {
        return Err(coded("BAD_REQUEST", "agent and skill are needed"));
    }
    let raw = projects::read_config_raw(project);
    let mut map = frontmatter::parse_config(&raw)?
        .agent_skills
        .unwrap_or_default();
    let list = map.entry(agent.to_string()).or_default();
    list.retain(|s| s != skill);
    if on {
        list.push(skill.to_string());
    }
    map.retain(|_, l| !l.is_empty());
    let next = if map.is_empty() {
        projects::remove_config_key(&raw, "agentSkills")
    } else {
        projects::set_config_key(&raw, "agentSkills", &serde_json::to_string(&map)?)
    };
    projects::save_config_raw(project, &next)?;
    Ok(map)
}
