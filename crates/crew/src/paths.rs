//! Filesystem locations and small file helpers.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{Context, Result};
use serde::Serialize;
use serde::de::DeserializeOwned;

static ROOT: OnceLock<PathBuf> = OnceLock::new();

/// Point the app at bundled resources (desktop app). Must run before anything reads paths.
pub fn set_app_root(dir: PathBuf) {
    let _ = ROOT.set(dir);
}

/// Directories that may hold the bundled `library/` and `web/dist`, relative to the executable, best first.
pub fn bundled_root_candidates(exe: &Path, os: &str) -> Vec<PathBuf> {
    let Some(dir) = exe.parent() else { return Vec::new() };
    if os == "macos" {
        return dir.parent().map(|c| vec![c.join("Resources")]).unwrap_or_default();
    }
    let mut out = Vec::new();
    if let Some(up) = dir.parent() {
        out.push(up.join("lib").join("Shipyard"));
    }
    out.push(dir.to_path_buf());
    out.push(PathBuf::from("/usr/lib/Shipyard"));
    out
}

fn first_with_library(cands: Vec<PathBuf>) -> Option<PathBuf> {
    cands.into_iter().find(|c| c.join("library").is_dir())
}

/// Where `library/` and `web/dist` live: `ORCH_APP_ROOT` if set; the app's bundled resources when running
/// from an installed app (macOS `Contents/Resources`, Linux `lib/Shipyard` or next to the executable; the
/// `shipyard` CLI is usually a symlink into it); otherwise the repository this binary was built from.
pub fn app_root() -> &'static Path {
    ROOT.get_or_init(|| {
        if let Some(p) = std::env::var_os("ORCH_APP_ROOT") {
            return PathBuf::from(p);
        }
        let bundled = std::env::current_exe().and_then(|e| e.canonicalize()).ok().and_then(|e| first_with_library(bundled_root_candidates(&e, std::env::consts::OS)));
        bundled.unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap_or_else(|_| PathBuf::from(".")))
    })
}

pub fn builtin_library() -> PathBuf {
    app_root().join("library")
}

pub fn web_dist() -> PathBuf {
    app_root().join("web").join("dist")
}

pub fn orch_home() -> &'static Path {
    static HOME: OnceLock<PathBuf> = OnceLock::new();
    HOME.get_or_init(|| match std::env::var_os("ORCH_HOME") {
        Some(p) => PathBuf::from(p),
        None => default_orch_home(&dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))),
    })
}

fn default_orch_home(home: &Path) -> PathBuf {
    home.join(".agents-orchestrator")
}

pub fn global_library() -> PathBuf {
    orch_home().join("library")
}

pub fn worktrees_root() -> PathBuf {
    orch_home().join("worktrees")
}

pub fn projects_file() -> PathBuf {
    orch_home().join("projects.json")
}

pub fn project_orch_dir(project_path: &str) -> PathBuf {
    Path::new(project_path).join(".orchestrator")
}

pub fn project_runs_dir(project_path: &str) -> PathBuf {
    project_orch_dir(project_path).join("runs")
}

pub fn ensure_dir(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))
}

pub fn read_json<T: DeserializeOwned>(file: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

/// Atomic write: temp file + rename, so a crash never leaves half a JSON file.
pub fn write_json<T: Serialize + ?Sized>(file: &Path, data: &T) -> Result<()> {
    if let Some(parent) = file.parent() {
        ensure_dir(parent)?;
    }
    let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&tmp, serde_json::to_vec_pretty(data)?)?;
    fs::rename(&tmp, file)?;
    Ok(())
}

/// Names used in files and git branches: lowercase, [a-z0-9-], at most 40 chars.
pub fn slugify(s: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in s.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    let trimmed: String = out.trim_matches('-').chars().take(40).collect();
    if trimmed.is_empty() { "x".into() } else { trimmed }
}

pub fn expand_home(p: &str) -> PathBuf {
    if p == "~" {
        return dirs::home_dir().unwrap_or_default();
    }
    match p.strip_prefix("~/") {
        Some(rest) => dirs::home_dir().unwrap_or_default().join(rest),
        None => PathBuf::from(p),
    }
}

pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// Truncate to `n` characters, adding an ellipsis.
pub fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let mut out: String = s.chars().take(n).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("shipyard-paths-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn resolve(exe: &Path, os: &str) -> Option<PathBuf> {
        first_with_library(bundled_root_candidates(exe, os))
    }

    #[test]
    fn linux_deb_layout() {
        let t = tmp("deb");
        fs::create_dir_all(t.join("usr/bin")).unwrap();
        fs::create_dir_all(t.join("usr/lib/Shipyard/library")).unwrap();
        assert_eq!(resolve(&t.join("usr/bin/shipyard"), "linux"), Some(t.join("usr/lib/Shipyard")));
        let _ = fs::remove_dir_all(t);
    }

    #[test]
    fn linux_next_to_exe() {
        let t = tmp("beside");
        fs::create_dir_all(t.join("app/library")).unwrap();
        assert_eq!(resolve(&t.join("app/shipyard"), "linux"), Some(t.join("app")));
        let _ = fs::remove_dir_all(t);
    }

    #[test]
    fn macos_bundle_layout() {
        let t = tmp("mac");
        fs::create_dir_all(t.join("Contents/Resources/library")).unwrap();
        assert_eq!(bundled_root_candidates(&t.join("Contents/MacOS/x"), "macos"), vec![t.join("Contents/Resources")]);
        assert_eq!(resolve(&t.join("Contents/MacOS/x"), "macos"), Some(t.join("Contents/Resources")));
        let _ = fs::remove_dir_all(t);
    }

    #[test]
    fn first_candidate_with_library_wins() {
        let t = tmp("first");
        fs::create_dir_all(t.join("b/library")).unwrap();
        fs::create_dir_all(t.join("c/library")).unwrap();
        assert_eq!(first_with_library(vec![t.join("a"), t.join("b"), t.join("c")]), Some(t.join("b")));
        assert_eq!(first_with_library(vec![t.join("a")]), None);
        let _ = fs::remove_dir_all(t);
    }

    #[test]
    fn default_home_unchanged() {
        assert!(default_orch_home(Path::new("/h/u")).ends_with(".agents-orchestrator"));
        assert_eq!(default_orch_home(Path::new("/h/u")), PathBuf::from("/h/u/.agents-orchestrator"));
    }
}
