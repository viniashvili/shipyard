//! The page header shown at the top of every page.

use gpui::{
    App, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, WindowControlArea, div, px,
};

use super::NARROW;

use crate::components::badge::IconButton;
use crate::components::icons::IconName;
use crate::components::logo::Logo;
use crate::route::navigate;
use crate::state::AppState;
use crate::theme::Theme;

/// Page header inside the window: optional icon, title, sub line, action buttons, and the logo at the far right.
#[derive(gpui::IntoElement)]
pub struct Topbar {
    icon: Option<gpui::AnyElement>,
    title: SharedString,
    sub: Option<SharedString>,
    actions: Vec<gpui::AnyElement>,
}

impl Topbar {
    /// A header titled `title`.
    pub fn new(title: impl Into<SharedString>) -> Self {
        Topbar {
            icon: None,
            title: title.into(),
            sub: None,
            actions: Vec::new(),
        }
    }

    /// Icon before the title.
    pub fn icon(mut self, icon: impl IntoElement) -> Self {
        self.icon = Some(icon.into_any_element());
        self
    }

    /// Grey text after the title.
    pub fn subtitle(mut self, sub: impl Into<SharedString>) -> Self {
        self.sub = Some(sub.into());
        self
    }

    /// Buttons on the right.
    pub fn actions(mut self, actions: impl IntoIterator<Item = gpui::AnyElement>) -> Self {
        self.actions.extend(actions);
        self
    }

    /// One more button on the right.
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }
}

impl gpui::RenderOnce for Topbar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let narrow = window.viewport_size().width < px(NARROW);
        let state = AppState::global(cx);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.0))
            .min_h(px(58.0))
            .px(px(18.0))
            .py(px(10.0))
            .pl(px(if narrow && cfg!(target_os = "macos") {
                78.0
            } else {
                18.0
            }))
            .border_b_1()
            .border_color(t.border)
            .window_control_area(WindowControlArea::Drag)
            .when_narrow_menu(narrow, state)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(10.0))
                    .children(self.icon.map(|i| div().flex_none().child(i)))
                    .child(
                        div()
                            .flex_none()
                            .min_w_0()
                            .truncate()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.title),
                    )
                    .children(self.sub.map(|s| {
                        div()
                            .min_w(px(40.0))
                            .max_w(gpui::relative(0.4))
                            .truncate()
                            .text_color(t.text_faint)
                            .child(s)
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .min_w_0()
                    .items_center()
                    .gap(px(8.0))
                    .children(self.actions),
            )
            .child(
                div()
                    .id("topbar-logo")
                    .flex()
                    .flex_none()
                    .items_center()
                    .ml(px(6.0))
                    .cursor_pointer()
                    .on_click(|_, _, cx| navigate("/", cx))
                    .child(Logo::new(24.0)),
            )
    }
}

/// The hamburger button of narrow windows.
trait NarrowMenu: Sized {
    fn when_narrow_menu(self, narrow: bool, state: Entity<AppState>) -> Self;
}

impl NarrowMenu for gpui::Div {
    fn when_narrow_menu(self, narrow: bool, state: Entity<AppState>) -> Self {
        if !narrow {
            return self;
        }
        self.child(
            IconButton::new("topbar-menu", IconName::Menu, "Menu")
                .size(17.0)
                .on_click(move |_, cx| {
                    state.update(cx, |s, cx| {
                        s.nav_open = !s.nav_open;
                        cx.notify();
                    })
                }),
        )
    }
}
