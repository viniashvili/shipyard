//! Run proposals the assistant puts in the chat, and the user's start/dismiss decisions.

use std::sync::Arc;

use anyhow::{Result, anyhow};

use super::manager::ChatManager;
use super::storage::{new_message_id, read_messages, rewrite_messages};
use super::types::{ChatMessage, Proposal, ProposalKind, ProposalStatus, not_found, transition};
use crate::error::coded;
use crate::paths::now;
use crate::projects::{get_project, load_config};
use crate::types::Run;

impl ChatManager {
    /// Add a proposal card. With `chatAutoStart` it starts right away; a failed auto-start leaves it pending with `error` set.
    pub async fn add_proposal(
        self: &Arc<Self>,
        chat_id: &str,
        kind: ProposalKind,
        prompt: &str,
        target_run_id: Option<String>,
        reason: Option<String>,
    ) -> Result<Proposal> {
        let project_id = self
            .project_of(chat_id)
            .ok_or_else(|| not_found("chat", chat_id))?;
        let proposal = Proposal {
            id: format!("p-{:08x}", rand::random::<u32>()),
            kind,
            prompt: prompt.trim().to_string(),
            target_run_id,
            reason: reason.filter(|r| !r.trim().is_empty()),
            status: ProposalStatus::Pending,
            run_id: None,
            error: None,
        };
        let msg = ChatMessage::Proposal {
            id: new_message_id(),
            ts: now(),
            proposal: proposal.clone(),
        };
        self.append_async(chat_id, &msg).await?;
        let meta = self
            .update_meta_async(chat_id, |m| m.updated_at = now())
            .await?;
        self.emit_message(&project_id, chat_id, &msg);
        self.emit_chat(&meta);

        let pid = project_id.clone();
        let auto = self
            .blocking(move |_| {
                get_project(&pid)
                    .map(|p| load_config(&p).chat_auto_start == Some(true))
                    .unwrap_or(false)
            })
            .await?;
        if !auto {
            return Ok(proposal);
        }
        match self
            .start_proposal(&project_id, chat_id, &proposal.id, None, None, None)
            .await
        {
            Ok((ChatMessage::Proposal { proposal, .. }, _)) => Ok(proposal),
            Ok(_) => Ok(proposal),
            Err(e) => {
                let err = e.to_string();
                let note = err.clone();
                let m = self
                    .mutate_proposal_async(chat_id, &proposal.id, move |p| {
                        p.error = Some(note);
                        Ok(())
                    })
                    .await;
                match m {
                    Ok(ChatMessage::Proposal { proposal, .. }) => Ok(proposal),
                    _ => Ok(Proposal {
                        error: Some(err),
                        ..proposal
                    }),
                }
            }
        }
    }

    /// Read-modify-write one proposal under the chat lock, then broadcast it.
    fn mutate_proposal(
        &self,
        chat_id: &str,
        proposal_id: &str,
        f: impl FnOnce(&mut Proposal) -> Result<()>,
    ) -> Result<ChatMessage> {
        let project_id = self
            .project_of(chat_id)
            .ok_or_else(|| not_found("chat", chat_id))?;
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

    async fn mutate_proposal_async(
        self: &Arc<Self>,
        chat_id: &str,
        proposal_id: &str,
        f: impl FnOnce(&mut Proposal) -> Result<()> + Send + 'static,
    ) -> Result<ChatMessage> {
        let (chat, id) = (chat_id.to_string(), proposal_id.to_string());
        self.blocking(move |m| m.mutate_proposal(&chat, &id, f))
            .await?
    }

    fn find_proposal(&self, chat_id: &str, proposal_id: &str) -> Result<Proposal> {
        let dir = self.dir(chat_id)?;
        read_messages(&dir)
            .into_iter()
            .find_map(|m| match m {
                ChatMessage::Proposal { proposal, .. } if proposal.id == proposal_id => {
                    Some(proposal)
                }
                _ => None,
            })
            .ok_or_else(|| not_found("proposal", proposal_id))
    }

    /// Start a pending proposal with the (possibly edited) prompt.
    /// `uncommitted`: what to do with uncommitted changes in the project folder (see `Engine::create_run`).
    pub async fn start_proposal(
        self: &Arc<Self>,
        project_id: &str,
        chat_id: &str,
        proposal_id: &str,
        prompt: Option<String>,
        model_override: Option<String>,
        uncommitted: Option<String>,
    ) -> Result<(ChatMessage, Run)> {
        self.meta(project_id, chat_id)?;
        if !self.starting.lock().insert(proposal_id.to_string()) {
            return Err(coded("CONFLICT", "this proposal is already starting"));
        }
        // Guard held: re-read the status so a finished start can't be repeated.
        let found = {
            let (chat, id) = (chat_id.to_string(), proposal_id.to_string());
            self.blocking(move |m| m.find_proposal(&chat, &id))
                .await
                .and_then(|r| r)
        };
        let result =
            match found.and_then(|p| transition(p.status, ProposalStatus::Started).map(|_| p)) {
                Ok(proposal) => {
                    self.do_start(
                        project_id,
                        chat_id,
                        &proposal,
                        prompt,
                        model_override,
                        uncommitted.as_deref(),
                    )
                    .await
                }
                Err(e) => Err(e),
            };
        self.starting.lock().remove(proposal_id);
        result
    }

    async fn do_start(
        self: &Arc<Self>,
        project_id: &str,
        chat_id: &str,
        proposal: &Proposal,
        prompt: Option<String>,
        model_override: Option<String>,
        uncommitted: Option<&str>,
    ) -> Result<(ChatMessage, Run)> {
        let prompt = prompt
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| proposal.prompt.clone());
        let run = match proposal.kind {
            ProposalKind::Run => {
                self.engine
                    .create_run(
                        project_id,
                        &prompt,
                        model_override.filter(|m| !m.is_empty()),
                        uncommitted,
                    )
                    .await?
            }
            ProposalKind::FollowUp => {
                let target = proposal
                    .target_run_id
                    .clone()
                    .ok_or_else(|| anyhow!("follow-up proposal has no target run"))?;
                self.engine.follow_up(&target, &prompt).await?
            }
        };
        let run_id = run.id.clone();
        let msg = self
            .mutate_proposal_async(chat_id, &proposal.id, move |p| {
                p.status = transition(p.status, ProposalStatus::Started)?;
                p.prompt = prompt;
                p.run_id = Some(run_id);
                p.error = None;
                Ok(())
            })
            .await?;
        Ok((msg, run))
    }

    /// Dismiss a pending proposal.
    pub fn dismiss_proposal(
        &self,
        project_id: &str,
        chat_id: &str,
        proposal_id: &str,
    ) -> Result<ChatMessage> {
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
