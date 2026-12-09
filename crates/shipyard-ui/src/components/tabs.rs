//! Tabs, segmented radio buttons and colour swatches. Left/Right/Up/Down move between entries.

use std::rc::Rc;

use gpui::{
    App, ElementId, FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use super::icons::{IconName, icon};
use crate::theme::Theme;

/// Change callback: the newly chosen value.
pub type OnChange<T> = Rc<dyn Fn(&T, &mut Window, &mut App)>;

/// Index reached from `current` by an arrow key (`-1`/`1`, wrapping); `None` for other keys or no entries.
pub fn arrow_target(key: &str, current: Option<usize>, len: usize) -> Option<usize> {
    let dir: i64 = match key {
        "right" | "down" => 1,
        "left" | "up" => -1,
        _ => return None,
    };
    if len == 0 {
        return None;
    }
    let from = current.map_or(if dir > 0 { -1 } else { len as i64 }, |c| c as i64);
    Some((from + dir).rem_euclid(len as i64) as usize)
}

fn on_arrows<T: Clone + PartialEq + 'static>(
    values: Vec<T>,
    current: T,
    on_change: OnChange<T>,
) -> impl Fn(&KeyDownEvent, &mut Window, &mut App) + 'static {
    move |ev, window, cx| {
        let at = values.iter().position(|v| *v == current);
        if let Some(i) = arrow_target(ev.keystroke.key.as_str(), at, values.len()) {
            cx.stop_propagation();
            on_change(&values[i], window, cx);
        }
    }
}

fn segment_group<T: Clone + PartialEq + 'static>(
    id: &'static str,
    items: Vec<(T, SharedString)>,
    value: T,
    on_change: OnChange<T>,
    disabled: bool,
    cx: &App,
) -> impl IntoElement {
    let t = Theme::get(cx);
    let (radius, tint, line, soft, accent, text, dim) = (
        t.radius,
        t.tint_xs,
        t.border,
        t.accent_soft,
        t.accent,
        t.text,
        t.text_dim,
    );
    let values: Vec<T> = items.iter().map(|(v, _)| v.clone()).collect();
    let keys = on_arrows(values, value.clone(), on_change.clone());
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.0))
        .p(px(3.0))
        .bg(tint)
        .border_1()
        .border_color(line)
        .rounded(radius)
        .when_not_disabled(disabled, move |d| d.on_key_down(keys))
        .children(items.into_iter().enumerate().map(move |(i, (v, label))| {
            let active = v == value;
            let change = on_change.clone();
            let v2 = v.clone();
            let mut b = div()
                .id(ElementId::from((id, i)))
                .px(px(12.0))
                .py(px(4.0))
                .rounded(radius - px(1.0))
                .border_1()
                .border_color(if active {
                    accent
                } else {
                    gpui::transparent_black()
                })
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .text_color(if active { text } else { dim })
                .bg(if active {
                    soft
                } else {
                    gpui::transparent_black()
                });
            if disabled {
                b = b.opacity(0.45).cursor_not_allowed();
            } else {
                b = b
                    .cursor_pointer()
                    .tab_index(0)
                    .hover(move |s| s.text_color(text))
                    .on_click(move |_, window, cx| change(&v2, window, cx));
            }
            b.child(label)
        }))
}

/// Gives `Stateful<Div>` a conditional `on_key_down`.
trait NotDisabled: Sized {
    fn when_not_disabled(self, disabled: bool, f: impl FnOnce(Self) -> Self) -> Self {
        if disabled { self } else { f(self) }
    }
}

impl NotDisabled for gpui::Stateful<gpui::Div> {}

/// Tab strip.
#[derive(IntoElement)]
pub struct Tabs<T: Clone + PartialEq + 'static> {
    /// Value and label of each tab.
    pub tabs: Vec<(T, SharedString)>,
    /// Selected value.
    pub value: T,
    /// Called with the chosen value.
    pub on_change: OnChange<T>,
    /// Greyed out and inert.
    pub disabled: bool,
}

impl<T: Clone + PartialEq + 'static> Tabs<T> {
    /// A tab strip.
    pub fn new(tabs: Vec<(T, SharedString)>, value: T, on_change: OnChange<T>) -> Self {
        Tabs {
            tabs,
            value,
            on_change,
            disabled: false,
        }
    }

    /// Greyed out and inert.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl<T: Clone + PartialEq + 'static> RenderOnce for Tabs<T> {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        segment_group(
            "tabs",
            self.tabs,
            self.value,
            self.on_change,
            self.disabled,
            cx,
        )
    }
}

/// Segmented control (`.seg`).
#[derive(IntoElement)]
pub struct RadioSeg<T: Clone + PartialEq + 'static> {
    /// Value and label of each segment.
    pub items: Vec<(T, SharedString)>,
    /// Selected value.
    pub value: T,
    /// Called with the chosen value.
    pub on_change: OnChange<T>,
    /// Accessible label.
    pub label: SharedString,
    /// Greyed out and inert.
    pub disabled: bool,
}

impl<T: Clone + PartialEq + 'static> RadioSeg<T> {
    /// A segmented control.
    pub fn new(items: Vec<(T, SharedString)>, value: T, on_change: OnChange<T>) -> Self {
        RadioSeg {
            items,
            value,
            on_change,
            label: SharedString::default(),
            disabled: false,
        }
    }

    /// Greyed out and inert.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl<T: Clone + PartialEq + 'static> RenderOnce for RadioSeg<T> {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        segment_group(
            "seg",
            self.items,
            self.value,
            self.on_change,
            self.disabled,
            cx,
        )
    }
}

/// Accent colour picker (28px circles).
#[derive(IntoElement)]
pub struct Swatches<T: Clone + PartialEq + 'static> {
    /// Value, label and colour of each swatch.
    pub items: Vec<(T, SharedString, Hsla)>,
    /// Selected value.
    pub value: T,
    /// Called with the chosen value.
    pub on_change: OnChange<T>,
    /// Greyed out and inert.
    pub disabled: bool,
}

impl<T: Clone + PartialEq + 'static> Swatches<T> {
    /// A swatch row.
    pub fn new(items: Vec<(T, SharedString, Hsla)>, value: T, on_change: OnChange<T>) -> Self {
        Swatches {
            items,
            value,
            on_change,
            disabled: false,
        }
    }

    /// Greyed out and inert.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl<T: Clone + PartialEq + 'static> RenderOnce for Swatches<T> {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::get(cx);
        let (ring_gap, ring) = (t.window, t.text);
        let values: Vec<T> = self.items.iter().map(|(v, _, _)| v.clone()).collect();
        let keys = on_arrows(values, self.value.clone(), self.on_change.clone());
        let (value, on_change, disabled) = (self.value, self.on_change, self.disabled);
        div()
            .id("swatches")
            .flex()
            .gap(px(8.0))
            .when_not_disabled(disabled, move |d| d.on_key_down(keys))
            .children(
                self.items
                    .into_iter()
                    .enumerate()
                    .map(move |(i, (v, _label, color))| {
                        let on = v == value;
                        let change = on_change.clone();
                        let v2 = v.clone();
                        let mut s = div()
                            .id(ElementId::from(("swatch", i)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(28.0))
                            .rounded_full()
                            .border_2()
                            .border_color(gpui::transparent_black())
                            .bg(color)
                            .text_color(gpui::white());
                        if on {
                            s = s.shadow(vec![
                                gpui::BoxShadow {
                                    color: ring_gap,
                                    offset: gpui::point(px(0.0), px(0.0)),
                                    blur_radius: px(0.0),
                                    spread_radius: px(2.0),
                                    inset: false,
                                },
                                gpui::BoxShadow {
                                    color: ring,
                                    offset: gpui::point(px(0.0), px(0.0)),
                                    blur_radius: px(0.0),
                                    spread_radius: px(4.0),
                                    inset: false,
                                },
                            ]);
                        }
                        if disabled {
                            s = s.opacity(0.45).cursor_not_allowed();
                        } else {
                            s = s
                                .cursor_pointer()
                                .tab_index(0)
                                .on_click(move |_, window, cx| change(&v2, window, cx));
                        }
                        s.when_checked(on)
                    }),
            )
    }
}

/// Check mark on the selected swatch.
trait Checked {
    fn when_checked(self, on: bool) -> Self;
}

impl Checked for gpui::Stateful<gpui::Div> {
    fn when_checked(self, on: bool) -> Self {
        if on {
            self.child(icon(IconName::Check, 14.0))
        } else {
            self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_wrap_around() {
        assert_eq!(arrow_target("right", Some(0), 3), Some(1));
        assert_eq!(arrow_target("down", Some(2), 3), Some(0));
        assert_eq!(arrow_target("left", Some(0), 3), Some(2));
        assert_eq!(arrow_target("up", Some(1), 3), Some(0));
    }

    #[test]
    fn no_selection_starts_at_the_edge() {
        assert_eq!(arrow_target("right", None, 3), Some(0));
        assert_eq!(arrow_target("left", None, 3), Some(2));
    }

    #[test]
    fn other_keys_and_empty_lists_do_nothing() {
        assert_eq!(arrow_target("enter", Some(0), 3), None);
        assert_eq!(arrow_target("right", None, 0), None);
    }
}
