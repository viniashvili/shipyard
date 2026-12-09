//! One headless Claude Code invocation: an agent with a role prompt working in a directory.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, LazyLock};

use parking_lot::Mutex;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use crate::models::effective_effort;
use crate::paths::clip;

/// Callback for each piece of agent output (text or tool use).
pub type ActivityFn = Arc<dyn Fn(ActivityKind, String) + Send + Sync>;

/// What an activity line shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivityKind {
    /// Assistant prose.
    Text,
    /// A tool call, described by `describe_tool`.
    Tool,
}

/// A subagent started by an orchestrator session through its Agent tool. `id` is that tool call's id.
#[derive(Clone, Debug, PartialEq)]
pub enum SubagentEvent {
    /// The subagent began.
    Started {
        id: String,
        agent: String,
        label: String,
    },
    /// The subagent produced text or used a tool.
    Activity {
        id: String,
        kind: ActivityKind,
        text: String,
    },
    /// The subagent ended; `summary` is its closing note.
    Finished {
        id: String,
        ok: bool,
        summary: String,
    },
}

/// Callback for subagent lifecycle events.
pub type SubagentFn = Arc<dyn Fn(SubagentEvent) + Send + Sync>;

/// Keep the conversation so it can be continued: start it under this id, or resume it.
#[derive(Clone, Debug)]
pub enum Session {
    /// Start a conversation under this id.
    New(String),
    /// Continue the conversation with this id.
    Resume(String),
}

/// Everything one headless agent run needs.
pub struct AgentCall {
    /// Working directory (the agent's worktree).
    pub cwd: PathBuf,
    /// Role prompt, passed through a file.
    pub system_prompt: String,
    /// The task, sent on stdin.
    pub prompt: String,
    /// Model alias or id.
    pub model: String,
    /// Requested effort; dropped when the model doesn't support it.
    pub effort: Option<String>,
    /// Allowed tools.
    pub tools: Vec<String>,
    /// Extra directories the agent may read.
    pub add_dirs: Vec<PathBuf>,
    /// Schema for structured output.
    pub json_schema: Option<Value>,
    /// `--setting-sources` value.
    pub setting_sources: String,
    /// `--permission-mode` value.
    pub permission_mode: String,
    /// Stream-json transcript is appended here.
    pub log_file: PathBuf,
    /// Kills the child when cancelled.
    pub cancel: CancellationToken,
    /// Called for each text or tool event.
    pub on_activity: ActivityFn,
    /// Called with the child's pid right after spawn.
    pub on_spawn: Arc<dyn Fn(u32) + Send + Sync>,
    /// Extra environment for the agent (e.g. a shared build cache).
    pub env: Vec<(String, String)>,
    /// None: a one-off conversation that isn't saved.
    pub session: Option<Session>,
    /// A JSON file of subagents this session can call (`--agents`).
    pub agents_file: Option<PathBuf>,
    /// Extra settings for this session (`--settings`), e.g. hooks.
    pub settings_file: Option<PathBuf>,
    /// Called for subagent events of an orchestrator session.
    pub on_subagent: Option<SubagentFn>,
}

/// Outcome of a run.
#[derive(Clone, Debug, Default)]
pub struct AgentResult {
    /// The run finished successfully.
    pub ok: bool,
    /// The agent's closing text.
    pub text: String,
    /// Structured output when a schema was given.
    pub structured: Option<Value>,
    /// Why the run failed.
    pub error: Option<String>,
    /// Stopped through `AgentCall::cancel`.
    pub cancelled: bool,
    /// Session id reported by the CLI.
    pub session_id: Option<String>,
}

/// Env vars that would switch the Claude CLI from the subscription login to API billing.
pub const API_CREDENTIAL_VARS: [&str; 6] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "ANTHROPIC_BASE_URL",
];

/// Remove API credentials from a `claude` child's environment so it uses the subscription login.
/// Call after any `.env`/`.envs` so nothing can add them back.
pub fn strip_api_credentials(cmd: &mut Command) {
    for var in API_CREDENTIAL_VARS {
        cmd.env_remove(var);
    }
}

/// The only way to build a `claude` child: applies `extra_env`, then strips API credentials last,
/// so neither the parent environment nor `extra_env` can switch the CLI to API billing.
pub fn claude_command(bin: &str, extra_env: &[(String, String)]) -> Command {
    let mut cmd = Command::new(bin);
    cmd.envs(extra_env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    strip_api_credentials(&mut cmd);
    cmd
}

/// The `claude` executable (`ORCH_CLAUDE_BIN` or `claude` on PATH).
pub fn claude_bin() -> String {
    std::env::var("ORCH_CLAUDE_BIN").unwrap_or_else(|_| "claude".into())
}

/// Live agent processes, so they can be stopped when the server shuts down.
static CHILDREN: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

/// Remember a live agent pid for shutdown.
pub fn track_child(pid: u32) {
    CHILDREN.lock().insert(pid);
}

/// Forget an agent pid once it has exited.
pub fn untrack_child(pid: u32) {
    CHILDREN.lock().remove(&pid);
}

/// SIGTERM every tracked agent and the running checks.
pub fn kill_all_agents() {
    for pid in CHILDREN.lock().iter() {
        sigterm(*pid);
    }
    crate::checks::kill_all();
}

/// Kill an agent left over from a crashed server, but only if the pid is still a claude agent.
pub fn reap_orphan(pid: u32) {
    let Ok(out) = std::process::Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "command="])
        .output()
    else {
        return;
    };
    let cmd = String::from_utf8_lossy(&out.stdout);
    if cmd.contains(&claude_bin()) && cmd.contains(" -p ") {
        sigterm(pid);
    }
}

fn sigterm(pid: u32) {
    let Ok(pid) = i32::try_from(pid) else { return };
    // SAFETY: kill(2) has no memory-safety preconditions; a stale pid just fails with ESRCH.
    unsafe { libc::kill(pid, libc::SIGTERM) };
}

/// "Edit: src/app.ts" — file paths shown relative to the agent's worktree.
pub fn describe_tool(name: &str, input: &Value, cwd: &Path) -> String {
    let cwd_s = cwd.to_string_lossy();
    for key in ["file_path", "path", "notebook_path"] {
        if let Some(file) = input.get(key).and_then(Value::as_str) {
            let shown = match file.strip_prefix(&format!("{cwd_s}/")) {
                Some(rel) => rel.to_string(),
                None => Path::new(file)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| file.to_string()),
            };
            return format!("{name}: {shown}");
        }
    }
    let pick = ["command", "pattern", "url", "query", "description"]
        .iter()
        .find_map(|k| input.get(*k))
        .map(|v| match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        });
    match pick {
        Some(text) => {
            let text = text
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .replace(&format!("{cwd_s}/"), "");
            format!("{name}: {}", clip(&text, 200))
        }
        None => name.to_string(),
    }
}

/// Command-line arguments for one agent run (the prompt goes to stdin).
pub fn agent_args(call: &AgentCall, system_prompt_file: &Path) -> Vec<String> {
    let tools = call.tools.join(",");
    let mut args: Vec<String> = vec![
        "-p".into(),
        "--output-format".into(),
        "stream-json".into(),
        "--verbose".into(),
        "--model".into(),
        call.model.clone(),
        // Via a file, not argv: agents' instructions mention commands (e.g. "shipyard-cli serve"), and a
        // `pkill -f <pattern>` run by one agent must never match another agent's process.
        "--append-system-prompt-file".into(),
        system_prompt_file.display().to_string(),
        "--permission-mode".into(),
        call.permission_mode.clone(),
        "--setting-sources".into(),
        call.setting_sources.clone(),
        "--tools".into(),
        tools.clone(),
        "--allowedTools".into(),
        tools,
    ];
    match &call.session {
        None => args.push("--no-session-persistence".into()),
        Some(Session::New(id)) => args.extend(["--session-id".into(), id.clone()]),
        Some(Session::Resume(id)) => args.extend(["--resume".into(), id.clone()]),
    }
    if let Some(f) = &call.agents_file {
        args.extend(["--agents".into(), f.display().to_string()]);
    }
    if let Some(f) = &call.settings_file {
        args.extend(["--settings".into(), f.display().to_string()]);
    }
    for d in &call.add_dirs {
        args.push("--add-dir".into());
        args.push(d.display().to_string());
    }
    if let Some(schema) = &call.json_schema {
        args.push("--json-schema".into());
        args.push(schema.to_string());
    }
    if let Some(effort) = effective_effort(&call.model, call.effort.as_deref()) {
        args.push("--effort".into());
        args.push(effort);
    }
    args
}

/// Run one agent to completion, streaming activity and returning its result.
pub async fn run_agent(call: AgentCall) -> AgentResult {
    let system_prompt_file = call.log_file.with_extension("system.md");
    if let Some(parent) = system_prompt_file.parent() {
        let _ = tokio::fs::create_dir_all(parent).await;
    }
    if let Err(e) = tokio::fs::write(&system_prompt_file, &call.system_prompt).await {
        return AgentResult {
            error: Some(format!("could not write the agent's instructions: {e}")),
            ..Default::default()
        };
    }
    let args = agent_args(&call, &system_prompt_file);

    if let Some(parent) = call.log_file.parent() {
        let _ = tokio::fs::create_dir_all(parent).await;
    }
    let mut log = tokio::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&call.log_file)
        .await
        .ok();

    let mut cmd = claude_command(&claude_bin(), &call.env);
    cmd.args(&args)
        .current_dir(&call.cwd)
        .env("CLAUDE_CODE_ENTRYPOINT", "shipyard")
        // Agents and the chat lead must not write the user's personal Claude Code memory.
        .env("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = cmd.spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            return AgentResult {
                error: Some(format!("could not start {}: {e}", claude_bin())),
                ..Default::default()
            };
        }
    };
    let pid = child.id().unwrap_or(0);
    CHILDREN.lock().insert(pid);
    (call.on_spawn)(pid);

    if let Some(mut stdin) = child.stdin.take() {
        let prompt = call.prompt.clone();
        tokio::spawn(async move {
            let _ = stdin.write_all(prompt.as_bytes()).await;
        });
    }
    let stderr_task = child.stderr.take().map(|mut err| {
        tokio::spawn(async move {
            let mut buf = String::new();
            let _ = err.read_to_string(&mut buf).await;
            buf
        })
    });

    let Some(stdout) = child.stdout.take() else {
        let _ = child.start_kill();
        CHILDREN.lock().remove(&pid);
        return AgentResult {
            error: Some("could not read the agent's output".into()),
            ..Default::default()
        };
    };
    let mut lines = BufReader::new(stdout).lines();
    let mut result: Option<AgentResult> = None;
    let mut last_text = String::new();
    let mut cancelled = false;
    let mut session_id: Option<String> = None;

    loop {
        tokio::select! {
            _ = call.cancel.cancelled(), if !cancelled => {
                cancelled = true;
                let _ = child.start_kill();
            }
            line = lines.next_line() => {
                let Ok(Some(line)) = line else { break };
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                if let Some(f) = log.as_mut() {
                    let _ = f.write_all(format!("{line}\n").as_bytes()).await;
                }
                let Ok(ev) = serde_json::from_str::<Value>(line) else { continue };
                if session_id.is_none() {
                    session_id = ev.get("session_id").and_then(Value::as_str).map(String::from);
                }
                if let Some(f) = &call.on_subagent {
                    for e in subagent_events(&ev, &call.cwd) {
                        f(e);
                    }
                }
                match ev.get("type").and_then(Value::as_str) {
                    Some("assistant") if ev.get("parent_tool_use_id").is_none_or(Value::is_null) => {
                        let blocks = ev.pointer("/message/content").and_then(Value::as_array).cloned().unwrap_or_default();
                        for block in blocks {
                            match block.get("type").and_then(Value::as_str) {
                                Some("text") => {
                                    let text = block.get("text").and_then(Value::as_str).unwrap_or_default();
                                    if !text.trim().is_empty() {
                                        last_text = text.to_string();
                                        (call.on_activity)(ActivityKind::Text, clip(text.trim(), 4000));
                                    }
                                }
                                Some("tool_use") => {
                                    let name = block.get("name").and_then(Value::as_str).unwrap_or_default();
                                    if name != "StructuredOutput" {
                                        let input = block.get("input").cloned().unwrap_or(Value::Null);
                                        (call.on_activity)(ActivityKind::Tool, describe_tool(name, &input, &call.cwd));
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    Some("result") => {
                        let ok = ev.get("subtype").and_then(Value::as_str) == Some("success") && ev.get("is_error").and_then(Value::as_bool) != Some(true);
                        let structured = ev.get("structured_output").filter(|v| !v.is_null()).cloned();
                        let result_text = ev.get("result").and_then(Value::as_str).unwrap_or_default().to_string();
                        // With structured output the result is the JSON itself; keep the agent's own closing words.
                        let text = if structured.is_none() && !result_text.is_empty() { result_text.clone() } else { last_text.clone() };
                        let subtype = ev.get("subtype").and_then(Value::as_str).unwrap_or("error");
                        result = Some(AgentResult {
                            ok,
                            text,
                            structured,
                            error: (!ok).then(|| if result_text.is_empty() { subtype.to_string() } else { format!("{subtype}: {}", clip(&result_text, 500)) }),
                            cancelled: false,
                            session_id: None,
                        });
                    }
                    _ => {}
                }
            }
        }
    }

    let status = child.wait().await;
    CHILDREN.lock().remove(&pid);
    let stderr = match stderr_task {
        Some(t) => t.await.unwrap_or_default(),
        None => String::new(),
    };

    if cancelled || call.cancel.is_cancelled() {
        return AgentResult {
            text: last_text,
            error: Some("cancelled".into()),
            cancelled: true,
            session_id,
            ..Default::default()
        };
    }
    let mut out = match result {
        Some(mut r) => {
            if r.ok && call.json_schema.is_some() && r.structured.is_none() {
                r.ok = false;
                r.error =
                    Some("agent finished without returning the required structured output".into());
            }
            r
        }
        None => AgentResult {
            text: last_text,
            error: Some(format!(
                "claude exited with code {}: {}",
                status
                    .ok()
                    .and_then(|s| s.code())
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "?".into()),
                clip(stderr.trim(), 1000)
            )),
            ..Default::default()
        },
    };
    out.session_id = session_id;
    out
}

/// Subagent lifecycle and tool use in one stream-json event of an orchestrator session.
pub fn subagent_events(ev: &Value, cwd: &Path) -> Vec<SubagentEvent> {
    let s = |v: Option<&Value>| v.and_then(Value::as_str).unwrap_or_default().to_string();
    match (s(ev.get("type")).as_str(), s(ev.get("subtype")).as_str()) {
        // Only subagents: background shell commands are tasks too (task_type "local_bash").
        ("system", "task_started")
            if ev.get("tool_use_id").is_some()
                && ev
                    .get("task_type")
                    .and_then(Value::as_str)
                    .is_none_or(|t| t == "local_agent") =>
        {
            vec![SubagentEvent::Started {
                id: s(ev.get("tool_use_id")),
                agent: s(ev.get("subagent_type")),
                label: s(ev.get("description")),
            }]
        }
        ("system", "task_notification") if ev.get("tool_use_id").is_some() => {
            vec![SubagentEvent::Finished {
                id: s(ev.get("tool_use_id")),
                ok: s(ev.get("status")) == "completed",
                summary: s(ev.get("summary")),
            }]
        }
        ("assistant", _) => {
            let Some(id) = ev.get("parent_tool_use_id").and_then(Value::as_str) else {
                return vec![];
            };
            let blocks = ev
                .pointer("/message/content")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            blocks
                .iter()
                .filter_map(|b| match b.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        let text = s(b.get("text"));
                        (!text.trim().is_empty()).then(|| SubagentEvent::Activity {
                            id: id.into(),
                            kind: ActivityKind::Text,
                            text: clip(text.trim(), 4000),
                        })
                    }
                    Some("tool_use") => Some(SubagentEvent::Activity {
                        id: id.into(),
                        kind: ActivityKind::Tool,
                        text: describe_tool(
                            &s(b.get("name")),
                            b.get("input").unwrap_or(&Value::Null),
                            cwd,
                        ),
                    }),
                    _ => None,
                })
                .collect()
        }
        _ => vec![],
    }
}

/// Serialises tests that mutate the process environment.
#[cfg(test)]
pub(crate) static ENV_TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_shell_tasks_are_not_subagents() {
        let cwd = Path::new("/w");
        let bash = serde_json::json!({"type":"system","subtype":"task_started","tool_use_id":"t1","task_type":"local_bash","description":"sleep 5"});
        assert!(subagent_events(&bash, cwd).is_empty());
        let agent = serde_json::json!({"type":"system","subtype":"task_started","tool_use_id":"t2","task_type":"local_agent","subagent_type":"engineer","description":"Build"});
        assert_eq!(
            subagent_events(&agent, cwd),
            [SubagentEvent::Started {
                id: "t2".into(),
                agent: "engineer".into(),
                label: "Build".into()
            }]
        );
    }

    fn call(model: &str, effort: Option<&str>) -> AgentCall {
        AgentCall {
            cwd: PathBuf::from("."),
            system_prompt: String::new(),
            prompt: String::new(),
            model: model.into(),
            effort: effort.map(str::to_string),
            tools: vec!["Read".into(), "Edit".into()],
            add_dirs: vec![PathBuf::from("/art")],
            json_schema: None,
            setting_sources: "project".into(),
            permission_mode: "acceptEdits".into(),
            log_file: PathBuf::from("x.jsonl"),
            cancel: CancellationToken::new(),
            on_activity: Arc::new(|_, _| {}),
            on_spawn: Arc::new(|_| {}),
            env: vec![],
            session: None,
            agents_file: None,
            settings_file: None,
            on_subagent: None,
        }
    }

    fn args(model: &str, effort: Option<&str>) -> Vec<String> {
        agent_args(&call(model, effort), Path::new("sys.md"))
    }

    fn effort_of(a: &[String]) -> Option<&str> {
        a.iter()
            .position(|x| x == "--effort")
            .map(|i| a[i + 1].as_str())
    }

    #[test]
    fn effort_is_passed_when_supported() {
        assert_eq!(effort_of(&args("opus", Some("high"))), Some("high"));
        assert_eq!(
            effort_of(&args("my-custom-model", Some("high"))),
            Some("high")
        );
        assert_eq!(
            effort_of(&args("claude-sonnet-4-6", Some("high"))),
            Some("high")
        );
    }

    #[test]
    fn effort_is_dropped_when_unsupported_or_unset() {
        assert_eq!(
            effort_of(&args("claude-haiku-4-5-20251001", Some("high"))),
            None
        );
        assert_eq!(effort_of(&args("claude-sonnet-4-6", Some("xhigh"))), None);
        assert_eq!(effort_of(&args("opus", None)), None);
        assert_eq!(effort_of(&args("opus", Some("bogus"))), None);
    }

    #[test]
    fn other_args_unchanged_by_effort() {
        let base = args("opus", None);
        let with = args("opus", Some("high"));
        assert_eq!(with[..with.len() - 2], base[..]);
        assert_eq!(
            base[..6],
            [
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--model",
                "opus"
            ]
        );
        assert!(!base.iter().any(|a| a == "--max-budget-usd"));
        assert!(
            base.windows(2)
                .any(|w| w == ["--append-system-prompt-file", "sys.md"])
        );
    }

    #[allow(clippy::await_holding_lock)] // serialises env-var mutation across tests
    #[tokio::test]
    async fn claude_command_strips_api_credentials_from_parent_and_extras() {
        use std::os::unix::fs::PermissionsExt;
        let _guard = ENV_TEST_LOCK.lock();
        let d = std::env::temp_dir().join(format!("shipyard-claude-env-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let dump = d.join("env.txt");
        let bin = d.join("claude");
        std::fs::write(&bin, format!("#!/bin/sh\nenv > {}\n", dump.display())).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        for v in API_CREDENTIAL_VARS {
            unsafe { std::env::set_var(v, "fake-parent-secret") };
        }
        let extras: Vec<(String, String)> = API_CREDENTIAL_VARS
            .iter()
            .map(|v| (v.to_string(), "fake-extra-secret".to_string()))
            .chain([("SHIPYARD_TEST_KEEP".to_string(), "kept".to_string())])
            .collect();
        let status = claude_command(&bin.to_string_lossy(), &extras)
            .status()
            .await;
        for v in API_CREDENTIAL_VARS {
            unsafe { std::env::remove_var(v) };
        }
        assert!(status.unwrap().success());
        let env = std::fs::read_to_string(&dump).unwrap();
        for v in API_CREDENTIAL_VARS {
            assert!(!env.contains(&format!("{v}=")), "{v} leaked: {env}");
        }
        assert!(!env.contains("fake-parent-secret") && !env.contains("fake-extra-secret"));
        assert!(
            env.contains("SHIPYARD_TEST_KEEP=kept"),
            "other extras must pass through"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[allow(clippy::await_holding_lock)] // serialises env-var mutation across tests
    #[tokio::test]
    async fn run_agent_does_not_pass_api_credentials() {
        use std::os::unix::fs::PermissionsExt;
        let _guard = ENV_TEST_LOCK.lock();
        let d = std::env::temp_dir().join(format!("shipyard-agent-env-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let dump = d.join("env.txt");
        let bin = d.join("claude");
        std::fs::write(&bin, format!("#!/bin/sh\nenv > {}\necho '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"ok\",\"total_cost_usd\":0.5}}'\n", dump.display())).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        for v in API_CREDENTIAL_VARS {
            unsafe { std::env::set_var(v, "fake-parent-secret") };
        }
        unsafe { std::env::set_var("ORCH_CLAUDE_BIN", &bin) };
        let mut c = call("opus", None);
        c.cwd = d.clone();
        c.log_file = d.join("log.jsonl");
        c.env = API_CREDENTIAL_VARS
            .iter()
            .map(|v| (v.to_string(), "fake-extra-secret".to_string()))
            .collect();
        let res = run_agent(c).await;
        unsafe { std::env::remove_var("ORCH_CLAUDE_BIN") };
        for v in API_CREDENTIAL_VARS {
            unsafe { std::env::remove_var(v) };
        }
        assert!(res.ok, "{:?}", res.error);
        let env = std::fs::read_to_string(&dump).unwrap();
        for v in API_CREDENTIAL_VARS {
            assert!(!env.contains(&format!("{v}=")), "{v} leaked: {env}");
        }
        assert!(env.contains("CLAUDE_CODE_ENTRYPOINT=shipyard"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn every_claude_spawn_goes_through_claude_command() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut offenders = vec![];
        let mut files = vec![];
        rust_files(&src, &mut files);
        assert!(files.len() > 10, "scan found too few files");
        for path in files {
            let text = std::fs::read_to_string(&path).unwrap();
            // Only the test module of this file mentions the pattern in string literals.
            let code = text.split("#[cfg(test)]").next().unwrap_or_default();
            if code.contains("Command::new(claude_bin")
                || code.contains("Command::new(&claude_bin")
                || code.contains("Command::new(&p.claude_bin")
                || code.contains("Command::new(p.claude_bin")
            {
                offenders.push(path.display().to_string());
            }
        }
        assert!(
            offenders.is_empty(),
            "spawn claude via claude_command: {offenders:?}"
        );
        // The spawners: the runner itself, chat and the connection check (possibly split into dirs).
        for stem in ["claude", "chat", "connections"] {
            let uses = |f: &&PathBuf| {
                f.starts_with(src.join(stem)) || f.as_path() == src.join(format!("{stem}.rs"))
            };
            let called = files_with_claude_command(&src, stem, &uses);
            assert!(called, "{stem} must call claude_command");
        }
    }

    fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_dir() {
                rust_files(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    fn files_with_claude_command(
        src: &Path,
        _stem: &str,
        uses: &dyn Fn(&&PathBuf) -> bool,
    ) -> bool {
        let mut files = vec![];
        rust_files(src, &mut files);
        files
            .iter()
            .filter(uses)
            .any(|f| std::fs::read_to_string(f).is_ok_and(|t| t.contains("claude_command(")))
    }

    #[test]
    fn agent_args_never_set_a_budget() {
        assert!(
            !args("opus", Some("high"))
                .iter()
                .any(|a| a.contains("budget"))
        );
    }
}
