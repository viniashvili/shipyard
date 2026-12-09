//! Project Team tab: the project's agents as a card grid, "Add from library", what the team learned,
//! per-agent briefs and how-to guides.

use std::collections::HashSet;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, Entity, FontWeight, IntoElement, Render, SharedString,
    Transformation, Window, div, percentage, px,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::create_chat::{CreateChatEvent, CreateChatView};
use super::edit_dialog::EditDialogView;
use super::library_picker::LibraryPickerView;
use super::run_card::{BtnKind, NoteKind, agent_icon, agent_label, btn, call_on, chip, hint, note};
use crate::api::ApiError;
use crate::components::badge::{Action, ActionKind};
use crate::components::icons::{IconName, icon};
use crate::components::markdown::Markdown;
use crate::components::modal::Overlay;
use crate::components::toast::{ToastInput, ToastKind, toast};
use crate::groups::by_group;
use crate::models::model_label;
use crate::state::{AppEvent, AppState};
use crate::theme::{Theme, with_alpha};
use crate::types::{AgentDef, Briefs, CatalogItem, Guide, Layer, Lessons, Library};

/// `GET /projects/:id/library/catalog`.
#[derive(Deserialize, Default)]
struct Catalog {
    #[serde(default)]
    items: Vec<CatalogItem>,
}

/// Where a piece of loaded data stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Load<T> {
    /// Requested.
    Loading,
    /// Arrived.
    Ready(T),
    /// The request failed with this message.
    Failed(String),
}

impl<T> Load<T> {
    /// `Ready` for an `Ok`, `Failed` with the message otherwise.
    pub fn from_result(r: Result<T, ApiError>) -> Self {
        match r {
            Ok(v) => Load::Ready(v),
            Err(e) => Load::Failed(e.message),
        }
    }
}

/// Parse an API reply into `T`.
fn parse<T: DeserializeOwned>(res: Result<Value, ApiError>) -> Result<T, ApiError> {
    res.and_then(|v| {
        serde_json::from_value(v).map_err(|e| ApiError::new(format!("unexpected reply: {e}")))
    })
}

/// Label of an agent's origin on its card.
pub fn source_label(layer: Layer) -> &'static str {
    match layer {
        Layer::Project => "Project",
        Layer::Global => "Your library",
        Layer::Builtin => "Built-in",
    }
}

/// Library groups with agents this project lacks: `(group, names to add)`.
pub fn addable_groups(catalog: &[CatalogItem]) -> Vec<(String, Vec<String>)> {
    let grouped: Vec<CatalogItem> = catalog
        .iter()
        .filter(|c| c.group.as_deref().is_some_and(|g| !g.is_empty()))
        .cloned()
        .collect();
    by_group(&grouped)
        .into_iter()
        .map(|(g, list)| {
            let names = list
                .iter()
                .filter(|c| !c.added)
                .map(|c| c.name.clone())
                .collect::<Vec<_>>();
            (g, names)
        })
        .filter(|(_, names)| !names.is_empty())
        .collect()
}

/// Card footer: model, tool count (without the `Skill` tool) and lessons learned.
pub fn card_meta(def: &AgentDef, learned: usize) -> String {
    let model = def.model.as_deref().filter(|m| !m.is_empty()).map_or_else(
        || "default model".to_string(),
        |m| model_label(m).to_string(),
    );
    let tools = def.tools.iter().filter(|t| *t != "Skill").count();
    let learned = if learned > 0 {
        format!(" · {learned} learned")
    } else {
        String::new()
    };
    format!("{model} · {tools} tools{learned}")
}

/// "3 skills, 1 missing" under a card; `None` when the agent has no skills.
pub fn skills_meta(def: &AgentDef) -> Option<(String, bool)> {
    let n = def.skills.len();
    if n == 0 {
        return None;
    }
    let missing = def
        .skills
        .iter()
        .filter(|k| k.missing == Some(true))
        .count();
    let noun = if n == 1 { "skill" } else { "skills" };
    let tail = if missing > 0 {
        format!(", {missing} missing")
    } else {
        String::new()
    };
    Some((format!("{n} {noun}{tail}"), missing > 0))
}

/// A brief's first point, without its bullet and markup, as a one-line preview.
pub fn first_point(brief: &str) -> String {
    let line = brief.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let line = line.trim_start();
    let line = line
        .strip_prefix(['-', '*'])
        .map_or(line, |rest| rest.trim_start());
    line.chars().filter(|c| *c != '`' && *c != '*').collect()
}

/// Lessons to show: `(scope, label, rules)`: the whole team first, then each agent.
pub fn lesson_lists(l: &Lessons) -> Vec<(String, String, Vec<String>)> {
    let team = (!l.project.is_empty()).then(|| {
        (
            "project".to_string(),
            "Whole team".to_string(),
            l.project.clone(),
        )
    });
    team.into_iter()
        .chain(
            l.agents
                .iter()
                .map(|(a, rules)| (a.clone(), agent_label(a).to_string(), rules.clone())),
        )
        .collect()
}

/// Toast text after adding agents from the picker or a group.
pub fn added_text(names: &[String]) -> String {
    let noun = if names.len() == 1 { "agent" } else { "agents" };
    let list = if names.len() <= 3 {
        format!(": {}", names.join(", "))
    } else {
        String::new()
    };
    format!("Added {} {noun}{list}", names.len())
}

/// How many grid columns of at least 240px fit in `width` with 12px gaps.
pub fn grid_columns(width: f32) -> u16 {
    let cols = ((width + 12.0) / (240.0 + 12.0)).floor();
    // Truncation is the intent: cols is a small non-negative whole number.
    (cols.max(1.0)) as u16
}

fn info_toast(cx: &mut App, text: impl Into<SharedString>) {
    toast(
        cx,
        ToastInput {
            text: text.into(),
            kind: ToastKind::Info,
            action: None,
        },
    );
}

/// Project Team tab: agent definitions.
pub struct ProjectDefsView {
    /// Project id.
    pub project_id: String,
    lib: Load<Library>,
    catalog: Vec<CatalogItem>,
    lessons: Option<Lessons>,
    briefs: Option<Briefs>,
    guides: Option<Vec<Guide>>,
    creating: Option<Entity<CreateChatView>>,
    open: HashSet<String>,
    modal_was_open: bool,
    regenerating: bool,
}

impl ProjectDefsView {
    /// Build the view and load the library, catalog, lessons, briefs and guides.
    pub fn new(project_id: String, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut view = ProjectDefsView {
            project_id,
            lib: Load::Loading,
            catalog: Vec::new(),
            lessons: None,
            briefs: None,
            guides: None,
            creating: None,
            open: HashSet::new(),
            modal_was_open: false,
            regenerating: false,
        };
        view.reload(cx);
        view.load_extras(cx);
        let state = AppState::global(cx);
        cx.subscribe(&state, |this, _, ev: &AppEvent, cx| {
            if matches!(ev, AppEvent::ProjectsChanged) {
                this.fetch_defs(cx);
            }
        })
        .detach();
        view
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.fetch_defs(cx);
        AppState::global(cx).update(cx, |s, cx| s.reload_projects(cx));
    }

    /// Fetch the library and catalog only; `reload` also refreshes the project list, which
    /// emits `ProjectsChanged` and would loop back here.
    fn fetch_defs(&mut self, cx: &mut Context<Self>) {
        let id = self.project_id.clone();
        crate::api::fetch::<Library, _, _>(
            cx,
            format!("/library?project={id}"),
            |this, res, cx| {
                this.lib = Load::from_result(res);
                cx.notify();
            },
        );
        crate::api::fetch::<Catalog, _, _>(
            cx,
            format!("/projects/{id}/library/catalog"),
            |this, res, cx| {
                this.catalog = res.map(|c| c.items).unwrap_or_default();
                cx.notify();
            },
        );
    }

    fn load_extras(&mut self, cx: &mut Context<Self>) {
        let id = self.project_id.clone();
        crate::api::fetch::<Lessons, _, _>(
            cx,
            format!("/projects/{id}/lessons"),
            |this, res, cx| {
                this.lessons = res.ok();
                cx.notify();
            },
        );
        crate::api::fetch::<Briefs, _, _>(cx, format!("/projects/{id}/briefs"), |this, res, cx| {
            this.briefs = res.ok();
            cx.notify();
        });
        crate::api::fetch::<Vec<Guide>, _, _>(
            cx,
            format!("/projects/{id}/guides"),
            |this, res, cx| {
                this.guides = res.ok();
                cx.notify();
            },
        );
    }

    fn toggle_open(&mut self, key: String, cx: &mut Context<Self>) {
        if !self.open.remove(&key) {
            self.open.insert(key);
        }
        cx.notify();
    }

    fn add_group(&mut self, group: String, names: Vec<String>, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        let id = self.project_id.clone();
        let body = Some(json!({ "names": names }));
        call_on(
            this.clone(),
            cx,
            "POST",
            format!("/projects/{id}/library/agents/add"),
            body,
            move |v, res, cx| {
                if let Err(e) = res {
                    toast(
                        cx,
                        ToastInput {
                            text: e.message.into(),
                            kind: ToastKind::Error,
                            action: None,
                        },
                    );
                    return;
                }
                v.reload(cx);
                let undo_names = names.clone();
                let undo_id = id.clone();
                let undo: Rc<dyn Fn(&mut App)> = Rc::new(move |cx: &mut App| {
                    call_on(
                        this.clone(),
                        cx,
                        "POST",
                        format!("/projects/{undo_id}/library/agents/remove"),
                        Some(json!({ "names": undo_names })),
                        |v, _, cx| v.reload(cx),
                    );
                });
                toast(
                    cx,
                    ToastInput {
                        text: format!("Added {group}: {}", names.join(", ")).into(),
                        kind: ToastKind::Info,
                        action: Some(("Undo".to_string(), undo)),
                    },
                );
            },
        );
    }

    fn remove_lesson(&mut self, scope: String, rule: String, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        let id = self.project_id.clone();
        call_on(
            this,
            cx,
            "POST",
            format!("/projects/{id}/lessons/remove"),
            Some(json!({ "for": scope, "rule": rule })),
            |v, res, cx| {
                if let Ok(l) = parse::<Lessons>(res) {
                    v.lessons = Some(l);
                    info_toast(cx, "Removed the lesson");
                    cx.notify();
                }
            },
        );
    }

    fn remove_guide(&mut self, name: String, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        let id = self.project_id.clone();
        call_on(
            this,
            cx,
            "POST",
            format!("/projects/{id}/guides/remove"),
            Some(json!({ "name": name.clone() })),
            move |v, res, cx| {
                if let Ok(g) = parse::<Vec<Guide>>(res) {
                    v.guides = Some(g);
                    info_toast(cx, format!("Removed the {name} guide"));
                    cx.notify();
                }
            },
        );
    }

    fn regenerate_briefs(&mut self, cx: &mut Context<Self>) {
        if self.regenerating {
            return;
        }
        self.regenerating = true;
        cx.notify();
        let this = cx.entity().downgrade();
        let id = self.project_id.clone();
        call_on(
            this,
            cx,
            "POST",
            format!("/projects/{id}/briefs/regenerate"),
            None,
            |v, res, cx| {
                v.regenerating = false;
                match parse::<Briefs>(res) {
                    Ok(b) => {
                        v.briefs = Some(b);
                        info_toast(cx, "Re-read the project and rewrote the briefs");
                    }
                    Err(e) => toast(
                        cx,
                        ToastInput {
                            text: e.message.into(),
                            kind: ToastKind::Error,
                            action: None,
                        },
                    ),
                }
                cx.notify();
            },
        );
    }

    // ------------------------------------------------------------ render pieces

    fn group_title(t: &Theme, ico: Option<IconName>, title: &str, count: usize) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .text_color(t.text_faint)
            .text_size(px(12.0))
            .font_weight(FontWeight::SEMIBOLD)
            .children(ico.map(|i| icon(i, 13.0)))
            .child(title.to_uppercase())
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .opacity(0.8)
                    .child(count.to_string()),
            )
    }

    fn chevron(t: &Theme, open: bool) -> impl IntoElement {
        let c = icon(IconName::ChevronRight, 13.0).text_color(t.text_faint);
        if open {
            c.with_transformation(Transformation::rotate(percentage(0.25)))
        } else {
            c
        }
    }

    fn def_card(
        t: &Theme,
        def: &AgentDef,
        learned: usize,
        on_open: impl Fn(&mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let (dot, ring) = match def.source {
            Layer::Project => (t.violet, Some(with_alpha(t.violet, 0.18))),
            Layer::Global => (t.info, Some(with_alpha(t.info, 0.18))),
            Layer::Builtin => (t.text_faint, None),
        };
        let hover_bg = with_alpha(t.surface2, 0.7);
        let hover_border = t.border2;
        let tag = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(12.0))
                    .rounded_full()
                    .bg(ring.unwrap_or_else(gpui::transparent_black))
                    .child(div().size(px(6.0)).rounded_full().bg(dot)),
            )
            .child(source_label(def.source));
        let mut card = div()
            .id(SharedString::from(format!("def-{}", def.name)))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(px(14.0))
            .min_h(px(150.0))
            .min_w_0()
            .cursor_pointer()
            .rounded(t.radius)
            .border_1()
            .border_color(t.border)
            .bg(with_alpha(t.surface, 0.55))
            .hover(move |s| s.border_color(hover_border).bg(hover_bg))
            .on_click(move |_, window, cx| on_open(window, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .mb(px(4.0))
                    .text_size(px(11.5))
                    .text_color(t.text_faint)
                    .child(agent_icon(t, &def.name, true))
                    .child(div().flex_1())
                    .child(tag),
            )
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(def.name.clone()),
            )
            .child(
                div()
                    .text_ellipsis()
                    .line_clamp(2)
                    .text_color(t.text_dim)
                    .text_size(px(12.5))
                    .line_height(gpui::relative(1.5))
                    .child(if def.description.is_empty() {
                        "No description.".to_string()
                    } else {
                        def.description.clone()
                    }),
            )
            .child(
                div()
                    .mt_auto()
                    .pt(px(6.0))
                    .truncate()
                    .text_size(px(11.5))
                    .text_color(t.text_faint)
                    .child(card_meta(def, learned)),
            );
        if let Some((text, missing)) = skills_meta(def) {
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .text_size(px(11.5))
                    .text_color(t.text_faint)
                    .child(icon(
                        if missing {
                            IconName::AlertTriangle
                        } else {
                            IconName::BookOpen
                        },
                        11.0,
                    ))
                    .child(text),
            );
        }
        card
    }

    fn render_library(
        &mut self,
        t: &Theme,
        lib: &Library,
        cols: u16,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let this = cx.entity().downgrade();
        let pid = self.project_id.clone();
        let mut out: Vec<AnyElement> = Vec::new();

        // Toolbar: add a group, add from library, new agent.
        let addable = addable_groups(&self.catalog);
        let mut bar = div().flex().flex_wrap().items_center().gap(px(10.0));
        if !addable.is_empty() {
            bar = bar.child(hint(t, "Add a group:"));
        }
        for (group, names) in addable {
            let n = names.len();
            let weak = this.clone();
            let g = group.clone();
            bar = bar.child(
                chip(t)
                    .id(SharedString::from(format!("add-group-{group}")))
                    .child(icon(IconName::Plus, 12.0))
                    .child(group.clone())
                    .child(div().text_color(t.text_faint).child(n.to_string()))
                    .on_click(move |_, _, cx| {
                        let g = g.clone();
                        let names = names.clone();
                        weak.update(cx, |v, cx| v.add_group(g, names, cx)).ok();
                    }),
            );
        }
        let picker_pid = pid.clone();
        let weak_new = this.clone();
        bar =
            bar.child(div().flex_1())
                .child(
                    btn(t, BtnKind::Default)
                        .id("add-from-library")
                        .child(icon(IconName::Library, 14.0))
                        .child("Add from library")
                        .on_click(move |_, window, cx| {
                            let pid = picker_pid.clone();
                            let view = cx.new(|cx| LibraryPickerView::new(pid, window, cx));
                            Overlay::open_modal(cx, view.into());
                        }),
                )
                .child(
                    btn(t, BtnKind::Light)
                        .id("new-agent")
                        .child(icon(IconName::Plus, 14.0))
                        .child("New agent")
                        .on_click(move |_, window, cx| {
                            weak_new
                                .update(cx, |v, cx| {
                                    let pid = v.project_id.clone();
                                    let chat = cx.new(|cx| CreateChatView::new(pid, window, cx));
                                    cx.subscribe_in(&chat, window, |this, _, ev, window, cx| {
                                        match ev {
                                            CreateChatEvent::Back | CreateChatEvent::Manual => {
                                                this.creating = None;
                                                this.reload(cx);
                                                cx.notify();
                                            }
                                            CreateChatEvent::Done(_) => this.reload(cx),
                                            CreateChatEvent::Open(name) => {
                                                let (name, pid) =
                                                    (name.clone(), this.project_id.clone());
                                                this.creating = None;
                                                this.reload(cx);
                                                let view = cx.new(|cx| {
                                                    EditDialogView::new(
                                                        Some(name),
                                                        Some(pid),
                                                        window,
                                                        cx,
                                                    )
                                                });
                                                Overlay::open_modal(cx, view.into());
                                                cx.notify();
                                            }
                                        }
                                    })
                                    .detach();
                                    v.creating = Some(chat);
                                    cx.notify();
                                })
                                .ok();
                        }),
                );
        out.push(bar.into_any_element());

        if lib.agents.is_empty() {
            out.push(
                hint(
                    t,
                    "No agents yet. Add a group, or pick agents from the library.",
                )
                .into_any_element(),
            );
        }

        let lessons = self.lessons.clone();
        for (group, list) in by_group(&lib.agents) {
            let cards = list.iter().map(|d| {
                let learned = lessons
                    .as_ref()
                    .and_then(|l| l.agents.get(&d.name))
                    .map_or(0, Vec::len);
                let name = d.name.clone();
                let pid = pid.clone();
                Self::def_card(t, d, learned, move |window, cx| {
                    let (name, pid) = (name.clone(), pid.clone());
                    let view = cx.new(|cx| EditDialogView::new(Some(name), Some(pid), window, cx));
                    Overlay::open_modal(cx, view.into());
                })
            });
            out.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(Self::group_title(t, None, &group, list.len()))
                    .child(div().grid().grid_cols(cols).gap(px(12.0)).children(cards))
                    .into_any_element(),
            );
        }
        out
    }

    fn render_briefs(&mut self, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let briefs = self.briefs.clone()?;
        let agents: Vec<String> = match &self.lib {
            Load::Ready(l) => l
                .agents
                .iter()
                .map(|a| a.name.clone())
                .filter(|n| briefs.agents.contains_key(n))
                .collect(),
            _ => Vec::new(),
        };
        let this = cx.entity().downgrade();
        let label = if agents.is_empty() {
            "Tailor now"
        } else {
            "Re-read the project"
        };
        let regen = {
            let this = this.clone();
            Rc::new(move |_: &mut Window, cx: &mut App| {
                this.update(cx, |v, cx| v.regenerate_briefs(cx)).ok();
            })
        };
        let mut section = div().flex().flex_col().gap(px(10.0)).child(
            Self::group_title(
                t,
                Some(IconName::Target),
                "Tailored to this project",
                agents.len(),
            )
            .child(div().flex_1())
            .child(
                Action::new(regen)
                    .id("regen-briefs")
                    .kind(ActionKind::Ghost)
                    .small(true)
                    .disabled(self.regenerating)
                    .child(icon(IconName::RefreshCw, 12.0))
                    .child(label),
            ),
        );
        if agents.is_empty() {
            section = section.child(hint(
                t,
                "Before the first run, Shipyard reads the project and writes each agent a short brief: what it owns here, the commands that check its work, and the rules it must keep.",
            ));
        } else {
            let items = agents.iter().map(|a| {
                let text = briefs.agents.get(a).cloned().unwrap_or_default();
                let key = format!("brief:{a}");
                let open = self.open.contains(&key);
                let weak = this.clone();
                Self::disclosure(
                    t,
                    SharedString::from(format!("brief-{a}")),
                    open,
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .min_w_0()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(agent_label(a).to_string()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(t.text_faint)
                                .text_size(px(12.5))
                                .child(first_point(&text)),
                        ),
                    move |_, cx| {
                        let key = key.clone();
                        weak.update(cx, |v, cx| v.toggle_open(key, cx)).ok();
                    },
                    Markdown::new(text),
                )
            });
            section = section.child(div().flex().flex_col().gap(px(8.0)).children(items));
        }
        Some(section.into_any_element())
    }

    /// A `<details>` box: a summary row with a chevron, the body when open.
    fn disclosure(
        t: &Theme,
        id: SharedString,
        open: bool,
        summary: impl IntoElement,
        on_toggle: impl Fn(&mut Window, &mut App) + 'static,
        body: impl IntoElement,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .px(px(12.0))
            .py(px(8.0))
            .border_1()
            .border_color(t.border)
            .rounded(t.radius)
            .child(
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .min_w_0()
                    .cursor_pointer()
                    .text_size(px(13.0))
                    .on_click(move |_, window, cx| on_toggle(window, cx))
                    .child(Self::chevron(t, open))
                    .child(div().flex_1().min_w_0().child(summary)),
            )
            .children(open.then(|| {
                div()
                    .mt(px(6.0))
                    .text_size(px(12.5))
                    .text_color(t.text_dim)
                    .child(body)
            }))
    }

    fn render_guides(&mut self, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let guides = self.guides.clone()?;
        let this = cx.entity().downgrade();
        let mut section = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(Self::group_title(
                t,
                Some(IconName::BookOpen),
                "How-to guides",
                guides.len(),
            ));
        if guides.is_empty() {
            section = section.child(hint(
                t,
                "None yet. When a run does a kind of change that will come up again (adding an endpoint, a migration…), the orchestrator writes down how it's done here, and later runs follow it.",
            ));
        } else {
            let items = guides.iter().map(|g| {
                let key = format!("guide:{}", g.name);
                let open = self.open.contains(&key);
                let weak = this.clone();
                let weak_rm = this.clone();
                let name = g.name.clone();
                Self::disclosure(
                    t,
                    SharedString::from(format!("guide-{}", g.name)),
                    open,
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .min_w_0()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(g.name.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(t.text_faint)
                                .text_size(px(12.5))
                                .child(g.description.clone()),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("rm-guide-{}", g.name)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(28.0))
                                .rounded(t.radius)
                                .text_color(t.text_dim)
                                .hover(|s| s.bg(t.tint_hover).text_color(t.text))
                                .cursor_pointer()
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    let name = name.clone();
                                    weak_rm.update(cx, |v, cx| v.remove_guide(name, cx)).ok();
                                })
                                .child(icon(IconName::X, 13.0)),
                        ),
                    move |_, cx| {
                        let key = key.clone();
                        weak.update(cx, |v, cx| v.toggle_open(key, cx)).ok();
                    },
                    Markdown::new(g.body.clone()),
                )
            });
            section = section.child(div().flex().flex_col().gap(px(8.0)).children(items));
        }
        Some(section.into_any_element())
    }

    fn render_lessons(&mut self, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let lessons = self.lessons.clone()?;
        let this = cx.entity().downgrade();
        let lists = lesson_lists(&lessons);
        let total: usize = lists.iter().map(|(_, _, r)| r.len()).sum();
        let mut section = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(Self::group_title(
                t,
                Some(IconName::GraduationCap),
                "What the team learned",
                total,
            ));
        if lists.is_empty() {
            section = section.child(hint(
                t,
                "Nothing yet. After each run the orchestrator keeps what it had to find out, for the whole team or for one agent, and every later run gets it.",
            ));
        } else {
            let groups = lists.into_iter().map(|(scope, label, rules)| {
                let weak = this.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .px(px(12.0))
                    .py(px(10.0))
                    .border_1()
                    .border_color(t.border)
                    .rounded(t.radius)
                    .bg(with_alpha(t.surface, 0.55))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(label),
                    )
                    .children(rules.into_iter().enumerate().map(move |(i, rule)| {
                        let (scope, weak, text) = (scope.clone(), weak.clone(), rule.clone());
                        div()
                            .flex()
                            .items_start()
                            .gap(px(6.0))
                            .text_size(px(12.5))
                            .text_color(t.text_dim)
                            .line_height(gpui::relative(1.45))
                            .child(div().flex_1().min_w_0().pt(px(2.0)).child(rule))
                            .child(
                                div()
                                    .id(SharedString::from(format!("rm-lesson-{scope}-{i}")))
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .justify_center()
                                    .size(px(28.0))
                                    .rounded(t.radius)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.tint_hover).text_color(t.text))
                                    .on_click(move |_, _, cx| {
                                        let (scope, text) = (scope.clone(), text.clone());
                                        weak.update(cx, |v, cx| v.remove_lesson(scope, text, cx))
                                            .ok();
                                    })
                                    .child(icon(IconName::X, 13.0)),
                            )
                    }))
            });
            section = section.child(div().grid().grid_cols(2).gap(px(12.0)).children(groups));
        }
        Some(section.into_any_element())
    }
}

impl Render for ProjectDefsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();

        // The edit dialog and the picker change the library on their own: reload when one closes.
        let modal_open = cx
            .try_global::<Overlay>()
            .is_some_and(|o| o.modal.is_some());
        if self.modal_was_open && !modal_open {
            self.reload(cx);
            self.load_extras(cx);
        }
        self.modal_was_open = modal_open;

        let mut root = div().flex().flex_col().gap(px(12.0));

        if let Some(creating) = self.creating.clone() {
            let this = cx.entity().downgrade();
            root = root
                .child(
                    btn(&t, BtnKind::Ghost)
                        .id("defs-back")
                        .w_auto()
                        .child(icon(IconName::ArrowLeft, 14.0))
                        .child("Back to the team")
                        .on_click(move |_, _, cx| {
                            this.update(cx, |v, cx| {
                                v.creating = None;
                                v.reload(cx);
                                cx.notify();
                            })
                            .ok();
                        }),
                )
                .child(creating);
            return root;
        }

        // Page width minus sidebar (248) and page padding, for the card grid.
        let width = f32::from(window.viewport_size().width) - 248.0 - 2.0 * f32::from(t.pad_page);
        let cols = grid_columns(width);

        match self.lib.clone() {
            Load::Failed(msg) => {
                let this = cx.entity().downgrade();
                root = root.child(
                    note(&t, NoteKind::Bad, msg).child(
                        div().mt(px(10.0)).child(
                            btn(&t, BtnKind::Default)
                                .id("defs-retry")
                                .child("Retry")
                                .on_click(move |_, _, cx| {
                                    this.update(cx, |v, cx| {
                                        v.lib = Load::Loading;
                                        v.reload(cx);
                                        cx.notify();
                                    })
                                    .ok();
                                }),
                        ),
                    ),
                );
            }
            Load::Loading => root = root.child(hint(&t, "Loading…")),
            Load::Ready(lib) => {
                root = root.children(self.render_library(&t, &lib, cols, cx));
                root = root.children(self.render_briefs(&t, cx));
                root = root.children(self.render_guides(&t, cx));
                root = root.children(self.render_lessons(&t, cx));
            }
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::CatalogSource;
    use serde_json::json;

    fn item(name: &str, group: Option<&str>, added: bool) -> CatalogItem {
        CatalogItem {
            name: name.into(),
            description: String::new(),
            model: None,
            effort: None,
            source: CatalogSource::Builtin,
            group: group.map(Into::into),
            added,
        }
    }

    fn agent(v: serde_json::Value) -> AgentDef {
        serde_json::from_value(v).expect("agent")
    }

    #[test]
    fn addable_groups_list_only_missing_agents() {
        let catalog = [
            item("engineer", Some("Engineering"), true),
            item("architect", Some("Engineering"), false),
            item("tester", Some("Quality"), true),
            item("loner", None, false),
            item("blank", Some(""), false),
        ];
        let g = addable_groups(&catalog);
        assert_eq!(
            g,
            vec![("Engineering".to_string(), vec!["architect".to_string()])]
        );
    }

    #[test]
    fn card_meta_counts_tools_without_skill() {
        let def = agent(json!({
            "name": "tester", "tools": ["Read", "Skill", "Bash"], "source": "builtin", "model": "opus"
        }));
        assert_eq!(
            card_meta(&def, 0),
            format!("{} · 2 tools", model_label("opus"))
        );
        assert!(card_meta(&def, 3).ends_with(" · 3 learned"));
        let bare = agent(json!({"name": "x", "source": "project"}));
        assert_eq!(card_meta(&bare, 0), "default model · 0 tools");
    }

    #[test]
    fn skills_meta_reports_missing_ones() {
        let none = agent(json!({"name": "x", "source": "project"}));
        assert_eq!(skills_meta(&none), None);
        let def = agent(json!({
            "name": "x", "source": "project",
            "skills": [{"name": "a"}, {"name": "b", "missing": true}]
        }));
        assert_eq!(
            skills_meta(&def),
            Some(("2 skills, 1 missing".to_string(), true))
        );
        let one = agent(json!({"name": "x", "source": "project", "skills": [{"name": "a"}]}));
        assert_eq!(skills_meta(&one), Some(("1 skill".to_string(), false)));
    }

    #[test]
    fn first_point_strips_bullets_and_markup() {
        assert_eq!(
            first_point("\n  - Owns the `api` crate\n- more"),
            "Owns the api crate"
        );
        assert_eq!(first_point("* **Bold** start"), "Bold start");
        assert_eq!(first_point(""), "");
    }

    #[test]
    fn lessons_list_team_first() {
        let l: Lessons = serde_json::from_value(json!({
            "project": ["use pnpm"],
            "agents": {"orchestrator": ["be brief"], "tester": ["run all"]}
        }))
        .expect("lessons");
        let lists = lesson_lists(&l);
        let labels: Vec<_> = lists.iter().map(|(_, label, _)| label.as_str()).collect();
        assert_eq!(labels, ["Whole team", "Orchestrator", "tester"]);
        assert_eq!(lists[0].0, "project");
        let empty = Lessons::default();
        assert!(lesson_lists(&empty).is_empty());
    }

    #[test]
    fn added_text_lists_up_to_three_names() {
        let n = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(added_text(&n(&["a"])), "Added 1 agent: a");
        assert_eq!(added_text(&n(&["a", "b", "c"])), "Added 3 agents: a, b, c");
        assert_eq!(added_text(&n(&["a", "b", "c", "d"])), "Added 4 agents");
    }

    #[test]
    fn grid_columns_fit_240px_cards() {
        assert_eq!(grid_columns(100.0), 1);
        assert_eq!(grid_columns(240.0), 1);
        assert_eq!(grid_columns(492.0), 2);
        assert_eq!(grid_columns(995.0), 3);
        assert_eq!(grid_columns(996.0), 4);
    }

    #[test]
    fn source_labels() {
        assert_eq!(source_label(Layer::Builtin), "Built-in");
        assert_eq!(source_label(Layer::Global), "Your library");
        assert_eq!(source_label(Layer::Project), "Project");
    }
}
