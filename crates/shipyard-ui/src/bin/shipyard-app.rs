//! Shipyard desktop app: starts the engine and API in-process on a free port, then opens the window.

use anyhow::{Context, Result};

fn main() -> Result<()> {
    adopt_login_shell_path();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("could not start the async runtime")?;
    // The runtime must outlive the window: it drives the server.
    let (_engine, port) = rt
        .block_on(crew::server::start_on_free_port(Some(
            shipyard_ui::app::desktop_hooks(),
        )))
        .context("could not start the Shipyard server")?;
    shipyard_ui::app::run(port);
    Ok(())
}

/// Apps opened from the Dock or Finder get a minimal PATH (`/usr/bin:/bin:…`), so agents couldn't find `claude`, `git`,
/// `node` or `cargo`. Take the user's PATH from their login shell, else add the usual install folders.
fn adopt_login_shell_path() {
    let current = std::env::var("PATH").unwrap_or_default();
    let shell = std::env::var("SHELL").unwrap_or_else(|_| {
        if cfg!(target_os = "macos") {
            "/bin/zsh"
        } else {
            "/bin/bash"
        }
        .into()
    });
    let from_shell = std::process::Command::new(shell)
        .args(["-ilc", "printf '__PATH__%s' \"$PATH\""])
        .stdin(std::process::Stdio::null())
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .rsplit("__PATH__")
                .next()
                .map(|p| p.trim().to_string())
        })
        .filter(|p| !p.is_empty());
    let path = from_shell.unwrap_or_else(|| {
        let home = std::env::var("HOME").unwrap_or_default();
        let mut dirs: Vec<String> = [
            "/opt/homebrew/bin".to_string(),
            "/usr/local/bin".to_string(),
            format!("{home}/.local/bin"),
            format!("{home}/.cargo/bin"),
            format!("{home}/bin"),
        ]
        .into_iter()
        .filter(|d| !current.split(':').any(|c| c == d))
        .collect();
        dirs.push(current.clone());
        dirs.join(":")
    });
    // SAFETY: first thing in main, before any other thread exists.
    unsafe { std::env::set_var("PATH", path) };
}
