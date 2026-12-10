//! The stage: the orchestrator at the centre and a node per called agent.

use gpui::prelude::*;
use gpui::{
    AnyElement, FontWeight, Hsla, IntoElement, PathBuilder, Window, canvas, div, point, px,
};

use crate::components::icons::status_icon;
use crate::components::ui::hint;
use crate::theme::{Theme, with_alpha};
use crate::types::Run;

use super::cards::status_color;
use super::logic::{
    Node, NodeState, agent_label, center_text, is_live, node_status, shorten, star_point,
};
use crate::views::library::{agent_box, content_width};

/// The stage: lines from the orchestrator to each agent, and the nodes.
pub(super) fn star(t: &Theme, run: &Run, nodes: &[Node], window: &Window) -> AnyElement {
    let vw: f32 = window.viewport_size().width.into();
    let vh: f32 = window.viewport_size().height.into();
    let narrow = vw <= 900.0;
    let (mx, my) = if narrow { (56.0, 40.0) } else { (110.0, 40.0) };
    // The page's content is capped at 1240px: size the stage to that, not the window, or it overflows to the right.
    let avail = content_width(window, t).min(1240.0);
    let w = (avail - 2.0 * mx).max(240.0);
    let h = if narrow {
        w
    } else {
        (w * 9.0 / 16.0).max(440.0).min((vh - 250.0).max(440.0))
    };
    let (node_w, node_h, center_w, center_h) = if narrow {
        (132.0, 44.0, 150.0, 52.0)
    } else {
        (210.0, 54.0, 240.0, 66.0)
    };
    let live = is_live(run);
    let merged = run.merged == Some(true);
    let orch = run
        .invocations
        .iter()
        .rev()
        .find(|i| i.agent == "orchestrator");
    let pts: Vec<(f32, f32)> = (0..nodes.len())
        .map(|k| star_point(k, nodes.len(), w, h))
        .collect();
    let line_style: Vec<(Hsla, f32, bool)> = nodes
        .iter()
        .map(|n| match n.state {
            NodeState::Working => (t.info, 1.5, true),
            NodeState::Done => (with_alpha(t.ok, 0.35), 1.0, false),
            NodeState::Failed => (with_alpha(t.err, 0.45), 1.0, false),
            NodeState::Stopped => (t.border2, 1.0, false),
        })
        .collect();
    let lines = {
        let pts = pts.clone();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let o = bounds.origin;
                let center = point(o.x + px(w / 2.0), o.y + px(h / 2.0));
                for ((x, y), (color, width, dashed)) in pts.iter().zip(&line_style) {
                    let mut b = PathBuilder::stroke(px(*width));
                    if *dashed {
                        b = b.dash_array(&[px(4.0), px(5.0)]);
                    }
                    b.move_to(center);
                    b.line_to(point(o.x + px(*x), o.y + px(*y)));
                    if let Ok(path) = b.build() {
                        window.paint_path(path, *color);
                    }
                }
            },
        )
        .absolute()
        .size_full()
    };

    let center = node_box(
        t,
        center_w,
        true,
        if live { t.info } else { t.border2 },
        if live { 0.5 } else { 1.0 },
    )
    .left(px(w / 2.0 - center_w / 2.0))
    .top(px(h / 2.0 - center_h / 2.0))
    .child(agent_box(t, "orchestrator", 16.0))
    .child(
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(FontWeight(600.0))
                    .child("Orchestrator"),
            )
            .child(
                div()
                    .truncate()
                    .text_size(px(12.0))
                    .text_color(t.text_faint)
                    .child(center_text(run, orch.and_then(|o| o.activity.as_deref()))),
            ),
    )
    .child(status_icon(run.status, 14.0).text_color(status_color(t, run.status, merged)));

    let node_els = nodes.iter().zip(&pts).map(|(n, (x, y))| {
        let border = match n.state {
            NodeState::Working => with_alpha(t.info, 0.6),
            NodeState::Failed => with_alpha(t.err, 0.5),
            _ => t.border,
        };
        let sub = if n.state == NodeState::Working {
            shorten(n.activity.as_deref().unwrap_or(if n.label.is_empty() {
                "Working…"
            } else {
                &n.label
            }))
        } else {
            n.label.clone()
        };
        node_box(t, node_w, false, border, 1.0)
            .left(px(x - node_w / 2.0))
            .top(px(y - node_h / 2.0))
            .when(n.state == NodeState::Stopped, |d| d.opacity(0.6))
            .child(agent_box(t, &n.name, 16.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(
                        // The name truncates; the call count keeps its width so "×2" is never cut to "×".
                        div()
                            .flex()
                            .items_baseline()
                            .min_w_0()
                            .text_size(px(13.0))
                            .font_weight(FontWeight(550.0))
                            .child(div().min_w_0().truncate().child(agent_label(&n.name)))
                            .children((n.calls > 1).then(|| {
                                div()
                                    .flex_none()
                                    .ml(px(5.0))
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight(500.0))
                                    .text_color(t.text_faint)
                                    .child(format!("×{}", n.calls))
                            })),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(if n.state == NodeState::Working {
                                11.5
                            } else {
                                12.0
                            }))
                            .text_color(if n.state == NodeState::Working {
                                t.text_dim
                            } else {
                                t.text_faint
                            })
                            .when(n.state == NodeState::Working, |d| {
                                d.font_family(t.font_mono.clone())
                            })
                            .child(sub),
                    ),
            )
            .child({
                let s = node_status(n.state);
                status_icon(s, 14.0).text_color(status_color(t, s, false))
            })
    });

    div()
        .relative()
        .w(px(w))
        .h(px(h))
        .mx(px(mx))
        .my(px(my))
        .child(lines)
        .child(center)
        .children(node_els)
        .children(nodes.is_empty().then(|| {
            div()
                .absolute()
                .left(px(w / 2.0 - 70.0))
                .top(px(h / 2.0 + 48.0))
                .child(hint(t, "No agents called yet"))
        }))
        .into_any_element()
}

fn node_box(t: &Theme, width: f32, center: bool, border: Hsla, _a: f32) -> gpui::Div {
    div()
        .absolute()
        .flex()
        .items_center()
        .gap(px(10.0))
        .w(px(width))
        .px(px(if center { 14.0 } else { 11.0 }))
        .py(px(if center { 12.0 } else { 9.0 }))
        .rounded(t.radius)
        .border_1()
        .border_color(border)
        .bg(if center { t.surface2 } else { t.surface })
}
