//! Form kit shared by the config views: buttons, notes, fields, switches, checkboxes and callbacks.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, ElementId, FocusHandle, FontWeight, Hsla, IntoElement,
    SharedString, Stateful, Window, div, point, px, relative,
};

use crate::components::icons::{IconName, icon};
use crate::components::ui::{
    BtnKind, BtnPalette, NoteTone, btn_palette, field_label, note_palette,
};
use crate::theme::{Theme, with_alpha};

/// A button frame. Add children and, for an enabled button, `on_click`.
pub(crate) fn btn(
    id: impl Into<ElementId>,
    kind: BtnKind,
    small: bool,
    enabled: bool,
    t: &Theme,
) -> Stateful<gpui::Div> {
    let BtnPalette {
        bg,
        fg,
        border,
        hover_bg,
        hover_fg,
        hover_border,
    } = btn_palette(t, kind);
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

/// A bordered message box (`.note`).
pub(crate) fn note(t: &Theme, tone: NoteTone, text: impl Into<SharedString>) -> gpui::Div {
    let (base, fg, bg_a, border_a) = note_palette(t, tone);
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

/// One line of the agent form's settings list: label left, value and a chevron right. Focusable;
/// click, Enter and Space all run `on_activate`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn settings_row(
    id: impl Into<ElementId>,
    focus: &FocusHandle,
    label: impl Into<SharedString>,
    value: impl Into<SharedString>,
    value_color: Hsla,
    lead: Option<AnyElement>,
    chevron: IconName,
    on_activate: WindowCb,
    t: &Theme,
) -> Stateful<gpui::Div> {
    let (hover, accent) = (t.tint_hover, t.accent);
    let ring = gpui::BoxShadow {
        color: t.accent_soft,
        offset: point(px(0.0), px(0.0)),
        blur_radius: px(0.0),
        spread_radius: px(3.0),
        inset: false,
    };
    let on_key = on_activate.clone();
    div()
        .id(id)
        .track_focus(focus)
        .tab_stop(true)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.0))
        .w_full()
        .h(px(36.0))
        .border_t_1()
        .border_color(t.border)
        .text_size(px(13.0))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .focus_visible(move |s| s.border_color(accent).shadow(vec![ring]))
        .on_click(move |_, window, cx| on_activate(window, cx))
        .on_key_down(move |ev, window, cx| {
            if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                on_key(window, cx);
            }
        })
        .child(div().flex_none().text_color(t.text_dim).child(label.into()))
        .child(div().flex_1())
        .children(lead)
        .child(
            div()
                .min_w_0()
                .max_w(relative(0.6))
                .truncate()
                .text_color(value_color)
                .child(value.into()),
        )
        .child(icon(chevron, 12.0).text_color(t.text_faint))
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
