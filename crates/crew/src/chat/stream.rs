//! Parsing of the CLI's stream-json output. Pure: no session state.

use std::path::Path;

use serde_json::Value;

use crate::claude::describe_tool;

/// Context window assumed when the model string says nothing else.
pub const DEFAULT_CONTEXT_WINDOW: u64 = 200_000;

/// One thing the UI or the session cares about in a stream-json line.
#[derive(Debug, PartialEq)]
pub enum StreamItem {
    TextStart,
    Text(String),
    Tool {
        name: String,
        arg: String,
    },
    Init,
    Result {
        is_error: bool,
        text: String,
        subtype: String,
    },
    /// Tokens in the context: input + cache creation + cache read (output excluded).
    Usage(u64),
    CompactBoundary,
}

/// Context tokens of a `usage` object. Missing fields count as 0; None if it is not an object.
pub fn usage_tokens(usage: &Value) -> Option<u64> {
    usage.as_object()?;
    let n = |k: &str| usage.get(k).and_then(Value::as_u64).unwrap_or(0);
    Some(
        n("input_tokens")
            .saturating_add(n("cache_creation_input_tokens"))
            .saturating_add(n("cache_read_input_tokens")),
    )
}

/// Context window of the configured model string: `[1m]` models get 1M, everything else the default.
pub fn context_window(model: &str) -> u64 {
    if model.to_lowercase().contains("[1m]") {
        1_000_000
    } else {
        DEFAULT_CONTEXT_WINDOW
    }
}

/// Interpret one stream-json line. Sub-agent output (parent_tool_use_id set) is ignored.
pub fn parse_line(line: &str, cwd: &Path) -> Vec<StreamItem> {
    let Ok(ev) = serde_json::from_str::<Value>(line) else {
        return vec![];
    };
    let top_level = ev.get("parent_tool_use_id").is_none_or(Value::is_null);
    match ev.get("type").and_then(Value::as_str) {
        Some("stream_event") if top_level => {
            let e = &ev["event"];
            match e.get("type").and_then(Value::as_str) {
                Some("content_block_start")
                    if e.pointer("/content_block/type").and_then(Value::as_str) == Some("text") =>
                {
                    vec![StreamItem::TextStart]
                }
                Some("content_block_delta")
                    if e.pointer("/delta/type").and_then(Value::as_str) == Some("text_delta") =>
                {
                    let t = e
                        .pointer("/delta/text")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    if t.is_empty() {
                        vec![]
                    } else {
                        vec![StreamItem::Text(t.to_string())]
                    }
                }
                _ => vec![],
            }
        }
        Some("assistant") if top_level => {
            let mut items: Vec<StreamItem> = ev
                .pointer("/message/content")
                .and_then(Value::as_array)
                .map(|blocks| {
                    blocks
                        .iter()
                        .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_use"))
                        .map(|b| {
                            let name = b.get("name").and_then(Value::as_str).unwrap_or_default();
                            let described =
                                describe_tool(name, b.get("input").unwrap_or(&Value::Null), cwd);
                            match described.split_once(": ") {
                                Some((n, arg)) => StreamItem::Tool {
                                    name: n.to_string(),
                                    arg: arg.to_string(),
                                },
                                None => StreamItem::Tool {
                                    name: described,
                                    arg: String::new(),
                                },
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            if let Some(n) = ev.pointer("/message/usage").and_then(usage_tokens) {
                items.push(StreamItem::Usage(n));
            }
            items
        }
        Some("system") if ev.get("subtype").and_then(Value::as_str) == Some("init") => {
            vec![StreamItem::Init]
        }
        Some("system")
            if top_level
                && ev.get("subtype").and_then(Value::as_str) == Some("compact_boundary") =>
        {
            vec![StreamItem::CompactBoundary]
        }
        Some("result") => {
            let subtype = ev
                .get("subtype")
                .and_then(Value::as_str)
                .unwrap_or("error")
                .to_string();
            let is_error =
                ev.get("is_error").and_then(Value::as_bool) == Some(true) || subtype != "success";
            // Only a fallback: a result sums every API call of the turn.
            let mut items: Vec<StreamItem> = ev
                .get("usage")
                .and_then(usage_tokens)
                .filter(|n| *n > 0)
                .map(StreamItem::Usage)
                .into_iter()
                .collect();
            items.push(StreamItem::Result {
                is_error,
                text: ev
                    .get("result")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                subtype,
            });
            items
        }
        _ => vec![],
    }
}
