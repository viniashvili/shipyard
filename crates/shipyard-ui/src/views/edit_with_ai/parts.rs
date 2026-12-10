//! Stateless diff widgets of the edit-with-AI dialog.
use super::diff_prefix;
use crate::components::ui::hint;
use crate::diff::DiffKind;
use crate::theme::{Theme, with_alpha};
use gpui::prelude::*;
use gpui::{Div, div, px};

/// Current and proposed value side by side.
pub(super) fn pair(t: &Theme, before: String, after: String) -> Div {
    let col = |label: &'static str, kind: DiffKind, text: String| {
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(hint(t, label).text_size(px(11.5)))
            .child(diff_line(t, kind, &text))
    };
    div()
        .flex()
        .gap(px(12.0))
        .child(col("Current", DiffKind::Del, before))
        .child(col("Proposed", DiffKind::Add, after))
}

/// One diff line with its gutter and colours.
pub(super) fn diff_line(t: &Theme, kind: DiffKind, text: &str) -> Div {
    let (bg, fg) = match kind {
        DiffKind::Add => (Some(with_alpha(t.ok, 0.14)), t.ok_fg),
        DiffKind::Del => (Some(with_alpha(t.err, 0.14)), t.err_fg),
        DiffKind::Same => (None, t.text_faint),
    };
    div()
        .flex()
        .text_color(fg)
        .when_some(bg, |d, bg| d.bg(bg))
        .child(diff_prefix(kind))
        .child(if text.is_empty() {
            " ".to_string()
        } else {
            text.to_string()
        })
}

pub(super) fn tool_column(
    t: &Theme,
    label: &'static str,
    tools: &[String],
    marked: &[String],
    kind: DiffKind,
) -> Div {
    let mut chips = div().flex().flex_wrap().gap(px(6.0));
    for tool in tools {
        let is_marked = marked.contains(tool);
        let (bg, fg) = if !is_marked {
            (t.tint_sm, t.text_dim)
        } else if kind == DiffKind::Add {
            (with_alpha(t.ok, 0.14), t.ok_fg)
        } else {
            (with_alpha(t.err, 0.14), t.err_fg)
        };
        chips = chips.child(
            div()
                .flex()
                .px(px(9.0))
                .py(px(3.0))
                .text_size(px(12.0))
                .text_color(fg)
                .bg(bg)
                .border_1()
                .border_color(t.border2)
                .rounded(t.radius)
                .child(if is_marked {
                    format!("{}{tool}", diff_prefix(kind))
                } else {
                    tool.clone()
                }),
        );
    }
    if tools.is_empty() {
        chips = chips.child(div().text_color(t.text_faint).child("none"));
    }
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(hint(t, label).text_size(px(11.5)))
        .child(chips)
}
