//! Auto-compact toggle and threshold of a project's chats,
//! shown inside the project's Chat settings card.

use std::time::Duration;

use gpui::prelude::*;
use gpui::{Context, Entity, FontWeight, KeyDownEvent, Window, div, px};
use serde::Deserialize;
use serde_json::{Value, json};
use thiserror::Error;

use super::chat::{action_error, field_box, switch};
use crate::api;
use crate::components::input::TextInput;
use crate::components::ui::hint;
use crate::theme::Theme;

/// Lowest threshold the server accepts.
pub const MIN_THRESHOLD: u32 = 50;
/// Highest threshold the server accepts.
pub const MAX_THRESHOLD: u32 = 95;
/// Threshold when the project sets none.
pub const DEFAULT_COMPACT_THRESHOLD: u32 = 80;

/// Why a threshold was refused.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ThresholdError {
    /// Not a whole number in range.
    #[error("Enter a whole number from {MIN_THRESHOLD} to {MAX_THRESHOLD}.")]
    Invalid,
}

/// Parse the text of the threshold field.
pub fn parse_threshold(text: &str) -> Result<u32, ThresholdError> {
    let t = text.trim();
    if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ThresholdError::Invalid);
    }
    match t.parse::<u32>() {
        Ok(n) if (MIN_THRESHOLD..=MAX_THRESHOLD).contains(&n) => Ok(n),
        _ => Err(ThresholdError::Invalid),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Config {
    #[serde(default)]
    chat_auto_compact: bool,
    #[serde(default)]
    chat_compact_threshold: Option<u32>,
}

/// Auto-compact toggle and threshold of a project.
pub struct ChatCompactView {
    /// Project id.
    pub project_id: String,
    on: bool,
    threshold: Entity<TextInput>,
    last: u32,
    loaded: bool,
    err: Option<String>,
    saved: bool,
}

impl ChatCompactView {
    /// The settings for `project_id`; loads the project's config.
    pub fn new(project_id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let me = cx.entity().downgrade();
        let threshold = cx.new(|cx| {
            TextInput::new(window, cx)
                .bare()
                .on_submit(move |_, _, cx| {
                    me.update(cx, |v, cx| v.commit(cx)).ok();
                })
        });
        threshold.update(cx, |t, cx| {
            t.set_value(DEFAULT_COMPACT_THRESHOLD.to_string(), cx)
        });
        cx.observe(&threshold, |_, _, cx| cx.notify()).detach();
        let mut v = ChatCompactView {
            project_id,
            on: false,
            threshold,
            last: DEFAULT_COMPACT_THRESHOLD,
            loaded: false,
            err: None,
            saved: false,
        };
        v.reload(cx);
        v
    }

    /// Refetch the project's config.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let route = format!("/projects/{}/config", self.project_id);
        api::fetch::<Config, _, _>(cx, route, |this, res, cx| {
            if let Ok(c) = res {
                let n = c
                    .chat_compact_threshold
                    .unwrap_or(DEFAULT_COMPACT_THRESHOLD);
                this.on = c.chat_auto_compact;
                this.last = n;
                this.threshold
                    .update(cx, |t, cx| t.set_value(n.to_string(), cx));
            }
            this.loaded = true;
            cx.notify();
        });
    }

    fn patch(
        &self,
        body: Value,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Result<Value, api::ApiError>, &mut Context<Self>) + 'static,
    ) {
        api::call::<Value, _, _>(
            cx,
            "PATCH",
            format!("/projects/{}/config", self.project_id),
            Some(body),
            done,
        );
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        if !self.loaded {
            return;
        }
        let prev = self.on;
        let next = !prev;
        self.on = next;
        self.err = None;
        cx.notify();
        self.patch(
            json!({ "chatAutoCompact": next }),
            cx,
            move |this, res, cx| {
                if let Err(e) = res {
                    this.on = prev;
                    this.err = Some(e.message);
                }
                cx.notify();
            },
        );
    }

    fn commit(&mut self, cx: &mut Context<Self>) {
        let text = self.threshold.read(cx).value().to_string();
        let n = match parse_threshold(&text) {
            Ok(n) => n,
            Err(e) => {
                self.err = Some(e.to_string());
                cx.notify();
                return;
            }
        };
        self.err = None;
        if n == self.last {
            cx.notify();
            return;
        }
        self.patch(
            json!({ "chatCompactThreshold": n }),
            cx,
            move |this, res, cx| {
                match res {
                    Ok(_) => {
                        this.last = n;
                        this.saved = true;
                        cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(Duration::from_secs(2)).await;
                            this.update(cx, |v, cx| {
                                v.saved = false;
                                cx.notify();
                            })
                            .ok();
                        })
                        .detach();
                    }
                    Err(e) => {
                        this.err = Some(e.message);
                        let last = this.last.to_string();
                        this.threshold.update(cx, |t, cx| t.set_value(last, cx));
                    }
                }
                cx.notify();
            },
        );
    }

    fn revert(&mut self, cx: &mut Context<Self>) {
        let last = self.last.to_string();
        self.threshold.update(cx, |t, cx| t.set_value(last, cx));
        self.err = None;
        cx.notify();
    }
}

impl Render for ChatCompactView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let row = div()
            .id("compact-switch-row")
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(switch("compact-switch", &t, self.on, !self.loaded))
            .child(
                div()
                    .font_weight(FontWeight(600.0))
                    .child("Auto-compact long chats"),
            )
            .when(self.loaded, |r| {
                r.cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.toggle(cx)))
            });
        let threshold = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .ml(px(28.0))
            .when(!self.on, |d| d.opacity(0.5))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.revert(cx);
                }
            }))
            .child(div().text_color(t.text_dim).child("Compact at"))
            .child(
                div()
                    .w(px(64.0))
                    .child(field_box(&t).child(self.threshold.clone())),
            )
            .child(
                div()
                    .text_color(t.text_dim)
                    .child("% of the context window"),
            )
            .child(hint(
                &t,
                format!("Between {MIN_THRESHOLD} and {MAX_THRESHOLD}."),
            ))
            .when(self.saved, |d| {
                d.child(div().text_size(px(12.5)).text_color(t.ok_fg).child("Saved"))
            });
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(row)
            .child(threshold)
            .children(self.err.clone().map(|e| action_error(&t, e)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threshold_must_be_a_whole_number_in_range() {
        assert_eq!(parse_threshold("80"), Ok(80));
        assert_eq!(parse_threshold(" 50 "), Ok(50));
        assert_eq!(parse_threshold("95"), Ok(95));
        for bad in ["", "49", "96", "8.5", "-60", "abc", "99999999999"] {
            assert_eq!(parse_threshold(bad), Err(ThresholdError::Invalid), "{bad}");
        }
        assert_eq!(
            ThresholdError::Invalid.to_string(),
            "Enter a whole number from 50 to 95."
        );
    }

    #[test]
    fn config_defaults_when_keys_are_missing() {
        let c: Config = serde_json::from_value(json!({ "raw": "" })).expect("config");
        assert!(!c.chat_auto_compact && c.chat_compact_threshold.is_none());
        let c: Config =
            serde_json::from_value(json!({ "chatAutoCompact": true, "chatCompactThreshold": 70 }))
                .expect("config");
        assert!(c.chat_auto_compact && c.chat_compact_threshold == Some(70));
    }
}
