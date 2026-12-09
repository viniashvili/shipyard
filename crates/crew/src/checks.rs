//! The project's test command: worked out from its files when none is set, and run on a run's finished work.

use std::collections::HashSet;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use tokio::process::{Child, Command};
use tokio_util::sync::CancellationToken;

use crate::fsutil::{asyncfs, read_text};
use crate::paths::clip;

static GROUPS: LazyLock<Mutex<HashSet<i32>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

/// A test run in its own process group. Dropping it stops the whole group.
struct Proc {
    child: Child,
    pgid: i32,
}

impl Proc {
    fn spawn(mut cmd: Command, log: &Path) -> std::io::Result<Self> {
        let out = File::create(log)?;
        cmd.stdin(Stdio::null())
            .stdout(out.try_clone()?)
            .stderr(out)
            .process_group(0)
            .kill_on_drop(true);
        let child = cmd.spawn()?;
        let pgid = child.id().unwrap_or_default() as i32;
        GROUPS.lock().insert(pgid);
        Ok(Self { child, pgid })
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        stop_group(self.pgid);
        GROUPS.lock().remove(&self.pgid);
    }
}

fn stop_group(pgid: i32) {
    if pgid <= 0 {
        return;
    }
    // SAFETY: `killpg` only sends a signal to the process group `pgid` (> 0, the group we created); it touches no memory.
    unsafe { libc::killpg(pgid, libc::SIGTERM) };
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        // SAFETY: as above; a group that already exited just yields ESRCH.
        unsafe { libc::killpg(pgid, libc::SIGKILL) };
    });
}

/// Stop every test run (app quit).
pub fn kill_all() {
    for pgid in GROUPS.lock().drain() {
        // SAFETY: signals a process group we created; no memory is touched.
        unsafe { libc::killpg(pgid, libc::SIGTERM) };
    }
}

/// The last lines of a log file, for showing a failure to an agent.
pub fn log_tail(log: &Path, lines: usize) -> String {
    tail_of(&read_text(log).unwrap_or_default(), lines)
}

fn tail_of(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    let tail = all[all.len().saturating_sub(lines)..].join("\n");
    clip(&tail, 4000)
}

fn shell(command: &str, cwd: &Path, env: &[(String, String)]) -> Command {
    let mut cmd = Command::new("sh");
    cmd.arg("-c")
        .arg(command)
        .current_dir(cwd)
        .envs(env.iter().map(|(k, v)| (k, v)));
    cmd
}

/// The outcome of one test-suite run.
pub struct Suite {
    pub command: String,
    pub ok: bool,
    pub tail: String,
    pub secs: u64,
}

/// A test command worked out from the project's files, for projects without `testCommand`: npm scripts `typecheck`
/// and `test` (not npm's placeholder), `cargo test`, `pytest`, at the root and in first-level folders.
pub fn detect_test_command(project: &Path) -> Option<String> {
    fn in_dir(dir: &Path) -> Vec<String> {
        let mut cmds = vec![];
        if let Ok(raw) = std::fs::read_to_string(dir.join("package.json"))
            && let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw)
        {
            let scripts = v.get("scripts");
            let has = |k: &str| {
                scripts
                    .and_then(|s| s.get(k))
                    .and_then(|s| s.as_str())
                    .is_some_and(|s| !s.contains("no test specified"))
            };
            if has("typecheck") {
                cmds.push("npm run typecheck".to_string());
            }
            if has("test") {
                cmds.push("npm test".to_string());
            }
        }
        if dir.join("Cargo.toml").is_file() {
            cmds.push("cargo test".to_string());
        }
        let pytest = dir.join("pytest.ini").is_file()
            || std::fs::read_to_string(dir.join("pyproject.toml"))
                .is_ok_and(|t| t.contains("pytest"));
        if pytest {
            cmds.push("pytest -q".to_string());
        }
        cmds
    }
    let mut all = in_dir(project);
    if all.is_empty() {
        let mut subs: Vec<PathBuf> = std::fs::read_dir(project)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        subs.sort();
        for sub in subs {
            let name = sub
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_string();
            if name.starts_with('.') || ["node_modules", "target", "dist"].contains(&name.as_str())
            {
                continue;
            }
            all.extend(
                in_dir(&sub)
                    .into_iter()
                    .map(|c| format!("(cd {name} && {c})")),
            );
        }
    }
    (!all.is_empty()).then(|| all.join(" && "))
}

/// Run the project's test command once.
pub async fn run_suite(
    command: &str,
    cwd: &Path,
    env: &[(String, String)],
    log: &Path,
    cancel: &CancellationToken,
) -> Option<Suite> {
    let started = Instant::now();
    let mut proc = Proc::spawn(shell(command, cwd, env), log).ok()?;
    let ok = tokio::select! {
        status = proc.child.wait() => status.is_ok_and(|s| s.success()),
        _ = tokio::time::sleep(Duration::from_secs(20 * 60)) => false,
        _ = cancel.cancelled() => return None,
    };
    let tail = tail_of(&asyncfs::read_text(log).await.unwrap_or_default(), 60);
    Some(Suite {
        command: command.to_string(),
        ok,
        tail,
        secs: started.elapsed().as_secs(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_commands_are_detected_from_project_files() {
        let d = std::env::temp_dir().join(format!("crew-detect-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("frontend")).unwrap();
        std::fs::create_dir_all(d.join("backend")).unwrap();
        assert_eq!(detect_test_command(&d), None);
        std::fs::write(
            d.join("frontend/package.json"),
            r#"{"scripts":{"typecheck":"tsc","test":"node --test"}}"#,
        )
        .unwrap();
        std::fs::write(
            d.join("backend/pyproject.toml"),
            "[tool.pytest.ini_options]\n",
        )
        .unwrap();
        assert_eq!(
            detect_test_command(&d).as_deref(),
            Some(
                "(cd backend && pytest -q) && (cd frontend && npm run typecheck) && (cd frontend && npm test)"
            )
        );
        std::fs::write(
            d.join("package.json"),
            r#"{"scripts":{"test":"echo \"Error: no test specified\" && exit 1"}}"#,
        )
        .unwrap();
        std::fs::write(d.join("Cargo.toml"), "[package]").unwrap();
        assert_eq!(
            detect_test_command(&d).as_deref(),
            Some("cargo test"),
            "root wins; npm's placeholder test is ignored"
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}
