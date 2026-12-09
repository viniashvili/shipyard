//! One chat turn: claim the chat, run claude, stream the reply to the UI, record the outcome.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, bail};
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio_util::sync::CancellationToken;

use super::args::{ChatArgs, chat_args, mcp_config};
use super::handoff::handoff_injection;
use super::manager::{ChatManager, get_project_async};
use super::storage::new_message_id;
use super::stream::{DEFAULT_CONTEXT_WINDOW, StreamItem, context_window, parse_line};
use super::types::{ChatMessage, ChatMeta, ToolUse, derive_title};
use crate::claude::{claude_bin, claude_command, track_child, untrack_child};
use crate::error::coded;
use crate::library::load_project_agents;
use crate::paths::{clip, now};
use crate::projects::{get_project, load_config};
use crate::system_agents;
use crate::types::Project;

/// What one claude invocation produced.
pub(super) struct Outcome {
    pub text: String,
    pub tools: Vec<ToolUse>,
    pub stopped: bool,
    pub error: Option<String>,
    /// Context tokens of the last API call of the turn, when the stream reported them.
    pub usage: Option<u64>,
    /// A `compact_boundary` event was seen.
    pub compacted: bool,
}

impl Outcome {
    pub fn new() -> Self {
        Outcome {
            text: String::new(),
            tools: vec![],
            stopped: false,
            error: None,
            usage: None,
            compacted: false,
        }
    }
}

struct ClaimGuard(Option<(Arc<ChatManager>, String)>);

impl Drop for ClaimGuard {
    fn drop(&mut self) {
        if let Some((m, chat)) = self.0.take() {
            m.active.lock().remove(&chat);
        }
    }
}

impl ChatManager {
    /// Add the user's message and start the reply in the background.
    pub async fn send_message(
        self: &Arc<Self>,
        project_id: &str,
        chat_id: &str,
        text: &str,
    ) -> Result<ChatMessage> {
        self.meta(project_id, chat_id)?;
        let text = text.trim();
        if text.is_empty() {
            bail!("message is empty");
        }
        let token = CancellationToken::new();
        {
            let mut active = self.active.lock();
            if self.compacting.lock().contains(chat_id) {
                return Err(coded(
                    "CONFLICT",
                    "The conversation is being compacted — send when it finishes",
                ));
            }
            if active.contains_key(chat_id) {
                return Err(coded(
                    "CONFLICT",
                    "the assistant is still replying — stop it or wait",
                ));
            }
            active.insert(chat_id.to_string(), token.clone());
        }
        // Frees the claim if this future is dropped before the turn task takes over.
        let mut claim = ClaimGuard(Some((self.clone(), chat_id.to_string())));
        self.auto_compact_if_due(project_id, chat_id).await;
        let msg = ChatMessage::User {
            id: new_message_id(),
            ts: now(),
            text: text.to_string(),
        };
        let prepared = {
            let (chat, msg, text) = (chat_id.to_string(), msg.clone(), text.to_string());
            self.blocking(move |m| {
                m.append(&chat, &msg)?;
                m.update_meta(&chat, |meta| {
                    if !meta.title_set {
                        meta.title = derive_title(&text);
                        meta.title_set = true;
                    }
                    meta.streaming = true;
                    meta.updated_at = now();
                })
            })
            .await
            .and_then(|r| r)
        };
        let meta = match prepared {
            Ok(m) => m,
            Err(e) => return Err(e),
        };
        self.emit_message(project_id, chat_id, &msg);
        self.emit_chat(&meta);
        let this = self.clone();
        let (chat, prompt) = (chat_id.to_string(), text.to_string());
        claim.0 = None;
        tokio::spawn(async move { this.run_turn(chat, prompt, token).await });
        Ok(msg)
    }

    pub(super) fn system_prompt(&self, project: &Project, meta: &ChatMeta) -> String {
        let base = system_agents::harbormaster().prompt;
        let config = load_config(project);
        let mut out = format!(
            "{base}\n\n# Chat context\n\nYou are in a chat with the user about the project \"{}\" (root: {}). Use the shipyard tools (list_runs, get_run, propose_run, propose_follow_up) to look at runs and to propose work; nothing starts until the user presses Start.\n\n",
            project.name, project.path
        );
        out.push_str("A run is led by an orchestrator that calls the project's agents as it sees fit. The project's agents:\n");
        let agents = load_project_agents(project);
        if agents.is_empty() {
            out.push_str("- none yet: the orchestrator uses a general-purpose agent\n");
        }
        for (name, a) in &agents {
            out.push_str(&format!("- {name}: {}\n", a.description.trim()));
        }
        if let Some(ctx) = config
            .context
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
        {
            out.push_str(&format!("\nProject notes:\n{ctx}\n"));
        }
        if let Some(section) = self
            .dir(&meta.id)
            .ok()
            .and_then(|d| handoff_injection(meta, &d))
        {
            out.push_str(&format!("\n{section}\n"));
        }
        out
    }

    /// The assistant's effort; `chat_args` drops it when the chat model does not support it.
    pub(super) fn effort_for() -> Option<String> {
        system_agents::harbormaster().effort
    }

    pub(super) fn model_for(project: &Project, meta: &ChatMeta) -> String {
        system_agents::chat_model(Some(project), meta.model.as_deref())
    }

    async fn run_turn(self: Arc<Self>, chat_id: String, text: String, token: CancellationToken) {
        let Some(meta) = self.index.lock().get(&chat_id).cloned() else {
            return;
        };
        let project_id = meta.project_id.clone();
        let msg_id = new_message_id();
        self.emit(
            &project_id,
            &chat_id,
            json!({ "kind": "start", "messageId": msg_id }),
        );

        let outcome = match get_project_async(&project_id).await {
            Ok(project) => {
                self.stream_turn(&project, &meta, &msg_id, &text, &token, false)
                    .await
            }
            Err(e) => Outcome {
                error: Some(e.to_string()),
                ..Outcome::new()
            },
        };
        self.finish_turn(&project_id, &chat_id, &msg_id, outcome)
            .await;
    }

    /// One claude invocation. `quiet` turns (handoff, /compact) emit nothing to the UI and never touch `session_started`.
    pub(super) async fn stream_turn(
        self: &Arc<Self>,
        project: &Project,
        meta: &ChatMeta,
        msg_id: &str,
        text: &str,
        token: &CancellationToken,
        quiet: bool,
    ) -> Outcome {
        let chat_id = meta.id.as_str();
        let cwd = PathBuf::from(&project.path);
        let mut out = Outcome::new();

        let prepared = {
            let (project, meta) = (project.clone(), meta.clone());
            self.blocking(move |m| {
                (
                    m.system_prompt(&project, &meta),
                    load_config(&project)
                        .setting_sources
                        .unwrap_or_else(|| "project".into()),
                    Self::model_for(&project, &meta),
                )
            })
            .await
        };
        let Ok((system_prompt, setting_sources, model)) = prepared else {
            out.error = Some("could not prepare the chat turn".into());
            return out;
        };
        let effort = Self::effort_for();
        let mcp = mcp_config(self.port, chat_id);
        let args = chat_args(&ChatArgs {
            model: &model,
            effort: effort.as_deref(),
            system_prompt: &system_prompt,
            session_id: &meta.session_id,
            resume: meta.session_started,
            mcp_config: &mcp,
            setting_sources: &setting_sources,
        });

        let log_dir = self.dir(chat_id).map(|d| d.join("logs")).ok();
        let mut log = match &log_dir {
            Some(d) => {
                let _ = tokio::fs::create_dir_all(d).await;
                tokio::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(d.join(format!("{msg_id}.jsonl")))
                    .await
                    .ok()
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
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                out.error = Some(format!("could not start {}: {e}", claude_bin()));
                return out;
            }
        };
        let pid = child.id().unwrap_or(0);
        track_child(pid);
        let Some(stdout) = child.stdout.take() else {
            let _ = child.start_kill();
            untrack_child(pid);
            out.error = Some("could not read the claude output".into());
            return out;
        };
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

        let mut lines = BufReader::new(stdout).lines();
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
                            StreamItem::Init if !quiet => self.mark_session_started(chat_id).await,
                            StreamItem::Init => {}
                            StreamItem::Usage(n) if from_result => result_usage = Some(n),
                            StreamItem::Usage(n) => out.usage = Some(n),
                            StreamItem::CompactBoundary => out.compacted = true,
                            StreamItem::Result { is_error, text, subtype } => {
                                if !quiet {
                                    self.mark_session_started(chat_id).await;
                                }
                                result = Some((is_error, text, subtype));
                            }
                        }
                    }
                }
            }
        }

        let status = if out.stopped {
            tokio::time::timeout(Duration::from_secs(1), child.wait())
                .await
                .ok()
                .and_then(|s| s.ok())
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
                    out.error = Some(if result_text.is_empty() {
                        subtype
                    } else {
                        clip(&result_text, 500)
                    });
                }
            }
            None if !out.stopped => {
                let code = status
                    .and_then(|s| s.code())
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "?".into());
                out.error = Some(format!(
                    "claude exited with code {code}: {}",
                    clip(stderr.trim(), 1000)
                ));
            }
            None => {}
        }
        if out.usage.is_none() {
            out.usage = result_usage;
        }
        if !quiet
            && out
                .error
                .as_deref()
                .is_some_and(|e| e.contains("No conversation found"))
        {
            let _ = self
                .update_meta_async(chat_id, |m| {
                    m.session_started = false;
                    m.context_tokens = None;
                })
                .await;
        }
        out
    }

    async fn mark_session_started(self: &Arc<Self>, chat_id: &str) {
        if self
            .index
            .lock()
            .get(chat_id)
            .is_some_and(|m| !m.session_started)
        {
            let _ = self
                .update_meta_async(chat_id, |m| m.session_started = true)
                .await;
        }
    }

    async fn finish_turn(
        self: &Arc<Self>,
        project_id: &str,
        chat_id: &str,
        msg_id: &str,
        o: Outcome,
    ) {
        let (stopped, error) = (o.stopped, o.error.clone());
        let (project, chat, msg) = (
            project_id.to_string(),
            chat_id.to_string(),
            msg_id.to_string(),
        );
        if self
            .blocking(move |m| m.record_outcome(&project, &chat, &msg, o))
            .await
            .is_err()
        {
            self.active.lock().remove(chat_id);
        }
        let mut done = json!({ "kind": "done", "messageId": msg_id, "stopped": stopped });
        if let Some(e) = &error {
            done["error"] = json!(e);
        }
        self.emit(project_id, chat_id, done);
    }

    /// Persist the reply and the usage, release the chat's turn claim and tell the UI.
    fn record_outcome(&self, project_id: &str, chat_id: &str, msg_id: &str, o: Outcome) {
        let exists = self.index.lock().contains_key(chat_id);
        if !exists {
            self.active.lock().remove(chat_id);
            return;
        }
        let keep = !(o.error.is_some() && o.text.trim().is_empty() && o.tools.is_empty());
        let assistant = ChatMessage::Assistant {
            id: msg_id.to_string(),
            ts: now(),
            text: o.text.clone(),
            tools: o.tools.clone(),
            stopped: o.stopped,
        };
        let mut messages = vec![];
        if keep {
            let _ = self.append(chat_id, &assistant);
            messages.push(assistant);
        }
        if let Some(err) = &o.error {
            let m = ChatMessage::Error {
                id: new_message_id(),
                ts: now(),
                text: err.clone(),
            };
            let _ = self.append(chat_id, &m);
            messages.push(m);
        }
        for m in &messages {
            self.emit_message(project_id, chat_id, m);
        }
        let meta_model = self.index.lock().get(chat_id).and_then(|m| m.model.clone());
        let window = get_project(project_id)
            .map(|p| context_window(&system_agents::chat_model(Some(&p), meta_model.as_deref())))
            .unwrap_or(DEFAULT_CONTEXT_WINDOW);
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
    }
}
