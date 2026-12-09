//! The one message composer: chat, new chat and the run follow-up all use it.

use gpui::prelude::*;
use gpui::{Context, Div, Entity, IntoElement, Window, div, px};

use super::input::TextArea;
use crate::theme::{COMPOSER_MAX_H, COMPOSER_MIN_H, COMPOSER_PAD_X, COMPOSER_PAD_Y, Theme};

/// A bare 16px area that starts at one row and grows to eight. Add placeholder and submit handler.
pub fn composer_area(window: &mut Window, cx: &mut Context<TextArea>) -> TextArea {
    TextArea::new(window, cx)
        .bare()
        .text_size(px(16.0))
        .rows(1)
        .max_rows(8)
}

/// The composer card: `input` on top (44px minimum, 200px maximum), `foot` (hint left, actions right) below.
pub fn composer(t: &Theme, input: &Entity<TextArea>, foot: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .px(px(COMPOSER_PAD_X))
        .py(px(COMPOSER_PAD_Y))
        .bg(t.surface)
        .border_1()
        .border_color(t.border)
        .rounded(t.radius)
        .child(
            div()
                .min_h(px(COMPOSER_MIN_H))
                .max_h(px(COMPOSER_MAX_H))
                .overflow_hidden()
                .text_size(px(16.0))
                .text_color(t.text)
                .child(input.clone()),
        )
        .child(foot)
}
