//! Persisted chat shapes (meta, messages, proposals) and their pure helpers.

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::coded;
use crate::paths::clip;
use crate::projects::get_project;
use crate::system_agents;

/// Title of a chat that has not been named yet.
pub const PLACEHOLDER_TITLE: &str = "New chat";
const MAX_TITLE: usize = 60;

/// `meta.json` of a chat.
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

/// One tool call shown under an assistant message.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ToolUse {
    pub name: String,
    pub arg: String,
}

/// What a proposal starts.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ProposalKind {
    Run,
    FollowUp,
}

/// Where a proposal is in its life.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ProposalStatus {
    Pending,
    Started,
    Dismissed,
}

/// A run the assistant suggests; nothing starts until the user presses Start.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    pub id: String,
    pub kind: ProposalKind,
    pub prompt: String,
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

/// One line of `messages.jsonl`.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ChatMessage {
    User {
        id: String,
        ts: String,
        text: String,
    },
    Assistant {
        id: String,
        ts: String,
        text: String,
        #[serde(default)]
        tools: Vec<ToolUse>,
        #[serde(default)]
        stopped: bool,
    },
    Error {
        id: String,
        ts: String,
        text: String,
    },
    Proposal {
        id: String,
        ts: String,
        proposal: Proposal,
    },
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
    /// The message id, whatever the variant.
    pub fn id(&self) -> &str {
        match self {
            ChatMessage::User { id, .. }
            | ChatMessage::Assistant { id, .. }
            | ChatMessage::Error { id, .. }
            | ChatMessage::Proposal { id, .. }
            | ChatMessage::Compacted { id, .. } => id,
        }
    }
}

/// First message → title: whitespace collapsed, at most 60 characters.
pub fn derive_title(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= MAX_TITLE {
        flat
    } else {
        clip(&flat, MAX_TITLE - 1)
    }
}

/// Proposal state machine: only a pending proposal can be started or dismissed.
pub fn transition(from: ProposalStatus, to: ProposalStatus) -> Result<ProposalStatus> {
    match (from, to) {
        (ProposalStatus::Pending, ProposalStatus::Started | ProposalStatus::Dismissed) => Ok(to),
        (ProposalStatus::Pending, ProposalStatus::Pending) => bail!("invalid proposal transition"),
        _ => Err(coded(
            "CONFLICT",
            "this proposal was already started or dismissed",
        )),
    }
}

/// The JSON the API and the live events send for a chat.
pub fn summary(m: &ChatMeta) -> Value {
    let project = get_project(&m.project_id).ok();
    json!({
        "model": m.model, "effectiveModel": system_agents::chat_model(project.as_ref(), m.model.as_deref()),
        "id": m.id, "projectId": m.project_id, "title": m.title, "createdAt": m.created_at,
        "updatedAt": m.updated_at, "streaming": m.streaming,
        "contextTokens": m.context_tokens, "contextWindow": m.context_window, "handoffAt": m.handoff_at, "compacting": m.compacting,
    })
}

pub(super) fn not_found(what: &str, id: &str) -> anyhow::Error {
    coded("NOT_FOUND", format!("unknown {what} {id}"))
}
