//! Crew page (`Crew.tsx`): working runs as compact cards, the latest runs of every project, and one
//! run's crew drawn as the orchestrator in the middle with the agents it called around it.

use std::time::Duration;

use chrono::{DateTime, FixedOffset, Local};
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, FontWeight, Hsla, IntoElement, PathBuilder, Render,
    Subscription, Window, canvas, div, point, px,
};

use crate::api::{ApiError, fetch};
use crate::components::badge::{Badge, Tone};
use crate::components::icons::{IconName, icon, status_icon};
use crate::route::navigate;
use crate::state::AppState;
use crate::theme::{Theme, with_alpha};
use crate::types::{InvocationStatus, LatestRun, Run, RunStatus};
use crate::util::{duration, first_line};

use super::dialogs::{BtnKind, NoteTone, btn, hint, note};
use super::library::{agent_box, content_width};

/// How one called agent is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeState {
    /// An invocation is running.
    Working,
    /// Its last call finished.
    Done,
    /// Its last call failed.
    Failed,
    /// Its last call was cancelled.
    Stopped,
}

/// One agent the run has called.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    /// Agent name.
    pub name: String,
    /// State of its latest call.
    pub state: NodeState,
    /// How many times it was called.
    pub calls: usize,
    /// Label of the running or latest call.
    pub label: String,
    /// What the running call is doing now.
    pub activity: Option<String>,
}

/// Whether the run is working (queued or running).
pub fn is_live(r: &Run) -> bool {
    matches!(r.status, RunStatus::Running | RunStatus::Queued)
}

/// Each agent this run has called, in order of first call, with what it is doing now or last did.
pub fn crew_nodes(run: &Run) -> Vec<Node> {
    let calls: Vec<_> = run
        .invocations
        .iter()
        .filter(|i| !i.agent.is_empty() && i.agent != "orchestrator")
        .collect();
    let mut names: Vec<&str> = Vec::new();
    for c in &calls {
        if !names.contains(&c.agent.as_str()) {
            names.push(&c.agent);
        }
    }
    names
        .into_iter()
        .filter_map(|name| {
            let mine: Vec<_> = calls.iter().filter(|c| c.agent == name).collect();
            let running = mine.iter().find(|c| c.status == InvocationStatus::Running);
            let last = running.or(mine.last())?;
            let state = if running.is_some() {
                NodeState::Working
            } else {
                match last.status {
                    InvocationStatus::Failed => NodeState::Failed,
                    InvocationStatus::Done => NodeState::Done,
                    _ => NodeState::Stopped,
                }
            };
            Some(Node {
                name: name.to_string(),
                state,
                calls: mine.len(),
                label: last.label.clone(),
                activity: running.and_then(|r| r.activity.clone()),
            })
        })
        .collect()
}

/// Runs the list shows: every working run (oldest first), else the most recent run.
pub fn crew_runs(runs: &[Run]) -> Vec<Run> {
    let mut sorted: Vec<Run> = runs.to_vec();
    sorted.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    let mut live: Vec<Run> = sorted.iter().filter(|r| is_live(r)).cloned().collect();
    live.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    if live.is_empty() {
        sorted.into_iter().take(1).collect()
    } else {
        live
    }
}

/// The short "what is happening now" line of a run.
pub fn crew_doing(run: &Run) -> Option<String> {
    if !is_live(run) {
        return None;
    }
    let working = crew_nodes(run)
        .iter()
        .filter(|n| n.state == NodeState::Working)
        .count();
    Some(if working > 0 {
        format!(
            "{working} agent{} working",
            if working == 1 { "" } else { "s" }
        )
    } else if run.status == RunStatus::Queued {
        "Waiting to start".to_string()
    } else {
        "Orchestrator is planning".to_string()
    })
}

/// Topbar subtitle: how many runs are working.
pub fn crew_subtitle(runs: &[Run]) -> String {
    let live = runs.iter().filter(|r| is_live(r)).count();
    if live > 0 {
        format!("{live} working")
    } else {
        "nothing working".to_string()
    }
}

/// Path-like words shortened to their last segment: `/a/b/c.ts` to `c.ts`.
///
/// Mirrors the web regex `(?:\/[^\s/]+)+\/([^\s/]+)`: a chain of two or more `/segment` parts is replaced by
/// its last segment; a single `/segment` stays.
pub fn shorten(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let seg = |mut j: usize| -> usize {
        let start = j;
        while j < chars.len() && chars[j] != '/' && !chars[j].is_whitespace() {
            j += 1;
        }
        j - start
    };
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '/' {
            let mut j = i;
            let mut segs: Vec<(usize, usize)> = Vec::new();
            while j < chars.len() && chars[j] == '/' {
                let n = seg(j + 1);
                if n == 0 {
                    break;
                }
                segs.push((j + 1, j + 1 + n));
                j += 1 + n;
            }
            if segs.len() >= 2 {
                if let Some(&(a, b)) = segs.last() {
                    out.extend(&chars[a..b]);
                }
                i = j;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Centre of node `k` of `n` on an ellipse filling a `w` x `h` stage; the first agent sits at the top.
pub fn star_point(k: usize, n: usize, w: f32, h: f32) -> (f32, f32) {
    let a = 2.0 * std::f32::consts::PI * k as f32 / n.max(1) as f32 - std::f32::consts::FRAC_PI_2;
    (w * (0.5 + 0.38 * a.cos()), h * (0.5 + 0.44 * a.sin()))
}

/// Label and tone of a run's badge (`runState` in `icons.tsx`).
pub fn run_state(status: RunStatus, merged: bool) -> (&'static str, Tone) {
    match status {
        RunStatus::Queued | RunStatus::Running => ("Working", Tone::Run),
        RunStatus::AwaitingApproval => ("Has a question", Tone::Warn),
        RunStatus::Failed => ("Failed", Tone::Bad),
        RunStatus::Interrupted => ("Interrupted", Tone::Warn),
        RunStatus::Completed if merged => ("Merged", Tone::Accent),
        RunStatus::Completed => ("Ready to merge", Tone::Ok),
        RunStatus::Cancelled => ("Cancelled", Tone::Muted),
    }
}

/// Colour of a run's status icon.
fn status_color(t: &Theme, status: RunStatus, merged: bool) -> Hsla {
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

fn node_status(state: NodeState) -> RunStatus {
    match state {
        NodeState::Working => RunStatus::Running,
        NodeState::Done => RunStatus::Completed,
        NodeState::Failed => RunStatus::Failed,
        NodeState::Stopped => RunStatus::Cancelled,
    }
}

/// `new Date(iso).toLocaleString()` in `en-US` style, from a parsed time.
pub fn format_stamp(dt: &DateTime<FixedOffset>) -> String {
    dt.format("%-m/%-d/%Y, %-I:%M:%S %p").to_string()
}

/// A timestamp in local time; the raw text if it does not parse.
pub fn local_stamp(iso: &str) -> String {
    DateTime::parse_from_rfc3339(iso).map_or_else(
        |_| iso.to_string(),
        |d| format_stamp(&d.with_timezone(&Local).fixed_offset()),
    )
}

/// The centre node's second line.
pub fn center_text(run: &Run, orchestrator_activity: Option<&str>) -> String {
    if is_live(run) {
        shorten(orchestrator_activity.unwrap_or("Thinking…"))
    } else if run.status == RunStatus::Completed {
        "Done".to_string()
    } else {
        format!("{:?}", run.status)
            .chars()
            .enumerate()
            .flat_map(|(i, c)| {
                if c.is_uppercase() && i > 0 {
                    vec!['_', c.to_ascii_lowercase()]
                } else {
                    vec![c.to_ascii_lowercase()]
                }
            })
            .collect::<String>()
            .replace('_', " ")
    }
}

fn agent_label(name: &str) -> String {
    name.split('-')
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn block(t: &Theme) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .rounded(t.radius)
        .border_1()
        .border_color(t.border2)
        .bg(t.surface)
}

fn run_card(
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

fn run_meta(t: &Theme, state: &AppState, run: &Run) -> AnyElement {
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

fn list(t: &Theme, cards: impl Iterator<Item = AnyElement>) -> gpui::Div {
    let _ = t;
    div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .w_full()
        .max_w(px(1240.0))
        .children(cards)
}

/// The Crew page.
pub struct CrewView {
    /// Run whose crew is open (`/crew?run=<id>`).
    pub run: Option<String>,
    state: Entity<AppState>,
    latest: Entity<LatestRunsView>,
    runs_key: String,
    _subs: Vec<Subscription>,
}

/// Changes whenever a run appears or changes status (the Latest list refetches then).
pub fn runs_key(runs: &[Run]) -> String {
    runs.iter()
        .map(|r| format!("{}{:?}", r.id, r.status))
        .collect::<Vec<_>>()
        .join(",")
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

/// The stage: lines from the orchestrator to each agent, and the nodes.
fn star(t: &Theme, run: &Run, nodes: &[Node], window: &Window) -> AnyElement {
    let vw: f32 = window.viewport_size().width.into();
    let vh: f32 = window.viewport_size().height.into();
    let narrow = vw <= 900.0;
    let (mx, my) = if narrow { (56.0, 40.0) } else { (110.0, 40.0) };
    // The page's content is capped at 1240px: size the stage to that, not the window, or it overflows to the right.
    let avail = content_width(window, t).min(1240.0);
    let w = (avail - 2.0 * mx).max(240.0);
    let h = if narrow {
        w
    } else {
        (w * 9.0 / 16.0).max(440.0).min((vh - 250.0).max(440.0))
    };
    let (node_w, node_h, center_w, center_h) = if narrow {
        (132.0, 44.0, 150.0, 52.0)
    } else {
        (210.0, 54.0, 240.0, 66.0)
    };
    let live = is_live(run);
    let merged = run.merged == Some(true);
    let orch = run
        .invocations
        .iter()
        .rev()
        .find(|i| i.agent == "orchestrator");
    let pts: Vec<(f32, f32)> = (0..nodes.len())
        .map(|k| star_point(k, nodes.len(), w, h))
        .collect();
    let line_style: Vec<(Hsla, f32, bool)> = nodes
        .iter()
        .map(|n| match n.state {
            NodeState::Working => (t.info, 1.5, true),
            NodeState::Done => (with_alpha(t.ok, 0.35), 1.0, false),
            NodeState::Failed => (with_alpha(t.err, 0.45), 1.0, false),
            NodeState::Stopped => (t.border2, 1.0, false),
        })
        .collect();
    let lines = {
        let pts = pts.clone();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let o = bounds.origin;
                let center = point(o.x + px(w / 2.0), o.y + px(h / 2.0));
                for ((x, y), (color, width, dashed)) in pts.iter().zip(&line_style) {
                    let mut b = PathBuilder::stroke(px(*width));
                    if *dashed {
                        b = b.dash_array(&[px(4.0), px(5.0)]);
                    }
                    b.move_to(center);
                    b.line_to(point(o.x + px(*x), o.y + px(*y)));
                    if let Ok(path) = b.build() {
                        window.paint_path(path, *color);
                    }
                }
            },
        )
        .absolute()
        .size_full()
    };

    let center = node_box(
        t,
        center_w,
        true,
        if live { t.info } else { t.border2 },
        if live { 0.5 } else { 1.0 },
    )
    .left(px(w / 2.0 - center_w / 2.0))
    .top(px(h / 2.0 - center_h / 2.0))
    .child(agent_box(t, "orchestrator", 16.0))
    .child(
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(FontWeight(600.0))
                    .child("Orchestrator"),
            )
            .child(
                div()
                    .truncate()
                    .text_size(px(12.0))
                    .text_color(t.text_faint)
                    .child(center_text(run, orch.and_then(|o| o.activity.as_deref()))),
            ),
    )
    .child(status_icon(run.status, 14.0).text_color(status_color(t, run.status, merged)));

    let node_els = nodes.iter().zip(&pts).map(|(n, (x, y))| {
        let border = match n.state {
            NodeState::Working => with_alpha(t.info, 0.6),
            NodeState::Failed => with_alpha(t.err, 0.5),
            _ => t.border,
        };
        let sub = if n.state == NodeState::Working {
            shorten(n.activity.as_deref().unwrap_or(if n.label.is_empty() {
                "Working…"
            } else {
                &n.label
            }))
        } else {
            n.label.clone()
        };
        node_box(t, node_w, false, border, 1.0)
            .left(px(x - node_w / 2.0))
            .top(px(y - node_h / 2.0))
            .when(n.state == NodeState::Stopped, |d| d.opacity(0.6))
            .child(agent_box(t, &n.name, 16.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(
                        // The name truncates; the call count keeps its width so "×2" is never cut to "×".
                        div()
                            .flex()
                            .items_baseline()
                            .min_w_0()
                            .text_size(px(13.0))
                            .font_weight(FontWeight(550.0))
                            .child(div().min_w_0().truncate().child(agent_label(&n.name)))
                            .children((n.calls > 1).then(|| {
                                div()
                                    .flex_none()
                                    .ml(px(5.0))
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight(500.0))
                                    .text_color(t.text_faint)
                                    .child(format!("×{}", n.calls))
                            })),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(if n.state == NodeState::Working {
                                11.5
                            } else {
                                12.0
                            }))
                            .text_color(if n.state == NodeState::Working {
                                t.text_dim
                            } else {
                                t.text_faint
                            })
                            .when(n.state == NodeState::Working, |d| {
                                d.font_family(t.font_mono.clone())
                            })
                            .child(sub),
                    ),
            )
            .child({
                let s = node_status(n.state);
                status_icon(s, 14.0).text_color(status_color(t, s, false))
            })
    });

    div()
        .relative()
        .w(px(w))
        .h(px(h))
        .mx(px(mx))
        .my(px(my))
        .child(lines)
        .child(center)
        .children(node_els)
        .children(nodes.is_empty().then(|| {
            div()
                .absolute()
                .left(px(w / 2.0 - 70.0))
                .top(px(h / 2.0 + 48.0))
                .child(hint(t, "No agents called yet"))
        }))
        .into_any_element()
}

fn node_box(t: &Theme, width: f32, center: bool, border: Hsla, _a: f32) -> gpui::Div {
    div()
        .absolute()
        .flex()
        .items_center()
        .gap(px(10.0))
        .w(px(width))
        .px(px(if center { 14.0 } else { 11.0 }))
        .py(px(if center { 12.0 } else { 9.0 }))
        .rounded(t.radius)
        .border_1()
        .border_color(border)
        .bg(if center { t.surface2 } else { t.surface })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Invocation;

    fn inv(
        agent: &str,
        status: InvocationStatus,
        label: &str,
        activity: Option<&str>,
    ) -> Invocation {
        serde_json::from_value(serde_json::json!({
            "id": format!("i-{agent}-{label}"),
            "agent": agent,
            "model": "sonnet",
            "label": label,
            "status": match status {
                InvocationStatus::Running => "running",
                InvocationStatus::Done => "done",
                InvocationStatus::Failed => "failed",
                InvocationStatus::Cancelled => "cancelled",
            },
            "startedAt": "2026-01-01T00:00:00Z",
            "activity": activity,
        }))
        .expect("invocation")
    }

    fn run(
        id: &str,
        status: RunStatus,
        created: &str,
        updated: &str,
        invs: Vec<Invocation>,
    ) -> Run {
        let mut r: Run = serde_json::from_value(serde_json::json!({
            "id": id, "projectId": "p", "prompt": "do it\nmore", "status": "running",
            "createdAt": created, "updatedAt": updated, "baseBranch": "main", "baseCommit": "c",
            "branch": "b", "worktree": "w", "artifactsDir": "a",
        }))
        .expect("run");
        r.status = status;
        r.invocations = invs;
        r
    }

    #[test]
    fn nodes_follow_first_call_order_and_prefer_the_running_call() {
        let r = run(
            "r",
            RunStatus::Running,
            "a",
            "b",
            vec![
                inv("orchestrator", InvocationStatus::Running, "plan", None),
                inv("pm", InvocationStatus::Done, "spec", None),
                inv("engineer", InvocationStatus::Failed, "build", None),
                inv(
                    "pm",
                    InvocationStatus::Running,
                    "review spec",
                    Some("Read: /a/b/c.md"),
                ),
                inv("engineer", InvocationStatus::Cancelled, "retry", None),
            ],
        );
        let n = crew_nodes(&r);
        assert_eq!(
            n.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(),
            ["pm", "engineer"]
        );
        assert_eq!((n[0].state, n[0].calls), (NodeState::Working, 2));
        assert_eq!(n[0].label, "review spec");
        assert_eq!(n[0].activity.as_deref(), Some("Read: /a/b/c.md"));
        assert_eq!(
            (n[1].state, n[1].label.as_str()),
            (NodeState::Stopped, "retry")
        );
        assert_eq!(crew_doing(&r).as_deref(), Some("1 agent working"));
    }

    #[test]
    fn doing_line_covers_planning_queued_and_finished() {
        let planning = run("r", RunStatus::Running, "a", "b", vec![]);
        assert_eq!(
            crew_doing(&planning).as_deref(),
            Some("Orchestrator is planning")
        );
        let queued = run("r", RunStatus::Queued, "a", "b", vec![]);
        assert_eq!(crew_doing(&queued).as_deref(), Some("Waiting to start"));
        let done = run("r", RunStatus::Completed, "a", "b", vec![]);
        assert_eq!(crew_doing(&done), None);
        let two = run(
            "r",
            RunStatus::Running,
            "a",
            "b",
            vec![
                inv("pm", InvocationStatus::Running, "x", None),
                inv("engineer", InvocationStatus::Running, "y", None),
            ],
        );
        assert_eq!(crew_doing(&two).as_deref(), Some("2 agents working"));
    }

    #[test]
    fn list_shows_working_runs_oldest_first_else_the_latest() {
        let runs = vec![
            run(
                "old-done",
                RunStatus::Completed,
                "2026-01-01",
                "2026-01-02",
                vec![],
            ),
            run(
                "late",
                RunStatus::Running,
                "2026-01-05",
                "2026-01-06",
                vec![],
            ),
            run(
                "early",
                RunStatus::Queued,
                "2026-01-03",
                "2026-01-04",
                vec![],
            ),
        ];
        let ids: Vec<_> = crew_runs(&runs).into_iter().map(|r| r.id).collect();
        assert_eq!(ids, ["early", "late"]);
        let quiet = vec![
            run("a", RunStatus::Completed, "1", "2026-01-02", vec![]),
            run("b", RunStatus::Failed, "2", "2026-01-09", vec![]),
        ];
        assert_eq!(crew_runs(&quiet)[0].id, "b");
        assert!(crew_runs(&[]).is_empty());
        assert_eq!(crew_subtitle(&runs), "2 working");
        assert_eq!(crew_subtitle(&quiet), "nothing working");
    }

    #[test]
    fn shorten_matches_the_web_regex() {
        assert_eq!(shorten("Edit: /Users/me/app/src/main.rs"), "Edit: main.rs");
        assert_eq!(shorten("Read /a/b and /c/d.txt"), "Read b and d.txt");
        assert_eq!(
            shorten("Edit: src/app.ts"),
            "Edit: src/app.ts",
            "one slash stays"
        );
        assert_eq!(shorten("go to /tmp now"), "go to /tmp now");
        assert_eq!(
            shorten("src/a/b.ts"),
            "srcb.ts",
            "the regex matches from the first slash"
        );
        assert_eq!(shorten("a//b"), "a//b");
        assert_eq!(shorten("/a/b/"), "b/");
        assert_eq!(shorten(""), "");
    }

    #[test]
    fn ring_starts_at_the_top_and_fills_the_stage() {
        let (x, y) = star_point(0, 4, 1000.0, 500.0);
        assert!(
            (x - 500.0).abs() < 0.01 && (y - 30.0).abs() < 0.01,
            "{x} {y}"
        );
        let (x, y) = star_point(1, 4, 1000.0, 500.0);
        assert!((x - 880.0).abs() < 0.01 && (y - 250.0).abs() < 0.01);
        let (x, y) = star_point(0, 0, 100.0, 100.0);
        assert!(x.is_finite() && y.is_finite());
    }

    #[test]
    fn run_states_match_the_board_labels() {
        assert_eq!(run_state(RunStatus::Running, false), ("Working", Tone::Run));
        assert_eq!(
            run_state(RunStatus::Completed, true),
            ("Merged", Tone::Accent)
        );
        assert_eq!(
            run_state(RunStatus::Completed, false),
            ("Ready to merge", Tone::Ok)
        );
        assert_eq!(
            run_state(RunStatus::AwaitingApproval, false).0,
            "Has a question"
        );
        assert_eq!(run_state(RunStatus::Cancelled, false).1, Tone::Muted);
    }

    #[test]
    fn center_text_for_each_state() {
        let live = run("r", RunStatus::Running, "a", "b", vec![]);
        assert_eq!(center_text(&live, Some("Edit: /a/b/c.rs")), "Edit: c.rs");
        assert_eq!(center_text(&live, None), "Thinking…");
        let done = run("r", RunStatus::Completed, "a", "b", vec![]);
        assert_eq!(center_text(&done, None), "Done");
        let waiting = run("r", RunStatus::AwaitingApproval, "a", "b", vec![]);
        assert_eq!(center_text(&waiting, None), "awaiting approval");
    }

    #[test]
    fn stamps_and_keys() {
        let d = DateTime::parse_from_rfc3339("2026-03-04T15:05:09+00:00").expect("date");
        assert_eq!(format_stamp(&d), "3/4/2026, 3:05:09 PM");
        assert_eq!(local_stamp("not a date"), "not a date");
        let a = run("x", RunStatus::Running, "a", "b", vec![]);
        let mut b = a.clone();
        assert_eq!(
            runs_key(std::slice::from_ref(&a)),
            runs_key(std::slice::from_ref(&b))
        );
        b.status = RunStatus::Completed;
        assert_ne!(runs_key(&[a]), runs_key(&[b]));
        assert_eq!(agent_label("backend-engineer"), "Backend Engineer");
    }
}
