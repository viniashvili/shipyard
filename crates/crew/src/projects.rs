//! Registered projects and their `.orchestrator/config.yaml`.

use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};
use serde_yaml::Value;

use crate::error::coded;
use crate::frontmatter;
use crate::fsutil::{self, asyncfs};
use crate::git;
use crate::paths::{
    ensure_dir, expand_home, now, project_orch_dir, projects_file, read_json, slugify, write_json,
};
use crate::types::{Project, ProjectConfig};

/// The config.yaml a new project starts with.
pub const DEFAULT_CONFIG_YAML: &str = r#"# Shipyard — per-project settings.
# Agents placed in .orchestrator/agents override the global and built-in ones with the
# same name, for this project only.

# Facts every agent should know about this project (stack, conventions, gotchas).
context: |

# Command that runs the test suite (optional; detected from the project when empty).
# Shipyard runs it on the finished work, and a run fails when it fails.
testCommand:

# Per-agent model overrides, e.g.  architect: opus  (lead: the orchestrator and the chat)
models: {}

# Which Claude Code settings agents load: "project" keeps your personal plugins/hooks out.
settingSources: project

# Start the chat's run proposals immediately instead of waiting for you to press Start.
# chatAutoStart: false

# Compact a chat (handoff first) before the next message when its context is nearly full.
# chatAutoCompact: false

# Context fill in percent (50-95) at which auto-compact runs.
# chatCompactThreshold: 80

# Library agents enabled for this project, by name. Agents in .orchestrator/agents are always on.
enabledAgents: []
"#;

/// Auto-compact threshold (percent) when the config sets none.
pub const DEFAULT_COMPACT_THRESHOLD: u32 = 80;

/// Effective auto-compact threshold in percent: default 80, clamped to 50–95.
pub fn compact_threshold(cfg: &ProjectConfig) -> u32 {
    cfg.chat_compact_threshold
        .unwrap_or(DEFAULT_COMPACT_THRESHOLD)
        .clamp(50, 95)
}

/// All registered projects (empty when the registry is missing or unreadable).
pub fn list_projects() -> Vec<Project> {
    read_json(&projects_file()).unwrap_or_default()
}

/// The project with this id, or a `NOT_FOUND` error.
pub fn get_project(id: &str) -> Result<Project> {
    list_projects()
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| coded("NOT_FOUND", format!("unknown project {id}")))
}

/// Register a directory. `init_git` must be true to turn a non-repo into one.
pub async fn add_project(
    dir: &str,
    init_git: bool,
    name: Option<String>,
) -> Result<(Project, bool)> {
    let abs = expand_home(dir);
    let abs = if abs.is_absolute() {
        abs
    } else {
        std::env::current_dir()?.join(abs)
    };
    let abs = abs
        .canonicalize()
        .map_err(|_| anyhow!("not a directory: {}", abs.display()))?;
    if !abs.is_dir() {
        bail!("not a directory: {}", abs.display());
    }

    let mut created_git = false;
    if !git::is_repo(&abs).await || !git::has_commits(&abs).await {
        if !init_git {
            return Err(coded(
                "NEEDS_GIT",
                format!(
                    "{} is not a git repository with at least one commit",
                    abs.display()
                ),
            ));
        }
        git::init_repo(&abs).await?;
        created_git = true;
    }

    let path = abs.display().to_string();
    let orch = project_orch_dir(&path);
    let agents_dir = orch.join("agents");
    tokio::task::spawn_blocking(move || ensure_dir(&agents_dir)).await??;
    let cfg = orch.join("config.yaml");
    let mut projects: Vec<Project> = asyncfs::read_json(&projects_file())
        .await
        .unwrap_or_default();
    let registered = projects.iter().find(|p| p.path == path).cloned();
    // An existing but unreadable config is an error, not a missing one.
    let existing = if registered.is_none() && cfg.exists() {
        let cfg = cfg.clone();
        Some(tokio::task::spawn_blocking(move || std::fs::read_to_string(&cfg)).await??)
    } else if cfg.exists() {
        Some(String::new())
    } else {
        None
    };
    match existing {
        // A new project starts with the agents of the default groups (engineering, product & design, quality).
        None => {
            let agents = tokio::task::spawn_blocking(crate::library::default_agents).await?;
            let raw = set_config_list(DEFAULT_CONFIG_YAML, "enabledAgents", &agents);
            asyncfs::write_atomic(&cfg, raw.into_bytes()).await?;
        }
        // A fresh registration is opt-in even when the repo already has a config from elsewhere.
        Some(raw) if registered.is_none() => {
            if let Some(new_raw) = opt_in_config(&raw) {
                asyncfs::write_atomic(&cfg, new_raw.into_bytes()).await?;
            }
        }
        Some(_) => {}
    }

    git::exclude_from_git(&abs, ".orchestrator/runs/").await?;
    git::exclude_from_git(&abs, ".orchestrator/chats/").await?;

    if let Some(existing) = registered {
        return Ok((existing, created_git));
    }
    let name = name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| {
        abs.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    });
    let hash = sha1_smol::Sha1::from(&path).digest().to_string();
    let project = Project {
        id: format!("{}-{}", slugify(&name), &hash[..6]),
        name,
        path,
        added_at: now(),
    };
    projects.push(project.clone());
    asyncfs::write_json(&projects_file(), &projects).await?;
    Ok((project, created_git))
}

/// Drop a project from the registry (its files stay).
pub fn remove_project(id: &str) -> Result<()> {
    let projects: Vec<Project> = list_projects().into_iter().filter(|p| p.id != id).collect();
    write_json(&projects_file(), &projects)
}

/// Path of the project's config.yaml.
pub fn config_path(project: &Project) -> PathBuf {
    project_orch_dir(&project.path).join("config.yaml")
}

/// config.yaml text, or the default template when the file is missing.
pub fn read_config_raw(project: &Project) -> String {
    fsutil::read_text(&config_path(project)).unwrap_or_else(|| DEFAULT_CONFIG_YAML.to_string())
}

/// Parsed config; a broken file reads as the default config.
pub fn load_config(project: &Project) -> ProjectConfig {
    frontmatter::parse_config_lenient(&read_config_raw(project))
}

/// Validate and write config.yaml; nothing is written when the text is not a valid config.
pub fn save_config_raw(project: &Project, raw: &str) -> Result<()> {
    let parsed: Value = serde_yaml::from_str(raw).map_err(|e| anyhow!("invalid YAML: {e}"))?;
    if !matches!(parsed, Value::Null | Value::Mapping(_)) {
        bail!("config must be a YAML mapping");
    }
    serde_yaml::from_value::<ProjectConfig>(parsed).map_err(|e| anyhow!("invalid setting: {e}"))?;
    ensure_dir(&project_orch_dir(&project.path))?;
    fsutil::write_atomic(&config_path(project), raw.as_bytes())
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
    if out.is_empty() {
        String::new()
    } else {
        out.join("\n") + "\n"
    }
}

/// For a config that lacks the enabled list, the text with it set to `[]`; None if nothing to do
/// (list present, or the YAML is broken).
fn opt_in_config(raw: &str) -> Option<String> {
    let cfg = frontmatter::parse_config(raw).ok()?;
    if cfg.enabled_agents.is_some() {
        return None;
    }
    Some(remove_config_key(
        &set_config_list(raw, "enabledAgents", &[]),
        "disabledAgents",
    ))
}

/// Replace (or append) top-level `key:` with a one-line flow list, e.g. `disabledAgents: ["a", "b"]`.
/// The old value's continuation lines (indented or `- ` lines right after `key:`) are removed too;
/// every other line, including comments, stays.
pub fn set_config_list(raw: &str, key: &str, items: &[String]) -> String {
    let prefix = format!("{key}:");
    let quoted: Vec<String> = items
        .iter()
        .map(|i| serde_json::to_string(i).unwrap_or_default())
        .collect();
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

/// Whether the project's directory is still there.
pub fn exists(project: &Project) -> bool {
    Path::new(&project.path).is_dir()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn set_config_key_replaces_and_appends() {
        let raw = "# note\nbudgetUsd: 20\nchatAutoStart: false\nmaxParallelAgents: 3\n";
        let out = set_config_key(raw, "chatAutoStart", "true");
        assert_eq!(
            out,
            "# note\nbudgetUsd: 20\nchatAutoStart: true\nmaxParallelAgents: 3\n"
        );
        let out = set_config_key("# c\nbudgetUsd: 20\n\n", "chatAutoStart", "true");
        assert_eq!(out, "# c\nbudgetUsd: 20\nchatAutoStart: true\n");
        let out = set_config_key(DEFAULT_CONFIG_YAML, "chatAutoStart", "true");
        assert!(out.contains("# chatAutoStart: false") && out.contains("\nchatAutoStart: true\n"));
        assert_eq!(
            serde_yaml::from_str::<ProjectConfig>(&out)
                .unwrap()
                .chat_auto_start,
            Some(true)
        );
    }

    #[test]
    fn config_without_chat_auto_start_is_false() {
        let cfg: ProjectConfig = serde_yaml::from_str::<Option<ProjectConfig>>(DEFAULT_CONFIG_YAML)
            .unwrap()
            .unwrap_or_default();
        assert_eq!(cfg.chat_auto_start, None);
        assert!(!cfg.chat_auto_start.unwrap_or(false));
    }

    #[test]
    fn compact_settings_default_and_clamp() {
        let cfg: ProjectConfig = serde_yaml::from_str::<Option<ProjectConfig>>(DEFAULT_CONFIG_YAML)
            .unwrap()
            .unwrap_or_default();
        assert_eq!(cfg.chat_auto_compact, None);
        assert_eq!(cfg.chat_compact_threshold, None);
        assert_eq!(compact_threshold(&cfg), 80);
        let low = ProjectConfig {
            chat_compact_threshold: Some(10),
            ..Default::default()
        };
        let high = ProjectConfig {
            chat_compact_threshold: Some(120),
            ..Default::default()
        };
        assert_eq!(compact_threshold(&low), 50);
        assert_eq!(compact_threshold(&high), 95);
    }

    #[test]
    fn compact_keys_round_trip_through_set_config_key() {
        let out = set_config_key(DEFAULT_CONFIG_YAML, "chatAutoCompact", "true");
        let out = set_config_key(&out, "chatCompactThreshold", "65");
        assert!(
            out.contains("# chatAutoCompact: false") && out.contains("\nchatAutoCompact: true\n")
        );
        let cfg = serde_yaml::from_str::<ProjectConfig>(&out).unwrap();
        assert_eq!(cfg.chat_auto_compact, Some(true));
        assert_eq!(cfg.chat_compact_threshold, Some(65));
        assert_eq!(compact_threshold(&cfg), 65);
    }

    #[test]
    fn set_config_list_replaces_appends_and_clears() {
        let items = vec!["a".to_string(), "b c".to_string()];
        let out = set_config_list(
            "# n\nbudgetUsd: 1\ndisabledAgents: [x]\nmodels: {}\n",
            "disabledAgents",
            &items,
        );
        assert_eq!(
            out,
            "# n\nbudgetUsd: 1\ndisabledAgents: [\"a\", \"b c\"]\nmodels: {}\n"
        );
        let out = set_config_list(
            "# n\n# disabledAgents: []\nbudgetUsd: 1\n\n",
            "disabledAgents",
            &items,
        );
        assert_eq!(
            out,
            "# n\n# disabledAgents: []\nbudgetUsd: 1\ndisabledAgents: [\"a\", \"b c\"]\n"
        );
        let out = set_config_list(
            "disabledAgents:\n  - x\n  - y\nbudgetUsd: 1\n",
            "disabledAgents",
            &items,
        );
        assert_eq!(out, "disabledAgents: [\"a\", \"b c\"]\nbudgetUsd: 1\n");
        let out = set_config_list("disabledAgents:\n- x\n# tail\n", "disabledAgents", &[]);
        assert_eq!(out, "disabledAgents: []\n# tail\n");
        let cfg: ProjectConfig = serde_yaml::from_str(&set_config_list(
            DEFAULT_CONFIG_YAML,
            "disabledAgents",
            &items,
        ))
        .unwrap();
        assert_eq!(cfg.disabled_agents.as_deref(), Some(items.as_slice()));
    }

    #[test]
    fn enabled_lists_parse_and_default_config_is_opt_in() {
        let cfg: ProjectConfig = serde_yaml::from_str("enabledAgents: [a, b]\n").unwrap();
        assert_eq!(
            cfg.enabled_agents.as_deref(),
            Some(&["a".to_string(), "b".to_string()][..])
        );
        let default: ProjectConfig =
            serde_yaml::from_str::<Option<ProjectConfig>>(DEFAULT_CONFIG_YAML)
                .unwrap()
                .unwrap();
        assert_eq!(default.enabled_agents, Some(vec![]));
        assert_eq!(default.disabled_agents, None);
        let v: Value = serde_yaml::from_str("enabledAgents: x\n").unwrap();
        assert!(serde_yaml::from_value::<ProjectConfig>(v).is_err());
    }

    #[test]
    fn remove_config_key_drops_key_and_continuations_only() {
        let raw =
            "# disabledAgents: []\nbudgetUsd: 1\ndisabledAgents:\n  - x\n- y\n# tail\nmodels: {}\n";
        assert_eq!(
            remove_config_key(raw, "disabledAgents"),
            "# disabledAgents: []\nbudgetUsd: 1\n# tail\nmodels: {}\n"
        );
        assert_eq!(
            remove_config_key("a: 1\ndisabledAgents: [x]\n", "disabledAgents"),
            "a: 1\n"
        );
        assert_eq!(remove_config_key("a: 1\n", "disabledAgents"), "a: 1\n");
    }

    #[test]
    fn opt_in_config_only_fills_missing_lists() {
        let out = opt_in_config("budgetUsd: 1\ndisabledAgents: [x]\n").unwrap();
        let cfg: ProjectConfig = serde_yaml::from_str(&out).unwrap();
        assert_eq!(cfg.enabled_agents, Some(vec![]));
        assert!(!out.contains("disabledAgents"));
        assert_eq!(opt_in_config("enabledAgents: [a]\n"), None);
        assert!(opt_in_config(DEFAULT_CONFIG_YAML).is_none());
        assert!(opt_in_config("budgetUsd: [oops\n").is_none());
    }

    #[test]
    fn save_config_raw_rejects_a_scalar_enabled_list() {
        let dir = std::env::temp_dir().join(format!("shipyard-cfg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let p = Project {
            id: "t".into(),
            name: "t".into(),
            path: dir.display().to_string(),
            added_at: String::new(),
        };
        let err = save_config_raw(&p, "enabledAgents: x\n")
            .unwrap_err()
            .to_string();
        assert!(err.contains("invalid setting"), "{err}");
        assert!(!dir.exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
