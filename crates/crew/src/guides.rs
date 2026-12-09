//! How-to guides: procedure skills for one kind of change in a project (e.g. `add-api-endpoint`: conventions,
//! steps, how to check, common mistakes), written and kept up to date by the orchestrator from real runs.
//!
//! Kept in Shipyard's data (one `SKILL.md` per guide), so every run updates them and every new run gets the latest.
//! A run's project copy gets the current guides as ordinary project skills while it works (they never go into the
//! run's commits, so parallel runs can't conflict on them); a merge writes them into the project. A project seen for
//! the first time starts from the guides already in it.

use std::path::{Path, PathBuf};

use anyhow::Result;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::fsutil;
use crate::paths::{clip, orch_home};

/// Marks a skill as a Shipyard guide (first line of its body), so a project's other skills are never touched.
const MARK: &str = "<!-- Kept by Shipyard from real runs; edit freely. -->";
const SKILLS: &str = ".claude/skills";
/// Most guides a project keeps, and the longest one.
pub const GUIDES_MAX: usize = 20;
const BODY_MAX: usize = 8000;

/// A how-to guide: one `SKILL.md` in the project and in Shipyard's store.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Guide {
    pub name: String,
    pub description: String,
    pub body: String,
}

/// A guide written or updated by a run (all fields), or removed.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Change {
    /// The guide's name (a skill folder name).
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub body: String,
    /// Delete the guide instead of writing it.
    #[serde(default)]
    pub remove: bool,
}

static LOCK: Mutex<()> = Mutex::new(());

fn store_dir(project_id: &str) -> PathBuf {
    orch_home().join("guides").join(project_id)
}

/// The project's guides, by name.
pub fn list(project_id: &str, repo: &Path) -> Vec<Guide> {
    let _g = LOCK.lock();
    list_in(&store_dir(project_id), repo)
}

/// Apply a run's changes. Returns the names written or removed. A name that is another (non-Shipyard) skill of the
/// project, or one of the lessons skills, is refused, so a guide never replaces a skill it doesn't own.
pub fn apply(project_id: &str, repo: &Path, changes: &[Change]) -> Result<Vec<String>> {
    let _g = LOCK.lock();
    apply_in(&store_dir(project_id), repo, changes)
}

/// Write the guides into a project folder (a run's copy or the project itself). Returns the paths written (relative).
pub fn place(dir: &Path, guides: &[Guide]) -> Result<Vec<String>> {
    let mut written = vec![];
    for g in guides {
        let rel = rel_path(&g.name);
        let file = dir.join(&rel);
        let text = render(g);
        if fsutil::read_text(&file).as_deref() != Some(text.as_str()) {
            fsutil::write_atomic(&file, text.as_bytes())?;
            written.push(rel);
        }
    }
    Ok(written)
}

/// Write the guides into the project and remove its Shipyard guides that are gone. Returns the changed paths.
pub fn write_to_repo(repo: &Path, guides: &[Guide]) -> Result<Vec<String>> {
    let mut changed = place(repo, guides)?;
    for g in marked_in(repo) {
        if !guides.iter().any(|x| x.name == g.name) {
            let rel = rel_path(&g.name);
            fsutil::remove_path(&repo.join(&rel))?;
            let _ = std::fs::remove_dir(repo.join(SKILLS).join(&g.name));
            changed.push(rel);
        }
    }
    Ok(changed)
}

/// Project-relative path of a guide's `SKILL.md`.
pub fn rel_path(name: &str) -> String {
    format!("{SKILLS}/{name}/SKILL.md")
}

fn list_in(dir: &Path, repo: &Path) -> Vec<Guide> {
    if !dir.exists() {
        return marked_in(repo);
    }
    read_guides(dir)
}

/// The guides under a skills-style folder (one `<name>/SKILL.md` each), by name.
fn read_guides(dir: &Path) -> Vec<Guide> {
    let mut guides: Vec<Guide> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| read(&e.path().join("SKILL.md")))
        .collect();
    guides.sort_by(|a, b| a.name.cmp(&b.name));
    guides
}

fn apply_in(dir: &Path, repo: &Path, changes: &[Change]) -> Result<Vec<String>> {
    // The first change to a project's guides starts the store from the guides already in the project.
    if !dir.exists() {
        fsutil::ensure_dir(dir)?;
        for g in marked_in(repo) {
            write_guide(dir, &g)?;
        }
    }
    let mut done = vec![];
    for c in changes {
        let name = c.name.trim();
        if !valid_name(name) || owned_by_others(repo, name) {
            continue;
        }
        if c.remove {
            if dir.join(name).exists() {
                fsutil::remove_path(&dir.join(name))?;
                done.push(name.to_string());
            }
            continue;
        }
        let body = c.body.trim();
        if body.is_empty() {
            continue;
        }
        // Agents pick guides by their description, so a guide always has one.
        let description = match c.description.trim() {
            "" => format!(
                "How to {} in this project: conventions, steps, checks and common mistakes.",
                name.replace('-', " ")
            ),
            d => d.to_string(),
        };
        let count = std::fs::read_dir(dir).into_iter().flatten().count();
        if !dir.join(name).exists() && count >= GUIDES_MAX {
            continue;
        }
        write_guide(
            dir,
            &Guide {
                name: name.into(),
                description,
                body: clip(body, BODY_MAX),
            },
        )?;
        done.push(name.to_string());
    }
    Ok(done)
}

fn write_guide(dir: &Path, g: &Guide) -> Result<()> {
    fsutil::write_atomic(&dir.join(&g.name).join("SKILL.md"), render(g).as_bytes())
}

/// The project's skills that are Shipyard guides.
fn marked_in(repo: &Path) -> Vec<Guide> {
    read_guides(&repo.join(SKILLS))
}

/// A Shipyard guide file, or None for anything else.
fn read(file: &Path) -> Option<Guide> {
    let text = fsutil::read_text(file)?;
    let (data, body) = crate::frontmatter::parse(&text);
    let body = body.trim_start().strip_prefix(MARK)?.trim().to_string();
    let field = |k: &str| data.get(k).and_then(|v| v.as_str()).map(str::to_string);
    Some(Guide {
        name: field("name")?,
        description: field("description").unwrap_or_default(),
        body,
    })
}

fn render(g: &Guide) -> String {
    let description = serde_json::to_string(&g.description).unwrap_or_default();
    format!(
        "---\nname: {}\ndescription: {description}\n---\n{MARK}\n\n{}\n",
        g.name,
        g.body.trim()
    )
}

fn valid_name(name: &str) -> bool {
    (2..=60).contains(&name.len())
        && name != "project-playbook"
        && !name.starts_with("lessons-")
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !name.starts_with('-')
}

/// A skill of that name exists in the project and isn't a Shipyard guide.
fn owned_by_others(repo: &Path, name: &str) -> bool {
    let file = repo.join(SKILLS).join(name).join("SKILL.md");
    file.exists() && read(&file).is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("shipyard-guides-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }
    fn change(name: &str, body: &str) -> Change {
        Change {
            name: name.into(),
            description: format!("How to {name} here."),
            body: body.into(),
            remove: false,
        }
    }

    #[test]
    fn guides_are_written_updated_and_removed() {
        let (store, repo) = (temp("s"), temp("r"));
        let dir = store.join("p");
        assert_eq!(
            apply_in(
                &dir,
                &repo,
                &[
                    change("add-endpoint", "## Steps\n1. Route"),
                    change("Bad Name", "x"),
                    change("lessons-tester", "x")
                ]
            )
            .unwrap(),
            ["add-endpoint"]
        );
        apply_in(
            &dir,
            &repo,
            &[Change {
                name: "add-endpoint".into(),
                body: "## Steps\n1. Route\n2. Test".into(),
                ..Default::default()
            }],
        )
        .unwrap();
        let guides = list_in(&dir, &repo);
        assert_eq!(guides.len(), 1);
        assert_eq!(guides[0].body, "## Steps\n1. Route\n2. Test");
        assert_eq!(
            guides[0].description,
            "How to add endpoint in this project: conventions, steps, checks and common mistakes."
        );
        apply_in(
            &dir,
            &repo,
            &[Change {
                name: "add-endpoint".into(),
                remove: true,
                ..Default::default()
            }],
        )
        .unwrap();
        assert!(list_in(&dir, &repo).is_empty());
    }

    #[test]
    fn other_skills_are_never_replaced() {
        let (store, repo) = (temp("o"), temp("or"));
        fs::create_dir_all(repo.join(".claude/skills/impeccable")).unwrap();
        fs::write(
            repo.join(".claude/skills/impeccable/SKILL.md"),
            "---\nname: impeccable\ndescription: design\n---\nTheirs.",
        )
        .unwrap();
        assert!(
            apply_in(&store.join("p"), &repo, &[change("impeccable", "mine")])
                .unwrap()
                .is_empty()
        );
        assert!(
            fs::read_to_string(repo.join(".claude/skills/impeccable/SKILL.md"))
                .unwrap()
                .contains("Theirs.")
        );
    }

    #[test]
    fn guides_round_trip_through_the_project() {
        let (store, repo) = (temp("rt"), temp("rtr"));
        let g = Guide {
            name: "db-migration".into(),
            description: "How to change the schema: here".into(),
            body: "1. Edit prisma/schema.prisma".into(),
        };
        assert_eq!(
            write_to_repo(&repo, std::slice::from_ref(&g)).unwrap(),
            [".claude/skills/db-migration/SKILL.md"]
        );
        assert!(
            place(&repo, std::slice::from_ref(&g)).unwrap().is_empty(),
            "unchanged guides write nothing"
        );
        // A project seen for the first time starts from its guides; one removed from the store leaves the project.
        assert_eq!(list_in(&store.join("new"), &repo), vec![g.clone()]);
        assert_eq!(
            write_to_repo(&repo, &[]).unwrap(),
            [".claude/skills/db-migration/SKILL.md"]
        );
        assert!(!repo.join(".claude/skills/db-migration").exists());
    }
}
