//! Stateless run-page pieces: bold-segment text, chevron, bullets and the changed-files list.
use super::super::run_card::{BlockKind, block};
use super::{ChangedFile, diff_totals, files_changed_text};
use crate::components::icons::{IconName, icon};
use crate::theme::Theme;
use gpui::prelude::*;
use gpui::{
    AnyElement, Div, FontWeight, HighlightStyle, IntoElement, StyledText, Transformation, div,
    percentage, px,
};

/// Text with some parts in bold: `(text, bold)` segments.
pub(super) fn rich(segments: &[(&str, bool)]) -> StyledText {
    let mut text = String::new();
    let mut bold = Vec::new();
    for (s, b) in segments {
        let start = text.len();
        text.push_str(s);
        if *b {
            bold.push((
                start..text.len(),
                HighlightStyle {
                    font_weight: Some(FontWeight::SEMIBOLD),
                    ..Default::default()
                },
            ));
        }
    }
    StyledText::new(text).with_highlights(bold)
}

pub(super) fn chevron(t: &Theme, open: bool) -> impl IntoElement {
    let c = icon(IconName::ChevronRight, 13.0).text_color(t.text_faint);
    if open {
        c.with_transformation(Transformation::rotate(percentage(0.25)))
    } else {
        c
    }
}

pub(super) fn bullet(t: &Theme, who: &str, what: &str) -> AnyElement {
    div()
        .flex()
        .gap(px(6.0))
        .text_size(px(13.0))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(who.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(t.text_dim)
                .child(what.to_string()),
        )
        .into_any_element()
}

pub(super) fn changed_files(t: &Theme, files: &[ChangedFile]) -> Div {
    let (added, removed) = diff_totals(files);
    let mono = t.font_mono.clone();
    block(t, BlockKind::Plain)
        .children(files.iter().map(|f| {
            let row = div()
                .flex()
                .items_baseline()
                .gap(px(12.0))
                .px(px(14.0))
                .py(px(8.0))
                .border_b_1()
                .border_color(t.border)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_family(mono.clone())
                        .text_size(px(12.5))
                        .child(f.path.clone()),
                );
            if f.binary {
                row.child(
                    div()
                        .text_color(t.text_faint)
                        .text_size(px(12.0))
                        .child("binary"),
                )
            } else {
                row.child(
                    div()
                        .font_family(mono.clone())
                        .text_size(px(12.5))
                        .text_color(t.ok_fg)
                        .child(format!("+{}", f.added)),
                )
                .child(
                    div()
                        .font_family(mono.clone())
                        .text_size(px(12.5))
                        .text_color(t.err_fg)
                        .child(format!("−{}", f.removed)),
                )
            }
        }))
        .child(
            div()
                .flex()
                .gap(px(4.0))
                .px(px(14.0))
                .py(px(8.0))
                .text_color(t.text_dim)
                .text_size(px(12.5))
                .child(format!("{},", files_changed_text(files.len())))
                .child(
                    div()
                        .font_family(mono.clone())
                        .text_color(t.ok_fg)
                        .child(format!("+{added}")),
                )
                .child(
                    div()
                        .font_family(mono)
                        .text_color(t.err_fg)
                        .child(format!("−{removed}")),
                ),
        )
}
