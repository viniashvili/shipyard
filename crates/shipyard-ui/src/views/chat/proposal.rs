//! The proposal card shown inside a chat thread.
use super::super::run_card::RunCardView;
use super::{ConfirmView, DialogButton, DialogLine, DialogRun, btn, dirty_files, note, spinner};
use crate::api;
use crate::components::icons::{IconName, icon};
use crate::components::input::TextArea;
use crate::components::ui::{BtnKind, NoteTone, field_label, hint};
use crate::route::navigate;
use crate::state::AppState;
use crate::theme::Theme;
use crate::types::{ChatMessage, Proposal, ProposalKind, ProposalStatus};
use crate::util::first_line;
use gpui::prelude::*;
use gpui::{App, Context, Entity, EventEmitter, FontWeight, WeakEntity, Window, div, px};
use serde::Deserialize;
use serde_json::json;
use std::rc::Rc;

/// Reply of the proposal and message endpoints.
#[derive(Deserialize)]
pub(super) struct MessageReply {
    pub(super) message: ChatMessage,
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
