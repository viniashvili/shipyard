//! Library page (`Library.tsx`): the layered agents as grouped cards, group management, and the agent
//! form that the edit dialog and project Team tab share.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FontWeight, IntoElement, Render, SharedString,
    Subscription, Window, div, px,
};
use serde_json::{Value, json};

use crate::api::{ApiError, call, fetch};
use crate::components::badge::{Action, ActionKind, ErrorNote};
use crate::components::icons::{IconName, icon};
use crate::components::input::{TextArea, TextInput};
use crate::components::menu::{Menu, MenuItem};
use crate::components::modal::{DialogSize, Modal, Overlay};
use crate::components::tabs::Tabs;
use crate::components::toast::{ToastInput, ToastKind, toast};
use crate::groups::{GROUPS, layout_library};
use crate::models::{
    CUSTOM, EFFORT_LEVELS, MODELS, default_effort_label, effort_levels, model_info, model_label,
    resolve_model,
};
use crate::route::navigate;
use crate::theme::{Theme, with_alpha};
use crate::types::{AgentDef, GeneratedAgent, Layer, Library, LibraryGroup};

use super::create_chat::{CreateChatEvent, CreateChatView};
use super::dialogs::{
    BtnKind, NoteTone, Select, SelectEvent, SelectOption, btn, btn_text, call_app, field,
    field_error, field_label, hint, note, run_cb, say, say_err, soft_group, value_cb,
};
use super::edit_dialog::{EditDialogProps, EditDialogView};
use super::skills::{SkillPicker, SkillsView};

/// Tools an agent can be given. `Skill` is implicit when skills are attached and never shown.
pub(crate) const TOOLS: [&str; 9] = [
    "Read",
    "Glob",
    "Grep",
    "Write",
    "Edit",
    "Bash",
    "WebSearch",
    "WebFetch",
    "NotebookEdit",
];

/// Longest group name; the same as the backend (`crates/crew/src/groups.rs`).
pub(crate) const GROUP_NAME_MAX: usize = 60;

/// `Data Engineer!` to `data-engineer`.
pub(crate) fn slugify(s: &str) -> String {
    super::skills::slug(s)
}

/// Agent names: lowercase letters, digits and dashes, not starting with a dash.
pub(crate) fn valid_agent_name(s: &str) -> bool {
    let mut it = s.chars();
    it.next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && it.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Validation of the agent form.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct AgentErrors {
    /// Name problem.
    pub name: Option<String>,
    /// Custom model problem.
    pub model: Option<String>,
    /// Prompt problem.
    pub prompt: Option<String>,
}

impl AgentErrors {
    /// How many fields fail.
    pub fn count(&self) -> usize {
        [&self.name, &self.model, &self.prompt]
            .iter()
            .filter(|e| e.is_some())
            .count()
    }
}

/// Check the agent form fields.
pub(crate) fn agent_errors(
    name: &str,
    name_locked: bool,
    existing: &[String],
    custom: bool,
    model: &str,
    prompt: &str,
) -> AgentErrors {
    let t = name.trim();
    AgentErrors {
        name: if t.is_empty() {
            Some("Name is required".into())
        } else if !valid_agent_name(t) {
            Some("Use lowercase letters, numbers and dashes only (e.g. data-engineer)".into())
        } else if !name_locked && existing.iter().any(|n| n.to_lowercase() == t) {
            Some(format!("A project agent named “{t}” already exists"))
        } else {
            None
        },
        model: (custom && model.trim().is_empty()).then(|| "Choose a model".to_string()),
        prompt: prompt
            .trim()
            .is_empty()
            .then(|| "Add a role prompt so the agent knows what to do".to_string()),
    }
}

/// After the model changed: the effort to keep and an explanation when it had to be reset.
pub(crate) fn effort_after_model(model: &str, custom: bool, effort: &str) -> (String, String) {
    let supported = effort_levels(if custom { "" } else { model });
    if !effort.is_empty() && !supported.contains(&effort) {
        (
            String::new(),
            format!(
                "Effort reset to Default: {} doesn't support {effort}.",
                model_label(model)
            ),
        )
    } else {
        (effort.to_string(), String::new())
    }
}

/// Why a group name can't be used, if it can't.
pub(crate) fn group_name_clash(name: &str, taken: &[String]) -> Option<String> {
    let t = name.trim();
    let lower = t.to_lowercase();
    let clash = !t.is_empty()
        && taken
            .iter()
            .map(String::as_str)
            .chain(GROUPS)
            .any(|n| n.to_lowercase() == lower);
    clash.then(|| format!("A group named “{t}” already exists"))
}

/// Request that puts `agent` into `to`, or out of its group when `to` is `None`.
pub(crate) fn group_request(
    agent: &str,
    to: Option<&LibraryGroup>,
) -> (&'static str, String, Option<Value>) {
    match to {
        Some(g) => (
            "POST",
            format!("/library/groups/{}/agents", g.id),
            Some(json!({ "agent": agent })),
        ),
        None => ("DELETE", format!("/library/groups/agents/{agent}"), None),
    }
}

/// Toast text after moving an agent.
pub(crate) fn move_text(agent: &str, to: Option<&str>, from: Option<&str>) -> String {
    match to {
        Some(to) => format!("Moved {agent} to {to}"),
        None => format!("Removed {agent} from {}", from.unwrap_or("its group")),
    }
}

/// Columns of an auto-fill grid with `min`-wide tracks in `avail` px.
pub(crate) fn grid_cols(avail: f32, min: f32, gap: f32) -> u16 {
    (((avail + gap) / (min + gap)).floor().max(1.0)) as u16
}

/// Width of the page content for a window: minus the sidebar (when docked) and the page padding.
pub(crate) fn content_width(window: &Window, t: &Theme) -> f32 {
    let w: f32 = window.viewport_size().width.into();
    let sidebar = if w > 760.0 { 248.0 } else { 0.0 };
    let pad: f32 = t.pad_page.into();
    (w - sidebar - 2.0 * pad).max(240.0)
}

/// A grid of cards (`.def-grid`: auto-fill, 240px minimum, 12px gap).
pub(crate) fn def_grid(t: &Theme, window: &Window, cards: Vec<AnyElement>) -> gpui::Div {
    let cols = grid_cols(content_width(window, t), 240.0, 12.0);
    div().grid().grid_cols(cols).gap(px(12.0)).children(cards)
}

/// A group heading with its count, an optional menu at the right, and the body under it.
pub(crate) fn group_section(
    t: &Theme,
    title: &str,
    count: usize,
    menu: Option<AnyElement>,
    body: impl IntoElement,
) -> gpui::Div {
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
                .child(title.to_uppercase())
                .child(
                    div()
                        .font_weight(FontWeight(500.0))
                        .opacity(0.8)
                        .child(count.to_string()),
                )
                .child(div().flex_1())
                .children(menu),
        )
        .child(body)
}

/// Card tag text of a definition's layer.
pub(crate) fn layer_tag(l: Layer) -> &'static str {
    match l {
        Layer::Builtin => "Built-in",
        Layer::Global => "Yours",
        Layer::Project => "Project",
    }
}

/// Colour box around an agent's icon (`AgentIcon`); the real icon set is shared with the shell.
pub(crate) fn agent_box(t: &Theme, name: &str, size: f32) -> gpui::Div {
    let c = t.agent_color(name);
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(size + 12.0))
        .h(px(size + 12.0))
        .rounded(t.radius)
        .bg(with_alpha(c, 0.13))
        .text_color(c)
        .child(icon(crate::components::icons::agent_icon(name), size))
}

/// One agent as a card; the same in the Library and a project's Team tab.
pub(crate) fn def_card(
    t: &Theme,
    id: impl Into<gpui::ElementId>,
    def: &AgentDef,
    learned: Option<usize>,
    menu: Option<AnyElement>,
    on_open: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let hover = t.clone();
    let tools = def.tools.iter().filter(|x| *x != "Skill").count();
    let model = def
        .model
        .as_deref()
        .map(model_label)
        .filter(|m| !m.is_empty())
        .unwrap_or("default model");
    let mut meta = format!("{model} · {tools} tools");
    if let Some(n) = learned.filter(|n| *n > 0) {
        meta.push_str(&format!(" · {n} learned"));
    }
    let skills = (!def.skills.is_empty()).then(|| {
        let n = def.skills.len();
        let miss = def
            .skills
            .iter()
            .filter(|k| k.missing == Some(true))
            .count();
        let text = format!(
            "{n} {}{}",
            if n == 1 { "skill" } else { "skills" },
            if miss > 0 {
                format!(", {miss} missing")
            } else {
                String::new()
            }
        );
        div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .text_size(px(11.5))
            .text_color(t.text_faint)
            .child(icon(
                if miss > 0 {
                    IconName::AlertTriangle
                } else {
                    IconName::BookOpen
                },
                11.0,
            ))
            .child(text)
    });
    div()
        .id(id)
        .flex()
        .flex_col()
        .gap(px(6.0))
        .p(px(14.0))
        .min_h(px(150.0))
        .cursor_pointer()
        .rounded(t.radius)
        .border_1()
        .border_color(t.border)
        .bg(with_alpha(t.surface, 0.55))
        .text_color(t.text)
        .hover(move |d| {
            d.border_color(hover.border2)
                .bg(with_alpha(hover.surface2, 0.7))
        })
        .on_click(move |_, w, cx| on_open(w, cx))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .mb(px(4.0))
                .text_size(px(11.5))
                .text_color(t.text_faint)
                .child(agent_box(t, &def.name, 16.0))
                .child(div().flex_1())
                .children(menu)
                .child(layer_tag(def.source)),
        )
        .child(
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight(600.0))
                .child(def.name.clone()),
        )
        .child(
            div()
                .text_size(px(12.5))
                .text_color(t.text_dim)
                .text_ellipsis()
                .line_clamp(2)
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
                .text_size(px(11.5))
                .text_color(t.text_faint)
                .truncate()
                .child(meta),
        )
        .children(skills)
        .into_any_element()
}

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

/// The agents tab: groups of cards plus the group and edit dialogs.
pub struct LibraryEditor {
    lib: Option<Result<Library, ApiError>>,
    menu: Option<String>,
    /// The AI "new agent" chat, shown in place of the list.
    creating: Option<Entity<CreateChatView>>,
    /// The plain "new agent" form, shown in place of the list.
    manual: Option<Entity<AgentForm>>,
}

impl LibraryEditor {
    /// Create / install buttons; the page puts them on the tab row.
    pub fn toolbar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.creating.is_some() || self.manual.is_some() {
            return None;
        }
        let t = Theme::get(cx).clone();
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(div().flex_1())
                .child(
                    btn("new-group", BtnKind::Plain, false, true, &t)
                        .on_click(
                            cx.listener(|this, _, w, cx| this.open_group_name(None, None, w, cx)),
                        )
                        .child(icon(IconName::FolderPlus, 14.0))
                        .child("New group"),
                )
                .child(
                    btn("new-agent", BtnKind::Light, false, true, &t)
                        .on_click(cx.listener(|this, _, w, cx| this.open_create_chat(w, cx)))
                        .child(icon(IconName::Plus, 14.0))
                        .child("New agent"),
                )
                .into_any_element(),
        )
    }

    /// Build the editor and load the library.
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut e = LibraryEditor {
            lib: None,
            menu: None,
            creating: None,
            manual: None,
        };
        e.reload(cx);
        e
    }

    /// Reload the library.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        fetch::<Library, _, _>(cx, "/library".into(), |this, res, cx| {
            this.lib = Some(res);
            cx.notify();
        });
    }

    fn data(&self) -> Option<&Library> {
        self.lib.as_ref().and_then(|l| l.as_ref().ok())
    }

    fn names(&self) -> Vec<String> {
        self.data()
            .map(|l| l.agents.iter().map(|a| a.name.clone()).collect())
            .unwrap_or_default()
    }

    fn reloader(&self, cx: &Context<Self>) -> Rc<dyn Fn(&mut App)> {
        let this = cx.weak_entity();
        Rc::new(move |cx| {
            this.update(cx, |v, cx| v.reload(cx)).ok();
        })
    }

    fn move_agent(
        &mut self,
        agent: String,
        to: Option<LibraryGroup>,
        from: Option<LibraryGroup>,
        cx: &mut Context<Self>,
    ) {
        let (method, route, body) = group_request(&agent, to.as_ref());
        call::<Value, _, _>(cx, method, route, body, move |this, res, cx| match res {
            Err(e) => say_err(cx, e.message),
            Ok(_) => {
                this.reload(cx);
                let reload = this.reloader(cx);
                let (a, f2) = (agent.clone(), from.clone());
                let undo: Rc<dyn Fn(&mut App)> = Rc::new(move |cx| {
                    let (m, r, b) = group_request(&a, f2.as_ref());
                    let reload = reload.clone();
                    call_app(cx, m, r, b, move |_, cx| reload(cx));
                });
                toast(
                    cx,
                    ToastInput {
                        text: move_text(
                            &agent,
                            to.as_ref().map(|g| g.name.as_str()),
                            from.as_ref().map(|g| g.name.as_str()),
                        )
                        .into(),
                        kind: ToastKind::Info,
                        action: Some(("Undo".into(), undo)),
                    },
                );
            }
        });
    }

    fn open_edit(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(def) = self
            .data()
            .and_then(|l| l.agents.iter().find(|a| a.name == name))
            .cloned()
        else {
            return;
        };
        let reload = self.reloader(cx);
        let (r1, r2, r3) = (reload.clone(), reload.clone(), reload);
        let own = def.source == Layer::Global && def.overrides.is_empty();
        let del_name = def.name.clone();
        let props = EditDialogProps {
            customize: def.source == Layer::Builtin,
            current: Some(def),
            project_id: None,
            existing_names: self.names(),
            on_saved: Rc::new(move |n, cx| {
                Overlay::close(cx);
                r1(cx);
                say(cx, format!("Saved {n}"));
            }),
            on_ai_applied: Rc::new(move |n, cx| {
                Overlay::close(cx);
                r2(cx);
                say(cx, format!("Updated {n} with AI"));
            }),
            on_delete: Some(Rc::new(move |cx| {
                // Your own agent goes; a built-in one (or your version of it) is hidden.
                let (m, route) = if own {
                    ("DELETE", format!("/library/agents/{del_name}?layer=global"))
                } else {
                    ("POST", format!("/library/agents/{del_name}/hide"))
                };
                let r3 = r3.clone();
                call_app(cx, m, route, None, move |res, cx| match res {
                    Ok(_) => {
                        Overlay::close(cx);
                        r3(cx);
                    }
                    Err(e) => say_err(cx, e.message),
                });
            })),
        };
        let view = cx.new(|cx| EditDialogView::ready(props, window, cx));
        Overlay::open_modal(cx, view.into());
    }

    /// Show the AI chat for a new agent; its events reload, edit, or fall back to the plain form.
    fn open_create_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chat = cx.new(|cx| CreateChatView::new(String::new(), window, cx));
        cx.subscribe_in(&chat, window, |this, _, ev, window, cx| match ev {
            CreateChatEvent::Back => {
                this.creating = None;
                this.reload(cx);
                cx.notify();
            }
            CreateChatEvent::Done(_) => this.reload(cx),
            CreateChatEvent::Open(name) => {
                this.creating = None;
                this.reload(cx);
                this.open_edit(name, window, cx);
                cx.notify();
            }
            CreateChatEvent::Manual => {
                this.creating = None;
                this.show_manual(window, cx);
                cx.notify();
            }
        })
        .detach();
        self.creating = Some(chat);
        cx.notify();
    }

    /// Show the plain new-agent form in place of the list.
    fn show_manual(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let props = AgentFormProps {
            agent: None,
            prefill: None,
            generated: None,
            project_id: None,
            existing_names: self.names(),
            customize: false,
            bare: false,
            with_delete: false,
        };
        let form = cx.new(|cx| AgentForm::new(props, window, cx));
        cx.subscribe(&form, |this, _, ev: &AgentFormEvent, cx| match ev {
            AgentFormEvent::Saved(n) => {
                this.manual = None;
                this.reload(cx);
                say(cx, format!("Saved {n}"));
                cx.notify();
            }
            AgentFormEvent::Cancel | AgentFormEvent::Deleted => {
                this.manual = None;
                cx.notify();
            }
            AgentFormEvent::DeleteRequested => {}
        })
        .detach();
        self.manual = Some(form);
        cx.notify();
    }

    fn open_group_name(
        &mut self,
        group: Option<LibraryGroup>,
        for_agent: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let taken: Vec<String> = self
            .data()
            .and_then(|l| l.groups.as_ref())
            .map(|gs| {
                gs.iter()
                    .filter(|g| Some(&g.id) != group.as_ref().map(|x| &x.id))
                    .map(|g| g.name.clone())
                    .collect()
            })
            .unwrap_or_default();
        let reload = self.reloader(cx);
        let view = cx.new(|cx| GroupNameDialog::new(group, for_agent, taken, reload, window, cx));
        Overlay::open_modal(cx, view.into());
    }

    fn open_delete_group(&mut self, group: LibraryGroup, count: usize, cx: &mut Context<Self>) {
        let reload = self.reloader(cx);
        let view = cx.new(|_| DeleteGroupDialog {
            group,
            count,
            busy: false,
            error: None,
            on_done: reload,
        });
        Overlay::open_modal(cx, view.into());
    }

    fn menu_button(
        &self,
        key: String,
        _t: &Theme,
        items: Vec<MenuItem>,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        Menu::new(items)
            .id(SharedString::from(format!("menu-{key}")))
            .into_any_element()
    }
}

impl Render for LibraryEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        if let Some(form) = self.manual.clone() {
            return div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    div().flex().child(
                        btn("library-back", BtnKind::Ghost, true, true, &t)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.manual = None;
                                cx.notify();
                            }))
                            .child(icon(IconName::ArrowLeft, 13.0))
                            .child("Back to the library"),
                    ),
                )
                .child(form)
                .into_any_element();
        }
        if let Some(chat) = self.creating.clone() {
            return div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    div().flex().child(
                        btn("library-back", BtnKind::Ghost, true, true, &t)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.creating = None;
                                this.reload(cx);
                                cx.notify();
                            }))
                            .child(icon(IconName::ArrowLeft, 13.0))
                            .child("Back to the library"),
                    ),
                )
                .child(chat)
                .into_any_element();
        }
        let body: AnyElement = match &self.lib {
            None => hint(&t, "Loading…").into_any_element(),
            Some(Err(e)) => note(&t, NoteTone::Bad, e.message.clone()).into_any_element(),
            Some(Ok(lib)) => {
                let groups: &[LibraryGroup] = lib.groups.as_deref().unwrap_or(&[]);
                let layout = layout_library(&lib.agents, groups);
                let mut sections = div().flex().flex_col().gap(px(20.0));
                let mut n = 0usize;
                let mine_groups: Vec<LibraryGroup> =
                    layout.mine.iter().map(|m| m.group.clone()).collect();
                let mut card =
                    |this: &Self, cx: &mut Context<Self>, def: &AgentDef| -> AnyElement {
                        n += 1;
                        let cur = layout
                            .mine
                            .iter()
                            .find(|g| g.group.agents.contains(&def.name))
                            .map(|g| g.group.clone());
                        let mut items: Vec<MenuItem> = mine_groups
                            .iter()
                            .map(|g| {
                                let is_cur = cur.as_ref().is_some_and(|c| c.id == g.id);
                                let (agent, to, from) = (def.name.clone(), g.clone(), cur.clone());
                                let mut it = MenuItem::new(
                                    g.name.clone(),
                                    run_cb(cx, move |v: &mut Self, _, cx| {
                                        v.menu = None;
                                        if !is_cur {
                                            v.move_agent(
                                                agent.clone(),
                                                Some(to.clone()),
                                                from.clone(),
                                                cx,
                                            );
                                        }
                                        cx.notify();
                                    }),
                                );
                                if is_cur {
                                    it.icon = Some(IconName::Check);
                                }
                                it
                            })
                            .collect();
                        let agent = def.name.clone();
                        let mut new_group = MenuItem::new(
                            "New group…",
                            Rc::new({
                                let this_ = cx.weak_entity();
                                move |w: &mut Window, cx: &mut App| {
                                    let agent = agent.clone();
                                    this_
                                        .update(cx, |v, cx| {
                                            v.menu = None;
                                            v.open_group_name(None, Some(agent), w, cx);
                                        })
                                        .ok();
                                }
                            }),
                        );
                        new_group.icon = Some(IconName::Plus);
                        items.push(new_group);
                        if let Some(c) = cur.clone() {
                            let agent = def.name.clone();
                            let mut rm = MenuItem::new(
                                "Remove from group",
                                run_cb(cx, move |v: &mut Self, _, cx| {
                                    v.menu = None;
                                    v.move_agent(agent.clone(), None, Some(c.clone()), cx);
                                    cx.notify();
                                }),
                            );
                            rm.icon = Some(IconName::X);
                            items.push(rm);
                        }
                        let menu = this.menu_button(format!("card-{}", def.name), &t, items, cx);
                        let name = def.name.clone();
                        let weak = cx.weak_entity();
                        def_card(&t, ("def", n), def, None, Some(menu), move |w, cx| {
                            weak.update(cx, |v, cx| v.open_edit(&name, w, cx)).ok();
                        })
                    };
                for m in &layout.mine {
                    let g = m.group.clone();
                    let (g1, g2) = (g.clone(), g.clone());
                    let count = m.list.len();
                    let mut rename = MenuItem::new(
                        "Rename",
                        Rc::new({
                            let weak = cx.weak_entity();
                            move |w: &mut Window, cx: &mut App| {
                                let g1 = g1.clone();
                                weak.update(cx, |v, cx| {
                                    v.menu = None;
                                    v.open_group_name(Some(g1), None, w, cx);
                                })
                                .ok();
                            }
                        }),
                    );
                    rename.icon = Some(IconName::Pencil);
                    let mut del = MenuItem::new(
                        "Delete group",
                        run_cb(cx, move |v: &mut Self, _, cx| {
                            v.menu = None;
                            v.open_delete_group(g2.clone(), count, cx);
                        }),
                    );
                    del.icon = Some(IconName::Trash);
                    del.danger = true;
                    let menu =
                        self.menu_button(format!("group-{}", g.id), &t, vec![rename, del], cx);
                    let mut cards: Vec<AnyElement> = Vec::new();
                    if m.list.is_empty() {
                        cards.push(
                            div()
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .gap(px(4.0))
                                .min_h(px(96.0))
                                .rounded(t.radius)
                                .border_1()
                                .border_dashed()
                                .border_color(t.border2)
                                .text_color(t.text_dim)
                                .child("No agents yet")
                                .child(hint(&t, "Use Move to group on any agent."))
                                .into_any_element(),
                        );
                    }
                    for def in &m.list {
                        cards.push(card(self, cx, def));
                    }
                    sections = sections.child(group_section(
                        &t,
                        &g.name,
                        m.list.len(),
                        Some(menu),
                        def_grid(&t, window, cards),
                    ));
                }
                for (group, list) in &layout.rest {
                    let cards: Vec<AnyElement> = list.iter().map(|d| card(self, cx, d)).collect();
                    sections = sections.child(group_section(
                        &t,
                        group,
                        list.len(),
                        None,
                        def_grid(&t, window, cards),
                    ));
                }
                sections.into_any_element()
            }
        };
        div()
            .flex()
            .flex_col()
            .gap(t.gap)
            .child(body)
            .into_any_element()
    }
}

/// Create or rename a group. Checks length and duplicates here; a server error shows in the same place.
pub struct GroupNameDialog {
    group: Option<LibraryGroup>,
    for_agent: Option<String>,
    taken: Vec<String>,
    input: Entity<TextInput>,
    touched: bool,
    busy: bool,
    server_error: Option<String>,
    on_done: Rc<dyn Fn(&mut App)>,
}

impl GroupNameDialog {
    pub(crate) fn new(
        group: Option<LibraryGroup>,
        for_agent: Option<String>,
        taken: Vec<String>,
        on_done: Rc<dyn Fn(&mut App)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let this = cx.weak_entity();
        let start = group.as_ref().map(|g| g.name.clone());
        let input = cx.new(|cx| {
            TextInput::new(window, cx)
                .placeholder("e.g. Release crew")
                .on_submit(move |_, _, cx| {
                    this.update(cx, |d, cx| d.submit(cx)).ok();
                })
        });
        if let Some(n) = start {
            input.update(cx, |i, cx| i.set_value(n, cx));
        }
        GroupNameDialog {
            group,
            for_agent,
            taken,
            input,
            touched: false,
            busy: false,
            server_error: None,
            on_done,
        }
    }

    fn name(&self, cx: &App) -> String {
        self.input
            .read(cx)
            .value()
            .chars()
            .take(GROUP_NAME_MAX)
            .collect()
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let name = self.name(cx).trim().to_string();
        if name.is_empty() || self.busy {
            return;
        }
        self.touched = true;
        if group_name_clash(&name, &self.taken).is_some() {
            cx.notify();
            return;
        }
        if self.group.as_ref().is_some_and(|g| g.name == name) {
            Overlay::close(cx);
            return;
        }
        self.busy = true;
        self.server_error = None;
        let done = |this: &mut Self, res: Result<Value, ApiError>, cx: &mut Context<Self>| match res
        {
            Ok(_) => {
                Overlay::close(cx);
                (this.on_done)(cx);
            }
            Err(e) => {
                this.server_error = Some(e.message);
                this.busy = false;
                cx.notify();
            }
        };
        match &self.group {
            Some(g) => call::<Value, _, _>(
                cx,
                "PATCH",
                format!("/library/groups/{}", g.id),
                Some(json!({ "name": name })),
                done,
            ),
            None => {
                let agent = self.for_agent.clone();
                call::<Value, _, _>(
                    cx,
                    "POST",
                    "/library/groups".into(),
                    Some(json!({ "name": name })),
                    move |this, res, cx| match (res, agent) {
                        (Ok(made), Some(agent)) => {
                            let Some(id) = made.get("id").and_then(Value::as_str) else {
                                return done(this, Ok(made), cx);
                            };
                            call::<Value, _, _>(
                                cx,
                                "POST",
                                format!("/library/groups/{id}/agents"),
                                Some(json!({ "agent": agent })),
                                done,
                            );
                        }
                        (res, _) => done(this, res, cx),
                    },
                );
            }
        }
        cx.notify();
    }
}

impl Render for GroupNameDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let name = self.name(cx);
        let clash = self
            .touched
            .then(|| group_name_clash(&name, &self.taken))
            .flatten()
            .or_else(|| group_name_clash(&name, &self.taken));
        let error = self.server_error.clone().or(clash);
        let editing = self.group.is_some();
        let busy = self.busy;
        let label = match (editing, busy) {
            (true, true) => "Saving…",
            (true, false) => "Save",
            (false, true) => "Creating…",
            (false, false) => "Create group",
        };
        Modal::new(
            if editing { "Rename group" } else { "New group" },
            run_cb(cx, |_, _, cx| Overlay::close(cx)),
        )
        .footer(
            div()
                .flex()
                .gap(px(10.0))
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
                    "save",
                    label,
                    BtnKind::Light,
                    false,
                    !name.trim().is_empty() && !busy,
                    &t,
                    cx.listener(|this, _, _, cx| this.submit(cx)),
                )),
        )
        .child(field(&t, "Name", self.input.clone(), error))
    }
}

struct DeleteGroupDialog {
    group: LibraryGroup,
    count: usize,
    busy: bool,
    error: Option<String>,
    on_done: Rc<dyn Fn(&mut App)>,
}

impl Render for DeleteGroupDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let name = self.group.name.clone();
        let text = if self.count > 0 {
            format!(
                "“{name}” will be removed. Its {} {} in the Library.",
                self.count,
                if self.count == 1 {
                    "agent stays"
                } else {
                    "agents stay"
                }
            )
        } else {
            format!("“{name}” is empty and will be removed.")
        };
        let id = self.group.id.clone();
        let busy = self.busy;
        Modal::new("Delete group?", run_cb(cx, |_, _, cx| Overlay::close(cx)))
            .size(DialogSize::Sm)
            .footer(
                div()
                    .flex()
                    .gap(px(10.0))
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
                        "delete",
                        if busy { "Deleting…" } else { "Delete group" },
                        BtnKind::Danger,
                        false,
                        !busy,
                        &t,
                        cx.listener(move |this, _, _, cx| {
                            this.busy = true;
                            call::<Value, _, _>(
                                cx,
                                "DELETE",
                                format!("/library/groups/{id}"),
                                None,
                                |this, res, cx| match res {
                                    Ok(_) => {
                                        Overlay::close(cx);
                                        (this.on_done)(cx);
                                    }
                                    Err(e) => {
                                        this.error = Some(e.message);
                                        this.busy = false;
                                        cx.notify();
                                    }
                                },
                            );
                            cx.notify();
                        }),
                    )),
            )
            .child(text)
            .children(self.error.clone().map(|e| note(&t, NoteTone::Bad, e)))
    }
}

/// What the agent form starts from.
#[derive(Default)]
pub struct AgentFormProps {
    /// Editing this agent (name locked).
    pub agent: Option<AgentDef>,
    /// A library definition to customise (name locked, saved as the project's copy).
    pub prefill: Option<AgentDef>,
    /// A freshly generated agent (form starts dirty).
    pub generated: Option<GeneratedAgent>,
    /// Save into this project instead of the global library.
    pub project_id: Option<String>,
    /// Names already used, for the duplicate check.
    pub existing_names: Vec<String>,
    /// Shows the "this creates a project version" note.
    pub customize: bool,
    /// Inside a dialog that has its own title: no heading row.
    pub bare: bool,
    /// Show a Delete button at the left of the footer; clicking emits [`AgentFormEvent::DeleteRequested`].
    pub with_delete: bool,
}

/// What the form reports.
#[derive(Clone, Debug)]
pub enum AgentFormEvent {
    /// Saved under this name.
    Saved(String),
    /// Cancel pressed and any changes were discarded.
    Cancel,
    /// A global version was deleted.
    Deleted,
    /// The footer Delete button was pressed.
    DeleteRequested,
}

impl EventEmitter<AgentFormEvent> for AgentForm {}

/// Edit or create an agent definition.
pub struct AgentForm {
    props: AgentFormProps,
    name_in: Entity<TextInput>,
    desc_in: Entity<TextInput>,
    custom_in: Entity<TextInput>,
    prompt_in: Entity<TextArea>,
    group_sel: Entity<Select>,
    model_sel: Entity<Select>,
    effort_sel: Entity<Select>,
    skills: Entity<SkillPicker>,
    model: String,
    custom: bool,
    effort: String,
    effort_note: String,
    tools: Vec<String>,
    pick_tools: bool,
    submitted: bool,
    busy: bool,
    discarding: bool,
    server_error: Option<String>,
    initial: String,
    init_skill_sources: Vec<(String, Option<String>)>,
    had_skills: bool,
    _subs: Vec<Subscription>,
}

fn model_options() -> Vec<SelectOption> {
    MODELS
        .iter()
        .map(|m| SelectOption::new(m.id, format!("{} — {} — {}", m.label, m.id, m.hint)))
        .chain(std::iter::once(SelectOption::new(CUSTOM, "Custom…")))
        .collect()
}

fn effort_options(model: &str, custom: bool, effort: &str) -> Vec<SelectOption> {
    let id = if custom { "" } else { model };
    let supported = effort_levels(id);
    std::iter::once(SelectOption::new("", default_effort_label(id)))
        .chain(EFFORT_LEVELS.iter().map(|l| {
            let mut o = SelectOption::new(*l, *l);
            o.disabled = !supported.contains(l) && *l != effort;
            o
        }))
        .collect()
}

fn group_options(current: &str) -> Vec<SelectOption> {
    std::iter::once(SelectOption::new("", "No group"))
        .chain(GROUPS.iter().map(|g| SelectOption::new(*g, *g)))
        .chain(
            (!current.is_empty() && !GROUPS.contains(&current))
                .then(|| SelectOption::new(current, current)),
        )
        .collect()
}

impl AgentForm {
    /// Build the form.
    pub fn new(props: AgentFormProps, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let init = props.agent.as_ref().or(props.prefill.as_ref());
        let gen_ = props.generated.as_ref();
        let name = init
            .map(|a| a.name.clone())
            .or_else(|| gen_.map(|g| g.name.clone()))
            .unwrap_or_default();
        let description = init
            .map(|a| a.description.clone())
            .or_else(|| gen_.map(|g| g.description.clone()))
            .unwrap_or_default();
        let group = init.and_then(|a| a.group.clone()).unwrap_or_default();
        let model = init
            .and_then(|a| a.model.clone())
            .or_else(|| gen_.map(|g| g.model.clone()))
            .unwrap_or_else(|| "sonnet".into());
        let custom = model_info(&model).is_none();
        let effort = init
            .and_then(|a| a.effort.clone())
            .or_else(|| gen_.and_then(|g| g.effort.clone()))
            .unwrap_or_default();
        let tools: Vec<String> = init
            .map(|a| a.tools.clone())
            .or_else(|| gen_.map(|g| g.tools.clone()))
            .map(|t| t.into_iter().filter(|x| x != "Skill").collect())
            .unwrap_or_else(|| TOOLS.iter().map(|s| s.to_string()).collect());
        let prompt = init
            .map(|a| a.prompt.clone())
            .or_else(|| gen_.map(|g| g.prompt.clone()))
            .unwrap_or_default();
        let skill_refs: Vec<(String, Option<String>)> = init
            .map(|a| {
                a.skills
                    .iter()
                    .map(|k| (k.name.clone(), k.source.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let had_skills = init.is_some();

        let name_in = cx.new(|cx| TextInput::new(window, cx).placeholder("data-engineer"));
        let desc_in = cx.new(|cx| TextInput::new(window, cx));
        let custom_in = cx.new(|cx| TextInput::new(window, cx).placeholder("claude-opus-4-1"));
        let prompt_in = cx.new(|cx| {
            TextArea::new(window, cx)
                .rows(crate::theme::EDITOR_ROWS)
                .placeholder("You are a careful backend engineer…")
        });
        name_in.update(cx, |i, cx| i.set_value(name, cx));
        desc_in.update(cx, |i, cx| i.set_value(description, cx));
        prompt_in.update(cx, |i, cx| i.set_value(prompt, cx));
        if custom {
            custom_in.update(cx, |i, cx| i.set_value(model.clone(), cx));
        }
        let group_sel = cx.new(|_| Select::new("group", group_options(&group), &group));
        let model_value = if custom {
            CUSTOM.to_string()
        } else {
            resolve_model(&model).to_string()
        };
        let model_sel = cx.new(|_| Select::new("model", model_options(), &model_value));
        let effort_sel =
            cx.new(|_| Select::new("effort", effort_options(&model, custom, &effort), &effort));
        let skills = cx.new(|cx| {
            SkillPicker::new(
                skill_refs.iter().map(|(n, _)| n.clone()).collect(),
                window,
                cx,
            )
        });

        let mut subs = Vec::new();
        subs.push(cx.subscribe(&model_sel, |this, _, ev: &SelectEvent, cx| {
            let SelectEvent::Change(v) = ev;
            if v == CUSTOM {
                this.custom = true;
            } else {
                this.custom = false;
                this.model = v.clone();
            }
            this.refresh_effort(cx);
        }));
        subs.push(
            cx.subscribe(&effort_sel, |this, sel, ev: &SelectEvent, cx| {
                let SelectEvent::Change(v) = ev;
                this.effort = v.clone();
                this.effort_note.clear();
                let _ = sel;
                cx.notify();
            }),
        );
        subs.push(cx.observe(&skills, |_, _, cx| cx.notify()));

        let mut form = AgentForm {
            props,
            name_in,
            desc_in,
            custom_in,
            prompt_in,
            group_sel,
            model_sel,
            effort_sel,
            skills,
            model,
            custom,
            effort,
            effort_note: String::new(),
            tools,
            pick_tools: false,
            submitted: false,
            busy: false,
            discarding: false,
            server_error: None,
            initial: String::new(),
            init_skill_sources: skill_refs,
            had_skills,
            _subs: subs,
        };
        form.initial = if form.props.generated.is_some()
            && form.props.agent.is_none()
            && form.props.prefill.is_none()
        {
            "\u{0}generated".into()
        } else {
            form.snapshot(cx)
        };
        form
    }

    fn effective_model(&self, cx: &App) -> String {
        if self.custom {
            self.custom_in.read(cx).value().to_string()
        } else {
            self.model.clone()
        }
    }

    fn refresh_effort(&mut self, cx: &mut Context<Self>) {
        let model = self.effective_model(cx);
        let (effort, note) = effort_after_model(&model, self.custom, &self.effort);
        self.effort = effort;
        self.effort_note = note;
        let opts = effort_options(&model, self.custom, &self.effort);
        let e = self.effort.clone();
        self.effort_sel.update(cx, |s, cx| {
            s.set_options(opts, cx);
            s.set_value(&e, cx);
            s.set_enabled(
                !effort_levels(if self.custom { "" } else { &model }).is_empty(),
                cx,
            );
        });
        cx.notify();
    }

    fn snapshot(&self, cx: &App) -> String {
        format!(
            "{:?}",
            (
                self.name_in.read(cx).value(),
                self.desc_in.read(cx).value(),
                self.group_sel.read(cx).value(),
                self.effective_model(cx),
                &self.effort,
                &self.tools,
                self.prompt_in.read(cx).value(),
                self.skills.read(cx).value(),
            )
        )
    }

    /// Whether anything changed since the form opened or was last saved.
    pub fn is_dirty(&self, cx: &App) -> bool {
        self.snapshot(cx) != self.initial
    }

    fn name_locked(&self) -> bool {
        self.props.agent.is_some() || self.props.prefill.is_some()
    }

    fn errors(&self, cx: &App) -> AgentErrors {
        agent_errors(
            self.name_in.read(cx).value(),
            self.name_locked(),
            &self.props.existing_names,
            self.custom,
            &self.effective_model(cx),
            self.prompt_in.read(cx).value(),
        )
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.is_dirty(cx) {
            self.discarding = true;
            cx.notify();
        } else {
            cx.emit(AgentFormEvent::Cancel);
        }
    }

    /// Ask to leave: closes at once when clean, else shows the discard prompt.
    pub fn request_cancel(&mut self, cx: &mut Context<Self>) {
        self.cancel(cx);
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        self.submitted = true;
        self.server_error = None;
        if self.errors(cx).count() > 0 || self.busy {
            cx.notify();
            return;
        }
        self.busy = true;
        let name = self.name_in.read(cx).value().trim().to_string();
        let group = self.group_sel.read(cx).value().to_string();
        let skills = self.skills.read(cx).value().to_vec();
        let skills_json = (self.had_skills || !skills.is_empty()).then(|| {
            skills
                .iter()
                .map(|n| {
                    let source = self
                        .init_skill_sources
                        .iter()
                        .find(|(k, _)| k == n)
                        .and_then(|(_, s)| s.clone());
                    json!({ "name": n, "source": source })
                })
                .collect::<Vec<_>>()
        });
        let effort = (!self.effort.is_empty()).then(|| self.effort.clone());
        let agent = json!({
            "name": name,
            "description": self.desc_in.read(cx).value(),
            "group": (!group.is_empty()).then_some(group),
            "model": self.effective_model(cx).trim(),
            "effort": effort,
            "tools": self.tools,
            "skills": skills_json,
            "prompt": self.prompt_in.read(cx).value(),
        });
        let layer = if self.props.project_id.is_some() {
            "project"
        } else {
            "global"
        };
        let route = match &self.props.project_id {
            Some(p) => format!("/library/agents?project={p}"),
            None => "/library/agents".to_string(),
        };
        let snap = self.snapshot(cx);
        call::<Value, _, _>(
            cx,
            "PUT",
            route,
            Some(json!({ "layer": layer, "agent": agent })),
            move |this, res, cx| match res {
                Ok(_) => {
                    this.initial = snap;
                    this.busy = false;
                    cx.emit(AgentFormEvent::Saved(name));
                    cx.notify();
                }
                Err(e) => {
                    this.server_error = Some(e.message);
                    this.busy = false;
                    cx.notify();
                }
            },
        );
        cx.notify();
    }

    fn toggle_tool(&mut self, tool: &str, cx: &mut Context<Self>) {
        super::skills::toggle_in(&mut self.tools, tool);
        cx.notify();
    }
}

impl AgentForm {
    /// The Delete / Cancel / Save row. A dialog (`bare`) hosts it itself, pinned under the scrolling body.
    pub fn foot(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let t = Theme::get(cx).clone();
        let errors = self.errors(cx);
        let submitted = self.submitted;
        let count = errors.count();
        let delete_global =
            self.props
                .agent
                .as_ref()
                .filter(|a| {
                    self.props.project_id.is_none() && !self.props.bare && a.source == Layer::Global
                })
                .map(|a| {
                    let confirm = format!(
                        "Delete the global version of {}?{}",
                        a.name,
                        a.overrides
                            .last()
                            .map(|l| format!(" The {} version will be used again.", l.as_str()))
                            .unwrap_or_default()
                    );
                    let route = format!("/library/agents/{}?layer=global", a.name);
                    let mut act = Action::new(run_cb(cx, move |this: &mut Self, _, cx| {
                        call::<Value, _, _>(cx, "DELETE", route.clone(), None, |_, res, cx| {
                            match res {
                                Ok(_) => cx.emit(AgentFormEvent::Deleted),
                                Err(e) => say_err(cx, e.message),
                            }
                        });
                        let _ = this;
                    }));
                    act.kind = ActionKind::Danger;
                    act.confirm = Some(confirm.into());
                    act.child("Delete global version")
                });

        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .children(self.props.with_delete.then(|| {
                btn("form-delete", BtnKind::Danger, false, true, &t)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(AgentFormEvent::DeleteRequested)))
                    .child(icon(IconName::Trash, 14.0))
                    .child("Delete")
            }))
            .children((submitted && count > 0).then(|| {
                field_error(
                    &t,
                    format!(
                        "Fix {count} {} to save",
                        if count == 1 { "field" } else { "fields" }
                    ),
                )
            }))
            .child(div().flex_1())
            .children(delete_global)
            .child(btn_text(
                "cancel",
                "Cancel",
                BtnKind::Plain,
                false,
                true,
                &t,
                cx.listener(|this, _, _, cx| this.cancel(cx)),
            ))
            .child(btn_text(
                "save",
                if self.busy { "Saving…" } else { "Save" },
                BtnKind::Light,
                false,
                !self.busy,
                &t,
                cx.listener(|this, _, _, cx| this.save(cx)),
            ))
    }
}

impl Render for AgentForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let errors = self.errors(cx);
        let submitted = self.submitted;
        let locked = self.name_locked();
        let name_v = self.name_in.read(cx).value().to_string();
        let show_name = submitted || (!name_v.is_empty() && !locked);
        let suggestion = slugify(&name_v);
        let custom = self.custom;
        let bare = self.props.bare;

        let name_control: AnyElement = if locked {
            div()
                .px(px(11.0))
                .py(px(8.0))
                .rounded(t.radius)
                .border_1()
                .border_color(t.border2)
                .bg(t.field)
                .text_color(t.text_dim)
                .child(name_v.clone())
                .into_any_element()
        } else {
            self.name_in.clone().into_any_element()
        };
        let basics = soft_group(&t, Some("Basics"))
            .child(field(
                &t,
                "Name",
                name_control,
                show_name.then(|| errors.name.clone()).flatten(),
            ))
            .children(
                (show_name && !locked && !suggestion.is_empty() && suggestion != name_v.trim())
                    .then(|| {
                        let s = suggestion.clone();
                        btn_text(
                            "suggest",
                            format!("Use “{suggestion}”"),
                            BtnKind::Plain,
                            true,
                            true,
                            &t,
                            cx.listener(move |this, _, _, cx| {
                                let s = s.clone();
                                this.name_in.update(cx, |i, cx| i.set_value(s, cx));
                                cx.notify();
                            }),
                        )
                    }),
            )
            .child(field(&t, "Description", self.desc_in.clone(), None))
            .child(field(&t, "Group", self.group_sel.clone(), None));

        let model_field = div()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(field_label(&t, "Model"))
            .child(self.model_sel.clone())
            .children(custom.then(|| self.custom_in.clone()))
            .children(
                (custom && submitted)
                    .then(|| errors.model.clone())
                    .flatten()
                    .map(|e| field_error(&t, e)),
            );
        let effort_field = div()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(field_label(&t, "Effort"))
            .child(self.effort_sel.clone())
            .children((!self.effort_note.is_empty()).then(|| hint(&t, self.effort_note.clone())));
        let model_group = soft_group(&t, None).child(
            div()
                .flex()
                .gap(px(14.0))
                .child(model_field)
                .child(effort_field),
        );

        let all_tools = TOOLS.iter().all(|x| self.tools.iter().any(|y| y == x));
        let extra: Vec<String> = self
            .tools
            .iter()
            .filter(|x| !TOOLS.contains(&x.as_str()))
            .cloned()
            .collect();
        let tools_group = soft_group(&t, None)
            .child(
                btn("tools-disc", BtnKind::Ghost, true, true, &t)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.pick_tools = !this.pick_tools;
                        cx.notify();
                    }))
                    .child(icon(
                        if self.pick_tools {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        },
                        12.0,
                    ))
                    .child("Tools")
                    .child(div().text_color(t.text_faint).child(format!(
                        "· {}",
                        if all_tools {
                            "all".to_string()
                        } else {
                            format!("{} of {}", self.tools.len(), TOOLS.len())
                        }
                    ))),
            )
            .children(self.pick_tools.then(|| {
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.0))
                    .children(TOOLS.iter().enumerate().map(|(i, tool)| {
                        let on = self.tools.iter().any(|x| x == tool);
                        let tool = tool.to_string();
                        div()
                            .id(("tool", i))
                            .px(px(9.0))
                            .py(px(3.0))
                            .rounded(t.radius)
                            .border_1()
                            .border_color(if on { t.text_faint } else { t.border2 })
                            .bg(if on { t.tint_hover } else { t.tint_sm })
                            .text_size(px(12.0))
                            .text_color(if on { t.text } else { t.text_dim })
                            .cursor_pointer()
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.toggle_tool(&tool, cx)),
                            )
                            .child(tool_label(i))
                    }))
                    .children(extra.iter().enumerate().map(|(i, tool)| {
                        let tool2 = tool.clone();
                        div()
                            .id(("xtool", i))
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .px(px(9.0))
                            .py(px(3.0))
                            .rounded(t.radius)
                            .border_1()
                            .border_color(t.text_faint)
                            .bg(t.tint_hover)
                            .font_family(t.font_mono.clone())
                            .text_size(px(12.0))
                            .child(tool.clone())
                            .child(
                                div()
                                    .id(("xtool-x", i))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_tool(&tool2, cx)
                                    }))
                                    .child(icon(IconName::X, 12.0)),
                            )
                    }))
            }))
            .children(self.tools.is_empty().then(|| {
                note(
                    &t,
                    NoteTone::Warn,
                    "No tools selected: this agent can only reply with text.",
                )
            }));

        let chars = self.prompt_in.read(cx).value().chars().count();
        let prompt_group = soft_group(&t, None)
            .child(field_label(&t, "Prompt"))
            .child(self.prompt_in.clone())
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div().children(
                            submitted
                                .then(|| errors.prompt.clone())
                                .flatten()
                                .map(|e| field_error(&t, e)),
                        ),
                    )
                    .child(div().flex_1())
                    .child(hint(&t, format!("{chars} chars"))),
            );

        let header = (!self.props.bare).then(|| {
            let title = if self.props.customize {
                format!(
                    "Customize {}",
                    self.props
                        .prefill
                        .as_ref()
                        .or(self.props.agent.as_ref())
                        .map(|a| a.name.as_str())
                        .unwrap_or_default()
                )
            } else if let Some(a) = &self.props.agent {
                a.name.clone()
            } else {
                "New agent".to_string()
            };
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight(600.0))
                        .child(title),
                )
                .children(self.props.agent.as_ref().map(|a| {
                    div()
                        .text_size(px(11.0))
                        .text_color(t.text_dim)
                        .child(layer_tag(a.source))
                }))
        });

        let discard = self.discarding.then(|| {
            Modal::new(
                "Discard changes?",
                run_cb(cx, |this: &mut Self, _, cx| {
                    this.discarding = false;
                    cx.notify();
                }),
            )
            .size(DialogSize::Sm)
            .footer(
                div()
                    .flex()
                    .gap(px(10.0))
                    .child(btn_text(
                        "keep",
                        "Keep editing",
                        BtnKind::Plain,
                        false,
                        true,
                        &t,
                        cx.listener(|this, _, _, cx| {
                            this.discarding = false;
                            cx.notify();
                        }),
                    ))
                    .child(btn_text(
                        "discard",
                        "Discard",
                        BtnKind::Danger,
                        false,
                        true,
                        &t,
                        cx.listener(|this, _, _, cx| {
                            this.discarding = false;
                            this.initial = this.snapshot(cx);
                            cx.emit(AgentFormEvent::Cancel);
                            cx.notify();
                        }),
                    )),
            )
            .child("Your unsaved changes will be lost.")
        });

        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .children(header)
            .children((self.props.customize).then(|| {
                note(
                    &t,
                    NoteTone::Info,
                    "Saving creates your own version; the built-in one stays as it is.",
                )
            }))
            .child(basics)
            .child(model_group)
            .child(tools_group)
            .child(self.skills.clone())
            .child(prompt_group)
            .child(ErrorNote::new(
                self.server_error.clone().map(SharedString::from),
            ))
            .children((!bare).then(|| self.foot(cx)))
            .children(discard.map(|m| crate::components::modal::layer(window, 120, m)))
    }
}

fn tool_label(i: usize) -> &'static str {
    TOOLS.get(i).copied().unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(id: &str, name: &str) -> LibraryGroup {
        LibraryGroup {
            id: id.into(),
            name: name.into(),
            agents: vec![],
        }
    }

    #[test]
    fn agent_names() {
        assert!(valid_agent_name("data-engineer"));
        assert!(valid_agent_name("a"));
        assert!(!valid_agent_name(""));
        assert!(!valid_agent_name("-x"));
        assert!(!valid_agent_name("Data"));
        assert!(!valid_agent_name("a b"));
        assert_eq!(slugify("Data Engineer!"), "data-engineer");
    }

    #[test]
    fn agent_form_errors() {
        let ex = vec!["Taken".to_string()];
        let e = agent_errors("", false, &ex, false, "sonnet", "");
        assert_eq!((e.count(), e.model), (2, None));
        let e = agent_errors("taken", false, &ex, false, "sonnet", "p");
        assert!(e.name.is_some(), "duplicate is case-insensitive");
        assert_eq!(
            agent_errors("taken", true, &ex, false, "sonnet", "p").count(),
            0
        );
        let e = agent_errors("ok", false, &[], true, "  ", "p");
        assert_eq!(e.model.as_deref(), Some("Choose a model"));
    }

    #[test]
    fn effort_resets_when_the_model_lacks_it() {
        let (e, note) = effort_after_model("haiku", false, "high");
        assert_eq!(e, "");
        assert!(note.contains("doesn't support high"));
        let (e, note) = effort_after_model("opus", false, "high");
        assert_eq!((e.as_str(), note.as_str()), ("high", ""));
        let (e, _) = effort_after_model("some-custom-model", true, "max");
        assert_eq!(e, "max", "custom models take every level");
    }

    #[test]
    fn group_names_clash_with_yours_and_built_ins_ignoring_case() {
        let taken = vec!["Release crew".to_string()];
        assert!(group_name_clash("release CREW", &taken).is_some());
        assert!(group_name_clash("engineering", &taken).is_some());
        assert!(group_name_clash("Fresh", &taken).is_none());
        assert!(group_name_clash("  ", &taken).is_none());
    }

    #[test]
    fn move_requests_and_text() {
        let g = group("g1", "Crew");
        let (m, r, b) = group_request("pm", Some(&g));
        assert_eq!((m, r.as_str()), ("POST", "/library/groups/g1/agents"));
        assert_eq!(b, Some(json!({ "agent": "pm" })));
        let (m, r, b) = group_request("pm", None);
        assert_eq!(
            (m, r.as_str(), b),
            ("DELETE", "/library/groups/agents/pm", None)
        );
        assert_eq!(move_text("pm", Some("Crew"), None), "Moved pm to Crew");
        assert_eq!(move_text("pm", None, Some("Crew")), "Removed pm from Crew");
    }

    #[test]
    fn grid_columns_fill_the_row() {
        assert_eq!(grid_cols(100.0, 240.0, 12.0), 1);
        assert_eq!(grid_cols(240.0, 240.0, 12.0), 1);
        assert_eq!(grid_cols(492.0, 240.0, 12.0), 2);
        assert_eq!(grid_cols(996.0, 240.0, 12.0), 4);
        assert_eq!(grid_cols(995.0, 240.0, 12.0), 3);
    }

    #[test]
    fn option_lists() {
        let m = model_options();
        assert_eq!(m.len(), MODELS.len() + 1);
        assert_eq!(m.last().map(|o| o.value.as_str()), Some(CUSTOM));
        let e = effort_options("haiku", false, "");
        assert!(
            e.iter().skip(1).all(|o| o.disabled),
            "haiku takes no effort"
        );
        let e = effort_options("opus", false, "");
        assert!(e.iter().all(|o| !o.disabled));
        let g = group_options("Mine");
        assert_eq!(g.last().map(|o| o.value.as_str()), Some("Mine"));
        assert_eq!(group_options("Quality").len(), GROUPS.len() + 1);
    }
}
