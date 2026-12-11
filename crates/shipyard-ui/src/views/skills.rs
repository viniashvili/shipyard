//! Library > Skills (`Skills.tsx`): the skill cards, the create/edit dialog, install from GitHub, and the
//! picker agents use to attach skills.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, Context, Entity, FontWeight, IntoElement, Render, Window, div, px};
use serde::Deserialize;

use crate::api::{ApiError, fetch};
use crate::components::icons::{IconName, icon};
use crate::components::input::TextInput;
use crate::components::modal::Overlay;
use crate::components::ui::{BtnKind, NoteTone, hint};
use crate::theme::Theme;
use crate::types::SkillSummary;

use super::dialogs::{btn, btn_text, note, say};
use super::library::{def_grid, group_section};

mod install;
mod logic;
mod picker;
mod skill_dialog;

pub use install::InstallSkillDialog;
use logic::{card_meta, source_tag};
pub(crate) use logic::{slug, toggle_in};
pub use picker::SkillPicker;
pub(crate) use picker::SkillPickerEvent;
pub use skill_dialog::SkillDialog;

/// What a skill dialog did, so the grid can reload and toast.
#[derive(Clone, Debug)]
pub(crate) enum SkillOutcome {
    /// Saved (created or updated).
    Saved(String),
    /// Deleted.
    Deleted(String),
}

type OnOutcome = Rc<dyn Fn(SkillOutcome, &mut App)>;

/// Callback with the names that were installed.
type NamesCb = Rc<dyn Fn(Vec<String>, &mut App)>;

#[derive(Deserialize)]
struct SkillList {
    skills: Vec<SkillSummary>,
}

fn set_text(input: &Entity<TextInput>, v: &str, cx: &mut App) {
    let v = v.to_string();
    input.update(cx, |i, cx| i.set_value(v, cx));
}

/// Library > Skills: cards grouped by origin, with Create and Install.
pub struct SkillsView {
    list: Option<Result<Vec<SkillSummary>, ApiError>>,
}

impl SkillsView {
    /// Create / install buttons; the page puts them on the tab row.
    pub fn toolbar(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = Theme::get(cx).clone();
        let create = cx.listener(|this, _, w, cx| this.open_dialog(None, w, cx));
        let install = cx.listener(|this, _, w, cx| this.open_install(w, cx));
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(div().flex_1())
            .child(
                btn("install", BtnKind::Plain, false, true, &t)
                    .on_click(install)
                    .child(icon(IconName::Download, 14.0))
                    .child("Install from GitHub"),
            )
            .child(
                btn("create", BtnKind::Light, false, true, &t)
                    .on_click(create)
                    .child(icon(IconName::Plus, 14.0))
                    .child("Create"),
            )
            .into_any_element()
    }

    /// Build the view and load the skills.
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut v = SkillsView { list: None };
        v.reload(cx);
        v
    }

    /// Reload the list.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        fetch::<SkillList, _, _>(cx, "/library/skills".into(), |this, res, cx| {
            this.list = Some(res.map(|l| l.skills));
            cx.notify();
        });
    }

    fn outcome(&self, cx: &Context<Self>) -> OnOutcome {
        let this = cx.weak_entity();
        Rc::new(move |o, cx| {
            this.update(cx, |v, cx| v.reload(cx)).ok();
            match o {
                SkillOutcome::Saved(n) => say(cx, format!("Saved {n}")),
                SkillOutcome::Deleted(n) => say(cx, format!("Deleted {n}")),
            }
        })
    }

    fn open_dialog(&self, name: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let taken = self
            .list
            .as_ref()
            .and_then(|l| l.as_ref().ok())
            .map(|l| l.iter().map(|s| s.name.clone()).collect())
            .unwrap_or_default();
        let on = self.outcome(cx);
        let view = cx.new(|cx| SkillDialog::new(name, taken, on, window, cx));
        Overlay::open_modal(cx, view.into());
    }

    fn open_install(&self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let view = cx.new(|cx| {
            InstallSkillDialog::new(
                Rc::new(move |names, cx| {
                    this.update(cx, |v, cx| v.reload(cx)).ok();
                    say(cx, format!("Installed {}", names.join(", ")));
                }),
                window,
                cx,
            )
        });
        Overlay::open_modal(cx, view.into());
    }
}

/// One skill as a card.
fn skill_card(
    t: &Theme,
    id: usize,
    s: &SkillSummary,
    on_open: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let t = t.clone();
    let hover = t.clone();
    div()
        .id(("skill", id))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .p(px(14.0))
        .min_h(px(150.0))
        .cursor_pointer()
        .rounded(t.radius)
        .border_1()
        .border_color(t.border)
        .bg(crate::theme::with_alpha(t.surface, 0.55))
        .hover(move |d| {
            d.border_color(hover.border2)
                .bg(crate::theme::with_alpha(hover.surface2, 0.7))
        })
        .on_click(move |_, w, cx| on_open(w, cx))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .mb(px(4.0))
                .text_size(px(11.5))
                .text_color(t.text_faint)
                .child(icon(IconName::Sparkles, 20.0).text_color(t.text_dim))
                .child(div().flex_1())
                .child(source_tag(s)),
        )
        .child(
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight(600.0))
                .child(s.name.clone()),
        )
        .child(
            div()
                .text_size(px(12.5))
                .text_color(t.text_dim)
                .text_ellipsis()
                .line_clamp(2)
                .child(if s.description.is_empty() {
                    "No description.".to_string()
                } else {
                    s.description.clone()
                }),
        )
        .child(
            div()
                .mt_auto()
                .pt(px(6.0))
                .text_size(px(11.5))
                .text_color(t.text_faint)
                .truncate()
                .child(card_meta(s)),
        )
}

impl Render for SkillsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let create2 = cx.listener(|this, _, w, cx| this.open_dialog(None, w, cx));
        let install2 = cx.listener(|this, _, w, cx| this.open_install(w, cx));
        let retry = cx.listener(|this, _, _, cx| {
            this.list = None;
            this.reload(cx);
        });
        let body = match &self.list {
            Some(Err(e)) => div()
                .child(
                    note(&t, NoteTone::Bad, e.message.clone()).child(btn_text(
                        "retry",
                        "Retry",
                        BtnKind::Plain,
                        true,
                        true,
                        &t,
                        retry,
                    )),
                )
                .into_any_element(),
            None => hint(&t, "Loading…").into_any_element(),
            Some(Ok(skills)) if skills.is_empty() => div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .min_h(px(96.0))
                .p(px(14.0))
                .rounded(t.radius)
                .border_1()
                .border_dashed()
                .border_color(t.border2)
                .text_color(t.text_dim)
                .child(
                    div()
                        .font_weight(FontWeight(600.0))
                        .text_color(t.text)
                        .child("No skills yet"),
                )
                .child(hint(
                    &t,
                    "A skill teaches agents how to do something well: a release checklist, a design system.",
                ))
                .child(
                    div()
                        .flex()
                        .gap(px(10.0))
                        .child(
                            btn("create2", BtnKind::Light, false, true, &t)
                                .on_click(create2)
                                .child(icon(IconName::Plus, 14.0))
                                .child("Create"),
                        )
                        .child(
                            btn("install2", BtnKind::Plain, false, true, &t)
                                .on_click(install2)
                                .child(icon(IconName::Download, 14.0))
                                .child("Install from GitHub"),
                        ),
                )
                .into_any_element(),
            Some(Ok(skills)) => {
                let mut sections = div().flex().flex_col().gap(px(10.0));
                let mut next = 0usize;
                for (title, own) in [("Created by you", false), ("From GitHub", true)] {
                    let items: Vec<&SkillSummary> =
                        skills.iter().filter(|s| s.source.is_some() == own).collect();
                    if items.is_empty() {
                        continue;
                    }
                    let cards: Vec<_> = items
                        .iter()
                        .map(|s| {
                            let name = s.name.clone();
                            let this = cx.weak_entity();
                            next += 1;
                            skill_card(&t, next, s, move |w, cx| {
                                this.update(cx, |v, cx| v.open_dialog(Some(name.clone()), w, cx))
                                    .ok();
                            })
                            .into_any_element()
                        })
                        .collect();
                    sections = sections.child(group_section(
                        &t,
                        title,
                        items.len(),
                        None,
                        def_grid(&t, window, cards),
                    ));
                }
                sections.into_any_element()
            }
        };
        div().flex().flex_col().gap(t.gap).child(body)
    }
}
