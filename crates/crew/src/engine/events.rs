//! Bookkeeping while a session runs: subagent calls recorded as invocations, and the run's current activity.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use super::{Engine, REPORT_MAX};
use crate::claude::{ActivityKind, SubagentEvent};
use crate::paths::{clip, now};
use crate::store::SharedRun;
use crate::types::*;

/// Agent tool call id → (invocation id, agent name).
pub(super) type CallIds = HashMap<String, (String, String)>;

impl Engine {
    /// Record a subagent call of the orchestrator as an invocation.
    pub(super) fn on_subagent(
        &self,
        run: &SharedRun,
        run_id: &str,
        models: &HashMap<String, String>,
        ids: &Mutex<CallIds>,
        ev: SubagentEvent,
    ) {
        match ev {
            SubagentEvent::Started { id, agent, label } => {
                if ids.lock().contains_key(&id) {
                    return;
                }
                let model = models
                    .get(&agent)
                    .cloned()
                    .unwrap_or_else(|| "inherit".into());
                let inv_id = self.update(run, |r| {
                    let inv_id = format!("{}-{}", slug(&agent), r.invocations.len() + 1);
                    r.invocations
                        .push(new_invocation(&inv_id, &agent, &model, None, &label));
                    inv_id
                });
                self.store.log(
                    run_id,
                    Some(&inv_id),
                    LogKind::Info,
                    format!("{agent} ({model}) started: {label}"),
                );
                ids.lock().insert(id, (inv_id, agent));
            }
            SubagentEvent::Activity { id, kind, text } => {
                let Some((inv_id, agent)) = ids.lock().get(&id).cloned() else {
                    return;
                };
                self.store.log(
                    run_id,
                    Some(&inv_id),
                    if kind == ActivityKind::Tool {
                        LogKind::Tool
                    } else {
                        LogKind::Text
                    },
                    text.clone(),
                );
                if kind == ActivityKind::Tool {
                    self.note_activity(run, &inv_id, &agent, &text);
                } else {
                    self.note_alive(run, &inv_id);
                }
            }
            SubagentEvent::Finished { id, ok, summary } => {
                let Some((inv_id, agent)) = ids.lock().get(&id).cloned() else {
                    return;
                };
                self.update(run, |r| {
                    if let Some(inv) = r.invocations.iter_mut().find(|i| i.id == inv_id) {
                        inv.status = if ok {
                            InvocationStatus::Done
                        } else {
                            InvocationStatus::Failed
                        };
                        inv.ended_at = Some(now());
                        inv.activity = None;
                        inv.summary = Some(clip(&summary, REPORT_MAX));
                    }
                });
                let (kind, text) = if ok {
                    (LogKind::Result, format!("{agent} finished"))
                } else {
                    (
                        LogKind::Error,
                        format!("{agent} failed: {}", clip(&summary, 300)),
                    )
                };
                self.store.log(run_id, Some(&inv_id), kind, text);
            }
        }
    }

    // ------------------------------------------------------------ activity

    /// The call said something (no tool call): it's alive. Saved with the next activity save.
    pub(super) fn note_alive(&self, run: &SharedRun, inv_id: &str) {
        if let Some(inv) = run.lock().invocations.iter_mut().find(|i| i.id == inv_id) {
            inv.activity_at = Some(now());
        }
    }

    pub(super) fn note_activity(&self, run: &SharedRun, inv_id: &str, name: &str, text: &str) {
        let mut guard = run.lock();
        guard.activity = Some(clip(&format!("{name} · {text}"), 120));
        if let Some(inv) = guard.invocations.iter_mut().find(|i| i.id == inv_id) {
            inv.activity = Some(clip(text, 120));
            inv.activity_at = Some(now());
        }
        let mut last = self.last_activity_save.lock();
        let due = last
            .get(&guard.id)
            .is_none_or(|t| t.elapsed() > Duration::from_secs(2));
        if due {
            last.insert(guard.id.clone(), Instant::now());
            let _ = self.store.save(&mut guard);
        }
    }
}

pub(super) fn new_invocation(
    id: &str,
    agent: &str,
    model: &str,
    effort: Option<String>,
    label: &str,
) -> Invocation {
    Invocation {
        id: id.into(),
        agent: agent.into(),
        model: model.into(),
        effort,
        label: label.into(),
        status: InvocationStatus::Running,
        started_at: now(),
        ended_at: None,
        summary: None,
        error: None,
        pid: None,
        activity: None,
        activity_at: None,
    }
}

pub(super) fn slug(s: &str) -> String {
    let out: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    if out.trim_matches('-').is_empty() {
        "agent".into()
    } else {
        out
    }
}
