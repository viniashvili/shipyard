//! The `claude` command line of one chat turn.

use serde_json::json;

use crate::models::effective_effort;

/// Inputs of [`chat_args`].
pub struct ChatArgs<'a> {
    pub model: &'a str,
    pub effort: Option<&'a str>,
    pub system_prompt: &'a str,
    pub session_id: &'a str,
    pub resume: bool,
    pub mcp_config: &'a str,
    pub setting_sources: &'a str,
}

/// The Shipyard MCP tools the chat assistant may call.
pub const MCP_TOOLS: [&str; 4] = ["list_runs", "get_run", "propose_run", "propose_follow_up"];

/// Arguments for one chat turn. The prompt goes to stdin. Sessions persist so `--resume` works.
pub fn chat_args(a: &ChatArgs) -> Vec<String> {
    let allowed = ["Read".to_string(), "Glob".into(), "Grep".into()]
        .into_iter()
        .chain(MCP_TOOLS.iter().map(|t| format!("mcp__shipyard__{t}")))
        .collect::<Vec<_>>()
        .join(",");
    let mut args: Vec<String> = [
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--model",
        a.model,
        "--append-system-prompt",
        a.system_prompt,
        "--permission-mode",
        "default",
        "--setting-sources",
        a.setting_sources,
        "--tools",
        "Read,Glob,Grep",
        "--allowedTools",
        &allowed,
        "--mcp-config",
        a.mcp_config,
        "--strict-mcp-config",
        if a.resume { "--resume" } else { "--session-id" },
        a.session_id,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if let Some(effort) = effective_effort(a.model, a.effort) {
        args.push("--effort".into());
        args.push(effort);
    }
    args
}

/// The `--mcp-config` JSON pointing the CLI at this server, scoped to one chat.
pub fn mcp_config(port: u16, chat_id: &str) -> String {
    json!({ "mcpServers": { "shipyard": { "type": "http", "url": format!("http://127.0.0.1:{port}/mcp?chat={chat_id}") } } }).to_string()
}
