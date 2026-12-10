//! The chat tab: chat list (or drawer) next to the thread pane.
use super::{
    ChatPane, ConfirmView, DRAFT_CHAT, DialogButton, DialogLine, NARROW, PaneEvent, action_error,
    apply_list_event, btn, field_box, icon_btn, selected_chat, sort_chats, spinner, upsert_chat,
};
use crate::api;
use crate::api::Msg;
use crate::components::badge::ErrorNote;
use crate::components::icons::{IconName, icon};
use crate::components::input::TextInput;
use crate::components::ui::{BtnKind, hint};
use crate::route::{Route, navigate};
use crate::state::{AppEvent, AppState};
use crate::theme::{Theme, with_alpha};
use crate::types::{ChatEvent, ChatSummary};
use crate::util::ago;
use gpui::prelude::*;
use gpui::{
    Context, Div, Entity, FontWeight, KeyDownEvent, Subscription, Window, div, px, relative,
    transparent_black,
};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::rc::Rc;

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
        if let Some(chats) = &self.chats {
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
