//! Log lines of a run, optionally limited to some invocations; sticks to the bottom as lines arrive.

use chrono::{DateTime, Local};
use gpui::{
    App, InteractiveElement, IntoElement, ParentElement, RenderOnce, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::theme::Theme;
use crate::types::{LogEvent, LogKind};

/// Lines drawn at most; older ones are summarised so very long runs stay responsive.
pub const MAX_LINES: usize = 1500;

/// `HH:MM:SS` in local time; an unparsable timestamp is shown as is.
pub fn clock(ts: &str) -> String {
    DateTime::parse_from_rfc3339(ts)
        .map(|d| d.with_timezone(&Local).format("%H:%M:%S").to_string())
        .unwrap_or_else(|_| ts.to_string())
}

/// Events of the given invocations (all when `ids` is `None`).
pub fn visible<'a>(events: &'a [LogEvent], ids: Option<&[String]>) -> Vec<&'a LogEvent> {
    events
        .iter()
        .filter(|e| match ids {
            None => true,
            Some(ids) => e
                .invocation_id
                .as_ref()
                .is_some_and(|i| ids.iter().any(|x| x == i)),
        })
        .collect()
}

/// "frontend-engineer" for "frontend-engineer-3"; no invocation = the orchestrator.
pub fn who(e: &LogEvent) -> String {
    match &e.invocation_id {
        None => "orchestrator".into(),
        Some(id) => match id.rsplit_once('-') {
            Some((head, tail)) if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) => {
                head.to_string()
            }
            _ => id.clone(),
        },
    }
}

/// A run's log.
#[derive(IntoElement)]
pub struct InvocationLog {
    /// All events.
    pub events: Vec<LogEvent>,
    /// Show only these invocation ids; none = all.
    pub ids: Option<Vec<String>>,
    /// Tall variant (560px max height, shows who wrote each line).
    pub tall: bool,
}

impl InvocationLog {
    /// A log of `events`.
    pub fn new(events: Vec<LogEvent>) -> Self {
        InvocationLog {
            events,
            ids: None,
            tall: false,
        }
    }

    /// Show only these invocation ids.
    pub fn ids(mut self, ids: Vec<String>) -> Self {
        self.ids = Some(ids);
        self
    }

    /// Tall variant.
    pub fn tall(mut self, tall: bool) -> Self {
        self.tall = tall;
        self
    }
}

struct Follow {
    scroll: ScrollHandle,
    len: usize,
}

impl RenderOnce for InvocationLog {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let shown = visible(&self.events, self.ids.as_deref());
        let follow = window.use_keyed_state(
            if self.tall { "log-tall" } else { "log-compact" },
            cx,
            |_, _| Follow {
                scroll: ScrollHandle::new(),
                len: 0,
            },
        );
        let scroll = follow.read(cx).scroll.clone();
        if follow.read(cx).len != shown.len() {
            follow.update(cx, |f, _| f.len = shown.len());
            scroll.scroll_to_bottom();
        }
        let hidden = shown.len().saturating_sub(MAX_LINES);
        let rows: Vec<_> = shown[hidden..]
            .iter()
            .map(|e| {
                let color = match e.kind {
                    LogKind::Tool => t.info_fg,
                    LogKind::Info => t.warn_fg,
                    LogKind::Error => t.err_fg,
                    LogKind::Result => t.ok_fg,
                    LogKind::Text => t.text_dim,
                };
                div()
                    .flex()
                    .gap(px(10.0))
                    .py(px(1.5))
                    .child(
                        div()
                            .w(px(64.0))
                            .flex_none()
                            .text_color(t.text_faint)
                            .child(clock(&e.ts)),
                    )
                    .when_tall(
                        self.tall,
                        div()
                            .w(px(110.0))
                            .flex_none()
                            .truncate()
                            .text_color(t.text_dim)
                            .child(who(e)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(color)
                            .child(SharedString::from(e.text.clone())),
                    )
            })
            .collect();
        let mut el = div()
            .id("invocation-log")
            .flex()
            .flex_col()
            .w_full()
            .px(px(16.0))
            .py(px(10.0))
            .bg(t.sunken)
            .font_family(t.font_mono.clone())
            .text_size(px(11.5))
            .max_h(px(if self.tall { 560.0 } else { 320.0 }))
            .overflow_y_scroll()
            .track_scroll(&scroll);
        el = if self.tall {
            el.border_1().border_color(t.border).rounded(t.radius)
        } else {
            el.border_t_1().border_color(t.border)
        };
        if hidden > 0 {
            el = el.child(
                div()
                    .py(px(2.0))
                    .text_color(t.text_faint)
                    .child(format!("{hidden} earlier lines not shown")),
            );
        }
        if rows.is_empty() {
            el.child(div().text_color(t.text_faint).child("Nothing yet."))
        } else {
            el.children(rows)
        }
    }
}

/// Adds the "who" column only in the tall variant.
trait WhenTall: Sized {
    fn when_tall(self, tall: bool, cell: impl IntoElement) -> Self;
}

impl WhenTall for gpui::Div {
    fn when_tall(self, tall: bool, cell: impl IntoElement) -> Self {
        if tall { self.child(cell) } else { self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(inv: Option<&str>) -> LogEvent {
        serde_json::from_value(serde_json::json!({
            "ts": "2026-01-01T10:00:00Z", "kind": "text", "text": "hi", "invocationId": inv
        }))
        .expect("event")
    }

    #[test]
    fn filters_by_invocation() {
        let events = vec![ev(Some("a-1")), ev(Some("b-1")), ev(None)];
        assert_eq!(visible(&events, None).len(), 3);
        let ids = vec!["b-1".to_string()];
        assert_eq!(visible(&events, Some(&ids)).len(), 1);
    }

    #[test]
    fn who_drops_the_counter() {
        assert_eq!(who(&ev(Some("frontend-engineer-3"))), "frontend-engineer");
        assert_eq!(who(&ev(Some("lead"))), "lead");
        assert_eq!(who(&ev(None)), "orchestrator");
    }

    #[test]
    fn clock_formats_or_passes_through() {
        assert_eq!(clock("nonsense"), "nonsense");
        assert_eq!(clock("2026-01-01T10:00:00Z").len(), 8);
    }
}
