//! Read-only status of the Claude CLI and GitHub, plus a minimal Claude sign-in test.
//! Binaries and environment lookup are injected through `Probe` so tests can use fake scripts.
//! No secret value is ever returned: only booleans, a version, an account name and scrubbed messages.

use std::process::Stdio;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;

use crate::claude::{API_CREDENTIAL_VARS, claude_bin, claude_command};

const STATUS_TIMEOUT: Duration = Duration::from_secs(5);
const SECRET_VARS: [&str; 3] = ["ANTHROPIC_API_KEY", "GH_TOKEN", "GITHUB_TOKEN"];

/// Env lookup injected so tests need not touch the process environment.
pub type EnvLookup = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// Where to find the CLIs and how to read the environment.
pub struct Probe {
    pub claude_bin: String,
    pub gh_bin: String,
    pub env: EnvLookup,
}

impl Probe {
    /// The real binaries and the process environment.
    pub fn from_env() -> Self {
        Probe {
            claude_bin: claude_bin(),
            gh_bin: "gh".to_string(),
            env: Box::new(|k| std::env::var(k).ok()),
        }
    }

    fn env_set(&self, key: &str) -> bool {
        (self.env)(key).is_some_and(|v| !v.trim().is_empty())
    }

    /// Replace any secret env value found in `text`.
    fn scrub(&self, text: &str) -> String {
        let mut out = text.to_string();
        for var in SECRET_VARS {
            if let Some(v) = (self.env)(var).filter(|v| !v.trim().is_empty()) {
                out = out.replace(v.trim(), "[redacted]");
            }
        }
        out
    }
}

/// How Claude is signed in. Only the CLI login is supported.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AuthMethod {
    CliLogin,
    None,
}

/// Where GitHub access comes from.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum GhSource {
    Gh,
    Token,
    None,
}

/// Claude CLI install and sign-in state.
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeStatus {
    pub installed: bool,
    pub version: Option<String>,
    pub authenticated: bool,
    pub auth_method: AuthMethod,
    /// A non-fatal notice, e.g. an API key in the environment that is being ignored.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// GitHub access state.
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GithubStatus {
    pub gh_installed: bool,
    pub authenticated: bool,
    pub source: GhSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
}

/// Both statuses, as the API returns them.
#[derive(Serialize, Debug)]
pub struct Connections {
    pub claude: ClaudeStatus,
    pub github: GithubStatus,
}

/// Result of the sign-in test.
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeTest {
    pub ok: bool,
    pub message: String,
    pub auth_method: AuthMethod,
    pub duration_ms: u64,
}

struct Output {
    success: bool,
    stdout: String,
    stderr: String,
}

enum RunError {
    Spawn,
    Timeout,
}

/// Run a child with stdin closed, killed on drop and bounded by `timeout`.
async fn run(bin: &str, args: &[&str], timeout: Duration) -> Result<Output, RunError> {
    // Shipyard only uses the subscription login: claude_command never hands API credentials to the child.
    // `gh` goes through it too, which is harmless.
    let mut cmd = claude_command(bin, &[]);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = cmd.spawn().map_err(|_| RunError::Spawn)?;
    match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(Ok(o)) => Ok(Output {
            success: o.status.success(),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        }),
        Ok(Err(_)) => Err(RunError::Spawn),
        Err(_) => Err(RunError::Timeout),
    }
}

fn clip(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

async fn claude_status(p: &Probe) -> ClaudeStatus {
    let version = match run(&p.claude_bin, &["--version"], STATUS_TIMEOUT).await {
        Ok(o) if o.success => Some(clip(o.stdout.lines().next().unwrap_or("").trim(), 64)),
        _ => None,
    };
    let set: Vec<&str> = API_CREDENTIAL_VARS
        .into_iter()
        .filter(|v| p.env_set(v))
        .collect();
    let warning = (!set.is_empty()).then(|| {
        let verb = if set.len() == 1 { "is" } else { "are" };
        format!("{} {verb} set in your environment. Shipyard ignores {} and uses your Claude subscription login.", set.join(", "), if set.len() == 1 { "it" } else { "them" })
    });
    if version.is_none() {
        return ClaudeStatus {
            installed: false,
            version: None,
            authenticated: false,
            auth_method: AuthMethod::None,
            warning,
        };
    }
    let authenticated = match run(&p.claude_bin, &["auth", "status"], STATUS_TIMEOUT).await {
        Ok(o) => match serde_json::from_str::<Value>(o.stdout.trim())
            .ok()
            .and_then(|v| v.get("loggedIn")?.as_bool())
        {
            Some(b) => b,
            None => o.success,
        },
        Err(_) => false,
    };
    let auth_method = if authenticated {
        AuthMethod::CliLogin
    } else {
        AuthMethod::None
    };
    ClaudeStatus {
        installed: true,
        version,
        authenticated,
        auth_method,
        warning,
    }
}

/// The account name from `gh auth status` output ("... account NAME (keyring)" or "... as NAME").
fn parse_account(text: &str) -> Option<String> {
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let at = words
            .iter()
            .position(|w| *w == "account")
            .or_else(|| words.iter().position(|w| *w == "as"));
        if let Some(w) = at.and_then(|i| words.get(i + 1)) {
            let name = w.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '_');
            if !name.is_empty() {
                return Some(clip(name, 64));
            }
        }
    }
    None
}

async fn github_status(p: &Probe) -> GithubStatus {
    let gh_installed =
        matches!(run(&p.gh_bin, &["--version"], STATUS_TIMEOUT).await, Ok(o) if o.success);
    if p.env_set("GH_TOKEN") || p.env_set("GITHUB_TOKEN") {
        return GithubStatus {
            gh_installed,
            authenticated: true,
            source: GhSource::Token,
            account: None,
        };
    }
    if gh_installed
        && let Ok(o) = run(&p.gh_bin, &["auth", "status"], STATUS_TIMEOUT).await
        && o.success
    {
        let account = parse_account(&format!("{}\n{}", o.stdout, o.stderr)).map(|a| p.scrub(&a));
        return GithubStatus {
            gh_installed,
            authenticated: true,
            source: GhSource::Gh,
            account,
        };
    }
    GithubStatus {
        gh_installed,
        authenticated: false,
        source: GhSource::None,
        account: None,
    }
}

/// Detect both connections. Makes no model call.
pub async fn status(p: &Probe) -> Connections {
    let (claude, github) = tokio::join!(claude_status(p), github_status(p));
    Connections { claude, github }
}

/// A minimal haiku call to prove the Claude CLI can answer. Never panics; failures are `ok: false`.
pub async fn test_claude(p: &Probe, timeout: Duration) -> ClaudeTest {
    let started = Instant::now();
    let st = claude_status(p).await;
    let done = |ok: bool, message: String| ClaudeTest {
        ok,
        message: clip(&p.scrub(&message), 300),
        auth_method: st.auth_method,
        duration_ms: started.elapsed().as_millis() as u64,
    };
    if !st.installed {
        return done(
            false,
            "Claude CLI not found. Install it or set ORCH_CLAUDE_BIN.".to_string(),
        );
    }
    if !st.authenticated {
        return done(
            false,
            "Not signed in to Claude. Run `claude auth login` in a terminal.".to_string(),
        );
    }
    let args = [
        "-p",
        "Reply with OK.",
        "--model",
        "haiku",
        "--output-format",
        "json",
        "--max-turns",
        "1",
    ];
    match run(&p.claude_bin, &args, timeout).await {
        Err(RunError::Spawn) => done(false, "Could not start the Claude CLI.".to_string()),
        Err(RunError::Timeout) => done(false, format!("Timed out after {} s.", timeout.as_secs())),
        Ok(o) => {
            let json: Option<Value> = serde_json::from_str(o.stdout.trim()).ok();
            let is_error = json
                .as_ref()
                .and_then(|v| v.get("is_error"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if o.success && !is_error {
                let ms = started.elapsed().as_millis();
                return done(true, format!("Claude responded in {ms} ms."));
            }
            let detail = json
                .as_ref()
                .and_then(|v| v.get("result")?.as_str().map(str::to_string))
                .filter(|s| !s.trim().is_empty())
                .or_else(|| Some(o.stderr.trim().to_string()).filter(|s| !s.is_empty()))
                .unwrap_or_else(|| {
                    "Claude did not respond. Sign in with `claude auth login`.".to_string()
                });
            done(false, detail)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    const SECRET: &str = "sk-test-SECRET123";

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("shipyard-conn-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn script(d: &Path, name: &str, body: &str) -> String {
        let path = d.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path.to_string_lossy().into_owned()
    }

    fn probe(claude: &str, gh: &str, env: &[(&str, &str)]) -> Probe {
        let map: HashMap<String, String> = env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Probe {
            claude_bin: claude.into(),
            gh_bin: gh.into(),
            env: Box::new(move |k| map.get(k).cloned()),
        }
    }

    fn fake_claude(d: &Path, logged_in: bool) -> String {
        script(
            d,
            "claude",
            &format!(
                r#"case "$1" in
--version) echo "2.1.0 (Claude Code)";;
auth) echo '{{"loggedIn":{logged_in}}}'; [ {logged_in} = true ] || exit 1;;
-p) echo '{{"is_error":false,"result":"OK"}}';;
esac"#
            ),
        )
    }

    fn assert_no_secret(v: &impl Serialize) {
        let s = serde_json::to_string(v).unwrap();
        assert!(!s.contains(SECRET) && !s.contains(&SECRET[..8]), "{s}");
    }

    #[tokio::test]
    async fn claude_installed_and_signed_in() {
        let d = dir("signed-in");
        let p = probe(&fake_claude(&d, true), "/nonexistent/gh", &[]);
        let s = status(&p).await;
        assert!(s.claude.installed && s.claude.authenticated);
        assert_eq!(s.claude.auth_method, AuthMethod::CliLogin);
        assert_eq!(s.claude.version.as_deref(), Some("2.1.0 (Claude Code)"));
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v["claude"]["authMethod"], "cli_login");
        assert_eq!(v["github"]["ghInstalled"], false);
        assert_eq!(v["github"]["source"], "none");
        assert!(v["github"].get("account").is_none());
        let _ = fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn claude_missing_binary() {
        let p = probe("/nonexistent/claude", "/nonexistent/gh", &[]);
        let s = status(&p).await;
        assert!(!s.claude.installed && !s.claude.authenticated);
        assert_eq!(s.claude.auth_method, AuthMethod::None);
        let t = test_claude(&p, Duration::from_secs(2)).await;
        assert!(!t.ok);
        assert!(t.message.contains("Claude CLI not found"), "{}", t.message);
    }

    #[tokio::test]
    async fn claude_not_signed_in() {
        let d = dir("signed-out");
        let p = probe(&fake_claude(&d, false), "/nonexistent/gh", &[]);
        let s = status(&p).await;
        assert!(s.claude.installed && !s.claude.authenticated);
        assert_eq!(s.claude.auth_method, AuthMethod::None);
        let _ = fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn api_key_is_ignored_warned_and_never_returned() {
        let d = dir("apikey");
        let p = probe(
            &fake_claude(&d, false),
            "/nonexistent/gh",
            &[("ANTHROPIC_API_KEY", SECRET)],
        );
        let s = status(&p).await;
        assert!(!s.claude.authenticated);
        assert_eq!(s.claude.auth_method, AuthMethod::None);
        let w = s.claude.warning.clone().unwrap();
        assert!(
            w.contains("ignores")
                && w.contains("subscription")
                && w.contains("ANTHROPIC_API_KEY")
                && !w.contains(SECRET),
            "{w}"
        );
        assert_no_secret(&s);
        let t = test_claude(&p, Duration::from_secs(10)).await;
        assert_eq!(t.auth_method, AuthMethod::None);
        assert!(
            !t.ok && t.message.contains("claude auth login"),
            "{}",
            t.message
        );
        assert_no_secret(&t);

        let p = probe(
            &fake_claude(&d, true),
            "/nonexistent/gh",
            &[("ANTHROPIC_API_KEY", SECRET)],
        );
        let s = status(&p).await;
        assert_eq!(s.claude.auth_method, AuthMethod::CliLogin);
        assert!(s.claude.authenticated);
        let w = s.claude.warning.clone().unwrap();
        assert!(w.contains("ignores"), "{w}");
        assert_no_secret(&s);
        let t = test_claude(&p, Duration::from_secs(10)).await;
        assert!(
            t.ok && t.auth_method == AuthMethod::CliLogin,
            "{}",
            t.message
        );
        assert_no_secret(&t);
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v["claude"]["authMethod"], "cli_login");
        let p = probe(
            &fake_claude(&d, true),
            "/nonexistent/gh",
            &[
                ("CLAUDE_CODE_USE_BEDROCK", "1"),
                ("ANTHROPIC_AUTH_TOKEN", "t"),
            ],
        );
        let w = status(&p).await.claude.warning.unwrap();
        assert!(
            w.contains("ANTHROPIC_AUTH_TOKEN, CLAUDE_CODE_USE_BEDROCK")
                || w.contains("CLAUDE_CODE_USE_BEDROCK"),
            "{w}"
        );
        let p = probe(
            &fake_claude(&d, true),
            "/nonexistent/gh",
            &[("ANTHROPIC_API_KEY", "  ")],
        );
        let v = serde_json::to_value(status(&p).await).unwrap();
        assert!(v["claude"].get("warning").is_none());
        let _ = fs::remove_dir_all(&d);
    }

    #[allow(clippy::await_holding_lock)] // serialises env-var mutation across tests
    #[tokio::test]
    async fn api_credentials_are_not_passed_to_the_subprocess() {
        // Env mutation is process-wide; this is the only test that sets these vars.
        let d = dir("envdump");
        let dump = d.join("env.txt");
        let bin = script(
            &d,
            "claude",
            &format!(
                r#"env >> {}
case "$1" in
--version) echo "2.1.0";;
auth) echo '{{"loggedIn":true}}';;
-p) echo '{{"is_error":false,"result":"OK"}}';;
esac"#,
                dump.display()
            ),
        );
        let _guard = crate::claude::ENV_TEST_LOCK.lock();
        let vars = API_CREDENTIAL_VARS;
        for v in vars {
            unsafe { std::env::set_var(v, SECRET) };
        }
        let p = probe(&bin, "/nonexistent/gh", &[("ANTHROPIC_API_KEY", SECRET)]);
        let s = status(&p).await;
        let t = test_claude(&p, Duration::from_secs(10)).await;
        for v in vars {
            unsafe { std::env::remove_var(v) };
        }
        assert!(t.ok, "{}", t.message);
        assert_no_secret(&s);
        assert_no_secret(&t);
        let env = fs::read_to_string(&dump).unwrap();
        assert!(
            env.matches("PATH=").count() >= 4,
            "PATH should pass through: {env}"
        );
        for v in vars {
            assert!(!env.contains(&format!("{v}=")), "{v} leaked: {env}");
        }
        assert!(!env.contains(SECRET));
        let _ = fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn signed_out_failure_points_to_auth_login() {
        let d = dir("signed-out-msg");
        let bin = script(
            &d,
            "claude",
            r#"case "$1" in --version) echo 1;; auth) echo '{"loggedIn":false}'; exit 1;; -p) exit 1;; esac"#,
        );
        let t = test_claude(
            &probe(&bin, "/nonexistent/gh", &[("ANTHROPIC_API_KEY", SECRET)]),
            Duration::from_secs(10),
        )
        .await;
        assert!(!t.ok);
        assert!(
            t.message.contains("claude auth login") && !t.message.contains("ANTHROPIC_API_KEY"),
            "{}",
            t.message
        );
        assert_no_secret(&t);
        let _ = fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn test_success() {
        let d = dir("test-ok");
        let p = probe(&fake_claude(&d, true), "/nonexistent/gh", &[]);
        let t = test_claude(&p, Duration::from_secs(10)).await;
        assert!(t.ok);
        assert!(
            t.message.starts_with("Claude responded in "),
            "{}",
            t.message
        );
        assert_eq!(t.auth_method, AuthMethod::CliLogin);
        let _ = fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn test_failure_message_is_readable_and_scrubbed() {
        let d = dir("test-fail");
        let bin = script(
            &d,
            "claude",
            &format!(
                r#"case "$1" in
--version) echo "2.1.0";;
auth) echo '{{"loggedIn":true}}';;
-p) echo '{{"is_error":true,"result":"Invalid API key {SECRET}"}}'; exit 1;;
esac"#
            ),
        );
        let p = probe(&bin, "/nonexistent/gh", &[("ANTHROPIC_API_KEY", SECRET)]);
        let t = test_claude(&p, Duration::from_secs(10)).await;
        assert!(!t.ok);
        assert!(t.message.contains("Invalid API key"), "{}", t.message);
        assert_no_secret(&t);

        let bin = script(
            &d,
            "claude2",
            r#"case "$1" in --version) echo 1;; auth) echo '{"loggedIn":true}';; -p) echo '{"is_error":true,"result":"boom"}';; esac"#,
        );
        let t = test_claude(
            &probe(&bin, "/nonexistent/gh", &[]),
            Duration::from_secs(10),
        )
        .await;
        assert!(!t.ok && t.message == "boom", "{}", t.message);
        let _ = fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn test_times_out() {
        let d = dir("timeout");
        let bin = script(
            &d,
            "claude",
            r#"case "$1" in --version) echo 1;; auth) echo '{"loggedIn":true}';; -p) sleep 30;; esac"#,
        );
        let t = test_claude(
            &probe(&bin, "/nonexistent/gh", &[]),
            Duration::from_millis(300),
        )
        .await;
        assert!(!t.ok);
        assert!(t.message.starts_with("Timed out after"), "{}", t.message);
        assert!(t.duration_ms < 10_000);
        let _ = fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn github_via_gh_parses_only_the_account() {
        let d = dir("gh");
        let gh = script(
            &d,
            "gh",
            &format!(
                r#"case "$1" in
--version) echo "gh version 2.0";;
auth) echo "github.com" >&2; echo "  ✓ Logged in to github.com account octocat (keyring)" >&2; echo "  - Token: gho_{SECRET}" >&2;;
esac"#
            ),
        );
        let s = status(&probe("/nonexistent/claude", &gh, &[])).await;
        assert!(s.github.gh_installed && s.github.authenticated);
        assert_eq!(s.github.source, GhSource::Gh);
        assert_eq!(s.github.account.as_deref(), Some("octocat"));
        assert_no_secret(&s);
        let _ = fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn github_via_token_and_none() {
        let d = dir("gh-token");
        let gh = script(
            &d,
            "gh",
            r#"case "$1" in --version) echo v;; auth) exit 1;; esac"#,
        );
        let s = status(&probe("/nonexistent/claude", &gh, &[("GH_TOKEN", SECRET)])).await;
        assert!(s.github.authenticated && s.github.gh_installed);
        assert_eq!(s.github.source, GhSource::Token);
        assert_no_secret(&s);
        let s = status(&probe(
            "/nonexistent/claude",
            "/nonexistent/gh",
            &[("GITHUB_TOKEN", SECRET)],
        ))
        .await;
        assert!(s.github.authenticated && !s.github.gh_installed);
        assert_eq!(s.github.source, GhSource::Token);
        let s = status(&probe("/nonexistent/claude", &gh, &[("GH_TOKEN", "  ")])).await;
        assert!(!s.github.authenticated && s.github.gh_installed);
        assert_eq!(s.github.source, GhSource::None);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn account_parsing() {
        assert_eq!(
            parse_account("Logged in to github.com as octo-cat (oauth_token)").as_deref(),
            Some("octo-cat")
        );
        assert_eq!(
            parse_account("Logged in to github.com account me. (keyring)").as_deref(),
            Some("me")
        );
        assert_eq!(parse_account("nothing here"), None);
    }
}
