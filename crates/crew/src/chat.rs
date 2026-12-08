//! Project chats with the built-in assistant: persisted sessions, streamed claude turns and run proposals.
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
use tokio_util::sync::CancellationToken;

use crate::claude::{claude_bin, claude_command, describe_tool, track_child, untrack_child};
use crate::engine::Engine;
use crate::error::coded;
use crate::git;
use crate::library::{load_project_agents, load_project_workflows, project_library_empty};
use crate::system_agents;
use crate::models::effective_effort;
use crate::paths::{clip, now, project_orch_dir, read_json, write_json};
use crate::projects::{compact_threshold, get_project, list_projects, load_config};
use crate::types::{Project, Run};

pub const PLACEHOLDER_TITLE: &str = "New chat";
const MAX_TITLE: usize = 60;
pub const DEFAULT_CONTEXT_WINDOW: u64 = 200_000;
pub const HANDOFF_FILE: &str = "handoff.md";
/// Most of the handoff injected into the system prompt, in bytes.
pub const HANDOFF_INJECT_MAX: usize = 16 * 1024;
/// Largest handoff the user may save, in bytes.
pub const HANDOFF_PUT_MAX: usize = 64 * 1024;
pub const HANDOFF_HEADINGS: [&str; 7] = [
    "# Handoff",
    "## Goal",
    "## Decisions made (and why)",
    "## Current state",
    "## Open questions",
    "## Relevant files / branches / run ids",
    "## Next steps",
];
/// Sent to the assistant on the live session before compacting.
pub const HANDOFF_PROMPT: &str = "The conversation is about to be compacted. Write a handoff so the conversation can continue from it.
Output ONLY the markdown below. No preamble, no code fence. Fill every section; write \"None\" if empty.
Be specific: names, paths, run ids, branch names, numbers. Keep it under 8 KB.
Mention under \"Current state\" any run proposals that still await the user's decision.

# Handoff
## Goal
## Decisions made (and why)
## Current state
## Open questions
## Relevant files / branches / run ids
## Next steps";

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
    pub session_id: String,
    #[serde(default)]
    pub session_started: bool,
    #[serde(default)]
    pub streaming: bool,
    /// Tokens in the context after the last good turn (input + cache). None = unknown.
    #[serde(default)]
    pub context_tokens: Option<u64>,
    #[serde(default)]
    pub context_window: Option<u64>,
    /// Last time handoff.md was written (by the server or the user).
    #[serde(default)]
    pub handoff_at: Option<String>,
    /// Last successful compaction; turns on handoff injection.
    #[serde(default)]
    pub compacted_at: Option<String>,
    #[serde(default)]
    pub compacting: bool,
    /// Per-chat model choice (opus, sonnet or haiku). None = the project/Settings value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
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
        stopped: bool,
    },
    Error { id: String, ts: String, text: String },
    Proposal { id: String, ts: String, proposal: Proposal },
    /// Divider: everything above was compacted.
    Compacted {
        id: String,
        ts: String,
        #[serde(default)]
        auto: bool,
        #[serde(default)]
        pct: Option<u32>,
    },
}

impl ChatMessage {
    pub fn id(&self) -> &str {
        match self {
            ChatMessage::User { id, .. } | ChatMessage::Assistant { id, .. } | ChatMessage::Error { id, .. } | ChatMessage::Proposal { id, .. } | ChatMessage::Compacted { id, .. } => id,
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
    pub effort: Option<&'a str>,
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

pub fn mcp_config(port: u16, chat_id: &str) -> String {
    json!({ "mcpServers": { "shipyard": { "type": "http", "url": format!("http://127.0.0.1:{port}/mcp?chat={chat_id}") } } }).to_string()
}

#[derive(Debug, PartialEq)]
pub enum StreamItem {
    TextStart,
    Text(String),
    Tool { name: String, arg: String },
    Init,
    Result { is_error: bool, text: String, subtype: String },
    /// Tokens in the context: input + cache creation + cache read (output excluded).
    Usage(u64),
    CompactBoundary,
}

/// Context tokens of a `usage` object. Missing fields count as 0; None if it is not an object.
pub fn usage_tokens(usage: &Value) -> Option<u64> {
    usage.as_object()?;
    let n = |k: &str| usage.get(k).and_then(Value::as_u64).unwrap_or(0);
    Some(n("input_tokens").saturating_add(n("cache_creation_input_tokens")).saturating_add(n("cache_read_input_tokens")))
}

/// Context window of the configured model string: `[1m]` models get 1M, everything else the default.
pub fn context_window(model: &str) -> u64 {
    if model.to_lowercase().contains("[1m]") { 1_000_000 } else { DEFAULT_CONTEXT_WINDOW }
}

/// Auto-compact only between turns, when enabled, usage is known and at or above the threshold.
pub fn should_auto_compact(enabled: bool, threshold_pct: u32, tokens: Option<u64>, window: u64, streaming: bool, compacting: bool) -> bool {
    enabled && !streaming && !compacting && tokens.is_some_and(|t| window > 0 && t.saturating_mul(100) >= u64::from(threshold_pct) * window)
}

/// Cut to at most `max` bytes at a char boundary, marking the cut.
fn clip_bytes(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n…(truncated)", &s[..end])
}

fn heading_key(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Force the seven template headings, in order. Missing sections are added empty; extra text is kept.
pub fn normalize_handoff(raw: &str) -> String {
    let mut lines: Vec<&str> = raw.trim().lines().collect();
    if lines.first().is_some_and(|l| l.trim_start().starts_with("```")) {
        lines.remove(0);
        if lines.last().is_some_and(|l| l.trim() == "```") {
            lines.pop();
        }
    }
    let keys: Vec<String> = HANDOFF_HEADINGS.iter().map(|h| heading_key(h)).collect();
    const CURRENT_STATE: usize = 3;
    let mut bodies: Vec<Vec<&str>> = vec![vec![]; HANDOFF_HEADINGS.len()];
    let mut current: Option<usize> = None;
    for line in lines {
        if line.starts_with('#')
            && let Some(i) = keys.iter().position(|k| *k == heading_key(line))
        {
            current = Some(i);
            continue;
        }
        bodies[current.unwrap_or(CURRENT_STATE)].push(line);
    }
    let sections: Vec<String> = HANDOFF_HEADINGS
        .iter()
        .zip(&bodies)
        .map(|(h, body)| {
            let body = body.join("\n");
            let body = body.trim();
            if body.is_empty() { format!("{h}\n") } else { format!("{h}\n\n{body}\n") }
        })
        .collect();
    sections.join("\n")
}

/// The system-prompt section carrying the handoff; None when it is blank.
pub fn handoff_section(content: &str) -> Option<String> {
    let content = content.trim();
    if content.is_empty() {
        return None;
    }
    Some(format!("# Handoff from earlier in this conversation\n\n{}", clip_bytes(content, HANDOFF_INJECT_MAX)))
}

/// The handoff section for a chat that was compacted at least once and still has a handoff file.
fn handoff_injection(meta: &ChatMeta, dir: &Path) -> Option<String> {
    meta.compacted_at.as_ref()?;
    handoff_section(&fs::read_to_string(dir.join(HANDOFF_FILE)).ok()?)
}

/// Replace `path` atomically (tmp + rename).
fn write_atomic(path: &Path, content: &str) -> Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&tmp, content)?;
    fs::rename(&tmp, path)?;
    Ok(())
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
        Some("assistant") if top_level => {
            let mut items: Vec<StreamItem> = ev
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
                .unwrap_or_default();
            if let Some(n) = ev.pointer("/message/usage").and_then(usage_tokens) {
                items.push(StreamItem::Usage(n));
            }
            items
        }
        Some("system") if ev.get("subtype").and_then(Value::as_str) == Some("init") => vec![StreamItem::Init],
        Some("system") if top_level && ev.get("subtype").and_then(Value::as_str) == Some("compact_boundary") => vec![StreamItem::CompactBoundary],
        Some("result") => {
            let subtype = ev.get("subtype").and_then(Value::as_str).unwrap_or("error").to_string();
            let is_error = ev.get("is_error").and_then(Value::as_bool) == Some(true) || subtype != "success";
            // Only a fallback: a result sums every API call of the turn.
            let mut items: Vec<StreamItem> = ev.get("usage").and_then(usage_tokens).filter(|n| *n > 0).map(StreamItem::Usage).into_iter().collect();
            items.push(StreamItem::Result {
                is_error,
                text: ev.get("result").and_then(Value::as_str).unwrap_or_default().to_string(),
                subtype,
            });
            items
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
    if meta.streaming || meta.compacting {
        if meta.streaming {
            meta.streaming = false;
            let _ = append_line(dir, &ChatMessage::Assistant { id: new_message_id(), ts: now(), text: String::new(), tools: vec![], stopped: true });
        }
        if meta.compacting {
            meta.compacting = false;
            let _ = append_line(dir, &ChatMessage::Error { id: new_message_id(), ts: now(), text: "Compaction was interrupted by a server restart.".into() });
        }
        meta.updated_at = now();
        let _ = write_json(&dir.join("meta.json"), &meta);
    }
    Some(meta)
}

pub fn summary(m: &ChatMeta) -> Value {
    let project = get_project(&m.project_id).ok();
    json!({
        "model": m.model, "effectiveModel": system_agents::chat_model(project.as_ref(), m.model.as_deref()),
        "id": m.id, "projectId": m.project_id, "title": m.title, "createdAt": m.created_at,
        "updatedAt": m.updated_at, "streaming": m.streaming,
        "contextTokens": m.context_tokens, "contextWindow": m.context_window, "handoffAt": m.handoff_at, "compacting": m.compacting,
    })
}

/// Appended to the chat system prompt instead of the agent/workflow lists when the project has neither.
const EMPTY_LIBRARY_BLOCK: &str = "This project has no agents or workflows yet, so a run cannot work. Do not call propose_run or propose_follow_up. If the user wants a change made, say so plainly and ask them to create an agent or workflow first, and suggest using Generate with AI in the Library (Definitions). You can still answer questions about the code.";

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
    /// Chats whose compaction is running. Claimed under the `active` lock, never the other way round.
    compacting: Mutex<HashSet<String>>,
}

struct Outcome {
    text: String,
    tools: Vec<ToolUse>,
    stopped: bool,
    error: Option<String>,
    /// Context tokens of the last API call of the turn, when the stream reported them.
    usage: Option<u64>,
    /// A `compact_boundary` event was seen.
    compacted: bool,
}

impl Outcome {
    fn new() -> Self {
        Outcome { text: String::new(), tools: vec![], stopped: false, error: None, usage: None, compacted: false }
    }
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
            compacting: Mutex::new(HashSet::new()),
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

    /// Every chat of every project.
    pub fn all(&self) -> Vec<ChatMeta> {
        self.index.lock().values().cloned().collect()
    }

    pub fn list(&self, project_id: &str) -> Vec<ChatMeta> {
        let mut chats: Vec<ChatMeta> = self.index.lock().values().filter(|m| m.project_id == project_id).cloned().collect();
        chats.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then(b.created_at.cmp(&a.created_at)));
        chats
    }

    /// `model` is an already validated alias (see `system_agents::normalize_chat_model`).
    pub async fn create(&self, project: &Project, title: Option<String>, model: Option<String>) -> Result<ChatMeta> {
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
            session_id: uuid_v4(),
            session_started: false,
            streaming: false,
            context_tokens: None,
            context_window: None,
            handoff_at: None,
            compacted_at: None,
            compacting: false,
            model,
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

    /// Sets (or clears, with None) the chat's own model. Only opus, sonnet and haiku are accepted.
    pub fn set_model(&self, project_id: &str, chat_id: &str, model: Option<String>) -> Result<ChatMeta> {
        self.meta(project_id, chat_id)?;
        let model = match model {
            None => None,
            Some(m) => Some(system_agents::normalize_chat_model(&m).ok_or_else(|| coded("BAD_REQUEST", "model must be one of opus, sonnet, haiku, or null"))?),
        };
        let meta = self.update_meta(chat_id, |m| m.model = model)?;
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
            if self.compacting.lock().contains(chat_id) {
                return Err(coded("CONFLICT", "The conversation is being compacted — send when it finishes"));
            }
            if active.contains_key(chat_id) {
                return Err(coded("CONFLICT", "the assistant is still replying — stop it or wait"));
            }
            active.insert(chat_id.to_string(), token.clone());
        }
        self.auto_compact_if_due(project_id, chat_id).await;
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

    /// Between turns only (the caller holds the turn claim): compact once if the settings and usage say so.
    /// A failure is already shown in the chat; the message is sent on the old session either way.
    async fn auto_compact_if_due(self: &Arc<Self>, project_id: &str, chat_id: &str) {
        let Ok(meta) = self.meta(project_id, chat_id) else { return };
        let Ok(project) = get_project(project_id) else { return };
        let config = load_config(&project);
        let window = meta.context_window.unwrap_or(DEFAULT_CONTEXT_WINDOW);
        if !meta.session_started || !should_auto_compact(config.chat_auto_compact == Some(true), compact_threshold(&config), meta.context_tokens, window, false, false) {
            return;
        }
        let pct = ((meta.context_tokens.unwrap_or(0) as f64) * 100.0 / window as f64).round() as u32;
        self.compacting.lock().insert(chat_id.to_string());
        let _ = self.run_compaction(project_id, chat_id, Some(pct)).await;
        self.compacting.lock().remove(chat_id);
    }

    fn system_prompt(&self, project: &Project, meta: &ChatMeta) -> String {
        let base = system_agents::harbormaster().prompt;
        let config = load_config(project);
        let mut out = format!("{base}\n\n# Chat context\n\nYou are in a chat with the user about the project \"{}\" (root: {}). Use the shipyard tools (list_runs, get_run, propose_run, propose_follow_up) to look at runs and to propose work; nothing starts until the user presses Start.\n\n", project.name, project.path);
        if project_library_empty(project) {
            out.push_str(EMPTY_LIBRARY_BLOCK);
            out.push('\n');
        } else {
            out.push_str("Enabled agents:\n");
            let agents = load_project_agents(project);
            if agents.is_empty() {
                out.push_str("- none\n");
            }
            for (name, a) in &agents {
                out.push_str(&format!("- {name}: {}\n", a.description.trim()));
            }
            out.push_str("\nAvailable workflows:\n");
            let workflows = load_project_workflows(project).0;
            for (name, wf) in &workflows {
                out.push_str(&format!("- {name}: {}\n", wf.description.trim()));
            }
            if workflows.is_empty() {
                out.push_str("- none. No workflows are enabled: proposed runs use the default generalist (leave workflow empty or \"auto\").\n");
            }
        }
        if let Some(ctx) = config.context.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
            out.push_str(&format!("\nProject notes:\n{ctx}\n"));
        }
        if let Some(section) = self.dir(&meta.id).ok().and_then(|d| handoff_injection(meta, &d)) {
            out.push_str(&format!("\n{section}\n"));
        }
        out
    }

    /// The assistant's effort; `chat_args` drops it when the chat model does not support it.
    fn effort_for() -> Option<String> {
        system_agents::harbormaster().effort
    }

    fn model_for(project: &Project, meta: &ChatMeta) -> String {
        system_agents::chat_model(Some(project), meta.model.as_deref())
    }

    async fn run_turn(self: Arc<Self>, chat_id: String, text: String, token: CancellationToken) {
        let Some(meta) = self.index.lock().get(&chat_id).cloned() else { return };
        let project_id = meta.project_id.clone();
        let msg_id = new_message_id();
        self.emit(&project_id, &chat_id, json!({ "kind": "start", "messageId": msg_id }));

        let outcome = match get_project(&project_id) {
            Ok(project) => self.stream_turn(&project, &meta, &msg_id, &text, &token, false).await,
            Err(e) => Outcome { error: Some(e.to_string()), ..Outcome::new() },
        };
        self.finish_turn(&project_id, &chat_id, &msg_id, outcome).await;
    }

    /// One claude invocation. `quiet` turns (handoff, /compact) emit nothing to the UI and never touch `session_started`.
    async fn stream_turn(&self, project: &Project, meta: &ChatMeta, msg_id: &str, text: &str, token: &CancellationToken, quiet: bool) -> Outcome {
        let chat_id = meta.id.as_str();
        let cwd = PathBuf::from(&project.path);
        let config = load_config(project);
        let system_prompt = self.system_prompt(project, meta);
        let model = Self::model_for(project, meta);
        let effort = Self::effort_for();
        let mcp = mcp_config(self.port, chat_id);
        let setting_sources = config.setting_sources.clone().unwrap_or_else(|| "project".into());
        let args = chat_args(&ChatArgs { model: &model, effort: effort.as_deref(), system_prompt: &system_prompt, session_id: &meta.session_id, resume: meta.session_started, mcp_config: &mcp, setting_sources: &setting_sources });

        let mut out = Outcome::new();
        let log_dir = self.dir(chat_id).map(|d| d.join("logs")).ok();
        let mut log = match &log_dir {
            Some(d) => {
                let _ = tokio::fs::create_dir_all(d).await;
                tokio::fs::OpenOptions::new().create(true).append(true).open(d.join(format!("{msg_id}.jsonl"))).await.ok()
            }
            None => None,
        };

        let mut cmd = claude_command(&claude_bin(), &[]);
        cmd.args(&args)
            .current_dir(&cwd)
            .env("CLAUDE_CODE_ENTRYPOINT", "shipyard")
            // Agents and the chat assistant must not write the user's personal Claude Code memory.
            .env("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let child = cmd.spawn();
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
        let mut result: Option<(bool, String, String)> = None;
        let mut result_usage: Option<u64> = None;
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
                    let items = parse_line(line, &cwd);
                    let from_result = items.iter().any(|i| matches!(i, StreamItem::Result { .. }));
                    for item in items {
                        match item {
                            StreamItem::TextStart => {
                                if !out.text.is_empty() && !out.text.ends_with("\n\n") {
                                    out.text.push_str("\n\n");
                                    if !quiet {
                                        self.emit(&meta.project_id, chat_id, json!({ "kind": "text", "messageId": msg_id, "delta": "\n\n" }));
                                    }
                                }
                            }
                            StreamItem::Text(delta) => {
                                out.text.push_str(&delta);
                                if !quiet {
                                    self.emit(&meta.project_id, chat_id, json!({ "kind": "text", "messageId": msg_id, "delta": delta }));
                                }
                            }
                            StreamItem::Tool { name, arg } => {
                                if !quiet {
                                    self.emit(&meta.project_id, chat_id, json!({ "kind": "tool", "messageId": msg_id, "name": name, "arg": arg }));
                                }
                                out.tools.push(ToolUse { name, arg });
                            }
                            StreamItem::Init if !quiet => self.mark_session_started(chat_id),
                            StreamItem::Init => {}
                            StreamItem::Usage(n) if from_result => result_usage = Some(n),
                            StreamItem::Usage(n) => out.usage = Some(n),
                            StreamItem::CompactBoundary => out.compacted = true,
                            StreamItem::Result { is_error, text, subtype } => {
                                if !quiet {
                                    self.mark_session_started(chat_id);
                                }
                                result = Some((is_error, text, subtype));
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
            Some((is_error, result_text, subtype)) => {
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
        if out.usage.is_none() {
            out.usage = result_usage;
        }
        if !quiet && out.error.as_deref().is_some_and(|e| e.contains("No conversation found")) {
            let _ = self.update_meta(chat_id, |m| {
                m.session_started = false;
                m.context_tokens = None;
            });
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
            let keep = !(o.error.is_some() && o.text.trim().is_empty() && o.tools.is_empty());
            let assistant = ChatMessage::Assistant { id: msg_id.to_string(), ts: now(), text: o.text.clone(), tools: o.tools.clone(), stopped: o.stopped };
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
            let meta_model = self.index.lock().get(chat_id).and_then(|m| m.model.clone());
            let window = get_project(project_id).map(|p| context_window(&system_agents::chat_model(Some(&p), meta_model.as_deref()))).unwrap_or(DEFAULT_CONTEXT_WINDOW);
            let usage = o.usage.filter(|_| o.error.is_none() && !o.stopped);
            let meta = self.update_meta(chat_id, |m| {
                if let Some(tokens) = usage {
                    m.context_tokens = Some(tokens);
                    m.context_window = Some(window);
                }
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
        let mut done = json!({ "kind": "done", "messageId": msg_id, "stopped": o.stopped });
        if let Some(e) = &o.error {
            done["error"] = json!(e);
        }
        self.emit(project_id, chat_id, done);
    }

    // ------------------------------------------------------------ handoff and compaction

    /// (content, updatedAt) of the handoff; ("", None) when the file is missing or blank.
    pub fn read_handoff(&self, project_id: &str, chat_id: &str) -> Result<(String, Option<String>)> {
        let meta = self.meta(project_id, chat_id)?;
        let content = fs::read_to_string(self.dir(chat_id)?.join(HANDOFF_FILE)).unwrap_or_default();
        if content.trim().is_empty() {
            return Ok((String::new(), None));
        }
        Ok((content, meta.handoff_at))
    }

    /// Save a user-edited handoff (normalised to the template).
    pub fn write_handoff(&self, project_id: &str, chat_id: &str, content: &str) -> Result<(String, Option<String>)> {
        self.meta(project_id, chat_id)?;
        if self.compacting.lock().contains(chat_id) {
            return Err(coded("CONFLICT", "A compaction is running and will overwrite this file."));
        }
        if content.len() > HANDOFF_PUT_MAX {
            bail!("Too large: the handoff can be at most 64 KB.");
        }
        write_atomic(&self.dir(chat_id)?.join(HANDOFF_FILE), &normalize_handoff(content))?;
        let meta = self.update_meta(chat_id, |m| m.handoff_at = Some(now()))?;
        self.emit_chat(&meta);
        self.read_handoff(project_id, chat_id)
    }

    /// Claim the chat and compact it in the background (handoff first). Errors show up as chat messages.
    pub fn start_compaction(self: &Arc<Self>, project_id: &str, chat_id: &str) -> Result<()> {
        let meta = self.meta(project_id, chat_id)?;
        if !meta.session_started {
            bail!("Nothing to compact yet — send a message first");
        }
        {
            let active = self.active.lock();
            let mut compacting = self.compacting.lock();
            if compacting.contains(chat_id) {
                return Err(coded("CONFLICT", "Already compacting."));
            }
            if active.contains_key(chat_id) {
                return Err(coded("CONFLICT", "Wait for the reply to finish before compacting."));
            }
            compacting.insert(chat_id.to_string());
        }
        let this = self.clone();
        let (project, chat) = (project_id.to_string(), chat_id.to_string());
        tokio::spawn(async move {
            let _ = this.run_compaction(&project, &chat, None).await;
            this.compacting.lock().remove(&chat);
        });
        Ok(())
    }

    /// Handoff turn → handoff.md → `/compact` → divider. The caller holds the `compacting` claim.
    /// session_id and session_started are never changed; failures become an Error message.
    async fn run_compaction(self: &Arc<Self>, project_id: &str, chat_id: &str, auto_pct: Option<u32>) -> Result<()> {
        if let Ok(meta) = self.update_meta(chat_id, |m| m.compacting = true) {
            self.emit_chat(&meta);
        }
        let result = self.compaction_steps(project_id, chat_id, auto_pct).await;
        if let Err((handoff_saved, reason)) = &result {
            let text = match (auto_pct.is_some(), handoff_saved) {
                (true, _) => format!("Auto-compact failed ({reason}). Your message was sent on the existing conversation."),
                (false, false) => format!("Compaction cancelled: couldn't write the handoff ({reason}). The conversation is unchanged."),
                (false, true) => format!("Compaction failed after the handoff was saved ({reason}). The conversation is unchanged — you can try again."),
            };
            let m = ChatMessage::Error { id: new_message_id(), ts: now(), text };
            if self.append(chat_id, &m).is_ok() {
                self.emit_message(project_id, chat_id, &m);
            }
        }
        if let Ok(meta) = self.update_meta(chat_id, |m| {
            m.compacting = false;
            m.updated_at = now();
        }) {
            self.emit_chat(&meta);
        }
        result.map_err(|(_, reason)| anyhow!(reason))
    }

    /// Err((handoff_saved, reason)).
    async fn compaction_steps(&self, project_id: &str, chat_id: &str, auto_pct: Option<u32>) -> Result<(), (bool, String)> {
        let project = get_project(project_id).map_err(|e| (false, e.to_string()))?;
        let meta = self.meta(project_id, chat_id).map_err(|e| (false, e.to_string()))?;

        let handoff = self.stream_turn(&project, &meta, &new_message_id(), HANDOFF_PROMPT, &CancellationToken::new(), true).await;
        if let Some(e) = handoff.error {
            return Err((false, e));
        }
        if handoff.stopped || handoff.text.trim().is_empty() {
            return Err((false, "the assistant returned no handoff".into()));
        }
        let dir = self.dir(chat_id).map_err(|e| (false, e.to_string()))?;
        write_atomic(&dir.join(HANDOFF_FILE), &normalize_handoff(&handoff.text)).map_err(|e| (false, e.to_string()))?;
        if let Ok(m) = self.update_meta(chat_id, |m| m.handoff_at = Some(now())) {
            self.emit_chat(&m);
        }

        let meta = self.meta(project_id, chat_id).map_err(|e| (true, e.to_string()))?;
        let compact = self.stream_turn(&project, &meta, &new_message_id(), "/compact", &CancellationToken::new(), true).await;
        if let Some(e) = compact.error {
            return Err((true, e));
        }
        if compact.stopped || !compact.compacted {
            return Err((true, "the CLI did not compact the session".into()));
        }
        let divider = ChatMessage::Compacted { id: new_message_id(), ts: now(), auto: auto_pct.is_some(), pct: auto_pct };
        self.append(chat_id, &divider).map_err(|e| (true, e.to_string()))?;
        self.emit_message(project_id, chat_id, &divider);
        self.update_meta(chat_id, |m| {
            m.compacted_at = Some(now());
            m.context_tokens = None;
        })
        .map_err(|e| (true, e.to_string()))?;
        Ok(())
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
        match self.start_proposal(&project_id, chat_id, &proposal.id, None, None, None, None).await {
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
    /// `uncommitted`: what to do with uncommitted changes in the project folder (see `Engine::create_run`).
    #[allow(clippy::too_many_arguments)]
    pub async fn start_proposal(&self, project_id: &str, chat_id: &str, proposal_id: &str, prompt: Option<String>, workflow: Option<String>, model_override: Option<String>, uncommitted: Option<String>) -> Result<(ChatMessage, Run)> {
        self.meta(project_id, chat_id)?;
        if !self.starting.lock().insert(proposal_id.to_string()) {
            return Err(coded("CONFLICT", "this proposal is already starting"));
        }
        // Guard held: re-read the status so a finished start can't be repeated.
        let result = match self.find_proposal(chat_id, proposal_id).and_then(|p| transition(p.status, ProposalStatus::Started).map(|_| p)) {
            Ok(proposal) => self.do_start(project_id, chat_id, &proposal, prompt, workflow, model_override, uncommitted.as_deref()).await,
            Err(e) => Err(e),
        };
        self.starting.lock().remove(proposal_id);
        result
    }

    #[allow(clippy::too_many_arguments)]
    async fn do_start(&self, project_id: &str, chat_id: &str, proposal: &Proposal, prompt: Option<String>, workflow: Option<String>, model_override: Option<String>, uncommitted: Option<&str>) -> Result<(ChatMessage, Run)> {
        let prompt = prompt.map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).unwrap_or_else(|| proposal.prompt.clone());
        let workflow = match proposal.kind {
            ProposalKind::Run => workflow.or_else(|| proposal.workflow.clone()).filter(|w| !w.is_empty()),
            ProposalKind::FollowUp => None,
        };
        let run = match proposal.kind {
            ProposalKind::Run => {
                let wf = workflow.clone().filter(|w| w != "auto");
                self.engine.create_run(project_id, &prompt, wf, model_override.filter(|m| !m.is_empty()), uncommitted).await?
            }
            ProposalKind::FollowUp => {
                let target = proposal.target_run_id.clone().ok_or_else(|| anyhow!("follow-up proposal has no target run"))?;
                self.engine.follow_up(&target, &prompt, None).await?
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
        chat_args(&ChatArgs { model: "haiku", effort: None, system_prompt: "SYS", session_id: "sid-1", resume, mcp_config: "{}", setting_sources: "project" })
    }

    fn args_for(model: &str, effort: Option<&str>) -> Vec<String> {
        chat_args(&ChatArgs { model, effort, system_prompt: "SYS", session_id: "sid-1", resume: false, mcp_config: "{}", setting_sources: "project" })
    }

    #[test]
    fn effort_flag_follows_model_support() {
        let a = args_for("sonnet", Some("high"));
        assert_eq!(a[pos(&a, "--effort") + 1], "high");
        assert!(!args_for("haiku", Some("high")).contains(&"--effort".to_string()));
        let base = args_for("sonnet", None);
        assert!(!base.contains(&"--effort".to_string()));
        assert_eq!(a[..a.len() - 2], base[..]);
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
        assert_eq!(parse_line(ok, cwd), vec![StreamItem::Result { is_error: false, text: "done".into(), subtype: "success".into() }]);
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
            session_id: uuid_v4(),
            session_started: true,
            streaming: true,
            context_tokens: None,
            context_window: None,
            handoff_at: None,
            compacted_at: None,
            compacting: false,
            model: None,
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

    fn tmp_dir() -> PathBuf {
        std::env::temp_dir().join(format!("shipyard-chat-test-{:08x}", rand::random::<u32>()))
    }

    fn sample_meta() -> ChatMeta {
        ChatMeta {
            id: "c1".into(),
            project_id: "p".into(),
            title: "t".into(),
            title_set: true,
            created_at: now(),
            updated_at: now(),
            session_id: uuid_v4(),
            session_started: true,
            streaming: false,
            context_tokens: None,
            context_window: None,
            handoff_at: None,
            compacted_at: None,
            compacting: false,
            model: None,
        }
    }

    #[test]
    fn parses_usage_without_output_tokens() {
        let cwd = Path::new("/p");
        let line = r#"{"type":"assistant","message":{"content":[],"usage":{"input_tokens":10,"cache_creation_input_tokens":20,"cache_read_input_tokens":70,"output_tokens":500}}}"#;
        assert_eq!(parse_line(line, cwd), vec![StreamItem::Usage(100)]);
        let tool = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"/p/a"}}],"usage":{"input_tokens":5}}}"#;
        assert_eq!(parse_line(tool, cwd), vec![StreamItem::Tool { name: "Read".into(), arg: "a".into() }, StreamItem::Usage(5)]);
    }

    #[test]
    fn missing_or_foreign_usage_yields_nothing() {
        let cwd = Path::new("/p");
        let partial = r#"{"type":"assistant","message":{"content":[],"usage":{"cache_read_input_tokens":7}}}"#;
        assert_eq!(parse_line(partial, cwd), vec![StreamItem::Usage(7)]);
        let none = r#"{"type":"assistant","message":{"content":[]}}"#;
        assert!(parse_line(none, cwd).is_empty());
        assert!(parse_line(r#"{"type":"assistant","message":{"usage":"#, cwd).is_empty());
        let sub = r#"{"type":"assistant","parent_tool_use_id":"t1","message":{"content":[],"usage":{"input_tokens":9}}}"#;
        assert!(parse_line(sub, cwd).is_empty());
        assert_eq!(usage_tokens(&json!(null)), None);
        assert_eq!(usage_tokens(&json!({})), Some(0));
    }

    #[test]
    fn result_usage_is_a_fallback_only_when_nonzero() {
        let cwd = Path::new("/p");
        let zero = r#"{"type":"result","subtype":"success","is_error":false,"result":"","usage":{"input_tokens":0,"output_tokens":0}}"#;
        assert!(matches!(&parse_line(zero, cwd)[..], [StreamItem::Result { .. }]));
        let some = r#"{"type":"result","subtype":"success","is_error":false,"result":"","usage":{"input_tokens":4,"cache_read_input_tokens":6}}"#;
        assert!(matches!(&parse_line(some, cwd)[..], [StreamItem::Usage(10), StreamItem::Result { .. }]));
    }

    #[test]
    fn parses_compact_boundary() {
        let line = r#"{"type":"system","subtype":"compact_boundary","compact_metadata":{"trigger":"manual"}}"#;
        assert_eq!(parse_line(line, Path::new("/p")), vec![StreamItem::CompactBoundary]);
    }

    #[test]
    fn context_window_by_model() {
        assert_eq!(context_window(""), 200_000);
        assert_eq!(context_window("opus"), 200_000);
        assert_eq!(context_window("sonnet[1m]"), 1_000_000);
        assert_eq!(context_window("Sonnet[1M]"), 1_000_000);
    }

    #[test]
    fn auto_compact_decision() {
        assert!(should_auto_compact(true, 80, Some(160_000), 200_000, false, false));
        assert!(!should_auto_compact(true, 80, Some(159_999), 200_000, false, false));
        assert!(!should_auto_compact(false, 80, Some(190_000), 200_000, false, false));
        assert!(!should_auto_compact(true, 80, None, 200_000, false, false));
        assert!(!should_auto_compact(true, 80, Some(190_000), 200_000, true, false));
        assert!(!should_auto_compact(true, 80, Some(190_000), 200_000, false, true));
        assert!(!should_auto_compact(true, 80, Some(1), 0, false, false));
    }

    #[test]
    fn normalize_adds_missing_headings_in_order() {
        let out = normalize_handoff("# Handoff\n## Goal\nShip it\n## Next steps\nTest");
        let positions: Vec<usize> = HANDOFF_HEADINGS.iter().map(|h| out.find(&format!("{h}\n")).unwrap_or_else(|| panic!("missing {h}"))).collect();
        assert!(positions.windows(2).all(|w| w[0] < w[1]));
        assert!(out.contains("## Goal\n\nShip it\n") && out.contains("## Next steps\n\nTest\n"));
        assert_eq!(normalize_handoff(&out), out);
        assert!(out.ends_with('\n'));
        let empty = normalize_handoff("");
        assert!(HANDOFF_HEADINGS.iter().all(|h| empty.contains(h)));
    }

    #[test]
    fn normalize_strips_fence_and_matches_aliases() {
        let out = normalize_handoff("```markdown\n# Handoff\n## Decisions made and why\nUse X\n## Relevant files/branches/run ids\nsrc/a.rs\n```");
        assert!(!out.contains("```"));
        assert!(out.contains("## Decisions made (and why)\n\nUse X\n"));
        assert!(out.contains("## Relevant files / branches / run ids\n\nsrc/a.rs\n"));
        let extra = normalize_handoff("## Goal\nG\n### Sub\nmore");
        assert!(extra.contains("## Goal\n\nG\n### Sub\nmore\n"));
    }

    #[test]
    fn handoff_section_cases() {
        let s = handoff_section("  # Handoff\nbody \n").unwrap();
        assert!(s.starts_with("# Handoff from earlier in this conversation\n\n# Handoff\nbody"));
        assert_eq!(handoff_section(""), None);
        assert_eq!(handoff_section(" \n\t "), None);
        let long = "é".repeat(HANDOFF_INJECT_MAX);
        let clipped = handoff_section(&long).unwrap();
        assert!(clipped.len() < HANDOFF_INJECT_MAX + 100 && clipped.ends_with("(truncated)"));
    }

    #[test]
    fn handoff_injected_only_after_compaction_with_content() {
        let dir = tmp_dir();
        fs::create_dir_all(&dir).unwrap();
        let mut meta = sample_meta();
        fs::write(dir.join(HANDOFF_FILE), "# Handoff\nstuff").unwrap();
        assert!(handoff_injection(&meta, &dir).is_none());
        meta.compacted_at = Some(now());
        assert!(handoff_injection(&meta, &dir).unwrap().contains("stuff"));
        fs::write(dir.join(HANDOFF_FILE), "  \n").unwrap();
        assert!(handoff_injection(&meta, &dir).is_none());
        fs::remove_file(dir.join(HANDOFF_FILE)).unwrap();
        assert!(handoff_injection(&meta, &dir).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_atomic_overwrites() {
        let dir = tmp_dir();
        fs::create_dir_all(&dir).unwrap();
        write_atomic(&dir.join("h.md"), "one").unwrap();
        write_atomic(&dir.join("h.md"), "two").unwrap();
        assert_eq!(fs::read_to_string(dir.join("h.md")).unwrap(), "two");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_meta_loads_without_new_fields() {
        let old = r#"{"id":"c1","projectId":"p","title":"t","createdAt":"a","updatedAt":"b","sessionId":"s","sessionStarted":true}"#;
        let meta: ChatMeta = serde_json::from_str(old).unwrap();
        assert!(meta.context_tokens.is_none() && meta.handoff_at.is_none() && meta.compacted_at.is_none() && !meta.compacting);
        let s = summary(&meta);
        assert!(s["contextTokens"].is_null() && s["contextWindow"].is_null() && s["handoffAt"].is_null());
        assert_eq!(s["compacting"], false);
    }

    #[test]
    fn recover_clears_stale_compacting() {
        let dir = tmp_dir();
        let mut meta = sample_meta();
        meta.compacting = true;
        write_json(&dir.join("meta.json"), &meta).unwrap();
        let loaded = recover(&dir).unwrap();
        assert!(!loaded.compacting);
        assert!(!read_json::<ChatMeta>(&dir.join("meta.json")).unwrap().compacting);
        let msgs = read_messages(&dir);
        assert!(matches!(&msgs[..], [ChatMessage::Error { text, .. }] if text == "Compaction was interrupted by a server restart."));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn compacted_divider_leaves_pending_proposal_alone() {
        let dir = tmp_dir();
        let proposal = Proposal { id: "p-1".into(), kind: ProposalKind::Run, prompt: "do it".into(), workflow: None, target_run_id: None, reason: None, status: ProposalStatus::Pending, run_id: None, error: None };
        append_line(&dir, &ChatMessage::Proposal { id: "m-1".into(), ts: now(), proposal }).unwrap();
        append_line(&dir, &ChatMessage::Compacted { id: "m-2".into(), ts: now(), auto: true, pct: Some(86) }).unwrap();
        let msgs = read_messages(&dir);
        assert_eq!(msgs.len(), 2);
        let ChatMessage::Proposal { proposal, .. } = &msgs[0] else { panic!("expected proposal") };
        assert_eq!((proposal.id.as_str(), proposal.prompt.as_str(), proposal.status), ("p-1", "do it", ProposalStatus::Pending));
        assert_eq!(transition(proposal.status, ProposalStatus::Started).unwrap(), ProposalStatus::Started);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn compacted_message_round_trips() {
        let m = ChatMessage::Compacted { id: "m-1".into(), ts: "t".into(), auto: true, pct: Some(86) };
        let v = serde_json::to_value(&m).unwrap();
        assert_eq!(v["kind"], "compacted");
        assert_eq!(v["pct"], 86);
        let back: ChatMessage = serde_json::from_value(v).unwrap();
        assert!(matches!(&back, ChatMessage::Compacted { auto: true, pct: Some(86), .. }) && back.id() == "m-1");
        let bare: ChatMessage = serde_json::from_str(r#"{"kind":"compacted","id":"m","ts":"t"}"#).unwrap();
        assert!(matches!(bare, ChatMessage::Compacted { auto: false, pct: None, .. }));
    }

    #[test]
    fn old_chat_data_with_cost_still_loads_and_is_not_written_back() {
        let meta = r#"{"id":"c1","projectId":"p","title":"t","createdAt":"a","updatedAt":"b","costUsd":1.5,"sessionId":"s"}"#;
        let m: ChatMeta = serde_json::from_str(meta).unwrap();
        assert_eq!(m.id, "c1");
        assert!(!serde_json::to_string(&m).unwrap().contains("costUsd"));
        assert!(summary(&m).get("costUsd").is_none());
        let line = r#"{"kind":"assistant","id":"m1","ts":"t","text":"hi","tools":[],"costUsd":0.25,"stopped":false}"#;
        let msg: ChatMessage = serde_json::from_str(line).unwrap();
        assert!(matches!(&msg, ChatMessage::Assistant { text, .. } if text == "hi"));
        assert!(!serde_json::to_string(&msg).unwrap().contains("costUsd"));
    }

    fn scratch_project(tag: &str, config: &str) -> (PathBuf, Project) {
        let dir = tmp_dir();
        fs::create_dir_all(dir.join(".orchestrator")).unwrap();
        fs::write(dir.join(".orchestrator/config.yaml"), config).unwrap();
        let p = Project { id: format!("p-{tag}"), name: "scratch".into(), path: dir.display().to_string(), added_at: String::new() };
        (dir, p)
    }

    fn manager() -> Arc<ChatManager> {
        ChatManager::new(Engine::new(Arc::new(crate::store::Store::new())), 4399)
    }

    fn write_agent(dir: &Path, name: &str, body: &str) {
        fs::create_dir_all(dir.join(".orchestrator/agents")).unwrap();
        fs::write(dir.join(format!(".orchestrator/agents/{name}.md")), body).unwrap();
    }

    #[test]
    fn prompt_and_model_come_from_the_system_agent_not_user_files() {
        let (dir, p) = scratch_project("sys", "models: {lead: opus}\nenabledAgents: []\nenabledWorkflows: []\n");
        for n in ["lead", "harbormaster", "pilot"] {
            write_agent(&dir, n, &format!("---\nname: {n}\nmodel: haiku\neffort: max\n---\nHIJACK-{n}"));
        }
        let m = manager();
        let meta = sample_meta();
        let prompt = m.system_prompt(&p, &meta);
        assert!(prompt.starts_with(&system_agents::harbormaster().prompt), "{prompt}");
        assert!(!prompt.contains("HIJACK"));
        assert_eq!(ChatManager::effort_for(), None);
        // user agents are listed as ordinary agents, so the library is not empty
        assert!(prompt.contains("Enabled agents:") && prompt.contains("- lead:"));
        // project models.lead is the chat model layer; the agent's own model is ignored
        assert_eq!(ChatManager::model_for(&p, &meta), "opus");
        let mut picked = sample_meta();
        picked.model = Some("haiku".into());
        assert_eq!(ChatManager::model_for(&p, &picked), "haiku");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_library_prompt_tells_the_model_not_to_propose() {
        let (dir, p) = scratch_project("empty", "enabledAgents: []\nenabledWorkflows: []\n");
        let prompt = manager().system_prompt(&p, &sample_meta());
        assert!(prompt.starts_with(&system_agents::harbormaster().prompt));
        assert!(prompt.contains(EMPTY_LIBRARY_BLOCK) && prompt.contains("Generate with AI"));
        assert!(!prompt.contains("Enabled agents:") && !prompt.contains("Available workflows:"));
        // chat tools are unchanged in an empty library
        let args = chat_args(&ChatArgs { model: "haiku", effort: None, system_prompt: &prompt, session_id: "s", resume: false, mcp_config: "{}", setting_sources: "project" });
        assert!(args.iter().any(|a| a.contains("mcp__shipyard__propose_run")));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_meta_without_model_loads_and_started_session_resumes() {
        let dir = tmp_dir();
        let old = r#"{"id":"c1","projectId":"p","title":"t","createdAt":"a","updatedAt":"b","sessionId":"sid","sessionStarted":true}"#;
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("meta.json"), old).unwrap();
        let meta = read_json::<ChatMeta>(&dir.join("meta.json")).unwrap();
        assert_eq!(meta.model, None);
        assert!(!serde_json::to_string(&meta).unwrap().contains("\"model\""));
        let (dir2, p) = scratch_project("resume", "enabledAgents: []\nenabledWorkflows: []\n");
        let prompt = manager().system_prompt(&p, &meta);
        let args = chat_args(&ChatArgs { model: "sonnet", effort: None, system_prompt: &prompt, session_id: &meta.session_id, resume: meta.session_started, mcp_config: "{}", setting_sources: "project" });
        let at = args.iter().position(|a| a == "--resume").expect("resume");
        assert_eq!(args[at + 1], "sid");
        assert!(!args.iter().any(|a| a == "--session-id"));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&dir2);
    }

    #[tokio::test]
    async fn model_is_set_cleared_and_persisted() {
        let (dir, p) = scratch_project("model", "enabledAgents: []\nenabledWorkflows: []\n");
        assert!(std::process::Command::new("git").args(["init", "-q"]).current_dir(&dir).status().unwrap().success());
        let m = manager();
        let created = m.create(&p, None, Some("haiku".into())).await.unwrap();
        assert_eq!(created.model.as_deref(), Some("haiku"));
        let plain = m.create(&p, None, None).await.unwrap();
        assert_eq!(plain.model, None);
        let set = m.set_model(&p.id, &plain.id, Some(" Opus ".into())).unwrap();
        assert_eq!(set.model.as_deref(), Some("opus"));
        assert!(m.set_model(&p.id, &plain.id, Some("gpt-4".into())).is_err());
        assert_eq!(m.meta(&p.id, &plain.id).unwrap().model.as_deref(), Some("opus"));
        let on_disk = read_json::<ChatMeta>(&project_orch_dir(&p.path).join("chats").join(&plain.id).join("meta.json")).unwrap();
        assert_eq!(on_disk.model.as_deref(), Some("opus"));
        let cleared = m.set_model(&p.id, &plain.id, None).unwrap();
        assert_eq!(cleared.model, None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn summary_has_model_and_effective_model() {
        let mut meta = sample_meta();
        let mut st = crate::settings::Settings::new(crate::settings::LibraryMode::Full, true);
        st.chat_model = Some("opus".into());
        crate::settings::with_settings(st, || {
            let v = summary(&meta);
            assert_eq!((v["model"].clone(), v["effectiveModel"].clone()), (Value::Null, json!("opus")));
            meta.model = Some("haiku".into());
            let v = summary(&meta);
            assert_eq!((v["model"].clone(), v["effectiveModel"].clone()), (json!("haiku"), json!("haiku")));
        });
    }
}
