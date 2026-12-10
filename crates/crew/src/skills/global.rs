//! The global skills library: `$ORCH_HOME/library/skills/<name>/SKILL.md`, shared by every project.
//! Agents attach skills by name (`skills:` in their file); a run gets a copy of the ones its agents use in its
//! worktree, taken out again before anything is committed. Sources are cloned with git, never executed.
//! The `*_in` functions take the store folder so tests can use a scratch one.

use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use indexmap::IndexMap;
use serde::Serialize;
use serde_json::{Value, json};

use super::project::{self, SKILLS_DIR};
use super::{
    Preview, copy_dir, exists_at, files_of, preview_in, read_skill, render_skill_md, select,
    text_fields, validate_name,
};
use crate::claude::AgentResult;
use crate::error::coded;
use crate::fsutil;
use crate::generate::{self, GenContext, ModelRequest};
use crate::library::{self, AgentInput};
use crate::paths::{global_library, now};
use crate::projects;
use crate::types::{AgentDef, AgentSkill, Layer};

const SOURCE_FILE: &str = ".shipyard-source.json";
/// Marks the how-to guides Shipyard writes into projects; they are not the user's skills.
const GUIDE_MARK: &str = "Kept by Shipyard from real runs";

/// The library folder holding the global skills.
pub fn store() -> PathBuf {
    global_library().join("skills")
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SkillRow {
    pub name: String,
    pub description: String,
    pub scripts: Vec<String>,
    pub source: Option<String>,
    pub attached_to: Vec<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SkillDetail {
    pub name: String,
    pub description: String,
    pub skill_md: String,
    pub files: Vec<String>,
    pub scripts: Vec<String>,
    pub source: Option<String>,
    pub attached_to: Vec<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Installed {
    pub installed: Vec<String>,
    pub skipped: Vec<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct Migrated {
    pub copied: Vec<String>,
    pub skipped: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub enum Deleted {
    Done {
        detached: Vec<String>,
    },
    /// Agents still use it and `force` wasn't given.
    InUse(Vec<String>),
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct GeneratedSkill {
    pub name: String,
    pub description: String,
    pub body: String,
}

fn valid(name: &str) -> Result<String> {
    validate_name(name)
}

fn dir_of(store: &Path, name: &str) -> PathBuf {
    store.join(name)
}

fn exists_in(store: &Path, name: &str) -> bool {
    valid(name).is_ok_and(|n| dir_of(store, &n).join("SKILL.md").is_file())
}

/// Names of the skills in the global store.
pub fn names_in(store: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(store)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join("SKILL.md").is_file())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    v.sort();
    v
}

pub fn exists(name: &str) -> bool {
    exists_in(&store(), name)
}

/// Where the skill was installed from, if it was installed from a source.
fn source_of(dir: &Path) -> Option<String> {
    let v: Value = fsutil::read_json(&dir.join(SOURCE_FILE))?;
    v.get("source").and_then(Value::as_str).map(String::from)
}

/// Names of the agents (built-in and global) that attach the skill.
fn attached_to(agents: &IndexMap<String, AgentDef>, name: &str) -> Vec<String> {
    agents
        .values()
        .filter(|a| a.skills.iter().any(|s| s.name == name))
        .map(|a| a.name.clone())
        .collect()
}

fn detail_in(store: &Path, agents: &IndexMap<String, AgentDef>, name: &str) -> Result<SkillDetail> {
    let name = valid(name)?;
    let dir = dir_of(store, &name);
    let Some((_, description, raw)) = read_skill(&dir) else {
        return Err(coded(
            "NOT_FOUND",
            format!("no skill named \"{name}\" in the library"),
        ));
    };
    let (mut files, scripts) = files_of(&dir);
    files.retain(|f| f != SOURCE_FILE);
    Ok(SkillDetail {
        source: source_of(&dir),
        attached_to: attached_to(agents, &name),
        description,
        skill_md: raw,
        files,
        scripts,
        name,
    })
}

pub fn list_in(store: &Path, agents: &IndexMap<String, AgentDef>) -> Vec<SkillRow> {
    names_in(store)
        .into_iter()
        .filter_map(|n| detail_in(store, agents, &n).ok())
        .map(|d| SkillRow {
            name: d.name,
            description: d.description,
            scripts: d.scripts,
            source: d.source,
            attached_to: d.attached_to,
        })
        .collect()
}

pub fn get_in(
    store: &Path,
    agents: &IndexMap<String, AgentDef>,
    name: &str,
) -> Result<SkillDetail> {
    detail_in(store, agents, name)
}

fn write_skill_md(dir: &Path, name: &str, description: &str, body: &str) -> Result<()> {
    fsutil::write_atomic(
        &dir.join("SKILL.md"),
        render_skill_md(name, description, body)?.as_bytes(),
    )
}

pub fn create_in(
    store: &Path,
    agents: &IndexMap<String, AgentDef>,
    name: &str,
    description: &str,
    body: &str,
) -> Result<SkillDetail> {
    let name = valid(name)?;
    let (description, body) = text_fields(description, body)?;
    fsutil::ensure_dir(store)?;
    let dir = dir_of(store, &name);
    if fs::create_dir(&dir).is_err() {
        return Err(coded(
            "CONFLICT",
            format!("the library already has a skill named \"{name}\""),
        ));
    }
    write_skill_md(&dir, &name, &description, &body)?;
    detail_in(store, agents, &name)
}

pub fn update_in(
    store: &Path,
    agents: &IndexMap<String, AgentDef>,
    name: &str,
    description: &str,
    body: &str,
) -> Result<SkillDetail> {
    let name = valid(name)?;
    let (description, body) = text_fields(description, body)?;
    if !exists_in(store, &name) {
        return Err(coded(
            "NOT_FOUND",
            format!("no skill named \"{name}\" in the library"),
        ));
    }
    write_skill_md(&dir_of(store, &name), &name, &description, &body)?;
    detail_in(store, agents, &name)
}

/// Checks the skill can go, unless agents use it and `force` isn't set. Detaching the agents and then removing the
/// folder (`remove_folder`) is the caller's job (`Deleted::Done` lists the global agents that still name it).
pub fn delete_in(
    store: &Path,
    agents: &IndexMap<String, AgentDef>,
    name: &str,
    force: bool,
) -> Result<Deleted> {
    let name = valid(name)?;
    if !exists_in(store, &name) {
        return Err(coded(
            "NOT_FOUND",
            format!("no skill named \"{name}\" in the library"),
        ));
    }
    let users: Vec<String> = agents
        .values()
        .filter(|a| a.source == Layer::Global && a.skills.iter().any(|s| s.name == name))
        .map(|a| a.name.clone())
        .collect();
    if !users.is_empty() && !force {
        return Ok(Deleted::InUse(users));
    }
    Ok(Deleted::Done { detached: users })
}

/// Remove the skill's folder; call after the agents were detached.
fn remove_folder(store: &Path, name: &str) -> Result<()> {
    fsutil::remove_path(&dir_of(store, name))
}

/// The agent as an input with `skill` removed from its skills.
fn without_skill(a: &AgentDef, skill: &str) -> AgentInput {
    AgentInput {
        name: a.name.clone(),
        description: a.description.clone(),
        model: a.model.clone(),
        effort: a.effort.clone(),
        tools: a.tools.clone(),
        skills: a
            .skills
            .iter()
            .filter(|s| s.name != skill)
            .cloned()
            .collect::<Vec<AgentSkill>>(),
        group: a.group.clone(),
        prompt: a.prompt.clone(),
    }
}

// ---------------------------------------------------------------- the real store

fn global_agents() -> IndexMap<String, AgentDef> {
    library::load_agents(None)
}

/// Present once the projects' skills were copied over, so a skill deleted later isn't brought back.
const MARKER: &str = ".migrated";

/// Copy the projects' skills over the first time only (no marker yet), then write the marker.
pub fn ensure_migrated() {
    let paths: Vec<PathBuf> = projects::list_projects()
        .into_iter()
        .map(|p| PathBuf::from(p.path))
        .collect();
    if let Some(m) = migrate_once_from(&store(), &paths).filter(|m| !m.copied.is_empty()) {
        eprintln!(
            "[skills] copied {} project skill(s) into the library: {}",
            m.copied.len(),
            m.copied.join(", ")
        );
    }
}

pub fn list() -> Vec<SkillRow> {
    ensure_migrated();
    list_in(&store(), &global_agents())
}

pub fn get(name: &str) -> Result<SkillDetail> {
    ensure_migrated();
    get_in(&store(), &global_agents(), name)
}

pub fn create(name: &str, description: &str, body: &str) -> Result<SkillDetail> {
    ensure_migrated();
    create_in(&store(), &global_agents(), name, description, body)
}

pub fn update(name: &str, description: &str, body: &str) -> Result<SkillDetail> {
    update_in(&store(), &global_agents(), name, description, body)
}

/// Delete a skill; with `force`, also take its name out of the global agent files that list it.
pub fn delete(name: &str, force: bool) -> Result<Deleted> {
    let agents = global_agents();
    let out = delete_in(&store(), &agents, name, force)?;
    if let Deleted::Done { detached } = &out {
        for a in detached.iter().filter_map(|n| agents.get(n)) {
            library::save_agent(Layer::Global, &without_skill(a, name), None)?;
        }
        remove_folder(&store(), &valid(name)?)?;
    }
    Ok(out)
}

pub async fn preview(source: &str) -> Result<Preview> {
    preview_in(&store(), source).await
}

pub fn install(preview_id: &str, names: &[String], replace: bool) -> Result<Installed> {
    install_in(&store(), preview_id, names, replace)
}

/// Copy the chosen skills of a preview (what the user was shown, no new fetch) into the store.
pub fn install_in(
    store: &Path,
    preview_id: &str,
    names: &[String],
    replace: bool,
) -> Result<Installed> {
    let mut sel = select(preview_id, names)?;
    // A name the library can't hold is skipped, not a reason to lose the rest.
    let mut skipped: Vec<String> = vec![];
    sel.chosen.retain(|(n, _)| {
        valid(n).is_ok() || {
            skipped.push(n.clone());
            false
        }
    });
    if sel.chosen.is_empty() {
        return Err(coded(
            "BAD_REQUEST",
            format!(
                "these skills have names the library can't use: {}",
                skipped.join(", ")
            ),
        ));
    }
    let taken: Vec<&str> = sel
        .chosen
        .iter()
        .map(|(n, _)| n.as_str())
        .filter(|n| dir_of(store, n).exists())
        .collect();
    if !taken.is_empty() && !replace {
        return Err(coded(
            "CONFLICT",
            format!(
                "already in the library: {} (choose replace to overwrite)",
                taken.join(", ")
            ),
        ));
    }
    fsutil::ensure_dir(store)?;
    for (name, rel) in &sel.chosen {
        let target = dir_of(store, name);
        fsutil::remove_path(&target)?;
        copy_dir(&sel.source_dir(rel), &target)?;
        let record = json!({ "source": sel.meta.source, "url": sel.meta.url, "ref": sel.meta.reference, "sha": sel.meta.sha, "installedAt": now() });
        fsutil::write_json(&target.join(SOURCE_FILE), &record)?;
    }
    sel.cleanup();
    let installed: Vec<String> = sel.chosen.iter().map(|(n, _)| n.clone()).collect();
    let mut skipped: Vec<String> = sel
        .meta
        .skills
        .iter()
        .map(|(n, _)| n.clone())
        .filter(|n| !installed.contains(n))
        .collect();
    skipped.dedup();
    Ok(Installed { installed, skipped })
}

// ---------------------------------------------------------------- migration

/// Copy the skills of the given project folders into the store. Never overwrites, never touches the projects.
/// Shipyard's own guides and lessons (they are written into projects by runs) are not copied.
pub fn migrate_from(store: &Path, project_paths: &[PathBuf]) -> Migrated {
    let mut out = Migrated::default();
    for path in project_paths {
        for s in project::list(path) {
            if out.copied.contains(&s.name) || out.skipped.contains(&s.name) {
                continue;
            }
            let src = path.join(SKILLS_DIR).join(&s.name);
            let own = s.name == "project-playbook"
                || s.name.starts_with("lessons-")
                || fsutil::read_text(&src.join("SKILL.md")).is_some_and(|t| t.contains(GUIDE_MARK));
            if own || valid(&s.name).is_err() {
                continue;
            }
            if dir_of(store, &s.name).exists() {
                out.skipped.push(s.name);
            } else if copy_dir(&src, &dir_of(store, &s.name)).is_ok() {
                out.copied.push(s.name);
            } else {
                let _ = fsutil::remove_path(&dir_of(store, &s.name));
            }
        }
    }
    out
}

/// A forced run: copies what the store doesn't have yet and writes the marker.
pub fn migrate() -> Migrated {
    let paths: Vec<PathBuf> = projects::list_projects()
        .into_iter()
        .map(|p| PathBuf::from(p.path))
        .collect();
    let out = migrate_from(&store(), &paths);
    let _ = mark_migrated(&store());
    out
}

fn mark_migrated(store: &Path) -> Result<()> {
    fsutil::write_atomic(&store.join(MARKER), b"")
}

/// `migrate_from` unless the marker says it already ran; writes the marker.
fn migrate_once_from(store: &Path, project_paths: &[PathBuf]) -> Option<Migrated> {
    if store.join(MARKER).exists() {
        return None;
    }
    let out = migrate_from(store, project_paths);
    let _ = mark_migrated(store);
    Some(out)
}

// ---------------------------------------------------------------- runs

/// Copy the named skills into `<worktree>/.claude/skills/<name>`, skipping ones the worktree already has (the
/// project wins) and ones the library doesn't. Returns the placed paths, to be taken out before committing. A folder there that git doesn't track is a leftover and is replaced.
/// Copies, never links, and leaves out the source record.
pub fn place_into_from(store: &Path, worktree: &Path, names: &[String]) -> Vec<String> {
    let mut placed = vec![];
    for name in names {
        let rel = format!("{SKILLS_DIR}/{name}");
        let dst = worktree.join(&rel);
        if !exists_in(store, name) {
            continue;
        }
        if exists_at(worktree, &rel) {
            // Not in the project's last commit: left over from an earlier placement, so it isn't the project's.
            if is_untracked(worktree, &rel) {
                let _ = fsutil::remove_path(&dst);
            } else {
                continue;
            }
        }
        if copy_dir(&dir_of(store, name), &dst).is_err() {
            let _ = fsutil::remove_path(&dst);
            continue;
        }
        let _ = fsutil::remove_path(&dst.join(SOURCE_FILE));
        placed.push(rel);
    }
    placed
}

/// True only when git ran fine and knows nothing under `rel` (a plain folder that isn't a repo counts as tracked).
fn is_untracked(worktree: &Path, rel: &str) -> bool {
    std::process::Command::new("git")
        .args(["ls-files", "--", rel])
        .current_dir(worktree)
        .output()
        .is_ok_and(|o| o.status.success() && o.stdout.iter().all(u8::is_ascii_whitespace))
}

pub fn place_into(worktree: &Path, names: &[String]) -> Vec<String> {
    place_into_from(&store(), worktree, names)
}

// ---------------------------------------------------------------- generate

const SKILL_RULES: &str = "\
You write Claude Code skills for Shipyard. A skill is a folder with a SKILL.md that agents load when its description matches their task. \
Reply with only one JSON object matching the schema, no prose, no code fences.\n\
Write one skill with these fields:\n\
- name: lowercase letters, digits and dashes, 2 to 60 characters (e.g. release-checklist).\n\
- description: one or two sentences saying what the skill does and when to use it (agents choose skills by it).\n\
- body: the markdown instructions, written to the agent that loads it: steps, rules, examples. No frontmatter.";

fn skill_schema() -> Value {
    json!({
        "type": "object",
        "required": ["name", "description", "body"],
        "properties": { "name": { "type": "string" }, "description": { "type": "string" }, "body": { "type": "string" } },
        "additionalProperties": false
    })
}

/// Ask the model for a skill. Nothing is saved; `run` makes the model call.
pub async fn generate_skill<F, Fut>(
    description: &str,
    ctx: &GenContext,
    run: F,
) -> Result<GeneratedSkill>
where
    F: FnOnce(ModelRequest) -> Fut,
    Fut: Future<Output = AgentResult>,
{
    let description = generate::validate_description(description)?;
    let mut system = SKILL_RULES.to_string();
    if !ctx.existing.is_empty() {
        system.push_str(&format!(
            "\n\nDo not reuse these names: {}.",
            ctx.existing.join(", ")
        ));
    }
    let res = run(ModelRequest {
        system_prompt: system,
        prompt: description,
        model: ctx.model.clone(),
        json_schema: skill_schema(),
    })
    .await;
    let v = generate::extract_json(&res)?;
    let field = |k: &str| {
        v.get(k)
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    };
    let (name, description, body) = (field("name"), field("description"), field("body"));
    if valid(&name).is_err() {
        bail!(
            "generated skill is invalid: name \"{name}\" must be lowercase letters, digits, dashes"
        );
    }
    if description.is_empty() || body.is_empty() {
        bail!("generated skill is invalid: the description or the instructions are empty");
    }
    Ok(GeneratedSkill {
        name,
        description,
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::super::testutil::{skill, tmp};
    use super::*;

    fn agent(name: &str, layer: Layer, skills: &[&str]) -> AgentDef {
        AgentDef {
            name: name.into(),
            description: "d".into(),
            model: None,
            effort: None,
            tools: vec!["Read".into()],
            skills: skills
                .iter()
                .map(|n| AgentSkill {
                    name: n.to_string(),
                    source: None,
                })
                .collect(),
            group: None,
            prompt: "p".into(),
            source: layer,
            path: String::new(),
            overrides: vec![],
        }
    }

    fn agents(list: Vec<AgentDef>) -> IndexMap<String, AgentDef> {
        list.into_iter().map(|a| (a.name.clone(), a)).collect()
    }

    fn code(e: anyhow::Error) -> &'static str {
        e.downcast_ref::<crate::error::Coded>()
            .map(|c| c.code)
            .unwrap_or("none")
    }

    #[test]
    fn crud_and_name_rules() {
        let store = tmp("crud").join("skills");
        let none = IndexMap::new();
        assert!(list_in(&store, &none).is_empty());
        for bad in ["", "A", "../x", "a/b", "-x", "has space", "x"] {
            assert_eq!(
                code(create_in(&store, &none, bad, "d", "b").unwrap_err()),
                "BAD_REQUEST",
                "{bad}"
            );
            assert_eq!(
                code(get_in(&store, &none, bad).unwrap_err()),
                "BAD_REQUEST",
                "{bad}"
            );
        }
        assert_eq!(
            code(create_in(&store, &none, "ok-name", " ", "b").unwrap_err()),
            "BAD_REQUEST"
        );
        assert_eq!(
            code(create_in(&store, &none, "ok-name", "d", " ").unwrap_err()),
            "BAD_REQUEST"
        );
        let made = create_in(&store, &none, " release-notes ", " Write notes ", "Step 1").unwrap();
        assert_eq!(
            (made.name.as_str(), made.description.as_str(), made.source),
            ("release-notes", "Write notes", None)
        );
        assert!(made.skill_md.contains("Step 1") && made.files == ["SKILL.md"]);
        assert_eq!(
            code(create_in(&store, &none, "release-notes", "d", "b").unwrap_err()),
            "CONFLICT"
        );
        assert_eq!(
            code(get_in(&store, &none, "nope-x").unwrap_err()),
            "NOT_FOUND"
        );

        let ag = agents(vec![agent("writer", Layer::Global, &["release-notes"])]);
        let up = update_in(&store, &ag, "release-notes", "New desc", "New body").unwrap();
        assert_eq!(
            (up.name.as_str(), up.description.as_str()),
            ("release-notes", "New desc")
        );
        assert_eq!(up.attached_to, ["writer"]);
        assert!(
            get_in(&store, &ag, "release-notes")
                .unwrap()
                .skill_md
                .contains("New body")
        );
        assert_eq!(
            code(update_in(&store, &ag, "missing-one", "d", "b").unwrap_err()),
            "NOT_FOUND"
        );
        assert_eq!(list_in(&store, &ag)[0].attached_to, ["writer"]);
    }

    #[test]
    fn delete_lists_agents_and_force_detaches() {
        let store = tmp("del").join("skills");
        let none = IndexMap::new();
        create_in(&store, &none, "polish", "d", "b").unwrap();
        let ag = agents(vec![
            agent("a1", Layer::Global, &["polish", "other"]),
            agent("b1", Layer::Builtin, &["polish"]),
            agent("c1", Layer::Global, &[]),
        ]);
        assert_eq!(
            delete_in(&store, &ag, "polish", false).unwrap(),
            Deleted::InUse(vec!["a1".into()])
        );
        assert!(exists_in(&store, "polish"));
        assert_eq!(
            delete_in(&store, &ag, "polish", true).unwrap(),
            Deleted::Done {
                detached: vec!["a1".into()]
            }
        );
        assert!(
            exists_in(&store, "polish"),
            "the folder goes last, after the agents are detached"
        );
        remove_folder(&store, "polish").unwrap();
        assert!(!exists_in(&store, "polish"));
        assert_eq!(
            code(delete_in(&store, &ag, "polish", true).unwrap_err()),
            "NOT_FOUND"
        );
        assert_eq!(
            code(delete_in(&store, &ag, "../x", true).unwrap_err()),
            "BAD_REQUEST"
        );
        let kept: Vec<String> = without_skill(&ag["a1"], "polish")
            .skills
            .into_iter()
            .map(|s| s.name)
            .collect();
        assert_eq!(kept, ["other"]);
    }

    #[tokio::test]
    async fn generate_with_a_fake_model() {
        let ctx = GenContext {
            model: "haiku".into(),
            existing: vec!["old".into()],
            skills: vec![],
        };
        let ok = AgentResult {
            ok: true,
            structured: Some(
                json!({ "name": "triage", "description": " Sort bugs ", "body": "1. Read" }),
            ),
            ..Default::default()
        };
        let seen = std::sync::Mutex::new(String::new());
        let g = generate_skill(" sort my bugs ", &ctx, |req| {
            *seen.lock().unwrap() = format!(
                "{}|{}|{}",
                req.model,
                req.prompt,
                req.system_prompt.contains("old")
            );
            async move { ok }
        })
        .await
        .unwrap();
        assert_eq!(
            g,
            GeneratedSkill {
                name: "triage".into(),
                description: "Sort bugs".into(),
                body: "1. Read".into()
            }
        );
        assert_eq!(seen.into_inner().unwrap(), "haiku|sort my bugs|true");
        let called = std::sync::atomic::AtomicBool::new(false);
        for d in ["", "  "] {
            let e = generate_skill(d, &ctx, |_| async {
                called.store(true, std::sync::atomic::Ordering::SeqCst);
                AgentResult::default()
            })
            .await
            .unwrap_err();
            assert_eq!(code(e), "BAD_REQUEST");
        }
        assert!(!called.load(std::sync::atomic::Ordering::SeqCst));
        let bad = AgentResult {
            ok: true,
            structured: Some(json!({ "name": "Bad Name", "description": "d", "body": "b" })),
            ..Default::default()
        };
        assert!(
            generate_skill("x", &ctx, |_| async move { bad })
                .await
                .is_err()
        );
        let failed = AgentResult {
            ok: false,
            error: Some("boom".into()),
            ..Default::default()
        };
        assert!(
            generate_skill("x", &ctx, |_| async move { failed })
                .await
                .unwrap_err()
                .to_string()
                .contains("boom")
        );
    }

    #[tokio::test]
    async fn preview_and_install_from_a_local_folder() {
        let root = tmp("inst");
        let store = root.join("skills");
        let src = root.join("src");
        skill(&src.join("skills/polish"), "polish", "Final pass");
        fs::write(src.join("skills/polish/run.sh"), "echo hi").unwrap();
        skill(&src.join("skills/critique"), "critique", "Review");
        let none = IndexMap::new();
        create_in(&store, &none, "critique", "mine", "mine").unwrap();

        let p = preview_in(&store, &src.display().to_string())
            .await
            .unwrap();
        assert_eq!(p.resolved, src.display().to_string());
        assert!(p.sha.is_none());
        let by = |n: &str| p.skills.iter().find(|s| s.name == n).unwrap();
        assert!(by("critique").exists && !by("polish").exists);
        assert_eq!(by("polish").scripts, ["run.sh"]);

        let e = install_in(&store, &p.id, &["critique".into()], false).unwrap_err();
        assert_eq!(code(e), "CONFLICT");
        assert_eq!(
            code(install_in(&store, &p.id, &[], false).unwrap_err()),
            "BAD_REQUEST"
        );
        assert_eq!(
            code(install_in(&store, &p.id, &["nope-x".into()], false).unwrap_err()),
            "BAD_REQUEST"
        );
        assert_eq!(
            code(install_in(&store, "zz", &["polish".into()], false).unwrap_err()),
            "BAD_REQUEST"
        );

        let done = install_in(&store, &p.id, &["polish".into()], false).unwrap();
        assert_eq!(
            (done.installed, done.skipped),
            (vec!["polish".to_string()], vec!["critique".to_string()])
        );
        let rec: Value =
            serde_json::from_slice(&fs::read(store.join("polish/.shipyard-source.json")).unwrap())
                .unwrap();
        assert_eq!(rec["source"], src.display().to_string());
        assert!(rec["installedAt"].is_string());
        let d = get_in(&store, &none, "polish").unwrap();
        assert_eq!(
            d.source.as_deref(),
            Some(src.display().to_string().as_str())
        );
        assert_eq!(
            d.files,
            ["SKILL.md", "run.sh"],
            "the source record isn't listed"
        );

        let done = install_in(&store, &p.id, &["critique".into()], true).unwrap();
        assert_eq!(done.installed, ["critique"]);
        assert!(get_in(&store, &none, "critique").unwrap().description == "Review");
    }

    #[test]
    fn migrate_copies_once_and_leaves_projects_alone() {
        let root = tmp("mig");
        let store = root.join("skills");
        let (p1, p2) = (root.join("p1"), root.join("p2"));
        skill(&p1.join(".claude/skills/polish"), "polish", "p1 copy");
        skill(&p1.join(".claude/skills/lessons-eng"), "lessons-eng", "x");
        fs::create_dir_all(p1.join(".claude/skills/a-guide")).unwrap();
        fs::write(
            p1.join(".claude/skills/a-guide/SKILL.md"),
            format!(
                "---\nname: a-guide\ndescription: g\n---\n<!-- {GUIDE_MARK}; edit freely. -->\nx"
            ),
        )
        .unwrap();
        skill(&p2.join(".claude/skills/polish"), "polish", "p2 copy");
        skill(&p2.join(".claude/skills/critique"), "critique", "c");
        let paths = [p1.clone(), p2.clone(), root.join("gone")];
        let m = migrate_from(&store, &paths);
        assert_eq!(m.copied, ["polish", "critique"]);
        assert!(m.skipped.is_empty());
        assert!(
            fs::read_to_string(store.join("polish/SKILL.md"))
                .unwrap()
                .contains("p1 copy")
        );
        assert!(!store.join("lessons-eng").exists() && !store.join("a-guide").exists());
        let again = migrate_from(&store, &paths);
        assert!(again.copied.is_empty());
        assert_eq!(again.skipped, ["polish", "critique"]);
        assert!(
            p1.join(".claude/skills/polish/SKILL.md").is_file()
                && p2.join(".claude/skills/critique/SKILL.md").is_file()
        );
    }

    #[test]
    fn migration_runs_once_and_does_not_bring_back_deleted_skills() {
        let root = tmp("mig-once");
        let store = root.join("skills");
        let p1 = root.join("p1");
        skill(&p1.join(".claude/skills/polish"), "polish", "p");
        let paths = [p1];
        assert_eq!(
            migrate_once_from(&store, &paths).unwrap().copied,
            ["polish"]
        );
        assert!(store.join(MARKER).exists());
        assert!(!names_in(&store).contains(&MARKER.to_string()));
        fs::remove_dir_all(store.join("polish")).unwrap();
        assert!(migrate_once_from(&store, &paths).is_none());
        assert!(!store.join("polish").exists());
        assert_eq!(
            migrate_from(&store, &paths).copied,
            ["polish"],
            "a forced run still copies"
        );
    }

    #[test]
    fn place_into_prefers_the_project_skip_missing_and_leaves_no_source_record() {
        let root = tmp("place");
        let store = root.join("skills");
        let wt = root.join("wt");
        let none = IndexMap::new();
        create_in(&store, &none, "polish", "global", "b").unwrap();
        create_in(&store, &none, "critique", "global", "b").unwrap();
        fs::write(store.join("polish/.shipyard-source.json"), "{}").unwrap();
        skill(&wt.join(".claude/skills/critique"), "critique", "project");
        let names: Vec<String> = ["polish", "critique", "missing-one", "../x"]
            .map(String::from)
            .to_vec();
        let placed = place_into_from(&store, &wt, &names);
        assert_eq!(placed, [".claude/skills/polish"]);
        assert!(wt.join(".claude/skills/polish/SKILL.md").is_file());
        assert!(
            !wt.join(".claude/skills/polish/.shipyard-source.json")
                .exists()
        );
        assert!(
            fs::read_to_string(wt.join(".claude/skills/critique/SKILL.md"))
                .unwrap()
                .contains("project")
        );
        assert!(!wt.join(".claude/skills/polish").is_symlink());
    }

    #[test]
    fn place_into_replaces_an_untracked_leftover_but_keeps_tracked_project_skills() {
        let root = tmp("stale");
        let store = root.join("skills");
        let wt = root.join("wt");
        let none = IndexMap::new();
        create_in(&store, &none, "polish", "global", "b").unwrap();
        create_in(&store, &none, "critique", "global", "b").unwrap();
        skill(&wt.join(".claude/skills/critique"), "critique", "project");
        skill(&wt.join(".claude/skills/polish"), "polish", "leftover");
        let git = |args: &[&str]| {
            assert!(
                std::process::Command::new("git")
                    .args(args)
                    .current_dir(&wt)
                    .output()
                    .unwrap()
                    .status
                    .success()
            )
        };
        git(&["init", "-q"]);
        git(&["add", ".claude/skills/critique"]);
        git(&[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@l",
            "commit",
            "-qm",
            "x",
        ]);
        let names: Vec<String> = ["polish", "critique"].map(String::from).to_vec();
        assert_eq!(
            place_into_from(&store, &wt, &names),
            [".claude/skills/polish"]
        );
        assert!(
            fs::read_to_string(wt.join(".claude/skills/polish/SKILL.md"))
                .unwrap()
                .contains("global")
        );
        assert!(
            fs::read_to_string(wt.join(".claude/skills/critique/SKILL.md"))
                .unwrap()
                .contains("project")
        );
    }

    #[test]
    fn install_skips_names_it_cannot_hold() {
        let root = tmp("badname");
        let store = root.join("skills");
        let src = root.join("src");
        skill(&src.join("a"), "good-one", "g");
        skill(&src.join("b"), "x", "b");
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let p = rt
            .block_on(preview_in(&store, &src.display().to_string()))
            .unwrap();
        let names: Vec<String> = p.skills.iter().map(|s| s.name.clone()).collect();
        let done = install_in(&store, &p.id, &names, false).unwrap();
        assert_eq!(done.installed, ["good-one"]);
        assert!(store.join("good-one/SKILL.md").is_file());
    }
}
