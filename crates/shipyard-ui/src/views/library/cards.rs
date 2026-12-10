//! Card grid and group sections of the Library page.

use gpui::prelude::*;
use gpui::{AnyElement, App, FontWeight, IntoElement, Window, div, px};

use crate::components::icons::{IconName, icon};
use crate::models::model_label;
use crate::theme::{Theme, with_alpha};
use crate::types::{AgentDef, Layer};

/// Columns of an auto-fill grid with `min`-wide tracks in `avail` px.
pub(crate) fn grid_cols(avail: f32, min: f32, gap: f32) -> u16 {
    (((avail + gap) / (min + gap)).floor().max(1.0)) as u16
}

/// Width of the page content for a window: minus the sidebar (when docked) and the page padding.
pub(crate) fn content_width(window: &Window, t: &Theme) -> f32 {
    let w: f32 = window.viewport_size().width.into();
    let sidebar = if w > 760.0 { 248.0 } else { 0.0 };
    let pad: f32 = t.pad_page.into();
    (w - sidebar - 2.0 * pad).max(240.0)
}

/// A grid of cards (`.def-grid`: auto-fill, 240px minimum, 12px gap).
pub(crate) fn def_grid(t: &Theme, window: &Window, cards: Vec<AnyElement>) -> gpui::Div {
    let cols = grid_cols(content_width(window, t), 240.0, 12.0);
    div().grid().grid_cols(cols).gap(px(12.0)).children(cards)
}

/// A group heading with its count, an optional menu at the right, and the body under it.
pub(crate) fn group_section(
    t: &Theme,
    title: &str,
    count: usize,
    menu: Option<AnyElement>,
    body: impl IntoElement,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(px(12.0))
                .font_weight(FontWeight(600.0))
                .text_color(t.text_faint)
                .child(title.to_uppercase())
                .child(
                    div()
                        .font_weight(FontWeight(500.0))
                        .opacity(0.8)
                        .child(count.to_string()),
                )
                .child(div().flex_1())
                .children(menu),
        )
        .child(body)
}

/// Card tag text of a definition's layer.
pub(crate) fn layer_tag(l: Layer) -> &'static str {
    match l {
        Layer::Builtin => "Built-in",
        Layer::Global => "Yours",
        Layer::Project => "Project",
    }
}

/// Colour box around an agent's icon (`AgentIcon`); the real icon set is shared with the shell.
pub(crate) fn agent_box(t: &Theme, name: &str, size: f32) -> gpui::Div {
    let c = t.agent_color(name);
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(size + 12.0))
        .h(px(size + 12.0))
        .rounded(t.radius)
        .bg(with_alpha(c, 0.13))
        .text_color(c)
        .child(icon(crate::components::icons::agent_icon(name), size))
}

/// One agent as a card; the same in the Library and a project's Team tab.
pub(crate) fn def_card(
    t: &Theme,
    id: impl Into<gpui::ElementId>,
    def: &AgentDef,
    learned: Option<usize>,
    menu: Option<AnyElement>,
    on_open: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let hover = t.clone();
    let tools = def.tools.iter().filter(|x| *x != "Skill").count();
    let model = def
        .model
        .as_deref()
        .map(model_label)
        .filter(|m| !m.is_empty())
        .unwrap_or("default model");
    let mut meta = format!("{model} · {tools} tools");
    if let Some(n) = learned.filter(|n| *n > 0) {
        meta.push_str(&format!(" · {n} learned"));
    }
    let skills = (!def.skills.is_empty()).then(|| {
        let n = def.skills.len();
        let miss = def
            .skills
            .iter()
            .filter(|k| k.missing == Some(true))
            .count();
        let text = format!(
            "{n} {}{}",
            if n == 1 { "skill" } else { "skills" },
            if miss > 0 {
                format!(", {miss} missing")
            } else {
                String::new()
            }
        );
        div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .text_size(px(11.5))
            .text_color(t.text_faint)
            .child(icon(
                if miss > 0 {
                    IconName::AlertTriangle
                } else {
                    IconName::BookOpen
                },
                11.0,
            ))
            .child(text)
    });
    div()
        .id(id)
        .flex()
        .flex_col()
        .gap(px(6.0))
        .p(px(14.0))
        .min_h(px(150.0))
        .cursor_pointer()
        .rounded(t.radius)
        .border_1()
        .border_color(t.border)
        .bg(with_alpha(t.surface, 0.55))
        .text_color(t.text)
        .hover(move |d| {
            d.border_color(hover.border2)
                .bg(with_alpha(hover.surface2, 0.7))
        })
        .on_click(move |_, w, cx| on_open(w, cx))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .mb(px(4.0))
                .text_size(px(11.5))
                .text_color(t.text_faint)
                .child(agent_box(t, &def.name, 16.0))
                .child(div().flex_1())
                .children(menu)
                .child(layer_tag(def.source)),
        )
        .child(
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight(600.0))
                .child(def.name.clone()),
        )
        .child(
            div()
                .text_size(px(12.5))
                .text_color(t.text_dim)
                .text_ellipsis()
                .line_clamp(2)
                .child(if def.description.is_empty() {
                    "No description.".to_string()
                } else {
                    def.description.clone()
                }),
        )
        .child(
            div()
                .mt_auto()
                .pt(px(6.0))
                .text_size(px(11.5))
                .text_color(t.text_faint)
                .truncate()
                .child(meta),
        )
        .children(skills)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_columns_fill_the_row() {
        assert_eq!(grid_cols(100.0, 240.0, 12.0), 1);
        assert_eq!(grid_cols(240.0, 240.0, 12.0), 1);
        assert_eq!(grid_cols(492.0, 240.0, 12.0), 2);
        assert_eq!(grid_cols(996.0, 240.0, 12.0), 4);
        assert_eq!(grid_cols(995.0, 240.0, 12.0), 3);
    }
}
