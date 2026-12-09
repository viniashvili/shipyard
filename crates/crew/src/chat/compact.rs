//! Handoff files and conversation compaction (handoff turn, then the CLI's `/compact`).

use std::fs;
use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use tokio_util::sync::CancellationToken;

use super::handoff::{HANDOFF_FILE, HANDOFF_PROMPT, HANDOFF_PUT_MAX, normalize_handoff};
use super::manager::{ChatManager, get_project_async};
use super::storage::new_message_id;
use super::stream::DEFAULT_CONTEXT_WINDOW;
use super::types::ChatMessage;
use crate::error::coded;
use crate::fsutil::{self, asyncfs};
use crate::paths::now;
use crate::projects::{compact_threshold, load_config};

/// Auto-compact only between turns, when enabled, usage is known and at or above the threshold.
pub fn should_auto_compact(
    enabled: bool,
    threshold_pct: u32,
    tokens: Option<u64>,
    window: u64,
    streaming: bool,
    compacting: bool,
) -> bool {
    enabled
        && !streaming
        && !compacting
        && tokens.is_some_and(|t| {
            window > 0 && t.saturating_mul(100) >= u64::from(threshold_pct) * window
        })
}

impl ChatManager {
    /// Between turns only (the caller holds the turn claim): compact once if the settings and usage say so.
    /// A failure is already shown in the chat; the message is sent on the old session either way.
    pub(super) async fn auto_compact_if_due(self: &Arc<Self>, project_id: &str, chat_id: &str) {
        let Ok(meta) = self.meta(project_id, chat_id) else {
            return;
        };
        let Ok(project) = get_project_async(project_id).await else {
            return;
        };
        let Ok(config) = self.blocking(move |_| load_config(&project)).await else {
            return;
        };
        let window = meta.context_window.unwrap_or(DEFAULT_CONTEXT_WINDOW);
        if !meta.session_started
            || !should_auto_compact(
                config.chat_auto_compact == Some(true),
                compact_threshold(&config),
                meta.context_tokens,
                window,
                false,
                false,
            )
        {
            return;
        }
        let pct =
            ((meta.context_tokens.unwrap_or(0) as f64) * 100.0 / window as f64).round() as u32;
        self.compacting.lock().insert(chat_id.to_string());
        let _ = self.run_compaction(project_id, chat_id, Some(pct)).await;
        self.compacting.lock().remove(chat_id);
    }

    /// (content, updatedAt) of the handoff; ("", None) when the file is missing or blank.
    pub fn read_handoff(
        &self,
        project_id: &str,
        chat_id: &str,
    ) -> Result<(String, Option<String>)> {
        let meta = self.meta(project_id, chat_id)?;
        let content = fs::read_to_string(self.dir(chat_id)?.join(HANDOFF_FILE)).unwrap_or_default();
        if content.trim().is_empty() {
            return Ok((String::new(), None));
        }
        Ok((content, meta.handoff_at))
    }

    /// Save a user-edited handoff (normalised to the template).
    pub fn write_handoff(
        &self,
        project_id: &str,
        chat_id: &str,
        content: &str,
    ) -> Result<(String, Option<String>)> {
        self.meta(project_id, chat_id)?;
        if self.compacting.lock().contains(chat_id) {
            return Err(coded(
                "CONFLICT",
                "A compaction is running and will overwrite this file.",
            ));
        }
        if content.len() > HANDOFF_PUT_MAX {
            bail!("Too large: the handoff can be at most 64 KB.");
        }
        fsutil::write_atomic(
            &self.dir(chat_id)?.join(HANDOFF_FILE),
            normalize_handoff(content).as_bytes(),
        )?;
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
                return Err(coded(
                    "CONFLICT",
                    "Wait for the reply to finish before compacting.",
                ));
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
    async fn run_compaction(
        self: &Arc<Self>,
        project_id: &str,
        chat_id: &str,
        auto_pct: Option<u32>,
    ) -> Result<()> {
        if let Ok(meta) = self
            .update_meta_async(chat_id, |m| m.compacting = true)
            .await
        {
            self.emit_chat(&meta);
        }
        let result = self.compaction_steps(project_id, chat_id, auto_pct).await;
        if let Err((handoff_saved, reason)) = &result {
            let text = match (auto_pct.is_some(), handoff_saved) {
                (true, _) => format!(
                    "Auto-compact failed ({reason}). Your message was sent on the existing conversation."
                ),
                (false, false) => format!(
                    "Compaction cancelled: couldn't write the handoff ({reason}). The conversation is unchanged."
                ),
                (false, true) => format!(
                    "Compaction failed after the handoff was saved ({reason}). The conversation is unchanged — you can try again."
                ),
            };
            let m = ChatMessage::Error {
                id: new_message_id(),
                ts: now(),
                text,
            };
            if self.append_async(chat_id, &m).await.is_ok() {
                self.emit_message(project_id, chat_id, &m);
            }
        }
        let done = self
            .update_meta_async(chat_id, |m| {
                m.compacting = false;
                m.updated_at = now();
            })
            .await;
        if let Ok(meta) = done {
            self.emit_chat(&meta);
        }
        result.map_err(|(_, reason)| anyhow!(reason))
    }

    /// Err((handoff_saved, reason)).
    async fn compaction_steps(
        self: &Arc<Self>,
        project_id: &str,
        chat_id: &str,
        auto_pct: Option<u32>,
    ) -> Result<(), (bool, String)> {
        let project = get_project_async(project_id)
            .await
            .map_err(|e| (false, e.to_string()))?;
        let meta = self
            .meta(project_id, chat_id)
            .map_err(|e| (false, e.to_string()))?;

        let handoff = self
            .stream_turn(
                &project,
                &meta,
                &new_message_id(),
                HANDOFF_PROMPT,
                &CancellationToken::new(),
                true,
            )
            .await;
        if let Some(e) = handoff.error {
            return Err((false, e));
        }
        if handoff.stopped || handoff.text.trim().is_empty() {
            return Err((false, "the assistant returned no handoff".into()));
        }
        let dir = self.dir(chat_id).map_err(|e| (false, e.to_string()))?;
        asyncfs::write_atomic(
            &dir.join(HANDOFF_FILE),
            normalize_handoff(&handoff.text).into_bytes(),
        )
        .await
        .map_err(|e| (false, e.to_string()))?;
        if let Ok(m) = self
            .update_meta_async(chat_id, |m| m.handoff_at = Some(now()))
            .await
        {
            self.emit_chat(&m);
        }

        let meta = self
            .meta(project_id, chat_id)
            .map_err(|e| (true, e.to_string()))?;
        let compact = self
            .stream_turn(
                &project,
                &meta,
                &new_message_id(),
                "/compact",
                &CancellationToken::new(),
                true,
            )
            .await;
        if let Some(e) = compact.error {
            return Err((true, e));
        }
        if compact.stopped || !compact.compacted {
            return Err((true, "the CLI did not compact the session".into()));
        }
        let divider = ChatMessage::Compacted {
            id: new_message_id(),
            ts: now(),
            auto: auto_pct.is_some(),
            pct: auto_pct,
        };
        self.append_async(chat_id, &divider)
            .await
            .map_err(|e| (true, e.to_string()))?;
        self.emit_message(project_id, chat_id, &divider);
        self.update_meta_async(chat_id, |m| {
            m.compacted_at = Some(now());
            m.context_tokens = None;
        })
        .await
        .map_err(|e| (true, e.to_string()))?;
        Ok(())
    }
}
