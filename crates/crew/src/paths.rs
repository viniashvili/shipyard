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

/// Where `library/` and `web/dist` live: `ORCH_APP_ROOT` if set; the app bundle's
/// `Contents/Resources` when running from inside `Shipyard.app` (the `shipyard` installed by the app);
/// otherwise the repository this binary was built from.
pub fn app_root() -> &'static Path {
    ROOT.get_or_init(|| {
        if let Some(p) = std::env::var_os("ORCH_APP_ROOT") {
            return PathBuf::from(p);
        }
        // `shipyard` is usually a symlink into the bundle: resolve it to find Contents/Resources.
        let bundled = std::env::current_exe()
            .and_then(|e| e.canonicalize())
            .ok()
            .and_then(|e| Some(e.parent()?.parent()?.join("Resources")))
            .filter(|r| r.join("library").is_dir());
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
        None => dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")).join(".agents-orchestrator"),
    })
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
