//! Project chats with the lead agent: persisted sessions, streamed claude turns and run proposals.
//!
//! Layout: `<project>/.orchestrator/chats/<chat-id>/{meta.json, messages.jsonl, logs/<msg-id>.jsonl}`.
//! Live updates go out on the store's broadcast channel as `{type:"chat", chatId, projectId, event}`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use crate::claude::{claude_bin, describe_tool, track_child, untrack_child};
use crate::engine::Engine;
use crate::error::coded;
use crate::git;
use crate::library::{load_agents, load_workflows};
use crate::paths::{clip, now, project_orch_dir, read_json, write_json};
use crate::projects::{get_project, list_projects, load_config};
use crate::types::{Project, Run};

pub const PLACEHOLDER_TITLE: &str = "New chat";
const MAX_TITLE: usize = 60;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ChatMeta {
    pub id: String,
    pub project_id: String,
    pub title: String,
    #[serde(default)]
    pub title_set: bool,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub cost_usd: f64,
    pub session_id: String,
    #[serde(default)]
    pub session_started: bool,
    #[serde(default)]
    pub streaming: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ToolUse {
    pub name: String,
    pub arg: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ProposalKind {
    Run,
    FollowUp,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ProposalStatus {
    Pending,
    Started,
    Dismissed,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    pub id: String,
    pub kind: ProposalKind,
    pub prompt: String,
    #[serde(default)]
    pub workflow: Option<String>,
    #[serde(default)]
    pub target_run_id: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    pub status: ProposalStatus,
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ChatMessage {
    User { id: String, ts: String, text: String },
    Assistant {
        id: String,
        ts: String,
        text: String,
        #[serde(default)]
        tools: Vec<ToolUse>,
        #[serde(default)]
        cost_usd: f64,
        #[serde(default)]
        stopped: bool,
    },
    Error { id: String, ts: String, text: String },
    Proposal { id: String, ts: String, proposal: Proposal },
}

impl ChatMessage {
    pub fn id(&self) -> &str {
        match self {
            ChatMessage::User { id, .. } | ChatMessage::Assistant { id, .. } | ChatMessage::Error { id, .. } | ChatMessage::Proposal { id, .. } => id,
        }
    }
}

// ---------------------------------------------------------------- pure helpers

/// First message → title: whitespace collapsed, at most 60 characters.
pub fn derive_title(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= MAX_TITLE { flat } else { clip(&flat, MAX_TITLE - 1) }
}

/// Proposal state machine: only a pending proposal can be started or dismissed.
pub fn transition(from: ProposalStatus, to: ProposalStatus) -> Result<ProposalStatus> {
    match (from, to) {
        (ProposalStatus::Pending, ProposalStatus::Started | ProposalStatus::Dismissed) => Ok(to),
        (ProposalStatus::Pending, ProposalStatus::Pending) => bail!("invalid proposal transition"),
        _ => Err(coded("CONFLICT", "this proposal was already started or dismissed")),
    }
}

pub struct ChatArgs<'a> {
    pub model: &'a str,
    pub system_prompt: &'a str,
    pub session_id: &'a str,
    pub resume: bool,
    pub mcp_config: &'a str,
    pub setting_sources: &'a str,
}

pub const MCP_TOOLS: [&str; 4] = ["list_runs", "get_run", "propose_run", "propose_follow_up"];

/// Arguments for one chat turn. The prompt goes to stdin. Sessions persist so `--resume` works.
pub fn chat_args(a: &ChatArgs) -> Vec<String> {
    let allowed = ["Read".to_string(), "Glob".into(), "Grep".into()]
        .into_iter()
        .chain(MCP_TOOLS.iter().map(|t| format!("mcp__shipyard__{t}")))
        .collect::<Vec<_>>()
        .join(",");
    let args: Vec<String> = [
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
    args
}

pub fn mcp_config(port: u16, chat_id: &str) -> String {
    json!({ "mcpServers": { "shipyard": { "type": "http", "url": format!("http://127.0.0.1:{port}/mcp?chat={chat_id}") } } }).to_string()
}

#[derive(Debug, PartialEq)]
pub enum StreamItem {
    TextStart,
    Text(String),
    Tool { name: String, arg: String },
    Init,
    Result { cost_usd: f64, is_error: bool, text: String, subtype: String },
}

/// Interpret one stream-json line. Sub-agent output (parent_tool_use_id set) is ignored.
pub fn parse_line(line: &str, cwd: &Path) -> Vec<StreamItem> {
    let Ok(ev) = serde_json::from_str::<Value>(line) else { return vec![] };
    let top_level = ev.get("parent_tool_use_id").is_none_or(Value::is_null);
    match ev.get("type").and_then(Value::as_str) {
        Some("stream_event") if top_level => {
            let e = &ev["event"];
            match e.get("type").and_then(Value::as_str) {
                Some("content_block_start") if e.pointer("/content_block/type").and_then(Value::as_str) == Some("text") => vec![StreamItem::TextStart],
                Some("content_block_delta") if e.pointer("/delta/type").and_then(Value::as_str) == Some("text_delta") => {
                    let t = e.pointer("/delta/text").and_then(Value::as_str).unwrap_or_default();
                    if t.is_empty() { vec![] } else { vec![StreamItem::Text(t.to_string())] }
                }
                _ => vec![],
            }
        }
        Some("assistant") if top_level => ev
            .pointer("/message/content")
            .and_then(Value::as_array)
            .map(|blocks| {
                blocks
                    .iter()
                    .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_use"))
                    .map(|b| {
                        let name = b.get("name").and_then(Value::as_str).unwrap_or_default();
                        let described = describe_tool(name, b.get("input").unwrap_or(&Value::Null), cwd);
                        match described.split_once(": ") {
                            Some((n, arg)) => StreamItem::Tool { name: n.to_string(), arg: arg.to_string() },
                            None => StreamItem::Tool { name: described, arg: String::new() },
                        }
                    })
                    .collect()
            })
            .unwrap_or_default(),
        Some("system") if ev.get("subtype").and_then(Value::as_str) == Some("init") => vec![StreamItem::Init],
        Some("result") => {
            let subtype = ev.get("subtype").and_then(Value::as_str).unwrap_or("error").to_string();
            let is_error = ev.get("is_error").and_then(Value::as_bool) == Some(true) || subtype != "success";
            vec![StreamItem::Result {
                cost_usd: ev.get("total_cost_usd").and_then(Value::as_f64).unwrap_or(0.0),
                is_error,
                text: ev.get("result").and_then(Value::as_str).unwrap_or_default().to_string(),
                subtype,
            }]
        }
        _ => vec![],
    }
}

fn uuid_v4() -> String {
    let mut b: [u8; 16] = rand::random();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

fn new_message_id() -> String {
    format!("m-{:08x}", rand::random::<u32>())
}

fn read_messages(dir: &Path) -> Vec<ChatMessage> {
    fs::read_to_string(dir.join("messages.jsonl")).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

fn append_line(dir: &Path, msg: &ChatMessage) -> Result<()> {
    fs::create_dir_all(dir)?;
    let mut f = fs::OpenOptions::new().create(true).append(true).open(dir.join("messages.jsonl"))?;
    writeln!(f, "{}", serde_json::to_string(msg)?)?;
    Ok(())
}

fn rewrite_messages(dir: &Path, msgs: &[ChatMessage]) -> Result<()> {
    let body: String = msgs.iter().filter_map(|m| serde_json::to_string(m).ok()).map(|l| l + "\n").collect();
    let tmp = dir.join(format!("messages.{}.tmp", std::process::id()));
    fs::write(&tmp, body)?;
    fs::rename(&tmp, dir.join("messages.jsonl"))?;
    Ok(())
}

/// Read a chat directory; a chat that was streaming when the server died becomes stopped.
fn recover(dir: &Path) -> Option<ChatMeta> {
    let mut meta: ChatMeta = read_json(&dir.join("meta.json"))?;
    if meta.streaming {
        meta.streaming = false;
        meta.updated_at = now();
        let _ = append_line(dir, &ChatMessage::Assistant { id: new_message_id(), ts: now(), text: String::new(), tools: vec![], cost_usd: 0.0, stopped: true });
        let _ = write_json(&dir.join("meta.json"), &meta);
    }
    Some(meta)
}

pub fn summary(m: &ChatMeta) -> Value {
    json!({
        "id": m.id, "projectId": m.project_id, "title": m.title, "createdAt": m.created_at,
        "updatedAt": m.updated_at, "costUsd": m.cost_usd, "streaming": m.streaming,
    })
}

fn not_found(what: &str, id: &str) -> anyhow::Error {
    coded("NOT_FOUND", format!("unknown {what} {id}"))
}

// ---------------------------------------------------------------- manager

pub struct ChatManager {
    engine: Arc<Engine>,
    port: u16,
    index: Mutex<HashMap<String, ChatMeta>>,
    dirs: Mutex<HashMap<String, PathBuf>>,
    active: Mutex<HashMap<String, CancellationToken>>,
    locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    starting: Mutex<HashSet<String>>,
}

struct Outcome {
    text: String,
    tools: Vec<ToolUse>,
    cost_usd: f64,
    stopped: bool,
    error: Option<String>,
}

impl ChatManager {
    pub fn new(engine: Arc<Engine>, port: u16) -> Arc<Self> {
        Arc::new(Self {
            engine,
            port,
            index: Mutex::new(HashMap::new()),
            dirs: Mutex::new(HashMap::new()),
            active: Mutex::new(HashMap::new()),
            locks: Mutex::new(HashMap::new()),
            starting: Mutex::new(HashSet::new()),
        })
    }

    /// Index every chat of every registered project.
    pub fn load(&self) {
        for project in list_projects() {
            let Ok(entries) = fs::read_dir(project_orch_dir(&project.path).join("chats")) else { continue };
            for entry in entries.flatten() {
                let dir = entry.path();
                if let Some(meta) = recover(&dir) {
                    self.dirs.lock().insert(meta.id.clone(), dir);
                    self.index.lock().insert(meta.id.clone(), meta);
                }
            }
        }
    }

    fn lock_for(&self, chat_id: &str) -> Arc<Mutex<()>> {
        self.locks.lock().entry(chat_id.to_string()).or_default().clone()
    }

    fn dir(&self, chat_id: &str) -> Result<PathBuf> {
        self.dirs.lock().get(chat_id).cloned().ok_or_else(|| not_found("chat", chat_id))
    }

    fn emit(&self, meta_project: &str, chat_id: &str, event: Value) {
        let _ = self.engine.store.events.send(json!({ "type": "chat", "chatId": chat_id, "projectId": meta_project, "event": event }).to_string());
    }

    fn emit_chat(&self, meta: &ChatMeta) {
        self.emit(&meta.project_id, &meta.id, json!({ "kind": "chat", "chat": summary(meta) }));
    }

    fn emit_message(&self, project_id: &str, chat_id: &str, msg: &ChatMessage) {
        self.emit(project_id, chat_id, json!({ "kind": "message", "message": msg }));
    }

    /// The chat, checked against the project it must belong to.
    pub fn meta(&self, project_id: &str, chat_id: &str) -> Result<ChatMeta> {
        self.index.lock().get(chat_id).filter(|m| m.project_id == project_id).cloned().ok_or_else(|| not_found("chat", chat_id))
    }

    pub fn project_of(&self, chat_id: &str) -> Option<String> {
        self.index.lock().get(chat_id).map(|m| m.project_id.clone())
    }

    fn update_meta(&self, chat_id: &str, f: impl FnOnce(&mut ChatMeta)) -> Result<ChatMeta> {
        let lock = self.lock_for(chat_id);
        let _g = lock.lock();
        let dir = self.dir(chat_id)?;
        let meta = {
            let mut index = self.index.lock();
            let m = index.get_mut(chat_id).ok_or_else(|| not_found("chat", chat_id))?;
            f(m);
            m.clone()
        };
        write_json(&dir.join("meta.json"), &meta)?;
        Ok(meta)
    }

    fn append(&self, chat_id: &str, msg: &ChatMessage) -> Result<()> {
        let lock = self.lock_for(chat_id);
        let _g = lock.lock();
        append_line(&self.dir(chat_id)?, msg)
    }

    pub fn list(&self, project_id: &str) -> Vec<ChatMeta> {
        let mut chats: Vec<ChatMeta> = self.index.lock().values().filter(|m| m.project_id == project_id).cloned().collect();
        chats.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then(b.created_at.cmp(&a.created_at)));
        chats
    }

    pub async fn create(&self, project: &Project, title: Option<String>) -> Result<ChatMeta> {
        git::exclude_from_git(Path::new(&project.path), ".orchestrator/chats/").await?;
        let id = format!("{}-{:04x}", chrono::Utc::now().format("%Y%m%d%H%M%S"), rand::random::<u16>());
        let given = title.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
        let meta = ChatMeta {
            id: id.clone(),
            project_id: project.id.clone(),
            title: given.clone().unwrap_or_else(|| PLACEHOLDER_TITLE.into()),
            title_set: given.is_some(),
            created_at: now(),
            updated_at: now(),
            cost_usd: 0.0,
            session_id: uuid_v4(),
            session_started: false,
            streaming: false,
        };
        let dir = project_orch_dir(&project.path).join("chats").join(&id);
        write_json(&dir.join("meta.json"), &meta)?;
        self.dirs.lock().insert(id.clone(), dir);
        self.index.lock().insert(id, meta.clone());
        Ok(meta)
    }

    pub fn get(&self, project_id: &str, chat_id: &str) -> Result<(ChatMeta, Vec<ChatMessage>)> {
        let meta = self.meta(project_id, chat_id)?;
        let lock = self.lock_for(chat_id);
        let _g = lock.lock();
        Ok((meta, read_messages(&self.dir(chat_id)?)))
    }

    pub fn rename(&self, project_id: &str, chat_id: &str, title: &str) -> Result<ChatMeta> {
        self.meta(project_id, chat_id)?;
        let title = derive_title(title);
        if title.is_empty() {
            bail!("title is empty");
        }
        let meta = self.update_meta(chat_id, |m| {
            m.title = title;
            m.title_set = true;
        })?;
        self.emit_chat(&meta);
        Ok(meta)
    }

    pub fn delete(&self, project_id: &str, chat_id: &str) -> Result<()> {
        self.meta(project_id, chat_id)?;
        let lock = self.lock_for(chat_id);
        let _g = lock.lock();
        self.index.lock().remove(chat_id);
        if let Some(token) = self.active.lock().remove(chat_id) {
            token.cancel();
        }
        if let Some(dir) = self.dirs.lock().remove(chat_id) {
            let _ = fs::remove_dir_all(dir);
        }
        Ok(())
    }

    /// Stop the streaming reply, if any. `false` when the chat was idle.
    pub fn stop(&self, project_id: &str, chat_id: &str) -> Result<bool> {
        self.meta(project_id, chat_id)?;
        let token = self.active.lock().get(chat_id).cloned();
        if let Some(t) = &token {
            t.cancel();
        }
        Ok(token.is_some())
    }

    pub fn is_streaming(&self, chat_id: &str) -> bool {
        self.active.lock().contains_key(chat_id)
    }

    pub async fn send_message(self: &Arc<Self>, project_id: &str, chat_id: &str, text: &str) -> Result<ChatMessage> {
        self.meta(project_id, chat_id)?;
        let text = text.trim();
        if text.is_empty() {
            bail!("message is empty");
        }
        let token = CancellationToken::new();
        {
            let mut active = self.active.lock();
            if active.contains_key(chat_id) {
                return Err(coded("CONFLICT", "the lead is still replying — stop it or wait"));
            }
            active.insert(chat_id.to_string(), token.clone());
        }
        let msg = ChatMessage::User { id: new_message_id(), ts: now(), text: text.to_string() };
        let prepared = self.append(chat_id, &msg).and_then(|_| {
            self.update_meta(chat_id, |m| {
                if !m.title_set {
                    m.title = derive_title(text);
                    m.title_set = true;
                }
                m.streaming = true;
                m.updated_at = now();
            })
        });
        let meta = match prepared {
            Ok(m) => m,
            Err(e) => {
                self.active.lock().remove(chat_id);
                return Err(e);
            }
        };
        self.emit_message(project_id, chat_id, &msg);
        self.emit_chat(&meta);
        let this = self.clone();
        let (chat, prompt) = (chat_id.to_string(), text.to_string());
        tokio::spawn(async move { this.run_turn(chat, prompt, token).await });
        Ok(msg)
    }

    fn system_prompt(&self, project: &Project) -> String {
        let agents = load_agents(Some(&project.path));
        let base = agents.get("lead").map(|a| a.prompt.clone()).unwrap_or_else(|| {
            "You are the lead of a software team of AI agents. Answer questions about the project by reading its code. You never edit code: for any change, call propose_run or propose_follow_up.".to_string()
        });
        let config = load_config(project);
        let mut out = format!("{base}\n\n# Chat context\n\nYou are in a chat with the user about the project \"{}\" (root: {}). Use the shipyard tools (list_runs, get_run, propose_run, propose_follow_up) to look at runs and to propose work; nothing starts until the user presses Start.\n\nAvailable workflows:\n", project.name, project.path);
        for (name, wf) in load_workflows(Some(&project.path)).0 {
            out.push_str(&format!("- {name}: {}\n", wf.description.trim()));
        }
        if let Some(ctx) = config.context.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
            out.push_str(&format!("\nProject notes:\n{ctx}\n"));
        }
        out
    }

    fn model_for(project: &Project) -> String {
        let config = load_config(project);
        config
            .models
            .and_then(|m| m.get("lead").cloned())
            .or_else(|| load_agents(Some(&project.path)).get("lead").and_then(|a| a.model.clone()))
            .unwrap_or_else(|| "sonnet".into())
    }

    async fn run_turn(self: Arc<Self>, chat_id: String, text: String, token: CancellationToken) {
        let Some(meta) = self.index.lock().get(&chat_id).cloned() else { return };
        let project_id = meta.project_id.clone();
        let msg_id = new_message_id();
        self.emit(&project_id, &chat_id, json!({ "kind": "start", "messageId": msg_id }));

        let outcome = match get_project(&project_id) {
            Ok(project) => self.stream_turn(&project, &meta, &msg_id, &text, &token).await,
            Err(e) => Outcome { text: String::new(), tools: vec![], cost_usd: 0.0, stopped: false, error: Some(e.to_string()) },
        };
        self.finish_turn(&project_id, &chat_id, &msg_id, outcome).await;
    }

    async fn stream_turn(&self, project: &Project, meta: &ChatMeta, msg_id: &str, text: &str, token: &CancellationToken) -> Outcome {
        let chat_id = meta.id.as_str();
        let cwd = PathBuf::from(&project.path);
        let config = load_config(project);
        let system_prompt = self.system_prompt(project);
        let model = Self::model_for(project);
        let mcp = mcp_config(self.port, chat_id);
        let setting_sources = config.setting_sources.clone().unwrap_or_else(|| "project".into());
        let args = chat_args(&ChatArgs { model: &model, system_prompt: &system_prompt, session_id: &meta.session_id, resume: meta.session_started, mcp_config: &mcp, setting_sources: &setting_sources });

        let mut out = Outcome { text: String::new(), tools: vec![], cost_usd: 0.0, stopped: false, error: None };
        let log_dir = self.dir(chat_id).map(|d| d.join("logs")).ok();
        let mut log = match &log_dir {
            Some(d) => {
                let _ = tokio::fs::create_dir_all(d).await;
                tokio::fs::OpenOptions::new().create(true).append(true).open(d.join(format!("{msg_id}.jsonl"))).await.ok()
            }
            None => None,
        };

        let child = Command::new(claude_bin())
            .args(&args)
            .current_dir(&cwd)
            .env("CLAUDE_CODE_ENTRYPOINT", "shipyard")
            // Agents and the chat lead must not write the user's personal Claude Code memory.
            .env("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) => {
                out.error = Some(format!("could not start {}: {e}", claude_bin()));
                return out;
            }
        };
        let pid = child.id().unwrap_or(0);
        track_child(pid);
        if let Some(mut stdin) = child.stdin.take() {
            let prompt = text.to_string();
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

        let mut lines = BufReader::new(child.stdout.take().expect("stdout piped")).lines();
        let mut result: Option<(f64, bool, String, String)> = None;
        loop {
            tokio::select! {
                _ = token.cancelled() => {
                    out.stopped = true;
                    let _ = child.start_kill();
                    break;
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
                    for item in parse_line(line, &cwd) {
                        match item {
                            StreamItem::TextStart => {
                                if !out.text.is_empty() && !out.text.ends_with("\n\n") {
                                    out.text.push_str("\n\n");
                                    self.emit(&meta.project_id, chat_id, json!({ "kind": "text", "messageId": msg_id, "delta": "\n\n" }));
                                }
                            }
                            StreamItem::Text(delta) => {
                                out.text.push_str(&delta);
                                self.emit(&meta.project_id, chat_id, json!({ "kind": "text", "messageId": msg_id, "delta": delta }));
                            }
                            StreamItem::Tool { name, arg } => {
                                self.emit(&meta.project_id, chat_id, json!({ "kind": "tool", "messageId": msg_id, "name": name, "arg": arg }));
                                out.tools.push(ToolUse { name, arg });
                            }
                            StreamItem::Init => self.mark_session_started(chat_id),
                            StreamItem::Result { cost_usd, is_error, text, subtype } => {
                                self.mark_session_started(chat_id);
                                result = Some((cost_usd, is_error, text, subtype));
                            }
                        }
                    }
                }
            }
        }

        let status = if out.stopped {
            tokio::time::timeout(Duration::from_secs(1), child.wait()).await.ok().and_then(|s| s.ok())
        } else {
            child.wait().await.ok()
        };
        untrack_child(pid);
        let stderr = match stderr_task {
            Some(t) if !out.stopped => t.await.unwrap_or_default(),
            _ => String::new(),
        };

        match result {
            Some((cost, is_error, result_text, subtype)) => {
                out.cost_usd = cost;
                if out.text.trim().is_empty() && !result_text.is_empty() && !is_error {
                    out.text = result_text.clone();
                }
                if is_error && !out.stopped {
                    out.error = Some(if result_text.is_empty() { subtype } else { clip(&result_text, 500) });
                }
            }
            None if !out.stopped => {
                let code = status.and_then(|s| s.code()).map(|c| c.to_string()).unwrap_or_else(|| "?".into());
                out.error = Some(format!("claude exited with code {code}: {}", clip(stderr.trim(), 1000)));
            }
            None => {}
        }
        if out.error.as_deref().is_some_and(|e| e.contains("No conversation found")) {
            let _ = self.update_meta(chat_id, |m| m.session_started = false);
        }
        out
    }

    fn mark_session_started(&self, chat_id: &str) {
        if self.index.lock().get(chat_id).is_some_and(|m| !m.session_started) {
            let _ = self.update_meta(chat_id, |m| m.session_started = true);
        }
    }

    async fn finish_turn(&self, project_id: &str, chat_id: &str, msg_id: &str, o: Outcome) {
        let exists = self.index.lock().contains_key(chat_id);
        if exists {
            let keep = !(o.error.is_some() && o.text.trim().is_empty() && o.tools.is_empty() && o.cost_usd == 0.0);
            let assistant = ChatMessage::Assistant { id: msg_id.to_string(), ts: now(), text: o.text.clone(), tools: o.tools.clone(), cost_usd: o.cost_usd, stopped: o.stopped };
            let mut messages = vec![];
            if keep {
                let _ = self.append(chat_id, &assistant);
                messages.push(assistant);
            }
            if let Some(err) = &o.error {
                let m = ChatMessage::Error { id: new_message_id(), ts: now(), text: err.clone() };
                let _ = self.append(chat_id, &m);
                messages.push(m);
            }
            for m in &messages {
                self.emit_message(project_id, chat_id, m);
            }
            let meta = self.update_meta(chat_id, |m| {
                m.cost_usd += o.cost_usd;
                m.streaming = false;
                m.updated_at = now();
            });
            self.active.lock().remove(chat_id);
            if let Ok(meta) = meta {
                self.emit_chat(&meta);
            }
        } else {
            self.active.lock().remove(chat_id);
        }
        let mut done = json!({ "kind": "done", "messageId": msg_id, "stopped": o.stopped, "costUsd": o.cost_usd });
        if let Some(e) = &o.error {
            done["error"] = json!(e);
        }
        self.emit(project_id, chat_id, done);
    }

    // ------------------------------------------------------------ proposals

    /// Add a proposal card. With `chatAutoStart` it starts right away; a failed auto-start leaves it pending with `error` set.
    pub async fn add_proposal(self: &Arc<Self>, chat_id: &str, kind: ProposalKind, prompt: &str, workflow: Option<String>, target_run_id: Option<String>, reason: Option<String>) -> Result<Proposal> {
        let project_id = self.project_of(chat_id).ok_or_else(|| not_found("chat", chat_id))?;
        let proposal = Proposal {
            id: format!("p-{:08x}", rand::random::<u32>()),
            kind,
            prompt: prompt.trim().to_string(),
            workflow: workflow.filter(|w| !w.is_empty()),
            target_run_id,
            reason: reason.filter(|r| !r.trim().is_empty()),
            status: ProposalStatus::Pending,
            run_id: None,
            error: None,
        };
        let msg = ChatMessage::Proposal { id: new_message_id(), ts: now(), proposal: proposal.clone() };
        self.append(chat_id, &msg)?;
        let meta = self.update_meta(chat_id, |m| m.updated_at = now())?;
        self.emit_message(&project_id, chat_id, &msg);
        self.emit_chat(&meta);

        let auto = get_project(&project_id).map(|p| load_config(&p).chat_auto_start == Some(true)).unwrap_or(false);
        if !auto {
            return Ok(proposal);
        }
        match self.start_proposal(&project_id, chat_id, &proposal.id, None, None, None).await {
            Ok((ChatMessage::Proposal { proposal, .. }, _)) => Ok(proposal),
            Ok(_) => Ok(proposal),
            Err(e) => {
                let err = e.to_string();
                let m = self.mutate_proposal(chat_id, &proposal.id, |p| {
                    p.error = Some(err.clone());
                    Ok(())
                });
                match m {
                    Ok(ChatMessage::Proposal { proposal, .. }) => Ok(proposal),
                    _ => Ok(Proposal { error: Some(err), ..proposal }),
                }
            }
        }
    }

    /// Read-modify-write one proposal under the chat lock, then broadcast it.
    fn mutate_proposal(&self, chat_id: &str, proposal_id: &str, f: impl FnOnce(&mut Proposal) -> Result<()>) -> Result<ChatMessage> {
        let project_id = self.project_of(chat_id).ok_or_else(|| not_found("chat", chat_id))?;
        let lock = self.lock_for(chat_id);
        let updated = {
            let _g = lock.lock();
            let dir = self.dir(chat_id)?;
            let mut messages = read_messages(&dir);
            let msg = messages
                .iter_mut()
                .find(|m| matches!(m, ChatMessage::Proposal { proposal, .. } if proposal.id == proposal_id))
                .ok_or_else(|| not_found("proposal", proposal_id))?;
            if let ChatMessage::Proposal { proposal, .. } = msg {
                f(proposal)?;
            }
            let updated = msg.clone();
            rewrite_messages(&dir, &messages)?;
            updated
        };
        self.emit_message(&project_id, chat_id, &updated);
        Ok(updated)
    }

    fn find_proposal(&self, chat_id: &str, proposal_id: &str) -> Result<Proposal> {
        let dir = self.dir(chat_id)?;
        read_messages(&dir)
            .into_iter()
            .find_map(|m| match m {
                ChatMessage::Proposal { proposal, .. } if proposal.id == proposal_id => Some(proposal),
                _ => None,
            })
            .ok_or_else(|| not_found("proposal", proposal_id))
    }

    /// Start a pending proposal with the (possibly edited) prompt and workflow.
    pub async fn start_proposal(&self, project_id: &str, chat_id: &str, proposal_id: &str, prompt: Option<String>, workflow: Option<String>, model_override: Option<String>) -> Result<(ChatMessage, Run)> {
        self.meta(project_id, chat_id)?;
        if !self.starting.lock().insert(proposal_id.to_string()) {
            return Err(coded("CONFLICT", "this proposal is already starting"));
        }
        // Guard held: re-read the status so a finished start can't be repeated.
        let result = match self.find_proposal(chat_id, proposal_id).and_then(|p| transition(p.status, ProposalStatus::Started).map(|_| p)) {
            Ok(proposal) => self.do_start(project_id, chat_id, &proposal, prompt, workflow, model_override).await,
            Err(e) => Err(e),
        };
        self.starting.lock().remove(proposal_id);
        result
    }

    async fn do_start(&self, project_id: &str, chat_id: &str, proposal: &Proposal, prompt: Option<String>, workflow: Option<String>, model_override: Option<String>) -> Result<(ChatMessage, Run)> {
        let prompt = prompt.map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).unwrap_or_else(|| proposal.prompt.clone());
        let workflow = match proposal.kind {
            ProposalKind::Run => workflow.or_else(|| proposal.workflow.clone()).filter(|w| !w.is_empty()),
            ProposalKind::FollowUp => None,
        };
        let run = match proposal.kind {
            ProposalKind::Run => {
                let wf = workflow.clone().filter(|w| w != "auto");
                self.engine.create_run(project_id, &prompt, wf, model_override.filter(|m| !m.is_empty())).await?
            }
            ProposalKind::FollowUp => {
                let target = proposal.target_run_id.clone().ok_or_else(|| anyhow!("follow-up proposal has no target run"))?;
                self.engine.follow_up(&target, &prompt).await?
            }
        };
        let run_id = run.id.clone();
        let msg = self.mutate_proposal(chat_id, &proposal.id, |p| {
            p.status = transition(p.status, ProposalStatus::Started)?;
            p.prompt = prompt;
            if p.kind == ProposalKind::Run {
                p.workflow = workflow;
            }
            p.run_id = Some(run_id);
            p.error = None;
            Ok(())
        })?;
        Ok((msg, run))
    }

    pub fn dismiss_proposal(&self, project_id: &str, chat_id: &str, proposal_id: &str) -> Result<ChatMessage> {
        self.meta(project_id, chat_id)?;
        if self.starting.lock().contains(proposal_id) {
            return Err(coded("CONFLICT", "this proposal is starting"));
        }
        self.mutate_proposal(chat_id, proposal_id, |p| {
            p.status = transition(p.status, ProposalStatus::Dismissed)?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(resume: bool) -> Vec<String> {
        chat_args(&ChatArgs { model: "haiku", system_prompt: "SYS", session_id: "sid-1", resume, mcp_config: "{}", setting_sources: "project" })
    }

    fn pos(a: &[String], flag: &str) -> usize {
        a.iter().position(|x| x == flag).unwrap_or_else(|| panic!("missing {flag}"))
    }

    #[test]
    fn first_message_uses_session_id() {
        let a = args(false);
        assert_eq!(a[pos(&a, "--session-id") + 1], "sid-1");
        assert!(!a.contains(&"--resume".to_string()));
        assert!(!a.contains(&"--no-session-persistence".to_string()));
        assert!(a.contains(&"--include-partial-messages".to_string()));
        assert!(a.contains(&"--strict-mcp-config".to_string()));
        assert_eq!(a[pos(&a, "--tools") + 1], "Read,Glob,Grep");
        assert_eq!(a[pos(&a, "--model") + 1], "haiku");
        assert!(a[pos(&a, "--allowedTools") + 1].contains("mcp__shipyard__propose_follow_up"));
    }

    #[test]
    fn later_messages_resume() {
        let a = args(true);
        assert_eq!(a[pos(&a, "--resume") + 1], "sid-1");
        assert!(!a.contains(&"--session-id".to_string()));
        assert!(!a.contains(&"--no-session-persistence".to_string()));
    }

    #[test]
    fn titles_are_trimmed_and_clipped() {
        assert_eq!(derive_title("  hello \n  world  "), "hello world");
        let long = "x".repeat(200);
        assert_eq!(derive_title(&long).chars().count(), 60);
        let exact = "y".repeat(60);
        assert_eq!(derive_title(&exact), exact);
    }

    #[test]
    fn proposal_transitions() {
        use ProposalStatus::*;
        assert_eq!(transition(Pending, Started).unwrap(), Started);
        assert_eq!(transition(Pending, Dismissed).unwrap(), Dismissed);
        for from in [Started, Dismissed] {
            for to in [Started, Dismissed] {
                let e = transition(from, to).unwrap_err();
                assert_eq!(e.downcast_ref::<crate::error::Coded>().unwrap().code, "CONFLICT");
            }
        }
    }

    #[test]
    fn parses_stream_lines() {
        let cwd = Path::new("/p");
        let delta = r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hi"}}}"#;
        assert_eq!(parse_line(delta, cwd), vec![StreamItem::Text("Hi".into())]);
        let sub = r#"{"type":"stream_event","parent_tool_use_id":"t1","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hi"}}}"#;
        assert!(parse_line(sub, cwd).is_empty());
        let tool = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"/p/src/auth.ts"}}]}}"#;
        assert_eq!(parse_line(tool, cwd), vec![StreamItem::Tool { name: "Read".into(), arg: "src/auth.ts".into() }]);
        let init = r#"{"type":"system","subtype":"init","session_id":"s"}"#;
        assert_eq!(parse_line(init, cwd), vec![StreamItem::Init]);
        let ok = r#"{"type":"result","subtype":"success","is_error":false,"result":"done","total_cost_usd":0.0123}"#;
        assert_eq!(parse_line(ok, cwd), vec![StreamItem::Result { cost_usd: 0.0123, is_error: false, text: "done".into(), subtype: "success".into() }]);
        let bad = r#"{"type":"result","subtype":"success","is_error":true,"result":"boom","total_cost_usd":0.5}"#;
        assert!(matches!(&parse_line(bad, cwd)[..], [StreamItem::Result { is_error: true, .. }]));
        assert!(parse_line("not json", cwd).is_empty());
    }

    #[test]
    fn streaming_meta_loads_as_stopped() {
        let dir = std::env::temp_dir().join(format!("shipyard-chat-test-{:08x}", rand::random::<u32>()));
        let meta = ChatMeta {
            id: "c1".into(),
            project_id: "p".into(),
            title: "t".into(),
            title_set: true,
            created_at: now(),
            updated_at: now(),
            cost_usd: 0.0,
            session_id: uuid_v4(),
            session_started: true,
            streaming: true,
        };
        write_json(&dir.join("meta.json"), &meta).unwrap();
        let loaded = recover(&dir).unwrap();
        assert!(!loaded.streaming);
        let msgs = read_messages(&dir);
        assert!(matches!(&msgs[..], [ChatMessage::Assistant { stopped: true, text, .. }] if text.is_empty()));
        assert!(!read_json::<ChatMeta>(&dir.join("meta.json")).unwrap().streaming);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn uuid_has_v4_shape() {
        let u = uuid_v4();
        assert_eq!(u.len(), 36);
        assert_eq!(&u[14..15], "4");
    }

    #[test]
    fn mcp_config_points_at_chat() {
        let c: Value = serde_json::from_str(&mcp_config(4317, "c9")).unwrap();
        assert_eq!(c["mcpServers"]["shipyard"]["url"], "http://127.0.0.1:4317/mcp?chat=c9");
    }
}
