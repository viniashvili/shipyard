//! The agent form shared by the edit dialog and the project Team tab.

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FontWeight, IntoElement, Render, SharedString,
    Subscription, Window, div, px,
};
use serde_json::{Value, json};

use crate::api::call;
use crate::components::badge::{Action, ActionKind, ErrorNote};
use crate::components::icons::{IconName, icon};
use crate::components::input::{TextArea, TextInput};
use crate::components::modal::{DialogSize, Modal};
use crate::components::ui::{BtnKind, NoteTone, field_label, hint};
use crate::groups::GROUPS;
use crate::models::{
    CUSTOM, EFFORT_LEVELS, MODELS, default_effort_label, effort_levels, model_info, resolve_model,
};
use crate::theme::Theme;
use crate::types::{AgentDef, GeneratedAgent, Layer};

use super::cards::layer_tag;
use super::logic::{AgentErrors, TOOLS, agent_errors, effort_after_model, slugify};
use crate::views::dialogs::{
    Select, SelectEvent, SelectOption, btn, btn_text, field, field_error, note, run_cb, say_err,
    soft_group,
};
use crate::views::skills::SkillPicker;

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
            .map(|a| &a.skills)
            .or_else(|| gen_.map(|g| &g.skills))
            .map(|skills| {
                skills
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
        crate::views::skills::toggle_in(&mut self.tools, tool);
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
