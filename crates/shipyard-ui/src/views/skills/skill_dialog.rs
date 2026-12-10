//! Create or edit one skill, by hand or from an AI draft.

use gpui::prelude::*;
use gpui::{App, Context, Entity, IntoElement, Render, SharedString, Window, div, px};
use serde_json::json;

use super::logic::{SkillErrors, host_of, skill_body, skill_errors, slug};
use super::{OnOutcome, SkillOutcome, set_text};
use crate::api::{ApiError, call, fetch};
use crate::components::badge::ErrorNote;
use crate::components::icons::{IconName, icon};
use crate::components::input::{TextArea, TextInput};
use crate::components::modal::{DialogSize, Modal, Overlay, layer};
use crate::components::tabs::Tabs;
use crate::components::ui::{BtnKind, NoteTone, hint};
use crate::theme::Theme;
use crate::types::{SkillDetail, SkillDraft};
use crate::views::dialogs::{
    btn, btn_text, field, field_error, note, run_cb, soft_group, value_cb,
};

/// Create or edit one skill. Writing it by hand or generating a draft with AI.
pub struct SkillDialog {
    name: Option<String>,
    taken: Vec<String>,
    detail: Option<Result<SkillDetail, ApiError>>,
    mode: SkillMode,
    draft: bool,
    name_in: Entity<TextInput>,
    desc_in: Entity<TextInput>,
    body_in: Entity<TextArea>,
    gen_in: Entity<TextArea>,
    initial: String,
    submitted: bool,
    busy: bool,
    gen_busy: bool,
    gen_error: Option<String>,
    server_error: Option<String>,
    discard: bool,
    deleting: bool,
    delete_busy: bool,
    delete_error: Option<String>,
    on_outcome: OnOutcome,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SkillMode {
    Write,
    Generate,
}

impl SkillDialog {
    /// `name` edits that skill; `None` creates one.
    pub(crate) fn new(
        name: Option<String>,
        taken: Vec<String>,
        on_outcome: OnOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name_in = cx.new(|cx| TextInput::new(window, cx).placeholder("release-checklist"));
        let desc_in = cx.new(|cx| {
            TextInput::new(window, cx)
                .placeholder("How we release: version, changelog, tag. Use for any release.")
        });
        let body_in = cx.new(|cx| {
            TextArea::new(window, cx)
                .rows(crate::theme::EDITOR_ROWS)
                .placeholder("Steps, conventions, how to check, common mistakes.")
        });
        let gen_in = cx.new(|cx| {
            TextArea::new(window, cx).rows(6).placeholder(
                "Our release checklist: bump the version, update the changelog, tag, and publish.",
            )
        });
        let mut d = SkillDialog {
            name,
            taken,
            detail: None,
            mode: SkillMode::Write,
            draft: false,
            name_in,
            desc_in,
            body_in,
            gen_in,
            initial: String::new(),
            submitted: false,
            busy: false,
            gen_busy: false,
            gen_error: None,
            server_error: None,
            discard: false,
            deleting: false,
            delete_busy: false,
            delete_error: None,
            on_outcome,
        };
        d.initial = d.snapshot(cx);
        d.load(cx);
        d
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.name.clone() else {
            return;
        };
        self.detail = None;
        fetch::<SkillDetail, _, _>(cx, format!("/library/skills/{name}"), |this, res, cx| {
            if let Ok(d) = &res {
                set_text(&this.name_in, &d.summary.name, cx);
                set_text(&this.desc_in, &d.summary.description, cx);
                let body = skill_body(&d.skill_md);
                this.body_in.update(cx, |b, cx| b.set_value(body, cx));
                this.initial = this.snapshot(cx);
            }
            this.detail = Some(res);
            cx.notify();
        });
    }

    fn snapshot(&self, cx: &App) -> String {
        format!(
            "{}\u{1}{}\u{1}{}",
            self.name_in.read(cx).value(),
            self.desc_in.read(cx).value(),
            self.body_in.read(cx).value()
        )
    }

    fn dirty(&self, cx: &App) -> bool {
        self.draft || self.snapshot(cx) != self.initial
    }

    fn saved(&self) -> bool {
        self.name.is_some()
    }

    fn errors(&self, cx: &App) -> SkillErrors {
        skill_errors(
            self.name_in.read(cx).value(),
            self.desc_in.read(cx).value(),
            self.body_in.read(cx).value(),
            self.saved(),
            &self.taken,
        )
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.dirty(cx) {
            self.discard = true;
            cx.notify();
        } else {
            Overlay::close(cx);
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        self.submitted = true;
        self.server_error = None;
        if self.errors(cx).count() > 0 || self.busy {
            cx.notify();
            return;
        }
        self.busy = true;
        let name = self.name_in.read(cx).value().trim().to_string();
        let description = self.desc_in.read(cx).value().trim().to_string();
        let body = self.body_in.read(cx).value().to_string();
        let (method, route, payload) = match &self.name {
            Some(n) => (
                "PUT",
                format!("/library/skills/{n}"),
                json!({ "description": description, "body": body }),
            ),
            None => (
                "POST",
                "/library/skills".to_string(),
                json!({ "name": name, "description": description, "body": body }),
            ),
        };
        let saved_name = self.name.clone().unwrap_or(name);
        call::<serde_json::Value, _, _>(cx, method, route, Some(payload), move |this, res, cx| {
            match res {
                Ok(_) => {
                    Overlay::close(cx);
                    (this.on_outcome)(SkillOutcome::Saved(saved_name), cx);
                }
                Err(e) => {
                    this.server_error = Some(e.message);
                    this.busy = false;
                    cx.notify();
                }
            }
        });
        cx.notify();
    }

    fn generate(&mut self, cx: &mut Context<Self>) {
        let text = self.gen_in.read(cx).value().trim().to_string();
        if text.is_empty() || self.gen_busy {
            return;
        }
        self.gen_busy = true;
        self.gen_error = None;
        call::<SkillDraft, _, _>(
            cx,
            "POST",
            "/library/skills/generate".into(),
            Some(json!({ "description": text })),
            |this, res, cx| {
                this.gen_busy = false;
                match res {
                    Ok(d) => {
                        set_text(&this.name_in, &d.name, cx);
                        set_text(&this.desc_in, &d.description, cx);
                        this.body_in.update(cx, |b, cx| b.set_value(d.body, cx));
                        this.draft = true;
                        this.mode = SkillMode::Write;
                    }
                    Err(e) => this.gen_error = Some(e.message),
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.name.clone() else {
            return;
        };
        self.delete_busy = true;
        call::<serde_json::Value, _, _>(
            cx,
            "DELETE",
            format!("/library/skills/{name}?force=true"),
            None,
            move |this, res, cx| match res {
                Ok(_) => {
                    Overlay::close(cx);
                    (this.on_outcome)(SkillOutcome::Deleted(name), cx);
                }
                Err(e) => {
                    this.delete_error = Some(e.message);
                    this.delete_busy = false;
                    cx.notify();
                }
            },
        );
        cx.notify();
    }
}

impl Render for SkillDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let title = self.name.clone().unwrap_or_else(|| "New skill".into());
        let close = run_cb(cx, |this, _, cx| this.close(cx));
        let mut modal = Modal::editor(title, close);

        match (&self.name, &self.detail) {
            (Some(_), Some(Err(e))) => {
                modal = modal.child(note(&t, NoteTone::Bad, e.message.clone()).child(btn_text(
                    "retry",
                    "Retry",
                    BtnKind::Plain,
                    true,
                    true,
                    &t,
                    cx.listener(|this, _, _, cx| this.load(cx)),
                )));
            }
            (Some(_), None) => modal = modal.child(hint(&t, "Loading…")),
            _ => {
                let (form, foot) = self.body(&t, cx);
                modal = modal.child(form);
                if let Some(foot) = foot {
                    modal = modal.footer(foot);
                }
            }
        }

        let discard = self.discard.then(|| {
            Modal::new(
                "Discard changes?",
                run_cb(cx, |this, _, cx| {
                    this.discard = false;
                    cx.notify();
                }),
            )
            .size(DialogSize::Sm)
            .footer(
                div()
                    .flex()
                    .gap(px(10.0))
                    .child(btn_text(
                        "keep",
                        "Keep editing",
                        BtnKind::Plain,
                        false,
                        true,
                        &t,
                        cx.listener(|this, _, _, cx| {
                            this.discard = false;
                            cx.notify();
                        }),
                    ))
                    .child(btn_text(
                        "discard",
                        "Discard",
                        BtnKind::Danger,
                        false,
                        true,
                        &t,
                        |_, _, cx| Overlay::close(cx),
                    )),
            )
            .child("Your unsaved changes to this skill will be lost.")
        });
        let delete = self.deleting.then(|| {
            let agents = match &self.detail {
                Some(Ok(d)) => d.summary.attached_to.clone(),
                _ => Vec::new(),
            };
            let name = self.name.clone().unwrap_or_default();
            let text = if agents.is_empty() {
                format!("“{name}” will be removed. Nothing uses it.")
            } else {
                format!(
                    "“{name}” will be removed. It's used by {} {} ({}); they will lose it and keep working without it.",
                    agents.len(),
                    if agents.len() == 1 { "agent" } else { "agents" },
                    agents.join(", ")
                )
            };
            Modal::new(
                "Delete skill?",
                run_cb(cx, |this, _, cx| {
                    this.deleting = false;
                    cx.notify();
                }),
            )
.size(DialogSize::Sm)
            .footer(
                div()
                    .flex()
                    .gap(px(10.0))
                    .child(btn_text(
                        "cancel-del",
                        "Cancel",
                        BtnKind::Plain,
                        false,
                        true,
                        &t,
                        cx.listener(|this, _, _, cx| {
                            this.deleting = false;
                            cx.notify();
                        }),
                    ))
                    .child(btn_text(
                        "do-del",
                        if self.delete_busy {
                            "Deleting…"
                        } else {
                            "Delete skill"
                        },
                        BtnKind::Danger,
                        false,
                        !self.delete_busy,
                        &t,
                        cx.listener(|this, _, _, cx| this.delete(cx)),
                    )),
            )
            .child(text)
            .children(
                self.delete_error
                    .clone()
                    .map(|e| note(&t, NoteTone::Bad, e)),
            )
        });
        div()
            .size_full()
            .child(modal)
            .children(discard.map(|m| layer(window, 120, m)))
            .children(delete.map(|m| layer(window, 120, m)))
    }
}

impl SkillDialog {
    /// The form, and its Cancel / Save row (kept out of the scrolling body so the dialog can pin it).
    fn body(&self, t: &Theme, cx: &mut Context<Self>) -> (gpui::AnyElement, Option<gpui::Div>) {
        let new = self.name.is_none();
        let errors = self.errors(cx);
        let submitted = self.submitted;
        let name_v = self.name_in.read(cx).value().to_string();
        let show_name = submitted || (!name_v.is_empty() && !self.saved());
        let suggestion = slug(&name_v);
        let mut col = div().flex().flex_col().gap(px(12.0));
        if new {
            col = col.child(Tabs::new(
                vec![
                    (SkillMode::Write, "Write it".into()),
                    (SkillMode::Generate, "Generate with AI".into()),
                ],
                self.mode,
                value_cb(cx, |this: &mut Self, m, _, cx| {
                    this.mode = m;
                    cx.notify();
                }),
            ));
        }
        if self.mode == SkillMode::Generate && new {
            let can = !self.gen_busy && !self.gen_in.read(cx).value().trim().is_empty();
            return (col
                .child(field(
                    t,
                    "Describe what the skill should teach",
                    self.gen_in.clone(),
                    None,
                ))
                .child(hint(
                    t,
                    format!(
                        "Uses the chat model and costs one model call. Nothing is saved until you press Save on the draft.{}",
                        if self.gen_busy { " Usually under a minute." } else { "" }
                    ),
                ))
                .children(self.gen_error.clone().map(|e| note(t, NoteTone::Bad, e)))
                .child(
                    div()
                        .flex()
                        .gap(px(10.0))
                        .justify_end()
                        .child(btn_text(
                            "gen-cancel",
                            "Cancel",
                            BtnKind::Plain,
                            false,
                            true,
                            t,
                            cx.listener(|this, _, _, cx| this.close(cx)),
                        ))
                        .child(btn_text(
                            "gen-go",
                            if self.gen_busy {
                                "Writing…"
                            } else if self.gen_error.is_some() {
                                "Retry"
                            } else {
                                "Generate"
                            },
                            BtnKind::Light,
                            false,
                            can,
                            t,
                            cx.listener(|this, _, _, cx| this.generate(cx)),
                        )),
                )
                .into_any_element(), None);
        }

        let used_by = match &self.detail {
            Some(Ok(d)) if !d.summary.attached_to.is_empty() => div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .child(hint(t, "Used by:"))
                .children(d.summary.attached_to.iter().map(|a| {
                    div()
                        .px(px(9.0))
                        .py(px(3.0))
                        .rounded(t.radius)
                        .border_1()
                        .border_color(t.border2)
                        .bg(t.tint_sm)
                        .text_size(px(12.0))
                        .child(a.clone())
                }))
                .into_any_element(),
            Some(Ok(_)) => hint(t, "Not used by any agent yet.").into_any_element(),
            _ => div().into_any_element(),
        };
        let origin = match &self.detail {
            Some(Ok(d)) => match &d.summary.source {
                Some(s) => format!("From GitHub · {}", host_of(s)),
                None => "Created by you".into(),
            },
            _ => "Created by you".into(),
        };
        let count = errors.count();
        let basics = soft_group(t, Some("Basics"))
            .child(field(
                t,
                "Name",
                div().w_full().child(self.name_in.clone()),
                show_name.then(|| errors.name.clone()).flatten(),
            ))
            .children(
                (show_name
                    && !suggestion.is_empty()
                    && suggestion != name_v.trim()
                    && !self.saved())
                .then(|| {
                    let s = suggestion.clone();
                    btn_text(
                        "suggest",
                        format!("Use “{suggestion}”"),
                        BtnKind::Plain,
                        true,
                        true,
                        t,
                        cx.listener(move |this, _, _, cx| {
                            let s = s.clone();
                            this.name_in.update(cx, |i, cx| i.set_value(s, cx));
                            cx.notify();
                        }),
                    )
                }),
            )
            .child(field(
                t,
                "When to use it",
                self.desc_in.clone(),
                submitted.then(|| errors.description.clone()).flatten(),
            ))
            .child(used_by)
            .child(hint(t, origin));
        let chars = self.body_in.read(cx).value().chars().count();
        let instructions = soft_group(t, None)
            .child(crate::components::ui::field_label(t, "Instructions"))
            .child(self.body_in.clone())
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div().children(
                            submitted
                                .then(|| errors.body.clone())
                                .flatten()
                                .map(|e| field_error(t, e)),
                        ),
                    )
                    .child(div().flex_1())
                    .child(hint(t, format!("{chars} chars"))),
            );
        let foot = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .children(self.name.is_some().then(|| {
                btn("delete", BtnKind::Danger, false, true, t)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.deleting = true;
                        cx.notify();
                    }))
                    .child(icon(IconName::Trash, 14.0))
                    .child("Delete skill")
            }))
            .children((submitted && count > 0).then(|| {
                field_error(
                    t,
                    format!(
                        "Fix {count} {} to save",
                        if count == 1 { "field" } else { "fields" }
                    ),
                )
            }))
            .child(div().flex_1())
            .child(btn_text(
                "cancel",
                "Cancel",
                BtnKind::Plain,
                false,
                true,
                t,
                cx.listener(|this, _, _, cx| this.close(cx)),
            ))
            .child(btn_text(
                "save",
                if self.busy { "Saving…" } else { "Save" },
                BtnKind::Light,
                false,
                !self.busy,
                t,
                cx.listener(|this, _, _, cx| this.save(cx)),
            ));
        let form = col
            .child(basics)
            .child(instructions)
            .child(ErrorNote::new(
                self.server_error.clone().map(SharedString::from),
            ))
            .into_any_element();
        (form, Some(foot))
    }
}
