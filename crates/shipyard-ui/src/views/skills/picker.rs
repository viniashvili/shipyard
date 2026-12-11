//! Skill picker used by the agent form.

use gpui::prelude::*;
use gpui::{
    Context, Entity, EventEmitter, FocusHandle, FontWeight, IntoElement, Render, Window, div, px,
};

use super::SkillList;
use super::logic::{apply_picked, matches_query, picker_order, source_tag, toggle_in};
use crate::api::{ApiError, fetch};
use crate::components::icons::{IconName, icon};
use crate::components::input::TextInput;
use crate::components::modal::{DialogSize, Modal, Overlay, layer};
use crate::components::ui::{BtnKind, NoteTone, hint};
use crate::route::navigate;
use crate::theme::Theme;
use crate::types::SkillSummary;
use crate::views::dialogs::{btn, btn_text, checkbox, note, run_cb, settings_row, soft_group};
use crate::views::library::skills_value;

/// Events of the [`SkillPicker`].
#[derive(Clone, Debug)]
pub(crate) enum SkillPickerEvent {
    /// The attached list changed.
    Changed,
    /// The compact row's "Create a skill" was pressed: the host decides whether it may leave.
    CreateRequested,
}

/// The agent form's Skills group: attached rows plus an "Add skills" picker.
pub struct SkillPicker {
    value: Vec<String>,
    skills: Option<Result<Vec<SkillSummary>, ApiError>>,
    open: Option<SkillPickerModal>,
    compact: bool,
    focus: FocusHandle,
}

struct SkillPickerModal {
    staged: Vec<String>,
    order: Vec<SkillSummary>,
    query: Entity<TextInput>,
}

impl EventEmitter<SkillPickerEvent> for SkillPicker {}

impl SkillPicker {
    /// Start with `value` attached and load the library.
    pub fn new(value: Vec<String>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut p = SkillPicker {
            value,
            skills: None,
            open: None,
            compact: false,
            focus: cx.focus_handle().tab_stop(true),
        };
        p.reload(cx);
        p
    }

    /// Render as one settings row ("Skills  review, tdd +2") instead of the full group.
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    /// Attached skill names.
    pub fn value(&self) -> &[String] {
        &self.value
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.skills = None;
        fetch::<SkillList, _, _>(cx, "/library/skills".into(), |this, res, cx| {
            this.skills = Some(res.map(|l| l.skills));
            cx.notify();
        });
    }

    fn remove(&mut self, name: &str, cx: &mut Context<Self>) {
        self.value.retain(|n| n != name);
        cx.emit(SkillPickerEvent::Changed);
        cx.notify();
    }

    /// Open the picker dialog (when the library has loaded).
    pub fn open_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Ok(skills)) = &self.skills else {
            return;
        };
        let order = picker_order(skills, &self.value);
        let query = cx.new(|cx| TextInput::new(window, cx).placeholder("Search skills"));
        self.open = Some(SkillPickerModal {
            staged: self.value.clone(),
            order,
            query,
        });
        cx.notify();
    }
}

impl SkillPicker {
    /// The compact settings row and, when open, the picker dialog.
    fn render_row(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let t = Theme::get(cx).clone();
        let list: &[SkillSummary] = match &self.skills {
            Some(Ok(l)) => l,
            _ => &[],
        };
        let loaded = matches!(self.skills, Some(Ok(_)));
        let missing = loaded
            && self
                .value
                .iter()
                .any(|n| !list.iter().any(|s| &s.name == n));
        let (value, color) = match &self.skills {
            None => ("Loading…".to_string(), t.text_faint),
            Some(Err(_)) => ("Couldn't load · Retry".to_string(), t.warn_fg),
            Some(Ok(l)) if l.is_empty() && self.value.is_empty() => {
                ("Create a skill".to_string(), t.text_dim)
            }
            Some(Ok(_)) if self.value.is_empty() => ("Add".to_string(), t.text_dim),
            Some(Ok(_)) => (skills_value(&self.value), t.text),
        };
        let state = (
            self.skills.is_none(),
            matches!(self.skills, Some(Err(_))),
            loaded && list.is_empty() && self.value.is_empty(),
        );
        let activate = run_cb(cx, move |this: &mut Self, w, cx| match state {
            (true, _, _) => {}
            (_, true, _) => this.reload(cx),
            (_, _, true) => cx.emit(SkillPickerEvent::CreateRequested),
            _ => this.open_modal(w, cx),
        });
        let row = settings_row(
            "skills-row",
            &self.focus,
            "Skills",
            value,
            color,
            missing.then(|| {
                icon(IconName::AlertTriangle, 13.0)
                    .text_color(t.warn_fg)
                    .into_any_element()
            }),
            IconName::ChevronRight,
            activate,
            &t,
        );
        let modal = self
            .open
            .as_ref()
            .map(|m| self.picker_modal(m, &t, window, cx));
        div()
            .child(row)
            .children(modal.map(|m| layer(window, 130, m)))
    }
}

impl Render for SkillPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.compact {
            return self.render_row(window, cx);
        }
        let t = Theme::get(cx).clone();
        let loaded = matches!(self.skills, Some(Ok(_)));
        let list: &[SkillSummary] = match &self.skills {
            Some(Ok(l)) => l,
            _ => &[],
        };
        let n = self.value.len();
        let add = btn("add-skills", BtnKind::Plain, true, loaded, &t)
            .when(loaded, |b| {
                b.on_click(cx.listener(|this, _, w, cx| this.open_modal(w, cx)))
            })
            .child(icon(IconName::Plus, 13.0))
            .child("Add skills");
        let no_library = loaded
            && list.is_empty()
            && self
                .value
                .iter()
                .all(|n| !list.iter().any(|s| &s.name == n));
        let mut g = soft_group(
            &t,
            Some(&if n > 0 {
                format!("Skills · {n}")
            } else {
                "Skills".to_string()
            }),
        )
        .child(hint(
            &t,
            "Attached skills are available to this agent in every run.",
        ));
        if let Some(Err(_)) = &self.skills {
            g = g.child(
                note(&t, NoteTone::Warn, "Couldn't load skills.").child(btn_text(
                    "skills-retry",
                    "Retry",
                    BtnKind::Plain,
                    true,
                    true,
                    &t,
                    cx.listener(|this, _, _, cx| this.reload(cx)),
                )),
            );
        }
        if n > 0 {
            g = g.child(div().flex().child(div().flex_1()).child(add));
            let rows = self.value.iter().enumerate().map(|(i, name)| {
                let s = list.iter().find(|s| &s.name == name);
                let gone = loaded && s.is_none();
                let nm = name.clone();
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(5.0))
                    .bg(t.tint_xs)
                    .children(
                        gone.then(|| icon(IconName::AlertTriangle, 13.0).text_color(t.warn_fg)),
                    )
                    .child(
                        div()
                            .font_family(t.font_mono.clone())
                            .text_size(px(12.0))
                            .child(name.clone()),
                    )
                    .children(s.map(|s| {
                        div()
                            .text_size(px(11.5))
                            .text_color(t.text_faint)
                            .child(source_tag(s))
                    }))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_size(px(12.0))
                            .text_color(t.text_dim)
                            .child(if gone {
                                "not in your library".to_string()
                            } else if let Some(s) = s {
                                s.description.clone()
                            } else if loaded {
                                String::new()
                            } else {
                                "Loading…".to_string()
                            }),
                    )
                    .child(
                        btn(("rm-skill", i), BtnKind::Ghost, true, true, &t)
                            .on_click(cx.listener(move |this, _, _, cx| this.remove(&nm, cx)))
                            .child(if gone {
                                div().child("Remove").into_any_element()
                            } else {
                                icon(IconName::X, 14.0).into_any_element()
                            }),
                    )
            });
            g = g.child(div().flex().flex_col().gap(px(4.0)).children(rows));
        } else if no_library {
            g = g.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(hint(
                        &t,
                        "No skills yet. Skills are reusable instructions you write once.",
                    ))
                    .child(btn_text(
                        "create-skill",
                        "Create a skill",
                        BtnKind::Plain,
                        true,
                        true,
                        &t,
                        |_, _, cx| {
                            Overlay::close(cx);
                            navigate("/library?tab=skills", cx);
                        },
                    )),
            );
        } else {
            g = g.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_color(t.text_dim)
                            .child("This agent doesn't use skills."),
                    )
                    .child(add)
                    .children(loaded.then(|| {
                        div()
                            .text_color(t.text_faint)
                            .child(format!("{} available.", list.len()))
                    })),
            );
        }
        let modal = self
            .open
            .as_ref()
            .map(|m| self.picker_modal(m, &t, window, cx));
        div()
            .child(g)
            .children(modal.map(|m| layer(window, 130, m)))
    }
}

impl SkillPicker {
    fn picker_modal(
        &self,
        m: &SkillPickerModal,
        t: &Theme,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Modal {
        let q = m.query.read(cx).value().to_string();
        let shown: Vec<&SkillSummary> = m
            .order
            .iter()
            .filter(|s| matches_query(&s.name, &s.description, &q))
            .collect();
        let close = run_cb(cx, |this, _, cx| {
            this.open = None;
            cx.notify();
        });
        let footer = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .w_full()
            .child(btn_text(
                "new-skill",
                "Create a new skill",
                BtnKind::Ghost,
                true,
                true,
                t,
                |_, _, cx| {
                    Overlay::close(cx);
                    navigate("/library?tab=skills", cx);
                },
            ))
            .child(div().flex_1())
            .child(
                div()
                    .text_color(t.text_dim)
                    .child(format!("{} selected", m.staged.len())),
            )
            .child(btn_text(
                "picker-cancel",
                "Cancel",
                BtnKind::Plain,
                false,
                true,
                t,
                cx.listener(|this, _, _, cx| {
                    this.open = None;
                    cx.notify();
                }),
            ))
            .child(btn_text(
                "picker-done",
                "Done",
                BtnKind::Light,
                false,
                true,
                t,
                cx.listener(|this, _, _, cx| {
                    if let Some(m) = this.open.take() {
                        this.value = apply_picked(&this.value, &m.staged);
                        cx.emit(SkillPickerEvent::Changed);
                    }
                    cx.notify();
                }),
            ));
        let mut modal = Modal::new("Add skills", close)
            .size(DialogSize::Lg)
            .footer(footer)
            .child(m.query.clone());
        if shown.is_empty() {
            modal = modal.child(hint(t, format!("No skills match \"{q}\".")));
        }
        for (i, s) in shown.iter().enumerate() {
            let on = m.staged.contains(&s.name);
            let name = s.name.clone();
            modal = modal.child(
                div()
                    .id(("pick-skill", i))
                    .flex()
                    .items_start()
                    .gap(px(10.0))
                    .p(px(8.0))
                    .rounded(t.radius)
                    .cursor_pointer()
                    .when(on, |d| d.bg(t.accent_soft))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(m) = &mut this.open {
                            toggle_in(&mut m.staged, &name);
                        }
                        cx.notify();
                    }))
                    .child(checkbox(("pick-box", i), on, true, t))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .flex()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .font_family(t.font_mono.clone())
                                            .font_weight(FontWeight(600.0))
                                            .child(s.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(t.text_faint)
                                            .child(source_tag(s)),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(t.text_dim)
                                    .child(s.description.clone()),
                            ),
                    ),
            );
        }
        modal
    }
}
