//! What Shipyard prepares before testers start, so they don't each redo it: one run of the test suite,
//! the app (`previewCommand`), a headless Chrome for UI criteria, and the split of criteria between testers.

use std::collections::HashSet;
use std::fs::File;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use tokio::process::{Child, Command};
use tokio_util::sync::CancellationToken;

use crate::git;
use crate::paths::clip;
use crate::types::Criterion;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Unit tests, a command, reading code.
    Code,
    /// Needs the app or a server running.
    Service,
    /// Needs a browser.
    Ui,
}

/// How a criterion is checked: the label the spec gave it, or a guess from its text for older runs.
pub fn kind_of(c: &Criterion) -> Kind {
    match c.check.as_deref() {
        Some("code") => Kind::Code,
        Some("service") => Kind::Service,
        Some("ui") => Kind::Ui,
        _ => guess_kind(&c.text),
    }
}

fn guess_kind(text: &str) -> Kind {
    const UI: [&str; 24] = [
        "ui", "page", "screen", "button", "click", "layout", "css", "style", "styles", "colour", "color", "browser", "screenshot",
        "theme", "font", "contrast", "tooltip", "modal", "dialog", "sidebar", "hover", "keyboard", "responsive", "badge",
    ];
    const SERVICE: [&str; 9] = ["http", "endpoint", "api", "server", "request", "response", "websocket", "curl", "status code"];
    let lower = text.to_lowercase();
    let words: HashSet<&str> = lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let has = |list: &[&str]| list.iter().any(|w| if w.contains(' ') { lower.contains(w) } else { words.contains(w) });
    if has(&UI) {
        Kind::Ui
    } else if has(&SERVICE) || ["get /", "post /", "put /", "patch /", "delete /"].iter().any(|m| lower.contains(m)) {
        Kind::Service
    } else {
        Kind::Code
    }
}

/// The criteria one tester verifies. `app`: it gets the running app and browser (all other testers check with code).
#[derive(Debug, PartialEq, Eq)]
pub struct Group {
    pub ids: Vec<String>,
    pub app: bool,
}

/// Split criteria between testers by how they are checked, not by position: setting up the app and a browser is
/// the slow part, so every criterion that needs them goes to one tester, and the quick ones are spread over the rest.
/// Below `from` criteria (or with `from` = 0) one tester does everything.
pub fn tester_groups(items: &[(String, Kind)], from: usize) -> Vec<Group> {
    let heavy: Vec<String> = items.iter().filter(|(_, k)| *k != Kind::Code).map(|(id, _)| id.clone()).collect();
    let light: Vec<String> = items.iter().filter(|(_, k)| *k == Kind::Code).map(|(id, _)| id.clone()).collect();
    if from == 0 || items.len() < from.max(2) {
        return vec![Group { ids: items.iter().map(|(id, _)| id.clone()).collect(), app: !heavy.is_empty() }];
    }
    let mut groups = vec![];
    let light_testers = if heavy.is_empty() { light.len().div_ceil(6).clamp(2, 3) } else if light.len() >= 6 { 2 } else { 1 };
    if !heavy.is_empty() {
        groups.push(Group { ids: heavy, app: true });
    }
    if !light.is_empty() {
        let size = light.len().div_ceil(light_testers);
        groups.extend(light.chunks(size).map(|c| Group { ids: c.to_vec(), app: false }));
    }
    groups
}

const UI_EXTENSIONS: [&str; 12] = ["tsx", "jsx", "vue", "svelte", "astro", "css", "scss", "sass", "less", "html", "hbs", "erb"];

/// Whether a change touches the UI: one of `ui_paths` (path prefixes) if the project sets them, else a UI file type.
pub fn touches_ui(files: &[String], ui_paths: Option<&[String]>) -> bool {
    files.iter().any(|f| match ui_paths {
        Some(prefixes) => prefixes.iter().map(|p| p.trim_start_matches("./")).any(|p| !p.is_empty() && f.starts_with(p)),
        None => Path::new(f).extension().and_then(|e| e.to_str()).is_some_and(|e| UI_EXTENSIONS.contains(&e.to_lowercase().as_str())),
    })
}

/// Files changed between `base` and HEAD in the worktree (empty if git can't tell).
pub async fn changed_files(worktree: &Path, base: &str) -> Vec<String> {
    match git::git(worktree, &["diff", "--name-only", base, "HEAD"], true).await {
        Ok(o) if o.code == 0 => o.stdout.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect(),
        _ => vec![],
    }
}

// ------------------------------------------------------------ background processes

static GROUPS: LazyLock<Mutex<HashSet<i32>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

/// A process Shipyard started for verification, in its own process group. Dropping it stops the whole group.
pub struct Proc {
    child: Child,
    pgid: i32,
    cleanup: Option<PathBuf>,
}

impl Proc {
    fn spawn(mut cmd: Command, log: &Path, cleanup: Option<PathBuf>) -> std::io::Result<Self> {
        let out = File::create(log)?;
        cmd.stdin(Stdio::null()).stdout(out.try_clone()?).stderr(out).process_group(0).kill_on_drop(true);
        let child = cmd.spawn()?;
        let pgid = child.id().unwrap_or_default() as i32;
        GROUPS.lock().insert(pgid);
        Ok(Self { child, pgid, cleanup })
    }

    fn exited(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        stop_group(self.pgid);
        GROUPS.lock().remove(&self.pgid);
        if let Some(dir) = self.cleanup.take() {
            // Chrome writes its profile while shutting down: remove it once it's gone.
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(3));
                let _ = std::fs::remove_dir_all(dir);
            });
        }
    }
}

fn stop_group(pgid: i32) {
    if pgid <= 0 {
        return;
    }
    unsafe { libc::killpg(pgid, libc::SIGTERM) };
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        unsafe { libc::killpg(pgid, libc::SIGKILL) };
    });
}

/// Stop every app and browser started for verification (app quit).
pub fn kill_all() {
    for pgid in GROUPS.lock().drain() {
        unsafe { libc::killpg(pgid, libc::SIGTERM) };
    }
}

fn free_port() -> Option<u16> {
    TcpListener::bind(("127.0.0.1", 0)).ok()?.local_addr().ok().map(|a| a.port())
}

fn listening(port: u16) -> bool {
    TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(300)).is_ok()
}

/// The last lines of a log file, for showing a failure to an agent.
pub fn log_tail(log: &Path, lines: usize) -> String {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    let tail = all[all.len().saturating_sub(lines)..].join("\n");
    clip(&tail, 4000)
}

fn shell(command: &str, cwd: &Path, env: &[(String, String)]) -> Command {
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(command).current_dir(cwd).envs(env.iter().map(|(k, v)| (k, v)));
    cmd
}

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
            let has = |k: &str| scripts.and_then(|s| s.get(k)).and_then(|s| s.as_str()).is_some_and(|s| !s.contains("no test specified"));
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
            || std::fs::read_to_string(dir.join("pyproject.toml")).is_ok_and(|t| t.contains("pytest"));
        if pytest {
            cmds.push("pytest -q".to_string());
        }
        cmds
    }
    let mut all = in_dir(project);
    if all.is_empty() {
        let mut subs: Vec<PathBuf> = std::fs::read_dir(project).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        subs.sort();
        for sub in subs {
            let name = sub.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
            if name.starts_with('.') || ["node_modules", "target", "dist"].contains(&name.as_str()) {
                continue;
            }
            all.extend(in_dir(&sub).into_iter().map(|c| format!("(cd {name} && {c})")));
        }
    }
    (!all.is_empty()).then(|| all.join(" && "))
}

/// Run the project's test command once, for all testers.
pub async fn run_suite(command: &str, cwd: &Path, env: &[(String, String)], log: &Path, cancel: &CancellationToken) -> Option<Suite> {
    let started = Instant::now();
    let mut proc = Proc::spawn(shell(command, cwd, env), log, None).ok()?;
    let ok = tokio::select! {
        status = proc.child.wait() => status.is_ok_and(|s| s.success()),
        _ = tokio::time::sleep(Duration::from_secs(20 * 60)) => false,
        _ = cancel.cancelled() => return None,
    };
    Some(Suite { command: command.to_string(), ok, tail: log_tail(log, 60), secs: started.elapsed().as_secs() })
}

/// Start the app with the project's `previewCommand` on a free port and wait until it listens.
/// Err carries what went wrong, with the end of the app's output.
pub async fn start_preview(command: &str, cwd: &Path, env: &[(String, String)], log: &Path, cancel: &CancellationToken) -> Result<(Proc, u16), String> {
    let port = free_port().ok_or("no free port")?;
    let mut env = env.to_vec();
    env.push(("PORT".into(), port.to_string()));
    let mut proc = Proc::spawn(shell(&command.replace("{PORT}", &port.to_string()), cwd, &env), log, None).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(5 * 60);
    loop {
        if listening(port) {
            return Ok((proc, port));
        }
        if proc.exited() {
            return Err(format!("it exited before listening on port {port}:\n{}", log_tail(log, 30)));
        }
        if Instant::now() > deadline {
            return Err(format!("nothing listened on port {port} after 5 minutes:\n{}", log_tail(log, 30)));
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(500)) => {}
            _ = cancel.cancelled() => return Err("cancelled".into()),
        }
    }
}

const LINUX_BROWSERS: [&str; 9] = ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser", "microsoft-edge", "microsoft-edge-stable", "brave", "brave-browser", "chrome"];

/// First existing browser: directories of `path` in order, then the `fixed` locations.
fn find_browser(path: Option<&std::ffi::OsStr>, fixed: &[PathBuf]) -> Option<PathBuf> {
    let on_path = path.into_iter().flat_map(std::env::split_paths).flat_map(|d| LINUX_BROWSERS.iter().map(move |n| d.join(n)));
    on_path.chain(fixed.iter().cloned()).find(|p| p.is_file())
}

fn linux_fixed_browser_paths() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = LINUX_BROWSERS.iter().map(|n| PathBuf::from("/usr/bin").join(n)).collect();
    v.extend(["/snap/bin/chromium", "/opt/google/chrome/chrome", "/opt/microsoft/msedge/microsoft-edge", "/opt/brave.com/brave/brave"].map(PathBuf::from));
    v
}

fn chrome_path() -> Option<PathBuf> {
    let mac = cfg!(target_os = "macos");
    if mac {
        let home = dirs::home_dir().unwrap_or_default();
        let apps_in = ["Google Chrome.app/Contents/MacOS/Google Chrome", "Chromium.app/Contents/MacOS/Chromium", "Microsoft Edge.app/Contents/MacOS/Microsoft Edge"];
        let apps = [PathBuf::from("/Applications"), home.join("Applications")];
        if let Some(p) = apps_in.iter().flat_map(|m| apps.iter().map(move |a| a.join(m))).find(|p| p.exists()) {
            return Some(p);
        }
    }
    let fixed = if mac { Vec::new() } else { linux_fixed_browser_paths() };
    find_browser(std::env::var_os("PATH").as_deref(), &fixed)
}

/// Start a headless Chrome with a DevTools port, for `shipyard browser`.
pub async fn start_browser(log: &Path) -> Result<(Proc, u16), String> {
    let chrome = chrome_path().ok_or("Chrome/Chromium not found")?;
    let port = free_port().ok_or("no free port")?;
    let profile = crate::paths::orch_home().join("tmp").join(format!("chrome-{port}"));
    let mut cmd = Command::new(chrome);
    if cfg!(target_os = "linux") && unsafe { libc::geteuid() } == 0 {
        cmd.arg("--no-sandbox");
    }
    cmd.args([
        "--headless=new",
        &format!("--remote-debugging-port={port}"),
        &format!("--user-data-dir={}", profile.display()),
        "--window-size=1440,1000",
        "--hide-scrollbars",
        "--disable-gpu",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-background-networking",
        "--disable-component-update",
        "--disable-sync",
        "--use-mock-keychain",
        "--password-store=basic",
        "about:blank",
    ]);
    let mut proc = Proc::spawn(cmd, log, Some(profile)).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(30);
    while !listening(port) {
        if proc.exited() || Instant::now() > deadline {
            return Err(format!("Chrome didn't start:\n{}", log_tail(log, 15)));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    Ok((proc, port))
}

/// The `shipyard` CLI testers call for `shipyard browser`: next to this executable (the app bundle or a cargo
/// build), else on PATH.
pub fn cli_bin() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.canonicalize().ok())
        .and_then(|e| e.parent().map(|d| d.join("shipyard")))
        .filter(|p| p.is_file())
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "shipyard".into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn test_commands_are_detected_from_project_files() {
        let d = std::env::temp_dir().join(format!("crew-detect-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("frontend")).unwrap();
        std::fs::create_dir_all(d.join("backend")).unwrap();
        assert_eq!(detect_test_command(&d), None);
        std::fs::write(d.join("frontend/package.json"), r#"{"scripts":{"typecheck":"tsc","test":"node --test"}}"#).unwrap();
        std::fs::write(d.join("backend/pyproject.toml"), "[tool.pytest.ini_options]\n").unwrap();
        assert_eq!(detect_test_command(&d).as_deref(), Some("(cd backend && pytest -q) && (cd frontend && npm run typecheck) && (cd frontend && npm test)"));
        std::fs::write(d.join("package.json"), r#"{"scripts":{"test":"echo \"Error: no test specified\" && exit 1"}}"#).unwrap();
        std::fs::write(d.join("Cargo.toml"), "[package]").unwrap();
        assert_eq!(detect_test_command(&d).as_deref(), Some("cargo test"), "root wins; npm's placeholder test is ignored");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn finds_every_linux_browser_on_path() {
        for (i, name) in LINUX_BROWSERS.iter().enumerate() {
            let dir = std::env::temp_dir().join(format!("shipyard-browser-{}-{i}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(name), "").unwrap();
            assert_eq!(super::find_browser(Some(dir.as_os_str()), &[]), Some(dir.join(name)), "{name}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn browser_none_or_fixed_fallback() {
        let dir = std::env::temp_dir().join(format!("shipyard-browser-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(super::find_browser(Some(dir.as_os_str()), &[]), None);
        assert_eq!(super::find_browser(None, &[]), None);
        let fixed = dir.join("fixed-chrome");
        std::fs::write(&fixed, "").unwrap();
        assert_eq!(super::find_browser(Some(dir.as_os_str()), &[dir.join("missing"), fixed.clone()]), Some(fixed));
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::*;

    fn items(spec: &[(&str, Kind)]) -> Vec<(String, Kind)> {
        spec.iter().map(|(id, k)| (id.to_string(), *k)).collect()
    }

    #[test]
    fn app_criteria_go_to_one_tester_and_code_ones_are_spread() {
        use Kind::*;
        let list = items(&[("AC-1", Code), ("AC-2", Code), ("AC-3", Service), ("AC-4", Code), ("AC-5", Ui), ("AC-6", Code), ("AC-7", Ui), ("AC-8", Code)]);
        let g = tester_groups(&list, 8);
        assert_eq!(g[0], Group { ids: vec!["AC-3".into(), "AC-5".into(), "AC-7".into()], app: true });
        assert_eq!(g[1], Group { ids: vec!["AC-1".into(), "AC-2".into(), "AC-4".into(), "AC-6".into(), "AC-8".into()], app: false });
        assert_eq!(g.len(), 2);

        let small = tester_groups(&list[..5], 8);
        assert_eq!(small.len(), 1, "few criteria: one tester");
        assert!(small[0].app);

        let code_only: Vec<_> = (1..=12).map(|i| (format!("AC-{i}"), Code)).collect();
        let g = tester_groups(&code_only, 8);
        assert_eq!((g.len(), g.iter().all(|g| !g.app)), (2, true));
        assert_eq!(tester_groups(&code_only, 0).len(), 1);

        let mut many_code = code_only.clone();
        many_code.push(("AC-13".into(), Ui));
        let g = tester_groups(&many_code, 8);
        assert_eq!(g.len(), 3, "one app tester + two code testers");
        assert_eq!(g.iter().map(|g| g.ids.len()).sum::<usize>(), 13);
    }

    #[test]
    fn ui_touch_uses_ui_paths_or_file_types() {
        let files = vec!["crates/crew/src/engine.rs".to_string(), "web/src/api.ts".to_string()];
        assert!(!touches_ui(&files, None), ".ts alone could be backend code");
        assert!(touches_ui(&files, Some(&["web/".into()])));
        assert!(touches_ui(&["web/src/pages/Run.tsx".into()], None));
        assert!(!touches_ui(&files, Some(&["./app/".into()])));
    }

    #[test]
    fn unlabelled_criteria_are_guessed_from_their_text() {
        let c = |text: &str| Criterion::new("AC-1".into(), text.into(), vec![]);
        assert_eq!(kind_of(&c("The Library page greys out disabled agents with a badge")), Kind::Ui);
        assert_eq!(kind_of(&c("POST /api/projects/{id}/agents/x/disable adds the name")), Kind::Service);
        assert_eq!(kind_of(&c("ProjectConfig accepts disabledAgents; old configs still load")), Kind::Code);
        assert_eq!(kind_of(&c("The build passes")), Kind::Code, "'build' is not 'ui'");
        let labelled = Criterion { check: Some("code".into()), ..c("The page shows a badge") };
        assert_eq!(kind_of(&labelled), Kind::Code, "the spec's label wins");
    }
}
