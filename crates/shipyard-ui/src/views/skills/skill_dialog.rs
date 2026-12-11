//! Create or edit one skill, by hand or from an AI draft.

use gpui::prelude::*;
use gpui::{App, Context, Entity, IntoElement, Render, Window, div, px};
use serde_json::json;

use super::logic::{SkillErrors, host_of, skill_body, skill_errors, slug};
use super::{OnOutcome, SkillOutcome, set_text};
use crate::api::{ApiError, call, fetch};
use crate::components::icons::IconName;
use crate::components::input::{TextArea, TextInput};
use crate::components::menu::{Menu, MenuItem};
use crate::components::modal::{DialogSize, Modal, Overlay, dialog_body_width, layer};
use crate::components::ui::{BtnKind, NoteTone, hint};
use crate::theme::Theme;
use crate::types::{SkillDetail, SkillDraft};
use crate::views::dialogs::{
    EditorBody, EditorFooter, btn_text, close_button, editor_columns, field, foot_hint,
    footer_hint, header_actions, header_button, icon_only, note, run_cb, stacked,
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
        let title = skill_title(self.name.as_deref(), self.name_in.read(cx).value());
        let close = run_cb(cx, |this, _, cx| {
            if !this.busy {
                this.close(cx);
            }
        });
        let narrow = icon_only(dialog_body_width(window, DialogSize::Lg));
        let cols_stacked = stacked(dialog_body_width(window, DialogSize::Lg));
        let new = self.name.is_none();
        let mut actions = header_actions();
        if new {
            let (label, lead) = mode_toggle(self.mode);
            actions = actions.child(header_button(
                "mode-toggle",
                label,
                lead,
                narrow,
                &t,
                cx.listener(|this, _, _, cx| {
                    this.mode = match this.mode {
                        SkillMode::Write => SkillMode::Generate,
                        SkillMode::Generate => SkillMode::Write,
                    };
                    cx.notify();
                }),
            ));
        } else {
            actions = actions.child(
                Menu::new(vec![
                    MenuItem::new(
                        "Delete skill…",
                        run_cb(cx, |this: &mut Self, _, cx| {
                            this.deleting = true;
                            cx.notify();
                        }),
                    )
                    .icon(IconName::Trash)
                    .danger(true),
                ])
                .id("skill-more")
                .label("More actions"),
            );
        }
        actions = actions.child(close_button(self.busy, close.clone()));
        let mut modal = Modal::editor(title, close)
            .flush(true)
            .tag("Skill")
            .actions(actions);

        match (&self.name, &self.detail) {
            (Some(_), Some(Err(e))) => {
                modal = modal.child(div().p(px(20.0)).child(
                    note(&t, NoteTone::Bad, e.message.clone()).child(btn_text(
                        "retry",
                        "Retry",
                        BtnKind::Plain,
                        true,
                        true,
                        &t,
                        cx.listener(|this, _, _, cx| this.load(cx)),
                    )),
                ));
            }
            (Some(_), None) => modal = modal.child(div().p(px(20.0)).child(hint(&t, "Loading…"))),
            _ => {
                let (form, foot) = self.body(&t, cols_stacked, cx);
                modal = modal.child(form).footer(foot);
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
    /// The body (two columns, or the AI prompt) and its footer (kept out of the body so the dialog pins it).
    fn body(
        &self,
        t: &Theme,
        cols_stacked: bool,
        cx: &mut Context<Self>,
    ) -> (gpui::AnyElement, gpui::Div) {
        let new = self.name.is_none();
        let errors = self.errors(cx);
        let submitted = self.submitted;
        let name_v = self.name_in.read(cx).value().to_string();
        let show_name = submitted || (!name_v.is_empty() && !self.saved());
        let suggestion = slug(&name_v);
        if self.mode == SkillMode::Generate && new {
            let can = !self.gen_busy && !self.gen_in.read(cx).value().trim().is_empty();
            let form = div()
                .id("skill-generate")
                .flex()
                .flex_col()
                .size_full()
                .overflow_y_scroll()
                .gap(px(12.0))
                .p(px(20.0))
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
                .into_any_element();
            let foot = EditorFooter {
                hint: div(),
                extra: Vec::new(),
                cancel_enabled: true,
                save_label: if self.gen_busy {
                    "Writing…"
                } else if self.gen_error.is_some() {
                    "Retry"
                } else {
                    "Generate"
                },
                save_enabled: can,
                on_cancel: cx.listener(|this, _, _, cx| this.close(cx)),
                on_save: cx.listener(|this, _, _, cx| this.generate(cx)),
            }
            .render(t);
            return (form, foot);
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
        let left = div()
            .flex()
            .flex_col()
            .gap(px(16.0))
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
                    div().flex().child(btn_text(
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
                    ))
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
        let chars = chars_label(self.body_in.read(cx).value().chars().count());
        let form = editor_columns(
            t,
            "skill-form-body",
            left,
            EditorBody {
                label: "Instructions",
                meta: chars,
                editor: self.body_in.clone().into_any_element(),
                error: submitted.then(|| errors.body.clone()).flatten(),
                stacked: cols_stacked,
                fill: true,
            },
        );
        let foot = EditorFooter {
            hint: foot_hint(
                t,
                footer_hint(
                    self.server_error.as_deref(),
                    submitted,
                    count,
                    self.dirty(cx),
                    false,
                ),
            ),
            extra: Vec::new(),
            cancel_enabled: !self.busy,
            save_label: if self.busy { "Saving…" } else { "Save" },
            save_enabled: !self.busy,
            on_cancel: cx.listener(|this, _, _, cx| this.close(cx)),
            on_save: cx.listener(|this, _, _, cx| this.save(cx)),
        }
        .render(t);
        (form, foot)
    }
}

/// Dialog title: the skill's name; a new skill shows the name as typed.
fn skill_title(name: Option<&str>, typed: &str) -> String {
    match name {
        Some(n) => n.to_string(),
        None if typed.trim().is_empty() => "New skill".to_string(),
        None => typed.trim().to_string(),
    }
}

/// Header button that flips a new skill between writing and AI drafting.
fn mode_toggle(mode: SkillMode) -> (&'static str, Option<IconName>) {
    match mode {
        SkillMode::Write => ("Generate with AI", Some(IconName::Sparkles)),
        SkillMode::Generate => ("Write it", None),
    }
}

/// Live count next to the editor caption.
fn chars_label(n: usize) -> String {
    format!("{n} chars")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_and_toggle() {
        assert_eq!(skill_title(Some("deploy"), "x"), "deploy");
        assert_eq!(skill_title(None, "  "), "New skill");
        assert_eq!(skill_title(None, " my-skill "), "my-skill");
        assert_eq!(mode_toggle(SkillMode::Write).0, "Generate with AI");
        assert_eq!(mode_toggle(SkillMode::Generate), ("Write it", None));
        assert_eq!(chars_label(12), "12 chars");
    }
}
