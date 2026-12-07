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

# Command that runs the test suite (optional). Shipyard runs it once per verification round for all testers.
testCommand:

# Command that starts the app for verification (optional), e.g.  npm run dev -- --port $PORT
# Shipyard runs it with a free port in $PORT (or {PORT}) so testers share one running app.
# previewCommand:

# Path prefixes that count as UI, e.g. [web/]. Browser checks only run when a change touches them.
# Without it, UI file types count (.tsx, .jsx, .vue, .svelte, .css, .html, …).
# uiPaths: []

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

# Start the lead's run proposals immediately instead of waiting for you to press Start.
# chatAutoStart: false

# Compact a chat (handoff first) before the next message when its context is nearly full.
# chatAutoCompact: false

# Context fill in percent (50-95) at which auto-compact runs.
# chatCompactThreshold: 80

# Library agents enabled for this project, by name. Agents in .orchestrator/agents are always on.
enabledAgents: []

# Library workflows enabled for this project, by name. Workflows in .orchestrator/workflows are always on.
enabledWorkflows: []
"#;

pub const DEFAULT_COMPACT_THRESHOLD: u32 = 80;

/// Effective auto-compact threshold in percent: default 80, clamped to 50–95.
pub fn compact_threshold(cfg: &ProjectConfig) -> u32 {
    cfg.chat_compact_threshold.unwrap_or(DEFAULT_COMPACT_THRESHOLD).clamp(50, 95)
}

pub fn list_projects() -> Vec<Project> {
    read_json(&projects_file()).unwrap_or_default()
}

pub fn get_project(id: &str) -> Result<Project> {
    list_projects().into_iter().find(|p| p.id == id).ok_or_else(|| coded("NOT_FOUND", format!("unknown project {id}")))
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
    let mut projects = list_projects();
    let registered = projects.iter().find(|p| p.path == path).cloned();
    if !cfg.exists() {
        fs::write(&cfg, DEFAULT_CONFIG_YAML)?;
    } else if registered.is_none() {
        // A fresh registration is opt-in even when the repo already has a config from elsewhere.
        let raw = fs::read_to_string(&cfg)?;
        if let Some(new_raw) = opt_in_config(&raw) {
            fs::write(&cfg, new_raw)?;
        }
    }
    git::exclude_from_git(&abs, ".orchestrator/runs/").await?;
    git::exclude_from_git(&abs, ".orchestrator/chats/").await?;

    if let Some(existing) = registered {
        return Ok((existing, created_git));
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

/// Set a top-level scalar key in YAML text, keeping comments and other lines. Replaces the
/// first uncommented `key:` line (or a commented-out `# key:` placeholder is left alone and the key appended).
pub fn set_config_key(raw: &str, key: &str, value: &str) -> String {
    let prefix = format!("{key}:");
    let mut replaced = false;
    let mut lines: Vec<String> = raw
        .lines()
        .map(|l| {
            if !replaced && l.starts_with(&prefix) {
                replaced = true;
                format!("{key}: {value}")
            } else {
                l.to_string()
            }
        })
        .collect();
    if !replaced {
        while lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        lines.push(format!("{key}: {value}"));
    }
    lines.join("\n") + "\n"
}

/// Remove the uncommented top-level `key:` line and its continuation lines (indented or `- ` lines).
/// Every other line, including comments, stays.
pub fn remove_config_key(raw: &str, key: &str) -> String {
    let prefix = format!("{key}:");
    let mut out: Vec<&str> = vec![];
    let mut skipping = false;
    let mut removed = false;
    for l in raw.lines() {
        if skipping {
            if l.starts_with(' ') || l.starts_with('\t') || l.starts_with("- ") || l == "-" {
                continue;
            }
            skipping = false;
        }
        if !removed && l.starts_with(&prefix) {
            removed = true;
            skipping = true;
            continue;
        }
        out.push(l);
    }
    if out.is_empty() { String::new() } else { out.join("\n") + "\n" }
}

/// For a config that lacks the enabled lists, the text with both set to `[]`; None if nothing to do
/// (lists present, or the YAML is broken).
fn opt_in_config(raw: &str) -> Option<String> {
    let cfg = serde_yaml::from_str::<Option<ProjectConfig>>(raw).ok()?.unwrap_or_default();
    if cfg.enabled_agents.is_some() && cfg.enabled_workflows.is_some() {
        return None;
    }
    let mut out = raw.to_string();
    if cfg.enabled_agents.is_none() {
        out = set_config_list(&out, "enabledAgents", &[]);
    }
    if cfg.enabled_workflows.is_none() {
        out = set_config_list(&out, "enabledWorkflows", &[]);
    }
    Some(remove_config_key(&out, "disabledAgents"))
}

/// Replace (or append) top-level `key:` with a one-line flow list, e.g. `disabledAgents: ["a", "b"]`.
/// The old value's continuation lines (indented or `- ` lines right after `key:`) are removed too;
/// every other line, including comments, stays.
pub fn set_config_list(raw: &str, key: &str, items: &[String]) -> String {
    let prefix = format!("{key}:");
    let quoted: Vec<String> = items.iter().map(|i| serde_json::to_string(i).unwrap_or_default()).collect();
    let new_line = format!("{key}: [{}]", quoted.join(", "));
    let mut out: Vec<String> = vec![];
    let mut replaced = false;
    let mut skipping = false;
    for l in raw.lines() {
        if skipping {
            if l.starts_with(' ') || l.starts_with('\t') || l.starts_with("- ") || l == "-" {
                continue;
            }
            skipping = false;
        }
        if !replaced && l.starts_with(&prefix) {
            replaced = true;
            skipping = true;
            out.push(new_line.clone());
        } else {
            out.push(l.to_string());
        }
    }
    if !replaced {
        while out.last().is_some_and(|l| l.trim().is_empty()) {
            out.pop();
        }
        out.push(new_line);
    }
    out.join("\n") + "\n"
}

pub fn exists(project: &Project) -> bool {
    Path::new(&project.path).is_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_config_key_replaces_and_appends() {
        let raw = "# note\nbudgetUsd: 20\nchatAutoStart: false\nmaxParallelAgents: 3\n";
        let out = set_config_key(raw, "chatAutoStart", "true");
        assert_eq!(out, "# note\nbudgetUsd: 20\nchatAutoStart: true\nmaxParallelAgents: 3\n");
        let out = set_config_key("# c\nbudgetUsd: 20\n\n", "chatAutoStart", "true");
        assert_eq!(out, "# c\nbudgetUsd: 20\nchatAutoStart: true\n");
        let out = set_config_key(DEFAULT_CONFIG_YAML, "chatAutoStart", "true");
        assert!(out.contains("# chatAutoStart: false") && out.contains("\nchatAutoStart: true\n"));
        assert_eq!(serde_yaml::from_str::<ProjectConfig>(&out).unwrap().chat_auto_start, Some(true));
    }

    #[test]
    fn config_without_chat_auto_start_is_false() {
        let cfg: ProjectConfig = serde_yaml::from_str::<Option<ProjectConfig>>(DEFAULT_CONFIG_YAML).unwrap().unwrap_or_default();
        assert_eq!(cfg.chat_auto_start, None);
        assert!(!cfg.chat_auto_start.unwrap_or(false));
    }

    #[test]
    fn compact_settings_default_and_clamp() {
        let cfg: ProjectConfig = serde_yaml::from_str::<Option<ProjectConfig>>(DEFAULT_CONFIG_YAML).unwrap().unwrap_or_default();
        assert_eq!(cfg.chat_auto_compact, None);
        assert_eq!(cfg.chat_compact_threshold, None);
        assert_eq!(compact_threshold(&cfg), 80);
        let low = ProjectConfig { chat_compact_threshold: Some(10), ..Default::default() };
        let high = ProjectConfig { chat_compact_threshold: Some(120), ..Default::default() };
        assert_eq!(compact_threshold(&low), 50);
        assert_eq!(compact_threshold(&high), 95);
    }

    #[test]
    fn compact_keys_round_trip_through_set_config_key() {
        let out = set_config_key(DEFAULT_CONFIG_YAML, "chatAutoCompact", "true");
        let out = set_config_key(&out, "chatCompactThreshold", "65");
        assert!(out.contains("# chatAutoCompact: false") && out.contains("\nchatAutoCompact: true\n"));
        let cfg = serde_yaml::from_str::<ProjectConfig>(&out).unwrap();
        assert_eq!(cfg.chat_auto_compact, Some(true));
        assert_eq!(cfg.chat_compact_threshold, Some(65));
        assert_eq!(compact_threshold(&cfg), 65);
    }

    #[test]
    fn set_config_list_replaces_appends_and_clears() {
        let items = vec!["a".to_string(), "b c".to_string()];
        let out = set_config_list("# n\nbudgetUsd: 1\ndisabledAgents: [x]\nmodels: {}\n", "disabledAgents", &items);
        assert_eq!(out, "# n\nbudgetUsd: 1\ndisabledAgents: [\"a\", \"b c\"]\nmodels: {}\n");
        let out = set_config_list("# n\n# disabledAgents: []\nbudgetUsd: 1\n\n", "disabledAgents", &items);
        assert_eq!(out, "# n\n# disabledAgents: []\nbudgetUsd: 1\ndisabledAgents: [\"a\", \"b c\"]\n");
        let out = set_config_list("disabledAgents:\n  - x\n  - y\nbudgetUsd: 1\n", "disabledAgents", &items);
        assert_eq!(out, "disabledAgents: [\"a\", \"b c\"]\nbudgetUsd: 1\n");
        let out = set_config_list("disabledAgents:\n- x\n# tail\n", "disabledAgents", &[]);
        assert_eq!(out, "disabledAgents: []\n# tail\n");
        let cfg: ProjectConfig = serde_yaml::from_str(&set_config_list(DEFAULT_CONFIG_YAML, "disabledAgents", &items)).unwrap();
        assert_eq!(cfg.disabled_agents.as_deref(), Some(items.as_slice()));
    }

    #[test]
    fn enabled_lists_parse_and_default_config_is_opt_in() {
        let cfg: ProjectConfig = serde_yaml::from_str("enabledAgents: [a, b]\n").unwrap();
        assert_eq!(cfg.enabled_agents.as_deref(), Some(&["a".to_string(), "b".to_string()][..]));
        assert_eq!(cfg.enabled_workflows, None);
        let default: ProjectConfig = serde_yaml::from_str::<Option<ProjectConfig>>(DEFAULT_CONFIG_YAML).unwrap().unwrap();
        assert_eq!(default.enabled_agents, Some(vec![]));
        assert_eq!(default.enabled_workflows, Some(vec![]));
        assert_eq!(default.disabled_agents, None);
        let v: Value = serde_yaml::from_str("enabledAgents: x\n").unwrap();
        assert!(serde_yaml::from_value::<ProjectConfig>(v).is_err());
    }

    #[test]
    fn remove_config_key_drops_key_and_continuations_only() {
        let raw = "# disabledAgents: []\nbudgetUsd: 1\ndisabledAgents:\n  - x\n- y\n# tail\nmodels: {}\n";
        assert_eq!(remove_config_key(raw, "disabledAgents"), "# disabledAgents: []\nbudgetUsd: 1\n# tail\nmodels: {}\n");
        assert_eq!(remove_config_key("a: 1\ndisabledAgents: [x]\n", "disabledAgents"), "a: 1\n");
        assert_eq!(remove_config_key("a: 1\n", "disabledAgents"), "a: 1\n");
    }

    #[test]
    fn opt_in_config_only_fills_missing_lists() {
        let out = opt_in_config("budgetUsd: 1\ndisabledAgents: [x]\n").unwrap();
        let cfg: ProjectConfig = serde_yaml::from_str(&out).unwrap();
        assert_eq!(cfg.enabled_agents, Some(vec![]));
        assert_eq!(cfg.enabled_workflows, Some(vec![]));
        assert!(!out.contains("disabledAgents"));
        let partial = opt_in_config("enabledAgents: [a]\n").unwrap();
        assert!(partial.contains("enabledAgents: [\"a\"]") || partial.contains("enabledAgents: [a]"));
        assert!(partial.contains("enabledWorkflows: []"));
        assert!(opt_in_config(DEFAULT_CONFIG_YAML).is_none());
        assert!(opt_in_config("budgetUsd: [oops\n").is_none());
    }

    #[test]
    fn save_config_raw_rejects_a_scalar_enabled_list() {
        let dir = std::env::temp_dir().join(format!("shipyard-cfg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let p = Project { id: "t".into(), name: "t".into(), path: dir.display().to_string(), added_at: String::new() };
        let err = save_config_raw(&p, "enabledAgents: x\n").unwrap_err().to_string();
        assert!(err.contains("invalid setting"), "{err}");
        assert!(!dir.exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
