//! Minimal MCP endpoint (HTTP JSON-RPC) giving chat sessions a view on runs and a way to propose work.
//! Loopback only; exposes exactly four tools.

use std::collections::HashMap;
use std::net::SocketAddr;

use axum::body::Bytes;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use crate::api::AppState;
use crate::chat::{MCP_TOOLS, ProposalKind, ProposalStatus};
use crate::library::{check_workflow_runnable, load_project_workflows, project_library_empty};
use crate::projects::get_project;
use crate::system_agents::EMPTY_LIBRARY_MSG;
use crate::types::{Run, RunStatus};

const DEFAULT_PROTOCOL: &str = "2025-06-18";

fn host_is_local(authority: &str) -> bool {
    let host = if let Some(rest) = authority.strip_prefix('[') {
        rest.split(']').next().unwrap_or_default().to_string()
    } else {
        match authority.rsplit_once(':') {
            Some((h, port)) if port.chars().all(|c| c.is_ascii_digit()) => h.to_string(),
            _ => authority.to_string(),
        }
    };
    matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1")
}

/// Peer must be loopback, `Host` must name localhost, and a browser `Origin` (if any) must be localhost too.
pub fn is_local_request(peer: &SocketAddr, host: Option<&str>, origin: Option<&str>) -> bool {
    if !peer.ip().to_canonical().is_loopback() {
        return false;
    }
    if !host.is_some_and(host_is_local) {
        return false;
    }
    match origin {
        None => true,
        Some(o) => o.split_once("://").is_some_and(|(_, rest)| host_is_local(rest.split('/').next().unwrap_or_default())),
    }
}

pub async fn handler(State(s): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>, body: Bytes) -> Response {
    let header_str = |name| headers.get(name).and_then(|v| v.to_str().ok());
    if !is_local_request(&peer, header_str(header::HOST), header_str(header::ORIGIN)) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let req = match serde_json::from_slice::<Value>(&body) {
        Ok(v) => v,
        Err(_) => return axum::Json(rpc_error(Value::Null, -32700, "parse error")).into_response(),
    };
    match handle(&s, q.get("chat").map(String::as_str), req).await {
        Some(resp) => axum::Json(resp).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

fn rpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn rpc_result(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn tool_result(r: Result<String, String>) -> Value {
    match r {
        Ok(text) => json!({ "content": [{ "type": "text", "text": text }], "isError": false }),
        Err(text) => json!({ "content": [{ "type": "text", "text": text }], "isError": true }),
    }
}

fn tool_defs() -> Value {
    json!([
        {
            "name": "list_runs",
            "description": "List the runs of a project: id, title, status, workflow, acceptance criteria passed/total.",
            "inputSchema": { "type": "object", "properties": { "projectId": { "type": "string", "description": "Defaults to this chat's project." } } }
        },
        {
            "name": "get_run",
            "description": "Details of one run: stages, tasks, acceptance criteria with evidence, error and branch.",
            "inputSchema": { "type": "object", "properties": { "runId": { "type": "string" } }, "required": ["runId"] }
        },
        {
            "name": "propose_run",
            "description": "Propose a new run to the user. Nothing starts until they press Start. Use for any change to the code.",
            "inputSchema": { "type": "object", "properties": {
                "prompt": { "type": "string", "description": "The complete task for the team." },
                "workflow": { "type": "string", "description": "A workflow name, or auto to let triage pick." },
                "reason": { "type": "string", "description": "One sentence on why this workflow." }
            }, "required": ["prompt"] }
        },
        {
            "name": "propose_follow_up",
            "description": "Propose a follow-up on a finished (completed, failed or cancelled) run, continuing on the same branch. Nothing starts until the user presses Start.",
            "inputSchema": { "type": "object", "properties": {
                "runId": { "type": "string" },
                "message": { "type": "string", "description": "What to change or fix." },
                "reason": { "type": "string" }
            }, "required": ["runId", "message"] }
        }
    ])
}

fn title_of(r: &Run) -> String {
    r.prompt.lines().find(|l| !l.trim().is_empty()).unwrap_or_default().trim().chars().take(100).collect()
}

fn criteria_counts(r: &Run) -> (usize, usize) {
    (r.criteria.iter().filter(|c| c.resolved()).count(), r.criteria.len())
}

fn status_str(s: RunStatus) -> Value {
    serde_json::to_value(s).unwrap_or_default()
}

pub async fn handle(state: &AppState, chat_id: Option<&str>, req: Value) -> Option<Value> {
    let Some(obj) = req.as_object() else { return Some(rpc_error(Value::Null, -32600, "invalid request")) };
    let id = obj.get("id").cloned();
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        return Some(rpc_error(id.unwrap_or(Value::Null), -32600, "invalid request"));
    };
    let id = id?;
    let params = obj.get("params").cloned().unwrap_or(Value::Null);
    Some(match method {
        "initialize" => {
            let version = params.get("protocolVersion").and_then(Value::as_str).unwrap_or(DEFAULT_PROTOCOL);
            rpc_result(id, json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "shipyard", "version": env!("CARGO_PKG_VERSION") },
            }))
        }
        "ping" => rpc_result(id, json!({})),
        "tools/list" => rpc_result(id, json!({ "tools": tool_defs() })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or_default();
            if !MCP_TOOLS.contains(&name) {
                return Some(rpc_error(id, -32601, &format!("unknown tool {name}")));
            }
            let args = params.get("arguments").cloned().unwrap_or(Value::Null);
            rpc_result(id, tool_result(call_tool(state, chat_id, name, &args).await))
        }
        other => rpc_error(id, -32601, &format!("method not found: {other}")),
    })
}

/// Errors (as tool messages) when a proposal can't work: an empty library, or a named workflow that
/// is unknown or can't run. `auto` and no workflow always pass once the library has something in it.
fn check_library_usable(project: &crate::types::Project, workflow: Option<&str>) -> Result<(), String> {
    if project_library_empty(project) {
        return Err(EMPTY_LIBRARY_MSG.into());
    }
    match workflow.filter(|w| *w != "auto") {
        Some(w) => check_workflow_runnable(project, w).map_err(|e| runnable_hint(project, e.to_string())),
        None => Ok(()),
    }
}

/// The check's error plus the project's runnable workflow names, so the assistant can correct itself.
fn runnable_hint(project: &crate::types::Project, err: String) -> String {
    let runnable: Vec<String> = load_project_workflows(project).0.keys().filter(|n| check_workflow_runnable(project, n).is_ok()).cloned().collect();
    if runnable.is_empty() {
        format!("{err}. Use \"auto\".")
    } else {
        format!("{err}. Pick one of: {}, or use \"auto\".", runnable.join(", "))
    }
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

async fn call_tool(state: &AppState, chat_id: Option<&str>, name: &str, args: &Value) -> Result<String, String> {
    let chat_project = chat_id.and_then(|c| state.chats.project_of(c));
    let json_text = |v: Value| serde_json::to_string_pretty(&v).unwrap_or_default();
    if chat_project.is_none() {
        return Err("these tools only work inside a chat (missing or unknown chat id)".into());
    }
    match name {
        "list_runs" => {
            let project = chat_project.clone().unwrap_or_default();
            if str_arg(args, "projectId").is_some_and(|p| p != project) {
                return Err("projectId does not match this chat's project".into());
            }
            let rows: Vec<Value> = state
                .engine
                .store
                .list(Some(&project))
                .iter()
                .map(|r| {
                    let (passed, total) = criteria_counts(r);
                    json!({ "id": r.id, "title": title_of(r), "status": status_str(r.status), "workflow": r.workflow, "criteriaPassed": passed, "criteriaTotal": total, "branch": r.branch })
                })
                .collect();
            Ok(json_text(Value::Array(rows)))
        }
        "get_run" => {
            let run_id = str_arg(args, "runId").ok_or("runId is required")?;
            let r = state.engine.store.snapshot(run_id).map_err(|e| e.to_string())?;
            if chat_project.as_ref() != Some(&r.project_id) {
                return Err(format!("run {run_id} belongs to another project"));
            }
            Ok(json_text(json!({
                "id": r.id, "title": title_of(&r), "prompt": r.prompt, "status": status_str(r.status), "workflow": r.workflow,
                "branch": r.branch, "error": r.error, "merged": r.merged,
                "stages": r.stages.iter().map(|s| json!({ "id": s.id, "type": s.kind, "agent": s.agent, "status": s.status, "error": s.error, "summary": s.summary })).collect::<Vec<_>>(),
                "tasks": r.tasks.iter().map(|t| json!({ "id": t.id, "title": t.title, "agent": t.agent, "status": t.status, "error": t.error })).collect::<Vec<_>>(),
                "criteria": r.criteria.iter().map(|c| json!({ "id": c.id, "text": c.text, "status": c.status, "evidence": c.evidence })).collect::<Vec<_>>(),
                "followUps": r.follow_ups.iter().map(|f| json!({ "n": f.n, "message": f.message })).collect::<Vec<_>>(),
            })))
        }
        "propose_run" | "propose_follow_up" => {
            let chat = chat_id.filter(|_| chat_project.is_some()).ok_or("this tool only works inside a chat (missing or unknown chat id)")?;
            let project = chat_project.clone().unwrap_or_default();
            let reason = str_arg(args, "reason").map(String::from);
            let p = get_project(&project).map_err(|e| e.to_string())?;
            if name == "propose_follow_up" {
                check_library_usable(&p, None)?;
            }
            let proposal = if name == "propose_run" {
                let prompt = str_arg(args, "prompt").ok_or("prompt is required")?;
                let workflow = str_arg(args, "workflow").map(String::from);
                check_library_usable(&p, workflow.as_deref())?;
                state.chats.add_proposal(chat, ProposalKind::Run, prompt, workflow, None, reason).await
            } else {
                let run_id = str_arg(args, "runId").ok_or("runId is required")?;
                let message = str_arg(args, "message").ok_or("message is required")?;
                let r = state.engine.store.snapshot(run_id).map_err(|e| e.to_string())?;
                if r.project_id != project {
                    return Err(format!("run {run_id} belongs to another project"));
                }
                if !matches!(r.status, RunStatus::Completed | RunStatus::Failed | RunStatus::Cancelled) {
                    return Err(format!("run {run_id} is {} — a follow-up needs a completed, failed or cancelled run", status_str(r.status).as_str().unwrap_or("not finished")));
                }
                state.chats.add_proposal(chat, ProposalKind::FollowUp, message, None, Some(run_id.to_string()), reason).await
            }
            .map_err(|e| e.to_string())?;
            Ok(match (proposal.status, &proposal.run_id) {
                (ProposalStatus::Started, Some(run)) => format!("Auto-start is on: started run {run}. Tell the user it is running."),
                _ => match &proposal.error {
                    Some(e) => format!("Proposal shown to the user, but auto-start failed ({e}). Nothing has started; wait for them to press Start."),
                    None => "Proposal shown to the user; nothing has started. Wait for them to press Start.".into(),
                },
            })
        }
        _ => Err("unknown tool".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::ChatManager;
    use crate::engine::Engine;
    use crate::store::Store;
    use std::sync::Arc;

    fn state() -> AppState {
        let engine = Engine::new(Arc::new(Store::new()));
        AppState { chats: ChatManager::new(engine.clone(), 4317), engine, desktop: None }
    }

    fn addr(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    #[test]
    fn loopback_check() {
        let lo = addr("127.0.0.1:5000");
        assert!(is_local_request(&lo, Some("127.0.0.1:4317"), None));
        assert!(is_local_request(&lo, Some("localhost:4317"), Some("http://localhost:5173")));
        assert!(is_local_request(&addr("[::1]:5000"), Some("[::1]:4317"), None));
        assert!(!is_local_request(&addr("192.168.1.5:5000"), Some("127.0.0.1:4317"), None));
        assert!(!is_local_request(&addr("10.0.0.2:5000"), Some("127.0.0.1:4317"), None));
        assert!(!is_local_request(&lo, Some("evil.example.com"), None));
        assert!(!is_local_request(&lo, Some("evil.example.com:4317"), None));
        assert!(!is_local_request(&lo, None, None));
        assert!(!is_local_request(&lo, Some("127.0.0.1:4317"), Some("https://evil.example.com")));
        assert!(!is_local_request(&lo, Some("127.0.0.1:4317"), Some("null")));
    }

    #[tokio::test]
    async fn initialize_and_list() {
        let s = state();
        let init = handle(&s, None, json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26" } })).await.unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(init["result"]["serverInfo"]["name"], "shipyard");
        let list = handle(&s, None, json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })).await.unwrap();
        let mut names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        names.sort();
        assert_eq!(names, ["get_run", "list_runs", "propose_follow_up", "propose_run"]);
    }

    #[tokio::test]
    async fn errors_and_notifications() {
        let s = state();
        let r = handle(&s, None, json!({ "jsonrpc": "2.0", "id": 3, "method": "resources/list" })).await.unwrap();
        assert_eq!(r["error"]["code"], -32601);
        let r = handle(&s, None, json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "delete_everything" } })).await.unwrap();
        assert_eq!(r["error"]["code"], -32601);
        let r = handle(&s, None, json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": { "name": "get_run", "arguments": { "runId": "nope" } } })).await.unwrap();
        assert_eq!(r["result"]["isError"], true);
        let r = handle(&s, None, json!({ "jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": { "name": "propose_run", "arguments": { "prompt": "x" } } })).await.unwrap();
        assert_eq!(r["result"]["isError"], true);
        assert!(handle(&s, None, json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).await.is_none());
        let r = handle(&s, None, json!([1])).await.unwrap();
        assert_eq!(r["error"]["code"], -32600);
    }

    #[tokio::test]
    async fn tools_require_a_chat() {
        let s = state();
        for (name, args) in [("list_runs", json!({ "projectId": "p" })), ("get_run", json!({ "runId": "x" })), ("propose_follow_up", json!({ "runId": "x", "message": "m" }))] {
            let r = handle(&s, None, json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": name, "arguments": args } })).await.unwrap();
            assert_eq!(r["result"]["isError"], true, "{name}");
        }
    }

    fn scratch(tag: &str, config: &str, files: &[(&str, &str)]) -> (std::path::PathBuf, crate::types::Project) {
        let dir = std::env::temp_dir().join(format!("shipyard-mcp-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".orchestrator/agents")).unwrap();
        std::fs::create_dir_all(dir.join(".orchestrator/workflows")).unwrap();
        std::fs::write(dir.join(".orchestrator/config.yaml"), config).unwrap();
        for (f, body) in files {
            std::fs::write(dir.join(".orchestrator").join(f), body).unwrap();
        }
        let p = crate::types::Project { id: tag.into(), name: tag.into(), path: dir.display().to_string(), added_at: String::new() };
        (dir, p)
    }

    #[test]
    fn empty_library_rejects_every_proposal() {
        let (dir, p) = scratch("mcp-empty", "enabledAgents: []\nenabledWorkflows: []\n", &[]);
        for w in [None, Some("auto"), Some("feature"), Some("nope")] {
            assert_eq!(check_library_usable(&p, w), Err(EMPTY_LIBRARY_MSG.to_string()), "{w:?}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_or_not_runnable_workflow_lists_the_runnable_ones() {
        let wf = "name: mine\nstages:\n  - id: a\n    type: agent\n    agent: zed\n";
        let broken = "name: broken\nstages:\n  - id: a\n    type: agent\n    agent: ghost\n";
        let files = [("agents/zed.md", "---\nname: zed\n---\nhi"), ("workflows/mine.yaml", wf), ("workflows/broken.yaml", broken)];
        let (dir, p) = scratch("mcp-wf", "enabledAgents: []\nenabledWorkflows: [mine, broken]\n", &files);
        assert_eq!(check_library_usable(&p, Some("mine")), Ok(()));
        assert_eq!(check_library_usable(&p, Some("auto")), Ok(()));
        assert_eq!(check_library_usable(&p, None), Ok(()));
        let e = check_library_usable(&p, Some("missing")).unwrap_err();
        assert_eq!(e, "unknown workflow \"missing\". Pick one of: mine, or use \"auto\".");
        let e = check_library_usable(&p, Some("broken")).unwrap_err();
        assert!(e.starts_with("workflow \"broken\" needs agent \"ghost\"") && e.ends_with("Pick one of: mine, or use \"auto\"."), "{e}");
        let _ = std::fs::remove_dir_all(dir);

        // agents but no workflows: a missing name is rejected without a list
        let (dir, p) = scratch("mcp-agents-only", "enabledAgents: []\nenabledWorkflows: []\n", &[("agents/zed.md", "---\nname: zed\n---\nhi")]);
        assert_eq!(check_library_usable(&p, Some("feature")).unwrap_err(), "workflow \"feature\" is not enabled for this project. Use \"auto\".");
        let _ = std::fs::remove_dir_all(dir);
    }
}
