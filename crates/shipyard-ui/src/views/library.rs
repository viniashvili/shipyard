//! Library page (`Library.tsx`): the layered agents as grouped cards, group management, and the agent
//! form that the edit dialog and project Team tab share.

use gpui::prelude::*;
use gpui::{Context, Entity, IntoElement, Render, SharedString, Window, div, px};

use crate::components::icons::{IconName, icon};
use crate::components::tabs::Tabs;
use crate::route::navigate;
use crate::theme::Theme;

use super::dialogs::value_cb;
use super::skills::SkillsView;

mod agent_form;
mod cards;
mod editor;
mod group_dialogs;
mod logic;

pub use agent_form::{AgentForm, AgentFormEvent, AgentFormProps};
pub(crate) use cards::{agent_box, content_width, def_grid, group_section};
pub use editor::LibraryEditor;
pub use group_dialogs::GroupNameDialog;
pub(crate) use logic::skills_value;

/// The Library page: Agents and Skills tabs.
pub struct LibraryView {
    /// Open tab: `None` is Agents, `Some("skills")` is Skills.
    pub tab: Option<String>,
    agents: Entity<LibraryEditor>,
    skills: Entity<SkillsView>,
}

impl LibraryView {
    /// Build the page for `tab`.
    pub fn new(
        tab: Option<String>,
        generate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let open_chat = generate && tab.is_none();
        LibraryView {
            tab,
            agents: cx.new(|cx| {
                let mut e = LibraryEditor::new(window, cx);
                if open_chat {
                    e.open_create_chat(window, cx);
                }
                e
            }),
            skills: cx.new(|cx| SkillsView::new(window, cx)),
        }
    }
}

impl Render for LibraryView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let skills = self.tab.as_deref() == Some("skills");
        let page = div()
            .id("library-page")
            .size_full()
            .overflow_y_scroll()
            .p(t.pad_page)
            .flex()
            .flex_col()
            .gap(t.gap)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(Tabs::new(
                        vec![
                            (false, SharedString::from("Agents")),
                            (true, SharedString::from("Skills")),
                        ],
                        skills,
                        value_cb(cx, |this: &mut Self, to_skills: bool, _, cx| {
                            this.tab = to_skills.then(|| "skills".to_string());
                            navigate(
                                if to_skills {
                                    "/library?tab=skills"
                                } else {
                                    "/library"
                                },
                                cx,
                            );
                            cx.notify();
                        }),
                    ))
                    .child(div().flex_1())
                    .children(if skills {
                        Some(self.skills.update(cx, |v, cx| v.toolbar(cx)))
                    } else {
                        self.agents.update(cx, |v, cx| v.toolbar(cx))
                    }),
            )
            .child(if skills {
                self.skills.clone().into_any_element()
            } else {
                self.agents.clone().into_any_element()
            });
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                crate::app::Topbar::new("Library")
                    .icon(icon(IconName::Library, 17.0).text_color(t.text_faint)),
            )
            .child(div().flex_1().min_h_0().child(page))
    }
}
