//! Add project dialog (`Dialogs.tsx`) and the small form kit the config views share: buttons, notes,
//! hints, fields, switches, checkboxes and a dropdown select. Every colour comes from [`Theme`].

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, ClickEvent, Context, ElementId, Entity, EventEmitter, FontWeight, IntoElement,
    PathPromptOptions, Render, SharedString, Stateful, Window, deferred, div, px,
};

use crate::api::{ApiError, call};
use crate::components::badge::ErrorNote;
use crate::components::icons::{IconName, icon};
use crate::components::input::TextInput;
use crate::components::modal::{Modal, Overlay};
use crate::components::toast::{ToastInput, ToastKind, toast};
use crate::route::navigate;
use crate::state::AppState;
use crate::theme::{Theme, with_alpha};

/// Look of a [`btn`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BtnKind {
    /// `.btn`.
    Plain,
    /// `.btn.light`: the primary action.
    Light,
    /// `.btn.ghost`.
    Ghost,
    /// `.btn.danger`.
    Danger,
}

/// A button frame. Add children and, for an enabled button, `on_click`.
pub(crate) fn btn(
    id: impl Into<ElementId>,
    kind: BtnKind,
    small: bool,
    enabled: bool,
    t: &Theme,
) -> Stateful<gpui::Div> {
    let (bg, fg, border, hover_bg, hover_fg, hover_border) = match kind {
        BtnKind::Plain => (t.tint, t.text, t.border2, t.tint_hover, t.text, t.border2),
        BtnKind::Light => (
            t.accent,
            t.accent_fg,
            t.accent,
            t.accent_hover,
            t.accent_fg,
            t.accent_hover,
        ),
        BtnKind::Ghost => (
            gpui::transparent_black(),
            t.text_dim,
            gpui::transparent_black(),
            t.tint,
            t.text,
            gpui::transparent_black(),
        ),
        BtnKind::Danger => (
            with_alpha(t.err, 0.08),
            t.err_fg,
            with_alpha(t.err, 0.4),
            t.err,
            gpui::white(),
            t.err,
        ),
    };
    let (py, px_) = if small {
        (px(3.0), px(9.0))
    } else {
        (t.pad_btn_y, px(12.0))
    };
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(7.0))
        .py(py)
        .px(px_)
        .rounded(t.radius)
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .text_size(if small {
            px(12.5)
        } else {
            t.font_size - px(1.0)
        })
        .font_weight(FontWeight(550.0))
        .whitespace_nowrap()
        .when(enabled, |b| {
            b.cursor_pointer().hover(move |s| {
                s.bg(hover_bg)
                    .text_color(hover_fg)
                    .border_color(hover_border)
            })
        })
        .when(!enabled, |b| b.opacity(0.45))
}

/// A text button with its click handler; disabled buttons ignore clicks.
pub(crate) fn btn_text(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: BtnKind,
    small: bool,
    enabled: bool,
    t: &Theme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<gpui::Div> {
    btn(id, kind, small, enabled, t)
        .child(label.into())
        .when(enabled, |b| b.on_click(on_click))
}

/// Muted help text (`.hint`).
pub(crate) fn hint(t: &Theme, text: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(px(12.5))
        .text_color(t.text_faint)
        .child(text.into())
}

/// Tone of a [`note`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoteTone {
    /// Red.
    Bad,
    /// Amber.
    Warn,
    /// Blue.
    Info,
}

/// A bordered message box (`.note`).
pub(crate) fn note(t: &Theme, tone: NoteTone, text: impl Into<SharedString>) -> gpui::Div {
    let (base, fg, bg_a, border_a) = match tone {
        NoteTone::Bad => (t.err, t.err_fg, 0.08, 0.3),
        NoteTone::Warn => (t.warn, t.warn_fg, 0.08, 0.3),
        NoteTone::Info => (t.info, t.info_fg, 0.08, 0.25),
    };
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .px(px(12.0))
        .py(px(10.0))
        .rounded(t.radius)
        .text_size(px(13.0))
        .border_1()
        .border_color(with_alpha(base, border_a))
        .bg(with_alpha(base, bg_a))
        .text_color(fg)
        .child(text.into())
}

/// Field caption (`.field > span`).
pub(crate) fn field_label(t: &Theme, text: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(px(12.5))
        .font_weight(FontWeight(550.0))
        .text_color(t.text_dim)
        .child(text.into())
}

/// Inline validation error (`.field-error`).
pub(crate) fn field_error(t: &Theme, text: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(px(12.0))
        .text_color(t.err_fg)
        .child(text.into())
}

/// A caption over a single control, with an optional error under it.
pub(crate) fn field(
    t: &Theme,
    label: impl Into<SharedString>,
    control: impl IntoElement,
    error: Option<String>,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(field_label(t, label))
        .child(control)
        .children(error.map(|e| field_error(t, e)))
}

/// A soft group box with a legend (`.dialog.soft .group`).
pub(crate) fn soft_group(t: &Theme, legend: Option<&str>) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .px(px(16.0))
        .py(px(14.0))
        .rounded(t.radius)
        .bg(t.tint_xs)
        .children(legend.map(|l| {
            div()
                .text_size(px(11.5))
                .font_weight(FontWeight(600.0))
                .text_color(t.text_dim)
                .child(l.to_string())
        }))
}

/// The `.switch` track and knob.
pub(crate) fn switch(id: impl Into<ElementId>, on: bool, t: &Theme) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .w(px(34.0))
        .h(px(20.0))
        .rounded(px(999.0))
        .border_1()
        .border_color(t.border2)
        .bg(if on { t.accent } else { t.switch_off })
        .cursor_pointer()
        .child(
            div()
                .absolute()
                .top(px(2.0))
                .left(px(if on { 16.0 } else { 2.0 }))
                .w(px(14.0))
                .h(px(14.0))
                .rounded(px(999.0))
                .bg(t.switch_knob),
        )
        .relative()
}

/// A square checkbox.
pub(crate) fn checkbox(
    id: impl Into<ElementId>,
    checked: bool,
    enabled: bool,
    t: &Theme,
) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(px(16.0))
        .h(px(16.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(if checked { t.accent } else { t.border2 })
        .bg(if checked { t.accent } else { t.field })
        .text_color(t.accent_fg)
        .when(enabled, |b| b.cursor_pointer())
        .when(!enabled, |b| b.opacity(0.5))
        .when(checked, |b| b.child(icon(IconName::Check, 12.0)))
}

/// Callback of a component: `Fn(&mut Window, &mut App)`.
pub(crate) type WindowCb = Rc<dyn Fn(&mut Window, &mut App)>;

/// Callback that carries a value (tabs, segments, swatches).
pub(crate) type ValueCb<T> = Rc<dyn Fn(&T, &mut Window, &mut App)>;

/// Callback that runs without a window.
pub(crate) type AppCb = Rc<dyn Fn(&mut App)>;

/// Callback that gets a name (or text) and runs without a window.
pub(crate) type NameCb = Rc<dyn Fn(String, &mut App)>;

/// Run `f` on the view when a component callback (`Rc<dyn Fn(&mut Window, &mut App)>`) fires.
pub(crate) fn run_cb<V: 'static>(
    cx: &Context<V>,
    f: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> WindowCb {
    let this = cx.weak_entity();
    Rc::new(move |window, app| {
        this.update(app, |v, cx| f(v, window, cx)).ok();
    })
}

/// Like [`run_cb`] for callbacks that carry a value (tabs, segments, swatches).
pub(crate) fn value_cb<V: 'static, T: Clone + 'static>(
    cx: &Context<V>,
    f: impl Fn(&mut V, T, &mut Window, &mut Context<V>) + 'static,
) -> ValueCb<T> {
    let this = cx.weak_entity();
    Rc::new(move |value, window, app| {
        this.update(app, |v, cx| f(v, value.clone(), window, cx))
            .ok();
    })
}

/// One option of a [`Select`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SelectOption {
    /// Stored value.
    pub value: String,
    /// Shown text.
    pub label: String,
    /// Not pickable.
    pub disabled: bool,
}

impl SelectOption {
    /// An enabled option.
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        SelectOption {
            value: value.into(),
            label: label.into(),
            disabled: false,
        }
    }
}

/// Emitted when the user picks an option.
#[derive(Clone, Debug)]
pub(crate) enum SelectEvent {
    /// The newly picked value.
    Change(String),
}

/// A dropdown (`<select>`): a field box that opens a list under it.
pub(crate) struct Select {
    id: SharedString,
    options: Vec<SelectOption>,
    value: String,
    open: bool,
    enabled: bool,
    width: Option<f32>,
}

impl EventEmitter<SelectEvent> for Select {}

impl Select {
    /// A closed select showing `value`.
    pub fn new(id: impl Into<SharedString>, options: Vec<SelectOption>, value: &str) -> Self {
        Select {
            id: id.into(),
            options,
            value: value.to_string(),
            open: false,
            enabled: true,
            width: None,
        }
    }

    /// Fixed width in px (default: fill the row).
    pub fn width(mut self, w: f32) -> Self {
        self.width = Some(w);
        self
    }

    /// Current value.
    pub fn value(&self) -> &str {
        &self.value
    }

    /// Set the value from outside (does not emit).
    pub fn set_value(&mut self, value: &str, cx: &mut Context<Self>) {
        self.value = value.to_string();
        cx.notify();
    }

    /// Replace the options (keeps the value).
    pub fn set_options(&mut self, options: Vec<SelectOption>, cx: &mut Context<Self>) {
        self.options = options;
        cx.notify();
    }

    /// Enable or disable the select.
    pub fn set_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.enabled = enabled;
        if !enabled {
            self.open = false;
        }
        cx.notify();
    }

    fn label(&self) -> String {
        label_for(&self.options, &self.value)
    }
}

/// Text shown for `value`: its option label, else the raw value.
pub(crate) fn label_for(options: &[SelectOption], value: &str) -> String {
    options
        .iter()
        .find(|o| o.value == value)
        .map_or_else(|| value.to_string(), |o| o.label.clone())
}

impl Render for Select {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let open = self.open;
        let enabled = self.enabled;
        let id = self.id.clone();
        let list = open.then(|| {
            let rows = self.options.iter().enumerate().map(|(i, o)| {
                let selected = o.value == self.value;
                let value = o.value.clone();
                let disabled = o.disabled;
                div()
                    .id(("opt", i))
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .text_size(px(13.0))
                    .text_color(if disabled { t.text_faint } else { t.text })
                    .when(selected, |d| d.bg(t.accent_soft))
                    .when(!disabled, |d| {
                        d.cursor_pointer()
                            .hover(move |s| s.bg(t.tint_hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.value = value.clone();
                                this.open = false;
                                cx.emit(SelectEvent::Change(value.clone()));
                                cx.notify();
                            }))
                    })
                    .child(o.label.clone())
            });
            deferred(
                div()
                    .id("list")
                    .absolute()
                    .top_full()
                    .left_0()
                    .mt(px(4.0))
                    .min_w_full()
                    .max_h(px(280.0))
                    .overflow_y_scroll()
                    .p(px(4.0))
                    .rounded(t.radius)
                    .border_1()
                    .border_color(t.border2)
                    .bg(t.surface)
                    .occlude()
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.open = false;
                        cx.notify();
                    }))
                    .children(rows),
            )
            .with_priority(1)
        });
        div()
            .relative()
            .when_some(self.width, |d, w| d.w(px(w)))
            .when(self.width.is_none(), |d| d.w_full())
            .child(
                div()
                    .id(id)
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .px(px(11.0))
                    .py(px(8.0))
                    .rounded(t.radius)
                    .border_1()
                    .border_color(if open { t.accent } else { t.border2 })
                    .bg(t.field)
                    .text_size(t.font_size)
                    .text_color(t.text)
                    .when(enabled, |d| {
                        d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                            this.open = !this.open;
                            cx.notify();
                        }))
                    })
                    .when(!enabled, |d| d.opacity(0.5))
                    .child(div().truncate().child(self.label()))
                    .child(icon(IconName::ChevronDown, 12.0).text_color(t.text_dim)),
            )
            .children(list)
    }
}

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

/// Fire a request from outside a view (toast actions) and run `then` with the result.
pub(crate) fn call_app(
    cx: &mut App,
    method: &'static str,
    route: String,
    body: Option<serde_json::Value>,
    then: impl FnOnce(Result<serde_json::Value, ApiError>, &mut App) + 'static,
) {
    let client = cx.global::<crate::api::Client>().clone();
    cx.spawn(async move |cx| {
        let res = cx
            .background_spawn(async move { client.send::<serde_json::Value>(method, &route, body) })
            .await;
        cx.update(|cx| then(res, cx));
    })
    .detach();
}

/// A plain toast.
pub(crate) fn say(cx: &mut App, text: impl Into<SharedString>) {
    toast(
        cx,
        ToastInput {
            text: text.into(),
            kind: ToastKind::Info,
            action: None,
        },
    );
}

/// An error toast.
pub(crate) fn say_err(cx: &mut App, text: impl Into<SharedString>) {
    toast(
        cx,
        ToastInput {
            text: text.into(),
            kind: ToastKind::Error,
            action: None,
        },
    );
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

    #[test]
    fn select_label_falls_back_to_the_raw_value() {
        let opts = vec![SelectOption::new("a", "Alpha")];
        assert_eq!(label_for(&opts, "a"), "Alpha");
        assert_eq!(label_for(&opts, "zzz"), "zzz");
    }
}
