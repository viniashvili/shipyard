//! Context meter, Compact button, handoff chip and dialog, and the compaction divider of a chat.

use std::rc::Rc;

use chrono::{DateTime, Local, Utc};
use gpui::prelude::*;
use gpui::{
    App, ClickEvent, Context, Div, Entity, EventEmitter, FontWeight, Stateful, Window, div, px,
};
use serde_json::{Value, json};

use super::chat::{action_error, btn, note, spinner};
use crate::api::{self, ApiError};
use crate::components::icons::{IconName, icon};
use crate::components::input::TextArea;
use crate::components::modal::{DialogSize, Modal, Overlay};
use crate::components::ui::{BtnKind, NoteTone, hint};
use crate::theme::Theme;
use crate::types::{ChatHandoff, ChatSummary};
use crate::util::ago;

/// Largest handoff the server saves.
pub const HANDOFF_LIMIT: usize = 64 * 1024;
/// Shown under the composer while a compaction runs.
pub const COMPACT_HINT: &str = "Compacting the conversation — you can send when it finishes";

const PLACEHOLDER: &str = "# Handoff\n\n## Goal\n\n## Decisions made and why\n\n## Current state\n\n## Open questions\n\n## Relevant files/branches/run ids\n\n## Next steps\n";

// ---------------------------------------------------------------- pure logic

/// How full the context is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeterLevel {
    /// Under 60%.
    Ok,
    /// 60% or more.
    Warn,
    /// 85% or more.
    Crit,
    /// No usage reported yet.
    Unknown,
}

fn known(tokens: Option<u64>, window: Option<u64>) -> Option<(u64, u64)> {
    match (tokens, window) {
        (Some(t), Some(w)) if w > 0 => Some((t, w)),
        _ => None,
    }
}

/// Whole percent of the window in use.
pub fn context_pct(tokens: u64, window: u64) -> u64 {
    ((tokens as f64 / window as f64) * 100.0).round() as u64
}

/// Colour level of the meter.
pub fn meter_level(tokens: Option<u64>, window: Option<u64>) -> MeterLevel {
    match known(tokens, window) {
        None => MeterLevel::Unknown,
        Some((t, w)) => {
            let r = t as f64 / w as f64 * 100.0;
            if r >= 85.0 {
                MeterLevel::Crit
            } else if r >= 60.0 {
                MeterLevel::Warn
            } else {
                MeterLevel::Ok
            }
        }
    }
}

/// `850`, `12k`, `1.5M`.
pub fn format_tokens(n: u64) -> String {
    if n < 1000 {
        n.to_string()
    } else if n < 1_000_000 {
        format!("{}k", (n as f64 / 1000.0).round() as u64)
    } else {
        let m = format!("{:.1}", n as f64 / 1e6);
        format!("{}M", m.strip_suffix(".0").unwrap_or(&m))
    }
}

/// `1234567` as `1,234,567`.
pub fn group_thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// What the meter shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeterModel {
    /// Colour level.
    pub level: MeterLevel,
    /// Percent for the bar, capped at 100.
    pub pct: u64,
    /// Text next to the bar.
    pub text: String,
    /// Explanation (tooltip text).
    pub tip: String,
}

/// Build the meter's text from the chat's token numbers.
pub fn meter_model(tokens: Option<u64>, window: Option<u64>, busy: bool) -> MeterModel {
    let level = meter_level(tokens, window);
    let Some((t, w)) = known(tokens, window) else {
        return MeterModel {
            level,
            pct: 0,
            text: "—".into(),
            tip: "Context usage not known yet. It appears after the first reply.".into(),
        };
    };
    let pct = context_pct(t, w);
    let mut tip = format!(
        "{} of {} tokens used ({pct}%)",
        group_thousands(t),
        group_thousands(w)
    );
    if matches!(level, MeterLevel::Warn | MeterLevel::Crit) {
        tip.push_str(" — consider compacting");
    }
    if busy {
        tip.push_str(" (updates when the reply finishes)");
    }
    MeterModel {
        level,
        pct: pct.min(100),
        text: format!("{pct}% · {} / {}", format_tokens(t), format_tokens(w)),
        tip,
    }
}

/// `just now` or `5m ago`.
pub fn ago_text(iso: &str) -> String {
    match ago(iso).as_str() {
        "now" => "just now".into(),
        "" => String::new(),
        a => format!("{a} ago"),
    }
}

/// Copy for a failed compact request.
pub fn compact_error_text(e: &ApiError) -> String {
    match e.code.as_deref() {
        Some("NOT_FOUND") => "This chat no longer exists.".into(),
        Some("CONFLICT") if e.message.to_lowercase().contains("compact") => {
            "Already compacting.".into()
        }
        Some("CONFLICT") => "Wait for the reply to finish before compacting.".into(),
        _ => e.message.clone(),
    }
}

/// Label of the handoff chip.
pub fn handoff_label(compacting: bool, handoff_at: Option<&str>) -> String {
    if compacting {
        "Writing handoff…".into()
    } else {
        match handoff_at {
            Some(at) => format!("Handoff written {}", ago_text(at)),
            None => "No handoff yet".into(),
        }
    }
}

/// Label of the compaction divider.
pub fn divider_label(auto: bool, pct: Option<u32>) -> String {
    match (auto, pct) {
        (true, Some(p)) => format!("Auto-compacted at {p}%"),
        (true, None) => "Auto-compacted".into(),
        (false, _) => "Conversation compacted".into(),
    }
}

/// `HH:MM` in local time, empty when `ts` does not parse.
pub fn local_time(ts: &str) -> String {
    DateTime::parse_from_rfc3339(ts)
        .map(|d| d.with_timezone(&Local).format("%H:%M").to_string())
        .unwrap_or_default()
}

/// Tooltip of the Compact button.
pub fn compact_tip(has_chat: bool, has_messages: bool, streaming: bool) -> &'static str {
    if !has_chat || !has_messages {
        "Nothing to compact yet"
    } else if streaming {
        "Wait for the reply to finish"
    } else {
        "Save a handoff, then start a fresh context. History stays visible."
    }
}

// ---------------------------------------------------------------- builders

/// The `ctx-meter`: a 36x4 bar and the usage text.
pub fn ctx_meter(t: &Theme, tokens: Option<u64>, window: Option<u64>, busy: bool) -> Div {
    let m = meter_model(tokens, window, busy);
    let (color, weight) = match m.level {
        MeterLevel::Warn => (t.warn, FontWeight::NORMAL),
        MeterLevel::Crit => (t.err, FontWeight::SEMIBOLD),
        MeterLevel::Ok | MeterLevel::Unknown => (t.text_faint, FontWeight::NORMAL),
    };
    let fill = match m.level {
        MeterLevel::Warn => t.warn,
        MeterLevel::Crit => t.err,
        MeterLevel::Ok | MeterLevel::Unknown => t.ok,
    };
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .whitespace_nowrap()
        .font_family(t.font_mono.clone())
        .text_size(px(12.5))
        .font_weight(weight)
        .text_color(color)
        .child(
            div()
                .w(px(36.0))
                .h(px(4.0))
                .rounded(px(2.0))
                .bg(t.border2)
                .overflow_hidden()
                .when(m.level != MeterLevel::Unknown, |b| {
                    b.child(div().h_full().w(relative_pct(m.pct)).bg(fill))
                }),
        )
        .child(div().when(busy, |d| d.opacity(0.6)).child(m.text))
}

fn relative_pct(pct: u64) -> gpui::DefiniteLength {
    gpui::relative(pct as f32 / 100.0)
}

/// The divider shown where a conversation was compacted.
pub fn compacted_divider(t: &Theme, ts: &str, auto: bool, pct: Option<u32>) -> Div {
    let time = local_time(ts);
    let label = divider_label(auto, pct);
    let line = |t: &Theme| div().flex_1().h(px(1.0)).bg(t.border2);
    div()
        .flex()
        .items_center()
        .gap(px(12.0))
        .my(px(8.0))
        .text_size(px(12.5))
        .text_color(t.text_faint)
        .child(line(t))
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(2.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(icon(IconName::Minimize, 12.0).when(auto, |i| i.text_color(t.warn)))
                        .child(if time.is_empty() {
                            label
                        } else {
                            format!("{label} · {time}")
                        }),
                )
                .child(div().text_size(px(12.0)).child(
                    "Earlier messages are kept here. The assistant continues from the handoff.",
                )),
        )
        .child(line(t))
}

/// The chip in the pane header that opens the handoff dialog.
pub fn handoff_chip(
    t: &Theme,
    summary: Option<&ChatSummary>,
    on_open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let compacting = summary.is_some_and(|s| s.compacting);
    let label = handoff_label(compacting, summary.and_then(|s| s.handoff_at.as_deref()));
    btn("handoff-chip", t, BtnKind::Ghost, true, compacting)
        .max_w_full()
        .child(if compacting {
            spinner("handoff-spin", t, 13.0)
        } else {
            icon(IconName::FileText, 13.0).into_any_element()
        })
        .child(
            div()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(label),
        )
        .when(!compacting, |b| b.on_click(on_open))
}

// ---------------------------------------------------------------- meter + compact view

/// What the context view tells the pane.
pub enum ContextEvent {
    /// A compact request failed (`Some`) or started (`None`, clears the error).
    Error(Option<String>),
}

/// The meter and the Compact button next to Send.
pub struct ChatContextView {
    /// Project id.
    pub project_id: String,
    /// Chat id; empty for the draft.
    pub chat_id: String,
    summary: Option<ChatSummary>,
    streaming: bool,
    has_messages: bool,
    disabled: bool,
    inflight: bool,
}

impl EventEmitter<ContextEvent> for ChatContextView {}

impl ChatContextView {
    /// A meter for the chat; `chat_id` is empty for the draft.
    pub fn new(
        project_id: String,
        chat_id: String,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Self {
        ChatContextView {
            project_id,
            chat_id,
            summary: None,
            streaming: false,
            has_messages: false,
            disabled: false,
            inflight: false,
        }
    }

    /// Feed the view the pane's current state; redraws only when something changed.
    pub fn set_inputs(
        &mut self,
        summary: Option<ChatSummary>,
        streaming: bool,
        has_messages: bool,
        disabled: bool,
        cx: &mut Context<Self>,
    ) {
        if self.summary != summary
            || self.streaming != streaming
            || self.has_messages != has_messages
            || self.disabled != disabled
        {
            self.summary = summary;
            self.streaming = streaming;
            self.has_messages = has_messages;
            self.disabled = disabled;
            cx.notify();
        }
    }

    fn compacting(&self) -> bool {
        self.inflight || self.summary.as_ref().is_some_and(|s| s.compacting)
    }

    fn compact(&mut self, cx: &mut Context<Self>) {
        if self.chat_id.is_empty() {
            return;
        }
        self.inflight = true;
        cx.emit(ContextEvent::Error(None));
        cx.notify();
        let route = format!(
            "/projects/{}/chats/{}/compact",
            self.project_id, self.chat_id
        );
        api::call::<Value, _, _>(cx, "POST", route, None, |this, res, cx| {
            this.inflight = false;
            if let Err(e) = res {
                cx.emit(ContextEvent::Error(Some(compact_error_text(&e))));
            }
            cx.notify();
        });
    }
}

impl Render for ChatContextView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let compacting = self.compacting();
        let off = self.disabled
            || self.streaming
            || compacting
            || self.chat_id.is_empty()
            || !self.has_messages;
        let (tokens, window) = self
            .summary
            .as_ref()
            .map_or((None, None), |s| (s.context_tokens, s.context_window));
        div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(ctx_meter(&t, tokens, window, self.streaming || compacting))
            .child(
                btn("compact", &t, BtnKind::Ghost, true, off)
                    .child(if compacting {
                        spinner("compact-spin", &t, 13.0)
                    } else {
                        icon(IconName::Minimize, 13.0).into_any_element()
                    })
                    .child(if compacting {
                        "Compacting…"
                    } else {
                        "Compact"
                    })
                    .when(!off, |b| {
                        b.on_click(cx.listener(|this, _, _, cx| this.compact(cx)))
                    }),
            )
    }
}

// ---------------------------------------------------------------- handoff dialog

/// What the handoff dialog tells the pane.
pub enum HandoffEvent {
    /// The handoff was saved.
    Saved(ChatHandoff),
    /// The dialog closed.
    Closed,
}

/// View and edit the handoff file that is injected after a compaction.
pub struct HandoffView {
    base: String,
    saved: Option<ChatHandoff>,
    text: Entity<TextArea>,
    error: Option<String>,
    loading: bool,
    saving: bool,
    ok: bool,
    replaced: bool,
    compacting: bool,
    was_compacting: bool,
    confirm_discard: bool,
}

impl EventEmitter<HandoffEvent> for HandoffView {}

impl HandoffView {
    /// A dialog for the chat's handoff; loads it.
    pub fn new(
        project_id: String,
        chat_id: String,
        compacting: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let text = cx.new(|cx| {
            TextArea::new(window, cx)
                .rows(crate::theme::EDITOR_ROWS)
                .mono()
                .text_size(px(12.0))
                .placeholder("Loading…")
        });
        cx.observe(&text, |this, _, cx| {
            if this.dirty(cx) {
                this.ok = false;
                this.replaced = false;
            }
            cx.notify();
        })
        .detach();
        let mut v = HandoffView {
            base: format!("/projects/{project_id}/chats/{chat_id}/handoff"),
            saved: None,
            text,
            error: None,
            loading: true,
            saving: false,
            ok: false,
            replaced: false,
            compacting,
            was_compacting: compacting,
            confirm_discard: false,
        };
        v.load(cx);
        v
    }

    /// The chat's compacting flag changed; reload when a compaction just finished.
    pub fn set_compacting(&mut self, compacting: bool, cx: &mut Context<Self>) {
        self.compacting = compacting;
        if self.was_compacting && !compacting {
            self.load(cx);
        }
        self.was_compacting = compacting;
        cx.notify();
    }

    fn dirty(&self, cx: &App) -> bool {
        self.saved
            .as_ref()
            .is_some_and(|s| self.text.read(cx).value() != s.content)
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        let base = self.base.clone();
        api::fetch::<ChatHandoff, _, _>(cx, base, |this, res, cx| {
            this.loading = false;
            match res {
                Ok(h) => {
                    this.text
                        .update(cx, |t, _| t.placeholder = PLACEHOLDER.into());
                    if this.dirty(cx) && this.was_compacting {
                        this.replaced = true;
                    }
                    let content = h.content.clone();
                    this.text.update(cx, |t, cx| t.set_value(content, cx));
                    this.saved = Some(h);
                    this.error = None;
                }
                Err(e) => this.error = Some(e.message),
            }
            cx.notify();
        });
    }

    fn request_close(&mut self, cx: &mut Context<Self>) {
        if self.dirty(cx) {
            self.confirm_discard = true;
            cx.notify();
        } else {
            self.close(cx);
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(HandoffEvent::Closed);
        Overlay::close(cx);
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.saving = true;
        let content = self.text.read(cx).value().to_string();
        api::call::<Value, _, _>(
            cx,
            "PUT",
            self.base.clone(),
            Some(json!({ "content": content })),
            move |this, res, cx| {
                this.saving = false;
                match res {
                    Ok(v) => {
                        let next = ChatHandoff {
                            content: v
                                .get("content")
                                .and_then(Value::as_str)
                                .map_or(content, str::to_string),
                            updated_at: Some(
                                v.get("updatedAt")
                                    .and_then(Value::as_str)
                                    .map_or_else(|| Utc::now().to_rfc3339(), str::to_string),
                            ),
                        };
                        let c = next.content.clone();
                        this.text.update(cx, |t, cx| t.set_value(c, cx));
                        this.saved = Some(next.clone());
                        this.error = None;
                        cx.emit(HandoffEvent::Saved(next));
                        this.ok = true;
                    }
                    Err(e) => this.error = Some(e.message),
                }
                cx.notify();
            },
        );
    }
}

impl Render for HandoffView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let me = cx.entity().downgrade();
        let mut modal = Modal::new(
            "Handoff",
            Rc::new(move |_, cx: &mut App| {
                me.update(cx, |v, cx| v.request_close(cx)).ok();
            }),
        )
        .size(DialogSize::Lg);
        let value = self.text.read(cx).value().to_string();
        let size = value.len();
        let over = size > HANDOFF_LIMIT;
        let dirty = self.dirty(cx);
        let empty = self
            .saved
            .as_ref()
            .is_some_and(|s| s.content.trim().is_empty());
        let loaded_error = self.error.clone().filter(|_| self.saved.is_none());

        if let Some(e) = loaded_error {
            modal = modal.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(note(&t, NoteTone::Bad).child(e))
                    .child(
                        div().child(
                            btn("handoff-retry", &t, BtnKind::Plain, true, false)
                                .child("Retry")
                                .on_click(cx.listener(|this, _, _, cx| this.load(cx))),
                        ),
                    ),
            );
        } else {
            let lead = if empty {
                "No handoff yet. One is written automatically before every compaction. ".to_string()
            } else {
                self.saved
                    .as_ref()
                    .and_then(|s| s.updated_at.as_deref())
                    .map(|u| format!("Written {}. ", ago_text(u)))
                    .unwrap_or_default()
            };
            modal = modal.child(hint(
                &t,
                format!(
                    "{lead}Injected into the assistant's context after a compaction. Each new compaction overwrites this file, including your edits."
                ),
            ));
            if self.compacting {
                modal = modal.child(
                    note(&t, NoteTone::Info)
                        .child("A compaction is running and will overwrite this file."),
                );
            }
            if self.replaced {
                modal = modal.child(
                    note(&t, NoteTone::Warn)
                        .child("Your unsaved edits were replaced by the new handoff."),
                );
            }
            modal = modal.child(self.text.clone());
            let size_line = format!(
                "{:.1} KB of 64 KB{}",
                size as f64 / 1024.0,
                if over { " — too large to save" } else { "" }
            );
            modal = modal.child(if over {
                action_error(&t, size_line)
            } else {
                hint(&t, size_line)
            });
            if let Some(e) = self.error.clone() {
                modal = modal.child(action_error(&t, e));
            }
        }

        let save_off = !dirty
            || over
            || self.compacting
            || self.loading
            || self.saving
            || self.error.is_some() && self.saved.is_none();
        let mut footer = div().flex().items_center().gap(px(10.0));
        if self.confirm_discard {
            footer = footer
                .child(
                    div()
                        .text_color(t.text_dim)
                        .child("Discard unsaved changes?"),
                )
                .child(div().flex_1())
                .child(
                    btn("handoff-keep", &t, BtnKind::Ghost, false, false)
                        .child("Keep editing")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm_discard = false;
                            cx.notify();
                        })),
                )
                .child(
                    btn("handoff-discard", &t, BtnKind::Danger, false, false)
                        .child("Discard")
                        .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                );
        } else {
            footer = footer
                .child(
                    btn("handoff-save", &t, BtnKind::Light, false, save_off)
                        .child(if self.saving { "Saving…" } else { "Save" })
                        .when(!save_off, |b| {
                            b.on_click(cx.listener(|this, _, _, cx| this.save(cx)))
                        }),
                )
                .when(dirty && !self.ok, |f| f.child(hint(&t, "Unsaved changes")))
                .when(self.ok && !dirty, |f| {
                    f.child(div().text_size(px(12.5)).text_color(t.ok_fg).child("Saved"))
                })
                .child(div().flex_1())
                .child(
                    btn("handoff-close", &t, BtnKind::Ghost, false, false)
                        .child("Close")
                        .on_click(cx.listener(|this, _, _, cx| this.request_close(cx))),
                );
        }
        modal.footer(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meter_levels_switch_at_60_and_85_percent() {
        assert_eq!(meter_level(None, Some(100)), MeterLevel::Unknown);
        assert_eq!(meter_level(Some(5), Some(0)), MeterLevel::Unknown);
        assert_eq!(meter_level(Some(59), Some(100)), MeterLevel::Ok);
        assert_eq!(meter_level(Some(60), Some(100)), MeterLevel::Warn);
        assert_eq!(meter_level(Some(85), Some(100)), MeterLevel::Crit);
        assert_eq!(context_pct(1, 3), 33);
    }

    #[test]
    fn token_counts_are_short() {
        assert_eq!(format_tokens(850), "850");
        assert_eq!(format_tokens(12_400), "12k");
        assert_eq!(format_tokens(1_000_000), "1M");
        assert_eq!(format_tokens(1_540_000), "1.5M");
        assert_eq!(group_thousands(1_234_567), "1,234,567");
        assert_eq!(group_thousands(12), "12");
    }

    #[test]
    fn meter_text_and_tip() {
        let m = meter_model(None, None, false);
        assert_eq!((m.text.as_str(), m.pct), ("—", 0));
        let m = meter_model(Some(90_000), Some(100_000), true);
        assert_eq!(m.level, MeterLevel::Crit);
        assert_eq!(m.text, "90% · 90k / 100k");
        assert!(m.tip.starts_with("90,000 of 100,000 tokens used (90%)"));
        assert!(m.tip.contains("consider compacting") && m.tip.contains("updates when"));
        assert_eq!(meter_model(Some(300_000), Some(100_000), false).pct, 100);
    }

    #[test]
    fn compact_errors_have_friendly_copy() {
        let e = |code: &str, m: &str| ApiError {
            message: m.into(),
            code: Some(code.into()),
        };
        assert_eq!(
            compact_error_text(&e("NOT_FOUND", "x")),
            "This chat no longer exists."
        );
        assert_eq!(
            compact_error_text(&e("CONFLICT", "already compacting")),
            "Already compacting."
        );
        assert_eq!(
            compact_error_text(&e("CONFLICT", "reply running")),
            "Wait for the reply to finish before compacting."
        );
        assert_eq!(compact_error_text(&ApiError::new("boom")), "boom");
    }

    #[test]
    fn labels() {
        assert_eq!(handoff_label(true, None), "Writing handoff…");
        assert_eq!(handoff_label(false, None), "No handoff yet");
        assert_eq!(divider_label(true, Some(82)), "Auto-compacted at 82%");
        assert_eq!(divider_label(true, None), "Auto-compacted");
        assert_eq!(divider_label(false, Some(5)), "Conversation compacted");
        assert_eq!(local_time("nope"), "");
        assert_eq!(local_time("2026-01-01T10:00:00Z").len(), 5);
        assert_eq!(compact_tip(false, false, false), "Nothing to compact yet");
        assert_eq!(
            compact_tip(true, true, true),
            "Wait for the reply to finish"
        );
        assert_eq!(ago_text("nope"), "");
    }
}
