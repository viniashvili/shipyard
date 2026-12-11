//! Small builders and the confirm dialog shared by the chat views.
use crate::components::confirm::{ConfirmDialog, ConfirmTone};
use crate::components::icons::{IconName, icon};
use crate::components::modal::{OnClose, Overlay};
use crate::components::ui::{BtnKind, BtnPalette, NoteTone, btn_palette, hint, note_palette};
use crate::theme::{Theme, with_alpha};
use gpui::prelude::*;
use gpui::{
    Animation, AnimationExt, AnyElement, App, Context, Div, ElementId, FontWeight, SharedString,
    Stateful, Transformation, Window, div, percentage, px,
};
use std::rc::Rc;
use std::time::Duration;

/// A `.btn`: attach children and `on_click` (only when not disabled).
pub(crate) fn btn(
    id: impl Into<ElementId>,
    t: &Theme,
    kind: BtnKind,
    small: bool,
    disabled: bool,
) -> Stateful<Div> {
    let BtnPalette {
        bg,
        fg,
        border,
        hover_bg,
        hover_fg,
        hover_border,
    } = btn_palette(t, kind);
    let size = if small {
        px(12.5)
    } else {
        t.font_size - px(1.0)
    };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(7.0))
        .px(px(if small { 9.0 } else { 12.0 }))
        .py(if small { px(3.0) } else { t.pad_btn_y })
        .rounded(t.radius)
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .text_size(size)
        .font_weight(FontWeight(550.0))
        .when(disabled, |d| d.opacity(0.45).cursor_not_allowed())
        .when(!disabled, |d| {
            d.cursor_pointer().hover(move |s| {
                s.bg(hover_bg)
                    .text_color(hover_fg)
                    .border_color(hover_border)
            })
        })
}

/// A 28px square `.icon-btn`.
pub(crate) fn icon_btn(
    id: impl Into<ElementId>,
    t: &Theme,
    name: IconName,
    size: f32,
) -> Stateful<Div> {
    let (dim, hover_bg, text) = (t.text_dim, t.tint_hover, t.text);
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(28.0))
        .rounded(t.radius)
        .text_color(dim)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg).text_color(text))
        .child(icon(name, size))
}

/// A `.chip`.
pub(crate) fn chip(
    id: impl Into<ElementId>,
    t: &Theme,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    let (hover_bg, text) = (t.tint_hover, t.text);
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.0))
        .px(px(9.0))
        .py(px(3.0))
        .text_size(px(12.0))
        .text_color(t.text_dim)
        .bg(t.tint_sm)
        .border_1()
        .border_color(t.border2)
        .rounded(t.radius)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg).text_color(text))
        .child(label.into())
}

/// Red text under a control (`.action-error`).
pub(crate) fn action_error(t: &Theme, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.5))
        .text_color(t.err_fg)
        .child(text.into())
}

/// A `.note` box.
pub(crate) fn note(t: &Theme, tone: NoteTone) -> Div {
    let (c, fg, bg_a, border_a) = note_palette(t, tone);
    div()
        .px(px(12.0))
        .py(px(10.0))
        .rounded(t.radius)
        .text_size(px(13.0))
        .border_1()
        .border_color(with_alpha(c, border_a))
        .bg(with_alpha(c, bg_a))
        .text_color(fg)
}

/// A `.card` (card background, line border).
pub(crate) fn card(t: &Theme) -> Div {
    div()
        .bg(t.surface)
        .border_1()
        .border_color(t.border)
        .rounded(t.radius)
        .p(t.pad_card)
}

/// Frame of a text field (`input`/`textarea` look) around an input entity.
pub(crate) fn field_box(t: &Theme) -> Div {
    div()
        .w_full()
        .px(px(11.0))
        .py(px(8.0))
        .bg(t.field)
        .border_1()
        .border_color(t.border2)
        .rounded(t.radius)
        .text_size(t.font_size)
        .text_color(t.text)
}

/// A spinning loader (`StatusIcon` running).
pub(crate) fn spinner(id: impl Into<ElementId>, t: &Theme, size: f32) -> AnyElement {
    let ic = icon(IconName::Loader, size).text_color(t.st_run);
    if t.reduced_motion {
        return ic.into_any_element();
    }
    ic.with_animation(
        id,
        Animation::new(Duration::from_secs(1)).repeat(),
        |s, delta| s.with_transformation(Transformation::rotate(percentage(delta))),
    )
    .into_any_element()
}

/// The 34x20 switch.
pub(crate) fn switch(
    id: impl Into<ElementId>,
    t: &Theme,
    on: bool,
    disabled: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .w(px(34.0))
        .h(px(20.0))
        .px(px(2.0))
        .rounded_full()
        .border_1()
        .border_color(t.border2)
        .bg(if on { t.accent } else { t.switch_off })
        .when(on, |d| d.justify_end())
        .when(disabled, |d| d.opacity(0.5).cursor_not_allowed())
        .when(!disabled, |d| d.cursor_pointer())
        .child(div().size(px(14.0)).rounded_full().bg(t.switch_knob))
}

/// Callback of a dialog button.
pub(crate) type DialogRun = Rc<dyn Fn(&mut Window, &mut App)>;

/// A footer button of [`ConfirmView`].
pub(crate) struct DialogButton {
    /// Label.
    pub label: SharedString,
    /// Look.
    pub kind: BtnKind,
    /// Runs on click; the dialog closes itself first.
    pub run: DialogRun,
}

/// A block of dialog body text.
pub(crate) enum DialogLine {
    /// A paragraph.
    Text(SharedString),
    /// Preformatted, wrapped.
    Pre(SharedString),
    /// Small grey text.
    Hint(SharedString),
}

/// A small dialog: question, details and buttons. Replaces `window.confirm`, which does nothing in a webview.
pub(crate) struct ConfirmView {
    title: SharedString,
    lines: Vec<DialogLine>,
    buttons: Vec<DialogButton>,
}

impl ConfirmView {
    /// Open a dialog with Cancel and the given buttons.
    pub(crate) fn open(
        cx: &mut App,
        title: impl Into<SharedString>,
        lines: Vec<DialogLine>,
        buttons: Vec<DialogButton>,
    ) {
        let view = cx.new(|_| ConfirmView {
            title: title.into(),
            lines,
            buttons,
        });
        Overlay::open_modal(cx, view.into());
    }
}

impl Render for ConfirmView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let close = |run: Option<DialogRun>| -> OnClose {
            Rc::new(move |window, cx| {
                Overlay::close(cx);
                if let Some(run) = &run {
                    run(window, cx);
                }
            })
        };
        // The last button is the confirm button; the others sit between Cancel and it.
        let (last, rest) = match self.buttons.split_last() {
            Some((last, rest)) => (Some(last), rest),
            None => (None, &[][..]),
        };
        let (label, tone) = match last {
            Some(b) if b.kind == BtnKind::Danger => (b.label.clone(), ConfirmTone::Danger),
            Some(b) => (b.label.clone(), ConfirmTone::Safe),
            None => ("OK".into(), ConfirmTone::Safe),
        };
        let mut dialog = ConfirmDialog::new(
            self.title.clone(),
            close(None),
            close(last.map(|b| b.run.clone())),
        )
        .confirm_label(label)
        .tone(tone);
        for (i, b) in rest.iter().enumerate() {
            let run = close(Some(b.run.clone()));
            dialog = dialog.extra_button(
                btn(("dialog-btn", i), &t, b.kind, false, false)
                    .child(b.label.clone())
                    .on_click(move |_, window, cx| run(window, cx)),
            );
        }
        for l in &self.lines {
            dialog = dialog.body(match l {
                DialogLine::Text(s) => div().text_color(t.text).child(s.clone()),
                DialogLine::Pre(s) => div()
                    .p(px(12.0))
                    .bg(t.sunken2)
                    .border_1()
                    .border_color(t.border)
                    .rounded(t.radius)
                    .font_family(t.font_mono.clone())
                    .text_size(px(11.5))
                    .text_color(t.text_dim)
                    .child(s.clone()),
                DialogLine::Hint(s) => hint(&t, s.clone()),
            });
        }
        dialog
    }
}

// ---------------------------------------------------------------- proposals
