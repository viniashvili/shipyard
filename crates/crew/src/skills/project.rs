//! Skills of a project (`.claude/skills/<name>/SKILL.md`): list them, install chosen skills of a preview by copying
//! their folders, write one by hand, remove one. Runs only see committed files, so each change can commit just the
//! skill's paths.

use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};
use serde::Serialize;

use super::{
    Preview, Selection, SkillInfo, blocking, copy_dir, exists_at, list_dir, preview_in,
    render_skill_md, select, text_fields, validate_name,
};
use crate::error::coded;
use crate::fsutil::{self, asyncfs};
use crate::git;
use crate::paths::expand_home;
use crate::types::AgentDef;

pub(crate) const SKILLS_DIR: &str = ".claude/skills";
/// Where `npx skills` keeps the real folders that `.claude/skills` links to.
const AGENTS_SKILLS_DIR: &str = ".agents/skills";
const LOCK_FILE: &str = "skills-lock.json";

/// What an install, create or remove did.
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub names: Vec<String>,
    /// A commit was made with just these changes.
    pub committed: bool,
}

/// A skill the project's agents say they use that the project doesn't have.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NeededSkill {
    pub name: String,
    pub source: Option<String>,
    /// The agents that use it.
    pub agents: Vec<String>,
}

fn skills_dir(project: &Path) -> PathBuf {
    project.join(SKILLS_DIR)
}

fn not_found(name: &str) -> anyhow::Error {
    coded(
        "NOT_FOUND",
        format!("no skill named \"{name}\" in this project"),
    )
}

/// Names that could escape the skills folder.
fn unsafe_name(name: &str) -> bool {
    name.is_empty() || name.contains('/') || name.contains("..")
}

/// Skills installed in the project, sorted by name.
pub fn list(project: &Path) -> Vec<SkillInfo> {
    list_dir(&skills_dir(project))
}

/// Skills in the user's personal `~/.claude/skills`, offered as sources.
pub fn personal() -> Vec<SkillInfo> {
    list_dir(&expand_home("~/.claude/skills"))
}

/// The project paths of an installed skill: its `.claude/skills` entry and, for an `npx skills` link, the folder it points to.
fn skill_paths(project: &Path, name: &str) -> Vec<String> {
    let mut paths = vec![format!("{SKILLS_DIR}/{name}")];
    if skills_dir(project).join(name).is_symlink()
        && project.join(AGENTS_SKILLS_DIR).join(name).is_dir()
    {
        paths.push(format!("{AGENTS_SKILLS_DIR}/{name}"));
    }
    paths
}

/// Agents work on a copy of the last commit, so a skill must be committed, as it is now, to reach them.
/// With `commit`, commit just its files; otherwise refuse with code NOT_COMMITTED.
pub async fn ensure_committed(project: &Path, name: &str, commit: bool) -> Result<()> {
    let (root, n) = (project.to_path_buf(), name.to_string());
    let paths = blocking(move || {
        let installed = !unsafe_name(&n) && skills_dir(&root).join(&n).join("SKILL.md").is_file();
        installed.then(|| skill_paths(&root, &n))
    })
    .await?;
    let Some(paths) = paths else {
        return Err(not_found(name));
    };
    let mut status = vec!["status", "--porcelain", "--"];
    status.extend(paths.iter().map(String::as_str));
    let pending = !git::git(project, &status, false)
        .await?
        .stdout
        .trim()
        .is_empty();
    if !pending {
        return Ok(());
    }
    if !commit {
        return Err(coded(
            "NOT_COMMITTED",
            format!("{name} isn't committed, so agents can't see it"),
        ));
    }
    git::commit_paths(project, &paths, &format!("Add skill {name}")).await?;
    Ok(())
}

/// Fetch a source and list the skills in it. Nothing is installed.
pub async fn preview(project: &Path, input: &str) -> Result<Preview> {
    preview_in(&skills_dir(project), input).await
}

/// Remove an installed skill entry: the folder, or the link and, for `npx skills`, the folder it points to.
/// Returns the project-relative paths that changed.
fn remove_entry(project: &Path, name: &str) -> Result<Vec<String>> {
    let entry = skills_dir(project).join(name);
    let mut changed = vec![format!("{SKILLS_DIR}/{name}")];
    if entry.is_symlink() {
        let target = std::fs::read_link(&entry)?;
        fsutil::remove_path(&entry)?;
        let real = entry.parent().map(|p| p.join(&target)).unwrap_or(target);
        let agents = project.join(AGENTS_SKILLS_DIR).join(name);
        if real
            .canonicalize()
            .ok()
            .zip(agents.canonicalize().ok())
            .is_some_and(|(a, b)| a == b)
        {
            fsutil::remove_path(&agents)?;
            changed.push(format!("{AGENTS_SKILLS_DIR}/{name}"));
        }
    } else if entry.is_dir() {
        fsutil::remove_path(&entry)?;
    } else {
        return Err(not_found(name));
    }
    if drop_lock_entry(project, name)? {
        changed.push(LOCK_FILE.into());
    }
    Ok(changed)
}

/// `npx skills` records installed skills in skills-lock.json; forget this one so it isn't restored.
fn drop_lock_entry(project: &Path, name: &str) -> Result<bool> {
    let path = project.join(LOCK_FILE);
    let Some(raw) = fsutil::read_text(&path) else {
        return Ok(false);
    };
    let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return Ok(false);
    };
    let removed = v
        .get_mut("skills")
        .and_then(|s| s.as_object_mut())
        .and_then(|m| m.remove(name))
        .is_some();
    if removed {
        fsutil::write_atomic(
            &path,
            format!("{}\n", serde_json::to_string_pretty(&v)?).as_bytes(),
        )?;
    }
    Ok(removed)
}

/// Skills named by `agents` that aren't installed in the project, each once (the first source given wins).
pub fn needed<'a>(
    project: &Path,
    agents: impl IntoIterator<Item = &'a AgentDef>,
) -> Vec<NeededSkill> {
    let installed: Vec<String> = list(project).into_iter().map(|s| s.name).collect();
    let mut out: Vec<NeededSkill> = vec![];
    for a in agents {
        for s in a.skills.iter().filter(|s| !installed.contains(&s.name)) {
            match out.iter_mut().find(|n| n.name == s.name) {
                Some(n) => {
                    n.agents.push(a.name.clone());
                    if n.source.is_none() {
                        n.source = s.source.clone();
                    }
                }
                None => out.push(NeededSkill {
                    name: s.name.clone(),
                    source: s.source.clone(),
                    agents: vec![a.name.clone()],
                }),
            }
        }
    }
    out
}

/// Install the needed skills named in `names` from their sources (a personal skill of the same name when an agent
/// gives none), committing each. Stops at the first one that can't be installed.
pub async fn install_needed(
    project: &Path,
    needed: &[NeededSkill],
    names: &[String],
) -> Result<Change> {
    let mut installed = vec![];
    let mut committed = false;
    for n in needed.iter().filter(|n| names.contains(&n.name)) {
        let personal = expand_home("~/.claude/skills").join(&n.name);
        let md = personal.join("SKILL.md");
        let has_personal = blocking(move || md.is_file()).await?;
        let source = match &n.source {
            Some(s) => s.clone(),
            None if has_personal => personal.display().to_string(),
            None => bail!(
                "no source for skill \"{}\": add one to the agent ({}) or install it from the Skills tab",
                n.name,
                n.agents.join(", ")
            ),
        };
        let p = preview(project, &source)
            .await
            .map_err(|e| anyhow!("{}: {e}", n.name))?;
        if !p.skills.iter().any(|s| s.name == n.name) {
            bail!("skill \"{}\" isn't in {source}", n.name);
        }
        let c = install(project, &p.id, std::slice::from_ref(&n.name), false, true).await?;
        committed |= c.committed;
        installed.extend(c.names);
    }
    Ok(Change {
        names: installed,
        committed,
    })
}

/// Copy the selection into the project's skills folder, replacing taken names when `replace`.
/// Returns the project-relative paths that changed.
fn copy_selection(project: &Path, sel: &Selection, replace: bool) -> Result<Vec<String>> {
    let target = skills_dir(project);
    let taken: Vec<&str> = sel
        .chosen
        .iter()
        .map(|(n, _)| n.as_str())
        .filter(|n| exists_at(&target, n))
        .collect();
    if !taken.is_empty() && !replace {
        return Err(coded(
            "CONFLICT",
            format!(
                "already installed: {} (choose replace to overwrite)",
                taken.join(", ")
            ),
        ));
    }
    fsutil::ensure_dir(&target)?;
    let mut changed = vec![];
    for (name, rel) in &sel.chosen {
        if taken.contains(&name.as_str()) {
            changed.extend(remove_entry(project, name)?);
        }
        copy_dir(&sel.source_dir(rel), &target.join(name))?;
        changed.push(format!("{SKILLS_DIR}/{name}"));
    }
    sel.cleanup();
    Ok(changed)
}

/// Install the chosen skills of a preview into the project; `replace` overwrites ones already installed.
pub async fn install(
    project: &Path,
    preview_id: &str,
    names: &[String],
    replace: bool,
    commit: bool,
) -> Result<Change> {
    let (root, id, wanted) = (
        project.to_path_buf(),
        preview_id.to_string(),
        names.to_vec(),
    );
    let (names, changed) = blocking(move || {
        let sel = select(&id, &wanted)?;
        let changed = copy_selection(&root, &sel, replace)?;
        Ok::<_, anyhow::Error>((
            sel.chosen
                .iter()
                .map(|(n, _)| n.clone())
                .collect::<Vec<String>>(),
            changed,
        ))
    })
    .await??;
    let committed = commit
        && git::commit_paths(
            project,
            &changed,
            &format!(
                "Add skill{} {}",
                if names.len() > 1 { "s" } else { "" },
                names.join(", ")
            ),
        )
        .await?;
    Ok(Change { names, committed })
}

/// Write a new skill by hand (`.claude/skills/<name>/SKILL.md`), committed so runs see it.
pub async fn create(project: &Path, name: &str, description: &str, body: &str) -> Result<Change> {
    let name = validate_name(name)?;
    let (description, body) = text_fields(description, body)?;
    let dir = skills_dir(project).join(&name);
    let taken = dir.clone();
    if blocking(move || taken.exists()).await? {
        return Err(coded(
            "CONFLICT",
            format!("the project already has a skill named \"{name}\""),
        ));
    }
    asyncfs::write_atomic(
        &dir.join("SKILL.md"),
        render_skill_md(&name, &description, &body)?.into_bytes(),
    )
    .await?;
    let committed = git::commit_paths(
        project,
        &[format!("{SKILLS_DIR}/{name}")],
        &format!("Add skill {name}"),
    )
    .await?;
    Ok(Change {
        names: vec![name],
        committed,
    })
}

/// Remove an installed skill (and, for an `npx skills` link, its folder), optionally committing the removal.
pub async fn remove(project: &Path, name: &str, commit: bool) -> Result<Change> {
    if unsafe_name(name) {
        return Err(coded("BAD_REQUEST", "invalid skill name"));
    }
    let (root, n) = (project.to_path_buf(), name.to_string());
    let changed = blocking(move || remove_entry(&root, &n)).await??;
    let committed =
        commit && git::commit_paths(project, &changed, &format!("Remove skill {name}")).await?;
    Ok(Change {
        names: vec![name.to_string()],
        committed,
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::super::testutil::{repo, skill, tmp};
    use super::*;

    fn agent(name: &str, skills: &[(&str, Option<&str>)]) -> AgentDef {
        AgentDef {
            name: name.into(),
            description: String::new(),
            model: None,
            effort: None,
            tools: vec![],
            skills: skills
                .iter()
                .map(|(n, s)| crate::types::AgentSkill {
                    name: n.to_string(),
                    source: s.map(String::from),
                })
                .collect(),
            group: None,
            prompt: String::new(),
            source: crate::types::Layer::Project,
            path: String::new(),
            overrides: vec![],
        }
    }

    #[test]
    fn needed_lists_missing_skills_once_with_their_agents() {
        let root = tmp("needed");
        skill(&root.join(".claude/skills/polish"), "polish", "p");
        let agents = [
            agent("designer", &[("impeccable", None), ("polish", None)]),
            agent("frontend", &[("impeccable", Some("pbakaus/impeccable"))]),
        ];
        let n = needed(&root, agents.iter());
        assert_eq!(
            n,
            [NeededSkill {
                name: "impeccable".into(),
                source: Some("pbakaus/impeccable".into()),
                agents: vec!["designer".into(), "frontend".into()]
            }]
        );
    }

    #[tokio::test]
    async fn install_needed_refuses_a_skill_without_a_source() {
        let root = tmp("nosource");
        let n = [NeededSkill {
            name: "no-such-skill-xyz".into(),
            source: None,
            agents: vec!["designer".into()],
        }];
        let e = install_needed(&root, &n, &["no-such-skill-xyz".into()])
            .await
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("no source for skill \"no-such-skill-xyz\"") && e.contains("designer"),
            "{e}"
        );
    }

    #[tokio::test]
    async fn preview_install_and_remove_from_a_local_folder() {
        let project = repo("proj").await;
        fs::write(project.join("unrelated.txt"), "the user's own work").unwrap();
        let src = tmp("src");
        skill(&src.join("skills/polish"), "polish", "Final pass");
        fs::write(src.join("skills/polish/run.sh"), "echo hi").unwrap();
        skill(&src.join("skills/critique"), "critique", "Review");

        let p = preview(&project, &src.display().to_string()).await.unwrap();
        assert_eq!(
            p.skills.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["critique", "polish"]
        );
        let polish = &p.skills[1];
        assert_eq!(polish.scripts, ["run.sh"]);
        assert!(polish.skill_md.contains("Final pass") && !polish.exists);

        let done = install(&project, &p.id, &["polish".into()], false, true)
            .await
            .unwrap();
        assert!(done.committed);
        assert!(project.join(".claude/skills/polish/SKILL.md").is_file());
        let log = git::git(
            &project,
            &["log", "-1", "--name-only", "--format=%s"],
            false,
        )
        .await
        .unwrap()
        .stdout;
        assert!(
            log.contains("Add skill polish") && log.contains(".claude/skills/polish/run.sh"),
            "{log}"
        );
        assert!(
            !log.contains("unrelated.txt"),
            "only the skill is committed: {log}"
        );
        assert_eq!(
            list(&project)
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>(),
            ["polish"]
        );

        // Installing again needs `replace`.
        let p = preview(&project, &src.display().to_string()).await.unwrap();
        assert!(p.skills[1].exists);
        let e = install(&project, &p.id, &["polish".into()], false, true)
            .await
            .unwrap_err()
            .to_string();
        assert!(e.contains("already installed"), "{e}");
        assert!(
            install(&project, &p.id, &["polish".into()], true, false)
                .await
                .is_ok()
        );

        let gone = remove(&project, "polish", true).await.unwrap();
        assert!(gone.committed && !project.join(".claude/skills/polish").exists());
        assert!(remove(&project, "polish", true).await.is_err());
        assert!(
            git::is_dirty(&project).await.unwrap(),
            "the user's unrelated file is still uncommitted"
        );
        let _ = fs::remove_dir_all(&project);
        let _ = fs::remove_dir_all(&src);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn removing_an_npx_skills_link_cleans_up_its_folder_and_lock_entry() {
        let project = repo("npx").await;
        skill(&project.join(".agents/skills/animate"), "animate", "a");
        fs::create_dir_all(project.join(".claude/skills")).unwrap();
        std::os::unix::fs::symlink(
            "../../.agents/skills/animate",
            project.join(".claude/skills/animate"),
        )
        .unwrap();
        fs::write(
            project.join("skills-lock.json"),
            r#"{"skills":{"animate":{"source":"x"},"other":{"source":"y"}}}"#,
        )
        .unwrap();
        git::git(&project, &["add", "."], false).await.unwrap();
        git::git(&project, &["commit", "-qm", "skills"], false)
            .await
            .unwrap();
        assert!(list(&project)[0].linked);

        remove(&project, "animate", true).await.unwrap();
        assert!(!project.join(".agents/skills/animate").exists());
        let lock = fs::read_to_string(project.join("skills-lock.json")).unwrap();
        assert!(
            !lock.contains("animate") && lock.contains("other"),
            "{lock}"
        );
        assert!(
            !git::is_dirty(&project).await.unwrap(),
            "link, folder and lock change are all committed"
        );
        let _ = fs::remove_dir_all(&project);
    }

    #[tokio::test]
    async fn setup_needs_the_skill_committed() {
        let project = repo("commit").await;
        skill(&project.join(".claude/skills/tidy"), "tidy", "t");
        let e = ensure_committed(&project, "tidy", false)
            .await
            .unwrap_err()
            .to_string();
        assert!(e.contains("isn't committed"), "{e}");
        ensure_committed(&project, "tidy", true).await.unwrap();
        assert!(
            ensure_committed(&project, "tidy", false).await.is_ok(),
            "committed now"
        );
        fs::write(
            project.join(".claude/skills/tidy/SKILL.md"),
            "---\nname: tidy\n---\nchanged",
        )
        .unwrap();
        assert!(
            ensure_committed(&project, "tidy", false).await.is_err(),
            "a changed skill counts as uncommitted"
        );
        assert!(
            ensure_committed(&project, "ghost", true)
                .await
                .unwrap_err()
                .to_string()
                .contains("no skill")
        );
        let _ = fs::remove_dir_all(&project);
    }

    #[tokio::test]
    async fn install_rejects_bad_or_expired_previews() {
        let p = std::env::temp_dir();
        assert!(
            install(&p, "../etc", &["x".into()], false, false)
                .await
                .is_err()
        );
        assert!(
            install(&p, "00ff", &["x".into()], false, false)
                .await
                .unwrap_err()
                .to_string()
                .contains("expired")
        );
        assert!(install(&p, "00ff", &[], false, false).await.is_err());
    }

    #[tokio::test]
    async fn a_hand_written_skill_is_created_and_committed() {
        let dir = std::env::temp_dir().join(format!("shipyard-newskill-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        git::init_repo(&dir).await.unwrap();
        let change = create(
            &dir,
            "release-checklist",
            "How we release: version, changelog, tag.",
            "1. Bump the version",
        )
        .await
        .unwrap();
        assert!(change.committed);
        let text =
            fs::read_to_string(dir.join(".claude/skills/release-checklist/SKILL.md")).unwrap();
        assert!(text.starts_with("---\nname: release-checklist\ndescription: \"How we release: version, changelog, tag.\"\n---"), "{text}");
        assert!(
            create(&dir, "release-checklist", "x", "y").await.is_err(),
            "names are unique"
        );
        assert!(create(&dir, "Bad Name", "x", "y").await.is_err());
        assert!(create(&dir, "empty", "", "y").await.is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
