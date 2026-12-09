//! Async subprocess helpers. `claude` itself is spawned only via `claude::claude_command`.

use std::path::Path;
use std::process::{Output, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use tokio::process::Command;

/// Run to completion capturing stdout/stderr; the child is killed if `timeout` elapses.
pub async fn run_capture(mut cmd: Command, timeout: Duration) -> Result<Output> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = cmd.spawn().context("spawning process")?;
    match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(out) => out.context("waiting for process"),
        Err(_) => Err(anyhow!("process timed out after {}s", timeout.as_secs())),
    }
}

/// `git <args>` in `dir`; returns trimmed stdout, or an error carrying stderr.
pub async fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir).args(args);
    let out = run_capture(cmd, Duration::from_secs(120)).await?;
    if !out.status.success() {
        return Err(anyhow!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn captures_output() {
        let mut c = Command::new("sh");
        c.args(["-c", "echo hi; echo err >&2; exit 3"]);
        let out = run_capture(c, Duration::from_secs(5)).await.unwrap();
        assert_eq!(out.status.code(), Some(3));
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "hi");
        assert_eq!(String::from_utf8_lossy(&out.stderr).trim(), "err");
    }

    #[tokio::test]
    async fn times_out() {
        let mut c = Command::new("sleep");
        c.arg("5");
        let e = run_capture(c, Duration::from_millis(50)).await.unwrap_err();
        assert!(e.to_string().contains("timed out"));
    }

    #[tokio::test]
    async fn git_reports_failure_and_success() {
        let d = std::env::temp_dir();
        assert!(
            git(&d, &["--version"])
                .await
                .unwrap()
                .starts_with("git version")
        );
        assert!(git(&d, &["definitely-not-a-command"]).await.is_err());
    }
}
