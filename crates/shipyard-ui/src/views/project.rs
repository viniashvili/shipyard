//! Project page with its tabs: chat, board, team and settings.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, Entity, FontWeight, IntoElement, Render, SharedString, Window,
    div, px,
};
use serde::Deserialize;
use serde_json::json;

use super::board::{dock_banner, kanban, new_chat_button};
use super::chat::ChatView;
use super::chat_compact::ChatCompactView;
use super::project_defs::ProjectDefsView;
use super::run_card::{action_error, call_on, note, topbar};
use crate::components::badge::{Action, ActionKind, ErrorNote};
use crate::components::icons::{IconName, icon};
use crate::components::input::TextArea;
use crate::components::tabs::Tabs;
use crate::components::ui::{NoteTone, hint};
use crate::route::navigate;
use crate::state::AppState;
use crate::theme::Theme;
use crate::types::{ProjectRow, Run};

/// The four tabs of a project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    /// Chats.
    Chat,
    /// Runs of this project.
    Board,
    /// Agent definitions (URL segment `agents`).
    Team,
    /// Config and danger zone.
    Settings,
}

/// Tabs in display order with their labels.
pub const TABS: [(Tab, &str); 4] = [
    (Tab::Chat, "Chat"),
    (Tab::Board, "Board"),
    (Tab::Team, "Team"),
    (Tab::Settings, "Settings"),
];

impl Tab {
    /// Tab for a URL segment; unknown segments fall back to chat.
    pub fn from_segment(seg: Option<&str>) -> Tab {
        match seg {
            Some("agents") => Tab::Team,
            Some("board") => Tab::Board,
            Some("settings") => Tab::Settings,
            _ => Tab::Chat,
        }
    }

    /// Path of this tab for project `id`.
    pub fn path(self, id: &str) -> String {
        match self {
            Tab::Chat => format!("/projects/{id}"),
            Tab::Board => format!("/projects/{id}/board"),
            Tab::Team => format!("/projects/{id}/agents"),
            Tab::Settings => format!("/projects/{id}/settings"),
        }
    }
}

/// `GET /projects/:id/config`.
#[derive(Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ConfigReply {
    /// The YAML text.
    #[serde(default)]
    pub raw: String,
    /// Start chat proposals automatically.
    #[serde(default)]
    pub chat_auto_start: Option<bool>,
}

/// `POST /projects/:id/export-claude`.
#[derive(Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ExportReply {
    /// Files written.
    #[serde(default)]
    pub written: Vec<String>,
    /// Files left alone because they exist.
    #[serde(default)]
    pub skipped: Vec<String>,
}

/// "Wrote 3, skipped existing: a, b".
pub fn export_message(r: &ExportReply) -> String {
    let skipped = if r.skipped.is_empty() {
        String::new()
    } else {
        format!(", skipped existing: {}", r.skipped.join(", "))
    };
    format!("Wrote {}{skipped}", r.written.len())
}

/// Runs of one project, in the order given.
pub fn project_runs<'a>(runs: &'a [Run], project_id: &str) -> Vec<&'a Run> {
    runs.iter().filter(|r| r.project_id == project_id).collect()
}

/// Project page with its tabs.
pub struct ProjectView {
    /// Project id.
    pub id: String,
    /// URL tab segment (`agents`, `board`, ...).
    pub tab: Option<String>,
    /// URL sub segment: the chat id.
    pub sub: Option<String>,
    state: Entity<AppState>,
    chat: Option<(ChatKey, Entity<ChatView>)>,
    defs: Option<(String, Entity<ProjectDefsView>)>,
    compact: Option<(String, Entity<ChatCompactView>)>,
    config: Option<(String, Entity<TextArea>)>,
    settings: SettingsState,
}

/// Project id and chat id a `ChatView` was built for.
type ChatKey = (String, Option<String>);

/// Loaded config and the transient messages of the Settings tab.
#[derive(Default)]
struct SettingsState {
    project: String,
    loaded: Option<ConfigReply>,
    /// Text last put into the editor (loaded or saved); the editor differs from it once edited.
    shown: String,
    auto: bool,
    saved: bool,
    export_msg: Option<String>,
    auto_error: Option<String>,
    error: Option<String>,
}

impl ProjectView {
    /// Build the view and load the project config.
    pub fn new(
        id: String,
        tab: Option<String>,
        sub: Option<String>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let state = AppState::global(cx);
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let mut view = ProjectView {
            id,
            tab,
            sub,
            state,
            chat: None,
            defs: None,
            compact: None,
            config: None,
            settings: SettingsState::default(),
        };
        view.reload_config(cx);
        view
    }

    fn reload_config(&mut self, cx: &mut Context<Self>) {
        let id = self.id.clone();
        self.settings.project = id.clone();
        crate::api::fetch::<ConfigReply, _, _>(
            cx,
            format!("/projects/{id}/config"),
            move |this, res, cx| {
                if this.id != id {
                    return;
                }
                match res {
                    Ok(c) => {
                        this.settings.auto = c.chat_auto_start.unwrap_or(false);
                        this.settings.error = None;
                        this.settings.loaded = Some(c);
                    }
                    Err(e) => this.settings.error = Some(e.message),
                }
                cx.notify();
            },
        );
    }

    /// True when the editor holds text that is not on disk yet.
    fn dirty(&self, cx: &App) -> bool {
        self.config
            .as_ref()
            .is_some_and(|(_, ta)| ta.read(cx).value() != self.settings.shown)
    }

    /// Create the child views for the current project and tab; rebuild them when the project changes.
    fn ensure_children(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.project != self.id {
            self.settings = SettingsState::default();
            self.chat = None;
            self.defs = None;
            self.compact = None;
            self.config = None;
            self.reload_config(cx);
        }
        let id = self.id.clone();
        match tab {
            Tab::Chat => {
                let key = (id.clone(), self.sub.clone());
                if self.chat.as_ref().map(|(k, _)| k) != Some(&key) {
                    let sub = self.sub.clone();
                    let view = cx.new(|cx| ChatView::new(id, sub, window, cx));
                    self.chat = Some((key, view));
                }
            }
            Tab::Team => {
                if self.defs.as_ref().map(|(k, _)| k) != Some(&id) {
                    let pid = id.clone();
                    let view = cx.new(|cx| ProjectDefsView::new(pid, window, cx));
                    self.defs = Some((id, view));
                }
            }
            Tab::Settings => {
                if self.compact.as_ref().map(|(k, _)| k) != Some(&id) {
                    let pid = id.clone();
                    let view = cx.new(|cx| ChatCompactView::new(pid, window, cx));
                    self.compact = Some((id.clone(), view));
                }
                if self.config.is_none() {
                    let ta = cx.new(|cx| TextArea::new(window, cx).rows(crate::theme::EDITOR_ROWS));
                    self.config = Some((id, ta));
                }
                // Show the loaded text unless the user has started editing.
                if let (Some((_, ta)), Some(c)) = (&self.config, &self.settings.loaded)
                    && c.raw != self.settings.shown
                    && ta.read(cx).value() == self.settings.shown
                {
                    let raw = c.raw.clone();
                    self.settings.shown = raw.clone();
                    ta.update(cx, |t, cx| t.set_value(raw, cx));
                }
            }
            Tab::Board => {}
        }
    }

    fn card(t: &Theme) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .min_w_0()
            .p(t.pad_card)
            .bg(t.surface)
            .border_1()
            .border_color(t.border)
            .rounded(t.radius)
    }

    fn card_title(t: &Theme, text: &str) -> Div {
        div()
            .text_color(t.text)
            .text_size(px(12.0))
            .font_weight(FontWeight::SEMIBOLD)
            .child(text.to_uppercase())
    }

    fn render_settings(&mut self, t: &Theme, project: &ProjectRow, cx: &mut Context<Self>) -> Div {
        let this = cx.entity().downgrade();
        let id = self.id.clone();
        let dirty = self.dirty(cx);
        let loaded = self.settings.loaded.is_some();

        let toggle = {
            let this = this.clone();
            let id = id.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                let this2 = this.clone();
                let next = this
                    .update(cx, |v, cx| {
                        let next = !v.settings.auto;
                        v.settings.auto = next;
                        v.settings.auto_error = None;
                        cx.notify();
                        next
                    })
                    .unwrap_or(false);
                call_on(
                    this2,
                    cx,
                    "PATCH",
                    format!("/projects/{id}/config"),
                    Some(json!({ "chatAutoStart": next })),
                    move |v, res, cx| {
                        if let Err(e) = res {
                            v.settings.auto = !next;
                            v.settings.auto_error = Some(e.message);
                        }
                        v.reload_config(cx);
                        cx.notify();
                    },
                );
            }
        };

        let chat_card = Self::card(t)
            .child(Self::card_title(t, "Chat"))
            .child(
                div()
                    .id("chat-auto-start")
                    .flex()
                    .items_start()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .when(loaded, |d| d.on_click(toggle))
                    .opacity(if loaded { 1.0 } else { 0.5 })
                    .child(switch(t, self.settings.auto))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Start proposals automatically"),
                    ),
            )
            .children(self.compact.as_ref().map(|(_, v)| v.clone()))
            .children(self.settings.auto_error.clone().map(|e| action_error(t, e)));

        let save = {
            let this = this.clone();
            let id = id.clone();
            Rc::new(move |_: &mut Window, cx: &mut App| {
                let Some(ta) = this
                    .read_with(cx, |v, _| v.config.as_ref().map(|(_, ta)| ta.clone()))
                    .ok()
                    .flatten()
                else {
                    return;
                };
                let raw = ta.read(cx).value().to_string();
                call_on(
                    this.clone(),
                    cx,
                    "PUT",
                    format!("/projects/{id}/config"),
                    Some(json!({ "raw": raw })),
                    move |v, res, cx| {
                        match res {
                            Ok(_) => {
                                v.settings.saved = true;
                                v.settings.error = None;
                                v.settings.shown = raw.clone();
                                if let Some(c) = v.settings.loaded.as_mut() {
                                    c.raw = raw;
                                }
                                v.reload_config(cx);
                            }
                            Err(e) => v.settings.error = Some(e.message),
                        }
                        cx.notify();
                    },
                );
            })
        };

        let config_card = Self::card(t)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(Self::card_title(t, "config.yaml"))
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_color(t.text_faint)
                            .text_size(px(12.5))
                            .font_family(t.font_mono.clone())
                            .child(".orchestrator/config.yaml"),
                    ),
            )
            .children(self.config.as_ref().map(|(_, ta)| ta.clone()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        Action::new(save)
                            .id("project-save-config")
                            .kind(ActionKind::Primary)
                            .child("Save"),
                    )
                    .children(
                        (self.settings.saved && !dirty)
                            .then(|| div().text_color(t.ok).child("Saved")),
                    )
                    .children(self.settings.error.clone().map(|e| action_error(t, e))),
            );

        let export = {
            let this = this.clone();
            let id = id.clone();
            Rc::new(move |_: &mut Window, cx: &mut App| {
                call_on(
                    this.clone(),
                    cx,
                    "POST",
                    format!("/projects/{id}/export-claude"),
                    Some(json!({})),
                    |v, res, cx| {
                        match res.and_then(|val| {
                            serde_json::from_value::<ExportReply>(val)
                                .map_err(|e| crate::api::ApiError::new(e.to_string()))
                        }) {
                            Ok(r) => v.settings.export_msg = Some(export_message(&r)),
                            Err(e) => v.settings.export_msg = Some(e.message),
                        }
                        cx.notify();
                    },
                );
            })
        };
        let export_card = Self::card(t)
            .child(Self::card_title(t, "Use these agents in Claude Code"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        Action::new(export)
                            .id("project-export")
                            .child("Export agents"),
                    )
                    .children(
                        self.settings
                            .export_msg
                            .clone()
                            .map(|m| div().text_color(t.text_faint).child(m)),
                    ),
            );

        let remove = {
            let this = this.clone();
            let id = id.clone();
            Rc::new(move |_: &mut Window, cx: &mut App| {
                call_on(
                    this.clone(),
                    cx,
                    "DELETE",
                    format!("/projects/{id}"),
                    None,
                    |_, res, cx| {
                        if res.is_ok() {
                            let state = AppState::global(cx);
                            state.update(cx, |s, cx| s.reload_projects(cx));
                            navigate("/", cx);
                        }
                    },
                );
            })
        };
        let remove_card = Self::card(t)
            .child(Self::card_title(t, "Remove project"))
            .child(hint(
                t,
                format!(
                    "Unregisters it here. Files, branches and run history in {} are left alone.",
                    project.path
                ),
            ))
            .child(
                div().child(
                    Action::new(remove)
                        .id("project-remove")
                        .kind(ActionKind::Danger)
                        .confirm_label("Remove")
                        .confirm(format!("Remove {} from Shipyard?", project.name))
                        .child("Remove project"),
                ),
            );

        div()
            .flex()
            .flex_col()
            .gap(t.gap)
            .p(t.pad_page)
            .max_w(px(900.0))
            .w_full()
            .mx_auto()
            .child(chat_card)
            .child(config_card)
            .child(export_card)
            .child(remove_card)
    }
}

/// 34x20 pill switch (`.switch-row` input).
fn switch(t: &Theme, on: bool) -> Div {
    let knob = div()
        .absolute()
        .top(px(2.0))
        .left(px(if on { 16.0 } else { 2.0 }))
        .size(px(14.0))
        .rounded_full()
        .bg(t.switch_knob);
    div()
        .relative()
        .flex_none()
        .w(px(34.0))
        .h(px(20.0))
        .mt(px(1.0))
        .rounded_full()
        .border_1()
        .border_color(if on { t.accent } else { t.border2 })
        .bg(if on { t.accent } else { t.switch_off })
        .child(knob)
}

impl Render for ProjectView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let tab = Tab::from_segment(self.tab.as_deref());
        let project = self
            .state
            .read(cx)
            .projects
            .iter()
            .find(|p| p.id == self.id)
            .cloned();
        let have_projects = !self.state.read(cx).projects.is_empty();

        let Some(project) = project else {
            let body: AnyElement = if have_projects {
                ErrorNote::new(Some(format!("Unknown project {}", self.id))).into_any_element()
            } else {
                div()
                    .text_color(t.text_faint)
                    .child("Loading…")
                    .into_any_element()
            };
            return div()
                .flex()
                .flex_col()
                .size_full()
                .child(topbar(&t, None, "Project", None, vec![]))
                .child(div().p(t.pad_page).child(body));
        };

        self.ensure_children(tab, window, cx);

        let id = self.id.clone();
        let tabs = Tabs::new(
            TABS.iter()
                .map(|(k, label)| (*k, SharedString::from(*label)))
                .collect(),
            tab,
            Rc::new({
                let id = id.clone();
                move |next: &Tab, _: &mut Window, cx: &mut App| navigate(&next.path(&id), cx)
            }),
        );
        let bar = topbar(
            &t,
            Some(
                icon(IconName::FolderOpen, 17.0)
                    .text_color(t.text_faint)
                    .into_any_element(),
            ),
            project.name.clone(),
            Some(project.path.clone().into()),
            vec![
                tabs.into_any_element(),
                new_chat_button(&t, Some(id.clone())).into_any_element(),
            ],
        );

        let missing = (!project.exists).then(|| {
            note(
                &t,
                NoteTone::Bad,
                format!("This folder no longer exists: {}", project.path),
            )
        });

        let content: AnyElement = match tab {
            Tab::Chat => div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .children(missing.map(|m| div().mx(px(14.0)).mt(px(10.0)).child(m)))
                .children(
                    self.chat
                        .as_ref()
                        .map(|(_, v)| div().flex_1().min_h_0().child(v.clone())),
                )
                .into_any_element(),
            Tab::Board => {
                let s = self.state.read(cx);
                let runs = project_runs(&s.runs, &id);
                let mut col = div()
                    .id("project-board-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(missing.map(|m| div().p(t.pad_page).child(m)));
                if runs.is_empty() {
                    col = col.child(dock_banner(&t, Some(id.clone())));
                }
                col.child(kanban(&t, &runs, &s.projects, false))
                    .into_any_element()
            }
            Tab::Team => div()
                .id("project-team-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .children(missing.map(|m| div().p(t.pad_page).child(m)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(t.gap)
                        .p(t.pad_page)
                        .children(self.defs.as_ref().map(|(_, v)| v.clone())),
                )
                .into_any_element(),
            Tab::Settings => {
                let body = self.render_settings(&t, &project, cx);
                div()
                    .id("project-settings-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(missing.map(|m| div().p(t.pad_page).child(m)))
                    .child(body)
                    .into_any_element()
            }
        };

        div()
            .flex()
            .flex_col()
            .size_full()
            .child(bar)
            .child(content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tab_segments_map_to_tabs_and_back() {
        assert_eq!(Tab::from_segment(None), Tab::Chat);
        assert_eq!(Tab::from_segment(Some("agents")), Tab::Team);
        assert_eq!(Tab::from_segment(Some("team")), Tab::Chat);
        assert_eq!(Tab::from_segment(Some("board")), Tab::Board);
        assert_eq!(Tab::from_segment(Some("settings")), Tab::Settings);
        assert_eq!(Tab::from_segment(Some("nope")), Tab::Chat);
        assert_eq!(Tab::Chat.path("p"), "/projects/p");
        assert_eq!(Tab::Team.path("p"), "/projects/p/agents");
        assert_eq!(Tab::Board.path("p"), "/projects/p/board");
        for (tab, _) in TABS {
            let path = tab.path("p");
            let seg = path.strip_prefix("/projects/p/");
            assert_eq!(Tab::from_segment(seg), tab);
        }
    }

    #[test]
    fn export_message_lists_skipped_files() {
        let r = ExportReply {
            written: vec!["a".into(), "b".into()],
            skipped: vec![],
        };
        assert_eq!(export_message(&r), "Wrote 2");
        let r = ExportReply {
            written: vec!["a".into()],
            skipped: vec!["x".into(), "y".into()],
        };
        assert_eq!(export_message(&r), "Wrote 1, skipped existing: x, y");
    }

    #[test]
    fn config_reply_reads_the_api_shape() {
        let c: ConfigReply = serde_json::from_value(json!({
            "raw": "a: 1", "chatAutoStart": true, "chatCompactThreshold": 70
        }))
        .expect("config");
        assert_eq!(c.raw, "a: 1");
        assert_eq!(c.chat_auto_start, Some(true));
        let empty: ConfigReply = serde_json::from_value(json!({})).expect("empty");
        assert_eq!(empty, ConfigReply::default());
    }
}
