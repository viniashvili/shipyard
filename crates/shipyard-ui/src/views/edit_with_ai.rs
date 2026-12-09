//! "Edit with AI" for an agent definition: describe the change, review the
//! proposed definition as a diff, then apply it. Shown as a modal, or embedded inside another dialog.

use std::collections::HashSet;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, Context, Div, Entity, EventEmitter, FontWeight, SharedString, Window, div, px};
use serde_json::{Value, json};

use super::chat::{BtnKind, NoteTone, action_error, btn, field_label, hint, note, spinner};
use crate::api::{self, ApiError};
use crate::components::badge::{Badge, Tone};
use crate::components::icons::{IconName, icon};
use crate::components::input::TextArea;
use crate::components::modal::{DialogSize, Modal, Overlay};
use crate::diff::{DiffKind, DiffLine, diff_lines, diff_list};
use crate::models::{model_label, settings_chat_model};
use crate::state::AppState;
use crate::theme::{Theme, with_alpha};
use crate::types::{AgentDef, GenerateResult, GeneratedAgent, Layer, Library, ReviseRequest};

/// Longest instruction the server takes.
pub const MAX_INSTRUCTION: usize = 4000;
/// Unchanged runs longer than this collapse into a gap.
pub const COLLAPSE_OVER: usize = 6;
/// Unchanged lines kept around a change.
pub const CONTEXT: usize = 2;

/// What the view tells its host.
pub enum EditWithAiEvent {
    /// The change was saved under this name.
    Applied(String),
    /// The dialog was closed without applying.
    Closed,
}

impl EventEmitter<EditWithAiEvent> for EditWithAiView {}

// ---------------------------------------------------------------- pure logic

/// Which fields of the definition differ.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FieldChanges {
    /// Description differs.
    pub description: bool,
    /// Model differs.
    pub model: bool,
    /// Effort differs.
    pub effort: bool,
    /// Tools differ.
    pub tools: bool,
    /// Prompt differs.
    pub prompt: bool,
}

impl FieldChanges {
    /// Number of changed fields.
    pub fn count(self) -> usize {
        [
            self.description,
            self.model,
            self.effort,
            self.tools,
            self.prompt,
        ]
        .into_iter()
        .filter(|c| *c)
        .count()
    }

    /// `1 field changed` / `3 fields changed`.
    pub fn label(self) -> String {
        let n = self.count();
        format!("{n} {} changed", if n == 1 { "field" } else { "fields" })
    }

    /// Names of the unchanged fields, for the "Unchanged:" line.
    pub fn unchanged(self) -> Vec<&'static str> {
        [
            (self.description, "Description"),
            (self.model, "Model"),
            (self.effort, "Effort"),
            (self.tools, "Tools"),
            (self.prompt, "Prompt"),
        ]
        .into_iter()
        .filter(|(c, _)| !c)
        .map(|(_, n)| n)
        .collect()
    }
}

/// Compare the current definition with the AI's proposal.
pub fn fields_changed(a: &AgentDef, b: &GeneratedAgent) -> FieldChanges {
    let (removed, added) = diff_list(&a.tools, &b.tools);
    FieldChanges {
        description: a.description != b.description,
        model: a.model.as_deref().unwrap_or("") != b.model,
        effort: a.effort.as_deref().unwrap_or("") != b.effort.as_deref().unwrap_or(""),
        tools: !removed.is_empty() || !added.is_empty(),
        prompt: a.prompt != b.prompt,
    }
}

/// Where Apply saves, in words.
pub fn saves_hint(current: &AgentDef, project_id: Option<&str>) -> String {
    if project_id.is_some() {
        if current.source == Layer::Project {
            "Applying replaces this project's definition.".into()
        } else {
            format!(
                "Applying creates a project copy of {}. The {} version isn't changed.",
                current.name,
                current.source.as_str()
            )
        }
    } else if current.source == Layer::Builtin {
        "Applying creates a global copy that overrides the built-in. The built-in itself isn't changed."
            .into()
    } else {
        "Applying replaces the global definition.".into()
    }
}

/// A row of the prompt diff: a line, or a collapsed run of unchanged lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    /// One line.
    Line(DiffLine),
    /// Hidden unchanged lines; `start` identifies the run for expanding it.
    Gap {
        /// Index of the run's first line in the full diff.
        start: usize,
        /// Number of hidden lines.
        hidden: usize,
    },
}

/// Collapse long unchanged runs (except the runs in `open`), keeping [`CONTEXT`] lines next to changes.
pub fn collapse_rows(lines: &[DiffLine], open: &HashSet<usize>) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].kind != DiffKind::Same {
            rows.push(Row::Line(lines[i].clone()));
            i += 1;
            continue;
        }
        let mut j = i;
        while j < lines.len() && lines[j].kind == DiffKind::Same {
            j += 1;
        }
        let run = &lines[i..j];
        if run.len() > COLLAPSE_OVER && !open.contains(&i) {
            let head = if i == 0 { 0 } else { CONTEXT };
            let tail = if j == lines.len() { 0 } else { CONTEXT };
            rows.extend(run[..head].iter().cloned().map(Row::Line));
            rows.push(Row::Gap {
                start: i,
                hidden: run.len() - head - tail,
            });
            rows.extend(run[run.len() - tail..].iter().cloned().map(Row::Line));
        } else {
            rows.extend(run.iter().cloned().map(Row::Line));
        }
        i = j;
    }
    rows
}

/// Gutter of a diff line.
pub fn diff_prefix(kind: DiffKind) -> &'static str {
    match kind {
        DiffKind::Add => "+ ",
        DiffKind::Del => "− ",
        DiffKind::Same => "  ",
    }
}

/// `(empty)`, `default`, ... for an empty value.
pub fn show(v: Option<&str>, empty: &str) -> String {
    match v {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => empty.to_string(),
    }
}

/// Body of `PUT /library/agents` that saves the proposal over `current`.
pub fn apply_body(current: &AgentDef, a: &GeneratedAgent, project_id: Option<&str>) -> Value {
    let mut agent = json!({
        "name": current.name, "description": a.description, "model": a.model, "tools": a.tools,
        "skills": current.skills, "prompt": a.prompt,
    });
    if let Some(e) = a.effort.as_ref().filter(|e| !e.is_empty()) {
        agent["effort"] = json!(e);
    }
    json!({ "layer": if project_id.is_some() { "project" } else { "global" }, "agent": agent })
}

// ---------------------------------------------------------------- view

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Prompt,
    Preview,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Idle,
    Loading,
    Error,
}

/// Edit an agent with AI: instruction, then a reviewed diff, then apply.
pub struct EditWithAiView {
    /// Project id; none edits the global layer.
    pub project_id: Option<String>,
    /// Agent name.
    pub name: String,
    /// The definition to change; fetched from the library when not given.
    pub current: Option<AgentDef>,
    /// The host's form has unsaved changes the AI does not see.
    pub dirty: bool,
    /// Rendered inside another dialog: no modal of its own, buttons at the end of the content.
    pub embedded: bool,
    phase: Phase,
    status: Status,
    input: Entity<TextArea>,
    error: String,
    result: Option<GeneratedAgent>,
    saving: bool,
    apply_error: String,
    confirm_discard: bool,
    open_gaps: HashSet<usize>,
    load_error: Option<String>,
    generation: u64,
}

impl EditWithAiView {
    /// A dialog for agent `name`; loads the definition from the library until [`Self::set_current`] is called.
    pub fn new(
        project_id: Option<String>,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let me = cx.entity().downgrade();
        let input = cx.new(|cx| {
            let mut a = TextArea::new(window, cx)
                .rows(4)
                .placeholder("Make this agent stricter about tests")
                .on_submit(move |_, _, cx| {
                    me.update(cx, |v, cx| v.generate(cx)).ok();
                });
            a.submit_on_mod_enter = true;
            a
        });
        cx.observe(&input, |_, _, cx| cx.notify()).detach();
        let mut v = EditWithAiView {
            project_id,
            name,
            current: None,
            dirty: false,
            embedded: false,
            phase: Phase::Prompt,
            status: Status::Idle,
            input,
            error: String::new(),
            result: None,
            saving: false,
            apply_error: String::new(),
            confirm_discard: false,
            open_gaps: HashSet::new(),
            load_error: None,
            generation: 0,
        };
        v.load_current(cx);
        v
    }

    /// Use `def` as the definition to change (skips the library fetch).
    pub fn set_current(&mut self, def: AgentDef, cx: &mut Context<Self>) {
        self.current = Some(def);
        self.load_error = None;
        cx.notify();
    }

    fn load_current(&mut self, cx: &mut Context<Self>) {
        let q = self
            .project_id
            .as_ref()
            .map(|p| format!("?project={p}"))
            .unwrap_or_default();
        let name = self.name.clone();
        api::fetch::<Library, _, _>(cx, format!("/library{q}"), move |this, res, cx| {
            if this.current.is_none() {
                match res {
                    Ok(l) => match l.agents.into_iter().find(|a| a.name == name) {
                        Some(a) => this.current = Some(a),
                        None => this.load_error = Some(format!("Agent {name} was not found.")),
                    },
                    Err(e) => this.load_error = Some(e.message),
                }
            }
            cx.notify();
        });
    }

    fn instruction(&self, cx: &App) -> String {
        self.input.read(cx).value().trim().to_string()
    }

    fn generate(&mut self, cx: &mut Context<Self>) {
        let instruction = self.instruction(cx);
        let n = instruction.chars().count();
        if instruction.is_empty()
            || n > MAX_INSTRUCTION
            || self.status == Status::Loading
            || self.current.is_none()
        {
            return;
        }
        self.generation += 1;
        let generation = self.generation;
        self.status = Status::Loading;
        self.error.clear();
        let req = ReviseRequest {
            name: self.name.clone(),
            instruction,
            project_id: self.project_id.clone(),
            model: None,
        };
        let body = serde_json::to_value(&req).ok();
        cx.notify();
        api::call::<GenerateResult, _, _>(
            cx,
            "POST",
            "/library/revise".into(),
            body,
            move |this, res, cx| {
                if this.generation != generation {
                    return;
                }
                match res {
                    Ok(r) => {
                        this.result = Some(r.agent);
                        this.apply_error.clear();
                        this.status = Status::Idle;
                        this.phase = Phase::Preview;
                        this.open_gaps.clear();
                    }
                    Err(e) => {
                        this.error = e.message;
                        this.status = Status::Error;
                    }
                }
                cx.notify();
            },
        );
    }

    fn cancel_request(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.status = Status::Idle;
        self.error.clear();
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.generation += 1;
        cx.emit(EditWithAiEvent::Closed);
        if !self.embedded {
            Overlay::close(cx);
        }
    }

    fn changes(&self) -> FieldChanges {
        match (&self.current, &self.result) {
            (Some(c), Some(r)) => fields_changed(c, r),
            _ => FieldChanges::default(),
        }
    }

    fn apply(&mut self, confirmed: bool, cx: &mut Context<Self>) {
        let (Some(current), Some(result)) = (self.current.clone(), self.result.clone()) else {
            return;
        };
        if self.saving || self.changes().count() == 0 {
            return;
        }
        if self.dirty && !confirmed {
            self.confirm_discard = true;
            cx.notify();
            return;
        }
        self.confirm_discard = false;
        self.saving = true;
        self.apply_error.clear();
        let q = self
            .project_id
            .as_ref()
            .map(|p| format!("?project={p}"))
            .unwrap_or_default();
        let body = apply_body(&current, &result, self.project_id.as_deref());
        let name = self.name.clone();
        api::call::<Value, _, _>(
            cx,
            "PUT",
            format!("/library/agents{q}"),
            Some(body),
            move |this, res, cx| {
                this.saving = false;
                match res {
                    Ok(_) => {
                        cx.emit(EditWithAiEvent::Applied(name));
                        if !this.embedded {
                            Overlay::close(cx);
                        }
                    }
                    Err(ApiError { message, .. }) => this.apply_error = message,
                }
                cx.notify();
            },
        );
    }

    fn render_prompt(&mut self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let loading = self.status == Status::Loading;
        let text = self.instruction(cx);
        let n = text.chars().count();
        let too_long = n > MAX_INSTRUCTION;
        let can = !text.is_empty() && !too_long && !loading && self.current.is_some();
        let model = AppState::global(cx)
            .read(cx)
            .settings
            .as_ref()
            .map(settings_chat_model)
            .unwrap_or_else(|| "sonnet".to_string());
        let mut b = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .when(self.embedded, |d| {
                d.p(px(12.0)).bg(t.tint_sm).rounded(t.radius)
            })
            .when(!self.embedded, |d| {
                d.p(px(14.0))
                    .bg(t.surface)
                    .border_1()
                    .border_color(t.border)
                    .rounded(t.radius)
            })
            .child(field_label(t, "What should change?"))
            .child(self.input.clone());
        if n > 3500 {
            let s = format!("{n} / {MAX_INSTRUCTION}");
            b = b.child(if too_long {
                action_error(t, s)
            } else {
                hint(t, s)
            });
        }
        b = b.child(hint(
            t,
            format!(
                "The AI ({}, your Chat model in Settings) sees the current definition and proposes a full replacement. Nothing is saved until you apply it.",
                model_label(&model)
            ),
        ));
        if self.dirty {
            b = b.child(note(t, NoteTone::Warn).child(
                "AI edits the saved version. Unsaved changes in the form are not included.",
            ));
        }
        if let Some(e) = &self.load_error {
            b = b.child(note(t, NoteTone::Bad).child(e.clone()));
        }
        b = b.child(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    btn("eai-generate", t, BtnKind::Light, false, !can)
                        .child(if loading {
                            spinner("eai-spin", t, 14.0)
                        } else {
                            icon(IconName::Sparkles, 14.0).into_any_element()
                        })
                        .child(if loading { "Generating…" } else { "Generate" })
                        .when(can, |b| {
                            b.on_click(cx.listener(|this, _, _, cx| this.generate(cx)))
                        }),
                )
                .child(if loading {
                    btn("eai-cancel-req", t, BtnKind::Plain, false, false)
                        .child("Cancel")
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_request(cx)))
                } else {
                    btn("eai-cancel", t, BtnKind::Ghost, false, false)
                        .child("Cancel")
                        .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                }),
        );
        if loading {
            b = b.child(
                div()
                    .text_size(px(13.0))
                    .text_color(t.text_faint)
                    .child(format!("Revising {}…", self.name)),
            );
        }
        if self.status == Status::Error {
            b = b.child(
                note(t, NoteTone::Bad)
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(div().flex_1().child(self.error.clone()))
                    .child(
                        btn("eai-retry", t, BtnKind::Plain, true, false)
                            .child("Retry")
                            .on_click(cx.listener(|this, _, _, cx| this.generate(cx))),
                    ),
            );
        }
        b
    }

    fn render_preview(&mut self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let (Some(current), Some(result)) = (self.current.clone(), self.result.clone()) else {
            return div();
        };
        let changes = fields_changed(&current, &result);
        let mut b = div().flex().flex_col().gap(px(12.0)).child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .gap(px(4.0))
                        .text_size(px(13.5))
                        .font_weight(FontWeight(600.0))
                        .child("Proposed changes to")
                        .child(div().font_weight(FontWeight::BOLD).child(self.name.clone())),
                )
                .child(div().flex_1())
                .when(changes.count() > 0, |r| {
                    r.child(Badge::new(changes.label(), Tone::Muted))
                }),
        );
        if changes.count() == 0 {
            b = b.child(
                note(t, NoteTone::Info)
                    .child("The AI returned the same definition. Nothing would change."),
            );
        }
        b = b.child(hint(t, saves_hint(&current, self.project_id.as_deref())));
        b = b.child(self.render_diff(&current, &result, changes, t, cx));
        if !self.apply_error.is_empty() {
            b = b.child(note(t, NoteTone::Bad).child(self.apply_error.clone()));
        }
        b
    }

    fn render_diff(
        &mut self,
        before: &AgentDef,
        after: &GeneratedAgent,
        ch: FieldChanges,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let section = |label: &'static str| {
            div().flex().flex_col().gap(px(6.0)).child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight(600.0))
                    .text_color(t.text_dim)
                    .child(label),
            )
        };
        let mut out = div().flex().flex_col().gap(px(14.0));
        if ch.description {
            out = out.child(section("Description").child(pair(
                t,
                show(Some(&before.description), "(empty)"),
                show(Some(&after.description), "(empty)"),
            )));
        }
        if ch.model {
            let label = |m: Option<&str>| match m {
                Some(m) if !m.is_empty() => model_label(m).to_string(),
                _ => "default".to_string(),
            };
            out = out.child(section("Model").child(pair(
                t,
                label(before.model.as_deref()),
                label(Some(&after.model)),
            )));
        }
        if ch.effort {
            out = out.child(section("Effort").child(pair(
                t,
                show(before.effort.as_deref(), "default"),
                show(after.effort.as_deref(), "default"),
            )));
        }
        if ch.tools {
            let (removed, added) = diff_list(&before.tools, &after.tools);
            out = out.child(
                section("Tools").child(
                    div()
                        .flex()
                        .gap(px(12.0))
                        .child(tool_column(
                            t,
                            "Current",
                            &before.tools,
                            &removed,
                            DiffKind::Del,
                        ))
                        .child(tool_column(
                            t,
                            "Proposed",
                            &after.tools,
                            &added,
                            DiffKind::Add,
                        )),
                ),
            );
        }
        if ch.prompt {
            let lines = diff_lines(&before.prompt, &after.prompt);
            let rows = collapse_rows(&lines, &self.open_gaps);
            let mut block = div()
                .flex()
                .flex_col()
                .p(px(12.0))
                .bg(t.sunken2)
                .border_1()
                .border_color(t.border)
                .rounded(t.radius)
                .font_family(t.font_mono.clone())
                .text_size(px(11.5));
            for (k, r) in rows.into_iter().enumerate() {
                block = block.child(match r {
                    Row::Line(l) => diff_line(t, l.kind, &l.text).into_any_element(),
                    Row::Gap { start, hidden } => div()
                        .id(("eai-gap", k))
                        .cursor_pointer()
                        .py(px(2.0))
                        .text_color(t.text_faint)
                        .child(format!("… {hidden} unchanged lines"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_gaps.insert(start);
                            cx.notify();
                        }))
                        .into_any_element(),
                });
            }
            out = out.child(section("Prompt").child(block));
        }
        let unchanged = ch.unchanged();
        if !unchanged.is_empty() {
            out = out.child(hint(t, format!("Unchanged: {}", unchanged.join(", "))));
        }
        out
    }

    fn footer(&mut self, t: &Theme, cx: &mut Context<Self>) -> Option<Div> {
        if self.phase != Phase::Preview {
            return None;
        }
        let saving = self.saving;
        let none = self.changes().count() == 0;
        let mut f = div().flex().items_center().gap(px(10.0));
        if self.confirm_discard {
            return Some(
                f.child(div().text_color(t.text_dim).child("Discard changes?"))
                    .child(div().flex_1())
                    .child(
                        btn("eai-keep", t, BtnKind::Ghost, false, false)
                            .child("Keep editing")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.confirm_discard = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        btn("eai-discard", t, BtnKind::Danger, false, false)
                            .child("Discard and apply")
                            .on_click(cx.listener(|this, _, _, cx| this.apply(true, cx))),
                    ),
            );
        }
        f = f
            .child(
                btn("eai-change", t, BtnKind::Ghost, false, saving)
                    .child("Change instruction")
                    .when(!saving, |b| {
                        b.on_click(cx.listener(|this, _, _, cx| {
                            this.phase = Phase::Prompt;
                            this.apply_error.clear();
                            cx.notify();
                        }))
                    }),
            )
            .child(div().flex_1())
            .child(
                btn("eai-close", t, BtnKind::Plain, false, saving)
                    .child("Cancel")
                    .when(!saving, |b| {
                        b.on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                    }),
            )
            .child(
                btn("eai-apply", t, BtnKind::Light, false, saving || none)
                    .child(if saving { "Applying…" } else { "Apply" })
                    .when(!(saving || none), |b| {
                        b.on_click(cx.listener(|this, _, _, cx| this.apply(false, cx)))
                    }),
            );
        Some(f)
    }
}

/// Current and proposed value side by side.
fn pair(t: &Theme, before: String, after: String) -> Div {
    let col = |label: &'static str, kind: DiffKind, text: String| {
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(hint(t, label).text_size(px(11.5)))
            .child(diff_line(t, kind, &text))
    };
    div()
        .flex()
        .gap(px(12.0))
        .child(col("Current", DiffKind::Del, before))
        .child(col("Proposed", DiffKind::Add, after))
}

/// One diff line with its gutter and colours.
fn diff_line(t: &Theme, kind: DiffKind, text: &str) -> Div {
    let (bg, fg) = match kind {
        DiffKind::Add => (Some(with_alpha(t.ok, 0.14)), t.ok_fg),
        DiffKind::Del => (Some(with_alpha(t.err, 0.14)), t.err_fg),
        DiffKind::Same => (None, t.text_faint),
    };
    div()
        .flex()
        .text_color(fg)
        .when_some(bg, |d, bg| d.bg(bg))
        .child(diff_prefix(kind))
        .child(if text.is_empty() {
            " ".to_string()
        } else {
            text.to_string()
        })
}

fn tool_column(
    t: &Theme,
    label: &'static str,
    tools: &[String],
    marked: &[String],
    kind: DiffKind,
) -> Div {
    let mut chips = div().flex().flex_wrap().gap(px(6.0));
    for tool in tools {
        let is_marked = marked.contains(tool);
        let (bg, fg) = if !is_marked {
            (t.tint_sm, t.text_dim)
        } else if kind == DiffKind::Add {
            (with_alpha(t.ok, 0.14), t.ok_fg)
        } else {
            (with_alpha(t.err, 0.14), t.err_fg)
        };
        chips = chips.child(
            div()
                .flex()
                .px(px(9.0))
                .py(px(3.0))
                .text_size(px(12.0))
                .text_color(fg)
                .bg(bg)
                .border_1()
                .border_color(t.border2)
                .rounded(t.radius)
                .child(if is_marked {
                    format!("{}{tool}", diff_prefix(kind))
                } else {
                    tool.clone()
                }),
        );
    }
    if tools.is_empty() {
        chips = chips.child(div().text_color(t.text_faint).child("none"));
    }
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(hint(t, label).text_size(px(11.5)))
        .child(chips)
}

impl Render for EditWithAiView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let content = if self.phase == Phase::Prompt || self.result.is_none() {
            self.render_prompt(&t, cx)
        } else {
            self.render_preview(&t, cx)
        };
        let footer = self.footer(&t, cx);
        if self.embedded {
            return div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(content)
                .children(footer.map(|f| f.pt(px(12.0))))
                .into_any_element();
        }
        let me = cx.entity().downgrade();
        let title: SharedString = format!("Edit {} with AI", self.name).into();
        let mut modal = Modal::new(
            title,
            Rc::new(move |_, cx: &mut App| {
                me.update(cx, |v, cx| v.close(cx)).ok();
            }),
        )
        .size(DialogSize::Lg)
        .child(content);
        if let Some(f) = footer {
            modal = modal.footer(f);
        }
        modal.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def(source: Layer) -> AgentDef {
        serde_json::from_value(json!({
            "name": "reviewer", "description": "d", "model": "sonnet", "tools": ["Read", "Edit"],
            "prompt": "p", "source": source.as_str()
        }))
        .expect("agent")
    }

    fn generated() -> GeneratedAgent {
        GeneratedAgent {
            name: "reviewer".into(),
            description: "d".into(),
            model: "sonnet".into(),
            effort: None,
            tools: vec!["Read".into(), "Edit".into()],
            prompt: "p".into(),
        }
    }

    #[test]
    fn identical_definitions_change_nothing() {
        let ch = fields_changed(&def(Layer::Global), &generated());
        assert_eq!(ch, FieldChanges::default());
        assert_eq!(ch.label(), "0 fields changed");
        assert_eq!(ch.unchanged().len(), 5);
    }

    #[test]
    fn each_field_is_detected() {
        let mut g = generated();
        g.description = "x".into();
        g.tools = vec!["Read".into(), "Bash".into()];
        g.effort = Some("high".into());
        let ch = fields_changed(&def(Layer::Global), &g);
        assert!(ch.description && ch.tools && ch.effort && !ch.model && !ch.prompt);
        assert_eq!(ch.count(), 3);
        assert_eq!(ch.label(), "3 fields changed");
        assert_eq!(ch.unchanged(), ["Model", "Prompt"]);
        g.model = String::new();
        g.description = "d".into();
        g.tools = vec!["Edit".into(), "Read".into()];
        g.effort = None;
        let ch = fields_changed(&def(Layer::Global), &g);
        assert!(ch.model && !ch.tools);
        assert_eq!(ch.label(), "1 field changed");
    }

    #[test]
    fn save_hint_names_the_layer() {
        assert!(saves_hint(&def(Layer::Project), Some("p")).contains("replaces this project's"));
        assert!(
            saves_hint(&def(Layer::Global), Some("p"))
                .contains("project copy of reviewer. The global version")
        );
        assert!(saves_hint(&def(Layer::Builtin), None).contains("overrides the built-in"));
        assert_eq!(
            saves_hint(&def(Layer::Global), None),
            "Applying replaces the global definition."
        );
    }

    fn lines(spec: &str) -> Vec<DiffLine> {
        spec.chars()
            .map(|c| DiffLine {
                kind: match c {
                    '+' => DiffKind::Add,
                    '-' => DiffKind::Del,
                    _ => DiffKind::Same,
                },
                text: c.to_string(),
            })
            .collect()
    }

    #[test]
    fn long_unchanged_runs_collapse_to_a_gap_with_context() {
        let l = lines("+.........-");
        let rows = collapse_rows(&l, &HashSet::new());
        // 9 same lines: 2 context after the add, gap of 5, 2 context before the delete.
        assert_eq!(rows.len(), 1 + 2 + 1 + 2 + 1);
        assert_eq!(
            rows[3],
            Row::Gap {
                start: 1,
                hidden: 5
            }
        );
        let open: HashSet<usize> = [1].into();
        assert_eq!(collapse_rows(&l, &open).len(), l.len());
    }

    #[test]
    fn short_runs_and_edges_are_kept_or_trimmed() {
        assert_eq!(collapse_rows(&lines("+......-"), &HashSet::new()).len(), 8);
        // leading run: no head context; trailing run: no tail context.
        let rows = collapse_rows(&lines("........+........"), &HashSet::new());
        assert_eq!(
            rows[0],
            Row::Gap {
                start: 0,
                hidden: 6
            }
        );
        assert_eq!(rows.len(), 1 + 2 + 1 + 2 + 1);
        assert!(matches!(
            rows.last(),
            Some(Row::Gap {
                start: 9,
                hidden: 6
            })
        ));
    }

    #[test]
    fn apply_body_keeps_skills_and_picks_the_layer() {
        let mut d = def(Layer::Global);
        d.skills = vec![crate::types::AgentSkillRef {
            name: "s".into(),
            source: None,
            missing: None,
        }];
        let b = apply_body(&d, &generated(), Some("p"));
        assert_eq!(b["layer"], "project");
        assert_eq!(b["agent"]["skills"][0]["name"], "s");
        assert!(b["agent"].get("effort").is_none());
        assert_eq!(apply_body(&d, &generated(), None)["layer"], "global");
        assert_eq!(show(None, "x"), "x");
        assert_eq!(show(Some(""), "x"), "x");
        assert_eq!(show(Some("a"), "x"), "a");
        assert_eq!(diff_prefix(DiffKind::Del), "− ");
    }
}
