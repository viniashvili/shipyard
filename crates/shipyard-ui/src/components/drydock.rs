//! Dry-dock illustration for empty states (220x120, or 72x40 when small).

use gpui::{App, IntoElement, ParentElement, RenderOnce, Styled, Window, div, px, svg};

use crate::theme::Theme;

/// The empty-state illustration.
#[derive(IntoElement, Default)]
pub struct DryDock {
    /// Use the small size.
    pub small: bool,
}

impl RenderOnce for DryDock {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::get(cx);
        let (w, h) = if self.small {
            (72.0, 40.0)
        } else {
            (220.0, 120.0)
        };
        div()
            .relative()
            .flex_none()
            .w(px(w))
            .h(px(h))
            .child(
                svg()
                    .path("drydock.svg")
                    .absolute()
                    .size_full()
                    .text_color(t.text_faint),
            )
            .child(
                svg()
                    .path("drydock-accent.svg")
                    .absolute()
                    .size_full()
                    .text_color(t.accent),
            )
    }
}
