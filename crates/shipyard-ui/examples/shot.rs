//! Offscreen screenshots of the real app for visual checks (needs a GPU, no screen-recording permission).
//!
//! `ORCH_HOME=$(mktemp -d) cargo run -p shipyard-ui --example shot --features snapshot -- <outdir> <dark|light> <name=/path>...`
//!
//! Specs: `name=/route`, `name=keys:cmd-k`, `name=toast`, `name=type:text`, `name=click:x,y`, `name=rclick:x,y`, `name=hover:x,y`.
//! `SIZE=1920x1080` sets the window size (default 1280x800). Starts a throwaway server, registers one scratch git project (`$PROJECT` in paths), and writes `<outdir>/<name>-<theme>.png`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use gpui::{AppContext, VisualTestAppContext, px, size};
use shipyard_ui::app::{AppView, Assets};
use shipyard_ui::state::AppState;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = std::path::PathBuf::from(&args[0]);
    let theme = args[1].clone();
    std::fs::create_dir_all(&out).unwrap();
    assert!(
        std::env::var("ORCH_HOME").is_ok(),
        "set ORCH_HOME to a scratch dir"
    );

    let rt = tokio::runtime::Runtime::new().unwrap();
    let (engine, port) = rt.block_on(crew::server::start_on_free_port(None)).unwrap();
    let base = format!("http://127.0.0.1:{port}/api");
    // The project name comes from the directory name: keep it independent of the random port so renders are reproducible.
    let root = std::env::temp_dir().join("shipyard-shot");
    let _ = std::fs::remove_dir_all(&root);
    let repo = root.join("shot-repo");
    std::fs::create_dir_all(&repo).unwrap();
    for a in [
        vec!["init", "-q", "-b", "main"],
        vec![
            "-c",
            "user.email=a@b.c",
            "-c",
            "user.name=t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "init",
        ],
    ] {
        Command::new("git")
            .args(a)
            .current_dir(&repo)
            .status()
            .unwrap();
    }
    let project: serde_json::Value = ureq::post(&format!("{base}/projects"))
        .send_json(serde_json::json!({"path": repo.to_string_lossy(), "initGit": true}))
        .unwrap()
        .into_json()
        .unwrap();
    let pid = project["project"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("{project}"))
        .to_string();
    let chat_id = if std::env::var("SEED").is_ok() {
        seed(&engine, &base, &pid, &repo)
    } else {
        String::new()
    };
    ureq::put(&format!("{base}/settings"))
        .send_json(serde_json::json!({"theme": theme, "reducedMotion": true}))
        .unwrap();

    let platform = gpui_platform::current_platform(false);
    let mut cx = VisualTestAppContext::with_asset_source(platform, Arc::new(Assets));
    cx.update(|cx| shipyard_ui::app::init(cx, port));
    cx.update(|cx| {
        let n = cx.text_system().all_font_names();
        println!(
            "fonts: {} inter={}",
            n.len(),
            n.iter().any(|f| f.contains("Inter"))
        );
    });
    let (w, h) = std::env::var("SIZE")
        .ok()
        .and_then(|v| {
            let (w, h) = v.split_once('x')?;
            Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?))
        })
        .unwrap_or((1280.0, 800.0));
    let window = cx
        .open_offscreen_window(size(px(w), px(h)), |window, cx| {
            cx.new(|cx| AppView::new(window, cx))
        })
        .unwrap();
    let any = window.into();
    let settle = |cx: &mut VisualTestAppContext| {
        for _ in 0..12 {
            std::thread::sleep(Duration::from_millis(60));
            cx.run_until_parked();
        }
    };
    settle(&mut cx);
    for spec in &args[2..] {
        let (name, path) = spec.split_once('=').unwrap();
        let path = path.replace("$PROJECT", &pid).replace("$CHAT", &chat_id);
        if let Some(keys) = path.strip_prefix("keys:") {
            cx.simulate_keystrokes(any, keys);
        } else if path == "toast" {
            cx.update(|cx| {
                use shipyard_ui::components::toast::{ToastInput, ToastKind, toast};
                toast(
                    cx,
                    ToastInput {
                        text: "Could not start the run: the branch already exists".into(),
                        kind: ToastKind::Error,
                        action: None,
                    },
                );
                toast(
                    cx,
                    ToastInput {
                        text: "Merged into main".into(),
                        kind: ToastKind::Info,
                        action: None,
                    },
                );
            });
        } else if let Some(text) = path.strip_prefix("type:") {
            cx.simulate_input(any, text);
        } else if let Some(xy) = path.strip_prefix("click:") {
            let (x, y) = xy.split_once(',').unwrap();
            let at = gpui::point(px(x.parse().unwrap()), px(y.parse().unwrap()));
            cx.simulate_mouse_move(any, at, None, Default::default());
            settle(&mut cx);
            cx.simulate_click(any, at, Default::default());
        } else if let Some(xy) = path.strip_prefix("rclick:") {
            let (x, y) = xy.split_once(',').unwrap();
            let at = gpui::point(px(x.parse().unwrap()), px(y.parse().unwrap()));
            cx.simulate_mouse_move(any, at, None, Default::default());
            settle(&mut cx);
            cx.simulate_event(
                any,
                gpui::MouseDownEvent {
                    position: at,
                    modifiers: Default::default(),
                    button: gpui::MouseButton::Right,
                    click_count: 1,
                    first_mouse: false,
                },
            );
            cx.simulate_event(
                any,
                gpui::MouseUpEvent {
                    position: at,
                    modifiers: Default::default(),
                    button: gpui::MouseButton::Right,
                    click_count: 1,
                },
            );
        } else if let Some(xy) = path.strip_prefix("hover:") {
            let (x, y) = xy.split_once(',').unwrap();
            let at = gpui::point(px(x.parse().unwrap()), px(y.parse().unwrap()));
            cx.simulate_mouse_move(any, at, None, Default::default());
        } else {
            cx.update(|cx| {
                AppState::global(cx).update(cx, |s, cx| s.set_path(path.clone(), cx));
            });
        }
        settle(&mut cx);
        let img = cx.capture_screenshot(any).unwrap();
        let file = out.join(format!("{name}-{theme}.png"));
        img.save(&file).unwrap();
        println!("{}", file.display());
    }
}

/// `SEED=1`: a chat (`$CHAT`) with messages and runs (`/runs/run-working`, `run-needs`, `run-failed`, `run-done`) in several states, written straight to disk and the store (no agent calls).
fn seed(engine: &crew::engine::Engine, base: &str, pid: &str, repo: &std::path::Path) -> String {
    use crew::types::{Invocation, InvocationStatus, LogKind, Run, RunStatus};
    let now = crew::paths::now();
    let chat: serde_json::Value = ureq::post(&format!("{base}/projects/{pid}/chats"))
        .send_json(serde_json::json!({}))
        .unwrap()
        .into_json()
        .unwrap();
    let cid = chat["chat"]["id"]
        .as_str()
        .or(chat["id"].as_str())
        .unwrap_or_else(|| panic!("{chat}"));
    let dir = repo.join(".orchestrator/chats").join(cid);
    let msgs = [
        serde_json::json!({"kind":"user","id":"m-1","ts":now,"text":"Add a dark mode toggle to the settings page and make sure the choice is remembered between launches."}),
        serde_json::json!({"kind":"assistant","id":"m-2","ts":now,"text":"I'll look at how settings are stored first.\n\n## Plan\n\n1. Add a `theme` field to the settings file\n2. Wire the toggle in the **Settings** page\n3. Apply it on startup\n\n```rust\nfn apply(theme: Theme) {\n    set_global(theme);\n}\n```\n\nThis is a very long unbroken line to check wrapping: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","tools":[{"name":"Read","arg":"src/settings.rs"},{"name":"Grep","arg":"theme"},{"name":"Bash","arg":"cargo test -p crew"}]}),
        serde_json::json!({"kind":"proposal","id":"m-3","ts":now,"proposal":{"id":"p-1","kind":"run","prompt":"Add a dark mode toggle to Settings and persist it","reason":"Touches settings and the UI","status":"pending"}}),
        serde_json::json!({"kind":"error","id":"m-4","ts":now,"text":"The assistant stopped: API overloaded"}),
    ];
    let body: String = msgs.iter().map(|m| format!("{m}\n")).collect();
    std::fs::write(dir.join("messages.jsonl"), body).unwrap();

    let mk = |id: &str, status: RunStatus, prompt: &str, summary: Option<&str>| {
        // Distinct timestamps (a second apart) keep the order of runs stable between renders.
        let at = {
            let back = match id {
                "run-working" => 1,
                "run-needs" => 2,
                "run-failed" => 3,
                _ => 4,
            };
            (chrono::Utc::now() - chrono::Duration::seconds(back))
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        };
        let run = Run {
            id: id.into(),
            project_id: pid.into(),
            prompt: prompt.into(),
            status,
            created_at: at.clone(),
            updated_at: at,
            base_branch: "main".into(),
            base_commit: "0".repeat(40),
            base_dirty: false,
            branch: format!("shipyard/{id}"),
            worktree: repo
                .join(".orchestrator/wt")
                .join(id)
                .to_string_lossy()
                .into(),
            artifacts_dir: repo
                .join(".orchestrator/runs")
                .join(id)
                .join("artifacts")
                .to_string_lossy()
                .into(),
            model_override: None,
            session_id: None,
            summary: summary.map(String::from),
            learned: vec![],
            guides: vec![],
            invocations: ["architect", "backend-engineer", "frontend-engineer"]
                .iter()
                .enumerate()
                .map(|(i, a)| Invocation {
                    id: format!("{id}-i{i}"),
                    agent: (*a).into(),
                    model: "sonnet".into(),
                    effort: None,
                    label: format!("{a} task"),
                    status: if status == RunStatus::Running && i == 2 {
                        InvocationStatus::Running
                    } else {
                        InvocationStatus::Done
                    },
                    started_at: now.clone(),
                    ended_at: None,
                    summary: Some("Done: implemented and tested.".into()),
                    error: None,
                    pid: None,
                    activity: (status == RunStatus::Running && i == 2)
                        .then(|| "Edit: src/app.rs".into()),
                    activity_at: None,
                })
                .collect(),
            error: (status == RunStatus::Failed).then(|| "agent exited with code 1".into()),
            merged: None,
            activity: None,
            follow_ups: vec![],
        };
        let d = repo.join(".orchestrator/runs").join(id);
        std::fs::create_dir_all(&d).unwrap();
        engine.store.create(run, d).unwrap();
        for i in 0..40 {
            engine.store.log(
                id,
                Some(&format!("{id}-i0")),
                if i % 5 == 0 {
                    LogKind::Tool
                } else {
                    LogKind::Text
                },
                format!("log line {i} with some text to see how it wraps in the run log"),
            );
        }
        engine
            .store
            .log(id, None, LogKind::Error, "something failed");
    };
    mk(
        "run-working",
        RunStatus::Running,
        "Add a dark mode toggle",
        None,
    );
    mk(
        "run-needs",
        RunStatus::AwaitingApproval,
        "Rewrite the settings page layout so it works on narrow screens and keeps the existing keyboard shortcuts working",
        Some("Ready for review: 3 files changed.\n\n- settings.rs\n- app.rs"),
    );
    mk("run-failed", RunStatus::Failed, "Fix the flaky test", None);
    mk(
        "run-done",
        RunStatus::Completed,
        "Rename the crew page",
        Some("Renamed."),
    );
    cid.to_string()
}
