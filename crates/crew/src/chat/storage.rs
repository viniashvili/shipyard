//! On-disk chat files: `messages.jsonl`, crash recovery and id generation.

use std::fs;
use std::io::Write;
use std::path::Path;

use anyhow::Result;

use super::types::{ChatMessage, ChatMeta};
use crate::fsutil;
use crate::paths::{now, read_json, write_json};

const MESSAGES_FILE: &str = "messages.jsonl";

pub(super) fn uuid_v4() -> String {
    let mut b: [u8; 16] = rand::random();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

pub(super) fn new_message_id() -> String {
    format!("m-{:08x}", rand::random::<u32>())
}

/// Every parseable line of the chat's `messages.jsonl`; bad lines are skipped.
pub(super) fn read_messages(dir: &Path) -> Vec<ChatMessage> {
    fs::read_to_string(dir.join(MESSAGES_FILE))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

pub(super) fn append_line(dir: &Path, msg: &ChatMessage) -> Result<()> {
    fsutil::ensure_dir(dir)?;
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(MESSAGES_FILE))?;
    writeln!(f, "{}", serde_json::to_string(msg)?)?;
    Ok(())
}

pub(super) fn rewrite_messages(dir: &Path, msgs: &[ChatMessage]) -> Result<()> {
    let body: String = msgs
        .iter()
        .filter_map(|m| serde_json::to_string(m).ok())
        .map(|l| l + "\n")
        .collect();
    fsutil::write_atomic(&dir.join(MESSAGES_FILE), body.as_bytes())
}

/// Read a chat directory; a chat that was streaming when the server died becomes stopped.
pub(super) fn recover(dir: &Path) -> Option<ChatMeta> {
    let mut meta: ChatMeta = read_json(&dir.join("meta.json"))?;
    if meta.streaming || meta.compacting {
        if meta.streaming {
            meta.streaming = false;
            let _ = append_line(
                dir,
                &ChatMessage::Assistant {
                    id: new_message_id(),
                    ts: now(),
                    text: String::new(),
                    tools: vec![],
                    stopped: true,
                },
            );
        }
        if meta.compacting {
            meta.compacting = false;
            let _ = append_line(
                dir,
                &ChatMessage::Error {
                    id: new_message_id(),
                    ts: now(),
                    text: "Compaction was interrupted by a server restart.".into(),
                },
            );
        }
        meta.updated_at = now();
        let _ = write_json(&dir.join("meta.json"), &meta);
    }
    Some(meta)
}
