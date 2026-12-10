//! Run cards and the latest-runs list.

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, FontWeight, Hsla, IntoElement, Render, Window, div, px};

use crate::api::{ApiError, fetch};
use crate::components::badge::Badge;
use crate::components::icons::status_icon;
use crate::components::ui::{NoteTone, hint};
use crate::route::navigate;
use crate::state::AppState;
use crate::theme::Theme;
use crate::types::{LatestRun, Run, RunStatus};
use crate::util::duration;

use super::logic::{crew_doing, is_live, local_stamp, run_state};
use crate::views::dialogs::note;

fn block(t: &Theme) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .rounded(t.radius)
        .border_1()
        .border_color(t.border2)
        .bg(t.surface)
}

pub(super) fn run_card(
    t: &Theme,
    id: impl Into<gpui::ElementId>,
    (status, merged): (RunStatus, bool),
    title: String,
    badge: Badge,
    meta: AnyElement,
    on_open: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let hover = t.clone();
    block(t)
        .id(id)
        .cursor_pointer()
        .hover(move |d| d.bg(hover.surface2))
        .on_click(move |_, w, cx| on_open(w, cx))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .px(px(16.0))
                .py(px(12.0))
                .border_b_1()
                .border_color(t.border)
                .child(status_icon(status, 16.0).text_color(status_color(t, status, merged)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.5))
                        .font_weight(FontWeight(600.0))
                        .child(title),
                )
                .child(badge),
        )
        .child(div().px(px(16.0)).py(px(14.0)).child(meta))
        .into_any_element()
}

fn meta_line(
    t: &Theme,
    project: Option<&str>,
    parts: Vec<String>,
    doing: Option<String>,
) -> AnyElement {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(12.0))
        .text_size(px(11.5))
        .text_color(t.text_faint)
        .children(project.map(|p| {
            div()
                .font_weight(FontWeight(600.0))
                .text_color(t.text_dim)
                .child(p.to_string())
        }))
        .children(parts)
        .children(doing.map(|d| div().text_color(t.info).child(d)))
        .into_any_element()
}

pub(super) fn run_meta(t: &Theme, state: &AppState, run: &Run) -> AnyElement {
    let project = state
        .projects
        .iter()
        .find(|p| p.id == run.project_id)
        .map(|p| p.name.as_str());
    let live = is_live(run);
    let calls = run
        .invocations
        .iter()
        .filter(|i| !i.agent.is_empty() && i.agent != "orchestrator")
        .count();
    meta_line(
        t,
        project,
        vec![
            duration(
                Some(&run.created_at),
                (!live).then_some(run.updated_at.as_str()),
            ),
            format!("{calls} agent call{}", if calls == 1 { "" } else { "s" }),
        ],
        crew_doing(run),
    )
}

/// The newest runs of every project, newest first; a row opens the run.
pub struct LatestRunsView {
    limit: usize,
    data: Option<Result<Vec<LatestRun>, ApiError>>,
}

impl LatestRunsView {
    /// Build the list and load `limit` runs.
    pub fn new(limit: usize, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut v = LatestRunsView { limit, data: None };
        v.reload(cx);
        v
    }

    /// Fetch again (runs changed).
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        fetch::<Vec<LatestRun>, _, _>(
            cx,
            format!("/runs/latest?limit={}", self.limit),
            |this, res, cx| {
                this.data = Some(res);
                cx.notify();
            },
        );
    }
}

impl Render for LatestRunsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let count = match &self.data {
            Some(Ok(d)) => Some(d.len()),
            _ => None,
        };
        let body: AnyElement = match &self.data {
            Some(Err(e)) => note(&t, NoteTone::Bad, e.message.clone()).into_any_element(),
            None => hint(&t, "Loading…").into_any_element(),
            Some(Ok(d)) if d.is_empty() => {
                hint(&t, "No runs in any project yet.").into_any_element()
            }
            Some(Ok(d)) => list(
                &t,
                d.iter().enumerate().map(|(i, r)| {
                    let id = r.run.id.clone();
                    let merged = r.run.merged == Some(true);
                    let (label, tone) = run_state(r.run.status, merged);
                    run_card(
                        &t,
                        ("latest", i),
                        (r.run.status, merged),
                        r.title.clone(),
                        Badge::new(label, tone),
                        meta_line(
                            &t,
                            Some(&r.project_name),
                            vec![local_stamp(&r.run.created_at)],
                            None,
                        ),
                        move |_, cx| navigate(&format!("/runs/{id}"), cx),
                    )
                }),
            )
            .into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(12.0))
                    .font_weight(FontWeight(600.0))
                    .text_color(t.text_faint)
                    .child("LATEST RUNS")
                    .children(
                        count.map(|n| div().font_weight(FontWeight(500.0)).child(n.to_string())),
                    ),
            )
            .child(body)
    }
}

pub(super) fn list(t: &Theme, cards: impl Iterator<Item = AnyElement>) -> gpui::Div {
    let _ = t;
    div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .w_full()
        .max_w(px(1240.0))
        .children(cards)
}

/// Colour of a run's status icon.
pub(super) fn status_color(t: &Theme, status: RunStatus, merged: bool) -> Hsla {
    if merged {
        return t.st_ok;
    }
    match status {
        RunStatus::Queued | RunStatus::Running => t.st_run,
        RunStatus::AwaitingApproval | RunStatus::Interrupted => t.st_warn,
        RunStatus::Completed => t.st_ok,
        RunStatus::Failed => t.st_bad,
        RunStatus::Cancelled => t.st_idle,
    }
}
