//! Run page: the prompt, each orchestrator session with its agents' calls, where the run stands,
//! changed files, merge and the follow-up box.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use gpui::prelude::*;
use gpui::{
    AnyElement, App, AppContext, Context, Div, Entity, FontWeight, HighlightStyle, IntoElement,
    Render, SharedString, StyledText, Transformation, WeakEntity, Window, div, percentage, px,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::project_defs::Load;
use super::run_card::{
    BlockKind, BtnKind, NoteKind, StatusKind, action_error, agent_icon, agent_label, block,
    block_head, btn, call_on, chip, hint, is_merged, note, shorten, status_badge, status_el,
    topbar,
};
use crate::api::{Client, Msg};
use crate::components::badge::{Action, ActionKind, ErrorNote, OnRun};
use crate::components::icons::{IconName, icon};
use crate::components::input::{TextArea, TextInput};
use crate::components::markdown::Markdown;
use crate::components::modal::Modal;
use crate::route::navigate;
use crate::state::{AppEvent, AppState};
use crate::theme::{Theme, with_alpha};
use crate::types::{Invocation, InvocationStatus, ProjectRow, Run, RunStatus};
use crate::util::{duration, duration_at, first_line, unfence};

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

/// Text with some parts in bold: `(text, bold)` segments.
fn rich(segments: &[(&str, bool)]) -> StyledText {
    let mut text = String::new();
    let mut bold = Vec::new();
    for (s, b) in segments {
        let start = text.len();
        text.push_str(s);
        if *b {
            bold.push((
                start..text.len(),
                HighlightStyle {
                    font_weight: Some(FontWeight::SEMIBOLD),
                    ..Default::default()
                },
            ));
        }
    }
    StyledText::new(text).with_highlights(bold)
}

/// What the render pass looks up once: the run's project and whether the reply box is empty.
struct Env {
    project: Option<ProjectRow>,
    follow_empty: bool,
}

impl Env {
    fn path(&self) -> String {
        self.project
            .as_ref()
            .map_or_else(|| "your project".to_string(), |p| p.path.clone())
    }
}

/// Artifact being read in the modal.
struct OpenFile {
    name: String,
    content: Option<String>,
}

/// Run page: timeline, log, composer.
pub struct RunView {
    /// Run id.
    pub id: String,
    state: Entity<AppState>,
    run: Load<Run>,
    artifacts: Vec<ArtifactFile>,
    diff: Option<Load<RunDiff>>,
    synced: String,
    toggled: HashMap<String, bool>,
    expanded: HashSet<String>,
    changes_open: bool,
    learned_open: bool,
    open_file: Option<OpenFile>,
    follow: Entity<TextArea>,
    busy: bool,
    stopping: bool,
    follow_err: Option<String>,
    action_err: Option<String>,
    dirty: Option<String>,
    commit_message: Entity<TextInput>,
    merge_note: Option<String>,
}

impl RunView {
    /// Build the view, load the run and follow its live updates.
    pub fn new(id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = AppState::global(cx);
        cx.subscribe(&state, |this, _, ev: &AppEvent, cx| {
            if let AppEvent::Msg(Msg::Run(r)) = ev
                && r.id == this.id
            {
                this.set_run(r.clone(), cx);
            }
        })
        .detach();
        cx.observe(&state, |_, _, cx| cx.notify()).detach();

        let this = cx.entity().downgrade();
        let follow = cx.new(|cx| {
            TextArea::new(window, cx)
                .rows(1)
                .placeholder("Ask for a change or something more…")
                .on_submit({
                    let this = this.clone();
                    move |_, _, cx| {
                        this.update(cx, |v, cx| v.send(cx)).ok();
                    }
                })
        });
        let placeholder = format!("Work in progress (saved before merging Shipyard run {id})");
        let commit_message = cx.new(|cx| TextInput::new(window, cx).placeholder(placeholder));

        let view = RunView {
            id: id.clone(),
            state,
            run: Load::Loading,
            artifacts: Vec::new(),
            diff: None,
            synced: String::new(),
            toggled: HashMap::new(),
            expanded: HashSet::new(),
            changes_open: false,
            learned_open: false,
            open_file: None,
            follow,
            busy: false,
            stopping: false,
            follow_err: None,
            action_err: None,
            dirty: None,
            commit_message,
            merge_note: None,
        };
        crate::api::fetch::<Run, _, _>(cx, format!("/runs/{id}"), |this, res, cx| match res {
            Ok(r) => this.set_run(r, cx),
            Err(e) => {
                this.run = Load::Failed(e.message);
                cx.notify();
            }
        });
        Self::tick_while_running(cx);
        view
    }

    /// Re-render every second while the run is working, so durations count up.
    fn tick_while_running(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = this.update(cx, |v, cx| {
                    if matches!(&v.run, Load::Ready(r) if r.status == RunStatus::Running) {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn set_run(&mut self, run: Run, cx: &mut Context<Self>) {
        if !matches!(run.status, RunStatus::Running | RunStatus::Queued) {
            self.stopping = false;
        }
        let placeholder = if run.status == RunStatus::AwaitingApproval {
            "Answer the question…"
        } else {
            "Ask for a change or something more…"
        };
        self.follow
            .update(cx, |t, _| t.placeholder = placeholder.into());
        let version = run.updated_at.clone();
        let wants_diff = run.status == RunStatus::Completed && !is_merged(&run);
        self.run = Load::Ready(run);
        if self.synced != version {
            self.synced = version;
            self.load_side_data(wants_diff, cx);
        }
        cx.notify();
    }

    fn load_side_data(&mut self, wants_diff: bool, cx: &mut Context<Self>) {
        let id = self.id.clone();
        crate::api::fetch::<Vec<ArtifactFile>, _, _>(
            cx,
            format!("/runs/{id}/artifacts"),
            |this, res, cx| {
                if let Ok(a) = res {
                    this.artifacts = a;
                    cx.notify();
                }
            },
        );
        if wants_diff {
            crate::api::fetch::<RunDiff, _, _>(cx, format!("/runs/{id}/diff"), |this, res, cx| {
                this.diff = Some(Load::from_result(res));
                cx.notify();
            });
        } else {
            self.diff = None;
        }
    }

    fn open_artifact(&mut self, name: String, cx: &mut Context<Self>) {
        let route = format!("/runs/{}/artifacts/{}", self.id, encode_component(&name));
        self.open_file = Some(OpenFile {
            name: name.clone(),
            content: None,
        });
        cx.notify();
        let client = cx.global::<Client>().clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_spawn(async move { client.text(&route) })
                .await;
            this.update(cx, move |v, cx| {
                if let Some(f) = v.open_file.as_mut().filter(|f| f.name == name) {
                    f.content = Some(match res {
                        Ok(raw) => artifact_display(&raw),
                        Err(e) => format!("Could not load: {}", e.message),
                    });
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn toggle_call(&mut self, id: String, cx: &mut Context<Self>) {
        let open = self.toggled.get(&id).copied().unwrap_or(true);
        self.toggled.insert(id, !open);
        cx.notify();
    }

    fn toggle_expanded(&mut self, id: String, cx: &mut Context<Self>) {
        if !self.expanded.remove(&id) {
            self.expanded.insert(id);
        }
        cx.notify();
    }

    fn is_working(&self) -> bool {
        matches!(&self.run, Load::Ready(r) if follow_up_disabled(r.status).is_some())
    }

    /// Send the follow-up message.
    fn send(&mut self, cx: &mut Context<Self>) {
        if self.is_working() || self.busy {
            return;
        }
        let message = self.follow.read(cx).value().trim().to_string();
        if message.is_empty() {
            return;
        }
        self.busy = true;
        self.follow_err = None;
        cx.notify();
        let this = cx.entity().downgrade();
        let id = self.id.clone();
        call_on(
            this,
            cx,
            "POST",
            format!("/runs/{id}/follow-up"),
            Some(json!({ "message": message })),
            |v, res, cx| {
                v.busy = false;
                match res {
                    Ok(_) => v.follow.update(cx, |t, cx| t.set_value("", cx)),
                    Err(e) => v.follow_err = Some(e.message),
                }
                cx.notify();
            },
        );
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        self.stopping = true;
        self.follow_err = None;
        cx.notify();
        let this = cx.entity().downgrade();
        let id = self.id.clone();
        call_on(
            this,
            cx,
            "POST",
            format!("/runs/{id}/cancel"),
            None,
            |v, res, cx| {
                if let Err(e) = res {
                    v.follow_err = Some(e.message);
                    v.stopping = false;
                }
                cx.notify();
            },
        );
    }

    /// Merge into the base branch; `uncommitted` says what to do with the project's own changes.
    fn merge(&mut self, uncommitted: Option<&'static str>, cx: &mut Context<Self>) {
        let body = match uncommitted {
            Some(how) => {
                let msg = self.commit_message.read(cx).value().trim().to_string();
                let mut b = json!({ "uncommitted": how });
                if !msg.is_empty() {
                    b["message"] = json!(msg);
                }
                b
            }
            None => json!({}),
        };
        let this = cx.entity().downgrade();
        let id = self.id.clone();
        call_on(
            this,
            cx,
            "POST",
            format!("/runs/{id}/merge"),
            Some(body),
            |v, res, cx| {
                match res {
                    Ok(val) => {
                        v.dirty = None;
                        v.action_err = None;
                        v.merge_note = val
                            .get("note")
                            .and_then(Value::as_str)
                            .filter(|n| !n.is_empty())
                            .map(str::to_string);
                    }
                    Err(e) if e.code.as_deref() == Some("DIRTY") => v.dirty = Some(e.message),
                    Err(e) => v.action_err = Some(e.message),
                }
                cx.notify();
            },
        );
    }

    /// An action button handler that POSTs `/runs/:id/<route>` and shows a failure under the header.
    fn post_action(this: WeakEntity<Self>, id: String, route: &'static str) -> OnRun {
        Rc::new(move |_, cx| {
            call_on(
                this.clone(),
                cx,
                "POST",
                format!("/runs/{id}/{route}"),
                None,
                |v, res, cx| {
                    v.action_err = res.err().map(|e| e.message);
                    cx.notify();
                },
            );
        })
    }

    // ------------------------------------------------------------ render pieces

    fn render_call(
        &self,
        t: &Theme,
        inv: &Invocation,
        this: &WeakEntity<Self>,
        now: DateTime<Utc>,
    ) -> Div {
        let running = inv.status == InvocationStatus::Running;
        let error = (inv.status != InvocationStatus::Done)
            .then(|| inv.error.as_deref().filter(|e| !e.is_empty()))
            .flatten();
        let summary = inv.summary.as_deref().filter(|s| !s.is_empty());
        let foldable = running || error.is_some() || summary.is_some();
        let open = self.toggled.get(&inv.id).copied().unwrap_or(true);

        let accent = match inv.status {
            InvocationStatus::Done => with_alpha(t.ok, 0.55),
            InvocationStatus::Running => t.warn,
            InvocationStatus::Failed | InvocationStatus::Cancelled => with_alpha(t.err, 0.55),
        };

        let mut head = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .min_w_0()
            .w_full()
            .py(px(2.0))
            .text_size(px(13.0));
        if foldable {
            let chev = icon(IconName::ChevronRight, 13.0).text_color(t.text_faint);
            head = head.child(if open {
                chev.with_transformation(Transformation::rotate(percentage(0.25)))
            } else {
                chev
            });
        }
        head = head
            .child(agent_icon(t, &inv.agent, false))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(agent_label(&inv.agent).to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(t.text_faint)
                    .child(inv.label.clone()),
            );
        if running || inv.status == InvocationStatus::Failed {
            head = head.child(status_el(
                t,
                StatusKind::from(inv.status),
                13.0,
                SharedString::from(format!("call-status-{}", inv.id)),
            ));
        }
        head = head.child(
            div()
                .text_color(t.text_faint)
                .text_size(px(12.0))
                .child(duration(Some(&inv.started_at), inv.ended_at.as_deref())),
        );

        let head: AnyElement = if foldable {
            let weak = this.clone();
            let key = inv.id.clone();
            head.id(SharedString::from(format!("call-head-{}", inv.id)))
                .cursor_pointer()
                .on_click(move |_, _, cx| {
                    let key = key.clone();
                    weak.update(cx, |v, cx| v.toggle_call(key, cx)).ok();
                })
                .into_any_element()
        } else {
            head.into_any_element()
        };

        let mut card = div()
            .relative()
            .flex()
            .flex_col()
            .overflow_hidden()
            .px(px(14.0))
            .py(px(10.0))
            .bg(t.tint_xs)
            .border_1()
            .border_color(t.border)
            .rounded(t.radius)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .w(px(3.0))
                    .bg(accent),
            )
            .child(head);

        if foldable && open {
            if running {
                let act = inv
                    .activity
                    .as_deref()
                    .map_or_else(|| "Thinking…".to_string(), shorten);
                let since = inv.activity_at.as_deref().unwrap_or(&inv.started_at);
                let quiet = quiet_note(since, now);
                card = card.child(
                    div()
                        .mt(px(6.0))
                        .text_size(px(12.5))
                        .text_color(t.warn_fg)
                        .child(act)
                        .children(quiet.map(|(text, long)| {
                            div()
                                .text_color(if long { t.warn_fg } else { t.text_faint })
                                .child(text)
                        })),
                );
            } else if let Some(e) = error {
                card = card.child(
                    div()
                        .mt(px(6.0))
                        .text_size(px(13.0))
                        .text_color(t.err_fg)
                        .child(e.lines().next().unwrap_or("").to_string()),
                );
            } else if let Some(s) = summary {
                card = card.child(self.render_summary(t, &inv.id, s, this));
            }
        }
        card
    }

    fn render_summary(
        &self,
        t: &Theme,
        id: &str,
        raw: &str,
        this: &WeakEntity<Self>,
    ) -> AnyElement {
        let text = readable(raw);
        if text.trim().is_empty() {
            return div().into_any_element();
        }
        let full = self.expanded.contains(id);
        let (shown, long) = clip_summary(&text, full);
        let weak = this.clone();
        let key = id.to_string();
        div()
            .mt(px(6.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .text_size(px(13.0))
            .text_color(t.text_dim)
            .child(Markdown::new(shown))
            .children(long.then(|| {
                div()
                    .id(SharedString::from(format!("more-{id}")))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .cursor_pointer()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.text_dim)
                    .hover(|s| s.text_color(t.text))
                    .on_click(move |_, _, cx| {
                        let key = key.clone();
                        weak.update(cx, |v, cx| v.toggle_expanded(key, cx)).ok();
                    })
                    .child(chevron(t, full))
                    .child(if full { "Show less" } else { "Show more" })
            }))
            .into_any_element()
    }

    fn bubble(t: &Theme, text: String, prompt: bool) -> Div {
        let b = div()
            .px(px(18.0))
            .py(px(12.0))
            .bg(t.tint)
            .border_1()
            .border_color(t.border)
            .rounded(t.radius)
            .text_size(t.font_size + px(0.5))
            .child(text);
        if prompt {
            b.w_full().mb(px(10.0))
        } else {
            b.self_start().max_w(gpui::relative(0.78))
        }
    }

    fn details_box(
        t: &Theme,
        id: &'static str,
        open: bool,
        summary: impl IntoElement,
        on_toggle: impl Fn(&mut App) + 'static,
        body: impl IntoElement,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .px(px(12.0))
            .py(px(8.0))
            .border_1()
            .border_color(t.border)
            .rounded(t.radius)
            .child(
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .cursor_pointer()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.text_dim)
                    .hover(|s| s.text_color(t.text))
                    .on_click(move |_, _, cx| on_toggle(cx))
                    .child(chevron(t, open))
                    .child(summary),
            )
            .children(open.then(|| div().mt(px(8.0)).child(body)))
    }

    fn render_changes(&self, t: &Theme, this: &WeakEntity<Self>) -> Div {
        let weak = this.clone();
        let title = match &self.diff {
            Some(Load::Ready(d)) => {
                format!("Changed files ({})", d.files.as_ref().map_or(0, Vec::len))
            }
            _ => "Changed files".to_string(),
        };
        let body: AnyElement = match &self.diff {
            Some(Load::Failed(e)) => ErrorNote::new(Some(e.clone())).into_any_element(),
            None | Some(Load::Loading) => hint(t, "Loading…").into_any_element(),
            Some(Load::Ready(d)) => {
                let files = d.files.as_deref().unwrap_or(&[]);
                if files.is_empty() {
                    hint(t, "No code changes on the run branch yet.").into_any_element()
                } else {
                    changed_files(t, files).into_any_element()
                }
            }
        };
        Self::details_box(
            t,
            "changes-toggle",
            self.changes_open,
            title,
            move |cx| {
                weak.update(cx, |v, cx| {
                    v.changes_open = !v.changes_open;
                    cx.notify();
                })
                .ok();
            },
            body,
        )
    }

    fn render_learned(&self, t: &Theme, run: &Run, this: &WeakEntity<Self>) -> Option<Div> {
        let n = run.learned.len() + run.guides.len();
        if n == 0 {
            return None;
        }
        let weak = this.clone();
        let items: Vec<AnyElement> = run
            .guides
            .iter()
            .map(|g| bullet(t, "How-to guide:", g))
            .chain(run.learned.iter().map(|l| {
                let who = l
                    .agent
                    .as_deref()
                    .map_or("Whole team".to_string(), |a| agent_label(a).to_string());
                bullet(t, &format!("{who}:"), &l.rule)
            }))
            .collect();
        let body = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(div().flex().flex_col().gap(px(4.0)).pl(px(6.0)).children(items))
            .child(hint(
                t,
                "Saved for this project already, so the next runs use it. It's written into the project's skills when you merge a run. See or remove lessons in the project's Team tab.",
            ));
        Some(Self::details_box(
            t,
            "learned-toggle",
            self.learned_open,
            div()
                .flex()
                .gap(px(6.0))
                .child("Learned for next runs")
                .child(div().text_color(t.text_faint).child(format!("· {n}"))),
            move |cx| {
                weak.update(cx, |v, cx| {
                    v.learned_open = !v.learned_open;
                    cx.notify();
                })
                .ok();
            },
            body,
        ))
    }

    fn render_follow_up(&self, t: &Theme, run: &Run, env: &Env, this: &WeakEntity<Self>) -> Div {
        let working = follow_up_disabled(run.status).is_some();
        let weak_send = this.clone();
        let weak_stop = this.clone();
        let empty = env.follow_empty;
        let action = if working {
            btn(t, BtnKind::Danger)
                .id("followup-stop")
                .child(if self.stopping {
                    status_el(t, StatusKind::Running, 13.0, "stop-spin")
                } else {
                    icon(IconName::Square, 13.0).into_any_element()
                })
                .child("Stop")
                .when(!self.stopping, |b| {
                    b.on_click(move |_, _, cx| {
                        weak_stop.update(cx, |v, cx| v.stop(cx)).ok();
                    })
                })
                .opacity(if self.stopping { 0.45 } else { 1.0 })
        } else {
            let disabled = self.busy || empty;
            btn(t, BtnKind::Light)
                .id("followup-send")
                .child(icon(IconName::ArrowUp, 14.0))
                .child("Send")
                .opacity(if disabled { 0.45 } else { 1.0 })
                .when(!disabled, |b| {
                    b.on_click(move |_, _, cx| {
                        weak_send.update(cx, |v, cx| v.send(cx)).ok();
                    })
                })
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .px(px(14.0))
                    .py(px(10.0))
                    .bg(t.surface)
                    .border_1()
                    .border_color(t.border)
                    .rounded(t.radius)
                    .text_size(px(15.0))
                    .child(self.follow.clone())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(div().flex_1())
                            .child(action),
                    ),
            )
            .children(self.follow_err.clone().map(|e| action_error(t, e)))
            .children(follow_up_disabled(run.status).map(|h| hint(t, h)))
    }

    fn render_timeline(&self, t: &Theme, run: &Run, env: &Env, this: &WeakEntity<Self>) -> Div {
        let now = Utc::now();
        let project = env
            .project
            .as_ref()
            .map(|p| SharedString::from(p.name.clone()));
        let groups = sessions(&run.invocations);
        let shown: HashSet<u32> = groups.iter().filter_map(|g| g.follow_up).collect();
        let pending: Vec<_> = run
            .follow_ups
            .iter()
            .filter(|f| !shown.contains(&f.n))
            .collect();
        let working = matches!(run.status, RunStatus::Running | RunStatus::Queued);
        let follow_bubble = |n: u32| {
            run.follow_ups
                .iter()
                .find(|f| f.n == n)
                .map(|f| Self::bubble(t, f.message.clone(), false))
        };

        let mut tl = div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .w_full()
            .max_w(px(920.0))
            .mx_auto()
            .pt(px(26.0))
            .px(px(24.0))
            .pb(px(80.0));

        tl = tl.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(px(12.0))
                .gap_y(px(6.0))
                .text_color(t.text_faint)
                .text_size(px(12.5))
                .child(status_badge(run))
                .children(project.map(|p| {
                    div()
                        .text_color(t.text_dim)
                        .font_weight(FontWeight::MEDIUM)
                        .child(p)
                }))
                .children((!run.branch.is_empty()).then(|| {
                    div()
                        .font_family(t.font_mono.clone())
                        .child(run.branch.clone())
                }))
                .child(duration(
                    Some(&run.created_at),
                    if working { None } else { Some(&run.updated_at) },
                )),
        );
        tl = tl.child(Self::bubble(t, unfence(&run.prompt), true));

        if !self.artifacts.is_empty() {
            let chips = self.artifacts.iter().map(|a| {
                let weak = this.clone();
                let name = a.name.clone();
                chip(t)
                    .id(SharedString::from(format!("artifact-{}", a.name)))
                    .child(icon(IconName::FileText, 13.0))
                    .child(a.name.clone())
                    .on_click(move |_, _, cx| {
                        let name = name.clone();
                        weak.update(cx, |v, cx| v.open_artifact(name, cx)).ok();
                    })
            });
            tl = tl.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.0))
                    .mt(px(-4.0))
                    .children(chips),
            );
        }

        for g in &groups {
            let mut col = div().flex().flex_col().gap(px(14.0));
            if let Some(b) = g.follow_up.and_then(follow_bubble) {
                col = col.child(b);
            }
            for c in &g.calls {
                col = col.child(self.render_call(t, c, this, now));
            }
            if let Some(o) = g.orchestrator {
                col = col.child(self.render_call(t, o, this, now));
            }
            tl = tl.child(col);
        }
        for f in pending {
            tl = tl.children(follow_bubble(f.n));
        }
        if working
            && !run
                .invocations
                .iter()
                .any(|i| i.status == InvocationStatus::Running)
        {
            tl = tl.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_color(t.text_faint)
                    .child(status_el(t, StatusKind::Running, 13.0, "timeline-working"))
                    .child("Working…"),
            );
        }

        if run.status == RunStatus::AwaitingApproval {
            tl = tl.child(
                block(t, BlockKind::Needs)
                    .child(block_head(
                        t,
                        BlockKind::Needs,
                        vec![
                            status_el(t, StatusKind::Paused, 18.0, "needs-icon"),
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Needs you")
                                .into_any_element(),
                        ],
                    ))
                    .child(
                        div()
                            .px(px(16.0))
                            .py(px(14.0))
                            .text_size(t.font_size + px(0.5))
                            .child("The orchestrator has a question (above). Answer it below to continue."),
                    ),
            );
        }
        if run.status == RunStatus::Completed {
            let merged = is_merged(run);
            let title = if merged {
                format!("Merged into {}", run.base_branch)
            } else {
                "Ready to merge".to_string()
            };
            let mut b = block(t, BlockKind::Plain).child(block_head(
                t,
                BlockKind::Plain,
                vec![
                    status_el(t, StatusKind::Done, 18.0, "done-icon"),
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title)
                        .into_any_element(),
                ],
            ));
            if !merged {
                b = b.child(
                    div()
                        .px(px(16.0))
                        .py(px(14.0))
                        .text_size(t.font_size + px(0.5))
                        .child(rich(&[
                            ("Look at the changes, then ", false),
                            ("Accept & merge", true),
                            (" at the top. Not right? Say what to change below.", false),
                        ])),
                );
            }
            tl = tl.child(b);
            if !merged {
                tl = tl.child(self.render_changes(t, this));
            }
        }
        if let Some(l) = self.render_learned(t, run, this) {
            tl = tl.child(l);
        }
        if matches!(
            run.status,
            RunStatus::Failed | RunStatus::Cancelled | RunStatus::Interrupted
        ) {
            let title = if run.status == RunStatus::Cancelled {
                "Stopped"
            } else {
                "Stopped with a problem"
            };
            let first = run
                .error
                .as_deref()
                .and_then(|e| e.lines().next())
                .filter(|l| !l.is_empty())
                .map(str::to_string);
            tl = tl.child(
                block(t, BlockKind::Bad)
                    .child(block_head(
                        t,
                        BlockKind::Bad,
                        vec![
                            status_el(t, StatusKind::Failed, 18.0, "bad-icon"),
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title)
                                .into_any_element(),
                        ],
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .px(px(16.0))
                            .py(px(14.0))
                            .children(
                                first.map(|e| div().text_size(t.font_size + px(0.5)).child(e)),
                            )
                            .child(hint(t, "").child(rich(&[
                                ("Press ", false),
                                ("Resume", true),
                                (
                                    " at the top to continue, or say below how to continue.",
                                    false,
                                ),
                            ]))),
                    ),
            );
        }
        tl.child(self.render_follow_up(t, run, env, this))
    }

    fn render_actions(
        &self,
        t: &Theme,
        run: &Run,
        env: &Env,
        this: &WeakEntity<Self>,
    ) -> Vec<AnyElement> {
        let mut actions: Vec<AnyElement> = Vec::new();
        let id = run.id.clone();
        actions.push(
            btn(t, BtnKind::Ghost)
                .id("run-crew")
                .child(icon(IconName::Orbit, 14.0))
                .child("Crew")
                .on_click({
                    let path = format!("/crew?run={id}");
                    move |_, _, cx| navigate(&path, cx)
                })
                .into_any_element(),
        );
        if can_resume(run.status) {
            actions.push(
                Action::new(Self::post_action(this.clone(), id.clone(), "resume"))
                    .id("run-resume")
                    .kind(ActionKind::Primary)
                    .child(icon(IconName::Play, 14.0))
                    .child("Resume")
                    .into_any_element(),
            );
        }
        if run.status == RunStatus::Completed && !is_merged(run) {
            let project_path = env.path();
            let weak = this.clone();
            actions.push(
                Action::new(Rc::new(move |_, cx| {
                    weak.update(cx, |v, cx| v.merge(None, cx)).ok();
                }))
                .id("run-merge")
                .kind(ActionKind::Primary)
                .confirm(format!(
                    "Merge {} into {} in {}?",
                    run.branch, run.base_branch, project_path
                ))
                .child(icon(IconName::Rocket, 14.0))
                .child("Accept & merge")
                .into_any_element(),
            );
        }
        if can_delete(run.status) {
            let weak = this.clone();
            let run_id = id.clone();
            let back = env
                .project
                .as_ref()
                .map_or_else(|| "/".to_string(), |p| format!("/projects/{}", p.id));
            actions.push(
                Action::new(Rc::new(move |_, cx| {
                    let back = back.clone();
                    call_on(
                        weak.clone(),
                        cx,
                        "DELETE",
                        format!("/runs/{run_id}"),
                        None,
                        move |v, res, cx| match res {
                            Ok(_) => navigate(&back, cx),
                            Err(e) => {
                                v.action_err = Some(e.message);
                                cx.notify();
                            }
                        },
                    );
                }))
                .id("run-delete")
                .kind(ActionKind::Ghost)
                .confirm("Delete this run with its worktree, branch and artifacts?")
                .destructive(true)
                .child(icon(IconName::Trash, 14.0))
                .into_any_element(),
            );
        }
        actions
    }

    fn render_dirty_modal(
        &self,
        t: &Theme,
        run: &Run,
        env: &Env,
        message: &str,
        this: &WeakEntity<Self>,
    ) -> Modal {
        let close = {
            let weak = this.clone();
            Rc::new(move |_: &mut Window, cx: &mut App| {
                weak.update(cx, |v, cx| {
                    v.dirty = None;
                    cx.notify();
                })
                .ok();
            })
        };
        let weak_stash = this.clone();
        let weak_commit = this.clone();
        let weak_cancel = this.clone();
        let footer = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(div().flex_1())
            .child(
                btn(t, BtnKind::Ghost)
                    .id("dirty-cancel")
                    .child("Cancel")
                    .on_click(move |_, _, cx| {
                        weak_cancel
                            .update(cx, |v, cx| {
                                v.dirty = None;
                                cx.notify();
                            })
                            .ok();
                    }),
            )
            .child(
                Action::new(Rc::new(move |_, cx| {
                    weak_stash
                        .update(cx, |v, cx| v.merge(Some("stash"), cx))
                        .ok();
                }))
                .id("dirty-stash")
                .child("Set aside, merge, restore"),
            )
            .child(
                Action::new(Rc::new(move |_, cx| {
                    weak_commit
                        .update(cx, |v, cx| v.merge(Some("commit"), cx))
                        .ok();
                }))
                .id("dirty-commit")
                .kind(ActionKind::Primary)
                .child("Commit them, then merge"),
            );
        let where_ = env.path();
        Modal::new("Your project has uncommitted changes", close)
            .footer(footer)
            .child(
                div().text_size(t.font_size + px(0.5)).child(rich(&[
                    ("Merging puts this task's changes into ", false),
                    (&run.base_branch, true),
                    (
                        &format!(
                            " in {where_}. Git won't merge on top of unsaved work, so decide what happens to it first."
                        ),
                        false,
                    ),
                ])),
            )
            .child(
                div()
                    .mt(px(6.0))
                    .text_color(t.text_dim)
                    .text_size(px(12.0))
                    .font_family(t.font_mono.clone())
                    .child(dirty_files(message).to_string()),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_color(t.text_dim)
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .child("Commit message"),
                    )
                    .child(self.commit_message.clone()),
            )
            .child(
                hint(t, "").child(rich(&[
                    ("Commit them", true),
                    (" saves your changes as a commit before the merge. ", false),
                    ("Set aside", true),
                    (
                        " stashes them, merges, then puts them back; if they clash with the merged work they stay safe in git stash.",
                        false,
                    ),
                ])),
            )
    }
}

/// A `Chevron` that points down when open.
fn chevron(t: &Theme, open: bool) -> impl IntoElement {
    let c = icon(IconName::ChevronRight, 13.0).text_color(t.text_faint);
    if open {
        c.with_transformation(Transformation::rotate(percentage(0.25)))
    } else {
        c
    }
}

fn bullet(t: &Theme, who: &str, what: &str) -> AnyElement {
    div()
        .flex()
        .gap(px(6.0))
        .text_size(px(13.0))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(who.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(t.text_dim)
                .child(what.to_string()),
        )
        .into_any_element()
}

fn changed_files(t: &Theme, files: &[ChangedFile]) -> Div {
    let (added, removed) = diff_totals(files);
    let mono = t.font_mono.clone();
    block(t, BlockKind::Plain)
        .children(files.iter().map(|f| {
            let row = div()
                .flex()
                .items_baseline()
                .gap(px(12.0))
                .px(px(14.0))
                .py(px(8.0))
                .border_b_1()
                .border_color(t.border)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_family(mono.clone())
                        .text_size(px(12.5))
                        .child(f.path.clone()),
                );
            if f.binary {
                row.child(
                    div()
                        .text_color(t.text_faint)
                        .text_size(px(12.0))
                        .child("binary"),
                )
            } else {
                row.child(
                    div()
                        .font_family(mono.clone())
                        .text_size(px(12.5))
                        .text_color(t.ok_fg)
                        .child(format!("+{}", f.added)),
                )
                .child(
                    div()
                        .font_family(mono.clone())
                        .text_size(px(12.5))
                        .text_color(t.err_fg)
                        .child(format!("−{}", f.removed)),
                )
            }
        }))
        .child(
            div()
                .flex()
                .gap(px(4.0))
                .px(px(14.0))
                .py(px(8.0))
                .text_color(t.text_dim)
                .text_size(px(12.5))
                .child(format!("{},", files_changed_text(files.len())))
                .child(
                    div()
                        .font_family(mono.clone())
                        .text_color(t.ok_fg)
                        .child(format!("+{added}")),
                )
                .child(
                    div()
                        .font_family(mono)
                        .text_color(t.err_fg)
                        .child(format!("−{removed}")),
                ),
        )
}

impl Render for RunView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let this = cx.entity().downgrade();

        let run = match &self.run {
            Load::Ready(r) => r.clone(),
            Load::Failed(e) => {
                return div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .child(topbar(&t, None, "Run", None, vec![]))
                    .child(div().p(t.pad_page).child(ErrorNote::new(Some(e.clone()))));
            }
            Load::Loading => {
                return div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .child(topbar(&t, None, "Run", None, vec![]))
                    .child(
                        div()
                            .p(t.pad_page)
                            .text_color(t.text_faint)
                            .child("Loading…"),
                    );
            }
        };

        let env = Env {
            project: self
                .state
                .read(cx)
                .projects
                .iter()
                .find(|p| p.id == run.project_id)
                .cloned(),
            follow_empty: self.follow.read(cx).value().trim().is_empty(),
        };

        let lead_icon = match current_agent(&run) {
            Some(inv) => agent_icon(&t, &inv.agent, false).into_any_element(),
            None => status_el(&t, StatusKind::of_run(&run), 17.0, "run-top-status"),
        };
        let bar = topbar(
            &t,
            Some(lead_icon),
            first_line(&run.prompt),
            None,
            self.render_actions(&t, &run, &env, &this),
        );

        let mut scroll = div()
            .id("run-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        if let Some(e) = self.action_err.clone() {
            scroll = scroll.child(
                div()
                    .max_w(px(920.0))
                    .mx_auto()
                    .px(px(24.0))
                    .pt(px(14.0))
                    .child(note(&t, NoteKind::Bad, e)),
            );
        }
        scroll = scroll.child(self.render_timeline(&t, &run, &env, &this));

        let mut root = div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .child(bar)
            .child(scroll);

        if let Some(file) = &self.open_file {
            let weak = this.clone();
            let close = Rc::new(move |_: &mut Window, cx: &mut App| {
                weak.update(cx, |v, cx| {
                    v.open_file = None;
                    cx.notify();
                })
                .ok();
            });
            let body: AnyElement = match &file.content {
                None => div()
                    .text_color(t.text_faint)
                    .child("Loading…")
                    .into_any_element(),
                Some(c) if file.name.ends_with(".md") => {
                    Markdown::new(c.clone()).into_any_element()
                }
                Some(c) => div()
                    .text_color(t.text_dim)
                    .text_size(px(12.0))
                    .font_family(t.font_mono.clone())
                    .child(c.clone())
                    .into_any_element(),
            };
            root = root.child(Modal::new(file.name.clone(), close).wide(true).child(body));
        }
        if let Some(msg) = self.dirty.clone() {
            root = root.child(self.render_dirty_modal(&t, &run, &env, &msg, &this));
        }
        if let Some(n) = self.merge_note.clone() {
            let weak = this.clone();
            let close: OnRun = Rc::new(move |_, cx| {
                weak.update(cx, |v, cx| {
                    v.merge_note = None;
                    cx.notify();
                })
                .ok();
            });
            let weak_ok = this.clone();
            root = root.child(
                Modal::new("Merged", close)
                    .footer(
                        div().flex().child(div().flex_1()).child(
                            btn(&t, BtnKind::Light)
                                .id("merged-ok")
                                .child("OK")
                                .on_click(move |_, _, cx| {
                                    weak_ok
                                        .update(cx, |v, cx| {
                                            v.merge_note = None;
                                            cx.notify();
                                        })
                                        .ok();
                                }),
                        ),
                    )
                    .child(div().text_size(t.font_size + px(0.5)).child(n)),
            );
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn inv(id: &str, agent: &str, label: &str, status: &str) -> Invocation {
        serde_json::from_value(json!({
            "id": id, "agent": agent, "model": "m", "label": label, "status": status,
            "startedAt": "2026-01-01T00:00:00Z"
        }))
        .expect("invocation")
    }

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s)
            .expect("ts")
            .with_timezone(&Utc)
    }

    #[test]
    fn follow_up_labels_are_numbered() {
        assert_eq!(follow_up_number("Follow-up 3"), Some(3));
        assert_eq!(follow_up_number("Follow-up "), None);
        assert_eq!(follow_up_number("Follow-up 3b"), None);
        assert_eq!(follow_up_number("Plan"), None);
    }

    #[test]
    fn sessions_group_calls_under_their_orchestrator() {
        let invs = vec![
            inv("a", "engineer", "old call", "done"),
            inv("o1", "orchestrator", "Plan", "done"),
            inv("b", "tester", "t", "done"),
            inv("c", "designer", "d", "done"),
            inv("o2", "orchestrator", "Follow-up 1", "running"),
            inv("e", "engineer", "e", "running"),
        ];
        let s = sessions(&invs);
        assert_eq!(s.len(), 3);
        assert!(s[0].orchestrator.is_none());
        assert_eq!(s[0].calls.len(), 1);
        assert_eq!(s[1].orchestrator.map(|i| i.id.as_str()), Some("o1"));
        assert_eq!(
            s[1].calls.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            ["b", "c"]
        );
        assert_eq!(s[1].follow_up, None);
        assert_eq!(s[2].follow_up, Some(1));
        assert!(sessions(&[]).is_empty());
    }

    #[test]
    fn readable_unwraps_structured_output() {
        assert_eq!(readable("plain text"), "plain text");
        assert_eq!(readable(r#"{"summary": "Did it", "x": 1}"#), "Did it");
        assert_eq!(readable(r#"{"x": 1}"#), "");
        assert_eq!(readable("{broken} the real text"), "the real text");
        assert_eq!(readable("{ no close"), "{ no close");
    }

    #[test]
    fn long_summaries_are_clipped_until_expanded() {
        let short = "a".repeat(420);
        assert_eq!(clip_summary(&short, false), (short.clone(), false));
        let long = format!("{} tail", "b".repeat(420));
        let (clipped, is_long) = clip_summary(&long, false);
        assert!(is_long);
        assert!(clipped.ends_with('…'));
        assert_eq!(clipped.chars().count(), 421);
        assert_eq!(clip_summary(&long, true), (long.clone(), true));
    }

    #[test]
    fn quiet_note_appears_after_a_minute_and_warns_after_ten() {
        let since = "2026-01-01T00:00:00Z";
        assert_eq!(quiet_note(since, at("2026-01-01T00:00:59Z")), None);
        assert_eq!(
            quiet_note(since, at("2026-01-01T00:02:03Z")),
            Some((" · no new step for 2m 3s".to_string(), false))
        );
        let (text, long) = quiet_note(since, at("2026-01-01T00:11:00Z")).expect("note");
        assert!(long && text.contains("it may be stuck"));
        assert_eq!(quiet_note("nonsense", at("2026-01-01T00:11:00Z")), None);
    }

    #[test]
    fn follow_up_is_off_only_while_working() {
        assert!(follow_up_disabled(RunStatus::Running).is_some());
        assert!(follow_up_disabled(RunStatus::Queued).is_some());
        assert!(follow_up_disabled(RunStatus::AwaitingApproval).is_none());
        assert!(follow_up_disabled(RunStatus::Completed).is_none());
    }

    #[test]
    fn resume_and_delete_rules() {
        assert!(can_resume(RunStatus::Failed));
        assert!(can_resume(RunStatus::Interrupted));
        assert!(can_resume(RunStatus::Cancelled));
        assert!(!can_resume(RunStatus::Completed));
        assert!(!can_resume(RunStatus::Running));
        assert!(can_delete(RunStatus::Completed));
        assert!(!can_delete(RunStatus::Running));
        assert!(!can_delete(RunStatus::Queued));
    }

    #[test]
    fn diff_summaries() {
        let files = [
            ChangedFile {
                path: "a".into(),
                added: 3,
                removed: 1,
                binary: false,
            },
            ChangedFile {
                path: "b".into(),
                added: 0,
                removed: 0,
                binary: true,
            },
            ChangedFile {
                path: "c".into(),
                added: 2,
                removed: 5,
                binary: false,
            },
        ];
        assert_eq!(diff_totals(&files), (5, 6));
        assert_eq!(files_changed_text(1), "1 file changed");
        assert_eq!(files_changed_text(3), "3 files changed");
        let d: RunDiff = serde_json::from_value(json!({
            "stat": "x", "patch": "y", "files": [{"path": "a", "added": 1, "removed": 2}]
        }))
        .expect("diff");
        assert_eq!(d.files.map(|f| f.len()), Some(1));
    }

    #[test]
    fn dirty_message_loses_its_lead_in() {
        assert_eq!(
            dirty_files("Your project has uncommitted changes: M a.rs\n?? b.rs"),
            "M a.rs\n?? b.rs"
        );
        assert_eq!(dirty_files("something else"), "something else");
    }

    #[test]
    fn artifact_names_are_encoded_like_encode_uri_component() {
        assert_eq!(encode_component("plan.md"), "plan.md");
        assert_eq!(encode_component("my file/é.md"), "my%20file%2F%C3%A9.md");
        assert_eq!(encode_component("a(b)!~*'-_"), "a(b)!~*'-_");
    }

    #[test]
    fn artifact_text_is_unwrapped() {
        assert_eq!(artifact_display("\"hello\""), "hello");
        assert_eq!(artifact_display("# Title\n\ntext"), "# Title\n\ntext");
        assert_eq!(artifact_display("{\"a\":1}"), "{\n  \"a\": 1\n}");
    }

    #[test]
    fn current_agent_skips_the_orchestrator() {
        let mut run: Run = serde_json::from_value(json!({
            "id": "r", "projectId": "p", "prompt": "x", "status": "running",
            "createdAt": "a", "updatedAt": "b", "baseBranch": "main", "baseCommit": "c",
            "branch": "b", "worktree": "w", "artifactsDir": "a", "invocations": []
        }))
        .expect("run");
        run.invocations = vec![
            inv("o", "orchestrator", "Plan", "running"),
            inv("e", "engineer", "Build", "running"),
            inv("t", "tester", "Test", "done"),
        ];
        assert_eq!(
            current_agent(&run).map(|i| i.agent.as_str()),
            Some("engineer")
        );
        run.invocations.truncate(1);
        assert!(current_agent(&run).is_none());
    }
}
