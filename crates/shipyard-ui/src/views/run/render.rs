//! `Render` for the run page.
use super::super::project_defs::Load;
use super::super::run_card::{StatusKind, agent_icon, btn, note, status_el, topbar};
use super::{Env, RunView, current_agent};
use crate::components::badge::{ErrorNote, OnRun};
use crate::components::markdown::Markdown;
use crate::components::modal::{DialogSize, Modal};
use crate::components::ui::{BtnKind, NoteTone};
use crate::theme::Theme;
use crate::util::first_line;
use gpui::prelude::*;
use gpui::{AnyElement, App, Context, IntoElement, Render, Window, div, px};
use std::rc::Rc;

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

        let scroll = div()
            .id("run-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(self.render_timeline(&t, &run, &env, &this));

        // A failed action (merge conflict, …) sits under the header, outside the scroll, so it's seen
        // even when the timeline is scrolled down.
        let mut root = div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .child(bar)
            .children(self.action_err.clone().map(|e| {
                div()
                    .flex_none()
                    .w_full()
                    .max_w(px(920.0))
                    .mx_auto()
                    .px(px(24.0))
                    .pt(px(14.0))
                    .child(note(&t, NoteTone::Bad, e))
            }))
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
            root = root.child(
                Modal::new(file.name.clone(), close)
                    .size(DialogSize::Lg)
                    .tall(true)
                    .child(body),
            );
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
                    .size(DialogSize::Sm)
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
