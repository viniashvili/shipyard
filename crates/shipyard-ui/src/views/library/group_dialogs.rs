//! Create/rename and delete dialogs for groups.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, Context, Entity, IntoElement, Render, Window, div, px};
use serde_json::{Value, json};

use crate::api::{ApiError, call};
use crate::components::input::TextInput;
use crate::components::modal::{DialogSize, Modal, Overlay};
use crate::components::ui::{BtnKind, NoteTone};
use crate::theme::Theme;
use crate::types::LibraryGroup;

use super::logic::{GROUP_NAME_MAX, group_name_clash};
use crate::views::dialogs::{btn_text, field, note, run_cb};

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

pub(super) struct DeleteGroupDialog {
    group: LibraryGroup,
    count: usize,
    busy: bool,
    error: Option<String>,
    on_done: Rc<dyn Fn(&mut App)>,
}

impl DeleteGroupDialog {
    /// Confirm deleting `group`, which holds `count` agents; `on_done` runs after a successful delete.
    pub(super) fn new(group: LibraryGroup, count: usize, on_done: Rc<dyn Fn(&mut App)>) -> Self {
        Self {
            group,
            count,
            busy: false,
            error: None,
            on_done,
        }
    }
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
