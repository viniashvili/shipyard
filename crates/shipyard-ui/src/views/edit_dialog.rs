//! Edit (or customise, or create) an agent in one dialog (`EditDialog.tsx`): by hand with the agent form,
//! or by describing the change to the AI.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Context, Entity, IntoElement, Render, SharedString, Subscription, Window, div, px,
};

use crate::api::{ApiError, Client};
use crate::components::icons::{IconName, icon};
use crate::components::modal::{DialogSize, Modal, Overlay, layer};
use crate::components::tabs::RadioSeg;
use crate::components::ui::{BtnKind, hint};
use crate::state::AppState;
use crate::theme::Theme;
use crate::types::AgentDef;
use crate::types::{Layer, Library};
use gpui::AppContext;

use super::dialogs::{AppCb, NameCb, btn_text, call_app, run_cb, say, say_err};
use super::edit_with_ai::{EditWithAiEvent, EditWithAiView};
use super::library::{AgentForm, AgentFormEvent, AgentFormProps};

/// How the dialog edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// The form.
    Manual,
    /// Describe the change to the AI.
    Ai,
}

/// Title of the dialog.
pub(crate) fn dialog_title(current: Option<&AgentDef>, customize: bool) -> String {
    match current {
        Some(a) => format!(
            "{} {}",
            if customize { "Customize" } else { "Edit" },
            a.name
        ),
        None => "New agent".to_string(),
    }
}

/// Hint under the Manual / With AI switch.
pub(crate) fn how_hint(how: How) -> &'static str {
    match how {
        How::Manual => "Change the fields yourself.",
        How::Ai => "Describe the change. You review it before anything is saved.",
    }
}

/// What the dialog edits and how it reports back.
pub struct EditDialogProps {
    /// The agent; `None` creates a new one (manual only).
    pub current: Option<AgentDef>,
    /// A library definition: saving creates the project's own copy.
    pub customize: bool,
    /// Project the agent belongs to, if any.
    pub project_id: Option<String>,
    /// Names already used, for the duplicate check.
    pub existing_names: Vec<String>,
    /// Saved by hand under this name. The caller closes the overlay.
    pub on_saved: NameCb,
    /// The AI change was applied.
    pub on_ai_applied: NameCb,
    /// Deletes the agent (your own version in the Library). The caller closes the overlay.
    pub on_delete: Option<AppCb>,
}

/// The one way to edit (or customise) an agent.
pub struct EditDialogBody {
    how: How,
    title: String,
    current: Option<AgentDef>,
    project_id: Option<String>,
    form: Entity<AgentForm>,
    ai: Option<Entity<EditWithAiView>>,
    switch_to: Option<How>,
    confirm_delete: bool,
    on_delete: Option<AppCb>,
    on_saved: NameCb,
    on_ai_applied: NameCb,
    _subs: Vec<Subscription>,
}

impl EditDialogBody {
    /// Build the dialog.
    pub fn new(props: EditDialogProps, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let EditDialogProps {
            current,
            customize,
            project_id,
            existing_names,
            on_saved,
            on_ai_applied,
            on_delete,
        } = props;
        let title = dialog_title(current.as_ref(), customize);
        let form_props = AgentFormProps {
            agent: current.clone().filter(|_| !customize),
            prefill: current.clone().filter(|_| customize),
            generated: None,
            project_id: project_id.clone(),
            existing_names,
            customize,
            bare: true,
            with_delete: on_delete.is_some(),
        };
        let form = cx.new(|cx| AgentForm::new(form_props, window, cx));
        let sub = cx.subscribe(&form, |this, _, ev: &AgentFormEvent, cx| match ev {
            AgentFormEvent::Saved(n) => (this.on_saved)(n.clone(), cx),
            AgentFormEvent::Cancel | AgentFormEvent::Deleted => Overlay::close(cx),
            AgentFormEvent::DeleteRequested => {
                this.confirm_delete = true;
                cx.notify();
            }
        });
        EditDialogBody {
            how: How::Manual,
            title,
            current,
            project_id,
            form,
            ai: None,
            switch_to: None,
            confirm_delete: false,
            on_delete,
            on_saved,
            on_ai_applied,
            _subs: vec![sub],
        }
    }

    fn dirty(&self, cx: &App) -> bool {
        self.form.read(cx).is_dirty(cx)
    }

    /// Leave for `to` now, or ask first when the form has unsaved changes.
    fn request(&mut self, to: How, window: &mut Window, cx: &mut Context<Self>) {
        if to == self.how {
            return;
        }
        if self.dirty(cx) {
            self.switch_to = Some(to);
            cx.notify();
        } else {
            self.set_how(to, window, cx);
        }
    }

    fn set_how(&mut self, to: How, window: &mut Window, cx: &mut Context<Self>) {
        self.how = to;
        self.switch_to = None;
        if to == How::Ai && self.ai.is_none() {
            let name = self
                .current
                .as_ref()
                .map(|a| a.name.clone())
                .unwrap_or_default();
            let project = self.project_id.clone();
            let ai = cx.new(|cx| {
                let mut v = EditWithAiView::new(project, name, window, cx);
                v.embedded = true;
                v
            });
            let sub = cx.subscribe_in(&ai, window, |this, _, ev, w, cx| match ev {
                EditWithAiEvent::Applied(n) => (this.on_ai_applied)(n.clone(), cx),
                EditWithAiEvent::Closed => this.set_how(How::Manual, w, cx),
            });
            self._subs.push(sub);
            self.ai = Some(ai);
        }
        cx.notify();
    }
}

impl Render for EditDialogBody {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let form = self.form.clone();
        let close = run_cb(cx, |this: &mut Self, _, cx| {
            if this.dirty(cx) {
                this.switch_to = None;
                this.confirm_delete = false;
                this.form.update(cx, |f, cx| f.request_cancel(cx));
            } else {
                Overlay::close(cx);
            }
        });
        let mut modal = Modal::editor(self.title.clone(), close);
        if self.current.is_some() {
            let how = self.how;
            modal = modal.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(RadioSeg::new(
                        vec![
                            (How::Manual, SharedString::from("Manual")),
                            (How::Ai, SharedString::from("With AI")),
                        ],
                        how,
                        {
                            let this = cx.weak_entity();
                            Rc::new(move |v: &How, w: &mut Window, app: &mut App| {
                                let v = *v;
                                this.update(app, |d, cx| d.request(v, w, cx)).ok();
                            })
                        },
                    ))
                    .child(icon(IconName::Sparkles, 13.0).text_color(t.text_faint))
                    .child(hint(&t, how_hint(how))),
            );
        }
        modal = match (self.how, &self.ai) {
            (How::Ai, Some(ai)) => modal.child(ai.clone()),
            _ => {
                let foot = form.update(cx, |f, cx| f.foot(cx));
                modal.child(form).footer(foot)
            }
        };
        let leave = self.switch_to.map(|to| {
            Modal::new(
                "Discard changes?",
                run_cb(cx, |this: &mut Self, _, cx| {
                    this.switch_to = None;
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
                            this.switch_to = None;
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
                        cx.listener(move |this, _, w, cx| this.set_how(to, w, cx)),
                    )),
            )
            .child("Discard your unsaved changes?")
        });
        let delete = self.confirm_delete.then(|| {
            let name = self
                .current
                .as_ref()
                .map(|a| a.name.clone())
                .unwrap_or_default();
            Modal::new(
                format!("Delete {name}?"),
                run_cb(cx, |this: &mut Self, _, cx| {
                    this.confirm_delete = false;
                    cx.notify();
                }),
            )
            .size(DialogSize::Sm)
            .footer(
                div()
                    .flex()
                    .gap(px(10.0))
                    .child(btn_text(
                        "cancel-del",
                        "Cancel",
                        BtnKind::Plain,
                        false,
                        true,
                        &t,
                        cx.listener(|this, _, _, cx| {
                            this.confirm_delete = false;
                            cx.notify();
                        }),
                    ))
                    .child(btn_text(
                        "do-del",
                        "Delete",
                        BtnKind::Danger,
                        false,
                        true,
                        &t,
                        cx.listener(|this, _, _, cx| {
                            this.confirm_delete = false;
                            if let Some(f) = &this.on_delete {
                                f(cx);
                            }
                            cx.notify();
                        }),
                    )),
            )
            .child(format!("Delete {name}?"))
        });
        div()
            .size_full()
            .child(modal)
            .children(leave.map(|m| layer(window, 120, m)))
            .children(delete.map(|m| layer(window, 120, m)))
    }
}

/// Which agent the project-mode dialog opens for, once its library is loaded.
pub(crate) fn pick_agent(lib: &Library, name: &str) -> Option<AgentDef> {
    lib.agents.iter().find(|a| a.name == name).cloned()
}

/// Success toast text after saving in a project.
pub(crate) fn saved_text(customize: bool, name: &str) -> String {
    format!("{} {name}", if customize { "Customized" } else { "Saved" })
}

enum Stage {
    Loading,
    Failed(String),
    Ready(Entity<EditDialogBody>),
}

/// The edit dialog for an agent by name. With a project it loads that project's library first, so the
/// caller only needs the name; [`EditDialogView::ready`] wraps a dialog that is already described.
pub struct EditDialogView {
    stage: Stage,
}

impl EditDialogView {
    /// Open `agent` (or a new agent when `None`) in `project_id` (or the global library when `None`).
    pub fn new(
        agent: Option<String>,
        project_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let client = cx.global::<Client>().clone();
        let route = match &project_id {
            Some(p) => format!("/library?project={p}"),
            None => "/library".to_string(),
        };
        cx.spawn_in(window, async move |this, cx| {
            let res: Result<Library, ApiError> = cx
                .background_spawn(async move { client.get::<Library>(&route) })
                .await;
            this.update_in(cx, |d, window, cx| {
                d.loaded(agent, project_id, res, window, cx)
            })
            .ok();
        })
        .detach();
        EditDialogView {
            stage: Stage::Loading,
        }
    }

    /// A dialog whose props the caller already built.
    pub fn ready(props: EditDialogProps, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let body = cx.new(|cx| EditDialogBody::new(props, window, cx));
        EditDialogView {
            stage: Stage::Ready(body),
        }
    }

    fn loaded(
        &mut self,
        agent: Option<String>,
        project_id: Option<String>,
        res: Result<Library, ApiError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lib = match res {
            Ok(l) => l,
            Err(e) => {
                self.stage = Stage::Failed(e.message);
                cx.notify();
                return;
            }
        };
        let current = match &agent {
            Some(n) => match pick_agent(&lib, n) {
                Some(a) => Some(a),
                None => {
                    self.stage = Stage::Failed(format!("{n} no longer exists."));
                    cx.notify();
                    return;
                }
            },
            None => None,
        };
        let customize = current
            .as_ref()
            .is_some_and(|a| project_id.is_some() && a.source != Layer::Project);
        let reload = |cx: &mut App| {
            AppState::global(cx).update(cx, |s, cx| s.reload_projects(cx));
        };
        let props = EditDialogProps {
            customize,
            project_id: project_id.clone(),
            existing_names: lib.agents.iter().map(|a| a.name.clone()).collect(),
            on_saved: Rc::new(move |n, cx| {
                Overlay::close(cx);
                reload(cx);
                say(cx, saved_text(customize, &n));
            }),
            on_ai_applied: Rc::new(move |n, cx| {
                Overlay::close(cx);
                reload(cx);
                say(cx, format!("Updated with AI: {n}"));
            }),
            on_delete: current.clone().zip(project_id.clone()).map(|(a, pid)| {
                let del: AppCb = Rc::new(move |cx: &mut App| {
                    let name = a.name.clone();
                    let (method, route, body) = if a.source == Layer::Project {
                        (
                            "DELETE",
                            format!("/library/agents/{name}?layer=project&project={pid}"),
                            None,
                        )
                    } else {
                        (
                            "POST",
                            format!("/projects/{pid}/library/agents/remove"),
                            Some(serde_json::json!({ "names": [name.clone()] })),
                        )
                    };
                    let project_own = a.source == Layer::Project;
                    call_app(cx, method, route, body, move |res, cx| match res {
                        Err(e) => say_err(cx, e.message),
                        Ok(_) => {
                            Overlay::close(cx);
                            reload(cx);
                            say(
                                cx,
                                if project_own {
                                    format!("Deleted {name} from this project")
                                } else {
                                    format!("Removed “{name}” from this project")
                                },
                            );
                        }
                    });
                });
                del
            }),
            current,
        };
        let body = cx.new(|cx| EditDialogBody::new(props, window, cx));
        self.stage = Stage::Ready(body);
        cx.notify();
    }
}

impl Render for EditDialogView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        match &self.stage {
            Stage::Ready(b) => b.clone().into_any_element(),
            Stage::Loading => Modal::new("Loading…", run_cb(cx, |_, _, cx| Overlay::close(cx)))
                .child(hint(&t, "Loading…"))
                .into_any_element(),
            Stage::Failed(e) => Modal::new("Edit agent", run_cb(cx, |_, _, cx| Overlay::close(cx)))
                .child(super::dialogs::note(
                    &t,
                    crate::components::ui::NoteTone::Bad,
                    e.clone(),
                ))
                .into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(name: &str) -> AgentDef {
        AgentDef {
            name: name.into(),
            description: String::new(),
            model: None,
            effort: None,
            tools: vec![],
            skills: vec![],
            group: None,
            prompt: String::new(),
            source: Layer::Global,
            path: String::new(),
            overrides: vec![],
            disabled: None,
        }
    }

    #[test]
    fn titles() {
        let a = agent("pm");
        assert_eq!(dialog_title(Some(&a), false), "Edit pm");
        assert_eq!(dialog_title(Some(&a), true), "Customize pm");
        assert_eq!(dialog_title(None, false), "New agent");
    }

    #[test]
    fn hints_differ_per_mode() {
        assert_ne!(how_hint(How::Manual), how_hint(How::Ai));
        assert!(how_hint(How::Ai).contains("review"));
    }
}
