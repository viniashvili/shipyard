//! Right-click menu (Up/Down wrap, Esc closes, Tab swallowed), hosted by [`super::modal::Overlay`].

use std::rc::Rc;

use gpui::{
    App, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement,
    Pixels, Point, RenderOnce, Styled, Window, anchored, deferred, div, point, px,
};

pub use super::menu::MenuItem;
use super::menu::{OnPick, edge, entries, popup, step};
use super::modal::Overlay;

/// A context menu opened at a point.
#[derive(IntoElement)]
pub struct ContextMenu {
    /// Entries.
    pub items: Vec<MenuItem>,
    /// Window position of the click.
    pub position: Point<Pixels>,
}

impl ContextMenu {
    /// A menu with `items` at `position`.
    pub fn new(items: Vec<MenuItem>, position: Point<Pixels>) -> Self {
        ContextMenu { items, position }
    }

    /// Open a menu with `items` at `position` above the app.
    pub fn open(cx: &mut App, items: Vec<MenuItem>, position: Point<Pixels>) {
        Overlay::open_context(cx, items, position);
    }
}

struct Selection {
    selected: Option<usize>,
    focus: FocusHandle,
    focused: bool,
}

impl RenderOnce for ContextMenu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state("context-menu", cx, |_, cx| Selection {
            selected: None,
            focus: cx.focus_handle(),
            focused: false,
        });
        let (selected, focus) = {
            let s = state.read(cx);
            (s.selected, s.focus.clone())
        };
        if !state.read(cx).focused {
            state.update(cx, |s, _| s.focused = true);
            window.focus(&focus, cx);
        }
        let items = Rc::new(self.items);
        let pick: OnPick = Rc::new(|f, window, cx| {
            Overlay::close_context(cx);
            f(window, cx);
        });
        let rows = entries(&items, selected, cx, pick);
        let key_items = items.clone();
        let key_state = state.clone();
        div()
            .id("context-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| Overlay::close_context(cx))
            .on_mouse_down(MouseButton::Right, |_, _, cx| Overlay::close_context(cx))
            .child(deferred(
                anchored()
                    .position(point(self.position.x, self.position.y))
                    .snap_to_window_with_margin(px(4.0))
                    .child(
                        popup(cx)
                            .id("context-menu")
                            .min_w(px(160.0))
                            .track_focus(&focus)
                            .key_context("ContextMenu")
                            .on_action(|_: &crate::app::CloseMenu, _, cx| {
                                Overlay::close_context(cx)
                            })
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                                cx.stop_propagation();
                                match ev.keystroke.key.as_str() {
                                    "escape" => Overlay::close_context(cx),
                                    "down" | "up" => {
                                        let dir = if ev.keystroke.key == "down" { 1 } else { -1 };
                                        key_state.update(cx, |s, cx| {
                                            s.selected = step(&key_items, s.selected, dir);
                                            cx.notify();
                                        });
                                    }
                                    "home" | "end" => {
                                        let dir = if ev.keystroke.key == "home" { 1 } else { -1 };
                                        key_state.update(cx, |s, cx| {
                                            s.selected = edge(&key_items, dir);
                                            cx.notify();
                                        });
                                    }
                                    "enter" => {
                                        let sel = key_state.read(cx).selected;
                                        if let Some(it) = sel.and_then(|i| key_items.get(i)) {
                                            let f = it.on_click.clone();
                                            Overlay::close_context(cx);
                                            f(window, cx);
                                        }
                                    }
                                    _ => {}
                                }
                            })
                            .children(rows),
                    ),
            ))
    }
}
