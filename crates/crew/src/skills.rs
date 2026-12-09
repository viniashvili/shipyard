//! Claude Code skills of a project (`.claude/skills/<name>/SKILL.md`): list them, preview a source, install
//! chosen skills by copying their folders, remove one. Sources are cloned with git, never executed.
//! Runs only see committed files, so installing and removing can commit just the skill's paths.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::error::coded;
use crate::frontmatter;
use crate::git;
use crate::paths::{clip, expand_home, slugify};
use crate::types::AgentDef;

const SKILLS_DIR: &str = ".claude/skills";
/// Where `npx skills` keeps the real folders that `.claude/skills` links to.
const AGENTS_SKILLS_DIR: &str = ".agents/skills";
const LOCK_FILE: &str = "skills-lock.json";
const SCRIPT_EXTS: [&str; 12] = ["sh", "bash", "zsh", "py", "js", "mjs", "cjs", "ts", "rb", "pl", "ps1", "exe"];
const MAX_FILES: usize = 300;
const PREVIEW_TTL: Duration = Duration::from_secs(60 * 60);

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SkillInfo {
    pub name: String,
    pub description: String,
    /// Installed as a link (e.g. by `npx skills`) rather than a plain folder.
    pub linked: bool,
    /// Files that can run: scripts or executables.
    pub scripts: Vec<String>,
    /// Its instructions mention a setup step or project files it relies on (see `has_setup`).
    pub setup: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FoundSkill {
    pub name: String,
    pub description: String,
    pub skill_md: String,
    pub files: Vec<String>,
    pub scripts: Vec<String>,
    /// A skill of this name is already installed in the project.
    pub exists: bool,
    pub setup: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub id: String,
    pub source: String,
    /// What will be fetched, e.g. `https://github.com/a/b.git @ main, path skills/x` (a folder path for a local source).
    pub resolved: String,
    /// The commit that was fetched; None for a local folder.
    pub sha: Option<String>,
    pub skills: Vec<FoundSkill>,
}

/// Kept on disk between preview and install.
#[derive(Serialize, Deserialize)]
pub(crate) struct PreviewMeta {
    pub(crate) root: PathBuf,
    pub(crate) source: String,
    #[serde(default)]
    pub(crate) url: Option<String>,
    #[serde(default)]
    pub(crate) reference: Option<String>,
    #[serde(default)]
    pub(crate) sha: Option<String>,
    /// (name, folder relative to `root`)
    pub(crate) skills: Vec<(String, String)>,
    /// The clone lives in the preview folder and is deleted with it.
    pub(crate) cloned: bool,
}

/// Where a skill comes from, parsed from what the user typed.
#[derive(Debug, PartialEq, Eq)]
pub enum Source {
    Git { url: String, reference: Option<String>, subpath: Option<String> },
    Local(PathBuf),
}

pub fn parse_source(input: &str) -> Result<Source> {
    let s = input.trim().trim_end_matches('/');
    if s.is_empty() {
        bail!("enter a GitHub repository (owner/repo), a link, or a folder");
    }
    if s.starts_with('-') {
        bail!("\"{s}\" isn't a valid source: it can't start with a dash");
    }
    if s.starts_with('/') || s.starts_with('~') {
        return Ok(Source::Local(expand_home(s)));
    }
    let gh = s.strip_prefix("https://github.com/").or_else(|| s.strip_prefix("http://github.com/")).or_else(|| s.strip_prefix("github.com/"));
    let shorthand = !s.contains("://") && !s.starts_with("git@") && s.split('/').count() >= 2;
    if let Some(rest) = gh.or(if shorthand { Some(s) } else { None }) {
        let parts: Vec<&str> = rest.split('/').filter(|p| !p.is_empty()).collect();
        if parts.len() < 2 {
            bail!("a GitHub source needs an owner and a repository, e.g. pbakaus/impeccable");
        }
        let repo = parts[1].trim_end_matches(".git");
        let url = format!("https://github.com/{}/{repo}.git", parts[0]);
        let (reference, sub) = match parts.get(2) {
            Some(&"tree") | Some(&"blob") => (parts.get(3).map(|r| r.to_string()), parts.get(4..).map(|p| p.join("/"))),
            _ => (None, parts.get(2..).map(|p| p.join("/"))),
        };
        // A link to a SKILL.md file means its folder.
        let sub = sub.map(|p| p.trim_end_matches("SKILL.md").trim_end_matches('/').to_string()).filter(|p| !p.is_empty());
        return Ok(Source::Git { url, reference, subpath: sub });
    }
    if s.starts_with("https://") || s.starts_with("git@") || s.ends_with(".git") {
        return Ok(Source::Git { url: s.to_string(), reference: None, subpath: None });
    }
    bail!("couldn't read \"{s}\": use owner/repo, a GitHub link, a git URL, or a folder path")
}

fn skills_dir(project: &Path) -> PathBuf {
    project.join(SKILLS_DIR)
}

/// A folder's SKILL.md name and description (name falls back to the folder name).
pub(crate) fn read_skill(dir: &Path) -> Option<(String, String, String)> {
    let raw = fs::read_to_string(dir.join("SKILL.md")).ok()?;
    let (data, _) = frontmatter::parse(&raw);
    let get = |k: &str| data.get(serde_yaml::Value::String(k.into())).and_then(|v| v.as_str()).map(|s| s.trim().to_string());
    let folder = dir.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
    let name = get("name").map(|n| slugify(&n)).filter(|n| !n.is_empty()).unwrap_or_else(|| slugify(&folder));
    Some((name, get("description").unwrap_or_default(), raw))
}

fn is_script(path: &Path) -> bool {
    let by_ext = path.extension().and_then(|e| e.to_str()).is_some_and(|e| SCRIPT_EXTS.contains(&e.to_lowercase().as_str()));
    #[cfg(unix)]
    let exec = {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    #[cfg(not(unix))]
    let exec = false;
    by_ext || exec
}

/// Files of a skill folder (relative), and the ones that can run.
pub(crate) fn files_of(dir: &Path) -> (Vec<String>, Vec<String>) {
    let (mut files, mut scripts) = (vec![], vec![]);
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = fs::read_dir(&d) else { continue };
        for e in entries.flatten() {
            let p = e.path();
            if p.file_name().is_some_and(|n| n == ".git") {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else if files.len() < MAX_FILES {
                let rel = p.strip_prefix(dir).unwrap_or(&p).display().to_string();
                if is_script(&p) {
                    scripts.push(rel.clone());
                }
                files.push(rel);
            }
        }
    }
    files.sort();
    scripts.sort();
    (files, scripts)
}

/// Skills installed in the project, sorted by name.
pub fn list(project: &Path) -> Vec<SkillInfo> {
    list_in(&skills_dir(project))
}

/// Skills in the user's personal `~/.claude/skills`, offered as sources.
pub fn personal() -> Vec<SkillInfo> {
    list_in(&expand_home("~/.claude/skills"))
}

fn list_in(dir: &Path) -> Vec<SkillInfo> {
    let Ok(entries) = fs::read_dir(dir) else { return vec![] };
    let mut out: Vec<SkillInfo> = entries
        .flatten()
        .filter(|e| e.path().join("SKILL.md").is_file())
        .filter_map(|e| {
            let p = e.path();
            let (_, description, raw) = read_skill(&p)?;
            let name = e.file_name().to_string_lossy().to_string();
            Some(SkillInfo { linked: p.is_symlink(), scripts: files_of(&p).1, setup: has_setup(&raw), name, description })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Folders with a SKILL.md under `root` (itself included), at most a few levels down. A repository built for
/// several tools has a copy per tool: keep one per name, preferring the Claude Code one.
fn find_skills(root: &Path) -> Vec<(String, PathBuf)> {
    let mut found: Vec<(String, PathBuf)> = vec![];
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((d, depth)) = stack.pop() {
        if d.join("SKILL.md").is_file() {
            if let Some((name, _, _)) = read_skill(&d) {
                found.push((name, d.clone()));
            }
            continue;
        }
        if depth >= 6 {
            continue;
        }
        let Ok(entries) = fs::read_dir(&d) else { continue };
        for e in entries.flatten() {
            let p = e.path();
            let skip = p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n == ".git" || n == "node_modules");
            if p.is_dir() && !p.is_symlink() && !skip {
                stack.push((p, depth + 1));
            }
        }
    }
    let score = |p: &Path| {
        let s = p.display().to_string();
        (!s.contains(".claude/skills"), !s.contains(".claude"), s.len())
    };
    found.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| score(&a.1).cmp(&score(&b.1))));
    found.dedup_by(|b, a| a.0 == b.0);
    found
}

/// Whether a skill likely needs preparing per project before it works well: its SKILL.md talks about a setup or
/// init step, or about project context files it reads. A hint for the UI only; "Set up" works on any skill.
pub fn has_setup(skill_md: &str) -> bool {
    let t = skill_md.to_lowercase();
    // Strong signals only: words like "initial" or "setup" alone show up in skills that need nothing.
    let phrases = ["product.md", "design.md", "brand.md", "context file", "once per project", "before first use", "first-time setup", "setup step", "run init"];
    // A setup command such as `/impeccable init` or `/foo setup`.
    let command = t.split(['/', '`']).skip(1).any(|rest| {
        let mut words = rest.split_whitespace();
        words.next().is_some_and(|w| w.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
            && words.next().is_some_and(|w| matches!(w.trim_matches(|c: char| !c.is_ascii_alphanumeric()), "init" | "setup"))
    });
    phrases.iter().any(|k| t.contains(k)) || command
}

/// The project paths of an installed skill: its `.claude/skills` entry and, for an `npx skills` link, the folder it points to.
fn skill_paths(project: &Path, name: &str) -> Vec<String> {
    let mut paths = vec![format!("{SKILLS_DIR}/{name}")];
    if skills_dir(project).join(name).is_symlink() && project.join(AGENTS_SKILLS_DIR).join(name).is_dir() {
        paths.push(format!("{AGENTS_SKILLS_DIR}/{name}"));
    }
    paths
}

/// Agents work on a copy of the last commit, so a skill must be committed, as it is now, to reach them.
/// With `commit`, commit just its files; otherwise refuse with code NOT_COMMITTED.
pub async fn ensure_committed(project: &Path, name: &str, commit: bool) -> Result<()> {
    if name.is_empty() || name.contains('/') || name.contains("..") || !skills_dir(project).join(name).join("SKILL.md").is_file() {
        return Err(coded("NOT_FOUND", format!("no skill named \"{name}\" in this project")));
    }
    let paths = skill_paths(project, name);
    let mut status = vec!["status", "--porcelain", "--"];
    status.extend(paths.iter().map(String::as_str));
    let pending = !git::git(project, &status, false).await?.stdout.trim().is_empty();
    if !pending {
        return Ok(());
    }
    if !commit {
        return Err(coded("NOT_COMMITTED", format!("{name} isn't committed, so agents can't see it")));
    }
    git::commit_paths(project, &paths, &format!("Add skill {name}")).await?;
    Ok(())
}

pub(crate) fn previews_root() -> PathBuf {
    std::env::temp_dir().join("shipyard-skills")
}

fn sweep_old_previews() {
    let Ok(entries) = fs::read_dir(previews_root()) else { return };
    for e in entries.flatten() {
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok()).is_some_and(|age| age > PREVIEW_TTL);
        if old {
            let _ = fs::remove_dir_all(e.path());
        }
    }
}

async fn clone(url: &str, reference: Option<&str>, dest: &Path) -> Result<()> {
    let mut cmd = Command::new("git");
    cmd.args(["clone", "--quiet", "--depth", "1"]);
    if let Some(r) = reference {
        cmd.args(["--branch", r]);
    }
    cmd.arg("--").arg(url).arg(dest).env("GIT_TERMINAL_PROMPT", "0").kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(180), cmd.output()).await.map_err(|_| anyhow!("downloading {url} took longer than 3 minutes"))??;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("couldn't download {url}: {}", clip(err.trim(), 400));
    }
    Ok(())
}

/// Fetch a source and list the skills in it. Nothing is installed.
pub async fn preview(project: &Path, input: &str) -> Result<Preview> {
    preview_in(&skills_dir(project), input).await
}

/// `preview` against any skills folder: `exists` tells whether a skill of that name is already in `installed`.
pub(crate) async fn preview_in(installed: &Path, input: &str) -> Result<Preview> {
    sweep_old_previews();
    let id = format!("{:016x}", rand::random::<u64>());
    let dir = previews_root().join(&id);
    fs::create_dir_all(&dir)?;
    let result = async {
        let (mut url_ref, mut sha) = ((None, None), None);
        let (root, cloned, resolved) = match parse_source(input)? {
            Source::Local(path) => {
                if !path.is_dir() {
                    bail!("{} is not a folder", path.display());
                }
                let resolved = path.display().to_string();
                (path, false, resolved)
            }
            Source::Git { url, reference, subpath } => {
                let repo = dir.join("repo");
                clone(&url, reference.as_deref(), &repo).await?;
                sha = Some(git::git(&repo, &["rev-parse", "HEAD"], false).await?.stdout.trim().to_string());
                let resolved = format!("{url} @ {}{}", reference.as_deref().unwrap_or("default branch"), subpath.as_deref().map(|p| format!(", path {p}")).unwrap_or_default());
                url_ref = (Some(url), reference);
                let root = subpath.map(|p| repo.join(p)).unwrap_or(repo);
                if !root.is_dir() {
                    bail!("that folder doesn't exist in the repository");
                }
                (root, true, resolved)
            }
        };
        let found = find_skills(&root);
        if found.is_empty() {
            bail!("no skills found there (a skill is a folder with a SKILL.md)");
        }
        let skills = found
            .iter()
            .filter_map(|(name, path)| {
                let (_, description, raw) = read_skill(path)?;
                let (files, scripts) = files_of(path);
                let exists = installed.join(name).exists() || installed.join(name).is_symlink();
                Some(FoundSkill { name: name.clone(), description, setup: has_setup(&raw), skill_md: clip(&raw, 20_000), files, scripts, exists })
            })
            .collect();
        let meta = PreviewMeta {
            skills: found.iter().map(|(n, p)| (n.clone(), p.strip_prefix(&root).unwrap_or(p).display().to_string())).collect(),
            root,
            source: input.trim().to_string(),
            url: url_ref.0,
            reference: url_ref.1,
            sha,
            cloned,
        };
        fs::write(dir.join("meta.json"), serde_json::to_vec(&meta)?)?;
        Ok(Preview { id: id.clone(), source: meta.source, resolved, sha: meta.sha, skills })
    }
    .await;
    if result.is_err() {
        let _ = fs::remove_dir_all(&dir);
    }
    result
}

pub(crate) fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)?.flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if src.file_name().is_some_and(|n| n == ".git") {
            continue;
        }
        // Links are skipped: a skill from a source must not pull in files from elsewhere on this machine.
        let Ok(meta) = fs::symlink_metadata(&src) else { continue };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            copy_dir(&src, &dst)?;
        } else {
            fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

/// Remove an installed skill entry: the folder, or the link and, for `npx skills`, the folder it points to.
/// Returns the project-relative paths that changed.
fn remove_entry(project: &Path, name: &str) -> Result<Vec<String>> {
    let entry = skills_dir(project).join(name);
    let mut changed = vec![format!("{SKILLS_DIR}/{name}")];
    if entry.is_symlink() {
        let target = fs::read_link(&entry)?;
        fs::remove_file(&entry)?;
        let real = entry.parent().map(|p| p.join(&target)).unwrap_or(target);
        let agents = project.join(AGENTS_SKILLS_DIR).join(name);
        if real.canonicalize().ok().zip(agents.canonicalize().ok()).is_some_and(|(a, b)| a == b) {
            fs::remove_dir_all(&agents)?;
            changed.push(format!("{AGENTS_SKILLS_DIR}/{name}"));
        }
    } else if entry.is_dir() {
        fs::remove_dir_all(&entry)?;
    } else {
        return Err(coded("NOT_FOUND", format!("no skill named \"{name}\" in this project")));
    }
    if drop_lock_entry(project, name)? {
        changed.push(LOCK_FILE.into());
    }
    Ok(changed)
}

/// `npx skills` records installed skills in skills-lock.json; forget this one so it isn't restored.
fn drop_lock_entry(project: &Path, name: &str) -> Result<bool> {
    let path = project.join(LOCK_FILE);
    let Ok(raw) = fs::read_to_string(&path) else { return Ok(false) };
    let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&raw) else { return Ok(false) };
    let removed = v.get_mut("skills").and_then(|s| s.as_object_mut()).and_then(|m| m.remove(name)).is_some();
    if removed {
        fs::write(&path, format!("{}\n", serde_json::to_string_pretty(&v)?))?;
    }
    Ok(removed)
}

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

/// Skills named by `agents` that aren't installed in the project, each once (the first source given wins).
pub fn needed<'a>(project: &Path, agents: impl IntoIterator<Item = &'a AgentDef>) -> Vec<NeededSkill> {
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
                None => out.push(NeededSkill { name: s.name.clone(), source: s.source.clone(), agents: vec![a.name.clone()] }),
            }
        }
    }
    out
}

/// Install the needed skills named in `names` from their sources (a personal skill of the same name when an agent
/// gives none), committing each. Stops at the first one that can't be installed.
pub async fn install_needed(project: &Path, needed: &[NeededSkill], names: &[String]) -> Result<Change> {
    let mut installed = vec![];
    let mut committed = false;
    for n in needed.iter().filter(|n| names.contains(&n.name)) {
        let personal = expand_home("~/.claude/skills").join(&n.name);
        let source = match &n.source {
            Some(s) => s.clone(),
            None if personal.join("SKILL.md").is_file() => personal.display().to_string(),
            None => bail!("no source for skill \"{}\": add one to the agent ({}) or install it from the Skills tab", n.name, n.agents.join(", ")),
        };
        let p = preview(project, &source).await.map_err(|e| anyhow!("{}: {e}", n.name))?;
        if !p.skills.iter().any(|s| s.name == n.name) {
            bail!("skill \"{}\" isn't in {source}", n.name);
        }
        let c = install(project, &p.id, std::slice::from_ref(&n.name), false, true).await?;
        committed |= c.committed;
        installed.extend(c.names);
    }
    Ok(Change { names: installed, committed })
}

/// A preview's folder and what it recorded; an unknown or expired id is NOT_FOUND (BAD_REQUEST when malformed).
pub(crate) fn load_preview(preview_id: &str) -> Result<(PathBuf, PreviewMeta)> {
    if preview_id.is_empty() || !preview_id.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(coded("BAD_REQUEST", "unknown preview"));
    }
    let dir = previews_root().join(preview_id);
    let meta: PreviewMeta = fs::read(dir.join("meta.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .ok_or_else(|| coded("NOT_FOUND", "this preview expired; look the skill up again"))?;
    Ok((dir, meta))
}

/// Install the chosen skills of a preview into the project; `replace` overwrites ones already installed.
pub async fn install(project: &Path, preview_id: &str, names: &[String], replace: bool, commit: bool) -> Result<Change> {
    if names.is_empty() {
        return Err(coded("BAD_REQUEST", "choose at least one skill"));
    }
    if !preview_id.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(coded("BAD_REQUEST", "unknown preview"));
    }
    let (dir, meta) = load_preview(preview_id)?;
    let chosen: Vec<&(String, String)> = meta.skills.iter().filter(|(n, _)| names.contains(n)).collect();
    if chosen.len() != names.len() {
        return Err(coded("BAD_REQUEST", "some chosen skills aren't in this preview"));
    }
    let target = skills_dir(project);
    let taken: Vec<&str> = chosen.iter().map(|(n, _)| n.as_str()).filter(|n| target.join(n).exists() || target.join(n).is_symlink()).collect();
    if !taken.is_empty() && !replace {
        return Err(coded("CONFLICT", format!("already installed: {} (choose replace to overwrite)", taken.join(", "))));
    }
    fs::create_dir_all(&target)?;
    let mut changed = vec![];
    for (name, rel) in &chosen {
        if taken.contains(&name.as_str()) {
            changed.extend(remove_entry(project, name)?);
        }
        copy_dir(&meta.root.join(rel), &target.join(name))?;
        changed.push(format!("{SKILLS_DIR}/{name}"));
    }
    if meta.cloned {
        let _ = fs::remove_dir_all(&dir);
    }
    let names: Vec<String> = chosen.iter().map(|(n, _)| n.clone()).collect();
    let committed = commit && git::commit_paths(project, &changed, &format!("Add skill{} {}", if names.len() > 1 { "s" } else { "" }, names.join(", "))).await?;
    Ok(Change { names, committed })
}

/// A skill name: 2 to 60 lowercase letters, digits and dashes, not starting with a dash. Returns it trimmed.
pub(crate) fn validate_name(name: &str) -> Result<String> {
    let name = name.trim();
    let valid = (2..=60).contains(&name.len()) && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') && !name.starts_with('-');
    if !valid {
        return Err(coded("BAD_REQUEST", "use a short name of lowercase letters, digits and dashes, e.g. release-checklist"));
    }
    Ok(name.to_string())
}

/// Write a new skill by hand (`.claude/skills/<name>/SKILL.md`), committed so runs see it.
pub async fn create(project: &Path, name: &str, description: &str, body: &str) -> Result<Change> {
    let name = validate_name(name)?;
    let name = name.as_str();
    let (description, body) = (description.trim(), body.trim());
    if description.is_empty() || body.is_empty() {
        return Err(coded("BAD_REQUEST", "a skill needs a description (agents pick skills by it) and instructions"));
    }
    let dir = skills_dir(project).join(name);
    if dir.exists() {
        return Err(coded("CONFLICT", format!("the project already has a skill named \"{name}\"")));
    }
    fs::create_dir_all(&dir)?;
    let description = serde_json::to_string(description)?;
    fs::write(dir.join("SKILL.md"), format!("---\nname: {name}\ndescription: {description}\n---\n\n{body}\n"))?;
    let committed = git::commit_paths(project, &[format!("{SKILLS_DIR}/{name}")], &format!("Add skill {name}")).await?;
    Ok(Change { names: vec![name.to_string()], committed })
}

pub async fn remove(project: &Path, name: &str, commit: bool) -> Result<Change> {
    if name.is_empty() || name.contains('/') || name.contains("..") {
        return Err(coded("BAD_REQUEST", "invalid skill name"));
    }
    let changed = remove_entry(project, name)?;
    let committed = commit && git::commit_paths(project, &changed, &format!("Remove skill {name}")).await?;
    Ok(Change { names: vec![name.to_string()], committed })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git_src(url: &str, reference: Option<&str>, subpath: Option<&str>) -> Source {
        Source::Git { url: url.into(), reference: reference.map(String::from), subpath: subpath.map(String::from) }
    }

    #[test]
    fn sources_parse() {
        let imp = "https://github.com/pbakaus/impeccable.git";
        assert_eq!(parse_source("pbakaus/impeccable").unwrap(), git_src(imp, None, None));
        assert_eq!(parse_source(" https://github.com/pbakaus/impeccable/ ").unwrap(), git_src(imp, None, None));
        assert_eq!(parse_source("github.com/pbakaus/impeccable.git").unwrap(), git_src(imp, None, None));
        assert_eq!(parse_source("emilkowalski/skills/skills/animate").unwrap(), git_src("https://github.com/emilkowalski/skills.git", None, Some("skills/animate")));
        assert_eq!(
            parse_source("https://github.com/a/b/tree/main/skills/x").unwrap(),
            git_src("https://github.com/a/b.git", Some("main"), Some("skills/x"))
        );
        assert_eq!(parse_source("https://github.com/a/b/blob/v2/skills/x/SKILL.md").unwrap(), git_src("https://github.com/a/b.git", Some("v2"), Some("skills/x")));
        assert_eq!(parse_source("git@gitlab.com:a/b.git").unwrap(), git_src("git@gitlab.com:a/b.git", None, None));
        assert_eq!(parse_source("/tmp/skills").unwrap(), Source::Local(PathBuf::from("/tmp/skills")));
        assert!(matches!(parse_source("~/x").unwrap(), Source::Local(p) if p.ends_with("x") && p.is_absolute()));
        assert!(parse_source("").is_err());
        assert!(parse_source("justaword").is_err());
        assert!(parse_source("--upload-pack=touch /tmp/x").is_err());
        assert!(parse_source("-owner/repo").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn copy_dir_skips_links() {
        let root = tmp("links");
        skill(&root.join("src"), "s", "d");
        fs::write(root.join("secret.txt"), "secret").unwrap();
        std::os::unix::fs::symlink(root.join("secret.txt"), root.join("src/leak.txt")).unwrap();
        std::os::unix::fs::symlink(&root, root.join("src/loop")).unwrap();
        copy_dir(&root.join("src"), &root.join("dst")).unwrap();
        assert!(root.join("dst/SKILL.md").is_file());
        assert!(!root.join("dst/leak.txt").exists() && !root.join("dst/leak.txt").is_symlink() && !root.join("dst/loop").exists());
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("crew-skills-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn skill(dir: &Path, name: &str, desc: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("SKILL.md"), format!("---\nname: {name}\ndescription: {desc}\n---\nDo things.\n")).unwrap();
    }

    fn agent(name: &str, skills: &[(&str, Option<&str>)]) -> AgentDef {
        AgentDef {
            name: name.into(),
            description: String::new(),
            model: None,
            effort: None,
            tools: vec![],
            skills: skills.iter().map(|(n, s)| crate::types::AgentSkill { name: n.to_string(), source: s.map(String::from) }).collect(),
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
        assert_eq!(n, [NeededSkill { name: "impeccable".into(), source: Some("pbakaus/impeccable".into()), agents: vec!["designer".into(), "frontend".into()] }]);
    }

    #[tokio::test]
    async fn install_needed_refuses_a_skill_without_a_source() {
        let root = tmp("nosource");
        let n = [NeededSkill { name: "no-such-skill-xyz".into(), source: None, agents: vec!["designer".into()] }];
        let e = install_needed(&root, &n, &["no-such-skill-xyz".into()]).await.unwrap_err().to_string();
        assert!(e.contains("no source for skill \"no-such-skill-xyz\"") && e.contains("designer"), "{e}");
    }

    #[test]
    fn finds_skills_once_each_preferring_the_claude_copy() {
        let root = tmp("find");
        skill(&root.join("cursor/skills/impeccable"), "impeccable", "cursor copy");
        skill(&root.join(".claude/skills/impeccable"), "impeccable", "claude copy");
        skill(&root.join("skills/polish"), "Polish", "p");
        skill(&root.join("node_modules/x/skills/ignored"), "ignored", "-");
        let found = find_skills(&root);
        let names: Vec<&str> = found.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["impeccable", "polish"]);
        assert!(found[0].1.ends_with(".claude/skills/impeccable"));
        // A root that is itself a skill.
        assert_eq!(find_skills(&root.join("skills/polish")).len(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    async fn repo(tag: &str) -> PathBuf {
        let p = tmp(tag);
        for args in [&["init", "-q"][..], &["config", "user.name", "T"], &["config", "user.email", "t@localhost"]] {
            git::git(&p, args, false).await.unwrap();
        }
        fs::write(p.join("README.md"), "x").unwrap();
        git::git(&p, &["add", "."], false).await.unwrap();
        git::git(&p, &["commit", "-qm", "init"], false).await.unwrap();
        p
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
        assert_eq!(p.skills.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["critique", "polish"]);
        let polish = &p.skills[1];
        assert_eq!(polish.scripts, ["run.sh"]);
        assert!(polish.skill_md.contains("Final pass") && !polish.exists);

        let done = install(&project, &p.id, &["polish".into()], false, true).await.unwrap();
        assert!(done.committed);
        assert!(project.join(".claude/skills/polish/SKILL.md").is_file());
        let log = git::git(&project, &["log", "-1", "--name-only", "--format=%s"], false).await.unwrap().stdout;
        assert!(log.contains("Add skill polish") && log.contains(".claude/skills/polish/run.sh"), "{log}");
        assert!(!log.contains("unrelated.txt"), "only the skill is committed: {log}");
        assert_eq!(list(&project).iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["polish"]);

        // Installing again needs `replace`.
        let p = preview(&project, &src.display().to_string()).await.unwrap();
        assert!(p.skills[1].exists);
        let e = install(&project, &p.id, &["polish".into()], false, true).await.unwrap_err().to_string();
        assert!(e.contains("already installed"), "{e}");
        assert!(install(&project, &p.id, &["polish".into()], true, false).await.is_ok());

        let gone = remove(&project, "polish", true).await.unwrap();
        assert!(gone.committed && !project.join(".claude/skills/polish").exists());
        assert!(remove(&project, "polish", true).await.is_err());
        assert!(git::is_dirty(&project).await.unwrap(), "the user's unrelated file is still uncommitted");
        let _ = fs::remove_dir_all(&project);
        let _ = fs::remove_dir_all(&src);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn removing_an_npx_skills_link_cleans_up_its_folder_and_lock_entry() {
        let project = repo("npx").await;
        skill(&project.join(".agents/skills/animate"), "animate", "a");
        fs::create_dir_all(project.join(".claude/skills")).unwrap();
        std::os::unix::fs::symlink("../../.agents/skills/animate", project.join(".claude/skills/animate")).unwrap();
        fs::write(project.join("skills-lock.json"), r#"{"skills":{"animate":{"source":"x"},"other":{"source":"y"}}}"#).unwrap();
        git::git(&project, &["add", "."], false).await.unwrap();
        git::git(&project, &["commit", "-qm", "skills"], false).await.unwrap();
        assert!(list(&project)[0].linked);

        remove(&project, "animate", true).await.unwrap();
        assert!(!project.join(".agents/skills/animate").exists());
        let lock = fs::read_to_string(project.join("skills-lock.json")).unwrap();
        assert!(!lock.contains("animate") && lock.contains("other"), "{lock}");
        assert!(!git::is_dirty(&project).await.unwrap(), "link, folder and lock change are all committed");
        let _ = fs::remove_dir_all(&project);
    }

    #[test]
    fn setup_hint() {
        assert!(has_setup("Run /impeccable init once per project; it writes PRODUCT.md"));
        assert!(has_setup("Start with `/acme init` in a new repo."));
        assert!(has_setup("Before first use, create BRAND.md."));
        assert!(!has_setup("Animate things with springs."));
        assert!(!has_setup("Set the initial value; Init the spring setup with stiffness 300. Onboarding flows animate in."), "animation wording isn't setup");
    }

    #[tokio::test]
    async fn setup_needs_the_skill_committed() {
        let project = repo("commit").await;
        skill(&project.join(".claude/skills/tidy"), "tidy", "t");
        let e = ensure_committed(&project, "tidy", false).await.unwrap_err().to_string();
        assert!(e.contains("isn't committed"), "{e}");
        ensure_committed(&project, "tidy", true).await.unwrap();
        assert!(ensure_committed(&project, "tidy", false).await.is_ok(), "committed now");
        fs::write(project.join(".claude/skills/tidy/SKILL.md"), "---\nname: tidy\n---\nchanged").unwrap();
        assert!(ensure_committed(&project, "tidy", false).await.is_err(), "a changed skill counts as uncommitted");
        assert!(ensure_committed(&project, "ghost", true).await.unwrap_err().to_string().contains("no skill"));
        let _ = fs::remove_dir_all(&project);
    }

    #[test]
    fn install_rejects_bad_or_expired_previews() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let p = std::env::temp_dir();
        assert!(rt.block_on(install(&p, "../etc", &["x".into()], false, false)).is_err());
        assert!(rt.block_on(install(&p, "00ff", &["x".into()], false, false)).unwrap_err().to_string().contains("expired"));
        assert!(rt.block_on(install(&p, "00ff", &[], false, false)).is_err());
    }

    #[tokio::test]
    async fn a_hand_written_skill_is_created_and_committed() {
        let dir = std::env::temp_dir().join(format!("shipyard-newskill-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        git::init_repo(&dir).await.unwrap();
        let change = create(&dir, "release-checklist", "How we release: version, changelog, tag.", "1. Bump the version").await.unwrap();
        assert!(change.committed);
        let text = fs::read_to_string(dir.join(".claude/skills/release-checklist/SKILL.md")).unwrap();
        assert!(text.starts_with("---\nname: release-checklist\ndescription: \"How we release: version, changelog, tag.\"\n---"), "{text}");
        assert!(create(&dir, "release-checklist", "x", "y").await.is_err(), "names are unique");
        assert!(create(&dir, "Bad Name", "x", "y").await.is_err());
        assert!(create(&dir, "empty", "", "y").await.is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}