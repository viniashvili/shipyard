//! `ChatManager`: the in-memory index of chats, their locks and the CRUD around them.
//! Turns live in `turn.rs`, compaction in `compact.rs`, proposals in `proposals.rs`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::storage::{append_line, read_messages, recover, uuid_v4};
use super::types::{ChatMessage, ChatMeta, PLACEHOLDER_TITLE, derive_title, not_found, summary};
use crate::engine::Engine;
use crate::error::coded;
use crate::fsutil::asyncfs;
use crate::git;
use crate::paths::{now, project_orch_dir, write_json};
use crate::projects::{get_project, list_projects};
use crate::system_agents;
use crate::types::Project;

/// Owns every chat of every project and runs their turns.
pub struct ChatManager {
    pub(super) engine: Arc<Engine>,
    pub(super) port: u16,
    pub(super) index: Mutex<HashMap<String, ChatMeta>>,
    pub(super) dirs: Mutex<HashMap<String, PathBuf>>,
    pub(super) active: Mutex<HashMap<String, CancellationToken>>,
    pub(super) locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    pub(super) starting: Mutex<HashSet<String>>,
    /// Chats whose compaction is running. Claimed under the `active` lock, never the other way round.
    pub(super) compacting: Mutex<HashSet<String>>,
}

impl ChatManager {
    /// An empty manager; call [`ChatManager::load`] to index chats on disk.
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
            let Ok(entries) = fs::read_dir(project_orch_dir(&project.path).join("chats")) else {
                continue;
            };
            for entry in entries.flatten() {
                let dir = entry.path();
                if let Some(meta) = recover(&dir) {
                    self.dirs.lock().insert(meta.id.clone(), dir);
                    self.index.lock().insert(meta.id.clone(), meta);
                }
            }
        }
    }

    /// Run blocking file work off the async executor.
    pub(super) async fn blocking<T: Send + 'static>(
        self: &Arc<Self>,
        f: impl FnOnce(&ChatManager) -> T + Send + 'static,
    ) -> Result<T> {
        let this = self.clone();
        tokio::task::spawn_blocking(move || f(&this))
            .await
            .map_err(|e| anyhow!("blocking task failed: {e}"))
    }

    pub(super) async fn update_meta_async(
        self: &Arc<Self>,
        chat_id: &str,
        f: impl FnOnce(&mut ChatMeta) + Send + 'static,
    ) -> Result<ChatMeta> {
        let chat = chat_id.to_string();
        self.blocking(move |m| m.update_meta(&chat, f)).await?
    }

    pub(super) async fn append_async(
        self: &Arc<Self>,
        chat_id: &str,
        msg: &ChatMessage,
    ) -> Result<()> {
        let (chat, msg) = (chat_id.to_string(), msg.clone());
        self.blocking(move |m| m.append(&chat, &msg)).await?
    }

    pub(super) fn lock_for(&self, chat_id: &str) -> Arc<Mutex<()>> {
        self.locks
            .lock()
            .entry(chat_id.to_string())
            .or_default()
            .clone()
    }

    pub(super) fn dir(&self, chat_id: &str) -> Result<PathBuf> {
        self.dirs
            .lock()
            .get(chat_id)
            .cloned()
            .ok_or_else(|| not_found("chat", chat_id))
    }

    pub(super) fn emit(&self, meta_project: &str, chat_id: &str, event: Value) {
        let _ = self.engine.store.events.send(
            json!({ "type": "chat", "chatId": chat_id, "projectId": meta_project, "event": event })
                .to_string(),
        );
    }

    pub(super) fn emit_chat(&self, meta: &ChatMeta) {
        self.emit(
            &meta.project_id,
            &meta.id,
            json!({ "kind": "chat", "chat": summary(meta) }),
        );
    }

    pub(super) fn emit_message(&self, project_id: &str, chat_id: &str, msg: &ChatMessage) {
        self.emit(
            project_id,
            chat_id,
            json!({ "kind": "message", "message": msg }),
        );
    }

    /// The chat, checked against the project it must belong to.
    pub fn meta(&self, project_id: &str, chat_id: &str) -> Result<ChatMeta> {
        self.index
            .lock()
            .get(chat_id)
            .filter(|m| m.project_id == project_id)
            .cloned()
            .ok_or_else(|| not_found("chat", chat_id))
    }

    /// The project a chat belongs to.
    pub fn project_of(&self, chat_id: &str) -> Option<String> {
        self.index.lock().get(chat_id).map(|m| m.project_id.clone())
    }

    pub(super) fn update_meta(
        &self,
        chat_id: &str,
        f: impl FnOnce(&mut ChatMeta),
    ) -> Result<ChatMeta> {
        let lock = self.lock_for(chat_id);
        let _g = lock.lock();
        let dir = self.dir(chat_id)?;
        let meta = {
            let mut index = self.index.lock();
            let m = index
                .get_mut(chat_id)
                .ok_or_else(|| not_found("chat", chat_id))?;
            f(m);
            m.clone()
        };
        write_json(&dir.join("meta.json"), &meta)?;
        Ok(meta)
    }

    pub(super) fn append(&self, chat_id: &str, msg: &ChatMessage) -> Result<()> {
        let lock = self.lock_for(chat_id);
        let _g = lock.lock();
        append_line(&self.dir(chat_id)?, msg)
    }

    /// Every chat of every project.
    pub fn all(&self) -> Vec<ChatMeta> {
        self.index.lock().values().cloned().collect()
    }

    /// The chats of one project, most recently updated first.
    pub fn list(&self, project_id: &str) -> Vec<ChatMeta> {
        let mut chats: Vec<ChatMeta> = self
            .index
            .lock()
            .values()
            .filter(|m| m.project_id == project_id)
            .cloned()
            .collect();
        chats.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then(b.created_at.cmp(&a.created_at))
        });
        chats
    }

    /// `model` is an already validated alias (see `system_agents::normalize_chat_model`).
    pub async fn create(
        &self,
        project: &Project,
        title: Option<String>,
        model: Option<String>,
    ) -> Result<ChatMeta> {
        git::exclude_from_git(Path::new(&project.path), ".orchestrator/chats/").await?;
        let id = format!(
            "{}-{:04x}",
            chrono::Utc::now().format("%Y%m%d%H%M%S"),
            rand::random::<u16>()
        );
        let given = title
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());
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
        asyncfs::write_json(&dir.join("meta.json"), &meta).await?;
        self.dirs.lock().insert(id.clone(), dir);
        self.index.lock().insert(id, meta.clone());
        Ok(meta)
    }

    /// The chat and all its messages.
    pub fn get(&self, project_id: &str, chat_id: &str) -> Result<(ChatMeta, Vec<ChatMessage>)> {
        let meta = self.meta(project_id, chat_id)?;
        let lock = self.lock_for(chat_id);
        let _g = lock.lock();
        Ok((meta, read_messages(&self.dir(chat_id)?)))
    }

    /// Give the chat a user-chosen title.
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
    pub fn set_model(
        &self,
        project_id: &str,
        chat_id: &str,
        model: Option<String>,
    ) -> Result<ChatMeta> {
        self.meta(project_id, chat_id)?;
        let model = match model {
            None => None,
            Some(m) => Some(system_agents::normalize_chat_model(&m).ok_or_else(|| {
                coded(
                    "BAD_REQUEST",
                    "model must be one of opus, sonnet, haiku, or null",
                )
            })?),
        };
        let meta = self.update_meta(chat_id, |m| m.model = model)?;
        self.emit_chat(&meta);
        Ok(meta)
    }

    /// Cancel any reply and remove the chat from the index and from disk.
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

    /// Whether a turn holds the chat.
    pub fn is_streaming(&self, chat_id: &str) -> bool {
        self.active.lock().contains_key(chat_id)
    }
}

/// `get_project` off the async executor.
pub(super) async fn get_project_async(project_id: &str) -> Result<Project> {
    let id = project_id.to_string();
    tokio::task::spawn_blocking(move || get_project(&id))
        .await
        .map_err(|e| anyhow!("blocking task failed: {e}"))?
}
