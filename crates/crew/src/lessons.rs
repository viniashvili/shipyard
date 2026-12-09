//! What the team has learned about a project: rules for every agent ("project") and rules for each agent.
//!
//! Kept in Shipyard's data, so every run adds to them (merged or not, even while other runs work) and every new
//! run gets the latest. Runs send changes (add / remove), never whole lists, so runs at the same time can't
//! overwrite each other. A merge also writes them into the project's `.claude/skills/`, which is where they are
//! read from the first time.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use indexmap::IndexMap;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::fsutil;
use crate::paths::orch_home;

/// Scope of the rules every agent gets.
pub const PROJECT: &str = "project";
/// Most rules kept for the project and for each agent; the oldest go first.
pub const PROJECT_MAX: usize = 30;
/// Most rules kept per agent.
pub const AGENT_MAX: usize = 15;
/// Where they live in the project: the project's rules, and one skill per agent (`lessons-<agent>`).
pub const PLAYBOOK: &str = ".claude/skills/project-playbook/SKILL.md";
const SKILLS: &str = ".claude/skills";
const AGENT_PREFIX: &str = "lessons-";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Lessons {
    /// Rules for every agent.
    #[serde(default)]
    pub project: Vec<String>,
    /// Rules per agent name.
    #[serde(default)]
    pub agents: IndexMap<String, Vec<String>>,
}

impl Lessons {
    /// The rules of one agent (empty when it has none).
    pub fn agent(&self, name: &str) -> &[String] {
        self.agents.get(name).map(Vec::as_slice).unwrap_or_default()
    }
}

/// One change from a run: rules to add to and remove from the project's or one agent's list.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Change {
    #[serde(rename = "for")]
    pub scope: String,
    #[serde(default)]
    pub add: Vec<String>,
    #[serde(default)]
    pub remove: Vec<String>,
}

static LOCK: Mutex<()> = Mutex::new(());

fn store_dir() -> PathBuf {
    orch_home().join("lessons")
}

/// The project's lessons; the first time, the ones already in its skills.
pub fn load(project_id: &str, repo: &Path) -> Lessons {
    let _g = LOCK.lock();
    load_in(&store_dir(), project_id, repo)
}

/// Apply changes; returns each rule that was added, with its scope.
pub fn apply(project_id: &str, repo: &Path, changes: &[Change]) -> Result<Vec<(String, String)>> {
    let _g = LOCK.lock();
    apply_in(&store_dir(), project_id, repo, changes)
}

/// Write the lessons into the project's skills; returns the paths that changed (relative to the repo).
pub fn write_skills(repo: &Path, lessons: &Lessons) -> Result<Vec<String>> {
    let mut want: Vec<(String, String)> = vec![];
    if !lessons.project.is_empty() {
        want.push((PLAYBOOK.into(), render(PROJECT, &lessons.project)));
    }
    for (agent, rules) in lessons
        .agents
        .iter()
        .filter(|(a, r)| !r.is_empty() && safe_name(a))
    {
        want.push((
            format!("{SKILLS}/{AGENT_PREFIX}{agent}/SKILL.md"),
            render(agent, rules),
        ));
    }
    let mut changed = vec![];
    for (rel, text) in &want {
        let file = repo.join(rel);
        if fs::read_to_string(&file).ok().as_deref() != Some(text.as_str()) {
            fsutil::write_atomic(&file, text.as_bytes())?;
            changed.push(rel.clone());
        }
    }
    // Lists that are now empty: their skill goes.
    let mut gone: Vec<String> = vec![];
    if lessons.project.is_empty() && repo.join(PLAYBOOK).exists() {
        gone.push(PLAYBOOK.into());
    }
    for e in fs::read_dir(repo.join(SKILLS))
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = e.file_name().to_string_lossy().to_string();
        if let Some(agent) = name.strip_prefix(AGENT_PREFIX)
            && lessons.agent(agent).is_empty()
            && e.path().join("SKILL.md").exists()
        {
            gone.push(format!("{SKILLS}/{name}/SKILL.md"));
        }
    }
    for rel in gone {
        fs::remove_file(repo.join(&rel))?;
        if let Some(dir) = repo.join(&rel).parent() {
            let _ = fs::remove_dir(dir);
        }
        changed.push(rel);
    }
    Ok(changed)
}

fn load_in(dir: &Path, project_id: &str, repo: &Path) -> Lessons {
    match fsutil::read_text(&dir.join(format!("{project_id}.json"))) {
        Some(text) => serde_json::from_str(&text).unwrap_or_default(),
        None => import(repo),
    }
}

fn apply_in(
    dir: &Path,
    project_id: &str,
    repo: &Path,
    changes: &[Change],
) -> Result<Vec<(String, String)>> {
    let mut lessons = load_in(dir, project_id, repo);
    let mut added = vec![];
    for c in changes {
        let scope = c.scope.trim();
        let (rules, max) = if scope == PROJECT {
            (&mut lessons.project, PROJECT_MAX)
        } else if safe_name(scope) {
            (
                lessons.agents.entry(scope.to_string()).or_default(),
                AGENT_MAX,
            )
        } else {
            continue;
        };
        let remove: Vec<String> = c.remove.iter().map(|r| clean(r)).collect();
        rules.retain(|r| !remove.contains(r));
        for rule in c.add.iter().map(|r| clean(r)).filter(|r| !r.is_empty()) {
            if !rules.contains(&rule) {
                rules.push(rule.clone());
                added.push((scope.to_string(), rule));
            }
        }
        if rules.len() > max {
            let over = rules.len() - max;
            rules.drain(..over);
        }
    }
    lessons.agents.retain(|_, r| !r.is_empty());
    fsutil::write_json(&dir.join(format!("{project_id}.json")), &lessons)?;
    Ok(added)
}

/// Lessons already in the project's skills: the project playbook and each `lessons-<agent>` skill.
fn import(repo: &Path) -> Lessons {
    let mut lessons = Lessons {
        project: read_rules(&repo.join(PLAYBOOK)),
        ..Default::default()
    };
    for e in fs::read_dir(repo.join(SKILLS))
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = e.file_name().to_string_lossy().to_string();
        if let Some(agent) = name.strip_prefix(AGENT_PREFIX) {
            let rules = read_rules(&e.path().join("SKILL.md"));
            if !rules.is_empty() {
                lessons.agents.insert(agent.to_string(), rules);
            }
        }
    }
    lessons
}

/// A skill file's rules: its `- ` lines.
fn read_rules(file: &Path) -> Vec<String> {
    let text = fsutil::read_text(file).unwrap_or_default();
    let (_, body) = crate::frontmatter::parse(&text);
    body.lines()
        .filter_map(|l| l.trim().strip_prefix("- "))
        .map(clean)
        .filter(|l| !l.is_empty())
        .collect()
}

fn render(scope: &str, rules: &[String]) -> String {
    let list = rules
        .iter()
        .map(|r| format!("- {r}"))
        .collect::<Vec<_>>()
        .join("\n");
    if scope == PROJECT {
        format!(
            "---\nname: project-playbook\ndescription: Lessons learned in this project from earlier work: commands, conventions and pitfalls. Read before changing this project.\n---\n# Project playbook\n\nKept by Shipyard's orchestrator from real runs: each rule came from something that went wrong or had to be found out. Edit freely.\n\n{list}\n"
        )
    } else {
        format!(
            "---\nname: {AGENT_PREFIX}{scope}\ndescription: What the {scope} agent learned about this project in earlier work: commands, conventions and pitfalls. Read before working on this project as the {scope}.\n---\n# Lessons for the {scope}\n\nKept by Shipyard's orchestrator from real runs: each rule came from something that went wrong or had to be found out. Edit freely.\n\n{list}\n"
        )
    }
}

fn clean(rule: &str) -> String {
    rule.trim().trim_start_matches("- ").trim().to_string()
}

/// Agent names become folder names: letters, digits, `-` and `_` only.
fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name != PROJECT
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("shipyard-lessons-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }
    fn change(scope: &str, add: &[&str], remove: &[&str]) -> Change {
        Change {
            scope: scope.into(),
            add: add.iter().map(|s| s.to_string()).collect(),
            remove: remove.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn changes_add_remove_and_keep_other_runs_rules() {
        let (dir, repo) = (temp("store"), temp("repo"));
        let added = apply_in(
            &dir,
            "p",
            &repo,
            &[
                change(
                    "project",
                    &["Run migrations first (tests need the schema)"],
                    &[],
                ),
                change("engineer", &["- Use pnpm"], &[]),
            ],
        )
        .unwrap();
        assert_eq!(
            added,
            vec![
                (
                    "project".into(),
                    "Run migrations first (tests need the schema)".into()
                ),
                ("engineer".into(), "Use pnpm".into())
            ]
        );
        // Another run adds and removes without seeing the first's list: nothing of the first is lost.
        apply_in(
            &dir,
            "p",
            &repo,
            &[change(
                "engineer",
                &["Ports come from .env"],
                &["nonexistent"],
            )],
        )
        .unwrap();
        let l = load_in(&dir, "p", &repo);
        assert_eq!(l.agent("engineer"), ["Use pnpm", "Ports come from .env"]);
        // Removing the last rule drops the agent; unknown or unsafe scopes are ignored.
        apply_in(
            &dir,
            "p",
            &repo,
            &[
                change("engineer", &[], &["Use pnpm", "Ports come from .env"]),
                change("../x", &["bad"], &[]),
            ],
        )
        .unwrap();
        let l = load_in(&dir, "p", &repo);
        assert!(l.agents.is_empty());
        assert_eq!(l.project.len(), 1);
    }

    #[test]
    fn lists_are_capped_oldest_first() {
        let (dir, repo) = (temp("cap"), temp("caprepo"));
        let many: Vec<String> = (0..AGENT_MAX + 3).map(|i| format!("rule {i}")).collect();
        let refs: Vec<&str> = many.iter().map(String::as_str).collect();
        apply_in(&dir, "p", &repo, &[change("tester", &refs, &[])]).unwrap();
        let l = load_in(&dir, "p", &repo);
        assert_eq!(l.agent("tester").len(), AGENT_MAX);
        assert_eq!(l.agent("tester")[0], "rule 3");
    }

    #[test]
    fn skills_round_trip_through_the_project() {
        let (dir, repo) = (temp("rt"), temp("rtrepo"));
        let lessons = Lessons {
            project: vec!["A".into()],
            agents: [("engineer".to_string(), vec!["B".to_string()])]
                .into_iter()
                .collect(),
        };
        let changed = write_skills(&repo, &lessons).unwrap();
        assert_eq!(
            changed,
            vec![
                PLAYBOOK.to_string(),
                ".claude/skills/lessons-engineer/SKILL.md".to_string()
            ]
        );
        assert!(
            write_skills(&repo, &lessons).unwrap().is_empty(),
            "unchanged lessons write nothing"
        );
        // A project seen for the first time starts from its skills.
        assert_eq!(load_in(&dir, "new", &repo), lessons);
        // An emptied list removes its skill.
        let changed = write_skills(
            &repo,
            &Lessons {
                project: vec!["A".into()],
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            changed,
            vec![".claude/skills/lessons-engineer/SKILL.md".to_string()]
        );
        assert!(!repo.join(".claude/skills/lessons-engineer").exists());
    }

    #[test]
    fn runs_read_old_and_new_learned_entries() {
        let v: Vec<crate::types::Learned> = serde_json::from_str(
            r#"["Old rule", {"agent":"tester","rule":"New rule"}, {"rule":"Team rule"}]"#,
        )
        .unwrap();
        assert_eq!(
            v[0],
            crate::types::Learned {
                agent: None,
                rule: "Old rule".into()
            }
        );
        assert_eq!(v[1].agent.as_deref(), Some("tester"));
        assert_eq!(v[2].agent, None);
    }
}
