//! Pure run-page logic: wire types, session grouping, wording and gating rules (unit tested).
use crate::types::{Invocation, InvocationStatus, Run, RunStatus};
use crate::util::duration_at;
use chrono::{DateTime, Utc};
use gpui::{Pixels, px};
use serde::Deserialize;
use serde_json::Value;

/// A file the agents wrote (`GET /runs/:id/artifacts`).
#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ArtifactFile {
    /// File name.
    pub name: String,
    /// Size in bytes.
    #[serde(default)]
    pub size: u64,
}

/// One changed file of the run branch.
#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    /// Path in the repo.
    pub path: String,
    /// Added lines.
    #[serde(default)]
    pub added: u32,
    /// Removed lines.
    #[serde(default)]
    pub removed: u32,
    /// Binary file: no line counts.
    #[serde(default)]
    pub binary: bool,
}

/// `GET /runs/:id/diff`.
#[derive(Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct RunDiff {
    /// Changed files.
    #[serde(default)]
    pub files: Option<Vec<ChangedFile>>,
}

/// One orchestrator session and the agent calls it made.
#[derive(Debug)]
pub struct Session<'a> {
    /// The orchestrator's own invocation, if any.
    pub orchestrator: Option<&'a Invocation>,
    /// Agent calls made in this session.
    pub calls: Vec<&'a Invocation>,
    /// Number of the follow-up that started it.
    pub follow_up: Option<u32>,
}

/// Number in a `Follow-up N` label.
pub fn follow_up_number(label: &str) -> Option<u32> {
    let rest = label.strip_prefix("Follow-up ")?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    rest.parse().ok()
}

/// Group invocations into sessions: each orchestrator call opens one; calls before any orchestrator
/// (older runs) form a session without one.
pub fn sessions(invs: &[Invocation]) -> Vec<Session<'_>> {
    let mut out: Vec<Session> = Vec::new();
    for inv in invs {
        if inv.agent == "orchestrator" {
            out.push(Session {
                orchestrator: Some(inv),
                calls: Vec::new(),
                follow_up: follow_up_number(&inv.label),
            });
        } else {
            if out.is_empty() {
                out.push(Session {
                    orchestrator: None,
                    calls: Vec::new(),
                    follow_up: None,
                });
            }
            if let Some(last) = out.last_mut() {
                last.calls.push(inv);
            }
        }
    }
    out
}

/// Older runs stored the structured-output JSON as the summary; show its `summary` field instead.
pub fn readable(text: &str) -> String {
    if !text.trim_start().starts_with('{') {
        return text.to_string();
    }
    match serde_json::from_str::<Value>(text) {
        Ok(v) => match v.get("summary") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => String::new(),
            Some(other) => other.to_string(),
        },
        Err(_) => match text.find('}') {
            Some(i) => text[i + 1..].trim_start().to_string(),
            None => text.to_string(),
        },
    }
}

/// The summary as shown: whole when `full` or short, else cut at 420 characters with an ellipsis.
/// Returns the text and whether it is long enough to fold.
pub fn clip_summary(text: &str, full: bool) -> (String, bool) {
    let long = text.chars().count() > 420;
    if full || !long {
        return (text.to_string(), long);
    }
    let cut: String = text.chars().take(420).collect();
    (format!("{}…", cut.trim_end()), long)
}

/// " · no new step for 2m 3s" after a minute of silence; the bool marks "may be stuck" (over ten minutes).
pub fn quiet_note(since: &str, now: DateTime<Utc>) -> Option<(String, bool)> {
    let start = DateTime::parse_from_rfc3339(since)
        .ok()?
        .with_timezone(&Utc);
    let secs = (now - start).num_milliseconds() as f64 / 1000.0;
    if secs.is_nan() || secs < 60.0 {
        return None;
    }
    let long = secs > 600.0;
    let mut s = format!(" · no new step for {}", duration_at(Some(since), None, now));
    if long {
        s.push_str(" (it may be stuck: Stop, then Resume)");
    }
    Some((s, long))
}

/// Why the follow-up box is off, if it is.
pub fn follow_up_disabled(status: RunStatus) -> Option<&'static str> {
    match status {
        RunStatus::Running | RunStatus::Queued => {
            Some("Agents are working. You can send a follow-up when this run stops.")
        }
        _ => None,
    }
}

/// The run is stopped in a way Resume can continue.
pub fn can_resume(status: RunStatus) -> bool {
    matches!(
        status,
        RunStatus::Failed | RunStatus::Interrupted | RunStatus::Cancelled
    )
}

/// The run can be deleted (nothing is working on it).
pub fn can_delete(status: RunStatus) -> bool {
    !matches!(status, RunStatus::Running | RunStatus::Queued)
}

/// The agent currently running, other than the orchestrator (latest first).
pub fn current_agent(run: &Run) -> Option<&Invocation> {
    run.invocations
        .iter()
        .rev()
        .find(|i| i.status == InvocationStatus::Running && i.agent != "orchestrator")
}

/// Total added and removed lines.
pub fn diff_totals(files: &[ChangedFile]) -> (u32, u32) {
    files
        .iter()
        .fold((0, 0), |(a, r), f| (a + f.added, r + f.removed))
}

/// "3 files changed".
pub fn files_changed_text(n: usize) -> String {
    format!("{n} file{} changed", if n == 1 { "" } else { "s" })
}

/// The git message without its "...uncommitted changes: " lead-in.
pub fn dirty_files(message: &str) -> &str {
    const LEAD: &str = "uncommitted changes: ";
    message
        .find(LEAD)
        .map_or(message, |i| &message[i + LEAD.len()..])
}

/// `encodeURIComponent`: percent-encode everything but letters, digits and `-_.!~*'()`.
pub fn encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Artifact text as shown: JSON strings unwrapped, other JSON pretty-printed, plain text as is.
pub fn artifact_display(raw: &str) -> String {
    match serde_json::from_str::<Value>(raw) {
        Ok(Value::String(s)) => s,
        Ok(v) => serde_json::to_string_pretty(&v).unwrap_or_else(|_| raw.to_string()),
        Err(_) => raw.to_string(),
    }
}

/// Whether a scroll view is at (or within a few px of) its bottom. `offset_y` is GPUI's scroll offset
/// (0 at the top, negative further down) and `max_y` the largest scroll distance.
pub fn at_bottom(offset_y: Pixels, max_y: Pixels) -> bool {
    -offset_y >= max_y - px(4.0)
}
