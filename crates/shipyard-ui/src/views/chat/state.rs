//! Pure chat state: errors, list upserts, ordering, send gating and the streamed `Thread`.
use super::DRAFT_CHAT;
use crate::api::ApiError;
use crate::route::navigate;
use crate::state::AppState;
use crate::types::{ChatEvent, ChatMessage, ChatSummary, ProjectRow, Run, ToolUse};
use gpui::App;
use std::collections::HashSet;
use thiserror::Error;

// ---------------------------------------------------------------- pure state

/// Why a chat view call failed.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ChatError {
    /// The message was empty.
    #[error("nothing to send")]
    Empty,
    /// A reply or a compaction is running.
    #[error("the chat is busy")]
    Busy,
}

/// Newest first.
pub fn sort_chats(list: &mut [ChatSummary]) {
    list.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
}

/// Replace the chat with the same id or add it, keeping the list newest first.
pub fn upsert_chat(list: &mut Vec<ChatSummary>, c: ChatSummary) {
    match list.iter().position(|x| x.id == c.id) {
        Some(i) => list[i] = c,
        None => list.insert(0, c),
    }
    sort_chats(list);
}

/// Replace the message with the same id or append it.
pub fn upsert_message(list: &mut Vec<ChatMessage>, m: ChatMessage) {
    match list.iter().position(|x| x.id() == m.id()) {
        Some(i) => list[i] = m,
        None => list.push(m),
    }
}

/// Fold a live chat event into the list and the set of chats that are streaming.
pub fn apply_list_event(
    chats: &mut Vec<ChatSummary>,
    busy: &mut HashSet<String>,
    chat_id: &str,
    ev: &ChatEvent,
) {
    match ev {
        ChatEvent::Chat { chat } => {
            if chat.streaming {
                busy.insert(chat_id.to_string());
            } else {
                busy.remove(chat_id);
            }
            upsert_chat(chats, chat.clone());
        }
        ChatEvent::Start { .. } => {
            busy.insert(chat_id.to_string());
        }
        ChatEvent::Done { .. } => {
            busy.remove(chat_id);
        }
        ChatEvent::Text { .. } | ChatEvent::Tool { .. } | ChatEvent::Message { .. } => {}
    }
}

/// The chat a route segment selects: none for no segment or the draft marker.
pub fn selected_chat(segment: Option<&str>) -> Option<String> {
    segment
        .filter(|s| !s.is_empty() && *s != DRAFT_CHAT)
        .map(str::to_string)
}

/// Where "New chat" goes: a draft chat in `preferred`, else in the project with the latest run, else the
/// first project. `None` with no projects (the caller opens Add project).
pub fn new_chat_path(
    projects: &[ProjectRow],
    runs: &[Run],
    preferred: Option<&str>,
) -> Option<String> {
    let first = projects.first()?;
    let id = preferred
        .map(str::to_string)
        .or_else(|| {
            runs.iter()
                .find(|r| projects.iter().any(|p| p.id == r.project_id))
                .map(|r| r.project_id.clone())
        })
        .unwrap_or_else(|| first.id.clone());
    Some(format!("/projects/{id}/chat/{DRAFT_CHAT}"))
}

/// "New chat" entry point shared by the chat tab, buttons and the palette. Opens a draft chat; returns
/// false when there is no project (the caller opens Add project). Creates nothing.
pub fn new_chat(cx: &mut App, project_id: Option<&str>) -> bool {
    let state = AppState::global(cx);
    let path = {
        let s = state.read(cx);
        new_chat_path(&s.projects, &s.runs, project_id)
    };
    match path {
        Some(p) => {
            navigate(&p, cx);
            true
        }
        None => false,
    }
}

/// Whether a send goes ahead. Empty text and a busy chat never do.
pub fn send_gate(text: &str, streaming: bool, compacting: bool) -> Result<(), ChatError> {
    if text.trim().is_empty() {
        Err(ChatError::Empty)
    } else if streaming || compacting {
        Err(ChatError::Busy)
    } else {
        Ok(())
    }
}

/// The server rejected a send because a reply is already running.
pub fn is_busy_conflict(e: &ApiError) -> bool {
    let m = e.message.to_lowercase();
    e.code.as_deref() == Some("CONFLICT") || m.contains("already") || m.contains("streaming")
}

/// First `n` characters, with an ellipsis when cut.
pub fn shorten(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        let head: String = s.chars().take(n).collect();
        format!("{head}…")
    } else {
        s.to_string()
    }
}

/// The assistant's own tools read better as actions.
pub fn tool_label(name: &str) -> String {
    match name {
        "mcp__shipyard__propose_run" => "Proposed a run".into(),
        "mcp__shipyard__propose_follow_up" => "Proposed a follow-up".into(),
        "mcp__shipyard__list_runs" => "Looked at runs".into(),
        "mcp__shipyard__get_run" => "Read a run".into(),
        other => match other.strip_prefix("mcp__").and_then(|r| r.split_once("__")) {
            Some((_, rest)) => rest.to_string(),
            None => other.to_string(),
        },
    }
}

/// Summary line of a tool group: the single call, or `Label count · Label count`.
pub fn tool_group_label(tools: &[ToolUse]) -> String {
    if let [one] = tools {
        return if one.arg.is_empty() {
            tool_label(&one.name)
        } else {
            format!("{}: {}", tool_label(&one.name), shorten(&one.arg, 60))
        };
    }
    let mut counts: Vec<(String, usize)> = Vec::new();
    for t in tools {
        let l = tool_label(&t.name);
        match counts.iter_mut().find(|(n, _)| *n == l) {
            Some((_, c)) => *c += 1,
            None => counts.push((l, 1)),
        }
    }
    counts
        .iter()
        .map(|(n, c)| format!("{n} {c}"))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Indices of `messages` in display order. The assistant proposes runs mid-reply, so a proposal is stored
/// before the reply text it belongs to; each turn's proposals are shown after the assistant's reply.
pub fn in_turn_order(messages: &[ChatMessage]) -> Vec<usize> {
    let mut out = Vec::with_capacity(messages.len());
    let mut held: Vec<usize> = Vec::new();
    for (i, m) in messages.iter().enumerate() {
        match m {
            ChatMessage::Proposal { .. } => held.push(i),
            ChatMessage::Assistant { .. } => {
                out.push(i);
                out.append(&mut held);
            }
            _ => {
                out.append(&mut held);
                out.push(i);
            }
        }
    }
    out.append(&mut held);
    out
}

/// Text of the user message before index `idx`, for the Retry button of an error.
pub fn last_user_before(messages: &[ChatMessage], idx: usize) -> Option<&str> {
    messages[..idx].iter().rev().find_map(|m| match m {
        ChatMessage::User { text, .. } => Some(text.as_str()),
        _ => None,
    })
}

/// A compaction error is not retried by re-sending the last message.
pub fn is_compact_error(text: &str) -> bool {
    text.starts_with("Compact") || text.starts_with("Auto-compact")
}

/// The part of a DIRTY error that lists the uncommitted files.
pub fn dirty_files(msg: &str) -> String {
    match msg.find("only sees committed files: ") {
        Some(i) => msg[i + "only sees committed files: ".len()..].to_string(),
        None => msg.to_string(),
    }
}

/// A reply being streamed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    /// Message id.
    pub id: String,
    /// Text so far.
    pub text: String,
    /// Tool calls so far.
    pub tools: Vec<ToolUse>,
}

impl Draft {
    /// Anything to show yet.
    pub fn has_content(&self) -> bool {
        !self.text.is_empty() || !self.tools.is_empty()
    }
}

/// The messages of one chat plus the reply in flight.
#[derive(Clone, Debug, Default)]
pub struct Thread {
    /// Saved messages.
    pub messages: Vec<ChatMessage>,
    /// The reply being streamed.
    pub draft: Option<Draft>,
    /// A reply is running.
    pub streaming: bool,
    /// Stop was pressed.
    pub stopping: bool,
    /// Texts sent but not yet echoed back as messages.
    pub pending: Vec<String>,
}

impl Thread {
    /// Fold a live event for this chat. `Chat` (summary) events are the caller's business.
    pub fn apply(&mut self, ev: &ChatEvent) {
        match ev {
            ChatEvent::Start { message_id } => {
                self.streaming = true;
                self.draft = Some(Draft {
                    id: message_id.clone(),
                    ..Draft::default()
                });
            }
            ChatEvent::Text { message_id, delta } => {
                self.draft
                    .get_or_insert_with(|| Draft {
                        id: message_id.clone(),
                        ..Draft::default()
                    })
                    .text
                    .push_str(delta);
            }
            ChatEvent::Tool {
                message_id,
                name,
                arg,
            } => {
                self.streaming = true;
                let mut d = self.draft.take().unwrap_or_default();
                d.id = message_id.clone();
                d.tools.push(ToolUse {
                    name: name.clone(),
                    arg: arg.clone(),
                });
                self.draft = Some(d);
            }
            ChatEvent::Message { message } => {
                upsert_message(&mut self.messages, message.clone());
                match message {
                    ChatMessage::User { .. } => {
                        if !self.pending.is_empty() {
                            self.pending.remove(0);
                        }
                    }
                    ChatMessage::Assistant { .. } => self.draft = None,
                    _ => {}
                }
            }
            ChatEvent::Done { .. } => {
                self.draft = None;
                self.streaming = false;
                self.stopping = false;
            }
            ChatEvent::Chat { .. } => {}
        }
    }

    /// Nothing to show yet: a first-message prompt is offered.
    pub fn is_empty(&self, loaded: bool) -> bool {
        loaded && self.messages.is_empty() && self.pending.is_empty() && !self.streaming
    }

    /// "Reading the code…" line: streaming with nothing to show and no reply just ended.
    pub fn shows_waiting_line(&self) -> bool {
        self.streaming
            && !self.draft.as_ref().is_some_and(Draft::has_content)
            && !matches!(self.messages.last(), Some(ChatMessage::Assistant { .. }))
    }
}
