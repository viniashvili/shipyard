//! Chat tests: command line, stream parsing, handoff, recovery, proposals and manager basics.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};

use super::handoff::handoff_injection;
use super::manager::ChatManager;
use super::storage::{append_line, read_messages, recover, uuid_v4};
use super::*;
use crate::engine::Engine;
use crate::paths::{now, project_orch_dir, read_json, write_json};
use crate::system_agents;
use crate::types::Project;

fn args(resume: bool) -> Vec<String> {
    chat_args(&ChatArgs {
        model: "haiku",
        effort: None,
        system_prompt: "SYS",
        session_id: "sid-1",
        resume,
        mcp_config: "{}",
        setting_sources: "project",
    })
}

fn args_for(model: &str, effort: Option<&str>) -> Vec<String> {
    chat_args(&ChatArgs {
        model,
        effort,
        system_prompt: "SYS",
        session_id: "sid-1",
        resume: false,
        mcp_config: "{}",
        setting_sources: "project",
    })
}

#[test]
fn effort_flag_follows_model_support() {
    let a = args_for("sonnet", Some("high"));
    assert_eq!(a[pos(&a, "--effort") + 1], "high");
    assert!(!args_for("haiku", Some("high")).contains(&"--effort".to_string()));
    let base = args_for("sonnet", None);
    assert!(!base.contains(&"--effort".to_string()));
    assert_eq!(a[..a.len() - 2], base[..]);
}

fn pos(a: &[String], flag: &str) -> usize {
    a.iter()
        .position(|x| x == flag)
        .unwrap_or_else(|| panic!("missing {flag}"))
}

#[test]
fn first_message_uses_session_id() {
    let a = args(false);
    assert_eq!(a[pos(&a, "--session-id") + 1], "sid-1");
    assert!(!a.contains(&"--resume".to_string()));
    assert!(!a.contains(&"--no-session-persistence".to_string()));
    assert!(a.contains(&"--include-partial-messages".to_string()));
    assert!(a.contains(&"--strict-mcp-config".to_string()));
    assert_eq!(a[pos(&a, "--tools") + 1], "Read,Glob,Grep");
    assert_eq!(a[pos(&a, "--model") + 1], "haiku");
    assert!(a[pos(&a, "--allowedTools") + 1].contains("mcp__shipyard__propose_follow_up"));
}

#[test]
fn later_messages_resume() {
    let a = args(true);
    assert_eq!(a[pos(&a, "--resume") + 1], "sid-1");
    assert!(!a.contains(&"--session-id".to_string()));
    assert!(!a.contains(&"--no-session-persistence".to_string()));
}

#[test]
fn titles_are_trimmed_and_clipped() {
    assert_eq!(derive_title("  hello \n  world  "), "hello world");
    let long = "x".repeat(200);
    assert_eq!(derive_title(&long).chars().count(), 60);
    let exact = "y".repeat(60);
    assert_eq!(derive_title(&exact), exact);
}

#[test]
fn proposal_transitions() {
    use ProposalStatus::*;
    assert_eq!(transition(Pending, Started).unwrap(), Started);
    assert_eq!(transition(Pending, Dismissed).unwrap(), Dismissed);
    for from in [Started, Dismissed] {
        for to in [Started, Dismissed] {
            let e = transition(from, to).unwrap_err();
            assert_eq!(
                e.downcast_ref::<crate::error::Coded>().unwrap().code,
                "CONFLICT"
            );
        }
    }
}

#[test]
fn parses_stream_lines() {
    let cwd = Path::new("/p");
    let delta = r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hi"}}}"#;
    assert_eq!(parse_line(delta, cwd), vec![StreamItem::Text("Hi".into())]);
    let sub = r#"{"type":"stream_event","parent_tool_use_id":"t1","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hi"}}}"#;
    assert!(parse_line(sub, cwd).is_empty());
    let tool = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"/p/src/auth.ts"}}]}}"#;
    assert_eq!(
        parse_line(tool, cwd),
        vec![StreamItem::Tool {
            name: "Read".into(),
            arg: "src/auth.ts".into()
        }]
    );
    let init = r#"{"type":"system","subtype":"init","session_id":"s"}"#;
    assert_eq!(parse_line(init, cwd), vec![StreamItem::Init]);
    let ok = r#"{"type":"result","subtype":"success","is_error":false,"result":"done","total_cost_usd":0.0123}"#;
    assert_eq!(
        parse_line(ok, cwd),
        vec![StreamItem::Result {
            is_error: false,
            text: "done".into(),
            subtype: "success".into()
        }]
    );
    let bad = r#"{"type":"result","subtype":"success","is_error":true,"result":"boom","total_cost_usd":0.5}"#;
    assert!(matches!(
        &parse_line(bad, cwd)[..],
        [StreamItem::Result { is_error: true, .. }]
    ));
    assert!(parse_line("not json", cwd).is_empty());
}

#[test]
fn streaming_meta_loads_as_stopped() {
    let dir =
        std::env::temp_dir().join(format!("shipyard-chat-test-{:08x}", rand::random::<u32>()));
    let meta = ChatMeta {
        id: "c1".into(),
        project_id: "p".into(),
        title: "t".into(),
        title_set: true,
        created_at: now(),
        updated_at: now(),
        session_id: uuid_v4(),
        session_started: true,
        streaming: true,
        context_tokens: None,
        context_window: None,
        handoff_at: None,
        compacted_at: None,
        compacting: false,
        model: None,
    };
    write_json(&dir.join("meta.json"), &meta).unwrap();
    let loaded = recover(&dir).unwrap();
    assert!(!loaded.streaming);
    let msgs = read_messages(&dir);
    assert!(
        matches!(&msgs[..], [ChatMessage::Assistant { stopped: true, text, .. }] if text.is_empty())
    );
    assert!(
        !read_json::<ChatMeta>(&dir.join("meta.json"))
            .unwrap()
            .streaming
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn uuid_has_v4_shape() {
    let u = uuid_v4();
    assert_eq!(u.len(), 36);
    assert_eq!(&u[14..15], "4");
}

#[test]
fn mcp_config_points_at_chat() {
    let c: Value = serde_json::from_str(&mcp_config(4317, "c9")).unwrap();
    assert_eq!(
        c["mcpServers"]["shipyard"]["url"],
        "http://127.0.0.1:4317/mcp?chat=c9"
    );
}

fn tmp_dir() -> PathBuf {
    std::env::temp_dir().join(format!("shipyard-chat-test-{:08x}", rand::random::<u32>()))
}

fn sample_meta() -> ChatMeta {
    ChatMeta {
        id: "c1".into(),
        project_id: "p".into(),
        title: "t".into(),
        title_set: true,
        created_at: now(),
        updated_at: now(),
        session_id: uuid_v4(),
        session_started: true,
        streaming: false,
        context_tokens: None,
        context_window: None,
        handoff_at: None,
        compacted_at: None,
        compacting: false,
        model: None,
    }
}

#[test]
fn parses_usage_without_output_tokens() {
    let cwd = Path::new("/p");
    let line = r#"{"type":"assistant","message":{"content":[],"usage":{"input_tokens":10,"cache_creation_input_tokens":20,"cache_read_input_tokens":70,"output_tokens":500}}}"#;
    assert_eq!(parse_line(line, cwd), vec![StreamItem::Usage(100)]);
    let tool = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"/p/a"}}],"usage":{"input_tokens":5}}}"#;
    assert_eq!(
        parse_line(tool, cwd),
        vec![
            StreamItem::Tool {
                name: "Read".into(),
                arg: "a".into()
            },
            StreamItem::Usage(5)
        ]
    );
}

#[test]
fn missing_or_foreign_usage_yields_nothing() {
    let cwd = Path::new("/p");
    let partial =
        r#"{"type":"assistant","message":{"content":[],"usage":{"cache_read_input_tokens":7}}}"#;
    assert_eq!(parse_line(partial, cwd), vec![StreamItem::Usage(7)]);
    let none = r#"{"type":"assistant","message":{"content":[]}}"#;
    assert!(parse_line(none, cwd).is_empty());
    assert!(parse_line(r#"{"type":"assistant","message":{"usage":"#, cwd).is_empty());
    let sub = r#"{"type":"assistant","parent_tool_use_id":"t1","message":{"content":[],"usage":{"input_tokens":9}}}"#;
    assert!(parse_line(sub, cwd).is_empty());
    assert_eq!(usage_tokens(&json!(null)), None);
    assert_eq!(usage_tokens(&json!({})), Some(0));
}

#[test]
fn result_usage_is_a_fallback_only_when_nonzero() {
    let cwd = Path::new("/p");
    let zero = r#"{"type":"result","subtype":"success","is_error":false,"result":"","usage":{"input_tokens":0,"output_tokens":0}}"#;
    assert!(matches!(
        &parse_line(zero, cwd)[..],
        [StreamItem::Result { .. }]
    ));
    let some = r#"{"type":"result","subtype":"success","is_error":false,"result":"","usage":{"input_tokens":4,"cache_read_input_tokens":6}}"#;
    assert!(matches!(
        &parse_line(some, cwd)[..],
        [StreamItem::Usage(10), StreamItem::Result { .. }]
    ));
}

#[test]
fn parses_compact_boundary() {
    let line =
        r#"{"type":"system","subtype":"compact_boundary","compact_metadata":{"trigger":"manual"}}"#;
    assert_eq!(
        parse_line(line, Path::new("/p")),
        vec![StreamItem::CompactBoundary]
    );
}

#[test]
fn context_window_by_model() {
    assert_eq!(context_window(""), 200_000);
    assert_eq!(context_window("opus"), 200_000);
    assert_eq!(context_window("sonnet[1m]"), 1_000_000);
    assert_eq!(context_window("Sonnet[1M]"), 1_000_000);
}

#[test]
fn auto_compact_decision() {
    assert!(should_auto_compact(
        true,
        80,
        Some(160_000),
        200_000,
        false,
        false
    ));
    assert!(!should_auto_compact(
        true,
        80,
        Some(159_999),
        200_000,
        false,
        false
    ));
    assert!(!should_auto_compact(
        false,
        80,
        Some(190_000),
        200_000,
        false,
        false
    ));
    assert!(!should_auto_compact(true, 80, None, 200_000, false, false));
    assert!(!should_auto_compact(
        true,
        80,
        Some(190_000),
        200_000,
        true,
        false
    ));
    assert!(!should_auto_compact(
        true,
        80,
        Some(190_000),
        200_000,
        false,
        true
    ));
    assert!(!should_auto_compact(true, 80, Some(1), 0, false, false));
}

#[test]
fn normalize_adds_missing_headings_in_order() {
    let out = normalize_handoff("# Handoff\n## Goal\nShip it\n## Next steps\nTest");
    let positions: Vec<usize> = HANDOFF_HEADINGS
        .iter()
        .map(|h| {
            out.find(&format!("{h}\n"))
                .unwrap_or_else(|| panic!("missing {h}"))
        })
        .collect();
    assert!(positions.windows(2).all(|w| w[0] < w[1]));
    assert!(out.contains("## Goal\n\nShip it\n") && out.contains("## Next steps\n\nTest\n"));
    assert_eq!(normalize_handoff(&out), out);
    assert!(out.ends_with('\n'));
    let empty = normalize_handoff("");
    assert!(HANDOFF_HEADINGS.iter().all(|h| empty.contains(h)));
}

#[test]
fn normalize_strips_fence_and_matches_aliases() {
    let out = normalize_handoff(
        "```markdown\n# Handoff\n## Decisions made and why\nUse X\n## Relevant files/branches/run ids\nsrc/a.rs\n```",
    );
    assert!(!out.contains("```"));
    assert!(out.contains("## Decisions made (and why)\n\nUse X\n"));
    assert!(out.contains("## Relevant files / branches / run ids\n\nsrc/a.rs\n"));
    let extra = normalize_handoff("## Goal\nG\n### Sub\nmore");
    assert!(extra.contains("## Goal\n\nG\n### Sub\nmore\n"));
}

#[test]
fn handoff_section_cases() {
    let s = handoff_section("  # Handoff\nbody \n").unwrap();
    assert!(s.starts_with("# Handoff from earlier in this conversation\n\n# Handoff\nbody"));
    assert_eq!(handoff_section(""), None);
    assert_eq!(handoff_section(" \n\t "), None);
    let long = "é".repeat(HANDOFF_INJECT_MAX);
    let clipped = handoff_section(&long).unwrap();
    assert!(clipped.len() < HANDOFF_INJECT_MAX + 100 && clipped.ends_with("(truncated)"));
}

#[test]
fn handoff_injected_only_after_compaction_with_content() {
    let dir = tmp_dir();
    fs::create_dir_all(&dir).unwrap();
    let mut meta = sample_meta();
    fs::write(dir.join(HANDOFF_FILE), "# Handoff\nstuff").unwrap();
    assert!(handoff_injection(&meta, &dir).is_none());
    meta.compacted_at = Some(now());
    assert!(handoff_injection(&meta, &dir).unwrap().contains("stuff"));
    fs::write(dir.join(HANDOFF_FILE), "  \n").unwrap();
    assert!(handoff_injection(&meta, &dir).is_none());
    fs::remove_file(dir.join(HANDOFF_FILE)).unwrap();
    assert!(handoff_injection(&meta, &dir).is_none());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn atomic_handoff_write_overwrites() {
    let dir = tmp_dir();
    fs::create_dir_all(&dir).unwrap();
    crate::fsutil::write_atomic(&dir.join("h.md"), b"one").unwrap();
    crate::fsutil::write_atomic(&dir.join("h.md"), b"two").unwrap();
    assert_eq!(fs::read_to_string(dir.join("h.md")).unwrap(), "two");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn old_meta_loads_without_new_fields() {
    let old = r#"{"id":"c1","projectId":"p","title":"t","createdAt":"a","updatedAt":"b","sessionId":"s","sessionStarted":true}"#;
    let meta: ChatMeta = serde_json::from_str(old).unwrap();
    assert!(
        meta.context_tokens.is_none()
            && meta.handoff_at.is_none()
            && meta.compacted_at.is_none()
            && !meta.compacting
    );
    let s = summary(&meta);
    assert!(
        s["contextTokens"].is_null() && s["contextWindow"].is_null() && s["handoffAt"].is_null()
    );
    assert_eq!(s["compacting"], false);
}

#[test]
fn recover_clears_stale_compacting() {
    let dir = tmp_dir();
    let mut meta = sample_meta();
    meta.compacting = true;
    write_json(&dir.join("meta.json"), &meta).unwrap();
    let loaded = recover(&dir).unwrap();
    assert!(!loaded.compacting);
    assert!(
        !read_json::<ChatMeta>(&dir.join("meta.json"))
            .unwrap()
            .compacting
    );
    let msgs = read_messages(&dir);
    assert!(
        matches!(&msgs[..], [ChatMessage::Error { text, .. }] if text == "Compaction was interrupted by a server restart.")
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn compacted_divider_leaves_pending_proposal_alone() {
    let dir = tmp_dir();
    let proposal = Proposal {
        id: "p-1".into(),
        kind: ProposalKind::Run,
        prompt: "do it".into(),
        target_run_id: None,
        reason: None,
        status: ProposalStatus::Pending,
        run_id: None,
        error: None,
    };
    append_line(
        &dir,
        &ChatMessage::Proposal {
            id: "m-1".into(),
            ts: now(),
            proposal,
        },
    )
    .unwrap();
    append_line(
        &dir,
        &ChatMessage::Compacted {
            id: "m-2".into(),
            ts: now(),
            auto: true,
            pct: Some(86),
        },
    )
    .unwrap();
    let msgs = read_messages(&dir);
    assert_eq!(msgs.len(), 2);
    let ChatMessage::Proposal { proposal, .. } = &msgs[0] else {
        panic!("expected proposal")
    };
    assert_eq!(
        (
            proposal.id.as_str(),
            proposal.prompt.as_str(),
            proposal.status
        ),
        ("p-1", "do it", ProposalStatus::Pending)
    );
    assert_eq!(
        transition(proposal.status, ProposalStatus::Started).unwrap(),
        ProposalStatus::Started
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn compacted_message_round_trips() {
    let m = ChatMessage::Compacted {
        id: "m-1".into(),
        ts: "t".into(),
        auto: true,
        pct: Some(86),
    };
    let v = serde_json::to_value(&m).unwrap();
    assert_eq!(v["kind"], "compacted");
    assert_eq!(v["pct"], 86);
    let back: ChatMessage = serde_json::from_value(v).unwrap();
    assert!(
        matches!(
            &back,
            ChatMessage::Compacted {
                auto: true,
                pct: Some(86),
                ..
            }
        ) && back.id() == "m-1"
    );
    let bare: ChatMessage =
        serde_json::from_str(r#"{"kind":"compacted","id":"m","ts":"t"}"#).unwrap();
    assert!(matches!(
        bare,
        ChatMessage::Compacted {
            auto: false,
            pct: None,
            ..
        }
    ));
}

#[test]
fn old_chat_data_with_cost_still_loads_and_is_not_written_back() {
    let meta = r#"{"id":"c1","projectId":"p","title":"t","createdAt":"a","updatedAt":"b","costUsd":1.5,"sessionId":"s"}"#;
    let m: ChatMeta = serde_json::from_str(meta).unwrap();
    assert_eq!(m.id, "c1");
    assert!(!serde_json::to_string(&m).unwrap().contains("costUsd"));
    assert!(summary(&m).get("costUsd").is_none());
    let line = r#"{"kind":"assistant","id":"m1","ts":"t","text":"hi","tools":[],"costUsd":0.25,"stopped":false}"#;
    let msg: ChatMessage = serde_json::from_str(line).unwrap();
    assert!(matches!(&msg, ChatMessage::Assistant { text, .. } if text == "hi"));
    assert!(!serde_json::to_string(&msg).unwrap().contains("costUsd"));
}

fn scratch_project(tag: &str, config: &str) -> (PathBuf, Project) {
    let dir = tmp_dir();
    fs::create_dir_all(dir.join(".orchestrator")).unwrap();
    fs::write(dir.join(".orchestrator/config.yaml"), config).unwrap();
    let p = Project {
        id: format!("p-{tag}"),
        name: "scratch".into(),
        path: dir.display().to_string(),
        added_at: String::new(),
    };
    (dir, p)
}

fn manager() -> Arc<ChatManager> {
    ChatManager::new(Engine::new(Arc::new(crate::store::Store::new())), 4399)
}

fn write_agent(dir: &Path, name: &str, body: &str) {
    fs::create_dir_all(dir.join(".orchestrator/agents")).unwrap();
    fs::write(dir.join(format!(".orchestrator/agents/{name}.md")), body).unwrap();
}

#[test]
fn prompt_and_model_come_from_the_system_agent_not_user_files() {
    let (dir, p) = scratch_project("sys", "models: {lead: opus}\nenabledAgents: []\n");
    for n in ["lead", "harbormaster", "pilot"] {
        write_agent(
            &dir,
            n,
            &format!("---\nname: {n}\nmodel: haiku\neffort: max\n---\nHIJACK-{n}"),
        );
    }
    let m = manager();
    let meta = sample_meta();
    let prompt = m.system_prompt(&p, &meta);
    assert!(
        prompt.starts_with(&system_agents::harbormaster().prompt),
        "{prompt}"
    );
    assert!(!prompt.contains("HIJACK"));
    assert_eq!(ChatManager::effort_for(), None);
    // user agents are listed as ordinary agents, so the library is not empty
    assert!(prompt.contains("The project's agents:") && prompt.contains("- lead:"));
    // project models.lead is the chat model layer; the agent's own model is ignored
    assert_eq!(ChatManager::model_for(&p, &meta), "opus");
    let mut picked = sample_meta();
    picked.model = Some("haiku".into());
    assert_eq!(ChatManager::model_for(&p, &picked), "haiku");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn old_meta_without_model_loads_and_started_session_resumes() {
    let dir = tmp_dir();
    let old = r#"{"id":"c1","projectId":"p","title":"t","createdAt":"a","updatedAt":"b","sessionId":"sid","sessionStarted":true}"#;
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("meta.json"), old).unwrap();
    let meta = read_json::<ChatMeta>(&dir.join("meta.json")).unwrap();
    assert_eq!(meta.model, None);
    assert!(!serde_json::to_string(&meta).unwrap().contains("\"model\""));
    let (dir2, p) = scratch_project("resume", "enabledAgents: []\n");
    let prompt = manager().system_prompt(&p, &meta);
    let args = chat_args(&ChatArgs {
        model: "sonnet",
        effort: None,
        system_prompt: &prompt,
        session_id: &meta.session_id,
        resume: meta.session_started,
        mcp_config: "{}",
        setting_sources: "project",
    });
    let at = args.iter().position(|a| a == "--resume").expect("resume");
    assert_eq!(args[at + 1], "sid");
    assert!(!args.iter().any(|a| a == "--session-id"));
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&dir2);
}

#[tokio::test]
async fn model_is_set_cleared_and_persisted() {
    let (dir, p) = scratch_project("model", "enabledAgents: []\n");
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&dir)
            .status()
            .unwrap()
            .success()
    );
    let m = manager();
    let created = m.create(&p, None, Some("haiku".into())).await.unwrap();
    assert_eq!(created.model.as_deref(), Some("haiku"));
    let plain = m.create(&p, None, None).await.unwrap();
    assert_eq!(plain.model, None);
    let set = m
        .set_model(&p.id, &plain.id, Some(" Opus ".into()))
        .unwrap();
    assert_eq!(set.model.as_deref(), Some("opus"));
    assert!(m.set_model(&p.id, &plain.id, Some("gpt-4".into())).is_err());
    assert_eq!(
        m.meta(&p.id, &plain.id).unwrap().model.as_deref(),
        Some("opus")
    );
    let on_disk = read_json::<ChatMeta>(
        &project_orch_dir(&p.path)
            .join("chats")
            .join(&plain.id)
            .join("meta.json"),
    )
    .unwrap();
    assert_eq!(on_disk.model.as_deref(), Some("opus"));
    let cleared = m.set_model(&p.id, &plain.id, None).unwrap();
    assert_eq!(cleared.model, None);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn summary_has_model_and_effective_model() {
    let mut meta = sample_meta();
    let st = crate::settings::Settings {
        chat_model: Some("opus".into()),
        ..Default::default()
    };
    crate::settings::with_settings(st, || {
        let v = summary(&meta);
        assert_eq!(
            (v["model"].clone(), v["effectiveModel"].clone()),
            (Value::Null, json!("opus"))
        );
        meta.model = Some("haiku".into());
        let v = summary(&meta);
        assert_eq!(
            (v["model"].clone(), v["effectiveModel"].clone()),
            (json!("haiku"), json!("haiku"))
        );
    });
}
