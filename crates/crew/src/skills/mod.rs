//! Claude Code skills (`<name>/SKILL.md` folders). The shared core lives here: reading a skill folder, finding skills
//! in a source, previewing a source, choosing from a preview and copying. Two targets sit on top of it:
//! - `project`: the project's `.claude/skills`, committed so runs see them;
//! - `global`: the library at `$ORCH_HOME/library/skills`, shared by every project.
//!
//! `setup` prepares an installed skill for a project. Sources are cloned with git, never executed.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::error::coded;
use crate::frontmatter;
use crate::fsutil::{self, asyncfs};
use crate::git;
use crate::paths::{clip, expand_home, slugify};
use crate::proc;

pub mod global;
pub mod project;
pub mod setup;

pub use project::*;

const SCRIPT_EXTS: [&str; 12] = [
    "sh", "bash", "zsh", "py", "js", "mjs", "cjs", "ts", "rb", "pl", "ps1", "exe",
];
const MAX_FILES: usize = 300;
const PREVIEW_TTL: Duration = Duration::from_secs(60 * 60);
const CLONE_TIMEOUT: Duration = Duration::from_secs(180);

/// A skill installed somewhere (project or personal folder), as listed.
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

/// A skill found in a previewed source.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FoundSkill {
    pub name: String,
    pub description: String,
    pub skill_md: String,
    pub files: Vec<String>,
    pub scripts: Vec<String>,
    /// A skill of this name is already installed in the target.
    pub exists: bool,
    pub setup: bool,
}

/// What a source holds, shown before anything is installed.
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

/// The skills picked from a preview, ready to copy into a target.
pub(crate) struct Selection {
    pub(crate) dir: PathBuf,
    pub(crate) meta: PreviewMeta,
    /// (name, folder relative to `meta.root`), in preview order.
    pub(crate) chosen: Vec<(String, String)>,
}

impl Selection {
    /// Source folder of a chosen skill.
    pub(crate) fn source_dir(&self, rel: &str) -> PathBuf {
        self.meta.root.join(rel)
    }

    /// Delete the preview's clone once its skills were copied; nothing else lives in the folder that matters.
    pub(crate) fn cleanup(&self) {
        if self.meta.cloned {
            let _ = fsutil::remove_path(&self.dir);
        }
    }
}

/// Where a skill comes from, parsed from what the user typed.
#[derive(Debug, PartialEq, Eq)]
pub enum Source {
    Git {
        url: String,
        reference: Option<String>,
        subpath: Option<String>,
    },
    Local(PathBuf),
}

/// Read what the user typed into a git or local source.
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
    let gh = s
        .strip_prefix("https://github.com/")
        .or_else(|| s.strip_prefix("http://github.com/"))
        .or_else(|| s.strip_prefix("github.com/"));
    let shorthand = !s.contains("://") && !s.starts_with("git@") && s.split('/').count() >= 2;
    if let Some(rest) = gh.or(if shorthand { Some(s) } else { None }) {
        let parts: Vec<&str> = rest.split('/').filter(|p| !p.is_empty()).collect();
        if parts.len() < 2 {
            bail!("a GitHub source needs an owner and a repository, e.g. pbakaus/impeccable");
        }
        let repo = parts[1].trim_end_matches(".git");
        let url = format!("https://github.com/{}/{repo}.git", parts[0]);
        let (reference, sub) = match parts.get(2) {
            Some(&"tree") | Some(&"blob") => (
                parts.get(3).map(|r| r.to_string()),
                parts.get(4..).map(|p| p.join("/")),
            ),
            _ => (None, parts.get(2..).map(|p| p.join("/"))),
        };
        // A link to a SKILL.md file means its folder.
        let sub = sub
            .map(|p| {
                p.trim_end_matches("SKILL.md")
                    .trim_end_matches('/')
                    .to_string()
            })
            .filter(|p| !p.is_empty());
        return Ok(Source::Git {
            url,
            reference,
            subpath: sub,
        });
    }
    if s.starts_with("https://") || s.starts_with("git@") || s.ends_with(".git") {
        return Ok(Source::Git {
            url: s.to_string(),
            reference: None,
            subpath: None,
        });
    }
    bail!("couldn't read \"{s}\": use owner/repo, a GitHub link, a git URL, or a folder path")
}

/// Blocking work off the async executor.
pub(crate) async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| anyhow!("blocking task failed: {e}"))
}

/// A folder's SKILL.md name and description (name falls back to the folder name), and the raw text.
pub(crate) fn read_skill(dir: &Path) -> Option<(String, String, String)> {
    let raw = fsutil::read_text(&dir.join("SKILL.md"))?;
    let (data, _) = frontmatter::parse(&raw);
    let get = |k: &str| frontmatter::get_str(&data, k).map(|s| s.trim().to_string());
    let folder = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    let name = get("name")
        .map(|n| slugify(&n))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| slugify(&folder));
    Some((name, get("description").unwrap_or_default(), raw))
}

fn is_script(path: &Path) -> bool {
    let by_ext = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| SCRIPT_EXTS.contains(&e.to_lowercase().as_str()));
    #[cfg(unix)]
    let exec = {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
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
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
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

/// Skills in a skills folder, sorted by name.
pub(crate) fn list_dir(dir: &Path) -> Vec<SkillInfo> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut out: Vec<SkillInfo> = entries
        .flatten()
        .filter(|e| e.path().join("SKILL.md").is_file())
        .filter_map(|e| {
            let p = e.path();
            let (_, description, raw) = read_skill(&p)?;
            let name = e.file_name().to_string_lossy().to_string();
            Some(SkillInfo {
                linked: p.is_symlink(),
                scripts: files_of(&p).1,
                setup: has_setup(&raw),
                name,
                description,
            })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Whether `dir/name` is there, as a folder or a (possibly dangling) link.
pub(crate) fn exists_at(dir: &Path, name: &str) -> bool {
    let p = dir.join(name);
    p.exists() || p.is_symlink()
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
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            let skip = p
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n == ".git" || n == "node_modules");
            if p.is_dir() && !p.is_symlink() && !skip {
                stack.push((p, depth + 1));
            }
        }
    }
    let score = |p: &Path| {
        let s = p.display().to_string();
        (
            !s.contains(".claude/skills"),
            !s.contains(".claude"),
            s.len(),
        )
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
    let phrases = [
        "product.md",
        "design.md",
        "brand.md",
        "context file",
        "once per project",
        "before first use",
        "first-time setup",
        "setup step",
        "run init",
    ];
    // A setup command such as `/impeccable init` or `/foo setup`.
    let command = t.split(['/', '`']).skip(1).any(|rest| {
        let mut words = rest.split_whitespace();
        words
            .next()
            .is_some_and(|w| w.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
            && words.next().is_some_and(|w| {
                matches!(
                    w.trim_matches(|c: char| !c.is_ascii_alphanumeric()),
                    "init" | "setup"
                )
            })
    });
    phrases.iter().any(|k| t.contains(k)) || command
}

/// A skill name: 2 to 60 lowercase letters, digits and dashes, not starting with a dash. Returns it trimmed.
pub(crate) fn validate_name(name: &str) -> Result<String> {
    let name = name.trim();
    let valid = (2..=60).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !name.starts_with('-');
    if !valid {
        return Err(coded(
            "BAD_REQUEST",
            "use a short name of lowercase letters, digits and dashes, e.g. release-checklist",
        ));
    }
    Ok(name.to_string())
}

/// A hand-written skill's description and instructions, trimmed; both are required (agents pick skills by description).
pub(crate) fn text_fields(description: &str, body: &str) -> Result<(String, String)> {
    let (description, body) = (description.trim(), body.trim());
    if description.is_empty() || body.is_empty() {
        return Err(coded(
            "BAD_REQUEST",
            "a skill needs a description (agents pick skills by it) and instructions",
        ));
    }
    Ok((description.into(), body.into()))
}

/// The SKILL.md text of a hand-written skill.
pub(crate) fn render_skill_md(name: &str, description: &str, body: &str) -> Result<String> {
    let description = serde_json::to_string(description)?;
    Ok(format!(
        "---\nname: {name}\ndescription: {description}\n---\n\n{body}\n"
    ))
}

pub(crate) fn previews_root() -> PathBuf {
    std::env::temp_dir().join("shipyard-skills")
}

fn sweep_old_previews() {
    let Ok(entries) = std::fs::read_dir(previews_root()) else {
        return;
    };
    for e in entries.flatten() {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_some_and(|age| age > PREVIEW_TTL);
        if old {
            let _ = fsutil::remove_path(&e.path());
        }
    }
}

async fn clone(url: &str, reference: Option<&str>, dest: &Path) -> Result<()> {
    let mut cmd = Command::new("git");
    cmd.args(["clone", "--quiet", "--depth", "1"]);
    if let Some(r) = reference {
        cmd.args(["--branch", r]);
    }
    cmd.arg("--")
        .arg(url)
        .arg(dest)
        .env("GIT_TERMINAL_PROMPT", "0");
    let out = proc::run_capture(cmd, CLONE_TIMEOUT).await.map_err(|e| {
        if e.to_string().contains("timed out") {
            anyhow!("downloading {url} took longer than 3 minutes")
        } else {
            anyhow!("couldn't download {url}: {e}")
        }
    })?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("couldn't download {url}: {}", clip(err.trim(), 400));
    }
    Ok(())
}

/// Fetch a source and list the skills in it, flagging the ones already in `installed` (a skills folder).
/// Nothing is installed.
pub(crate) async fn preview_in(installed: &Path, input: &str) -> Result<Preview> {
    blocking(sweep_old_previews).await?;
    let id = format!("{:016x}", rand::random::<u64>());
    let dir = previews_root().join(&id);
    let made = dir.clone();
    blocking(move || fsutil::ensure_dir(&made)).await??;
    let result = build_preview(installed, input, &id, &dir).await;
    if result.is_err() {
        let _ = asyncfs::remove_path(&dir).await;
    }
    result
}

async fn build_preview(installed: &Path, input: &str, id: &str, dir: &Path) -> Result<Preview> {
    let (mut url_ref, mut sha) = ((None, None), None);
    let (root, cloned, resolved) = match parse_source(input)? {
        Source::Local(path) => {
            if !path.is_dir() {
                bail!("{} is not a folder", path.display());
            }
            let resolved = path.display().to_string();
            (path, false, resolved)
        }
        Source::Git {
            url,
            reference,
            subpath,
        } => {
            let repo = dir.join("repo");
            clone(&url, reference.as_deref(), &repo).await?;
            sha = Some(
                git::git(&repo, &["rev-parse", "HEAD"], false)
                    .await?
                    .stdout
                    .trim()
                    .to_string(),
            );
            let resolved = format!(
                "{url} @ {}{}",
                reference.as_deref().unwrap_or("default branch"),
                subpath
                    .as_deref()
                    .map(|p| format!(", path {p}"))
                    .unwrap_or_default()
            );
            url_ref = (Some(url), reference);
            let root = subpath.map(|p| repo.join(p)).unwrap_or(repo);
            if !root.is_dir() {
                bail!("that folder doesn't exist in the repository");
            }
            (root, true, resolved)
        }
    };
    let (scan_root, scan_installed) = (root.clone(), installed.to_path_buf());
    let (found, skills) = blocking(move || scan(&scan_root, &scan_installed)).await?;
    if found.is_empty() {
        bail!("no skills found there (a skill is a folder with a SKILL.md)");
    }
    let meta = PreviewMeta {
        skills: found
            .iter()
            .map(|(n, p)| {
                (
                    n.clone(),
                    p.strip_prefix(&root).unwrap_or(p).display().to_string(),
                )
            })
            .collect(),
        root,
        source: input.trim().to_string(),
        url: url_ref.0,
        reference: url_ref.1,
        sha,
        cloned,
    };
    asyncfs::write_json(&dir.join("meta.json"), &meta).await?;
    Ok(Preview {
        id: id.to_string(),
        source: meta.source,
        resolved,
        sha: meta.sha,
        skills,
    })
}

/// The skills under `root` and what the preview shows of each.
fn scan(root: &Path, installed: &Path) -> (Vec<(String, PathBuf)>, Vec<FoundSkill>) {
    let found = find_skills(root);
    let skills = found
        .iter()
        .filter_map(|(name, path)| {
            let (_, description, raw) = read_skill(path)?;
            let (files, scripts) = files_of(path);
            Some(FoundSkill {
                name: name.clone(),
                description,
                setup: has_setup(&raw),
                skill_md: clip(&raw, 20_000),
                files,
                scripts,
                exists: exists_at(installed, name),
            })
        })
        .collect();
    (found, skills)
}

/// A preview's folder and what it recorded; an unknown or expired id is NOT_FOUND (BAD_REQUEST when malformed).
pub(crate) fn load_preview(preview_id: &str) -> Result<(PathBuf, PreviewMeta)> {
    if preview_id.is_empty() || !preview_id.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(coded("BAD_REQUEST", "unknown preview"));
    }
    let dir = previews_root().join(preview_id);
    let meta: PreviewMeta = fsutil::read_json(&dir.join("meta.json"))
        .ok_or_else(|| coded("NOT_FOUND", "this preview expired; look the skill up again"))?;
    Ok((dir, meta))
}

/// The chosen skills of a preview (what the user was shown, no new fetch). Duplicate names count once.
pub(crate) fn select(preview_id: &str, names: &[String]) -> Result<Selection> {
    if names.is_empty() {
        return Err(coded("BAD_REQUEST", "choose at least one skill"));
    }
    let (dir, meta) = load_preview(preview_id)?;
    let chosen: Vec<(String, String)> = meta
        .skills
        .iter()
        .filter(|(n, _)| names.contains(n))
        .cloned()
        .collect();
    if chosen.len() != names.iter().collect::<HashSet<_>>().len() {
        return Err(coded(
            "BAD_REQUEST",
            "some chosen skills aren't in this preview",
        ));
    }
    Ok(Selection { dir, meta, chosen })
}

/// Copy a skill folder. Links are skipped (a skill from a source must not pull in files from elsewhere on this
/// machine) and so is `.git`.
pub(crate) fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    fsutil::ensure_dir(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if src.file_name().is_some_and(|n| n == ".git") {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&src) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            copy_dir(&src, &dst)?;
        } else {
            std::fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod testutil {
    use std::fs;
    use std::path::{Path, PathBuf};

    use crate::git;

    pub(crate) fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("crew-skills-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    pub(crate) fn skill(dir: &Path, name: &str, desc: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: {desc}\n---\nDo things.\n"),
        )
        .unwrap();
    }

    pub(crate) async fn repo(tag: &str) -> PathBuf {
        let p = tmp(tag);
        for args in [
            &["init", "-q"][..],
            &["config", "user.name", "T"],
            &["config", "user.email", "t@localhost"],
        ] {
            git::git(&p, args, false).await.unwrap();
        }
        fs::write(p.join("README.md"), "x").unwrap();
        git::git(&p, &["add", "."], false).await.unwrap();
        git::git(&p, &["commit", "-qm", "init"], false)
            .await
            .unwrap();
        p
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::testutil::{skill, tmp};
    use super::*;

    fn git_src(url: &str, reference: Option<&str>, subpath: Option<&str>) -> Source {
        Source::Git {
            url: url.into(),
            reference: reference.map(String::from),
            subpath: subpath.map(String::from),
        }
    }

    #[test]
    fn sources_parse() {
        let imp = "https://github.com/pbakaus/impeccable.git";
        assert_eq!(
            parse_source("pbakaus/impeccable").unwrap(),
            git_src(imp, None, None)
        );
        assert_eq!(
            parse_source(" https://github.com/pbakaus/impeccable/ ").unwrap(),
            git_src(imp, None, None)
        );
        assert_eq!(
            parse_source("github.com/pbakaus/impeccable.git").unwrap(),
            git_src(imp, None, None)
        );
        assert_eq!(
            parse_source("emilkowalski/skills/skills/animate").unwrap(),
            git_src(
                "https://github.com/emilkowalski/skills.git",
                None,
                Some("skills/animate")
            )
        );
        assert_eq!(
            parse_source("https://github.com/a/b/tree/main/skills/x").unwrap(),
            git_src("https://github.com/a/b.git", Some("main"), Some("skills/x"))
        );
        assert_eq!(
            parse_source("https://github.com/a/b/blob/v2/skills/x/SKILL.md").unwrap(),
            git_src("https://github.com/a/b.git", Some("v2"), Some("skills/x"))
        );
        assert_eq!(
            parse_source("git@gitlab.com:a/b.git").unwrap(),
            git_src("git@gitlab.com:a/b.git", None, None)
        );
        assert_eq!(
            parse_source("/tmp/skills").unwrap(),
            Source::Local(PathBuf::from("/tmp/skills"))
        );
        assert!(
            matches!(parse_source("~/x").unwrap(), Source::Local(p) if p.ends_with("x") && p.is_absolute())
        );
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
        assert!(
            !root.join("dst/leak.txt").exists()
                && !root.join("dst/leak.txt").is_symlink()
                && !root.join("dst/loop").exists()
        );
    }

    #[test]
    fn finds_skills_once_each_preferring_the_claude_copy() {
        let root = tmp("find");
        skill(
            &root.join("cursor/skills/impeccable"),
            "impeccable",
            "cursor copy",
        );
        skill(
            &root.join(".claude/skills/impeccable"),
            "impeccable",
            "claude copy",
        );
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

    #[test]
    fn setup_hint() {
        assert!(has_setup(
            "Run /impeccable init once per project; it writes PRODUCT.md"
        ));
        assert!(has_setup("Start with `/acme init` in a new repo."));
        assert!(has_setup("Before first use, create BRAND.md."));
        assert!(!has_setup("Animate things with springs."));
        assert!(
            !has_setup(
                "Set the initial value; Init the spring setup with stiffness 300. Onboarding flows animate in."
            ),
            "animation wording isn't setup"
        );
    }

    #[test]
    fn names_and_texts_are_checked() {
        assert_eq!(validate_name(" ok-name ").unwrap(), "ok-name");
        for bad in ["", "x", "-x", "A", "a/b", "../x", "has space"] {
            assert!(validate_name(bad).is_err(), "{bad}");
        }
        assert!(text_fields(" ", "b").is_err() && text_fields("d", "").is_err());
        let md = render_skill_md("a-b", "Why: x", "Body").unwrap();
        assert_eq!(md, "---\nname: a-b\ndescription: \"Why: x\"\n---\n\nBody\n");
    }

    #[test]
    fn select_rejects_bad_expired_and_unknown() {
        let code = |e: anyhow::Error| {
            e.downcast_ref::<crate::error::Coded>()
                .map(|c| c.code)
                .unwrap_or("none")
        };
        assert_eq!(
            code(select("../etc", &["x".into()]).err().unwrap()),
            "BAD_REQUEST"
        );
        assert_eq!(
            code(select("00ff", &["x".into()]).err().unwrap()),
            "NOT_FOUND"
        );
        assert_eq!(code(select("00ff", &[]).err().unwrap()), "BAD_REQUEST");
    }
}
