//! Dropdown menu (Up/Down/Home/End navigate, Esc and Tab close) and the entry list shared with the context menu.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, FocusHandle, FontWeight, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, RenderOnce, SharedString, StatefulInteractiveElement,
    Styled, Window, anchored, deferred, div, point, px,
};

use super::badge::OnRun as OnClickFn;
use super::icons::{IconName, icon};
use crate::theme::Theme;

/// Callback of a menu entry.
pub type OnClick = OnClickFn;

/// Runs a chosen entry's callback after the menu is dismissed.
pub type OnPick = Rc<dyn Fn(&OnClick, &mut Window, &mut App)>;

/// What an entry is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    /// A clickable row.
    Item,
    /// A small grey heading.
    Heading,
    /// A divider line.
    Separator,
}

/// One entry of a [`Menu`] or `ContextMenu`.
#[derive(Clone)]
pub struct MenuItem {
    /// Text.
    pub label: SharedString,
    /// Leading icon.
    pub icon: Option<IconName>,
    /// Red text.
    pub danger: bool,
    /// Greyed out and inert.
    pub disabled: bool,
    /// Row, heading or divider.
    pub kind: EntryKind,
    /// Runs when chosen.
    pub on_click: OnClick,
}

impl MenuItem {
    /// An entry that runs `on_click`.
    pub fn new(label: impl Into<SharedString>, on_click: OnClick) -> Self {
        MenuItem {
            label: label.into(),
            icon: None,
            danger: false,
            disabled: false,
            kind: EntryKind::Item,
            on_click,
        }
    }

    /// A heading line.
    pub fn heading(text: impl Into<SharedString>) -> Self {
        MenuItem {
            kind: EntryKind::Heading,
            ..MenuItem::new(text, Rc::new(|_, _| {}))
        }
    }

    /// A divider.
    pub fn separator() -> Self {
        MenuItem {
            kind: EntryKind::Separator,
            ..MenuItem::new("", Rc::new(|_, _| {}))
        }
    }

    /// Leading icon.
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Red text.
    pub fn danger(mut self, danger: bool) -> Self {
        self.danger = danger;
        self
    }

    /// Greyed out.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    fn selectable(&self) -> bool {
        self.kind == EntryKind::Item && !self.disabled
    }
}

/// Index of the next selectable entry from `from` moving by `dir` (wrapping); `None` without any.
pub fn step(items: &[MenuItem], from: Option<usize>, dir: i32) -> Option<usize> {
    let n = items.len() as i32;
    if n == 0 || !items.iter().any(MenuItem::selectable) {
        return None;
    }
    let mut i = from.map_or(if dir > 0 { -1 } else { n }, |f| f as i32);
    for _ in 0..n {
        i = (i + dir).rem_euclid(n);
        if items[i as usize].selectable() {
            return Some(i as usize);
        }
    }
    None
}

/// First (`dir > 0`) or last selectable entry.
pub fn edge(items: &[MenuItem], dir: i32) -> Option<usize> {
    step(items, None, dir)
}

/// The rows of a menu with `selected` highlighted. `on_pick` runs after the menu is dismissed.
pub fn entries(
    items: &[MenuItem],
    selected: Option<usize>,
    cx: &App,
    on_pick: OnPick,
) -> Vec<AnyElement> {
    let t = Theme::get(cx);
    let (hover, danger_fg, text, faint, line) =
        (t.tint_hover, t.err_fg, t.text, t.text_faint, t.border);
    items
        .iter()
        .enumerate()
        .map(|(i, it)| match it.kind {
            EntryKind::Separator => div()
                .h(px(1.0))
                .mx(px(2.0))
                .my(px(4.0))
                .bg(line)
                .into_any_element(),
            EntryKind::Heading => div()
                .px(px(10.0))
                .pt(px(6.0))
                .pb(px(4.0))
                .text_size(px(11.5))
                .text_color(faint)
                .child(it.label.clone())
                .into_any_element(),
            EntryKind::Item => {
                let click = it.on_click.clone();
                let pick = on_pick.clone();
                let mut row = div()
                    .id(("menu-item", i))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .w_full()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .text_size(px(13.0))
                    .text_color(if it.danger { danger_fg } else { text });
                if it.disabled {
                    row = row.text_color(faint);
                } else {
                    row = row.cursor_pointer().hover(move |s| s.bg(hover)).on_click(
                        move |_, window, cx| {
                            cx.stop_propagation();
                            pick(&click, window, cx)
                        },
                    );
                }
                if selected == Some(i) {
                    row = row.bg(hover);
                }
                row.when_some_icon(it.icon)
                    .child(div().flex_1().min_w_0().truncate().child(it.label.clone()))
                    .into_any_element()
            }
        })
        .collect()
}

/// Leading icon helper for menu rows.
trait RowIcon {
    fn when_some_icon(self, name: Option<IconName>) -> Self;
}

impl RowIcon for gpui::Stateful<gpui::Div> {
    fn when_some_icon(self, name: Option<IconName>) -> Self {
        match name {
            Some(n) => self.child(icon(n, 15.0)),
            None => self,
        }
    }
}

/// The popup container: card background, line-2 border, shadow.
pub fn popup(cx: &App) -> gpui::Div {
    let t = Theme::get(cx);
    div()
        .flex()
        .flex_col()
        .min_w(px(190.0))
        .p(px(4.0))
        .bg(t.surface)
        .border_1()
        .border_color(t.border2)
        .rounded(t.radius)
        .font_weight(FontWeight::NORMAL)
        .shadow(vec![gpui::BoxShadow {
            color: t.shadow,
            offset: point(px(0.0), px(12.0)),
            blur_radius: px(32.0),
            spread_radius: px(0.0),
            inset: false,
        }])
}

/// Open state and keyboard selection of one [`Menu`].
struct MenuState {
    open: bool,
    selected: Option<usize>,
    focus: FocusHandle,
}

/// A dropdown menu: a trigger button and a popup under it.
#[derive(IntoElement)]
pub struct Menu {
    /// Entries.
    pub items: Vec<MenuItem>,
    id: ElementId,
    trigger: IconName,
    label: SharedString,
}

impl Menu {
    /// A menu with `items`, opened by a `...` button. Give menus in a loop distinct ids with [`Menu::id`].
    #[track_caller]
    pub fn new(items: Vec<MenuItem>) -> Self {
        Menu {
            items,
            id: ElementId::CodeLocation(*std::panic::Location::caller()),
            trigger: IconName::MoreHorizontal,
            label: "Actions".into(),
        }
    }

    /// Element id, distinct per menu when built in a loop.
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = id.into();
        self
    }

    /// Trigger icon.
    pub fn trigger(mut self, icon: IconName) -> Self {
        self.trigger = icon;
        self
    }

    /// Accessible name of the trigger.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }
}

impl RenderOnce for Menu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id.clone(), cx, |_, cx| MenuState {
            open: false,
            selected: None,
            focus: cx.focus_handle(),
        });
        let (open, selected, focus) = {
            let s = state.read(cx);
            (s.open, s.selected, s.focus.clone())
        };
        let t = Theme::get(cx);
        let (hover_bg, hover_fg) = (t.tint_hover, t.text);
        let toggle = state.clone();
        let trigger = div()
            .id(ElementId::NamedChild(
                std::sync::Arc::new(self.id.clone()),
                "trigger".into(),
            ))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(28.0))
            .rounded(t.radius)
            .text_color(if open { t.text } else { t.text_dim })
            .when_open(open, hover_bg)
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                toggle.update(cx, |s, cx| {
                    s.open = !s.open;
                    s.selected = None;
                    if s.open {
                        window.focus(&s.focus, cx);
                    }
                    cx.notify();
                });
            })
            .child(icon(self.trigger, 15.0));
        let mut root = div().relative().flex().flex_none().child(trigger);
        if open {
            let items = Rc::new(self.items);
            let close_state = state.clone();
            let pick_state = state.clone();
            let pick: OnPick = Rc::new(move |f, window, cx| {
                pick_state.update(cx, |s, cx| {
                    s.open = false;
                    cx.notify();
                });
                f(window, cx);
            });
            let key_state = state.clone();
            let key_items = items.clone();
            let rows = entries(&items, selected, cx, pick.clone());
            root = root.child(
                div().absolute().top_full().right_0().size_0().child(
                    deferred(
                        anchored()
                            .anchor(gpui::Anchor::TopRight)
                            .snap_to_window_with_margin(px(8.0))
                            .child(
                                popup(cx)
                                    .id(ElementId::NamedChild(
                                        std::sync::Arc::new(self.id.clone()),
                                        "popup".into(),
                                    ))
                                    .mt(px(4.0))
                                    .track_focus(&focus)
                                    .key_context("Menu")
                                    .occlude()
                                    .on_action({
                                        let state = state.clone();
                                        move |_: &crate::app::CloseMenu, _, cx| {
                                            state.update(cx, |s, cx| {
                                                s.open = false;
                                                cx.notify();
                                            });
                                        }
                                    })
                                    .on_mouse_down_out(move |_, _, cx| {
                                        close_state.update(cx, |s, cx| {
                                            s.open = false;
                                            cx.notify();
                                        });
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                                        cx.stop_propagation();
                                        let key = ev.keystroke.key.as_str();
                                        key_state.update(cx, |s, cx| {
                                            match key {
                                                "escape" | "tab" => s.open = false,
                                                "down" => {
                                                    s.selected = step(&key_items, s.selected, 1)
                                                }
                                                "up" => {
                                                    s.selected = step(&key_items, s.selected, -1)
                                                }
                                                "home" => s.selected = edge(&key_items, 1),
                                                "end" => s.selected = edge(&key_items, -1),
                                                "enter" | "space" => {
                                                    if let Some(it) =
                                                        s.selected.and_then(|i| key_items.get(i))
                                                    {
                                                        s.open = false;
                                                        let f = it.on_click.clone();
                                                        window.defer(cx, move |window, cx| {
                                                            f(window, cx)
                                                        });
                                                    }
                                                }
                                                _ => {}
                                            }
                                            cx.notify();
                                        });
                                    })
                                    .children(rows),
                            ),
                    )
                    .priority(super::modal::POPUP_LAYER),
                ),
            );
        }
        root
    }
}

/// Highlights a trigger while its menu is open.
trait WhenOpen {
    fn when_open(self, open: bool, bg: gpui::Hsla) -> Self;
}

impl WhenOpen for gpui::Stateful<gpui::Div> {
    fn when_open(self, open: bool, bg: gpui::Hsla) -> Self {
        if open { self.bg(bg) } else { self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items() -> Vec<MenuItem> {
        let f: OnClick = Rc::new(|_, _| {});
        vec![
            MenuItem::heading("Group"),
            MenuItem::new("Rename", f.clone()),
            MenuItem::separator(),
            MenuItem::new("Locked", f.clone()).disabled(true),
            MenuItem::new("Delete", f).danger(true),
        ]
    }

    #[test]
    fn arrows_skip_headings_separators_and_disabled_and_wrap() {
        let it = items();
        assert_eq!(step(&it, None, 1), Some(1));
        assert_eq!(step(&it, Some(1), 1), Some(4));
        assert_eq!(step(&it, Some(4), 1), Some(1));
        assert_eq!(step(&it, Some(1), -1), Some(4));
        assert_eq!(step(&it, None, -1), Some(4));
    }

    #[test]
    fn home_and_end_pick_the_edges() {
        let it = items();
        assert_eq!(edge(&it, 1), Some(1));
        assert_eq!(edge(&it, -1), Some(4));
        assert_eq!(edge(&[], 1), None);
    }
}
