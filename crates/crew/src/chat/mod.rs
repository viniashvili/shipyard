//! Project chats with the built-in assistant: persisted sessions, streamed claude turns and run proposals.
//!
//! Layout: `<project>/.orchestrator/chats/<chat-id>/{meta.json, messages.jsonl, handoff.md, logs/<msg-id>.jsonl}`.
//! Live updates go out on the store's broadcast channel as `{type:"chat", chatId, projectId, event}`.
//!
//! - `types`: persisted shapes. `storage`: messages file and crash recovery.
//! - `args`, `stream`: the claude command line and its stream-json output (no session state).
//! - `handoff`: handoff template. `manager`: index and CRUD. `turn`: one reply. `compact`, `proposals`.

mod args;
mod compact;
mod handoff;
mod manager;
mod proposals;
mod storage;
mod stream;
#[cfg(test)]
mod tests;
mod turn;
mod types;

pub use args::{ChatArgs, MCP_TOOLS, chat_args, mcp_config};
pub use compact::should_auto_compact;
pub use handoff::{
    HANDOFF_FILE, HANDOFF_HEADINGS, HANDOFF_INJECT_MAX, HANDOFF_PROMPT, HANDOFF_PUT_MAX,
    handoff_section, normalize_handoff,
};
pub use manager::ChatManager;
pub use stream::{DEFAULT_CONTEXT_WINDOW, StreamItem, context_window, parse_line, usage_tokens};
pub use types::{
    ChatMessage, ChatMeta, PLACEHOLDER_TITLE, Proposal, ProposalKind, ProposalStatus, ToolUse,
    derive_title, summary, transition,
};
