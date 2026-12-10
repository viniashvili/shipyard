//! The thread pane: messages, proposals, streaming reply and the composer.
use super::super::chat_context::{
    COMPACT_HINT, ChatContextView, ContextEvent, HandoffEvent, HandoffView, compacted_divider,
    handoff_chip,
};
use super::{
    ChatError, Draft, HINT_BUSY, MessageReply, NARROW, ProposalCardView, ProposalEvent,
    SUGGESTIONS, Thread, action_error, btn, chip, in_turn_order, is_busy_conflict,
    is_compact_error, last_user_before, note, send_gate, shorten, spinner, tool_group_label,
    tool_label, upsert_message,
};
use crate::api;
use crate::api::{ApiError, Msg};
use crate::components::badge::ErrorNote;
use crate::components::composer::{composer, composer_area};
use crate::components::icons::{IconName, icon};
use crate::components::input::TextArea;
use crate::components::markdown::Markdown;
use crate::components::modal::Overlay;
use crate::components::ui::{BtnKind, NoteTone, hint};
use crate::state::{AppEvent, AppState};
use crate::theme::{Theme, with_alpha};
use crate::types::{ChatEvent, ChatMessage, ChatSummary, ToolUse};
use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Entity, EventEmitter, FontWeight, ScrollHandle,
    SharedString, Subscription, Window, div, px, relative,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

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
            composer_area(window, cx)
                .placeholder(placeholder)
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
        // Taken out for the loop (card_for needs `&mut self`) and put back below: no per-frame clone.
        let messages = std::mem::take(&mut self.thread.messages);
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
        self.thread.messages = messages;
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
            .min_h(px(crate::theme::PANE_HEADER_H))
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
            .child(composer(&t, &self.input, foot));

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
