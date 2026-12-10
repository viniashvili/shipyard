//! Board of all runs in four columns, plus the kanban and banners the project Board tab reuses.

use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    App, Context, Div, Entity, FontWeight, Hsla, IntoElement, Render, SharedString, Window, div, px,
};

use super::dialogs::AddProjectDialog;
use super::run_card::{Column, StatusKind, btn, run_state, shorten, status_el, topbar};
use crate::components::drydock::DryDock;
use crate::components::icons::{IconName, icon};
use crate::components::ui::BtnKind;
use crate::route::navigate;
use crate::state::AppState;
use crate::theme::{Theme, with_alpha};
use crate::types::{ProjectRow, Run};
use crate::util::{ago, first_line};

/// Columns left to right: label and which [`Column`] they hold.
pub const COLUMNS: [(Column, &str); 4] = [
    (Column::Working, "Working"),
    (Column::Needs, "Needs you"),
    (Column::Ready, "Ready to merge"),
    (Column::Done, "Merged"),
];

fn column_color(c: Column, t: &Theme) -> Hsla {
    match c {
        Column::Working => t.st_run,
        Column::Needs => t.st_bad,
        Column::Ready => t.st_ok,
        Column::Done => t.st_done,
    }
}

/// Split runs into the four columns, keeping their order.
pub fn group_runs<'a>(runs: impl IntoIterator<Item = &'a Run>) -> [Vec<&'a Run>; 4] {
    let mut out: [Vec<&Run>; 4] = Default::default();
    for r in runs {
        let i = COLUMNS
            .iter()
            .position(|(c, _)| *c == run_state(r).column)
            .unwrap_or(0);
        out[i].push(r);
    }
    out
}

/// Text in the foot of a card: live activity, the error, or the state label.
pub fn footer_text(run: &Run) -> String {
    let s = run_state(run);
    if s.column == Column::Working {
        return run
            .activity
            .as_deref()
            .map_or_else(|| "Starting…".to_string(), shorten);
    }
    if run.status == crate::types::RunStatus::Failed {
        return run
            .error
            .as_deref()
            .map_or_else(|| "Failed".to_string(), shorten);
    }
    s.label.to_string()
}

/// Where "New chat" goes: the given project, else the project of the latest run, else the first project.
/// `None` when there is no project (the caller opens "Add project").
pub fn new_chat_path(
    projects: &[ProjectRow],
    runs: &[Run],
    project_id: Option<&str>,
) -> Option<String> {
    let id = project_id
        .map(str::to_string)
        .or_else(|| {
            runs.iter()
                .find(|r| projects.iter().any(|p| p.id == r.project_id))
                .map(|r| r.project_id.clone())
        })
        .or_else(|| projects.first().map(|p| p.id.clone()))?;
    Some(format!("/projects/{id}/chat/new"))
}

/// Open the "Add project" dialog.
pub fn open_add_project(window: &mut Window, cx: &mut App) {
    AddProjectDialog::open(window, cx);
}

/// The "New chat" primary button.
pub fn new_chat_button(t: &Theme, project_id: Option<String>) -> impl IntoElement {
    btn(t, BtnKind::Light)
        .id(SharedString::from(format!(
            "new-chat-{}",
            project_id.as_deref().unwrap_or("any")
        )))
        .child(icon(IconName::Plus, 15.0))
        .child("New chat")
        .on_click(move |_, window, cx| {
            let state = AppState::global(cx);
            let path = {
                let s = state.read(cx);
                new_chat_path(&s.projects, &s.runs, project_id.as_deref())
            };
            match path {
                Some(p) => navigate(&p, cx),
                None => open_add_project(window, cx),
            }
        })
}

/// "No tasks yet" strip above an empty board.
pub fn dock_banner(t: &Theme, project_id: Option<String>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(14.0))
        .m(px(12.0))
        .px(px(14.0))
        .py(px(8.0))
        .border_1()
        .border_dashed()
        .border_color(t.border2)
        .rounded(t.radius)
        .text_color(t.text_dim)
        .text_size(px(12.0))
        .child(DryDock { small: true })
        .child(div().flex_1().child("No tasks yet."))
        .child(new_chat_button(t, project_id))
}

fn welcome(t: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .text_center()
        .gap(px(10.0))
        .px(px(20.0))
        .py(px(70.0))
        .text_color(t.text_dim)
        .child(DryDock::default())
        .child(
            div()
                .text_color(t.text)
                .text_size(px(16.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child("No projects yet"),
        )
        .child(
            div()
                .text_color(t.text_faint)
                .child("Add a project folder to lay your first keel."),
        )
        .child(
            btn(t, BtnKind::Light)
                .id("welcome-add-project")
                .child("Add project")
                .on_click(|_, window, cx| open_add_project(window, cx)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .text_color(t.text_faint)
                .text_size(px(12.5))
                .child("or run")
                .child(
                    div()
                        .px(px(5.0))
                        .rounded(t.radius - px(1.0))
                        .bg(t.tint)
                        .font_family(t.font_mono.clone())
                        .text_size(px(12.0))
                        .child("shipyard init"),
                )
                .child("inside the folder"),
        )
}

fn run_card(t: &Theme, run: &Run, project: Option<&ProjectRow>) -> impl IntoElement {
    let s = run_state(run);
    let path = format!("/runs/{}", run.id);
    let hover_bg = t.surface2;
    let hover_border = with_alpha(t.border, 0.4);
    let working = s.column == Column::Working;
    div()
        .id(SharedString::from(format!("tcard-{}", run.id)))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .min_w_0()
        .px(px(14.0))
        .py(px(12.0))
        .bg(t.surface)
        .border_1()
        .border_color(t.border2)
        .rounded(t.radius)
        .cursor_pointer()
        .hover(move |st| st.bg(hover_bg).border_color(hover_border))
        .on_click(move |_, _, cx| navigate(&path, cx))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .min_w_0()
                .text_color(t.text_faint)
                .text_size(px(11.5))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(project.map(|p| p.name.clone()).unwrap_or_default()),
                )
                .child(div().flex_none().child(ago(&run.updated_at))),
        )
        .child(
            div()
                .min_w_0()
                .text_ellipsis()
                .line_clamp(2)
                .text_size(px(13.5))
                .line_height(gpui::relative(1.35))
                .font_weight(FontWeight::SEMIBOLD)
                .child(first_line(&run.prompt)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .min_w_0()
                .text_size(px(12.0))
                .text_color(s.tone.color(t))
                .children(working.then(|| {
                    status_el(
                        t,
                        StatusKind::Running,
                        12.0,
                        SharedString::from(format!("tcard-spin-{}", run.id)),
                    )
                }))
                .child(div().flex_1().min_w_0().truncate().child(footer_text(run))),
        )
}

/// The four-column board. `show_project` adds the project name to each card.
pub fn kanban(t: &Theme, runs: &[&Run], projects: &[ProjectRow], show_project: bool) -> Div {
    let grouped = group_runs(runs.iter().copied());
    div()
        .flex()
        .flex_row()
        .min_h_full()
        .children(COLUMNS.iter().enumerate().map(|(i, (col, label))| {
            let list = &grouped[i];
            let color = column_color(*col, t);
            let mut body =
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .p(px(12.0))
                    .children(list.iter().map(|r| {
                        let project = if show_project {
                            projects.iter().find(|p| p.id == r.project_id)
                        } else {
                            None
                        };
                        run_card(t, r, project)
                    }));
            if list.is_empty() {
                let text = if *col == Column::Needs {
                    "Nothing needs you."
                } else {
                    "Empty"
                };
                body = body.child(
                    div()
                        .px(px(12.0))
                        .py(px(10.0))
                        .border_1()
                        .border_dashed()
                        .border_color(t.border2)
                        .rounded(t.radius - px(1.0))
                        .text_color(t.text_faint)
                        .text_size(px(12.0))
                        .child(text),
                );
            }
            // Columns share the width and shrink down to 150px, so all four fit a narrow window instead of the
            // last one being cut off (there is no sideways scroll).
            let col_el = div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(150.0))
                .child(
                    div()
                        .relative()
                        .flex()
                        .items_baseline()
                        .gap(px(8.0))
                        .px(px(16.0))
                        .pt(px(13.0))
                        .pb(px(12.0))
                        .border_b_1()
                        .border_color(t.border2)
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .right_0()
                                .h(px(2.0))
                                .bg(color),
                        )
                        .child(div().child(*label))
                        .child(
                            div()
                                .ml_auto()
                                .text_color(t.text_faint)
                                .text_size(px(12.0))
                                .font_weight(FontWeight::NORMAL)
                                .child(list.len().to_string()),
                        ),
                )
                .child(body);
            if i + 1 < COLUMNS.len() {
                col_el.border_r_1().border_color(t.border)
            } else {
                col_el
            }
        }))
}

/// Re-render `view` every 15 s so relative times stay fresh.
pub fn tick_every_15s<V: 'static>(cx: &mut Context<V>) {
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_secs(15))
                .await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        }
    })
    .detach();
}

/// Board of all runs in four columns.
pub struct BoardView {
    state: Entity<AppState>,
}

impl BoardView {
    /// Build the view; it follows the shared state.
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = AppState::global(cx);
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        tick_every_15s(cx);
        BoardView { state }
    }
}

impl Render for BoardView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let s = self.state.read(cx);
        let runs: Vec<&Run> = s.runs.iter().collect();
        let mut body = div()
            .id("board-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        body = if s.projects.is_empty() {
            body.child(welcome(&t))
        } else {
            body.children(runs.is_empty().then(|| dock_banner(&t, None)))
                .child(kanban(&t, &runs, &s.projects, true))
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(topbar(
                &t,
                Some(
                    icon(IconName::LayoutGrid, 17.0)
                        .text_color(t.text_faint)
                        .into_any_element(),
                ),
                "Board",
                None,
                vec![],
            ))
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::run_card::StateTone;
    use serde_json::json;

    fn run(id: &str, status: &str, extra: serde_json::Value) -> Run {
        let mut v = json!({
            "id": id, "projectId": "p1", "prompt": "x", "status": status,
            "createdAt": "2026-01-01T00:00:00Z", "updatedAt": "2026-01-01T00:00:00Z",
            "baseBranch": "main", "baseCommit": "c", "branch": "b", "worktree": "w",
            "artifactsDir": "a", "invocations": []
        });
        if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
            o.extend(e.clone());
        }
        serde_json::from_value(v).expect("run json")
    }

    fn project(id: &str) -> ProjectRow {
        ProjectRow {
            id: id.into(),
            name: id.into(),
            path: format!("/{id}"),
            added_at: String::new(),
            exists: true,
        }
    }

    #[test]
    fn runs_land_in_their_columns() {
        let runs = [
            run("a", "running", json!({})),
            run("b", "failed", json!({})),
            run("c", "completed", json!({})),
            run("d", "completed", json!({"merged": true})),
            run("e", "queued", json!({})),
            run("f", "cancelled", json!({})),
        ];
        let g = group_runs(&runs);
        let ids = |i: usize| g[i].iter().map(|r| r.id.as_str()).collect::<Vec<_>>();
        assert_eq!(ids(0), ["a", "e"]);
        assert_eq!(ids(1), ["b"]);
        assert_eq!(ids(2), ["c"]);
        assert_eq!(ids(3), ["d", "f"]);
    }

    #[test]
    fn footer_shows_activity_error_or_label() {
        assert_eq!(footer_text(&run("a", "running", json!({}))), "Starting…");
        assert_eq!(
            footer_text(&run("a", "running", json!({"activity": "Edit: /a/b/c.ts"}))),
            "Edit: c.ts"
        );
        assert_eq!(footer_text(&run("a", "failed", json!({}))), "Failed");
        assert_eq!(
            footer_text(&run("a", "failed", json!({"error": "see /x/y/log.txt"}))),
            "see log.txt"
        );
        assert_eq!(
            footer_text(&run("a", "completed", json!({}))),
            "Ready to merge"
        );
        assert_eq!(
            footer_text(&run("a", "awaiting_approval", json!({}))),
            "Has a question"
        );
    }

    #[test]
    fn new_chat_goes_to_the_asked_latest_or_first_project() {
        let projects = [project("p0"), project("p1")];
        let runs = [run("a", "running", json!({}))];
        assert_eq!(
            new_chat_path(&projects, &runs, Some("p0")).as_deref(),
            Some("/projects/p0/chat/new")
        );
        assert_eq!(
            new_chat_path(&projects, &runs, None).as_deref(),
            Some("/projects/p1/chat/new")
        );
        assert_eq!(
            new_chat_path(&projects, &[], None).as_deref(),
            Some("/projects/p0/chat/new")
        );
        assert_eq!(new_chat_path(&[], &runs, None), None);
    }

    #[test]
    fn tones_have_theme_colors() {
        // Every column colour is one of the muted status set.
        let t = Theme::build(&Default::default(), true);
        assert_eq!(column_color(Column::Working, &t), StateTone::Blue.color(&t));
        assert_eq!(column_color(Column::Needs, &t), StateTone::Red.color(&t));
        assert_eq!(column_color(Column::Ready, &t), StateTone::Green.color(&t));
        assert_eq!(column_color(Column::Done, &t), StateTone::Violet.color(&t));
    }
}
