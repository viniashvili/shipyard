//! Dropdown select.

use gpui::prelude::*;
use gpui::{
    Context, EventEmitter, FocusHandle, IntoElement, MouseButton, MouseDownEvent, Render,
    SharedString, Window, deferred, div, px,
};

use super::form::settings_row;
use crate::components::icons::{IconName, icon};
use crate::components::menu::PopupToggle;
use crate::components::modal::POPUP_LAYER;
use crate::theme::Theme;

/// One option of a [`Select`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SelectOption {
    /// Stored value.
    pub value: String,
    /// Shown text.
    pub label: String,
    /// Not pickable.
    pub disabled: bool,
    /// Shorter text for the closed select (the list keeps `label`).
    pub short: Option<String>,
}

impl SelectOption {
    /// An enabled option.
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        SelectOption {
            value: value.into(),
            label: label.into(),
            disabled: false,
            short: None,
        }
    }

    /// Text to show when the select is closed.
    pub fn short(mut self, short: impl Into<String>) -> Self {
        self.short = Some(short.into());
        self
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
    open: PopupToggle,
    enabled: bool,
    width: Option<f32>,
    /// Row mode: a settings row with this label instead of a field box.
    row: Option<(SharedString, FocusHandle)>,
}

impl EventEmitter<SelectEvent> for Select {}

impl Select {
    /// A closed select showing `value`.
    pub fn new(id: impl Into<SharedString>, options: Vec<SelectOption>, value: &str) -> Self {
        Select {
            id: id.into(),
            options,
            value: value.to_string(),
            open: PopupToggle::default(),
            enabled: true,
            width: None,
            row: None,
        }
    }

    /// Show as a settings row (label left, value and chevron right) that opens the list under it.
    pub fn row(mut self, label: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        self.row = Some((label.into(), cx.focus_handle().tab_stop(true)));
        self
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
            self.open.close();
        }
        cx.notify();
    }

    /// The trigger was pressed: lets a second click on it close the list (see [`PopupToggle`]).
    fn press(&mut self, ev: &MouseDownEvent, _: &mut Window, _: &mut Context<Self>) {
        self.open.press(ev.position);
    }

    fn label(&self) -> String {
        short_label_for(&self.options, &self.value)
    }
}

/// Text shown for `value` in the list: its option label, else the raw value.
#[cfg(test)]
pub(crate) fn label_for(options: &[SelectOption], value: &str) -> String {
    options
        .iter()
        .find(|o| o.value == value)
        .map_or_else(|| value.to_string(), |o| o.label.clone())
}

/// Text shown in the closed select: the option's short text, else its label, else the raw value.
pub(crate) fn short_label_for(options: &[SelectOption], value: &str) -> String {
    options.iter().find(|o| o.value == value).map_or_else(
        || value.to_string(),
        |o| o.short.clone().unwrap_or_else(|| o.label.clone()),
    )
}

#[allow(refining_impl_trait)]
impl Render for Select {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = Theme::get(cx).clone();
        let open = self.open.is_open();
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
                                this.open.close();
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
                    .on_mouse_down_out(cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        this.open.dismiss_outside(ev.position);
                        cx.notify();
                    }))
                    .children(rows),
            )
            .with_priority(POPUP_LAYER)
        });
        if let Some((label, focus)) = self.row.clone() {
            let toggle = |this: &mut Select, cx: &mut Context<Select>| {
                this.open.click();
                cx.notify();
            };
            return div()
                .relative()
                .w_full()
                .child(
                    settings_row(
                        id,
                        &focus,
                        label,
                        self.label(),
                        t.text,
                        None,
                        if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        },
                        super::form::run_cb(cx, move |this: &mut Select, _, cx| toggle(this, cx)),
                        &t,
                    )
                    .on_mouse_down(MouseButton::Left, cx.listener(Select::press)),
                )
                .children(list)
                .into_any_element();
        }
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
                        d.cursor_pointer()
                            .on_mouse_down(MouseButton::Left, cx.listener(Select::press))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open.click();
                                cx.notify();
                            }))
                    })
                    .when(!enabled, |d| d.opacity(0.5))
                    .child(div().truncate().child(self.label()))
                    .child(icon(IconName::ChevronDown, 12.0).text_color(t.text_dim)),
            )
            .children(list)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_label_falls_back_to_the_raw_value() {
        let opts = vec![SelectOption::new("a", "Alpha")];
        assert_eq!(label_for(&opts, "a"), "Alpha");
        assert_eq!(label_for(&opts, "zzz"), "zzz");
        let opts = vec![SelectOption::new("a", "Alpha: long hint").short("Alpha")];
        assert_eq!(short_label_for(&opts, "a"), "Alpha");
        assert_eq!(label_for(&opts, "a"), "Alpha: long hint");
    }
}
