//! `shipyard` — Shipyard CLI. Talks to the local server; starts it in the background when needed.

use std::fs;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand};
use serde_json::{Value, json};

use crew::paths::{app_root, orch_home, web_dist};
use crew::server::{HOST, default_port};

#[derive(Parser)]
#[command(
    name = "shipyard",
    version,
    about = "Shipyard — role-based AI agent pipelines on any project"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Start the server in the background (UI at http://127.0.0.1:4317)
    Start {
        /// Run in this terminal instead of the background
        #[arg(long)]
        foreground: bool,
    },
    /// Stop the background server
    Stop,
    /// Open the UI in your browser
    Open,
    /// Register a project (default: current directory)
    Init {
        dir: Option<PathBuf>,
        /// Answer yes to "initialise git?"
        #[arg(long, short)]
        yes: bool,
    },
    /// Start a run in the current project
    Run {
        #[arg(required = true, num_args = 1..)]
        request: Vec<String>,
        /// Run every agent on Haiku (cheap trial runs)
        #[arg(long)]
        economy: bool,
        /// Run every agent on this model
        #[arg(long)]
        model: Option<String>,
        /// If the project has uncommitted changes: commit them first (commit) or start without them (ignore).
        /// Asks when not given.
        #[arg(long, value_parser = ["commit", "ignore"])]
        uncommitted: Option<String>,
    },
    /// Recent runs for the current project
    Status,
    /// Write agents to .claude/agents/ for interactive Claude Code use
    ExportClaude {
        #[arg(long)]
        overwrite: bool,
    },
    /// Run the server in the foreground (used by `start`)
    #[command(hide = true)]
    Serve,
}

fn base() -> String {
    format!("http://{HOST}:{}", default_port())
}

fn pid_file() -> PathBuf {
    orch_home().join("server.pid")
}

fn log_file() -> PathBuf {
    orch_home().join("server.log")
}

fn api(method: &str, route: &str, body: Option<Value>) -> Result<Value> {
    let req =
        ureq::request(method, &format!("{}/api{route}", base())).timeout(Duration::from_secs(30));
    let res = match body {
        Some(b) => req.send_json(b),
        None => req.call(),
    };
    match res {
        Ok(r) => Ok(r.into_json()?),
        Err(ureq::Error::Status(_, r)) => {
            let v: Value = r.into_json().unwrap_or_default();
            let msg = v["error"].as_str().unwrap_or("request failed").to_string();
            Err(match v["code"].as_str() {
                Some(code) => anyhow!("{code}:{msg}"),
                None => anyhow!(msg),
            })
        }
        Err(e) => Err(anyhow!("cannot reach the server: {e}")),
    }
}

fn is_up() -> bool {
    ureq::get(&format!("{}/api/projects", base()))
        .timeout(Duration::from_millis(800))
        .call()
        .is_ok()
}

fn ensure_ui_built() -> Result<()> {
    if web_dist().join("index.html").exists() {
        return Ok(());
    }
    let root = app_root();
    if !root.join("package.json").exists() {
        bail!("UI files not found at {}", web_dist().display());
    }
    println!("Building UI (first start)…");
    let status = Command::new("npm")
        .args(["run", "build", "--silent"])
        .current_dir(root)
        .status()
        .context("running npm")?;
    if !status.success() {
        bail!("UI build failed");
    }
    Ok(())
}

fn start(quiet: bool) -> Result<()> {
    if is_up() {
        if !quiet {
            println!("Already running at {}", base());
        }
        return Ok(());
    }
    ensure_ui_built()?;
    fs::create_dir_all(orch_home())?;
    let log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_file())?;
    let child = Command::new(std::env::current_exe()?)
        .arg("serve")
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .spawn()
        .context("starting server")?;
    fs::write(pid_file(), child.id().to_string())?;
    for _ in 0..50 {
        if is_up() {
            if !quiet {
                println!(
                    "Shipyard running at {} (logs: {})",
                    base(),
                    log_file().display()
                );
            }
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    bail!("server did not start — see {}", log_file().display())
}

fn current_project() -> Result<Value> {
    let cwd = std::env::current_dir()?;
    let projects = api("GET", "/projects", None)?;
    let found = projects
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["path"].as_str().is_some_and(|path| cwd.starts_with(path)))
        .max_by_key(|p| p["path"].as_str().map(str::len).unwrap_or(0))
        .cloned();
    found.ok_or_else(|| {
        anyhow!(
            "{} is not a registered project — run \"shipyard init\" first",
            cwd.display()
        )
    })
}

fn confirm(question: &str, yes: bool) -> bool {
    if yes {
        return true;
    }
    print!("{question} [y/N] ");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    let _ = std::io::stdin().lock().read_line(&mut line);
    matches!(line.trim().to_lowercase().as_str(), "y" | "yes")
}

fn open_url(url: &str) {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = Command::new(opener)
        .arg(url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

fn serve() -> Result<()> {
    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(async {
        let port = default_port();
        if let Err(e) = crew::server::start(port, None).await {
            if e.downcast_ref::<std::io::Error>()
                .is_some_and(|io| io.kind() == std::io::ErrorKind::AddrInUse)
            {
                bail!("Port {port} is already in use — is Shipyard already running?");
            }
            return Err(e);
        }
        println!(
            "Shipyard → http://{HOST}:{port}  (data: {})",
            orch_home().display()
        );
        // Stop agent processes with the server; their runs become "interrupted" and can be resumed.
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
        crew::claude::kill_all_agents();
        tokio::time::sleep(Duration::from_millis(300)).await;
        Ok(())
    })
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Serve => serve(),
        Cmd::Start { foreground: true } => {
            ensure_ui_built()?;
            serve()
        }
        Cmd::Start { foreground: false } => start(false),
        Cmd::Stop => {
            let pid: Option<i32> = fs::read_to_string(pid_file())
                .ok()
                .and_then(|s| s.trim().parse().ok());
            let Some(pid) = pid else {
                println!("No background server found.");
                return Ok(());
            };
            // SAFETY: kill(2) has no memory-safety preconditions; a stale pid just fails.
            unsafe { libc::kill(pid, libc::SIGTERM) };
            let _ = fs::remove_file(pid_file());
            for _ in 0..50 {
                if !is_up() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            println!(
                "Stopped. Runs in progress are marked interrupted; resume them after the next start."
            );
            Ok(())
        }
        Cmd::Open => {
            start(true)?;
            open_url(&base());
            Ok(())
        }
        Cmd::Init { dir, yes } => {
            start(true)?;
            let dir = dir.unwrap_or_else(|| PathBuf::from("."));
            let dir = dir
                .canonicalize()
                .with_context(|| format!("{} does not exist", dir.display()))?;
            let path = dir.display().to_string();
            let result = match api("POST", "/projects", Some(json!({ "path": path }))) {
                Err(e) if e.to_string().starts_with("NEEDS_GIT:") => {
                    if !confirm(
                        &format!(
                            "{path} is not a git repo with commits. Run \"git init\" and make an initial commit?"
                        ),
                        yes,
                    ) {
                        return Ok(());
                    }
                    api(
                        "POST",
                        "/projects",
                        Some(json!({ "path": path, "initGit": true })),
                    )?
                }
                other => other?,
            };
            let p = &result["project"];
            println!(
                "Registered \"{}\" ({}).",
                p["name"].as_str().unwrap_or_default(),
                p["id"].as_str().unwrap_or_default()
            );
            println!(
                "Settings: {}",
                Path::new(&path)
                    .join(".orchestrator")
                    .join("config.yaml")
                    .display()
            );
            println!("Project-only agents go in .orchestrator/agents.");
            Ok(())
        }
        Cmd::Run {
            request,
            economy,
            model,
            uncommitted,
        } => {
            let prompt = request.join(" ");
            start(true)?;
            let project = current_project()?;
            let model = model.or_else(|| economy.then(|| "haiku".to_string()));
            let body = |uncommitted: Option<&str>| {
                Some(
                    json!({ "projectId": project["id"], "prompt": prompt, "modelOverride": model, "uncommitted": uncommitted }),
                )
            };
            let run = match api("POST", "/runs", body(uncommitted.as_deref())) {
                Err(e) if e.to_string().starts_with("DIRTY:") => {
                    println!("{}", e.to_string().trim_start_matches("DIRTY:"));
                    let choice = if confirm(
                        "Commit them before starting, so the run includes them?",
                        false,
                    ) {
                        "commit"
                    } else if confirm("Start from the last commit without them?", false) {
                        "ignore"
                    } else {
                        return Ok(());
                    };
                    api("POST", "/runs", body(Some(choice)))?
                }
                other => other?,
            };
            println!(
                "Started run {} on branch {}",
                run["id"].as_str().unwrap_or_default(),
                run["branch"].as_str().unwrap_or_default()
            );
            println!(
                "Watch it: {}/runs/{}",
                base(),
                run["id"].as_str().unwrap_or_default()
            );
            Ok(())
        }
        Cmd::Status => {
            start(true)?;
            let project = current_project()?;
            let runs = api(
                "GET",
                &format!(
                    "/runs?project={}",
                    project["id"].as_str().unwrap_or_default()
                ),
                None,
            )?;
            let runs = runs.as_array().cloned().unwrap_or_default();
            if runs.is_empty() {
                println!("No runs yet.");
            }
            for r in runs.iter().take(15) {
                let title: String = r["prompt"]
                    .as_str()
                    .unwrap_or_default()
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take(60)
                    .collect();
                println!(
                    "{}  {:<17}  {title}",
                    r["id"].as_str().unwrap_or_default(),
                    r["status"].as_str().unwrap_or_default()
                );
            }
            Ok(())
        }
        Cmd::ExportClaude { overwrite } => {
            start(true)?;
            let project = current_project()?;
            let r = api(
                "POST",
                &format!(
                    "/projects/{}/export-claude",
                    project["id"].as_str().unwrap_or_default()
                ),
                Some(json!({ "overwrite": overwrite })),
            )?;
            let skipped: Vec<&str> = r["skipped"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            print!(
                "Wrote {} agent(s) to {}",
                r["written"].as_array().map(Vec::len).unwrap_or(0),
                r["dir"].as_str().unwrap_or_default()
            );
            if !skipped.is_empty() {
                print!(
                    "; skipped existing: {} (use --overwrite)",
                    skipped.join(", ")
                );
            }
            println!();
            Ok(())
        }
    }
}
