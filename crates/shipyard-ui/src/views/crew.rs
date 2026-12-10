//! Crew page (`Crew.tsx`): working runs as compact cards, the latest runs of every project, and one
//! run's crew drawn as the orchestrator in the middle with the agents it called around it.

use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, FontWeight, IntoElement, Render, Subscription, Window, div,
    px,
};

use crate::components::badge::Badge;
use crate::components::icons::{IconName, icon, status_icon};
use crate::components::ui::{BtnKind, hint};
use crate::route::navigate;
use crate::state::AppState;
use crate::theme::Theme;
use crate::types::Run;
use crate::util::first_line;

use super::dialogs::btn;
use cards::{LatestRunsView, list, run_card, run_meta, status_color};
use logic::{crew_nodes, crew_runs, crew_subtitle, is_live, run_state, runs_key};
use star::star;

mod cards;
mod logic;
mod star;

/// The Crew page.
pub struct CrewView {
    /// Run whose crew is open (`/crew?run=<id>`).
    pub run: Option<String>,
    state: Entity<AppState>,
    latest: Entity<LatestRunsView>,
    runs_key: String,
    _subs: Vec<Subscription>,
}

impl CrewView {
    /// Build the page.
    pub fn new(run: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = AppState::global(cx);
        let latest = cx.new(|cx| LatestRunsView::new(10, window, cx));
        let key = runs_key(&state.read(cx).runs);
        let sub = cx.observe(&state, |this, state, cx| {
            let key = runs_key(&state.read(cx).runs);
            if key != this.runs_key {
                this.runs_key = key;
                this.latest.update(cx, |l, cx| l.reload(cx));
            }
            cx.notify();
        });
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = this.update(cx, |v, cx| {
                    if v.ticking(cx) {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        CrewView {
            run,
            state,
            latest,
            runs_key: key,
            _subs: vec![sub],
        }
    }

    fn ticking(&self, cx: &App) -> bool {
        let runs = &self.state.read(cx).runs;
        match self
            .run
            .as_ref()
            .and_then(|id| runs.iter().find(|r| &r.id == id))
        {
            Some(r) => is_live(r),
            None => crew_runs(runs).iter().any(is_live),
        }
    }
}

impl Render for CrewView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let sub = crew_subtitle(&self.state.read(cx).runs);
        let page = self.page(window, cx);
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                crate::app::Topbar::new("Crew")
                    .icon(icon(IconName::Network, 17.0).text_color(t.text_faint))
                    .subtitle(sub),
            )
            .child(div().flex_1().min_h_0().child(page))
    }
}

impl CrewView {
    fn page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::get(cx).clone();
        let st = self.state.read(cx);
        let detail = self
            .run
            .as_ref()
            .and_then(|id| st.runs.iter().find(|r| &r.id == id))
            .cloned();
        let page = div()
            .id("crew-page")
            .size_full()
            .overflow_y_scroll()
            .p(t.pad_page)
            .flex()
            .flex_col()
            .items_center()
            .gap(t.gap);

        if let Some(run) = detail {
            return page
                .child(self.detail(&t, &run, window, cx))
                .into_any_element();
        }
        let shown = crew_runs(&st.runs);
        let live = st.runs.iter().filter(|r| is_live(r)).count();
        let cards: Vec<AnyElement> = shown
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let id = r.id.clone();
                let (label, tone) = run_state(r.status, r.merged == Some(true));
                run_card(
                    &t,
                    ("crew", i),
                    (r.status, r.merged == Some(true)),
                    first_line(&r.prompt),
                    Badge::new(label, tone),
                    run_meta(&t, st, r),
                    move |_, cx| navigate(&format!("/crew?run={id}"), cx),
                )
            })
            .collect();
        page.children(
            self.run
                .is_some()
                .then(|| hint(&t, "That run no longer exists.")),
        )
        .child(if shown.is_empty() {
            hint(
                &t,
                "No runs yet. Start one from a project's chat, and its crew shows up here.",
            )
            .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap(t.gap)
                .w_full()
                .max_w(px(1240.0))
                .children(
                    (live == 0)
                        .then(|| hint(&t, "Nothing is working right now. This is the latest run.")),
                )
                .child(list(&t, cards.into_iter()))
                .into_any_element()
        })
        .child(div().w_full().max_w(px(1240.0)).child(self.latest.clone()))
        .into_any_element()
    }
}

impl CrewView {
    fn detail(&self, t: &Theme, run: &Run, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let st = self.state.read(cx);
        let merged = run.merged == Some(true);
        let (label, tone) = run_state(run.status, merged);
        let id = run.id.clone();
        let nodes = crew_nodes(run);
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .w_full()
            .max_w(px(1240.0))
            .child(
                div().flex().child(
                    btn("back", BtnKind::Ghost, true, true, t)
                        .on_click(|_, _, cx| navigate("/crew", cx))
                        .child(icon(IconName::ArrowLeft, 13.0))
                        .child("All crews"),
                ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        status_icon(run.status, 16.0)
                            .text_color(status_color(t, run.status, merged)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(16.0))
                            .font_weight(FontWeight(600.0))
                            .child(first_line(&run.prompt)),
                    )
                    .child(Badge::new(label, tone))
                    .child(
                        btn("open-run", BtnKind::Ghost, true, true, t)
                            .on_click(move |_, _, cx| navigate(&format!("/runs/{id}"), cx))
                            .child("Open run")
                            .child(icon(IconName::ArrowUpRight, 13.0)),
                    ),
            )
            .child(run_meta(t, st, run))
            .child(star(t, run, &nodes, window))
            .into_any_element()
    }
}
