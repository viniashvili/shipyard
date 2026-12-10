//! The Add project dialog.

use gpui::prelude::*;
use gpui::{
    App, Context, Entity, IntoElement, PathPromptOptions, Render, SharedString, Window, div, px,
};

use crate::api::{ApiError, call};
use crate::components::badge::ErrorNote;
use crate::components::input::TextInput;
use crate::components::modal::{Modal, Overlay};
use crate::components::ui::{BtnKind, NoteTone, hint};
use crate::route::navigate;
use crate::state::AppState;
use crate::theme::Theme;

use super::form::{btn_text, field, note, run_cb};

/// Add-project state that is independent of the window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct AddForm {
    /// Typed folder path.
    pub path: String,
    /// The folder is not a git repo with a commit yet.
    pub needs_git: bool,
    /// A request is in flight.
    pub busy: bool,
    /// Last error to show.
    pub error: Option<String>,
}

impl AddForm {
    /// Editing the path clears the "needs git" prompt.
    pub fn set_path(&mut self, path: &str) {
        if self.path != path {
            self.path = path.to_string();
            self.needs_git = false;
        }
    }

    /// Whether the main button is enabled.
    pub fn can_submit(&self) -> bool {
        !self.busy && (self.needs_git || !self.path.trim().is_empty())
    }

    /// Fold a failed submit: `NEEDS_GIT` asks to initialise, anything else shows the message.
    pub fn failed(&mut self, e: &ApiError) {
        self.busy = false;
        if e.code.as_deref() == Some("NEEDS_GIT") {
            self.needs_git = true;
        } else {
            self.error = Some(e.message.clone());
        }
    }
}

/// Reply of `POST /projects`.
#[derive(serde::Deserialize)]
struct Created {
    project: CreatedProject,
}

#[derive(serde::Deserialize)]
struct CreatedProject {
    id: String,
}

/// "Add project": a folder path (typed or browsed), with an "initialise git" step when needed.
pub struct AddProjectDialog {
    path: Entity<TextInput>,
    form: AddForm,
}

impl AddProjectDialog {
    /// Build the dialog.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let this = cx.weak_entity();
        let path = cx.new(|cx| {
            TextInput::new(window, cx)
                .placeholder("~/code/my-app")
                .on_submit(move |_, _, cx| {
                    this.update(cx, |d, cx| d.submit(false, cx)).ok();
                })
        });
        AddProjectDialog {
            path,
            form: AddForm::default(),
        }
    }

    /// Open it as the modal.
    pub fn open(window: &mut Window, cx: &mut App) {
        let view = cx.new(|cx| AddProjectDialog::new(window, cx));
        Overlay::open_modal(cx, view.into());
    }

    fn sync_path(&mut self, cx: &Context<Self>) {
        let p = self.path.read(cx).value().to_string();
        self.form.set_path(&p);
    }

    fn submit(&mut self, init_git: bool, cx: &mut Context<Self>) {
        self.sync_path(cx);
        let init_git = init_git || self.form.needs_git;
        if !self.form.can_submit() {
            return;
        }
        self.form.busy = true;
        self.form.error = None;
        let body = serde_json::json!({ "path": self.form.path, "initGit": init_git });
        call::<Created, _, _>(
            cx,
            "POST",
            "/projects".into(),
            Some(body),
            |this, res, cx| match res {
                Ok(c) => {
                    AppState::global(cx).update(cx, |s, cx| s.reload_projects(cx));
                    Overlay::close(cx);
                    navigate(&format!("/projects/{}", c.project.id), cx);
                }
                Err(e) => {
                    this.form.failed(&e);
                    cx.notify();
                }
            },
        );
        cx.notify();
    }

    fn browse(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(p) = paths.first()
            {
                let p = p.display().to_string();
                this.update(cx, |d, cx| {
                    let input = d.path.clone();
                    input.update(cx, |i, cx| i.set_value(p, cx));
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }
}

impl Render for AddProjectDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_path(cx);
        let t = Theme::get(cx).clone();
        let can = self.form.can_submit();
        let needs_git = self.form.needs_git;
        let main = if needs_git {
            btn_text(
                "add-git",
                "Initialise git & add",
                BtnKind::Light,
                false,
                can,
                &t,
                cx.listener(|this, _, _, cx| this.submit(true, cx)),
            )
        } else {
            btn_text(
                "add",
                "Add",
                BtnKind::Light,
                false,
                can,
                &t,
                cx.listener(|this, _, _, cx| this.submit(false, cx)),
            )
        };
        let footer = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .w_full()
            .child(div().flex_1().child(hint(
                &t,
                "Tip: `shipyard init` inside a folder does the same.",
            )))
            .child(main);
        let row = div()
            .flex()
            .flex_row()
            .gap(px(10.0))
            .child(div().flex_1().child(self.path.clone()))
            .child(btn_text(
                "browse",
                "Browse…",
                BtnKind::Plain,
                false,
                true,
                &t,
                cx.listener(|this, _, _, cx| this.browse(cx)),
            ));
        Modal::new(
            "Add project",
            run_cb(cx, |_, _, cx| Overlay::close(cx)),
        )
        .footer(footer)
        .child(field(&t, "Folder path", row, None))
        .children(needs_git.then(|| {
            note(
                &t,
                NoteTone::Warn,
                "This folder isn't a git repository with a commit yet. Agents work on git branches, so it needs one.",
            )
        }))
        .child(ErrorNote::new(self.form.error.clone().map(SharedString::from)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err(code: Option<&str>) -> ApiError {
        ApiError {
            message: "boom".into(),
            code: code.map(str::to_string),
        }
    }

    #[test]
    fn add_needs_a_path_until_git_is_asked_for() {
        let mut f = AddForm::default();
        assert!(!f.can_submit());
        f.set_path("  ");
        assert!(!f.can_submit());
        f.set_path("/tmp/app");
        assert!(f.can_submit());
        f.failed(&err(Some("NEEDS_GIT")));
        assert!(f.needs_git && f.error.is_none());
        f.set_path("/tmp/app");
        assert!(f.needs_git, "same path keeps the git prompt");
        f.set_path("/tmp/other");
        assert!(!f.needs_git, "editing the path clears it");
    }

    #[test]
    fn add_shows_other_errors_and_unblocks() {
        let mut f = AddForm {
            path: "/x".into(),
            busy: true,
            ..AddForm::default()
        };
        f.failed(&err(None));
        assert!(!f.busy);
        assert_eq!(f.error.as_deref(), Some("boom"));
        f.busy = true;
        assert!(!f.can_submit());
    }
}
