//! Run presentation shared by the board, the run page and chats: state and tone mapping, agent and status
//! icons, small page building blocks (topbar, block, note), and the live run card shown inside a chat.

use std::collections::HashMap;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    Animation, AnimationExt, AnyElement, App, AppContext, Context, Div, ElementId, Entity,
    FontWeight, Hsla, SharedString, Transformation, WeakEntity, Window, div, percentage, px, svg,
};
use serde_json::Value;

use crate::api::{ApiError, Client};

use crate::components::badge::{Badge, Tone};
use crate::components::icons::{IconName, icon};
use crate::route::navigate;
use crate::state::{AppEvent, AppState};
use crate::theme::{Theme, with_alpha};
use crate::types::{InvocationStatus, Run, RunStatus};
use crate::util::first_line;

/// Board column a run sits in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    /// Agents are working.
    Working,
    /// Waiting for the user.
    Needs,
    /// Finished, not merged.
    Ready,
    /// Merged or cancelled.
    Done,
}

/// Colour family of a run state (`c-blue`, `c-red`, ...).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateTone {
    /// Working.
    Blue,
    /// Failed.
    Red,
    /// Needs attention.
    Amber,
    /// Ready.
    Green,
    /// Merged.
    Violet,
    /// Cancelled or pending.
    Muted,
}

impl StateTone {
    /// Text colour: the muted `--st-*` set.
    pub fn color(self, t: &Theme) -> Hsla {
        match self {
            StateTone::Blue => t.st_run,
            StateTone::Red => t.st_bad,
            StateTone::Amber => t.st_warn,
            StateTone::Green => t.st_ok,
            StateTone::Violet => t.st_done,
            StateTone::Muted => t.st_idle,
        }
    }

    /// The matching [`Badge`] tone.
    pub fn badge(self) -> Tone {
        match self {
            StateTone::Blue => Tone::Run,
            StateTone::Red => Tone::Bad,
            StateTone::Amber => Tone::Warn,
            StateTone::Green => Tone::Ok,
            StateTone::Violet => Tone::Accent,
            StateTone::Muted => Tone::Muted,
        }
    }
}

/// Column, colour and short label of a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RunState {
    /// Board column.
    pub column: Column,
    /// Colour family.
    pub tone: StateTone,
    /// Short label.
    pub label: &'static str,
}

/// True when the run was merged into its base branch.
pub fn is_merged(run: &Run) -> bool {
    run.merged == Some(true)
}

/// Board column + colour + label for a run (`runState` in `icons.tsx`).
pub fn run_state(run: &Run) -> RunState {
    let (column, tone, label) = match run.status {
        RunStatus::Queued | RunStatus::Running => (Column::Working, StateTone::Blue, "Working"),
        RunStatus::AwaitingApproval => (Column::Needs, StateTone::Amber, "Has a question"),
        RunStatus::Failed => (Column::Needs, StateTone::Red, "Failed"),
        RunStatus::Interrupted => (Column::Needs, StateTone::Amber, "Interrupted"),
        RunStatus::Completed if is_merged(run) => (Column::Done, StateTone::Violet, "Merged"),
        RunStatus::Completed => (Column::Ready, StateTone::Green, "Ready to merge"),
        RunStatus::Cancelled => (Column::Done, StateTone::Muted, "Cancelled"),
    };
    RunState {
        column,
        tone,
        label,
    }
}

/// Which status icon to draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusKind {
    /// Spinning loader.
    Running,
    /// Pause circle (question or interrupted).
    Paused,
    /// Check circle.
    Done,
    /// Cross circle.
    Failed,
    /// Slashed circle.
    Cancelled,
    /// Dot circle.
    Pending,
}

impl StatusKind {
    /// Icon of a run: merged runs show done.
    pub fn of_run(run: &Run) -> Self {
        if is_merged(run) {
            StatusKind::Done
        } else {
            StatusKind::from(run.status)
        }
    }

    /// Colour family.
    pub fn tone(self) -> StateTone {
        match self {
            StatusKind::Running => StateTone::Blue,
            StatusKind::Paused => StateTone::Amber,
            StatusKind::Done => StateTone::Green,
            StatusKind::Failed => StateTone::Red,
            StatusKind::Cancelled | StatusKind::Pending => StateTone::Muted,
        }
    }

    fn icon(self) -> IconName {
        match self {
            StatusKind::Running => IconName::Loader,
            StatusKind::Paused => IconName::PauseCircle,
            StatusKind::Done => IconName::CircleCheck,
            StatusKind::Failed => IconName::CircleX,
            StatusKind::Cancelled => IconName::CircleSlash,
            StatusKind::Pending => IconName::CircleDot,
        }
    }
}

impl From<RunStatus> for StatusKind {
    fn from(s: RunStatus) -> Self {
        match s {
            RunStatus::Queued | RunStatus::Running => StatusKind::Running,
            RunStatus::AwaitingApproval | RunStatus::Interrupted => StatusKind::Paused,
            RunStatus::Completed => StatusKind::Done,
            RunStatus::Failed => StatusKind::Failed,
            RunStatus::Cancelled => StatusKind::Cancelled,
        }
    }
}

impl From<InvocationStatus> for StatusKind {
    fn from(s: InvocationStatus) -> Self {
        match s {
            InvocationStatus::Running => StatusKind::Running,
            InvocationStatus::Done => StatusKind::Done,
            InvocationStatus::Failed => StatusKind::Failed,
            InvocationStatus::Cancelled => StatusKind::Cancelled,
        }
    }
}

/// A status icon in its tone colour; the running loader spins unless motion is reduced.
pub fn status_el(t: &Theme, kind: StatusKind, size: f32, key: impl Into<ElementId>) -> AnyElement {
    let ico = icon(kind.icon(), size).text_color(kind.tone().color(t));
    if kind == StatusKind::Running && !t.reduced_motion {
        ico.with_animation(
            key,
            Animation::new(Duration::from_secs(1)).repeat(),
            |s, delta| s.with_transformation(Transformation::rotate(percentage(delta))),
        )
        .into_any_element()
    } else {
        ico.into_any_element()
    }
}

/// The status pill used on the board, crew pages and the run header.
pub fn status_badge(run: &Run) -> Badge {
    let s = run_state(run);
    Badge::new(s.label, s.tone.badge())
}

/// Display name of an agent.
pub fn agent_label(agent: &str) -> &str {
    if agent == "orchestrator" {
        "Orchestrator"
    } else {
        agent
    }
}

/// Lucide file under `assets/icons/` for an agent (`AGENTS` in `icons.tsx`; unknown agents get the bot).
pub fn agent_icon_path(name: &str) -> &'static str {
    match name {
        "orchestrator" => "icons/crown.svg",
        "product-manager" => "icons/clipboard-list.svg",
        "designer" => "icons/palette.svg",
        "architect" => "icons/network.svg",
        "backend-engineer" => "icons/server.svg",
        "frontend-engineer" => "icons/monitor.svg",
        "engineer" => "icons/wrench.svg",
        "tester" => "icons/flask-conical.svg",
        "reviewer" => "icons/scan-eye.svg",
        "devops-engineer" => "icons/container.svg",
        "ux-writer" => "icons/pen-line.svg",
        "security-reviewer" => "icons/shield-check.svg",
        "tech-lead" => "icons/compass.svg",
        "engineering-manager" => "icons/calendar-check.svg",
        "ceo" => "icons/building-2.svg",
        "cto" => "icons/cpu.svg",
        "cfo" => "icons/landmark.svg",
        "cmo" => "icons/megaphone.svg",
        "copywriter" => "icons/pen-tool.svg",
        "seo-specialist" => "icons/search-check.svg",
        "growth-marketer" => "icons/trending-up.svg",
        _ => "icons/bot.svg",
    }
}

/// The agent icon box: 22px (28px when `large`), agent colour at 13% behind the glyph.
pub fn agent_icon(t: &Theme, name: &str, large: bool) -> Div {
    let color = t.agent_color(name);
    let (boxed, glyph) = if large { (28.0, 16.0) } else { (22.0, 13.0) };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(boxed))
        .rounded(t.radius)
        .bg(with_alpha(color, 0.13))
        .child(
            svg()
                .path(agent_icon_path(name))
                .size(px(glyph))
                .text_color(color),
        )
}

/// Shorten absolute paths in activity text to file names (`/a/b/c.ts` becomes `c.ts`).
pub fn shorten(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('/') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let (segments, consumed) = path_chain(tail);
        if segments.len() >= 2 {
            out.push_str(segments[segments.len() - 1]);
            rest = &tail[consumed..];
        } else {
            out.push('/');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

/// Leading `/seg/seg...` run of `s` (segments without whitespace or slashes) and its byte length.
fn path_chain(s: &str) -> (Vec<&str>, usize) {
    let mut segments = Vec::new();
    let mut pos = 0;
    while s[pos..].starts_with('/') {
        let body = &s[pos + 1..];
        let len = body
            .find(|c: char| c == '/' || c.is_whitespace())
            .unwrap_or(body.len());
        if len == 0 {
            break;
        }
        segments.push(&body[..len]);
        pos += 1 + len;
    }
    (segments, pos)
}

/// Call the API from an event handler (no `Context` at hand) and hand the reply to `on` on the view.
/// The reply is dropped when the view is gone.
pub fn call_on<V: 'static>(
    this: WeakEntity<V>,
    cx: &mut App,
    method: &'static str,
    route: String,
    body: Option<Value>,
    on: impl FnOnce(&mut V, Result<Value, ApiError>, &mut Context<V>) + 'static,
) {
    let client = cx.global::<Client>().clone();
    cx.spawn(async move |cx| {
        let res = cx
            .background_spawn(async move { client.send::<Value>(method, &route, body) })
            .await;
        this.update(cx, move |view, cx| on(view, res, cx)).ok();
    })
    .detach();
}

// ---------------------------------------------------------------- page building blocks

/// Page header: the shell's `Topbar` (hamburger on narrow windows, logo at the right) in a plain div.
pub fn topbar(
    _t: &Theme,
    icon: Option<AnyElement>,
    title: impl Into<SharedString>,
    sub: Option<SharedString>,
    actions: Vec<AnyElement>,
) -> Div {
    let mut bar = crate::app::Topbar::new(title).actions(actions);
    if let Some(i) = icon {
        bar = bar.icon(i);
    }
    if let Some(s) = sub {
        bar = bar.subtitle(s);
    }
    div().flex_none().child(bar)
}

/// Which accent a [`block`] border takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    /// Plain `--line-2` border.
    Plain,
    /// `.needs`: warn border, hatched head.
    Needs,
    /// `.bad`: bad border.
    Bad,
}

/// `.block`: card surface with a control border (`needs` and `bad` recolour it).
pub fn block(t: &Theme, kind: BlockKind) -> Div {
    let border = match kind {
        BlockKind::Plain => t.border2,
        BlockKind::Needs => with_alpha(t.st_warn, 0.7),
        BlockKind::Bad => with_alpha(t.st_bad, 0.6),
    };
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .overflow_hidden()
        .bg(t.surface)
        .border_1()
        .border_color(border)
        .rounded(t.radius)
}

/// `.block-head`: icon, title and an optional aside, hatched for [`BlockKind::Needs`].
pub fn block_head(t: &Theme, kind: BlockKind, children: Vec<AnyElement>) -> Div {
    let head = div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .px(px(16.0))
        .py(px(12.0))
        .border_b_1()
        .border_color(t.border)
        .children(children);
    if kind == BlockKind::Needs {
        head.bg(gpui::pattern_slash(with_alpha(t.st_warn, 0.10), 8.0, 16.0))
    } else {
        head
    }
}

/// Tone of a [`note`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteKind {
    /// Red.
    Bad,
    /// Amber.
    Warn,
    /// Blue.
    Info,
}

/// `.note`: a tinted one-box message.
pub fn note(t: &Theme, kind: NoteKind, text: impl Into<SharedString>) -> Div {
    let (base, fg, bg_a, border_a) = match kind {
        NoteKind::Bad => (t.err, t.err_fg, 0.08, 0.30),
        NoteKind::Warn => (t.warn, t.warn_fg, 0.08, 0.30),
        NoteKind::Info => (t.info, t.info_fg, 0.08, 0.25),
    };
    div()
        .px(px(12.0))
        .py(px(10.0))
        .rounded(t.radius)
        .border_1()
        .border_color(with_alpha(base, border_a))
        .bg(with_alpha(base, bg_a))
        .text_color(fg)
        .text_size(px(13.0))
        .child(text_of(text))
}

fn text_of(text: impl Into<SharedString>) -> SharedString {
    text.into()
}

/// `.hint`: 12.5px faint text.
pub fn hint(t: &Theme, text: impl Into<SharedString>) -> Div {
    div()
        .text_color(t.text_faint)
        .text_size(px(12.5))
        .child(text_of(text))
}

/// `.chip`: small pill button base (add `id` and `on_click` at the call site).
pub fn chip(t: &Theme) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .px(px(9.0))
        .py(px(3.0))
        .rounded(t.radius)
        .border_1()
        .border_color(t.border2)
        .bg(t.tint_sm)
        .text_color(t.text_dim)
        .text_size(px(12.0))
        .cursor_pointer()
        .hover(|s| s.bg(t.tint_hover).text_color(t.text))
}

/// Look of a `.btn`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BtnKind {
    /// Tinted, bordered.
    Default,
    /// Primary: accent fill (`.light`).
    Light,
    /// Transparent until hovered.
    Ghost,
    /// Red.
    Danger,
}

/// `.btn` base: add an `id`, children and `on_click` at the call site.
pub fn btn(t: &Theme, kind: BtnKind) -> Div {
    let base = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(7.0))
        .px(px(12.0))
        .py(t.pad_btn_y)
        .rounded(t.radius)
        .border_1()
        .font_weight(FontWeight::MEDIUM)
        .text_size(t.font_size - px(1.0))
        .cursor_pointer();
    match kind {
        BtnKind::Default => base
            .border_color(t.border2)
            .bg(t.tint)
            .hover(|s| s.bg(t.tint_hover)),
        BtnKind::Light => base
            .border_color(t.accent)
            .bg(t.accent)
            .text_color(t.accent_fg)
            .hover(|s| s.bg(t.accent_hover).border_color(t.accent_hover)),
        BtnKind::Ghost => base
            .border_color(gpui::transparent_black())
            .text_color(t.text_dim)
            .hover(|s| s.bg(t.tint).text_color(t.text)),
        BtnKind::Danger => base
            .border_color(with_alpha(t.err, 0.4))
            .bg(with_alpha(t.err, 0.08))
            .text_color(t.err_fg)
            .hover(|s| s.bg(t.err).border_color(t.err).text_color(gpui::white())),
    }
}

/// A one-line error under an action (`.action-error`).
pub fn action_error(t: &Theme, text: impl Into<SharedString>) -> Div {
    div()
        .text_color(t.err)
        .text_size(px(12.5))
        .child(text_of(text))
}

// ---------------------------------------------------------------- the run card in a chat

/// Text and tint of the card for a run, as pure data (what `RunCard` in `RunCard.tsx` decides).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardModel {
    /// First line of the prompt.
    pub title: String,
    /// Run branch, when set.
    pub branch: Option<String>,
    /// Running agents with what each is doing.
    pub agents: Vec<(String, String)>,
    /// Status sentence for questions and finished runs.
    pub say: Option<String>,
    /// Error of a stopped run.
    pub error: Option<String>,
    /// Border accent.
    pub kind: BlockKind,
}

/// Build the [`CardModel`]; `last` is the latest tool action per invocation id.
pub fn card_model(run: &Run, last: &HashMap<String, String>) -> CardModel {
    let running: Vec<_> = run
        .invocations
        .iter()
        .filter(|i| i.status == InvocationStatus::Running)
        .collect();
    let agents = running
        .iter()
        .map(|inv| {
            let text = last
                .get(&inv.id)
                .map(String::as_str)
                .or((running.len() == 1)
                    .then_some(run.activity.as_deref())
                    .flatten())
                .or(Some(inv.label.as_str()).filter(|l| !l.is_empty()))
                .unwrap_or("Working…");
            (inv.agent.clone(), shorten(text))
        })
        .collect();
    let say = match run.status {
        RunStatus::AwaitingApproval => {
            Some("The orchestrator has a question for you. Open the run to answer it.".to_string())
        }
        RunStatus::Completed if is_merged(run) => Some(format!("Merged into {}.", run.base_branch)),
        RunStatus::Completed => Some("Ready to merge.".to_string()),
        _ => None,
    };
    let error = match run.status {
        RunStatus::Failed | RunStatus::Cancelled | RunStatus::Interrupted => {
            run.error.clone().filter(|e| !e.is_empty())
        }
        _ => None,
    };
    let kind = match run.status {
        RunStatus::AwaitingApproval => BlockKind::Needs,
        RunStatus::Failed => BlockKind::Bad,
        _ => BlockKind::Plain,
    };
    CardModel {
        title: first_line(&run.prompt),
        branch: Some(run.branch.clone()).filter(|b| !b.is_empty()),
        agents,
        say,
        error,
        kind,
    }
}

/// Live card for a run, shown inside a chat. Clicking it opens the run page.
pub struct RunCardView {
    /// The run, kept current from the live feed.
    pub run: Run,
}

impl RunCardView {
    /// Build the card and follow live updates of the run.
    pub fn new(run: Run, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state: Entity<AppState> = AppState::global(cx);
        cx.subscribe(&state, |this, _, ev: &AppEvent, cx| {
            if let AppEvent::Msg(crate::api::Msg::Run(r)) = ev
                && r.id == this.run.id
            {
                this.run = r.clone();
                cx.notify();
            }
        })
        .detach();
        RunCardView { run }
    }
}

impl Render for RunCardView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let last = AppState::global(cx).read(cx).last_actions.clone();
        let m = card_model(&self.run, &last);
        let kind = StatusKind::of_run(&self.run);
        let path = format!("/runs/{}", self.run.id);
        let tone_hover = t.tint_xs;

        let head = block_head(
            &t,
            m.kind,
            vec![
                status_el(&t, kind, 16.0, "run-card-status"),
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(m.title.clone())
                    .into_any_element(),
                div()
                    .flex()
                    .flex_none()
                    .child(status_badge(&self.run))
                    .into_any_element(),
            ],
        );

        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .px(px(16.0))
            .py(px(14.0));
        if let Some(b) = &m.branch {
            body = body.child(
                div()
                    .text_color(t.text_faint)
                    .text_size(px(12.5))
                    .font_family(t.font_mono.clone())
                    .child(b.clone()),
            );
        }
        if !m.agents.is_empty() {
            body = body.child(div().flex().flex_col().gap(px(6.0)).children(
                m.agents.iter().enumerate().map(|(i, (agent, text))| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .min_w_0()
                        .text_size(px(12.5))
                        .child(agent_icon(&t, agent, false))
                        .child(
                            div()
                                .flex_none()
                                .font_weight(FontWeight::MEDIUM)
                                .child(agent_label(agent).to_string()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(t.text_faint)
                                .text_size(px(11.5))
                                .font_family(t.font_mono.clone())
                                .child(text.clone()),
                        )
                        .child(status_el(
                            &t,
                            StatusKind::Running,
                            13.0,
                            ElementId::from(("run-card-agent", i)),
                        ))
                }),
            ));
        }
        if let Some(say) = &m.say {
            body = body.child(div().text_size(t.font_size + px(0.5)).child(say.clone()));
        }
        if let Some(e) = &m.error {
            body = body.child(
                note(&t, NoteKind::Bad, e.clone())
                    .text_ellipsis()
                    .line_clamp(2),
            );
        }
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(2.0))
                .text_color(t.text_faint)
                .text_size(px(12.5))
                .child("Open run")
                .child(icon(IconName::ChevronRight, 13.0)),
        );

        block(&t, m.kind)
            .id(SharedString::from(format!("run-card-{}", self.run.id)))
            .cursor_pointer()
            .hover(move |s| s.bg(tone_hover))
            .on_click(move |_, _, cx: &mut App| navigate(&path, cx))
            .child(head)
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(status: &str, extra: serde_json::Value) -> Run {
        let mut v = json!({
            "id": "r1", "projectId": "p", "prompt": "```\nAdd a login\n```", "status": status,
            "createdAt": "2026-01-01T00:00:00Z", "updatedAt": "2026-01-01T00:00:00Z",
            "baseBranch": "main", "baseCommit": "c", "branch": "shipyard/r1", "worktree": "w",
            "artifactsDir": "a", "invocations": []
        });
        if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
            o.extend(e.clone());
        }
        serde_json::from_value(v).expect("run json")
    }

    #[test]
    fn run_state_maps_every_status() {
        assert_eq!(
            run_state(&run("running", json!({}))).column,
            Column::Working
        );
        assert_eq!(run_state(&run("queued", json!({}))).label, "Working");
        let q = run_state(&run("awaiting_approval", json!({})));
        assert_eq!((q.column, q.tone), (Column::Needs, StateTone::Amber));
        assert_eq!(run_state(&run("failed", json!({}))).tone, StateTone::Red);
        assert_eq!(
            run_state(&run("interrupted", json!({}))).label,
            "Interrupted"
        );
        assert_eq!(
            run_state(&run("completed", json!({}))).label,
            "Ready to merge"
        );
        let merged = run_state(&run("completed", json!({"merged": true})));
        assert_eq!(
            (merged.column, merged.tone),
            (Column::Done, StateTone::Violet)
        );
        assert_eq!(
            run_state(&run("cancelled", json!({}))).tone,
            StateTone::Muted
        );
    }

    #[test]
    fn merged_runs_show_a_done_icon() {
        assert_eq!(
            StatusKind::of_run(&run("completed", json!({"merged": true}))),
            StatusKind::Done
        );
        assert_eq!(
            StatusKind::of_run(&run("running", json!({}))),
            StatusKind::Running
        );
        assert_eq!(StatusKind::from(RunStatus::Interrupted), StatusKind::Paused);
        assert_eq!(
            StatusKind::from(InvocationStatus::Failed).tone(),
            StateTone::Red
        );
    }

    #[test]
    fn shorten_keeps_file_names() {
        assert_eq!(shorten("Edit: /Users/me/proj/src/app.ts"), "Edit: app.ts");
        assert_eq!(shorten("Read /a/b and /c/d/e.rs"), "Read b and e.rs");
        assert_eq!(shorten("no paths here"), "no paths here");
        assert_eq!(shorten("/only"), "/only");
        assert_eq!(shorten("a/b/c"), "ac");
    }

    #[test]
    fn agent_icons_fall_back_to_the_bot() {
        assert_eq!(agent_icon_path("orchestrator"), "icons/crown.svg");
        assert_eq!(agent_icon_path("something-new"), "icons/bot.svg");
        assert_eq!(agent_label("orchestrator"), "Orchestrator");
        assert_eq!(agent_label("tester"), "tester");
    }

    #[test]
    fn card_model_for_a_running_run_uses_the_latest_action() {
        let r = run(
            "running",
            json!({"activity": "Edit: /x/y/z.ts", "invocations": [
                {"id": "i1", "agent": "engineer", "model": "m", "label": "Build it", "status": "running", "startedAt": "s"},
                {"id": "i2", "agent": "tester", "model": "m", "label": "Test it", "status": "running", "startedAt": "s"},
                {"id": "i3", "agent": "designer", "model": "m", "label": "Done", "status": "done", "startedAt": "s"}
            ]}),
        );
        let mut last = HashMap::new();
        last.insert("i1".to_string(), "Bash: /usr/bin/cargo test".to_string());
        let m = card_model(&r, &last);
        assert_eq!(m.title, "Add a login");
        assert_eq!(
            m.agents,
            vec![
                ("engineer".to_string(), "Bash: cargo test".to_string()),
                ("tester".to_string(), "Test it".to_string())
            ]
        );
        assert_eq!(m.kind, BlockKind::Plain);
    }

    #[test]
    fn card_model_single_agent_falls_back_to_run_activity() {
        let r = run(
            "running",
            json!({"activity": "Edit: /x/y/z.ts", "invocations": [
                {"id": "i1", "agent": "engineer", "model": "m", "label": "Build", "status": "running", "startedAt": "s"}
            ]}),
        );
        let m = card_model(&r, &HashMap::new());
        assert_eq!(m.agents[0].1, "Edit: z.ts");
    }

    #[test]
    fn card_model_sentences_and_accents() {
        let q = card_model(&run("awaiting_approval", json!({})), &HashMap::new());
        assert_eq!(q.kind, BlockKind::Needs);
        assert!(q.say.is_some_and(|s| s.contains("question")));
        let f = card_model(&run("failed", json!({"error": "boom"})), &HashMap::new());
        assert_eq!((f.kind, f.error.as_deref()), (BlockKind::Bad, Some("boom")));
        let m = card_model(&run("completed", json!({"merged": true})), &HashMap::new());
        assert_eq!(m.say.as_deref(), Some("Merged into main."));
        let c = card_model(&run("completed", json!({})), &HashMap::new());
        assert_eq!(c.say.as_deref(), Some("Ready to merge."));
        assert_eq!(c.error, None);
    }
}
