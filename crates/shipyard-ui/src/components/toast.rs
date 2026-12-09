//! Toasts, bottom-left: at most three, each dismissed after 8 seconds.

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, FontWeight, Global, InteractiveElement, IntoElement, ParentElement,
    SharedString, Styled, div, point, px,
};

use super::badge::{Button, IconButton};
use super::icons::IconName;
use crate::theme::Theme;

/// How long a toast stays.
pub const LIFETIME: Duration = Duration::from_secs(8);
/// Toasts shown at once; older ones are dropped.
pub const MAX_VISIBLE: usize = 3;

/// Toast colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ToastKind {
    /// Neutral.
    #[default]
    Info,
    /// Red.
    Error,
}

/// A toast button: label and handler.
pub type ToastAction = (String, Rc<dyn Fn(&mut App)>);

/// What to show.
pub struct ToastInput {
    /// Message.
    pub text: SharedString,
    /// Colour.
    pub kind: ToastKind,
    /// Optional button: label and handler.
    pub action: Option<ToastAction>,
}

struct Item {
    id: u64,
    input: ToastInput,
}

/// The toasts on screen.
#[derive(Default)]
struct Toasts {
    next: u64,
    items: Vec<Item>,
}

impl Global for Toasts {}

/// Append `item` keeping only the newest [`MAX_VISIBLE`].
fn push(items: &mut Vec<Item>, item: Item) {
    items.push(item);
    let extra = items.len().saturating_sub(MAX_VISIBLE);
    items.drain(..extra);
}

fn dismiss(cx: &mut App, id: u64) {
    cx.default_global::<Toasts>().items.retain(|i| i.id != id);
    cx.refresh_windows();
}

/// Show a toast.
pub fn toast(cx: &mut App, t: ToastInput) {
    let state = cx.default_global::<Toasts>();
    state.next += 1;
    let id = state.next;
    push(&mut state.items, Item { id, input: t });
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(LIFETIME).await;
        cx.update(|cx| dismiss(cx, id));
    })
    .detach();
}

/// Show an error toast.
pub fn toast_error(cx: &mut App, text: impl Into<SharedString>) {
    toast(
        cx,
        ToastInput {
            text: text.into(),
            kind: ToastKind::Error,
            action: None,
        },
    );
}

/// The stack of toasts; mount once above the app.
pub fn host(window: &gpui::Window, cx: &App) -> AnyElement {
    let Some(state) = cx.try_global::<Toasts>() else {
        return div().into_any_element();
    };
    let t = Theme::get(cx);
    let rows = state.items.iter().map(|item| {
        let id = item.id;
        let error = item.input.kind == ToastKind::Error;
        let action = item.input.action.clone();
        div()
            .id(("toast", id))
            .flex()
            .items_center()
            .gap(px(10.0))
            .max_w(px(520.0))
            .py(px(8.0))
            .pr(px(10.0))
            .pl(px(14.0))
            .bg(t.surface)
            .border_1()
            .border_color(if error { t.err } else { t.border2 })
            .rounded(t.radius)
            .text_size(px(13.0))
            .text_color(if error { t.err_fg } else { t.text })
            .shadow(vec![gpui::BoxShadow {
                color: t.shadow,
                offset: point(px(0.0), px(12.0)),
                blur_radius: px(32.0),
                spread_radius: px(-12.0),
                inset: false,
            }])
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_weight(FontWeight::NORMAL)
                    .child(item.input.text.clone()),
            )
            .children(action.map(|(label, run)| {
                Button::label(("toast-act", id), label)
                    .small(true)
                    .on_click(move |_, cx| {
                        dismiss(cx, id);
                        run(cx);
                    })
            }))
            .child(
                IconButton::new(("toast-x", id), IconName::X, "Dismiss")
                    .size(14.0)
                    .on_click(move |_, cx| dismiss(cx, id)),
            )
    });
    if state.items.is_empty() {
        return div().into_any_element();
    }
    super::modal::layer(
        window,
        120,
        div()
            .absolute()
            .left(px(16.0))
            .bottom(px(16.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .children(rows),
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u64) -> Item {
        Item {
            id,
            input: ToastInput {
                text: "x".into(),
                kind: ToastKind::Info,
                action: None,
            },
        }
    }

    #[test]
    fn only_the_newest_three_stay() {
        let mut v = Vec::new();
        for id in 1..=5 {
            push(&mut v, item(id));
        }
        assert_eq!(v.iter().map(|i| i.id).collect::<Vec<_>>(), [3, 4, 5]);
    }
}
