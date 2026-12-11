//! Badge, error note, buttons and the confirming action button.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, px, white,
};

use gpui::prelude::FluentBuilder;

use super::confirm::confirm_dialog;
use super::icons::{IconName, icon};
use crate::state::AppState;
use crate::theme::{Theme, with_alpha};

/// Badge colour family (`.tone-*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Green.
    Ok,
    /// Running blue.
    Run,
    /// Amber.
    Warn,
    /// Red.
    Bad,
    /// Violet.
    Accent,
    /// Grey.
    Muted,
}

impl Tone {
    /// Tone of a status word (`STATUS_TONE` in `components.tsx`); unknown words are muted.
    pub fn of_status(status: &str) -> Tone {
        match status {
            "completed" | "done" | "pass" => Tone::Ok,
            "running" | "merging" | "queued" => Tone::Run,
            "awaiting_approval" | "interrupted" | "blocked" => Tone::Warn,
            "failed" | "fail" => Tone::Bad,
            "project" => Tone::Accent,
            _ => Tone::Muted,
        }
    }
}

/// Callback that runs an action.
pub type OnRun = Rc<dyn Fn(&mut Window, &mut App)>;

/// A small uppercase label.
#[derive(IntoElement)]
pub struct Badge {
    /// Text.
    pub label: SharedString,
    /// Colour.
    pub tone: Tone,
}

impl Badge {
    /// A badge.
    pub fn new(label: impl Into<SharedString>, tone: Tone) -> Self {
        Badge {
            label: label.into(),
            tone,
        }
    }

    /// A badge for a status word such as `awaiting_approval` ("AWAITING APPROVAL").
    pub fn status(value: &str) -> Self {
        Badge::new(value.replace('_', " "), Tone::of_status(value))
    }
}

impl RenderOnce for Badge {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::get(cx);
        let (fg, border, bg) = match self.tone {
            Tone::Ok => (
                t.st_ok,
                with_alpha(t.st_ok, 0.45),
                with_alpha(t.st_ok, 0.12),
            ),
            Tone::Run => (
                t.st_run,
                with_alpha(t.st_run, 0.45),
                with_alpha(t.st_run, 0.12),
            ),
            Tone::Warn => (
                t.st_warn,
                with_alpha(t.st_warn, 0.45),
                with_alpha(t.st_warn, 0.12),
            ),
            Tone::Bad => (
                t.st_bad,
                with_alpha(t.st_bad, 0.45),
                with_alpha(t.st_bad, 0.12),
            ),
            Tone::Accent => (
                t.st_done,
                with_alpha(t.st_done, 0.45),
                with_alpha(t.st_done, 0.12),
            ),
            Tone::Muted => (t.text_faint, t.border2, gpui::transparent_black()),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(5.0))
            .px(px(7.0))
            .py(px(1.0))
            .text_size(px(11.0))
            .font_weight(FontWeight(550.0))
            .whitespace_nowrap()
            .rounded(t.radius - px(1.0))
            .border_1()
            .border_color(border)
            .bg(bg)
            .text_color(fg)
            .child(self.label.to_uppercase())
    }
}

/// Red note under a form or page; renders nothing for `None`.
#[derive(IntoElement)]
pub struct ErrorNote {
    /// Message.
    pub error: Option<SharedString>,
}

impl ErrorNote {
    /// A note for `error`.
    pub fn new(error: Option<impl Into<SharedString>>) -> Self {
        ErrorNote {
            error: error.map(Into::into),
        }
    }
}

impl RenderOnce for ErrorNote {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::get(cx);
        let Some(error) = self.error else {
            return div();
        };
        div()
            .rounded(t.radius)
            .px(px(12.0))
            .py(px(10.0))
            .text_size(px(13.0))
            .border_1()
            .border_color(with_alpha(t.err, 0.30))
            .bg(with_alpha(t.err, 0.08))
            .text_color(t.err_fg)
            .child(error)
    }
}

/// Button style.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ActionKind {
    /// Filled accent.
    Primary,
    /// Plain.
    #[default]
    Secondary,
    /// Red.
    Danger,
    /// Transparent.
    Ghost,
}

/// A plain `.btn`: label, optional leading icon, kind and size.
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    children: Vec<AnyElement>,
    icon: Option<IconName>,
    kind: ActionKind,
    small: bool,
    disabled: bool,
    on_click: Option<OnRun>,
}

impl Button {
    /// A button; `id` must be unique among its siblings.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Button {
            id: id.into(),
            children: Vec::new(),
            icon: None,
            kind: ActionKind::Secondary,
            small: false,
            disabled: false,
            on_click: None,
        }
    }

    /// A button with a text label.
    pub fn label(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Button::new(id).child(label.into())
    }

    /// Leading icon (15px).
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Style.
    pub fn kind(mut self, kind: ActionKind) -> Self {
        self.kind = kind;
        self
    }

    /// Filled accent style.
    pub fn primary(self) -> Self {
        self.kind(ActionKind::Primary)
    }

    /// Compact size.
    pub fn small(mut self, small: bool) -> Self {
        self.small = small;
        self
    }

    /// Greyed out and inert.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Click handler.
    pub fn on_click(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl ParentElement for Button {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Button {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let (bg, fg, border, hover_bg, hover_fg, hover_border) = match self.kind {
            ActionKind::Primary => (
                t.accent,
                t.accent_fg,
                t.accent,
                t.accent_hover,
                t.accent_fg,
                t.accent_hover,
            ),
            ActionKind::Secondary => (t.tint, t.text, t.border2, t.tint_hover, t.text, t.border2),
            ActionKind::Danger => (
                with_alpha(t.err, 0.08),
                t.err_fg,
                with_alpha(t.err, 0.40),
                t.err,
                white(),
                t.err,
            ),
            ActionKind::Ghost => (
                gpui::transparent_black(),
                t.text_dim,
                gpui::transparent_black(),
                t.tint,
                t.text,
                gpui::transparent_black(),
            ),
        };
        let (py, px_, size) = if self.small {
            (px(3.0), px(9.0), px(12.5))
        } else {
            (t.pad_btn_y, px(12.0), t.font_size - px(1.0))
        };
        let disabled = self.disabled;
        let on_click = self.on_click;
        let mut el = div()
            .id(self.id)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(7.0))
            .whitespace_nowrap()
            .py(py)
            .px(px_)
            .text_size(size)
            .font_weight(FontWeight(550.0))
            .rounded(t.radius)
            .border_1()
            .border_color(border)
            .bg(bg)
            .text_color(fg);
        if disabled {
            el = el.opacity(0.45).cursor_not_allowed();
        } else {
            el = el
                .cursor_pointer()
                .hover(move |s| {
                    s.bg(hover_bg)
                        .text_color(hover_fg)
                        .border_color(hover_border)
                })
                .focus_visible(|s| s.border_color(t.accent))
                .when_some(on_click, |el, f| {
                    el.on_click(move |_, window, cx| f(window, cx))
                });
        }
        el.when_some(self.icon, |el, name| el.child(icon(name, 15.0)))
            .children(self.children)
    }
}

/// A 28px square icon button (`.icon-btn`).
#[derive(IntoElement)]
pub struct IconButton {
    id: ElementId,
    name: IconName,
    size: f32,
    label: SharedString,
    on_click: Option<OnRun>,
}

impl IconButton {
    /// An icon button; `label` is the accessible name.
    pub fn new(id: impl Into<ElementId>, name: IconName, label: impl Into<SharedString>) -> Self {
        IconButton {
            id: id.into(),
            name,
            size: 15.0,
            label: label.into(),
            on_click: None,
        }
    }

    /// Icon size in px.
    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    /// Click handler.
    pub fn on_click(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for IconButton {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::get(cx);
        let (hover_bg, hover_fg, accent) = (t.tint_hover, t.text, t.accent);
        let _ = self.label;
        div()
            .id(self.id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(28.0))
            .rounded(t.radius)
            .text_color(t.text_dim)
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
            .focus_visible(move |s| s.border_2().border_color(accent))
            .when_some(self.on_click, |el, f| {
                el.on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    f(window, cx)
                })
            })
            .child(icon(self.name, self.size))
    }
}

/// A button that runs a task and optionally asks for confirmation first (an in-app dialog, never `window.confirm`).
#[derive(IntoElement)]
pub struct Action {
    /// Label.
    pub children: Vec<AnyElement>,
    /// Style.
    pub kind: ActionKind,
    /// Confirmation question; none = run at once.
    pub confirm: Option<SharedString>,
    /// A delete or cancel that "Confirm before destructive actions" can switch off.
    pub destructive: bool,
    /// Greyed out.
    pub disabled: bool,
    /// Compact size.
    pub small: bool,
    /// Label of the confirm button in the question dialog (default "Confirm").
    pub confirm_label: Option<SharedString>,
    /// Runs on click (after confirmation).
    pub on_run: OnRun,
    id: ElementId,
}

impl Action {
    /// A button that runs `on_run`. Give buttons in a loop distinct ids with [`Action::id`].
    #[track_caller]
    pub fn new(on_run: OnRun) -> Self {
        Action {
            children: Vec::new(),
            kind: ActionKind::default(),
            confirm: None,
            destructive: false,
            disabled: false,
            small: false,
            confirm_label: None,
            on_run,
            id: ElementId::CodeLocation(*std::panic::Location::caller()),
        }
    }

    /// Element id (distinct per button when built in a loop).
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = id.into();
        self
    }

    /// Style.
    pub fn kind(mut self, kind: ActionKind) -> Self {
        self.kind = kind;
        self
    }

    /// Ask `question` before running.
    pub fn confirm(mut self, question: impl Into<SharedString>) -> Self {
        self.confirm = Some(question.into());
        self
    }

    /// Label of the confirm button in the question dialog.
    pub fn confirm_label(mut self, label: impl Into<SharedString>) -> Self {
        self.confirm_label = Some(label.into());
        self
    }

    /// Mark as a delete/cancel the confirm setting can switch off.
    pub fn destructive(mut self, destructive: bool) -> Self {
        self.destructive = destructive;
        self
    }

    /// Greyed out.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Compact size.
    pub fn small(mut self, small: bool) -> Self {
        self.small = small;
        self
    }
}

impl ParentElement for Action {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

/// Whether the click must be confirmed: a question is set and the user did not switch destructive confirms off.
pub fn needs_confirm(
    confirm: &Option<SharedString>,
    destructive: bool,
    setting: Option<bool>,
) -> bool {
    confirm.is_some() && (!destructive || setting != Some(false))
}

impl RenderOnce for Action {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let setting = AppState::global(cx)
            .read(cx)
            .settings
            .as_ref()
            .map(|s| s.confirm_destructive);
        let ask = needs_confirm(&self.confirm, self.destructive, setting);
        let question = self.confirm.clone().unwrap_or_default();
        let on_run = self.on_run.clone();
        let danger = self.kind == ActionKind::Danger || self.destructive;
        let label = self.confirm_label.clone();
        Button::new(self.id)
            .kind(self.kind)
            .small(self.small)
            .disabled(self.disabled)
            .on_click(move |window, cx| {
                if ask {
                    let run = on_run.clone();
                    confirm_dialog(
                        cx,
                        question.clone(),
                        label.clone(),
                        danger,
                        move |window, cx| run(window, cx),
                    );
                } else {
                    on_run(window, cx);
                }
            })
            .children(self.children)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_words_map_to_tones() {
        assert_eq!(Tone::of_status("completed"), Tone::Ok);
        assert_eq!(Tone::of_status("awaiting_approval"), Tone::Warn);
        assert_eq!(Tone::of_status("failed"), Tone::Bad);
        assert_eq!(Tone::of_status("cancelled"), Tone::Muted);
        assert_eq!(Tone::of_status("whatever"), Tone::Muted);
    }

    #[test]
    fn destructive_confirms_follow_the_setting() {
        let q = Some(SharedString::from("Sure?"));
        assert!(needs_confirm(&q, true, Some(true)));
        assert!(needs_confirm(&q, true, None));
        assert!(!needs_confirm(&q, true, Some(false)));
        assert!(needs_confirm(&q, false, Some(false)));
        assert!(!needs_confirm(&None, true, Some(true)));
    }
}
