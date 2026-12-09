//! Chat tab: the chat list on the left and the thread with its composer on the right.
//! Streaming replies arrive as `Msg::Chat` from the app state.
//!
//! Pure state (`Thread`, list upserts, ordering, gating) is separate from the views so it is unit tested.
//! The small builders at the top (`btn`, `note`, `hint`, ...) are shared by the other chat views.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    Animation, AnimationExt, AnyElement, App, ClickEvent, Context, Div, ElementId, Entity,
    EventEmitter, FontWeight, KeyDownEvent, ScrollHandle, SharedString, Stateful, Subscription,
    Transformation, WeakEntity, Window, div, percentage, px, relative, transparent_black,
};
use serde::Deserialize;
use serde_json::{Value, json};
use thiserror::Error;

use super::chat_context::{
    COMPACT_HINT, ChatContextView, ContextEvent, HandoffEvent, HandoffView, compacted_divider,
    handoff_chip,
};
use super::run_card::RunCardView;
use crate::api::{self, ApiError, Msg};
use crate::components::badge::ErrorNote;
use crate::components::icons::{IconName, icon};
use crate::components::input::{TextArea, TextInput};
use crate::components::markdown::Markdown;
use crate::components::modal::{Modal, Overlay};
use crate::route::{Route, navigate};
use crate::state::{AppEvent, AppState};
use crate::theme::{Theme, with_alpha};
use crate::types::{
    ChatEvent, ChatMessage, ChatSummary, ProjectRow, Proposal, ProposalKind, ProposalStatus, Run,
    ToolUse,
};
use crate::util::{ago, first_line};

/// Route segment of the unsaved draft chat: nothing is created until its first message is sent.
pub const DRAFT_CHAT: &str = "new";

/// Width at or below which the chat list becomes a drawer.
const NARROW: f32 = 760.0;

const SUGGESTIONS: [&str; 3] = [
    "How is this project structured?",
    "Where is authentication handled?",
    "Add a dark-mode toggle",
];
const HINT_BUSY: &str = "Wait for the reply or press Stop";

// ---------------------------------------------------------------- pure state

/// Why a chat view call failed.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ChatError {
    /// The message was empty.
    #[error("nothing to send")]
    Empty,
    /// A reply or a compaction is running.
    #[error("the chat is busy")]
    Busy,
}

/// Newest first.
pub fn sort_chats(list: &mut [ChatSummary]) {
    list.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
}

/// Replace the chat with the same id or add it, keeping the list newest first.
pub fn upsert_chat(list: &mut Vec<ChatSummary>, c: ChatSummary) {
    match list.iter().position(|x| x.id == c.id) {
        Some(i) => list[i] = c,
        None => list.insert(0, c),
    }
    sort_chats(list);
}

/// Replace the message with the same id or append it.
pub fn upsert_message(list: &mut Vec<ChatMessage>, m: ChatMessage) {
    match list.iter().position(|x| x.id() == m.id()) {
        Some(i) => list[i] = m,
        None => list.push(m),
    }
}

/// Fold a live chat event into the list and the set of chats that are streaming.
pub fn apply_list_event(
    chats: &mut Vec<ChatSummary>,
    busy: &mut HashSet<String>,
    chat_id: &str,
    ev: &ChatEvent,
) {
    match ev {
        ChatEvent::Chat { chat } => {
            if chat.streaming {
                busy.insert(chat_id.to_string());
            } else {
                busy.remove(chat_id);
            }
            upsert_chat(chats, chat.clone());
        }
        ChatEvent::Start { .. } => {
            busy.insert(chat_id.to_string());
        }
        ChatEvent::Done { .. } => {
            busy.remove(chat_id);
        }
        ChatEvent::Text { .. } | ChatEvent::Tool { .. } | ChatEvent::Message { .. } => {}
    }
}

/// The chat a route segment selects: none for no segment or the draft marker.
pub fn selected_chat(segment: Option<&str>) -> Option<String> {
    segment
        .filter(|s| !s.is_empty() && *s != DRAFT_CHAT)
        .map(str::to_string)
}

/// Where "New chat" goes: a draft chat in `preferred`, else in the project with the latest run, else the
/// first project. `None` with no projects (the caller opens Add project).
pub fn new_chat_path(
    projects: &[ProjectRow],
    runs: &[Run],
    preferred: Option<&str>,
) -> Option<String> {
    let first = projects.first()?;
    let id = preferred
        .map(str::to_string)
        .or_else(|| {
            runs.iter()
                .find(|r| projects.iter().any(|p| p.id == r.project_id))
                .map(|r| r.project_id.clone())
        })
        .unwrap_or_else(|| first.id.clone());
    Some(format!("/projects/{id}/chat/{DRAFT_CHAT}"))
}

/// "New chat" entry point shared by the chat tab, buttons and the palette. Opens a draft chat; returns
/// false when there is no project (the caller opens Add project). Creates nothing.
pub fn new_chat(cx: &mut App, project_id: Option<&str>) -> bool {
    let state = AppState::global(cx);
    let path = {
        let s = state.read(cx);
        new_chat_path(&s.projects, &s.runs, project_id)
    };
    match path {
        Some(p) => {
            navigate(&p, cx);
            true
        }
        None => false,
    }
}

/// Whether a send goes ahead. Empty text and a busy chat never do.
pub fn send_gate(text: &str, streaming: bool, compacting: bool) -> Result<(), ChatError> {
    if text.trim().is_empty() {
        Err(ChatError::Empty)
    } else if streaming || compacting {
        Err(ChatError::Busy)
    } else {
        Ok(())
    }
}

/// The server rejected a send because a reply is already running.
pub fn is_busy_conflict(e: &ApiError) -> bool {
    let m = e.message.to_lowercase();
    e.code.as_deref() == Some("CONFLICT") || m.contains("already") || m.contains("streaming")
}

/// First `n` characters, with an ellipsis when cut.
pub fn shorten(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        let head: String = s.chars().take(n).collect();
        format!("{head}…")
    } else {
        s.to_string()
    }
}

/// The assistant's own tools read better as actions.
pub fn tool_label(name: &str) -> String {
    match name {
        "mcp__shipyard__propose_run" => "Proposed a run".into(),
        "mcp__shipyard__propose_follow_up" => "Proposed a follow-up".into(),
        "mcp__shipyard__list_runs" => "Looked at runs".into(),
        "mcp__shipyard__get_run" => "Read a run".into(),
        other => match other.strip_prefix("mcp__").and_then(|r| r.split_once("__")) {
            Some((_, rest)) => rest.to_string(),
            None => other.to_string(),
        },
    }
}

/// Summary line of a tool group: the single call, or `Label count · Label count`.
pub fn tool_group_label(tools: &[ToolUse]) -> String {
    if let [one] = tools {
        return if one.arg.is_empty() {
            tool_label(&one.name)
        } else {
            format!("{}: {}", tool_label(&one.name), shorten(&one.arg, 60))
        };
    }
    let mut counts: Vec<(String, usize)> = Vec::new();
    for t in tools {
        let l = tool_label(&t.name);
        match counts.iter_mut().find(|(n, _)| *n == l) {
            Some((_, c)) => *c += 1,
            None => counts.push((l, 1)),
        }
    }
    counts
        .iter()
        .map(|(n, c)| format!("{n} {c}"))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Indices of `messages` in display order. The assistant proposes runs mid-reply, so a proposal is stored
/// before the reply text it belongs to; each turn's proposals are shown after the assistant's reply.
pub fn in_turn_order(messages: &[ChatMessage]) -> Vec<usize> {
    let mut out = Vec::with_capacity(messages.len());
    let mut held: Vec<usize> = Vec::new();
    for (i, m) in messages.iter().enumerate() {
        match m {
            ChatMessage::Proposal { .. } => held.push(i),
            ChatMessage::Assistant { .. } => {
                out.push(i);
                out.append(&mut held);
            }
            _ => {
                out.append(&mut held);
                out.push(i);
            }
        }
    }
    out.append(&mut held);
    out
}

/// Text of the user message before index `idx`, for the Retry button of an error.
pub fn last_user_before(messages: &[ChatMessage], idx: usize) -> Option<&str> {
    messages[..idx].iter().rev().find_map(|m| match m {
        ChatMessage::User { text, .. } => Some(text.as_str()),
        _ => None,
    })
}

/// A compaction error is not retried by re-sending the last message.
pub fn is_compact_error(text: &str) -> bool {
    text.starts_with("Compact") || text.starts_with("Auto-compact")
}

/// The part of a DIRTY error that lists the uncommitted files.
pub fn dirty_files(msg: &str) -> String {
    match msg.find("only sees committed files: ") {
        Some(i) => msg[i + "only sees committed files: ".len()..].to_string(),
        None => msg.to_string(),
    }
}

/// A reply being streamed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    /// Message id.
    pub id: String,
    /// Text so far.
    pub text: String,
    /// Tool calls so far.
    pub tools: Vec<ToolUse>,
}

impl Draft {
    /// Anything to show yet.
    pub fn has_content(&self) -> bool {
        !self.text.is_empty() || !self.tools.is_empty()
    }
}

/// The messages of one chat plus the reply in flight.
#[derive(Clone, Debug, Default)]
pub struct Thread {
    /// Saved messages.
    pub messages: Vec<ChatMessage>,
    /// The reply being streamed.
    pub draft: Option<Draft>,
    /// A reply is running.
    pub streaming: bool,
    /// Stop was pressed.
    pub stopping: bool,
    /// Texts sent but not yet echoed back as messages.
    pub pending: Vec<String>,
}

impl Thread {
    /// Fold a live event for this chat. `Chat` (summary) events are the caller's business.
    pub fn apply(&mut self, ev: &ChatEvent) {
        match ev {
            ChatEvent::Start { message_id } => {
                self.streaming = true;
                self.draft = Some(Draft {
                    id: message_id.clone(),
                    ..Draft::default()
                });
            }
            ChatEvent::Text { message_id, delta } => {
                self.draft
                    .get_or_insert_with(|| Draft {
                        id: message_id.clone(),
                        ..Draft::default()
                    })
                    .text
                    .push_str(delta);
            }
            ChatEvent::Tool {
                message_id,
                name,
                arg,
            } => {
                self.streaming = true;
                let mut d = self.draft.take().unwrap_or_default();
                d.id = message_id.clone();
                d.tools.push(ToolUse {
                    name: name.clone(),
                    arg: arg.clone(),
                });
                self.draft = Some(d);
            }
            ChatEvent::Message { message } => {
                upsert_message(&mut self.messages, message.clone());
                match message {
                    ChatMessage::User { .. } => {
                        if !self.pending.is_empty() {
                            self.pending.remove(0);
                        }
                    }
                    ChatMessage::Assistant { .. } => self.draft = None,
                    _ => {}
                }
            }
            ChatEvent::Done { .. } => {
                self.draft = None;
                self.streaming = false;
                self.stopping = false;
            }
            ChatEvent::Chat { .. } => {}
        }
    }

    /// Nothing to show yet: a first-message prompt is offered.
    pub fn is_empty(&self, loaded: bool) -> bool {
        loaded && self.messages.is_empty() && self.pending.is_empty() && !self.streaming
    }

    /// "Reading the code…" line: streaming with nothing to show and no reply just ended.
    pub fn shows_waiting_line(&self) -> bool {
        self.streaming
            && !self.draft.as_ref().is_some_and(Draft::has_content)
            && !matches!(self.messages.last(), Some(ChatMessage::Assistant { .. }))
    }
}

// ---------------------------------------------------------------- shared builders

/// Button look (`.btn`, `.btn.light`, `.btn.ghost`, `.btn.danger`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BtnKind {
    Plain,
    Light,
    Ghost,
    Danger,
}

/// A `.btn`: attach children and `on_click` (only when not disabled).
pub(crate) fn btn(
    id: impl Into<ElementId>,
    t: &Theme,
    kind: BtnKind,
    small: bool,
    disabled: bool,
) -> Stateful<Div> {
    let (bg, fg, border, hover_bg, hover_fg, hover_border) = match kind {
        BtnKind::Plain => (t.tint, t.text, t.border2, t.tint_hover, t.text, t.border2),
        BtnKind::Light => (
            t.accent,
            t.accent_fg,
            t.accent,
            t.accent_hover,
            t.accent_fg,
            t.accent_hover,
        ),
        BtnKind::Ghost => (
            transparent_black(),
            t.text_dim,
            transparent_black(),
            t.tint,
            t.text,
            transparent_black(),
        ),
        BtnKind::Danger => (
            with_alpha(t.err, 0.08),
            t.err_fg,
            with_alpha(t.err, 0.4),
            t.err,
            gpui::white(),
            t.err,
        ),
    };
    let size = if small {
        px(12.5)
    } else {
        t.font_size - px(1.0)
    };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(7.0))
        .px(px(if small { 9.0 } else { 12.0 }))
        .py(if small { px(3.0) } else { t.pad_btn_y })
        .rounded(t.radius)
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .text_size(size)
        .font_weight(FontWeight(550.0))
        .when(disabled, |d| d.opacity(0.45).cursor_not_allowed())
        .when(!disabled, |d| {
            d.cursor_pointer().hover(move |s| {
                s.bg(hover_bg)
                    .text_color(hover_fg)
                    .border_color(hover_border)
            })
        })
}

/// A 28px square `.icon-btn`.
pub(crate) fn icon_btn(
    id: impl Into<ElementId>,
    t: &Theme,
    name: IconName,
    size: f32,
) -> Stateful<Div> {
    let (dim, hover_bg, text) = (t.text_dim, t.tint_hover, t.text);
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(28.0))
        .rounded(t.radius)
        .text_color(dim)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg).text_color(text))
        .child(icon(name, size))
}

/// A `.chip`.
pub(crate) fn chip(
    id: impl Into<ElementId>,
    t: &Theme,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    let (hover_bg, text) = (t.tint_hover, t.text);
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.0))
        .px(px(9.0))
        .py(px(3.0))
        .text_size(px(12.0))
        .text_color(t.text_dim)
        .bg(t.tint_sm)
        .border_1()
        .border_color(t.border2)
        .rounded(t.radius)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg).text_color(text))
        .child(label.into())
}

/// `.hint`: small grey text.
pub(crate) fn hint(t: &Theme, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.5))
        .text_color(t.text_faint)
        .child(text.into())
}

/// Red text under a control (`.action-error`).
pub(crate) fn action_error(t: &Theme, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.5))
        .text_color(t.err_fg)
        .child(text.into())
}

/// Tone of a `.note`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoteTone {
    Bad,
    Warn,
    Info,
}

/// A `.note` box.
pub(crate) fn note(t: &Theme, tone: NoteTone) -> Div {
    let (c, fg, bg_a, border_a) = match tone {
        NoteTone::Bad => (t.err, t.err_fg, 0.08, 0.3),
        NoteTone::Warn => (t.warn, t.warn_fg, 0.08, 0.3),
        NoteTone::Info => (t.info, t.info_fg, 0.08, 0.25),
    };
    div()
        .px(px(12.0))
        .py(px(10.0))
        .rounded(t.radius)
        .text_size(px(13.0))
        .border_1()
        .border_color(with_alpha(c, border_a))
        .bg(with_alpha(c, bg_a))
        .text_color(fg)
}

/// A `.card` (card background, line border).
pub(crate) fn card(t: &Theme) -> Div {
    div()
        .bg(t.surface)
        .border_1()
        .border_color(t.border)
        .rounded(t.radius)
        .p(t.pad_card)
}

/// Frame of a text field (`input`/`textarea` look) around an input entity.
pub(crate) fn field_box(t: &Theme) -> Div {
    div()
        .w_full()
        .px(px(11.0))
        .py(px(8.0))
        .bg(t.field)
        .border_1()
        .border_color(t.border2)
        .rounded(t.radius)
        .text_size(t.font_size)
        .text_color(t.text)
}

/// `.field > span`: label above a control.
pub(crate) fn field_label(t: &Theme, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.5))
        .font_weight(FontWeight(550.0))
        .text_color(t.text_dim)
        .child(text.into())
}

/// A spinning loader (`StatusIcon` running).
pub(crate) fn spinner(id: impl Into<ElementId>, t: &Theme, size: f32) -> AnyElement {
    let ic = icon(IconName::Loader, size).text_color(t.st_run);
    if t.reduced_motion {
        return ic.into_any_element();
    }
    ic.with_animation(
        id,
        Animation::new(Duration::from_secs(1)).repeat(),
        |s, delta| s.with_transformation(Transformation::rotate(percentage(delta))),
    )
    .into_any_element()
}

/// The 34x20 switch.
pub(crate) fn switch(
    id: impl Into<ElementId>,
    t: &Theme,
    on: bool,
    disabled: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .w(px(34.0))
        .h(px(20.0))
        .px(px(2.0))
        .rounded_full()
        .border_1()
        .border_color(t.border2)
        .bg(if on { t.accent } else { t.switch_off })
        .when(on, |d| d.justify_end())
        .when(disabled, |d| d.opacity(0.5).cursor_not_allowed())
        .when(!disabled, |d| d.cursor_pointer())
        .child(div().size(px(14.0)).rounded_full().bg(t.switch_knob))
}

/// Callback of a dialog button.
pub(crate) type DialogRun = Rc<dyn Fn(&mut Window, &mut App)>;

/// A footer button of [`ConfirmView`].
pub(crate) struct DialogButton {
    /// Label.
    pub label: SharedString,
    /// Look.
    pub kind: BtnKind,
    /// Runs on click; the dialog closes itself first.
    pub run: DialogRun,
}

/// A block of dialog body text.
pub(crate) enum DialogLine {
    /// A paragraph.
    Text(SharedString),
    /// Preformatted, wrapped.
    Pre(SharedString),
    /// Small grey text.
    Hint(SharedString),
}

/// A small dialog: question, details and buttons. Replaces `window.confirm`, which does nothing in a webview.
pub(crate) struct ConfirmView {
    title: SharedString,
    lines: Vec<DialogLine>,
    buttons: Vec<DialogButton>,
}

impl ConfirmView {
    /// Open a dialog with Cancel and the given buttons.
    pub(crate) fn open(
        cx: &mut App,
        title: impl Into<SharedString>,
        lines: Vec<DialogLine>,
        buttons: Vec<DialogButton>,
    ) {
        let view = cx.new(|_| ConfirmView {
            title: title.into(),
            lines,
            buttons,
        });
        Overlay::open_modal(cx, view.into());
    }
}

impl Render for ConfirmView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let mut footer = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(div().flex_1())
            .child(
                btn("dialog-cancel", &t, BtnKind::Ghost, false, false)
                    .child("Cancel")
                    .on_click(|_, _, cx| Overlay::close(cx)),
            );
        for (i, b) in self.buttons.iter().enumerate() {
            let run = b.run.clone();
            footer = footer.child(
                btn(("dialog-btn", i), &t, b.kind, false, false)
                    .child(b.label.clone())
                    .on_click(move |_, window, cx| {
                        Overlay::close(cx);
                        run(window, cx);
                    }),
            );
        }
        let mut modal = Modal::new("", Rc::new(|_, cx| Overlay::close(cx))).footer(footer);
        modal.title = self.title.clone();
        for l in &self.lines {
            modal = modal.child(match l {
                DialogLine::Text(s) => div()
                    .text_size(t.font_size + px(0.5))
                    .text_color(t.text)
                    .child(s.clone()),
                DialogLine::Pre(s) => div()
                    .p(px(12.0))
                    .bg(t.sunken2)
                    .border_1()
                    .border_color(t.border)
                    .rounded(t.radius)
                    .font_family(t.font_mono.clone())
                    .text_size(px(11.5))
                    .text_color(t.text_dim)
                    .child(s.clone()),
                DialogLine::Hint(s) => hint(&t, s.clone()),
            });
        }
        modal
    }
}

// ---------------------------------------------------------------- proposals

/// Reply of the proposal and message endpoints.
#[derive(Deserialize)]
struct MessageReply {
    message: ChatMessage,
}

/// A proposal card changed the message.
pub enum ProposalEvent {
    /// The server's new version of the message.
    Updated(ChatMessage),
}

/// A run or follow-up the assistant proposes: edit the prompt, then Start or Dismiss.
pub struct ProposalCardView {
    project_id: String,
    chat_id: String,
    proposal: Proposal,
    prompt: Entity<TextArea>,
    economy: bool,
    busy: bool,
    error: Option<String>,
    run_card: Option<Entity<RunCardView>>,
}

impl EventEmitter<ProposalEvent> for ProposalCardView {}

impl ProposalCardView {
    /// A card for `proposal` of a chat.
    pub fn new(
        project_id: String,
        chat_id: String,
        proposal: Proposal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let prompt = cx.new(|cx| TextArea::new(window, cx).rows(4));
        let text = proposal.prompt.clone();
        prompt.update(cx, |p, cx| p.set_value(text, cx));
        cx.observe(&prompt, |_, _, cx| cx.notify()).detach();
        ProposalCardView {
            project_id,
            chat_id,
            proposal,
            prompt,
            economy: false,
            busy: false,
            error: None,
            run_card: None,
        }
    }

    /// Take a newer version of the proposal (status, run id, error).
    pub fn set_proposal(&mut self, p: &Proposal, cx: &mut Context<Self>) {
        if self.proposal.status != p.status
            || self.proposal.run_id != p.run_id
            || self.proposal.error != p.error
        {
            self.proposal = p.clone();
            cx.notify();
        }
    }

    fn base(&self) -> String {
        format!(
            "/projects/{}/chats/{}/proposals/{}",
            self.project_id, self.chat_id, self.proposal.id
        )
    }

    /// Start the run. `uncommitted` is `commit` or `ignore` after the dirty dialog.
    pub fn start(&mut self, uncommitted: Option<&'static str>, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let is_run = self.proposal.kind == ProposalKind::Run;
        let mut body = json!({ "prompt": self.prompt.read(cx).value() });
        if let Some(u) = uncommitted {
            body["uncommitted"] = json!(u);
        }
        if is_run && self.economy {
            body["modelOverride"] = json!("haiku");
        }
        api::call::<MessageReply, _, _>(
            cx,
            "POST",
            format!("{}/start", self.base()),
            Some(body),
            |this, res, cx| {
                this.busy = false;
                match res {
                    Ok(r) => cx.emit(ProposalEvent::Updated(r.message)),
                    Err(e) if e.code.as_deref() == Some("DIRTY") => this.ask_dirty(e.message, cx),
                    Err(e) => this.error = Some(e.message),
                }
                cx.notify();
            },
        );
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        api::call::<MessageReply, _, _>(
            cx,
            "POST",
            format!("{}/dismiss", self.base()),
            None,
            |this, res, cx| {
                this.busy = false;
                match res {
                    Ok(r) => cx.emit(ProposalEvent::Updated(r.message)),
                    Err(e) => this.error = Some(e.message),
                }
                cx.notify();
            },
        );
    }

    /// The project has uncommitted changes: offer to commit them or run without.
    fn ask_dirty(&mut self, message: String, cx: &mut Context<Self>) {
        let me: WeakEntity<Self> = cx.entity().downgrade();
        let go = |mode: &'static str, me: WeakEntity<Self>| -> DialogRun {
            Rc::new(move |_, cx: &mut App| {
                me.update(cx, |v, cx| v.start(Some(mode), cx)).ok();
            })
        };
        ConfirmView::open(
            cx,
            "Your project has uncommitted changes",
            vec![
                DialogLine::Text(
                    "A run works on its own copy of the project, made from the last commit, so the agents won't see these changes:"
                        .into(),
                ),
                DialogLine::Pre(dirty_files(&message).into()),
                DialogLine::Hint(
                    "Commit them saves them as a commit first, so the run builds on your current code. Check that build output and secrets (node_modules, .env) are in .gitignore. Start without them runs on the last commit as it is."
                        .into(),
                ),
            ],
            vec![
                DialogButton {
                    label: "Start without them".into(),
                    kind: BtnKind::Plain,
                    run: go("ignore", me.clone()),
                },
                DialogButton {
                    label: "Commit them, then start".into(),
                    kind: BtnKind::Light,
                    run: go("commit", me),
                },
            ],
        );
    }
}

impl Render for ProposalCardView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let block = div()
            .w_full()
            .bg(t.surface)
            .border_1()
            .border_color(t.border2)
            .rounded(t.radius)
            .overflow_hidden();
        let head = |t: &Theme| {
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .px(px(16.0))
                .py(px(12.0))
                .border_b_1()
                .border_color(t.border)
        };
        match self.proposal.status {
            ProposalStatus::Started => {
                let run = self.proposal.run_id.as_ref().and_then(|id| {
                    AppState::global(cx)
                        .read(cx)
                        .runs
                        .iter()
                        .find(|r| &r.id == id)
                        .cloned()
                });
                if let Some(run) = run {
                    let card = match self.run_card.clone() {
                        Some(c) => {
                            if c.read(cx).run.updated_at != run.updated_at {
                                c.update(cx, |c, cx| {
                                    c.run = run;
                                    cx.notify();
                                });
                            }
                            c
                        }
                        None => {
                            let c = cx.new(|cx| RunCardView::new(run, window, cx));
                            self.run_card = Some(c.clone());
                            c
                        }
                    };
                    return div().w_full().child(card).into_any_element();
                }
                block
                    .child(
                        head(&t)
                            .border_b_0()
                            .child(spinner("proposal-starting", &t, 15.0))
                            .child(div().font_weight(FontWeight(600.0)).child("Starting…")),
                    )
                    .into_any_element()
            }
            ProposalStatus::Dismissed => hint(
                &t,
                format!("Dismissed · {}", first_line(&self.proposal.prompt)),
            )
            .overflow_hidden()
            .text_ellipsis()
            .whitespace_nowrap()
            .into_any_element(),
            ProposalStatus::Pending => {
                let is_run = self.proposal.kind == ProposalKind::Run;
                let label = if is_run { "Prompt" } else { "Message" };
                let can_start = !self.prompt.read(cx).value().trim().is_empty() && !self.busy;
                let mut body = div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .px(px(16.0))
                    .py(px(14.0));
                if let Some(reason) = self.proposal.reason.as_ref().filter(|r| !r.is_empty()) {
                    body = body.child(
                        div()
                            .text_size(px(14.0))
                            .text_color(t.text_faint)
                            .child(reason.clone()),
                    );
                }
                body = body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(field_label(&t, label))
                        .child(self.prompt.clone()),
                );
                if !is_run && let Some(target) = self.proposal.target_run_id.clone() {
                    let go = target.clone();
                    body = body.child(
                        div()
                            .flex()
                            .gap(px(4.0))
                            .text_size(px(12.5))
                            .text_color(t.text_faint)
                            .child("Continues run")
                            .child(
                                div()
                                    .id("proposal-target")
                                    .cursor_pointer()
                                    .text_color(t.st_run)
                                    .child(target)
                                    .on_click(move |_, _, cx| navigate(&format!("/runs/{go}"), cx)),
                            )
                            .child("on its branch"),
                    );
                }
                if is_run {
                    let on = self.economy;
                    body = body.child(
                        div()
                            .id("proposal-economy")
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .cursor_pointer()
                            .text_color(t.text_dim)
                            .child(
                                div()
                                    .size(px(16.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.0))
                                    .border_1()
                                    .border_color(t.border2)
                                    .bg(if on { t.accent } else { t.field })
                                    .text_color(t.accent_fg)
                                    .when(on, |d| d.child(icon(IconName::Check, 12.0))),
                            )
                            .child("Economy (Haiku)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.economy = !this.economy;
                                cx.notify();
                            })),
                    );
                }
                if let Some(e) = self.proposal.error.clone().or_else(|| self.error.clone()) {
                    body = body.child(note(&t, NoteTone::Bad).child(e));
                }
                body = body.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(10.0))
                        .child(
                            btn("proposal-start", &t, BtnKind::Light, false, !can_start)
                                .child(icon(IconName::Check, 14.0))
                                .child("Start")
                                .when(can_start, |b| {
                                    b.on_click(cx.listener(|this, _, _, cx| this.start(None, cx)))
                                }),
                        )
                        .child(
                            btn("proposal-dismiss", &t, BtnKind::Ghost, false, self.busy)
                                .child("Dismiss")
                                .when(!self.busy, |b| {
                                    b.on_click(cx.listener(|this, _, _, cx| this.dismiss(cx)))
                                }),
                        ),
                );
                block
                    .child(
                        head(&t)
                            .child(icon(IconName::Sparkles, 15.0).text_color(t.violet_fg))
                            .child(div().font_weight(FontWeight(600.0)).child(if is_run {
                                "Proposed run"
                            } else {
                                "Proposed follow-up"
                            })),
                    )
                    .child(body)
                    .into_any_element()
            }
        }
    }
}

// ---------------------------------------------------------------- pane

/// What the thread pane tells the tab.
pub enum PaneEvent {
    /// The chat's summary changed (reload or creation).
    Summary(ChatSummary),
    /// The draft became a real chat after its first message.
    Created(String),
    /// Show or hide the chat list drawer.
    ToggleList,
}

impl EventEmitter<PaneEvent> for ChatPane {}

#[derive(Deserialize)]
struct ChatDetail {
    chat: ChatSummary,
    messages: Vec<ChatMessage>,
}

/// The thread, the composer and the dialogs of one chat (or of the draft when `chat_id` is none).
pub struct ChatPane {
    project_id: String,
    chat_id: Option<String>,
    summary: Option<ChatSummary>,
    thread: Thread,
    loaded: bool,
    error: Option<String>,
    input: Entity<TextArea>,
    ctx: Entity<ChatContextView>,
    sending: bool,
    composer_err: Option<String>,
    hint: bool,
    new_below: bool,
    stick: bool,
    scroll: ScrollHandle,
    open_tools: HashSet<String>,
    proposals: HashMap<String, Entity<ProposalCardView>>,
    handoff: Option<Entity<HandoffView>>,
    subs: Vec<Subscription>,
}

impl ChatPane {
    /// A pane for `chat_id`; loads the messages unless it is the draft.
    pub fn new(
        project_id: String,
        chat_id: Option<String>,
        summary: Option<ChatSummary>,
        streaming: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let disabled = project_missing(&project_id, cx);
        let placeholder = if disabled {
            "This folder no longer exists"
        } else {
            "Ask about the code, or describe a change…"
        };
        let me = cx.entity().downgrade();
        let input = cx.new(|cx| {
            TextArea::new(window, cx)
                .placeholder(placeholder)
                .bare()
                .text_size(px(16.0))
                .rows(1)
                .max_rows(8)
                .on_submit(move |_, _, cx| {
                    me.update(cx, |p, cx| p.submit(cx)).ok();
                })
        });
        let ctx = {
            let (p, c) = (project_id.clone(), chat_id.clone().unwrap_or_default());
            cx.new(|cx| ChatContextView::new(p, c, window, cx))
        };
        let mut subs = vec![
            cx.observe(&input, |_, _, cx| cx.notify()),
            cx.subscribe(&ctx, |this, _, ev: &ContextEvent, cx| {
                let ContextEvent::Error(e) = ev;
                this.composer_err = e.clone();
                cx.notify();
            }),
        ];
        let state = AppState::global(cx);
        subs.push(
            cx.subscribe(&state, |this, state, ev: &AppEvent, cx| match ev {
                AppEvent::Msg(Msg::Chat { chat_id, event, .. })
                    if this.chat_id.as_deref() == Some(chat_id.as_str()) =>
                {
                    this.on_event(event, cx)
                }
                AppEvent::ConnectedChanged if state.read(cx).connected => this.reload(cx),
                _ => {}
            }),
        );
        let mut pane = ChatPane {
            project_id,
            loaded: chat_id.is_none(),
            chat_id,
            summary,
            thread: Thread {
                streaming,
                ..Thread::default()
            },
            error: None,
            input,
            ctx,
            sending: false,
            composer_err: None,
            hint: false,
            new_below: false,
            stick: true,
            scroll: ScrollHandle::new(),
            open_tools: HashSet::new(),
            proposals: HashMap::new(),
            handoff: None,
            subs,
        };
        pane.reload(cx);
        pane
    }

    /// Take the list's newer copy of this chat's summary.
    pub fn set_summary(&mut self, c: ChatSummary, cx: &mut Context<Self>) {
        self.summary = Some(c);
        let compacting = self.compacting();
        if let Some(h) = &self.handoff {
            h.update(cx, |h, cx| h.set_compacting(compacting, cx));
        }
        cx.notify();
    }

    fn base(&self) -> Option<String> {
        self.chat_id
            .as_ref()
            .map(|id| format!("/projects/{}/chats/{id}", self.project_id))
    }

    fn compacting(&self) -> bool {
        self.summary.as_ref().is_some_and(|s| s.compacting)
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(base) = self.base() else { return };
        api::fetch::<ChatDetail, _, _>(cx, base, |this, res, cx| {
            this.loaded = true;
            match res {
                Ok(d) => {
                    this.thread.messages = d.messages;
                    this.thread.streaming = d.chat.streaming;
                    this.error = None;
                    this.summary = Some(d.chat.clone());
                    cx.emit(PaneEvent::Summary(d.chat));
                    this.stick = true;
                    this.changed(cx);
                }
                Err(e) => {
                    this.error = Some(e.message);
                    cx.notify();
                }
            }
        });
    }

    fn on_event(&mut self, ev: &ChatEvent, cx: &mut Context<Self>) {
        if matches!(ev, ChatEvent::Chat { .. }) {
            return;
        }
        self.thread.apply(ev);
        self.changed(cx);
    }

    /// Messages changed: keep the bottom in view, or offer "New messages".
    fn changed(&mut self, cx: &mut Context<Self>) {
        if self.stick {
            self.scroll.scroll_to_bottom();
            self.new_below = false;
        } else {
            self.new_below = true;
        }
        cx.notify();
    }

    fn jump_to_bottom(&mut self, cx: &mut Context<Self>) {
        self.stick = true;
        self.new_below = false;
        self.scroll.scroll_to_bottom();
        cx.notify();
    }

    fn on_scroll(&mut self, cx: &mut Context<Self>) {
        let (off, max) = (self.scroll.offset(), self.scroll.max_offset());
        self.stick = max.y + off.y < px(80.0);
        if self.stick {
            self.new_below = false;
        }
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().to_string();
        if text.trim().is_empty() || self.sending {
            return;
        }
        if send_gate(&text, self.thread.streaming, self.compacting()).is_err() {
            self.hint = true;
            cx.notify();
            return;
        }
        self.input.update(cx, |i, cx| i.set_value("", cx));
        self.send(text, true, cx);
    }

    /// Send `text`. With `restore`, a failed send puts the text back in the composer.
    fn send(&mut self, text: String, restore: bool, cx: &mut Context<Self>) {
        let value = text.trim().to_string();
        match send_gate(&value, self.thread.streaming, self.compacting()) {
            Ok(()) => {}
            Err(ChatError::Busy) => {
                self.hint = true;
                cx.notify();
                return;
            }
            Err(ChatError::Empty) => return,
        }
        self.sending = true;
        self.composer_err = None;
        self.hint = false;
        self.thread.pending.push(value.clone());
        self.stick = true;
        self.changed(cx);
        match self.chat_id.clone() {
            Some(id) => self.post_message(id, value, text, restore, cx),
            None => {
                let route = format!("/projects/{}/chats", self.project_id);
                api::call::<ChatSummary, _, _>(
                    cx,
                    "POST",
                    route,
                    Some(json!({})),
                    move |this, res, cx| match res {
                        Ok(c) => {
                            let id = c.id.clone();
                            cx.emit(PaneEvent::Summary(c));
                            this.post_message(id, value, text, restore, cx);
                        }
                        Err(e) => this.send_failed(e, text, restore, cx),
                    },
                );
            }
        }
    }

    fn post_message(
        &mut self,
        id: String,
        value: String,
        original: String,
        restore: bool,
        cx: &mut Context<Self>,
    ) {
        let route = format!("/projects/{}/chats/{id}/messages", self.project_id);
        api::call::<MessageReply, _, _>(
            cx,
            "POST",
            route,
            Some(json!({ "text": value })),
            move |this, res, cx| match res {
                Ok(r) => {
                    upsert_message(&mut this.thread.messages, r.message);
                    if !this.thread.pending.is_empty() {
                        this.thread.pending.remove(0);
                    }
                    this.thread.streaming = true;
                    this.sending = false;
                    if this.chat_id.is_none() {
                        cx.emit(PaneEvent::Created(id));
                    }
                    this.changed(cx);
                }
                Err(e) => this.send_failed(e, original, restore, cx),
            },
        );
    }

    fn send_failed(&mut self, e: ApiError, text: String, restore: bool, cx: &mut Context<Self>) {
        if !self.thread.pending.is_empty() {
            self.thread.pending.remove(0);
        }
        self.sending = false;
        if is_busy_conflict(&e) {
            self.hint = true;
        } else {
            self.composer_err = Some(e.message);
        }
        if restore && self.input.read(cx).value().is_empty() {
            self.input.update(cx, |i, cx| i.set_value(text, cx));
        }
        self.changed(cx);
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        let Some(base) = self.base() else { return };
        self.thread.stopping = true;
        cx.notify();
        api::call::<Value, _, _>(cx, "POST", format!("{base}/stop"), None, |this, res, cx| {
            if let Err(e) = res {
                this.composer_err = Some(e.message);
            }
            cx.notify();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(4)).await;
                this.update(cx, |p, cx| {
                    p.thread.stopping = false;
                    cx.notify();
                })
                .ok();
            })
            .detach();
        });
    }

    fn open_handoff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat_id) = self.chat_id.clone() else {
            return;
        };
        let project_id = self.project_id.clone();
        let compacting = self.compacting();
        let view = cx.new(|cx| HandoffView::new(project_id, chat_id, compacting, window, cx));
        self.subs.push(
            cx.subscribe(&view, |this, _, ev: &HandoffEvent, cx| match ev {
                HandoffEvent::Saved(h) => {
                    if let Some(s) = this.summary.as_mut() {
                        s.handoff_at = h.updated_at.clone();
                    }
                    cx.notify();
                }
                HandoffEvent::Closed => {
                    this.handoff = None;
                    cx.notify();
                }
            }),
        );
        Overlay::open_modal(cx, view.clone().into());
        self.handoff = Some(view);
    }

    fn card_for(
        &mut self,
        m: &ChatMessage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<ProposalCardView>> {
        let (id, p) = match m {
            ChatMessage::Proposal { id, proposal, .. } => (id, proposal),
            _ => return None,
        };
        if let Some(c) = self.proposals.get(id) {
            let c = c.clone();
            c.update(cx, |c, cx| c.set_proposal(p, cx));
            return Some(c);
        }
        let (project_id, chat_id) = (self.project_id.clone(), self.chat_id.clone()?);
        let p = p.clone();
        let c = cx.new(|cx| ProposalCardView::new(project_id, chat_id, p, window, cx));
        self.subs
            .push(cx.subscribe(&c, |this, _, ProposalEvent::Updated(m), cx| {
                upsert_message(&mut this.thread.messages, m.clone());
                this.changed(cx);
            }));
        self.proposals.insert(id.clone(), c.clone());
        Some(c)
    }

    fn tool_group(
        &self,
        key: &str,
        tools: &[ToolUse],
        live: bool,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if tools.is_empty() {
            return None;
        }
        let open = self.open_tools.contains(key);
        let owned = key.to_string();
        let label = tool_group_label(tools);
        let mut g = div().flex().flex_col().min_w_0().text_size(px(12.5)).child(
            div()
                .id(SharedString::from(format!("tools-{key}")))
                .flex()
                .items_center()
                .gap(px(6.0))
                .py(px(2.0))
                .cursor_pointer()
                .max_w_full()
                .text_size(px(13.0))
                .font_weight(FontWeight(550.0))
                .text_color(t.text_dim)
                .child(
                    icon(
                        if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        },
                        14.0,
                    )
                    .text_color(t.text_faint),
                )
                .child(
                    div()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(label),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.open_tools.remove(&owned) {
                        this.open_tools.insert(owned.clone());
                    }
                    cx.notify();
                })),
        );
        if open {
            let mut list = div()
                .mt(px(8.0))
                .py(px(10.0))
                .px(px(16.0))
                .bg(t.sunken)
                .border_t_1()
                .border_color(t.border)
                .font_family(t.font_mono.clone())
                .text_size(px(11.5))
                .text_color(t.info_fg)
                .flex()
                .flex_col();
            for (i, tool) in tools.iter().enumerate() {
                let line = if tool.arg.is_empty() {
                    tool_label(&tool.name)
                } else {
                    format!("{}: {}", tool_label(&tool.name), tool.arg)
                };
                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .py(px(1.5))
                        .child(shorten(&line, 80))
                        .when(live && i + 1 == tools.len(), |d| {
                            d.child(spinner(("tool-live", i), t, 11.0))
                        }),
                );
            }
            g = g.child(list);
        }
        Some(g)
    }

    fn render_thread(&mut self, window: &mut Window, cx: &mut Context<Self>, t: &Theme) -> Div {
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(18.0))
            .w_full()
            .max_w(px(920.0))
            .mx_auto()
            .px(px(24.0))
            .pt(px(20.0))
            .pb(px(12.0))
            .min_w_0();
        if !self.loaded {
            col = col.child(hint(t, "Loading…"));
        }
        if let Some(e) = self.error.clone() {
            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(ErrorNote::new(Some(e)))
                    .child(
                        div().child(
                            btn("chat-retry-load", t, BtnKind::Plain, true, false)
                                .child("Retry")
                                .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                        ),
                    ),
            );
        }
        if self.thread.is_empty(self.loaded) {
            let name = AppState::global(cx)
                .read(cx)
                .projects
                .iter()
                .find(|p| p.id == self.project_id)
                .map_or_else(|| "this project".to_string(), |p| p.name.clone());
            let mut chips = div().flex().flex_wrap().justify_center().gap(px(6.0));
            for (i, s) in SUGGESTIONS.iter().enumerate() {
                chips = chips.child(chip(("suggest", i), t, *s).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.input
                            .update(cx, |input, cx| input.set_value(SUGGESTIONS[i], cx));
                    },
                )));
            }
            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.0))
                    .px(px(10.0))
                    .py(px(40.0))
                    .text_color(t.text_dim)
                    .child(icon(IconName::MessageSquare, 28.0).text_color(t.text_faint))
                    .child(
                        div()
                            .text_size(px(16.0))
                            .font_weight(FontWeight(600.0))
                            .text_color(t.text)
                            .child(format!("Chat about {name}")),
                    )
                    .child(chips),
            );
        }
        let order = in_turn_order(&self.thread.messages);
        let messages = self.thread.messages.clone();
        for ix in order {
            let m = &messages[ix];
            let el: AnyElement = match m {
                ChatMessage::User { text, .. } => bubble(t, text, false).into_any_element(),
                ChatMessage::Assistant {
                    id,
                    text,
                    tools,
                    stopped,
                    ..
                } => {
                    let mut r = div().flex().flex_col().gap(px(6.0));
                    if let Some(g) = self.tool_group(id, tools, false, t, cx) {
                        r = r.child(g);
                    }
                    if !text.is_empty() {
                        r = r.child(say(t).child(Markdown::new(text.clone())));
                    }
                    if *stopped {
                        r = r.child(hint(t, "Stopped"));
                    }
                    r.into_any_element()
                }
                ChatMessage::Error { text, .. } => {
                    let retry = last_user_before(&messages, ix)
                        .filter(|_| !is_compact_error(text))
                        .map(str::to_string);
                    let busy = self.thread.streaming || self.sending;
                    note(t, NoteTone::Bad)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(div().min_w_0().child(text.clone()))
                        .when_some(retry, |n, r| {
                            n.child(
                                btn(("chat-retry", ix), t, BtnKind::Ghost, true, busy)
                                    .child("Retry")
                                    .when(!busy, |b| {
                                        b.on_click(cx.listener(move |this, _, _, cx| {
                                            this.send(r.clone(), false, cx)
                                        }))
                                    }),
                            )
                        })
                        .into_any_element()
                }
                ChatMessage::Compacted { ts, auto, pct, .. } => {
                    compacted_divider(t, ts, *auto, *pct).into_any_element()
                }
                ChatMessage::Proposal { .. } => match self.card_for(m, window, cx) {
                    Some(c) => c.into_any_element(),
                    None => continue,
                },
            };
            col = col.child(el);
        }
        for p in &self.thread.pending {
            col = col.child(bubble(t, p, true));
        }
        if self.thread.streaming
            && let Some(d) = self.thread.draft.clone().filter(Draft::has_content)
        {
            let mut r = div().flex().flex_col().gap(px(6.0));
            if let Some(g) = self.tool_group("draft", &d.tools, true, t, cx) {
                r = r.child(g);
            }
            if !d.text.is_empty() {
                r = r.child(
                    say(t)
                        .child(Markdown::new(d.text))
                        .child(div().w(px(7.0)).h(px(16.0)).ml(px(2.0)).bg(t.text_dim)),
                );
            }
            col = col.child(r);
        }
        if self.thread.shows_waiting_line() {
            col = col.child(
                say(t)
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_color(t.text_dim)
                    .child(spinner("chat-waiting", t, 14.0))
                    .child("Reading the code…"),
            );
        }
        col
    }
}

fn project_missing(project_id: &str, cx: &App) -> bool {
    AppState::global(cx)
        .read(cx)
        .projects
        .iter()
        .any(|p| p.id == project_id && !p.exists)
}

/// A message bubble (`.bubble`).
fn bubble(t: &Theme, text: &str, pending: bool) -> Div {
    div()
        .max_w(relative(0.78))
        .self_start()
        .px(px(18.0))
        .py(px(12.0))
        .bg(t.tint)
        .border_1()
        .border_color(t.border)
        .rounded(t.radius)
        .text_size(px(15.5))
        .text_color(t.text)
        .when(pending, |b| b.opacity(0.7))
        .child(text.to_string())
}

/// `.say`: assistant text.
fn say(t: &Theme) -> Div {
    div().text_size(px(15.5)).text_color(t.text)
}

impl Render for ChatPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let disabled = project_missing(&self.project_id, cx);
        let compacting = self.compacting();
        let streaming = self.thread.streaming;
        let has_messages = !self.thread.messages.is_empty();
        let (summary, chat_id) = (self.summary.clone(), self.chat_id.clone());
        let narrow = window.viewport_size().width <= px(NARROW);
        self.ctx.update(cx, |c, cx| {
            c.set_inputs(summary.clone(), streaming, has_messages, disabled, cx)
        });
        let title = summary
            .as_ref()
            .map_or_else(|| "New chat".to_string(), |s| s.title.clone());
        let text_empty = self.input.read(cx).value().trim().is_empty();

        let head = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .px(px(if narrow { 12.0 } else { 24.0 }))
            .min_h(px(36.0))
            .border_b_1()
            .border_color(t.border)
            .when(narrow, |h| {
                h.child(
                    btn("chat-list-toggle", &t, BtnKind::Ghost, true, false)
                        .child(icon(IconName::MessageSquare, 14.0))
                        .child("Chats")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(PaneEvent::ToggleList))),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .font_weight(FontWeight(550.0))
                    .child(title),
            )
            .when(chat_id.is_some() && summary.is_some(), |h| {
                h.child(handoff_chip(
                    &t,
                    summary.as_ref(),
                    cx.listener(|this, _: &ClickEvent, window, cx| this.open_handoff(window, cx)),
                ))
            });

        let thread = self.render_thread(window, cx, &t);
        let thread = div()
            .id("chat-thread")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_scroll(cx.listener(|this, _, _, cx| this.on_scroll(cx)))
            .child(thread);

        let mut foot = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(12.0))
            .gap_y(px(6.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .text_size(px(12.5))
                    .text_color(t.text_faint)
                    .child(div().font_family(t.font_mono.clone()).child("↵"))
                    .child("to send ·")
                    .child(div().font_family(t.font_mono.clone()).child("⇧↵"))
                    .child("for new line"),
            );
        if self.hint || compacting {
            foot = foot.child(action_error(
                &t,
                if compacting { COMPACT_HINT } else { HINT_BUSY },
            ));
        }
        if let Some(e) = self.composer_err.clone() {
            foot = foot.child(action_error(&t, e));
        }
        foot = foot.child(div().flex_1()).child(self.ctx.clone());
        foot = foot.child(if streaming {
            let stopping = self.thread.stopping;
            btn("chat-stop", &t, BtnKind::Danger, false, stopping)
                .child(if stopping {
                    spinner("chat-stopping", &t, 13.0)
                } else {
                    icon(IconName::Square, 13.0).into_any_element()
                })
                .child("Stop")
                .when(!stopping, |b| {
                    b.on_click(cx.listener(|this, _, _, cx| this.stop(cx)))
                })
                .into_any_element()
        } else {
            let off = disabled || compacting || self.sending || text_empty;
            btn("chat-send", &t, BtnKind::Light, false, off)
                .child(if self.sending {
                    spinner("chat-sending", &t, 13.0)
                } else {
                    icon(IconName::ArrowUp, 14.0).into_any_element()
                })
                .child("Send")
                .when(!off, |b| {
                    b.on_click(cx.listener(|this, _, _, cx| this.submit(cx)))
                })
                .into_any_element()
        });

        let composer = div()
            .w_full()
            .max_w(px(920.0))
            .mx_auto()
            .px(px(if narrow { 12.0 } else { 24.0 }))
            .pt(px(8.0))
            .pb(px(16.0))
            .child(
                card(&t)
                    .py(px(10.0))
                    .px(px(14.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .min_h(px(44.0))
                            .max_h(px(200.0))
                            .overflow_hidden()
                            .text_size(px(16.0))
                            .text_color(t.text)
                            .child(self.input.clone()),
                    )
                    .child(foot),
            );

        let new_below = self.new_below.then(|| {
            div()
                .absolute()
                .bottom(px(128.0))
                .w_full()
                .flex()
                .justify_center()
                .child(
                    chip("chat-new", &t, "New messages")
                        .shadow(vec![gpui::BoxShadow {
                            color: with_alpha(t.shadow, 0.8),
                            offset: gpui::point(px(0.0), px(4.0)),
                            blur_radius: px(16.0),
                            spread_radius: px(0.0),
                            inset: false,
                        }])
                        .on_click(cx.listener(|this, _, _, cx| this.jump_to_bottom(cx))),
                )
        });

        div()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .min_w_0()
            .relative()
            .child(head)
            .child(thread)
            .children(new_below)
            .child(composer)
    }
}

// ---------------------------------------------------------------- tab (list + pane)

/// The chat tab of a project: list and pane. `chat_id` is none for the draft.
pub struct ChatView {
    /// Project id.
    pub project_id: String,
    /// Selected chat id, none = draft.
    pub chat_id: Option<String>,
    chats: Option<Vec<ChatSummary>>,
    error: Option<String>,
    busy: HashSet<String>,
    drawer: bool,
    pane: Entity<ChatPane>,
    editing: Option<String>,
    rename: Entity<TextInput>,
    list_err: Option<(String, String)>,
    creating: bool,
    _subs: Vec<Subscription>,
}

impl ChatView {
    /// The tab for `project_id`; `chat_id` may be the draft marker.
    pub fn new(
        project_id: String,
        chat_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let selected = selected_chat(chat_id.as_deref());
        let me = cx.entity().downgrade();
        let rename = cx.new(|cx| {
            let m = me.clone();
            TextInput::new(window, cx)
                .bare()
                .on_submit(move |v, _, cx| {
                    let v = v.to_string();
                    m.update(cx, |t, cx| t.commit_rename(v, cx)).ok();
                })
        });
        let pane = Self::make_pane(&project_id, selected.clone(), None, false, window, cx);
        let state = AppState::global(cx);
        let subs = vec![cx.subscribe_in(
            &state,
            window,
            |this, state, ev: &AppEvent, window, cx| match ev {
                AppEvent::Msg(Msg::Chat {
                    chat_id,
                    project_id,
                    event,
                }) if *project_id == this.project_id => this.on_chat_event(chat_id, event, cx),
                AppEvent::PathChanged => this.follow_path(window, cx),
                AppEvent::ConnectedChanged if state.read(cx).connected => this.load(cx),
                _ => {}
            },
        )];
        let mut v = ChatView {
            project_id,
            chat_id: selected,
            chats: None,
            error: None,
            busy: HashSet::new(),
            drawer: false,
            pane,
            editing: None,
            rename,
            list_err: None,
            creating: false,
            _subs: subs,
        };
        v.load(cx);
        v
    }

    fn make_pane(
        project_id: &str,
        chat_id: Option<String>,
        summary: Option<ChatSummary>,
        streaming: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ChatPane> {
        let pid = project_id.to_string();
        let pane = cx.new(|cx| ChatPane::new(pid, chat_id, summary, streaming, window, cx));
        cx.subscribe_in(
            &pane,
            window,
            |this, _, ev: &PaneEvent, window, cx| match ev {
                PaneEvent::Summary(c) => {
                    if let Some(l) = this.chats.as_mut() {
                        upsert_chat(l, c.clone());
                    } else {
                        this.chats = Some(vec![c.clone()]);
                    }
                    cx.notify();
                }
                PaneEvent::Created(id) => this.open(id.clone(), window, cx),
                PaneEvent::ToggleList => {
                    this.drawer = !this.drawer;
                    cx.notify();
                }
            },
        )
        .detach();
        pane
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        api::fetch::<Vec<ChatSummary>, _, _>(
            cx,
            format!("/projects/{}/chats", self.project_id),
            |this, res, cx| {
                match res {
                    Ok(mut d) => {
                        sort_chats(&mut d);
                        this.busy = d
                            .iter()
                            .filter(|c| c.streaming)
                            .map(|c| c.id.clone())
                            .collect();
                        this.chats = Some(d);
                        this.error = None;
                    }
                    Err(e) => this.error = Some(e.message),
                }
                cx.notify();
            },
        );
    }

    fn on_chat_event(&mut self, chat_id: &str, ev: &ChatEvent, cx: &mut Context<Self>) {
        let list = self.chats.get_or_insert_with(Vec::new);
        apply_list_event(list, &mut self.busy, chat_id, ev);
        if let ChatEvent::Chat { chat } = ev
            && self.chat_id.as_deref() == Some(chat_id)
        {
            let c = chat.clone();
            self.pane.update(cx, |p, cx| p.set_summary(c, cx));
        }
        cx.notify();
    }

    /// Adopt a chat route for this project that was navigated to from elsewhere.
    fn follow_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = AppState::global(cx).read(cx).path.clone();
        let next = match Route::parse(&path) {
            Route::Chat {
                project_id,
                chat_id,
            } if project_id == self.project_id => selected_chat(Some(&chat_id)),
            Route::Project { id, tab: None, .. } if id == self.project_id => None,
            _ => return,
        };
        self.select(next, window, cx);
    }

    fn select(&mut self, next: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if next == self.chat_id {
            return;
        }
        let summary = next
            .as_ref()
            .and_then(|id| self.chats.as_ref()?.iter().find(|c| &c.id == id).cloned());
        let streaming = next.as_ref().is_some_and(|id| self.busy.contains(id));
        self.chat_id = next.clone();
        self.pane = Self::make_pane(&self.project_id, next, summary, streaming, window, cx);
        cx.notify();
    }

    fn open(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.drawer = false;
        navigate(&format!("/projects/{}/chat/{id}", self.project_id), cx);
        self.select(Some(id), window, cx);
    }

    fn new_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drawer = false;
        navigate(
            &format!("/projects/{}/chat/{DRAFT_CHAT}", self.project_id),
            cx,
        );
        self.select(None, window, cx);
    }

    fn commit_rename(&mut self, title: String, cx: &mut Context<Self>) {
        let Some(id) = self.editing.take() else {
            return;
        };
        let title = title.trim().to_string();
        let current = self
            .chats
            .as_ref()
            .and_then(|l| l.iter().find(|c| c.id == id))
            .map(|c| c.title.clone());
        cx.notify();
        if title.is_empty() || current.as_deref() == Some(title.as_str()) {
            return;
        }
        let route = format!("/projects/{}/chats/{id}", self.project_id);
        api::call::<ChatSummary, _, _>(cx, "PATCH", route, Some(json!({ "title": title })), {
            let id = id.clone();
            move |this, res, cx| {
                match res {
                    Ok(c) => {
                        if let Some(l) = this.chats.as_mut() {
                            upsert_chat(l, c.clone());
                        }
                        if this.chat_id.as_deref() == Some(id.as_str()) {
                            this.pane.update(cx, |p, cx| p.set_summary(c, cx));
                        }
                    }
                    Err(e) => this.list_err = Some((id, e.message)),
                }
                cx.notify();
            }
        });
    }

    fn delete_chat(&mut self, id: String, cx: &mut Context<Self>) {
        let route = format!("/projects/{}/chats/{id}", self.project_id);
        api::call::<Value, _, _>(cx, "DELETE", route, None, {
            let id = id.clone();
            move |this, res, cx| match res {
                Ok(_) => {
                    let rest: Vec<ChatSummary> = this
                        .chats
                        .take()
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|c| c.id != id)
                        .collect();
                    let next = rest.first().map(|c| c.id.clone());
                    let was_selected = this.chat_id.as_deref() == Some(id.as_str());
                    this.chats = Some(rest);
                    if was_selected {
                        this.drawer = false;
                        let path = match &next {
                            Some(n) => format!("/projects/{}/chat/{n}", this.project_id),
                            None => format!("/projects/{}", this.project_id),
                        };
                        navigate(&path, cx);
                    }
                    cx.notify();
                }
                Err(e) => {
                    this.list_err = Some((id, e.message));
                    cx.notify();
                }
            }
        });
    }

    fn ask_delete(&mut self, id: String, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        ConfirmView::open(
            cx,
            "Delete this chat?",
            vec![DialogLine::Text(
                "Delete this chat and its messages?".into(),
            )],
            vec![DialogButton {
                label: "Delete".into(),
                kind: BtnKind::Danger,
                run: Rc::new(move |_, cx| {
                    me.update(cx, |v, cx| v.delete_chat(id.clone(), cx)).ok();
                }),
            }],
        );
    }

    fn start_rename(&mut self, c: &ChatSummary, cx: &mut Context<Self>) {
        self.editing = Some(c.id.clone());
        let title = c.title.clone();
        self.rename.update(cx, |r, cx| r.set_value(title, cx));
        cx.notify();
    }

    fn create_via_button(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.creating = true;
        self.new_draft(window, cx);
        self.creating = false;
    }

    fn render_list(&mut self, t: &Theme, narrow: bool, cx: &mut Context<Self>) -> Div {
        let mut body = div()
            .id("chat-list-body")
            .flex_1()
            .overflow_y_scroll()
            .px(px(8.0))
            .pb(px(12.0))
            .flex()
            .flex_col()
            .gap(px(2.0));
        if let Some((id, e)) = &self.list_err
            && id.is_empty()
        {
            body = body.child(action_error(t, e.clone()));
        }
        if let Some(e) = self.error.clone() {
            body = body.child(ErrorNote::new(Some(e)));
        }
        if self.chats.is_none() && self.error.is_none() {
            body = body.child(hint(t, "Loading…"));
        }
        if let Some(chats) = self.chats.clone() {
            if chats.is_empty() {
                body = body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.0))
                        .child(hint(t, "No chats yet"))
                        .child(
                            div().child(
                                btn("chat-empty-new", t, BtnKind::Plain, true, self.creating)
                                    .child(icon(IconName::Plus, 13.0))
                                    .child("New chat")
                                    .on_click(
                                        cx.listener(|this, _, w, cx| this.create_via_button(w, cx)),
                                    ),
                            ),
                        ),
                );
            }
            for (ix, c) in chats.iter().enumerate() {
                body = body.child(self.render_item(ix, c, t, cx));
            }
        }
        let head = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .pt(px(12.0))
            .pb(px(8.0))
            .pl(px(16.0))
            .pr(px(12.0))
            .child(div().flex_1().font_weight(FontWeight(600.0)).child("Chats"))
            .child(
                icon_btn("chat-new-btn", t, IconName::Plus, 15.0)
                    .when(self.creating, |b| b.opacity(0.45))
                    .on_click(cx.listener(|this, _, w, cx| this.create_via_button(w, cx))),
            )
            .child(
                icon_btn("chat-list-close", t, IconName::X, 15.0)
                    .when(!narrow, |b| b.hidden())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.drawer = false;
                        cx.notify();
                    })),
            );
        div()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .min_w_0()
            .child(head)
            .child(body)
    }

    fn render_item(&self, ix: usize, c: &ChatSummary, t: &Theme, cx: &mut Context<Self>) -> Div {
        let active = self.chat_id.as_deref() == Some(c.id.as_str());
        let editing = self.editing.as_deref() == Some(c.id.as_str());
        let id = c.id.clone();
        let (rename_c, delete_id) = (c.clone(), c.id.clone());
        let (accent, soft, hover) = (t.accent, t.accent_soft, t.tint_sm);
        let row = div()
            .id(("chat-row", ix))
            .group("chat-row")
            .flex()
            .flex_col()
            .gap(px(2.0))
            .px(px(10.0))
            .py(px(8.0))
            .rounded(t.radius)
            .cursor_pointer()
            .border_l_2()
            .border_color(if active { accent } else { transparent_black() })
            .when(active, |r| r.bg(soft))
            .when(!active, |r| r.hover(move |s| s.bg(hover)))
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.editing.as_deref() != Some(id.as_str()) {
                    this.open(id.clone(), window, cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(if self.busy.contains(&c.id) {
                        spinner(("chat-busy", ix), t, 14.0)
                    } else {
                        icon(IconName::MessageSquare, 14.0)
                            .text_color(t.text_faint)
                            .into_any_element()
                    })
                    .child(if editing {
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.0))
                            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                                if ev.keystroke.key == "escape" {
                                    this.editing = None;
                                    cx.notify();
                                }
                            }))
                            .child(
                                field_box(t)
                                    .py(px(3.0))
                                    .px(px(7.0))
                                    .child(self.rename.clone()),
                            )
                    } else {
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .font_weight(FontWeight(550.0))
                            .child(c.title.clone())
                    })
                    .child(
                        div()
                            .flex()
                            .gap(px(2.0))
                            .invisible()
                            .group_hover("chat-row", |s| s.visible())
                            .child(
                                icon_btn(("chat-rename", ix), t, IconName::Pencil, 13.0)
                                    .size(px(24.0))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.start_rename(&rename_c, cx);
                                    })),
                            )
                            .child(
                                icon_btn(("chat-delete", ix), t, IconName::Trash, 13.0)
                                    .size(px(24.0))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.ask_delete(delete_id.clone(), cx);
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .pl(px(28.0))
                    .text_size(px(12.0))
                    .text_color(if active { t.text_dim } else { t.text_faint })
                    .child(ago(&c.updated_at)),
            );
        let mut wrap = div().child(row);
        if let Some((eid, e)) = &self.list_err
            && eid == &c.id
        {
            wrap = wrap.child(action_error(t, e.clone()));
        }
        wrap
    }
}

impl Render for ChatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let narrow = window.viewport_size().width <= px(NARROW);
        let list = self.render_list(&t, narrow, cx);
        let root = div()
            .flex()
            .flex_1()
            .size_full()
            .min_h_0()
            .relative()
            .bg(t.window)
            .text_color(t.text)
            .font_family(t.font_ui.clone())
            .text_size(t.font_size);
        if narrow {
            root.child(div().flex_1().min_w_0().child(self.pane.clone()))
                .when(self.drawer, |r| {
                    r.child(
                        div()
                            .id("chat-scrim")
                            .absolute()
                            .inset_0()
                            .bg(with_alpha(t.scrim, t.scrim.a * 0.45))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.drawer = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        list.absolute()
                            .top_0()
                            .bottom_0()
                            .left_0()
                            .w(relative(0.8))
                            .bg(with_alpha(t.window, 0.97))
                            .border_r_1()
                            .border_color(t.border),
                    )
                })
        } else {
            root.child(
                list.w(px(260.0))
                    .flex_none()
                    .border_r_1()
                    .border_color(t.border),
            )
            .child(div().flex_1().min_w_0().child(self.pane.clone()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(id: &str, updated: &str, streaming: bool) -> ChatSummary {
        serde_json::from_value(json!({
            "id": id, "title": id, "createdAt": "2026-01-01T00:00:00Z", "updatedAt": updated, "streaming": streaming
        }))
        .expect("chat")
    }

    fn msg(v: Value) -> ChatMessage {
        serde_json::from_value(v).expect("message")
    }

    fn user(id: &str, text: &str) -> ChatMessage {
        msg(json!({"kind": "user", "id": id, "ts": "t", "text": text}))
    }

    fn assistant(id: &str, text: &str) -> ChatMessage {
        msg(json!({"kind": "assistant", "id": id, "ts": "t", "text": text}))
    }

    fn proposal(id: &str) -> ChatMessage {
        msg(json!({"kind": "proposal", "id": id, "ts": "t",
            "proposal": {"id": id, "kind": "run", "prompt": "p", "status": "pending"}}))
    }

    fn project(id: &str) -> ProjectRow {
        ProjectRow {
            id: id.into(),
            name: id.into(),
            path: "/x".into(),
            added_at: "t".into(),
            exists: true,
        }
    }

    fn run(id: &str, project: &str) -> Run {
        serde_json::from_value(json!({
            "id": id, "projectId": project, "prompt": "x", "status": "running", "createdAt": "a", "updatedAt": "b",
            "baseBranch": "main", "baseCommit": "c", "branch": "b", "worktree": "w", "artifactsDir": "d"
        }))
        .expect("run")
    }

    #[test]
    fn chats_stay_newest_first_and_upsert_replaces() {
        let mut l = vec![chat("a", "2026-01-02", false)];
        upsert_chat(&mut l, chat("b", "2026-01-03", false));
        upsert_chat(&mut l, chat("a", "2026-01-04", true));
        assert_eq!(
            l.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(l.len(), 2);
        assert!(l[0].streaming);
    }

    #[test]
    fn list_events_track_busy_chats() {
        let (mut l, mut busy) = (Vec::new(), HashSet::new());
        apply_list_event(
            &mut l,
            &mut busy,
            "a",
            &ChatEvent::Start {
                message_id: "m".into(),
            },
        );
        assert!(busy.contains("a"));
        apply_list_event(
            &mut l,
            &mut busy,
            "a",
            &ChatEvent::Chat {
                chat: chat("a", "2026-01-02", false),
            },
        );
        assert!(busy.is_empty());
        assert_eq!(l.len(), 1);
        apply_list_event(
            &mut l,
            &mut busy,
            "a",
            &ChatEvent::Chat {
                chat: chat("a", "2026-01-03", true),
            },
        );
        assert!(busy.contains("a"));
        apply_list_event(
            &mut l,
            &mut busy,
            "a",
            &ChatEvent::Done {
                message_id: "m".into(),
                stopped: false,
                error: None,
            },
        );
        assert!(busy.is_empty());
    }

    #[test]
    fn draft_route_selects_nothing() {
        assert_eq!(selected_chat(None), None);
        assert_eq!(selected_chat(Some("new")), None);
        assert_eq!(selected_chat(Some("c1")).as_deref(), Some("c1"));
    }

    #[test]
    fn new_chat_goes_to_the_latest_run_project_else_the_first() {
        let projects = [project("p1"), project("p2")];
        assert_eq!(new_chat_path(&[], &[], None), None);
        assert_eq!(
            new_chat_path(&projects, &[], None).as_deref(),
            Some("/projects/p1/chat/new")
        );
        let runs = [run("r1", "gone"), run("r2", "p2")];
        assert_eq!(
            new_chat_path(&projects, &runs, None).as_deref(),
            Some("/projects/p2/chat/new")
        );
        assert_eq!(
            new_chat_path(&projects, &runs, Some("p1")).as_deref(),
            Some("/projects/p1/chat/new")
        );
    }

    #[test]
    fn proposals_follow_their_assistant_reply() {
        let ms = [
            user("u", "hi"),
            proposal("p1"),
            assistant("a", "ok"),
            proposal("p2"),
            user("u2", "x"),
            proposal("p3"),
        ];
        assert_eq!(in_turn_order(&ms), [0, 2, 1, 3, 4, 5]);
    }

    #[test]
    fn retry_finds_the_user_message_before_an_error() {
        let ms = [
            user("u", "first"),
            assistant("a", "x"),
            user("u2", "second"),
            msg(json!({"kind":"error","id":"e","ts":"t","text":"boom"})),
        ];
        assert_eq!(last_user_before(&ms, 3), Some("second"));
        assert_eq!(last_user_before(&ms, 0), None);
        assert!(is_compact_error("Compact failed") && is_compact_error("Auto-compact failed"));
        assert!(!is_compact_error("boom"));
    }

    #[test]
    fn tool_labels_read_as_actions() {
        assert_eq!(tool_label("mcp__shipyard__propose_run"), "Proposed a run");
        assert_eq!(tool_label("mcp__other__thing"), "thing");
        assert_eq!(tool_label("Read"), "Read");
        let one = [ToolUse {
            name: "Read".into(),
            arg: "a.rs".into(),
        }];
        assert_eq!(tool_group_label(&one), "Read: a.rs");
        let many = [
            ToolUse {
                name: "Read".into(),
                arg: "a".into(),
            },
            ToolUse {
                name: "Grep".into(),
                arg: "b".into(),
            },
            ToolUse {
                name: "Read".into(),
                arg: "c".into(),
            },
        ];
        assert_eq!(tool_group_label(&many), "Read 2 · Grep 1");
        assert_eq!(shorten("abcdef", 3), "abc…");
        assert_eq!(shorten("abc", 3), "abc");
    }

    #[test]
    fn streaming_builds_a_draft_that_the_reply_replaces() {
        let mut t = Thread::default();
        t.pending.push("hello".into());
        t.apply(&ChatEvent::Message {
            message: user("u", "hello"),
        });
        assert!(t.pending.is_empty());
        t.apply(&ChatEvent::Start {
            message_id: "m".into(),
        });
        assert!(t.streaming && t.shows_waiting_line());
        t.apply(&ChatEvent::Text {
            message_id: "m".into(),
            delta: "Hel".into(),
        });
        t.apply(&ChatEvent::Text {
            message_id: "m".into(),
            delta: "lo".into(),
        });
        t.apply(&ChatEvent::Tool {
            message_id: "m".into(),
            name: "Read".into(),
            arg: "a".into(),
        });
        let d = t.draft.clone().expect("draft");
        assert_eq!((d.text.as_str(), d.tools.len()), ("Hello", 1));
        assert!(!t.shows_waiting_line());
        t.apply(&ChatEvent::Message {
            message: assistant("m", "Hello"),
        });
        assert!(t.draft.is_none() && t.streaming);
        t.apply(&ChatEvent::Done {
            message_id: "m".into(),
            stopped: false,
            error: None,
        });
        assert!(!t.streaming && !t.stopping);
        assert_eq!(t.messages.len(), 2);
    }

    #[test]
    fn text_without_start_still_makes_a_draft_and_message_upserts() {
        let mut t = Thread::default();
        t.apply(&ChatEvent::Text {
            message_id: "m".into(),
            delta: "x".into(),
        });
        assert_eq!(t.draft.as_ref().map(|d| d.id.as_str()), Some("m"));
        t.apply(&ChatEvent::Message {
            message: assistant("m", "a"),
        });
        t.apply(&ChatEvent::Message {
            message: assistant("m", "b"),
        });
        assert_eq!(t.messages.len(), 1);
        assert!(!t.is_empty(true) && Thread::default().is_empty(true));
        assert!(!Thread::default().is_empty(false));
    }

    #[test]
    fn sends_are_gated_on_text_and_busy_state() {
        assert_eq!(send_gate("  ", false, false), Err(ChatError::Empty));
        assert_eq!(send_gate("hi", true, false), Err(ChatError::Busy));
        assert_eq!(send_gate("hi", false, true), Err(ChatError::Busy));
        assert_eq!(send_gate("hi", false, false), Ok(()));
        assert!(is_busy_conflict(&ApiError {
            message: "x".into(),
            code: Some("CONFLICT".into())
        }));
        assert!(is_busy_conflict(&ApiError::new(
            "a reply is already streaming"
        )));
        assert!(!is_busy_conflict(&ApiError::new("boom")));
    }

    #[test]
    fn dirty_message_keeps_only_the_file_list() {
        assert_eq!(
            dirty_files("The run only sees committed files: a.rs, b.rs"),
            "a.rs, b.rs"
        );
        assert_eq!(dirty_files("other"), "other");
    }
}
