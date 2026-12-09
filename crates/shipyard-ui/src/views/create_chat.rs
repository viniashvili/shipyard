//! "New agent" as a conversation: describe the agent, the AI builds and
//! saves it, and every later message changes what was built.

use std::collections::HashSet;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    Context, Div, Entity, EventEmitter, FontWeight, ScrollHandle, SharedString, Window, div, px,
};
use serde_json::{Value, json};

use super::chat::{BtnKind, NoteTone, btn, card, hint, note, spinner};
use crate::api;
use crate::components::icons::{IconName, icon};
use crate::components::input::TextArea;
use crate::components::tabs::RadioSeg;
use crate::models::model_label;
use crate::theme::{Theme, with_alpha};
use crate::types::{GenerateResult, GeneratedAgent};

/// What the view tells the page that hosts it.
pub enum CreateChatEvent {
    /// Open a saved definition in the edit dialog.
    Open(String),
    /// Something was saved; refresh the lists.
    Done(String),
    /// Leave the screen.
    Back,
    /// The user picked "Manual": show the plain agent form instead.
    Manual,
}

impl EventEmitter<CreateChatEvent> for CreateChatView {}

/// Whether the agent is made with AI or by hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum How {
    Ai,
    Manual,
}

/// An agent the conversation saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Built {
    /// Saved name.
    pub name: String,
    /// `Created` or `Updated`.
    pub verb: &'static str,
    /// The definition.
    pub agent: GeneratedAgent,
}

/// One line of the conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    /// What the user typed.
    User(String),
    /// Progress; only the latest one is kept.
    Status(String),
    /// A saved agent.
    Built(Built),
    /// Something failed.
    Error(String),
}

/// Add `line`, dropping the progress line.
pub fn push_line(lines: &mut Vec<Line>, line: Line) {
    lines.retain(|l| !matches!(l, Line::Status(_)));
    lines.push(line);
}

/// Replace the progress line.
pub fn set_status(lines: &mut Vec<Line>, text: impl Into<String>) {
    push_line(lines, Line::Status(text.into()));
}

/// `name`, or `name-2`, `name-3`, ... when `taken`.
pub fn free_name(taken: &HashSet<String>, name: &str) -> String {
    let mut out = name.to_string();
    let mut i = 2;
    while taken.contains(&out) {
        out = format!("{name}-{i}");
        i += 1;
    }
    out
}

/// Query string and layer of the library endpoints for an optional project.
pub fn scope(project_id: &str) -> (String, &'static str) {
    if project_id.is_empty() {
        (String::new(), "global")
    } else {
        (format!("?project={project_id}"), "project")
    }
}

/// Body of `PUT /library/agents` for a generated agent saved as `name`.
pub fn save_body(a: &GeneratedAgent, name: &str, layer: &str) -> Value {
    let mut agent = json!({
        "name": name, "description": a.description, "model": a.model, "tools": a.tools, "prompt": a.prompt,
    });
    if let Some(e) = a.effort.as_ref().filter(|e| !e.is_empty()) {
        agent["effort"] = json!(e);
    }
    json!({ "layer": layer, "agent": agent })
}

/// "New agent" conversation. An empty `project_id` creates global agents.
pub struct CreateChatView {
    /// Project id; empty for global.
    pub project_id: String,
    lines: Vec<Line>,
    input: Entity<TextArea>,
    busy: bool,
    how: How,
    name: Option<String>,
    taken: HashSet<String>,
    generation: u64,
    open_prompts: HashSet<usize>,
    scroll: ScrollHandle,
}

impl CreateChatView {
    /// A new conversation for `project_id` (empty = global).
    pub fn new(project_id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let me = cx.entity().downgrade();
        let input = cx.new(|cx| {
            TextArea::new(window, cx)
                .bare()
                .text_size(px(16.0))
                .rows(1)
                .max_rows(8)
                .placeholder("A reviewer that checks every change for security issues…")
                .on_submit(move |_, _, cx| {
                    me.update(cx, |v, cx| v.send(cx)).ok();
                })
        });
        cx.observe(&input, |_, _, cx| cx.notify()).detach();
        CreateChatView {
            project_id,
            lines: Vec::new(),
            input,
            busy: false,
            how: How::Ai,
            name: None,
            taken: HashSet::new(),
            generation: 0,
            open_prompts: HashSet::new(),
            scroll: ScrollHandle::new(),
        }
    }

    /// Names that already exist, so a generated name does not overwrite them.
    pub fn set_existing_names(&mut self, names: impl IntoIterator<Item = String>) {
        self.taken.extend(names);
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.scroll.scroll_to_bottom();
        cx.notify();
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().trim().to_string();
        if text.is_empty() || self.busy {
            return;
        }
        self.input.update(cx, |i, cx| i.set_value("", cx));
        push_line(&mut self.lines, Line::User(text.clone()));
        self.busy = true;
        self.generation += 1;
        let generation = self.generation;
        let first = self.name.is_none();
        let current = self.name.clone();
        set_status(
            &mut self.lines,
            match &current {
                None => "Building the agent…".to_string(),
                Some(n) => format!("Changing {n}…"),
            },
        );
        let pid = (!self.project_id.is_empty()).then(|| self.project_id.clone());
        let (route, body) = match &current {
            None => {
                let mut b = json!({ "description": text });
                if let Some(p) = &pid {
                    b["projectId"] = json!(p);
                }
                ("/library/generate", b)
            }
            Some(n) => {
                let mut b = json!({ "name": n, "instruction": text });
                if let Some(p) = &pid {
                    b["projectId"] = json!(p);
                }
                ("/library/revise", b)
            }
        };
        self.changed(cx);
        api::call::<GenerateResult, _, _>(
            cx,
            "POST",
            route.into(),
            Some(body),
            move |this, res, cx| {
                if this.generation != generation {
                    return;
                }
                match res {
                    Ok(r) => {
                        let saved = match current {
                            Some(n) => n,
                            None => free_name(&this.taken, &r.agent.name),
                        };
                        set_status(&mut this.lines, format!("Saving {saved}…"));
                        this.save(r.agent, saved, first, generation, cx);
                    }
                    Err(e) => this.fail(e.message, cx),
                }
                this.changed(cx);
            },
        );
    }

    fn save(
        &mut self,
        agent: GeneratedAgent,
        name: String,
        first: bool,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        let (q, layer) = scope(&self.project_id);
        let body = save_body(&agent, &name, layer);
        api::call::<Value, _, _>(
            cx,
            "PUT",
            format!("/library/agents{q}"),
            Some(body),
            move |this, res, cx| {
                if this.generation != generation {
                    return;
                }
                match res {
                    Ok(_) => {
                        this.name = Some(name.clone());
                        this.taken.insert(name.clone());
                        push_line(
                            &mut this.lines,
                            Line::Built(Built {
                                name: name.clone(),
                                verb: if first { "Created" } else { "Updated" },
                                agent,
                            }),
                        );
                        this.busy = false;
                        cx.emit(CreateChatEvent::Done(name));
                    }
                    Err(e) => this.fail(e.message, cx),
                }
                this.changed(cx);
            },
        );
    }

    fn fail(&mut self, message: String, _cx: &mut Context<Self>) {
        push_line(&mut self.lines, Line::Error(message));
        self.busy = false;
    }

    /// Stop waiting for the AI; its answer, if it still comes, is ignored.
    fn stop(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        push_line(&mut self.lines, Line::Error("Stopped.".into()));
        self.busy = false;
        self.changed(cx);
    }

    fn composer(&mut self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let empty = self.lines.is_empty();
        let has_text = !self.input.read(cx).value().trim().is_empty();
        let placeholder: SharedString = if empty {
            "A reviewer that checks every change for security issues…".into()
        } else {
            format!(
                "Ask for a change to {}…",
                self.name.as_deref().unwrap_or("the agent")
            )
            .into()
        };
        self.input.update(cx, |i, _| i.placeholder = placeholder);
        card(t)
            .py(px(10.0))
            .px(px(14.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .min_h(px(44.0))
                    .max_h(px(200.0))
                    .overflow_hidden()
                    .text_size(px(16.0))
                    .child(self.input.clone()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(div().flex_1())
                    .child(if self.busy {
                        btn("create-stop", t, BtnKind::Plain, false, false)
                            .child("Stop")
                            .on_click(cx.listener(|this, _, _, cx| this.stop(cx)))
                    } else {
                        btn("create-send", t, BtnKind::Light, false, !has_text)
                            .child(icon(IconName::ArrowUp, 14.0))
                            .child(if empty { "Build" } else { "Send" })
                            .when(has_text, |b| {
                                b.on_click(cx.listener(|this, _, _, cx| this.send(cx)))
                            })
                    }),
            )
    }

    fn switcher(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.entity().downgrade();
        let mut seg = RadioSeg::new(
            vec![(How::Ai, "With AI".into()), (How::Manual, "Manual".into())],
            self.how,
            Rc::new(move |v: &How, _, cx| {
                if *v == How::Manual {
                    me.update(cx, |_, cx| cx.emit(CreateChatEvent::Manual)).ok();
                }
            }),
        );
        seg.label = "How to create the agent".into();
        div()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(12.0))
            .child(seg)
    }

    fn back_button(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        btn("create-back", t, BtnKind::Ghost, false, false)
            .mt(px(6.0))
            .text_color(t.text_dim)
            .child(icon(IconName::ArrowLeft, 14.0))
            .child("Back to agents")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(CreateChatEvent::Back)))
    }

    fn built_card(&self, ix: usize, b: &Built, t: &Theme, cx: &mut Context<Self>) -> Div {
        let color = t.agent_color(&b.name);
        let open = self.open_prompts.contains(&ix);
        let model = if b.agent.model.is_empty() {
            "default model".to_string()
        } else {
            model_label(&b.agent.model).to_string()
        };
        let name = b.name.clone();
        card(t)
            .border_l(px(3.0))
            .border_color(t.ok)
            .px(px(16.0))
            .py(px(14.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .size(px(28.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(t.radius)
                            .bg(with_alpha(color, 0.13))
                            .text_color(color)
                            .child(icon(IconName::Bot, 16.0)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .text_size(px(12.0))
                                    .text_color(t.ok)
                                    .child(icon(IconName::Check, 13.0))
                                    .child(b.verb),
                            )
                            .child(
                                div()
                                    .text_size(px(15.0))
                                    .font_weight(FontWeight::BOLD)
                                    .child(b.name.clone()),
                            ),
                    )
                    .child(div().flex_1())
                    .child(
                        btn(("built-open", ix), t, BtnKind::Plain, true, false)
                            .child(icon(IconName::Pencil, 13.0))
                            .child("Open")
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(CreateChatEvent::Open(name.clone()));
                            })),
                    ),
            )
            .child(div().child(b.agent.description.clone()))
            .child(hint(t, format!("{model} · {} tools", b.agent.tools.len())))
            .child(
                div()
                    .id(("built-more", ix))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .cursor_pointer()
                    .text_size(px(13.0))
                    .font_weight(FontWeight(550.0))
                    .text_color(t.text_dim)
                    .child(
                        icon(
                            if open {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            },
                            14.0,
                        )
                        .text_color(t.text_faint),
                    )
                    .child("Prompt")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.open_prompts.remove(&ix) {
                            this.open_prompts.insert(ix);
                        }
                        cx.notify();
                    })),
            )
            .when(open, |c| {
                c.child(
                    div()
                        .id(("built-prompt", ix))
                        .mt(px(8.0))
                        .max_h(px(320.0))
                        .overflow_y_scroll()
                        .p(px(12.0))
                        .bg(t.sunken2)
                        .border_1()
                        .border_color(t.border)
                        .rounded(t.radius)
                        .font_family(t.font_mono.clone())
                        .text_size(px(11.5))
                        .text_color(t.text_dim)
                        .child(b.agent.prompt.clone()),
                )
            })
    }
}

impl Render for CreateChatView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let root = div()
            .flex()
            .flex_col()
            .flex_1()
            .size_full()
            .min_h_0()
            .text_color(t.text)
            .font_family(t.font_ui.clone())
            .text_size(t.font_size);

        if self.lines.is_empty() {
            let composer = self.composer(&t, cx);
            return root.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(px(10.0))
                    .w_full()
                    .max_w(px(720.0))
                    .mx_auto()
                    .pb(px(80.0))
                    .child(icon(IconName::Sparkles, 26.0).text_color(t.violet_fg))
                    .child(
                        div()
                            .text_size(px(22.0))
                            .font_weight(FontWeight(600.0))
                            .child("New agent"),
                    )
                    .child(self.switcher(cx))
                    .child(div().w_full().child(composer))
                    .child(self.back_button(&t, cx)),
            );
        }

        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(18.0))
            .w_full()
            .max_w(px(920.0))
            .mx_auto()
            .px(px(24.0))
            .pt(px(20.0))
            .pb(px(12.0))
            .min_w_0();
        for (ix, l) in self.lines.clone().iter().enumerate() {
            col = col.child(match l {
                Line::User(s) => div()
                    .max_w(gpui::relative(0.78))
                    .self_end()
                    .px(px(18.0))
                    .py(px(12.0))
                    .bg(t.tint)
                    .border_1()
                    .border_color(t.border)
                    .rounded(t.radius)
                    .text_size(px(15.5))
                    .child(s.clone()),
                Line::Status(s) => div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(15.5))
                    .text_color(t.text_faint)
                    .child(spinner(("create-status", ix), &t, 14.0))
                    .child(s.clone()),
                Line::Error(s) => note(&t, NoteTone::Bad).child(s.clone()),
                Line::Built(b) => self.built_card(ix, b, &t, cx),
            });
        }
        if !self.busy {
            col = col.child(div().flex().justify_center().py(px(4.0)).child(
                if self.name.is_some() {
                    btn("create-done", &t, BtnKind::Light, false, false)
                        .child(icon(IconName::Check, 14.0))
                        .child("Done, back to agents")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(CreateChatEvent::Back)))
                        .into_any_element()
                } else {
                    self.back_button(&t, cx).into_any_element()
                },
            ));
        }
        let composer = self.composer(&t, cx);
        root.child(
            div()
                .id("create-thread")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .child(col),
        )
        .child(
            div()
                .w_full()
                .max_w(px(920.0))
                .mx_auto()
                .px(px(24.0))
                .pt(px(8.0))
                .child(composer),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent() -> GeneratedAgent {
        GeneratedAgent {
            name: "reviewer".into(),
            description: "d".into(),
            model: "sonnet".into(),
            effort: Some(String::new()),
            tools: vec!["Read".into()],
            prompt: "p".into(),
        }
    }

    #[test]
    fn names_get_a_numeric_suffix_when_taken() {
        let mut taken: HashSet<String> = ["a".to_string(), "a-2".to_string()].into();
        assert_eq!(free_name(&taken, "a"), "a-3");
        assert_eq!(free_name(&taken, "b"), "b");
        taken.insert("b".into());
        assert_eq!(free_name(&taken, "b"), "b-2");
    }

    #[test]
    fn only_the_latest_status_stays() {
        let mut l = vec![Line::User("x".into())];
        set_status(&mut l, "Building…");
        set_status(&mut l, "Saving…");
        assert_eq!(l, [Line::User("x".into()), Line::Status("Saving…".into())]);
        push_line(&mut l, Line::Error("boom".into()));
        assert_eq!(l, [Line::User("x".into()), Line::Error("boom".into())]);
    }

    #[test]
    fn scope_picks_layer_and_query() {
        assert_eq!(scope(""), (String::new(), "global"));
        assert_eq!(scope("p1"), ("?project=p1".to_string(), "project"));
    }

    #[test]
    fn save_body_drops_empty_effort() {
        let b = save_body(&agent(), "reviewer-2", "project");
        assert_eq!(b["layer"], "project");
        assert_eq!(b["agent"]["name"], "reviewer-2");
        assert!(b["agent"].get("effort").is_none());
        let mut a = agent();
        a.effort = Some("high".into());
        assert_eq!(save_body(&a, "x", "global")["agent"]["effort"], "high");
    }
}
