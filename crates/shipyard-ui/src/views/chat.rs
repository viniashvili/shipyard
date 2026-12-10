//! Chat tab: the chat list on the left and the thread with its composer on the right.
//! Streaming replies arrive as `Msg::Chat` from the app state.
//!
//! Pure state (`Thread`, list upserts, ordering, gating) is separate from the views so it is unit tested.
//! The small builders at the top (`btn`, `note`, `hint`, ...) are shared by the other chat views.

/// Route segment of the unsaved draft chat: nothing is created until its first message is sent.
pub const DRAFT_CHAT: &str = "new";

/// Width at or below which the chat list becomes a drawer.
const NARROW: f32 = 760.0;

const SUGGESTIONS: [&str; 3] = [
    "How is this project structured?",
    "Where is authentication handled?",
    "Add a dark-mode toggle",
];
const HINT_BUSY: &str = "Wait for the reply or press Stop";

mod state;
pub use state::*;
mod widgets;
pub(crate) use widgets::*;
mod proposal;
pub use proposal::*;

mod pane;
pub use pane::*;
mod tab;
pub use tab::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::ApiError;
    use crate::types::{ChatEvent, ChatMessage, ChatSummary, ProjectRow, Run, ToolUse};
    use serde_json::{Value, json};
    use std::collections::HashSet;

    fn chat(id: &str, updated: &str, streaming: bool) -> ChatSummary {
        serde_json::from_value(json!({
            "id": id, "title": id, "createdAt": "2026-01-01T00:00:00Z", "updatedAt": updated, "streaming": streaming
        }))
        .expect("chat")
    }

    fn msg(v: Value) -> ChatMessage {
        serde_json::from_value(v).expect("message")
    }

    fn user(id: &str, text: &str) -> ChatMessage {
        msg(json!({"kind": "user", "id": id, "ts": "t", "text": text}))
    }

    fn assistant(id: &str, text: &str) -> ChatMessage {
        msg(json!({"kind": "assistant", "id": id, "ts": "t", "text": text}))
    }

    fn proposal(id: &str) -> ChatMessage {
        msg(json!({"kind": "proposal", "id": id, "ts": "t",
            "proposal": {"id": id, "kind": "run", "prompt": "p", "status": "pending"}}))
    }

    fn project(id: &str) -> ProjectRow {
        ProjectRow {
            id: id.into(),
            name: id.into(),
            path: "/x".into(),
            added_at: "t".into(),
            exists: true,
        }
    }

    fn run(id: &str, project: &str) -> Run {
        serde_json::from_value(json!({
            "id": id, "projectId": project, "prompt": "x", "status": "running", "createdAt": "a", "updatedAt": "b",
            "baseBranch": "main", "baseCommit": "c", "branch": "b", "worktree": "w", "artifactsDir": "d"
        }))
        .expect("run")
    }

    #[test]
    fn chats_stay_newest_first_and_upsert_replaces() {
        let mut l = vec![chat("a", "2026-01-02", false)];
        upsert_chat(&mut l, chat("b", "2026-01-03", false));
        upsert_chat(&mut l, chat("a", "2026-01-04", true));
        assert_eq!(
            l.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(l.len(), 2);
        assert!(l[0].streaming);
    }

    #[test]
    fn list_events_track_busy_chats() {
        let (mut l, mut busy) = (Vec::new(), HashSet::new());
        apply_list_event(
            &mut l,
            &mut busy,
            "a",
            &ChatEvent::Start {
                message_id: "m".into(),
            },
        );
        assert!(busy.contains("a"));
        apply_list_event(
            &mut l,
            &mut busy,
            "a",
            &ChatEvent::Chat {
                chat: chat("a", "2026-01-02", false),
            },
        );
        assert!(busy.is_empty());
        assert_eq!(l.len(), 1);
        apply_list_event(
            &mut l,
            &mut busy,
            "a",
            &ChatEvent::Chat {
                chat: chat("a", "2026-01-03", true),
            },
        );
        assert!(busy.contains("a"));
        apply_list_event(
            &mut l,
            &mut busy,
            "a",
            &ChatEvent::Done {
                message_id: "m".into(),
                stopped: false,
                error: None,
            },
        );
        assert!(busy.is_empty());
    }

    #[test]
    fn draft_route_selects_nothing() {
        assert_eq!(selected_chat(None), None);
        assert_eq!(selected_chat(Some("new")), None);
        assert_eq!(selected_chat(Some("c1")).as_deref(), Some("c1"));
    }

    #[test]
    fn new_chat_goes_to_the_latest_run_project_else_the_first() {
        let projects = [project("p1"), project("p2")];
        assert_eq!(new_chat_path(&[], &[], None), None);
        assert_eq!(
            new_chat_path(&projects, &[], None).as_deref(),
            Some("/projects/p1/chat/new")
        );
        let runs = [run("r1", "gone"), run("r2", "p2")];
        assert_eq!(
            new_chat_path(&projects, &runs, None).as_deref(),
            Some("/projects/p2/chat/new")
        );
        assert_eq!(
            new_chat_path(&projects, &runs, Some("p1")).as_deref(),
            Some("/projects/p1/chat/new")
        );
    }

    #[test]
    fn proposals_follow_their_assistant_reply() {
        let ms = [
            user("u", "hi"),
            proposal("p1"),
            assistant("a", "ok"),
            proposal("p2"),
            user("u2", "x"),
            proposal("p3"),
        ];
        assert_eq!(in_turn_order(&ms), [0, 2, 1, 3, 4, 5]);
    }

    #[test]
    fn retry_finds_the_user_message_before_an_error() {
        let ms = [
            user("u", "first"),
            assistant("a", "x"),
            user("u2", "second"),
            msg(json!({"kind":"error","id":"e","ts":"t","text":"boom"})),
        ];
        assert_eq!(last_user_before(&ms, 3), Some("second"));
        assert_eq!(last_user_before(&ms, 0), None);
        assert!(is_compact_error("Compact failed") && is_compact_error("Auto-compact failed"));
        assert!(!is_compact_error("boom"));
    }

    #[test]
    fn tool_labels_read_as_actions() {
        assert_eq!(tool_label("mcp__shipyard__propose_run"), "Proposed a run");
        assert_eq!(tool_label("mcp__other__thing"), "thing");
        assert_eq!(tool_label("Read"), "Read");
        let one = [ToolUse {
            name: "Read".into(),
            arg: "a.rs".into(),
        }];
        assert_eq!(tool_group_label(&one), "Read: a.rs");
        let many = [
            ToolUse {
                name: "Read".into(),
                arg: "a".into(),
            },
            ToolUse {
                name: "Grep".into(),
                arg: "b".into(),
            },
            ToolUse {
                name: "Read".into(),
                arg: "c".into(),
            },
        ];
        assert_eq!(tool_group_label(&many), "Read 2 · Grep 1");
        assert_eq!(shorten("abcdef", 3), "abc…");
        assert_eq!(shorten("abc", 3), "abc");
    }

    #[test]
    fn streaming_builds_a_draft_that_the_reply_replaces() {
        let mut t = Thread::default();
        t.pending.push("hello".into());
        t.apply(&ChatEvent::Message {
            message: user("u", "hello"),
        });
        assert!(t.pending.is_empty());
        t.apply(&ChatEvent::Start {
            message_id: "m".into(),
        });
        assert!(t.streaming && t.shows_waiting_line());
        t.apply(&ChatEvent::Text {
            message_id: "m".into(),
            delta: "Hel".into(),
        });
        t.apply(&ChatEvent::Text {
            message_id: "m".into(),
            delta: "lo".into(),
        });
        t.apply(&ChatEvent::Tool {
            message_id: "m".into(),
            name: "Read".into(),
            arg: "a".into(),
        });
        let d = t.draft.clone().expect("draft");
        assert_eq!((d.text.as_str(), d.tools.len()), ("Hello", 1));
        assert!(!t.shows_waiting_line());
        t.apply(&ChatEvent::Message {
            message: assistant("m", "Hello"),
        });
        assert!(t.draft.is_none() && t.streaming);
        t.apply(&ChatEvent::Done {
            message_id: "m".into(),
            stopped: false,
            error: None,
        });
        assert!(!t.streaming && !t.stopping);
        assert_eq!(t.messages.len(), 2);
    }

    #[test]
    fn text_without_start_still_makes_a_draft_and_message_upserts() {
        let mut t = Thread::default();
        t.apply(&ChatEvent::Text {
            message_id: "m".into(),
            delta: "x".into(),
        });
        assert_eq!(t.draft.as_ref().map(|d| d.id.as_str()), Some("m"));
        t.apply(&ChatEvent::Message {
            message: assistant("m", "a"),
        });
        t.apply(&ChatEvent::Message {
            message: assistant("m", "b"),
        });
        assert_eq!(t.messages.len(), 1);
        assert!(!t.is_empty(true) && Thread::default().is_empty(true));
        assert!(!Thread::default().is_empty(false));
    }

    #[test]
    fn sends_are_gated_on_text_and_busy_state() {
        assert_eq!(send_gate("  ", false, false), Err(ChatError::Empty));
        assert_eq!(send_gate("hi", true, false), Err(ChatError::Busy));
        assert_eq!(send_gate("hi", false, true), Err(ChatError::Busy));
        assert_eq!(send_gate("hi", false, false), Ok(()));
        assert!(is_busy_conflict(&ApiError {
            message: "x".into(),
            code: Some("CONFLICT".into())
        }));
        assert!(is_busy_conflict(&ApiError::new(
            "a reply is already streaming"
        )));
        assert!(!is_busy_conflict(&ApiError::new("boom")));
    }

    #[test]
    fn dirty_message_keeps_only_the_file_list() {
        assert_eq!(
            dirty_files("The run only sees committed files: a.rs, b.rs"),
            "a.rs, b.rs"
        );
        assert_eq!(dirty_files("other"), "other");
    }
}
