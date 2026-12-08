//! Shipyard desktop app: runs the orchestrator server in-process and shows the UI
//! in a native, translucent macOS window.

use std::sync::Arc;

use crew::api::DesktopHooks;
use tauri::menu::{Menu, MenuItem, MenuItemKind, PredefinedMenuItem};
use tauri::window::{Effect, EffectState, EffectsBuilder};
use tauri::{AppHandle, LogicalPosition, Manager, RunEvent, TitleBarStyle, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

/// Runs before the UI's own scripts: tells it it's inside the app and wires native features
/// through the embedded server (folder picker, opening links in the browser).
const INIT_SCRIPT: &str = r#"
window.orch = {
  desktop: true,
  pickFolder: async () => (await (await fetch('/api/pick-folder', { method: 'POST' })).json()).path ?? null,
};
document.addEventListener('click', (e) => {
  const a = e.target instanceof Element ? e.target.closest('a[target=_blank]') : null;
  if (!a || !a.href) return;
  e.preventDefault();
  fetch('/api/open-external', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ url: a.href }) });
}, true);
"#;

/// Release builds only: keeps the webview's Reload/Back menu and reload/history keys away even
/// before the UI has loaded (or if it fails to). The UI adds its own Cut/Copy/Paste menu on top.
const NO_BROWSER_SCRIPT: &str = r#"
document.addEventListener('contextmenu', (e) => e.preventDefault(), true);
window.addEventListener('keydown', (e) => {
  const k = e.key.toLowerCase(), mod = e.metaKey || e.ctrlKey;
  if (k === 'f5' || (mod && k === 'r') || (e.metaKey && (k === '[' || k === ']')) || (e.altKey && !mod && (k === 'arrowleft' || k === 'arrowright'))) e.preventDefault();
}, true);
"#;

/// Apps launched from Finder get a minimal PATH; agents need the user's (claude, git, node, brew…).
fn adopt_login_shell_path() {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    let out = std::process::Command::new(shell).args(["-ilc", "printf '__PATH__%s' \"$PATH\""]).output();
    let path = out.ok().and_then(|o| String::from_utf8_lossy(&o.stdout).rsplit("__PATH__").next().map(|p| p.trim().to_string())).filter(|p| !p.is_empty());
    let path = path.unwrap_or_else(|| format!("/opt/homebrew/bin:/usr/local/bin:{}", std::env::var("PATH").unwrap_or_default()));
    // SAFETY: called first thing in main, before any other thread exists.
    unsafe { std::env::set_var("PATH", path) };
}

const INSTALL_CLI: &str = "install-cli";

/// Like VS Code's "Install 'code' command": symlink the `shipyard` shipped inside the app into
/// /usr/local/bin (on every user's PATH). macOS asks for an administrator password.
fn install_cli(app: &AppHandle) {
    let notify = |kind: MessageDialogKind, text: String| {
        app.dialog().message(text).title("Command line tool").kind(kind).show(|_| {});
    };
    let bundled = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("shipyard"))).filter(|p| p.is_file());
    let Some(bin) = bundled else {
        notify(MessageDialogKind::Warning, "The shipyard command is only bundled in the installed app (not in a development build).".into());
        return;
    };
    let script = format!(
        "do shell script \"mkdir -p /usr/local/bin && ln -sf '{}' /usr/local/bin/shipyard\" with administrator privileges with prompt \"Shipyard wants to install the shipyard command in /usr/local/bin.\"",
        bin.display()
    );
    match std::process::Command::new("osascript").args(["-e", &script]).output() {
        Ok(out) if out.status.success() => notify(
            MessageDialogKind::Info,
            "Installed. Open a new terminal and run:\n\n  shipyard init      (inside a project)\n  shipyard run \"…\"\n  shipyard --help".into(),
        ),
        // -128: the user cancelled the password prompt.
        Ok(out) if String::from_utf8_lossy(&out.stderr).contains("-128") => {}
        Ok(out) => notify(MessageDialogKind::Error, format!("Could not install: {}", String::from_utf8_lossy(&out.stderr).trim())),
        Err(e) => notify(MessageDialogKind::Error, format!("Could not install: {e}")),
    }
}

fn main() {
    adopt_login_shell_path();
    let port = crew::server::default_port();

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .on_menu_event(|app, event| {
            if event.id() == INSTALL_CLI {
                let app = app.clone();
                std::thread::spawn(move || install_cli(&app));
            }
        })
        .setup(move |app| {
            // Standard macOS menu, plus "Install Command Line Tool…" under the app menu.
            let menu = Menu::default(app.handle())?;
            if let Some(MenuItemKind::Submenu(app_menu)) = menu.items()?.into_iter().next() {
                app_menu.insert(&MenuItem::with_id(app, INSTALL_CLI, "Install Command Line Tool…", true, None::<&str>)?, 2)?;
                app_menu.insert(&PredefinedMenuItem::separator(app)?, 3)?;
            }
            app.set_menu(menu)?;

            // Packaged app: library/ and web/dist ship as bundle resources.
            if let Ok(res) = app.path().resource_dir()
                && res.join("library").is_dir() {
                    crew::paths::set_app_root(res);
                }
            let handle = app.handle().clone();
            let hooks = Arc::new(DesktopHooks {
                pick_folder: Box::new(move || {
                    handle.dialog().file().set_title("Add project").blocking_pick_folder().and_then(|p| p.into_path().ok()).map(|p| p.display().to_string())
                }),
                open_url: Box::new(|url| {
                    let _ = std::process::Command::new("open").arg(url).spawn();
                }),
            });

            tauri::async_runtime::block_on(async {
                match crew::server::start(port, Some(hooks)).await {
                    Ok(_) => Ok(()),
                    // `shipyard start` may already be serving the same data: just use it.
                    Err(e) if e.downcast_ref::<std::io::Error>().is_some_and(|io| io.kind() == std::io::ErrorKind::AddrInUse) && crew::server::is_running(port).await => Ok(()),
                    Err(e) => Err(e),
                }
            })?;

            let url = format!("http://127.0.0.1:{port}").parse()?;
            let mut window = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
                .title("Shipyard")
                .inner_size(1440.0, 920.0)
                .min_inner_size(900.0, 600.0)
                .center()
                .title_bar_style(TitleBarStyle::Overlay)
                .hidden_title(true)
                .traffic_light_position(LogicalPosition::new(18.0, 16.0))
                .transparent(true)
                .effects(EffectsBuilder::new().effect(Effect::UnderWindowBackground).state(EffectState::Active).build())
                .initialization_script(INIT_SCRIPT);
            if !cfg!(debug_assertions) {
                window = window.initialization_script(NO_BROWSER_SCRIPT);
            }
            window.build()?;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to start Shipyard");

    app.run(|_, event| {
        // Quitting stops the agents; their runs become "interrupted" and can be resumed.
        if let RunEvent::Exit = event {
            crew::claude::kill_all_agents();
        }
    });
}
