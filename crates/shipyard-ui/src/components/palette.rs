//! Command palette (Cmd+K): Up/Down move, Enter chooses, Esc closes.

use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext, Context, ElementId, Entity, InteractiveElement, IntoElement,
    KeyDownEvent, ParentElement, Render, ScrollHandle, SharedString, StatefulInteractiveElement,
    Styled, Window, div, px,
};

use super::icons::{IconName, icon, status_badge_icon};
use super::input::TextInput;
use super::modal::{OnClose, Overlay, card, scrim};
use crate::api::{self, ApiError};
use crate::route::{Route, navigate};
use crate::state::AppState;
use crate::theme::Theme;
use crate::types::{ChatSummary, ProjectRow, Run, RunStatus};
use crate::util::first_line;
use crate::views::chat_context::compact_error_text;
use crate::views::dialogs::AddProjectDialog;

/// The chat id the "new chat" route uses before anything is saved.
pub const DRAFT_CHAT: &str = "new";
/// Rows shown at most.
pub const MAX_ITEMS: usize = 40;

/// What choosing a row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteAction {
    /// Open a new chat draft in the best project.
    NewChat,
    /// Open the Add project dialog.
    AddProject,
    /// Navigate to a path.
    Go(String),
    /// Compact a chat's context.
    Compact {
        /// Project id.
        project_id: String,
        /// Chat id.
        chat_id: String,
    },
}

/// The leading icon of a row.
#[derive(Clone, Debug, PartialEq)]
pub enum Glyph {
    /// A plain icon.
    Icon(IconName),
    /// The status icon of a run.
    Status(RunStatus),
}

/// One row of the palette.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Section heading.
    pub group: &'static str,
    /// Main text.
    pub label: String,
    /// Grey text on the right.
    pub detail: Option<String>,
    /// Extra searchable words.
    pub keywords: &'static str,
    /// Leading icon.
    pub glyph: Glyph,
    /// What it does.
    pub action: PaletteAction,
}

fn item(
    group: &'static str,
    label: impl Into<String>,
    glyph: IconName,
    action: PaletteAction,
) -> Item {
    Item {
        group,
        label: label.into(),
        detail: None,
        keywords: "",
        glyph: Glyph::Icon(glyph),
        action,
    }
}

/// A chat of some project, as listed in the palette.
#[derive(Clone, Debug)]
pub struct ChatEntry {
    /// Project name.
    pub project: String,
    /// Project id.
    pub project_id: String,
    /// The chat.
    pub chat: ChatSummary,
}

/// All rows for the current data, filtered by `query` and capped at [`MAX_ITEMS`].
pub fn build_items(
    projects: &[ProjectRow],
    runs: &[Run],
    chats: &[ChatEntry],
    path: &str,
    query: &str,
) -> Vec<Item> {
    let mut all = vec![
        item(
            "Actions",
            "New chat",
            IconName::MessageSquare,
            PaletteAction::NewChat,
        ),
        item(
            "Actions",
            "Add project",
            IconName::Plus,
            PaletteAction::AddProject,
        ),
        item(
            "Go to",
            "Board",
            IconName::LayoutGrid,
            PaletteAction::Go("/".into()),
        ),
        Item {
            keywords: "agents working",
            ..item(
                "Go to",
                "Crew",
                IconName::Orbit,
                PaletteAction::Go("/crew".into()),
            )
        },
        item(
            "Go to",
            "Library",
            IconName::Library,
            PaletteAction::Go("/library".into()),
        ),
        Item {
            keywords: "preferences theme appearance connections",
            ..item(
                "Go to",
                "Settings",
                IconName::Settings,
                PaletteAction::Go("/settings".into()),
            )
        },
    ];
    all.extend(projects.iter().map(|p| {
        item(
            "Projects",
            p.name.clone(),
            IconName::Folder,
            PaletteAction::Go(format!("/projects/{}", p.id)),
        )
    }));
    all.extend(chats.iter().map(|c| Item {
        detail: Some(c.project.clone()),
        ..item(
            "Chats",
            c.chat.title.clone(),
            IconName::MessageSquare,
            PaletteAction::Go(format!("/projects/{}/chat/{}", c.project_id, c.chat.id)),
        )
    }));
    all.extend(runs.iter().map(|r| Item {
        glyph: Glyph::Status(r.status),
        ..item(
            "Runs",
            first_line(&r.prompt),
            IconName::CircleDot,
            PaletteAction::Go(format!("/runs/{}", r.id)),
        )
    }));
    if let Some((pid, cid)) = current_chat(path, chats) {
        all.insert(
            2,
            item(
                "Actions",
                "Compact current chat",
                IconName::Minimize,
                PaletteAction::Compact {
                    project_id: pid,
                    chat_id: cid,
                },
            ),
        );
    }
    let needle = query.trim().to_lowercase();
    let mut rows: Vec<Item> = if needle.is_empty() {
        all
    } else {
        all.into_iter()
            .filter(|i| {
                format!("{} {}", i.label, i.keywords)
                    .to_lowercase()
                    .contains(&needle)
            })
            .collect()
    };
    rows.truncate(MAX_ITEMS);
    rows
}

/// The chat a "Compact current chat" row would act on: the open one, else the project's most recent.
pub fn current_chat(path: &str, chats: &[ChatEntry]) -> Option<(String, String)> {
    match Route::parse(path) {
        Route::Chat {
            project_id,
            chat_id,
        } if chat_id != DRAFT_CHAT => Some((project_id, chat_id)),
        Route::Project {
            id, tab: Some(tab), ..
        } if tab == "chat" => chats
            .iter()
            .filter(|c| c.project_id == id)
            .max_by(|a, b| a.chat.updated_at.cmp(&b.chat.updated_at))
            .map(|c| (id, c.chat.id.clone())),
        _ => None,
    }
}

/// The project a new chat opens in: the one with the newest run, else the first.
pub fn new_chat_project(projects: &[ProjectRow], runs: &[Run]) -> Option<String> {
    runs.iter()
        .find(|r| projects.iter().any(|p| p.id == r.project_id))
        .map(|r| r.project_id.clone())
        .or_else(|| projects.first().map(|p| p.id.clone()))
}

/// The palette dialog.
pub struct PaletteView {
    /// Text typed so far.
    pub query: String,
    /// Highlighted row.
    pub selected: usize,
    input: Entity<TextInput>,
    chats: Vec<ChatEntry>,
    error: Option<String>,
    scroll: ScrollHandle,
}

impl PaletteView {
    /// An empty palette; loads the chats of every project for the Chats section.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let me = cx.entity();
        let me_submit = me.clone();
        let input = cx.new(|cx| {
            TextInput::new(window, cx)
                .placeholder("Search projects, chats, runs, actions\u{2026}")
                .bare()
                .text_size(px(15.0))
                .on_change(move |text, _, cx| {
                    let text = text.to_string();
                    me.update(cx, |p, cx| {
                        p.query = text;
                        p.selected = 0;
                        p.error = None;
                        cx.notify();
                    });
                })
                // Enter is taken by the field as an action, so it never reaches the card's key handler.
                .on_submit(move |_, window, cx| {
                    me_submit.update(cx, |p, cx| {
                        if let Some(it) = p.items(cx).get(p.selected).cloned() {
                            p.choose(&it, window, cx);
                        }
                    });
                })
        });
        input.update(cx, |i, cx| i.focus(window, cx));
        let projects = AppState::global(cx).read(cx).projects.clone();
        for p in projects {
            let (name, id) = (p.name.clone(), p.id.clone());
            api::fetch::<Vec<ChatSummary>, _, _>(
                cx,
                format!("/projects/{}/chats", p.id),
                move |this, res, cx| {
                    if let Ok(list) = res {
                        this.chats
                            .extend(list.into_iter().take(20).map(|chat| ChatEntry {
                                project: name.clone(),
                                project_id: id.clone(),
                                chat,
                            }));
                        cx.notify();
                    }
                },
            );
        }
        PaletteView {
            query: String::new(),
            selected: 0,
            input,
            chats: Vec::new(),
            error: None,
            scroll: ScrollHandle::new(),
        }
    }

    fn items(&self, cx: &App) -> Vec<Item> {
        let s = AppState::global(cx).read(cx);
        build_items(&s.projects, &s.runs, &self.chats, &s.path, &self.query)
    }

    fn choose(&mut self, it: &Item, window: &mut Window, cx: &mut Context<Self>) {
        match &it.action {
            PaletteAction::Go(path) => {
                Overlay::close(cx);
                navigate(path, cx);
            }
            PaletteAction::NewChat => {
                Overlay::close(cx);
                let (projects, runs) = {
                    let s = AppState::global(cx).read(cx);
                    (s.projects.clone(), s.runs.clone())
                };
                match new_chat_project(&projects, &runs) {
                    Some(id) => navigate(&format!("/projects/{id}/chat/{DRAFT_CHAT}"), cx),
                    None => AddProjectDialog::open(window, cx),
                }
            }
            PaletteAction::AddProject => {
                Overlay::close(cx);
                AddProjectDialog::open(window, cx);
            }
            PaletteAction::Compact {
                project_id,
                chat_id,
            } => {
                api::call::<serde_json::Value, _, _>(
                    cx,
                    "POST",
                    format!("/projects/{project_id}/chats/{chat_id}/compact"),
                    None,
                    |this, res: Result<_, ApiError>, cx| match res {
                        Ok(_) => Overlay::close(cx),
                        Err(e) => {
                            this.error = Some(compact_error_text(&e));
                            cx.notify();
                        }
                    },
                );
            }
        }
    }

    fn key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.items(cx);
        match ev.keystroke.key.as_str() {
            "down" => self.selected = (self.selected + 1).min(items.len().saturating_sub(1)),
            "up" => self.selected = self.selected.saturating_sub(1),
            "enter" => {
                if let Some(it) = items.get(self.selected).cloned() {
                    self.choose(&it, window, cx);
                }
            }
            _ => return,
        }
        self.scroll.scroll_to_item(self.selected);
        cx.notify();
    }
}

impl Render for PaletteView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let items = self.items(cx);
        let selected = self.selected.min(items.len().saturating_sub(1));
        let close: OnClose = Rc::new(|_, cx| Overlay::close(cx));
        let mut rows: Vec<AnyElement> = Vec::new();
        if let Some(err) = &self.error {
            rows.push(
                div()
                    .px(px(10.0))
                    .pt(px(8.0))
                    .pb(px(4.0))
                    .text_size(px(11.5))
                    .text_color(t.err)
                    .child(SharedString::from(err.clone()))
                    .into_any_element(),
            );
        }
        let (hover, accent, soft) = (t.tint_hover, t.accent, t.accent_soft);
        for (n, it) in items.iter().enumerate() {
            if n == 0 || items[n - 1].group != it.group {
                rows.push(
                    div()
                        .px(px(10.0))
                        .pt(px(8.0))
                        .pb(px(4.0))
                        .text_size(px(11.5))
                        .text_color(t.text_faint)
                        .child(it.group)
                        .into_any_element(),
                );
            }
            let on = n == selected;
            let lead: AnyElement = match &it.glyph {
                Glyph::Icon(name) => icon(*name, 15.0).into_any_element(),
                Glyph::Status(s) => {
                    status_badge_icon(ElementId::from(("palette-st", n)), *s, 15.0, &t)
                }
            };
            let this = cx.entity();
            let chosen = it.clone();
            let mut row = div()
                .id(("palette-item", n))
                .relative()
                .flex()
                .items_center()
                .gap(px(10.0))
                .px(px(10.0))
                .py(px(8.0))
                .rounded(t.radius)
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    this.update(cx, |p, cx| p.choose(&chosen, window, cx));
                });
            row = if on {
                row.bg(soft).child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(2.0))
                        .bg(accent),
                )
            } else {
                row.hover(move |s| s.bg(hover))
            };
            rows.push(
                row.child(lead)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(it.label.clone())),
                    )
                    .children(it.detail.clone().map(|d| {
                        div()
                            .text_size(px(12.5))
                            .text_color(t.text_faint)
                            .child(SharedString::from(d))
                    }))
                    .into_any_element(),
            );
        }
        if items.is_empty() {
            rows.push(
                div()
                    .px(px(10.0))
                    .pt(px(8.0))
                    .pb(px(4.0))
                    .text_size(px(11.5))
                    .text_color(t.text_faint)
                    .child("No matches")
                    .into_any_element(),
            );
        }
        let max_h = window.viewport_size().height - px(48.0);
        scrim(cx, close).child(
            card(cx, px(640.0), max_h)
                .on_key_down(cx.listener(Self::key))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .px(px(16.0))
                        .py(px(12.0))
                        .border_b_1()
                        .border_color(t.border)
                        .child(
                            div()
                                .text_color(t.text_faint)
                                .child(icon(IconName::Search, 16.0)),
                        )
                        .child(div().flex_1().min_w_0().child(self.input.clone())),
                )
                .child(
                    div()
                        .id("palette-list")
                        .p(px(6.0))
                        .max_h(window.viewport_size().height * 0.5)
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .children(rows),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(id: &str, name: &str) -> ProjectRow {
        ProjectRow {
            id: id.into(),
            name: name.into(),
            path: "/x".into(),
            added_at: "t".into(),
            exists: true,
        }
    }

    fn chat(id: &str, title: &str, updated: &str) -> ChatEntry {
        ChatEntry {
            project: "P".into(),
            project_id: "p1".into(),
            chat: serde_json::from_value(serde_json::json!({
                "id": id, "title": title, "createdAt": "a", "updatedAt": updated
            }))
            .expect("chat"),
        }
    }

    #[test]
    fn empty_query_lists_every_group_in_order() {
        let rows = build_items(
            &[project("p1", "Alpha")],
            &[],
            &[chat("c1", "Hello", "1")],
            "/",
            "",
        );
        let groups: Vec<_> = rows.iter().map(|r| r.group).collect();
        assert_eq!(
            groups,
            [
                "Actions", "Actions", "Go to", "Go to", "Go to", "Go to", "Projects", "Chats"
            ]
        );
    }

    #[test]
    fn query_matches_labels_and_keywords_case_insensitively() {
        let rows = build_items(&[], &[], &[], "/", "  THEME ");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, "Settings");
        assert_eq!(build_items(&[], &[], &[], "/", "agents")[0].label, "Crew");
        assert!(build_items(&[], &[], &[], "/", "zzz").is_empty());
    }

    #[test]
    fn compact_row_appears_inside_a_chat_only() {
        let chats = [chat("c1", "A", "1"), chat("c2", "B", "2")];
        let inside = build_items(&[], &[], &chats, "/projects/p1/chat/c1", "");
        assert_eq!(inside[2].label, "Compact current chat");
        assert_eq!(
            inside[2].action,
            PaletteAction::Compact {
                project_id: "p1".into(),
                chat_id: "c1".into()
            }
        );
        let list = build_items(&[], &[], &chats, "/projects/p1/chat", "");
        assert_eq!(
            list[2].action,
            PaletteAction::Compact {
                project_id: "p1".into(),
                chat_id: "c2".into()
            }
        );
        assert!(
            build_items(&[], &[], &chats, "/", "")
                .iter()
                .all(|r| r.label != "Compact current chat")
        );
        assert_eq!(current_chat("/projects/p1/chat/new", &chats), None);
    }

    #[test]
    fn rows_are_capped() {
        let projects: Vec<_> = (0..60)
            .map(|i| project(&format!("p{i}"), &format!("n{i}")))
            .collect();
        assert_eq!(build_items(&projects, &[], &[], "/", "").len(), MAX_ITEMS);
    }

    #[test]
    fn new_chat_prefers_the_project_with_the_newest_run() {
        let projects = [project("a", "A"), project("b", "B")];
        assert_eq!(new_chat_project(&projects, &[]), Some("a".into()));
        assert_eq!(new_chat_project(&[], &[]), None);
    }
}
