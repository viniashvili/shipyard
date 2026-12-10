//! "Add agents from library" dialog (`LibraryPicker.tsx`): search, multi-select and one-click add of
//! built-in and global agents to a project.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, Context, Entity, FontWeight, IntoElement, Render, SharedString, Window, div, px};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::{ApiError, call, fetch};
use crate::components::icons::{IconName, icon};
use crate::components::input::TextInput;
use crate::components::modal::{DialogSize, Modal, Overlay};
use crate::components::tabs::Tabs;
use crate::components::toast::{ToastInput, ToastKind, toast};
use crate::components::ui::{BtnKind, NoteTone, hint};
use crate::groups::by_group;
use crate::models::model_label;
use crate::state::AppState;
use crate::theme::Theme;
use crate::types::{CatalogItem, CatalogSource};

use super::dialogs::{btn_text, call_app, checkbox, note, run_cb, value_cb};
use super::library::agent_box;

/// Which catalog entries the tabs show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Everything.
    All,
    /// Shipped with the app.
    Builtin,
    /// Your own global agents.
    Global,
}

/// Catalog entries matching the source tab and the search text (name or description).
pub(crate) fn visible(items: &[CatalogItem], source: Source, query: &str) -> Vec<CatalogItem> {
    let q = query.trim().to_lowercase();
    items
        .iter()
        .filter(|i| match source {
            Source::All => true,
            Source::Builtin => i.source == CatalogSource::Builtin,
            Source::Global => i.source == CatalogSource::Global,
        })
        .filter(|i| {
            q.is_empty()
                || i.name.to_lowercase().contains(&q)
                || i.description.to_lowercase().contains(&q)
        })
        .cloned()
        .collect()
}

/// Names in `list` the project doesn't have yet.
pub(crate) fn selectable(list: &[CatalogItem]) -> Vec<String> {
    list.iter()
        .filter(|i| !i.added)
        .map(|i| i.name.clone())
        .collect()
}

/// Add every name of `names` to `selected` (no duplicates).
pub(crate) fn select_all(selected: &mut Vec<String>, names: &[String]) {
    for n in names {
        if !selected.contains(n) {
            selected.push(n.clone());
        }
    }
}

/// "Select all visible" toggle: unselect them all if all are selected, else select the rest.
pub(crate) fn toggle_all(selected: &mut Vec<String>, selectable: &[String]) {
    let all = !selectable.is_empty() && selectable.iter().all(|n| selected.contains(n));
    if all {
        selected.retain(|n| !selectable.contains(n));
    } else {
        select_all(selected, selectable);
    }
}

/// Label of the add button.
pub(crate) fn add_label(busy: bool, count: usize) -> String {
    if busy {
        "Adding…".into()
    } else if count > 0 {
        format!("Add {count} selected")
    } else {
        "Add selected".into()
    }
}

#[derive(Deserialize)]
struct Catalog {
    items: Vec<CatalogItem>,
}

/// Dialog that adds library agents to a project.
pub struct LibraryPickerView {
    /// The project the agents are added to.
    pub project_id: String,
    items: Option<Result<Vec<CatalogItem>, ApiError>>,
    query: Entity<TextInput>,
    source: Source,
    selected: Vec<String>,
    busy: bool,
    submit_error: Option<String>,
}

impl LibraryPickerView {
    /// Build the dialog and load the catalog.
    pub fn new(project_id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query =
            cx.new(|cx| TextInput::new(window, cx).placeholder("Search by name or description"));
        let mut v = LibraryPickerView {
            project_id,
            items: None,
            query,
            source: Source::All,
            selected: Vec::new(),
            busy: false,
            submit_error: None,
        };
        v.load(cx);
        v
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.items = None;
        fetch::<Catalog, _, _>(
            cx,
            format!("/projects/{}/library/catalog", self.project_id),
            |this, res, cx| {
                this.items = Some(res.map(|c| c.items));
                cx.notify();
            },
        );
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.selected.is_empty() || self.busy {
            return;
        }
        self.busy = true;
        self.submit_error = None;
        let names = self.selected.clone();
        let pid = self.project_id.clone();
        call::<Value, _, _>(
            cx,
            "POST",
            format!("/projects/{pid}/library/agents/add"),
            Some(json!({ "names": names })),
            move |this, res, cx| match res {
                Ok(_) => {
                    Overlay::close(cx);
                    AppState::global(cx).update(cx, |s, cx| s.reload_projects(cx));
                    let n = names.len();
                    let undo: Rc<dyn Fn(&mut App)> = Rc::new(move |cx| {
                        call_app(
                            cx,
                            "POST",
                            format!("/projects/{pid}/library/agents/remove"),
                            Some(json!({ "names": names })),
                            |_, cx| {
                                AppState::global(cx).update(cx, |s, cx| s.reload_projects(cx));
                            },
                        );
                    });
                    toast(
                        cx,
                        ToastInput {
                            text: format!("Added {n} {}", if n == 1 { "agent" } else { "agents" })
                                .into(),
                            kind: ToastKind::Info,
                            action: Some(("Undo".into(), undo)),
                        },
                    );
                }
                Err(e) => {
                    this.submit_error = Some(e.message);
                    this.busy = false;
                    cx.notify();
                }
            },
        );
        cx.notify();
    }

    fn toggle(&mut self, name: &str, cx: &mut Context<Self>) {
        super::skills::toggle_in(&mut self.selected, name);
        cx.notify();
    }
}

impl Render for LibraryPickerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let busy = self.busy;
        let count = self.selected.len();
        let query = self.query.read(cx).value().to_string();
        let close = run_cb(cx, |_, _, cx| Overlay::close(cx));
        let footer = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .w_full()
            .child(hint(&t, format!("{count} selected")))
            .child(div().flex_1())
            .child(btn_text(
                "cancel",
                "Cancel",
                BtnKind::Plain,
                false,
                true,
                &t,
                |_, _, cx| Overlay::close(cx),
            ))
            .child(btn_text(
                "add",
                add_label(busy, count),
                BtnKind::Light,
                false,
                count > 0 && !busy && matches!(self.items, Some(Ok(_))),
                &t,
                cx.listener(|this, _, _, cx| this.submit(cx)),
            ));
        let mut modal = Modal::new("Add agents from library", close)
            .size(DialogSize::Lg)
            .footer(footer)
            .child(self.query.clone());

        match &self.items {
            None => modal = modal.child(hint(&t, "Loading library…")),
            Some(Err(e)) => {
                modal = modal.child(note(&t, NoteTone::Bad, e.message.clone()).child(btn_text(
                    "retry",
                    "Retry",
                    BtnKind::Plain,
                    true,
                    true,
                    &t,
                    cx.listener(|this, _, _, cx| this.load(cx)),
                )));
            }
            Some(Ok(items)) if items.is_empty() => {
                modal = modal.child(hint(
                    &t,
                    "The library has no agents. Create one in Library.",
                ));
            }
            Some(Ok(items)) => {
                let has_global = items.iter().any(|i| i.source == CatalogSource::Global);
                let everything_added = items.iter().all(|i| i.added);
                let list = visible(items, self.source, &query);
                let pickable = selectable(&list);
                let all_selected =
                    !pickable.is_empty() && pickable.iter().all(|n| self.selected.contains(n));
                if has_global {
                    modal = modal.child(div().flex().child(Tabs::new(
                        vec![
                            (Source::All, SharedString::from("All")),
                            (Source::Builtin, SharedString::from("Built-in")),
                            (Source::Global, SharedString::from("Global")),
                        ],
                        self.source,
                        value_cb(cx, |this: &mut Self, s, _, cx| {
                            this.source = s;
                            cx.notify();
                        }),
                    )));
                }
                if everything_added {
                    modal = modal.child(note(
                        &t,
                        NoteTone::Info,
                        "Everything in the library is already added to this project.",
                    ));
                }
                let pick2 = pickable.clone();
                modal = modal.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            checkbox("all", all_selected, !pickable.is_empty() && !busy, &t)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    toggle_all(&mut this.selected, &pick2);
                                    cx.notify();
                                })),
                        )
                        .child("Select all visible")
                        .child(div().flex_1())
                        .child(hint(&t, format!("{} of {}", list.len(), items.len()))),
                );
                if list.is_empty() {
                    modal = modal.child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(8.0))
                            .py(px(24.0))
                            .child(format!("No matches for “{query}”"))
                            .child(btn_text(
                                "clear",
                                "Clear search",
                                BtnKind::Ghost,
                                true,
                                true,
                                &t,
                                cx.listener(|this, _, _, cx| {
                                    this.query.update(cx, |q, cx| q.set_value("", cx));
                                    this.source = Source::All;
                                    cx.notify();
                                }),
                            )),
                    );
                }
                let mut n = 0usize;
                for (group, members) in by_group(&list) {
                    let group_pick: Vec<String> = members
                        .iter()
                        .filter(|i| !i.added)
                        .map(|i| i.name.clone())
                        .collect();
                    let any_unpicked = group_pick.iter().any(|g| !self.selected.contains(g));
                    let cards = members
                        .iter()
                        .map(|i| {
                            n += 1;
                            let on = self.selected.contains(&i.name);
                            let name = i.name.clone();
                            let enabled = !i.added && !busy;
                            div()
                                .id(("pick", n))
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .px(px(10.0))
                                .py(px(8.0))
                                .rounded(t.radius)
                                .border_1()
                                .border_color(t.border)
                                .bg(if on {
                                    t.accent_soft
                                } else if i.added {
                                    t.tint_xs
                                } else {
                                    t.field
                                })
                                .when(enabled, |d| {
                                    d.cursor_pointer().on_click(
                                        cx.listener(move |this, _, _, cx| this.toggle(&name, cx)),
                                    )
                                })
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(checkbox(("pick-box", n), i.added || on, false, &t))
                                        .child(agent_box(&t, &i.name, 13.0))
                                        .child(
                                            div()
                                                .flex_1()
                                                .font_weight(FontWeight(550.0))
                                                .child(i.name.clone()),
                                        )
                                        .child(if i.added {
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .text_size(px(12.0))
                                                .text_color(t.ok_fg)
                                                .child(icon(IconName::Check, 13.0))
                                                .child("Added")
                                        } else {
                                            div().text_size(px(11.0)).text_color(t.text_dim).child(
                                                match i.source {
                                                    CatalogSource::Builtin => "BUILT-IN",
                                                    CatalogSource::Global => "GLOBAL",
                                                },
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .text_color(t.text_dim)
                                        .text_ellipsis()
                                        .line_clamp(2)
                                        .child(if i.description.is_empty() {
                                            "No description for this agent.".to_string()
                                        } else {
                                            i.description.clone()
                                        }),
                                )
                                .child(div().text_size(px(11.5)).text_color(t.text_faint).child(
                                    format!(
                                        "{}{}",
                                        i.model
                                            .as_deref()
                                            .map(model_label)
                                            .filter(|m| !m.is_empty())
                                            .unwrap_or("Default model"),
                                        i.effort
                                            .as_ref()
                                            .map(|e| format!(" · {e}"))
                                            .unwrap_or_default()
                                    ),
                                ))
                        })
                        .collect::<Vec<_>>();
                    let gp = group_pick.clone();
                    modal = modal.child(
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
                                    .child(group.to_uppercase())
                                    .child(members.len().to_string())
                                    .child(div().flex_1())
                                    .children(any_unpicked.then(|| {
                                        btn_text(
                                            SharedString::from(format!("grp-{n}")),
                                            "Select group",
                                            BtnKind::Ghost,
                                            true,
                                            !busy,
                                            &t,
                                            cx.listener(move |this, _, _, cx| {
                                                select_all(&mut this.selected, &gp);
                                                cx.notify();
                                            }),
                                        )
                                    })),
                            )
                            .child(div().grid().grid_cols(2).gap(px(10.0)).children(cards)),
                    );
                }
            }
        }
        modal.children(
            self.submit_error
                .clone()
                .map(|e| note(&t, NoteTone::Bad, e)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, desc: &str, source: CatalogSource, added: bool) -> CatalogItem {
        CatalogItem {
            name: name.into(),
            description: desc.into(),
            model: None,
            effort: None,
            source,
            group: None,
            added,
        }
    }

    fn sample() -> Vec<CatalogItem> {
        vec![
            item("pm", "plans the work", CatalogSource::Builtin, false),
            item("tester", "runs the tests", CatalogSource::Builtin, true),
            item("mine", "my own", CatalogSource::Global, false),
        ]
    }

    #[test]
    fn filters_by_source_and_text() {
        let s = sample();
        assert_eq!(visible(&s, Source::All, "").len(), 3);
        assert_eq!(visible(&s, Source::Global, "").len(), 1);
        assert_eq!(visible(&s, Source::Builtin, "TEST").len(), 1);
        assert_eq!(
            visible(&s, Source::All, "the").len(),
            2,
            "matches descriptions"
        );
        assert!(visible(&s, Source::All, "zzz").is_empty());
    }

    #[test]
    fn only_agents_the_project_lacks_are_selectable() {
        assert_eq!(selectable(&sample()), ["pm", "mine"]);
    }

    #[test]
    fn select_all_toggles_and_never_duplicates() {
        let names = vec!["pm".to_string(), "mine".to_string()];
        let mut sel = vec!["pm".to_string()];
        toggle_all(&mut sel, &names);
        assert_eq!(sel, ["pm", "mine"]);
        toggle_all(&mut sel, &names);
        assert!(sel.is_empty());
        select_all(&mut sel, &names);
        select_all(&mut sel, &names);
        assert_eq!(sel.len(), 2);
        toggle_all(&mut sel, &[]);
        assert_eq!(sel.len(), 2, "nothing to toggle");
    }

    #[test]
    fn add_button_label() {
        assert_eq!(add_label(true, 3), "Adding…");
        assert_eq!(add_label(false, 0), "Add selected");
        assert_eq!(add_label(false, 2), "Add 2 selected");
    }
}
