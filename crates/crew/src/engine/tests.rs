//! Engine unit tests.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use indexmap::IndexMap;
use serde_json::{Value, json};

use super::guards::write_guard;
use super::prompts::*;
use super::worktree::node_module_dirs;
use super::*;
use crate::briefs;
use crate::lessons::Lessons;

fn agent(name: &str, tools: &[&str]) -> AgentDef {
    AgentDef {
        name: name.into(),
        description: format!("{name} role"),
        model: None,
        effort: None,
        tools: tools.iter().map(|s| s.to_string()).collect(),
        skills: vec![],
        group: None,
        prompt: format!("You are {name}."),
        source: Layer::Builtin,
        path: String::new(),
        overrides: vec![],
    }
}

fn run() -> Run {
    serde_json::from_value(json!({
        "id": "r1", "projectId": "p", "prompt": "Add a button", "status": "completed", "createdAt": "", "updatedAt": "",
        "baseBranch": "main", "baseCommit": "abc", "branch": "shipyard/r1/main", "worktree": "/w", "artifactsDir": "/a"
    }))
    .unwrap()
}

fn follow_up(n: u32, message: &str) -> FollowUp {
    FollowUp {
        n,
        message: message.into(),
        created_at: String::new(),
        start_commit: String::new(),
        delivered: false,
    }
}

#[test]
fn follow_ups_wait_for_a_stopped_run() {
    assert!(follow_up_allowed(RunStatus::Running, false).is_err());
    assert!(follow_up_allowed(RunStatus::Queued, false).is_err());
    assert!(follow_up_allowed(RunStatus::Completed, true).is_err());
    for s in [
        RunStatus::Completed,
        RunStatus::Failed,
        RunStatus::Cancelled,
        RunStatus::Interrupted,
        RunStatus::AwaitingApproval,
    ] {
        assert!(follow_up_allowed(s, false).is_ok(), "{s:?}");
    }
}

#[test]
fn session_tools_include_every_agents_tools_once() {
    let mut agents = IndexMap::new();
    agents.insert("eng".into(), agent("eng", &["Read", "Edit", "Write"]));
    agents.insert("web".into(), agent("web", &["Edit", "WebFetch"]));
    assert_eq!(
        session_tools(&agents, &[], &IndexMap::new()),
        [
            "Agent", "Read", "Glob", "Grep", "Bash", "Edit", "Write", "WebFetch"
        ]
    );
}

#[test]
fn skill_tool_follows_the_agents_skills() {
    let mut agents = IndexMap::new();
    agents.insert("eng".into(), agent("eng", &["Skill", "Edit"]));
    let none = IndexMap::new();
    let have = ["brand".to_string()];
    assert_eq!(
        agent_tools(&agents["eng"], &have, &none),
        ["Edit"],
        "no skills: a stored Skill is dropped"
    );
    let attached: IndexMap<String, Vec<String>> = [(
        "eng".to_string(),
        vec!["brand".to_string(), "missing".to_string()],
    )]
    .into_iter()
    .collect();
    assert_eq!(
        agent_tools(&agents["eng"], &have, &attached),
        ["Edit", "Skill"]
    );
    assert_eq!(
        agent_tools(&agents["eng"], &[], &attached),
        ["Edit"],
        "attached but not installed"
    );
    assert!(session_tools(&agents, &have, &attached).contains(&"Skill".to_string()));
    agents["eng"].skills = vec![AgentSkill {
        name: "brand".into(),
        source: None,
    }];
    assert_eq!(agent_tools(&agents["eng"], &have, &none), ["Edit", "Skill"]);
}

#[test]
fn agents_json_carries_prompt_context_tools_and_model() {
    let mut agents = IndexMap::new();
    agents.insert("eng".into(), agent("eng", &["Edit"]));
    let models = HashMap::from([("eng".to_string(), "opus".to_string())]);
    let none = briefs::Briefs::default();
    let v = agents_json(
        &agents,
        &models,
        "# Where you work",
        &Lessons::default(),
        &none,
        &[],
        &IndexMap::new(),
    );
    assert_eq!(v["eng"]["description"], "eng role");
    assert_eq!(v["eng"]["prompt"], "You are eng.\n\n# Where you work");
    let learned = Lessons {
        agents: [("eng".to_string(), vec!["Use pnpm".to_string()])]
            .into_iter()
            .collect(),
        ..Default::default()
    };
    let v = agents_json(
        &agents,
        &models,
        "# Where you work",
        &learned,
        &none,
        &[],
        &IndexMap::new(),
    );
    assert_eq!(
        v["eng"]["prompt"],
        "You are eng.\n\n# Where you work\n\n# Your lessons in this project (from earlier runs; follow them)\n- Use pnpm"
    );
    assert!(v["eng"].get("skills").is_none());
    // Its brief comes before its lessons; its skills the project has are preloaded, missing ones aren't.
    let briefed = briefs::Briefs {
        agents: [("eng".to_string(), "- Owns src/api".to_string())]
            .into_iter()
            .collect(),
    };
    let mut with_skills = agents.clone();
    with_skills["eng"].skills = vec![
        AgentSkill {
            name: "add-endpoint".into(),
            source: None,
        },
        AgentSkill {
            name: "absent".into(),
            source: None,
        },
    ];
    let v = agents_json(
        &with_skills,
        &models,
        "# Where you work",
        &learned,
        &briefed,
        &["add-endpoint".to_string(), "other".to_string()],
        &IndexMap::new(),
    );
    assert!(v["eng"]["prompt"].as_str().unwrap().contains(
        "# Where you work\n\n# Your part in this project\n- Owns src/api\n\n# Your lessons"
    ));
    assert_eq!(v["eng"]["skills"], json!(["add-endpoint"]));
    // The project can give it more skills (each once), without touching its file.
    let attached: IndexMap<String, Vec<String>> = [(
        "eng".to_string(),
        vec![
            "other".to_string(),
            "add-endpoint".to_string(),
            "absent".to_string(),
        ],
    )]
    .into_iter()
    .collect();
    let v = agents_json(
        &with_skills,
        &models,
        "# Where you work",
        &learned,
        &briefed,
        &["add-endpoint".to_string(), "other".to_string()],
        &attached,
    );
    assert_eq!(v["eng"]["skills"], json!(["add-endpoint", "other"]));
    assert_eq!(v["eng"]["tools"], json!(["Edit", "Skill"]));
    assert_eq!(v["eng"]["model"], "opus");
    assert!(v["eng"].get("effort").is_none());
}

#[test]
fn first_prompt_tells_a_restarted_session_everything() {
    let mut r = run();
    assert_eq!(first_prompt(&r, false), "# Task\nAdd a button");
    r.follow_ups = vec![follow_up(1, "make it blue"), follow_up(2, "and round")];
    let p = first_prompt(&r, true);
    assert!(p.contains("1. make it blue\n2. and round"), "{p}");
    assert!(p.contains("already committed on this branch"), "{p}");
}

#[test]
fn resume_prompt_and_label_follow_the_pending_messages() {
    assert!(resume_prompt(&[]).starts_with("You were stopped"));
    assert_eq!(resume_label(&[]), "Resume");
    let one = [follow_up(3, "make it blue")];
    assert_eq!(resume_prompt(&one), "Message from the user:\nmake it blue");
    assert_eq!(resume_label(&one), "Follow-up 3");
    let two = [follow_up(1, "a"), follow_up(2, "b")];
    assert_eq!(
        resume_prompt(&two),
        "Messages from the user, oldest first:\n- a\n- b"
    );
}

#[test]
fn agents_are_listed_by_group_in_library_order() {
    let mut agents = IndexMap::new();
    for (n, g) in [
        ("cto", Some("C-level")),
        ("helper", None),
        ("engineer", Some("Engineering")),
        ("tester", Some("Quality")),
        ("frontend", Some("Engineering")),
    ] {
        let mut a = agent(n, &[]);
        a.group = g.map(String::from);
        agents.insert(n.to_string(), a);
    }
    assert_eq!(
        agent_list(&agents, &[], &IndexMap::new()),
        "## Engineering\n- engineer: engineer role\n- frontend: frontend role\n\n## Quality\n- tester: tester role\n\n## C-level\n- cto: cto role\n\n## Other\n- helper: helper role"
    );
}

#[test]
fn agent_list_shows_the_skills_each_agent_starts_with() {
    let agents: IndexMap<String, AgentDef> = [("eng".to_string(), agent("eng", &[]))].into();
    let attached: IndexMap<String, Vec<String>> = [(
        "eng".to_string(),
        vec!["rust-style".into(), "missing".into()],
    )]
    .into();
    assert_eq!(
        agent_list(&agents, &["rust-style".into()], &attached),
        "## Other\n- eng: eng role (skills: rust-style)",
        "only installed skills are listed"
    );
}

#[test]
fn outcome_schema_allows_optional_lessons() {
    let s = outcome_schema();
    assert_eq!(s["required"], json!(["status", "summary"]));
    assert_eq!(
        s["properties"]["lessons"]["items"]["required"],
        json!(["for"])
    );
}

#[test]
fn guard_stops_only_the_orchestrators_own_changes() {
    let dir = std::env::temp_dir().join(format!("shipyard-guard-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let settings: Value =
        serde_json::from_str(&fs::read_to_string(write_guard(&dir).unwrap()).unwrap()).unwrap();
    assert!(
        settings["hooks"]["PreToolUse"][0]["matcher"]
            .as_str()
            .unwrap()
            .contains("Write")
    );
    let run = |input: Value| {
        let mut child = std::process::Command::new(dir.join("guard.sh"))
            .stdin(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.to_string().as_bytes())
            .unwrap();
        child.wait().unwrap().code()
    };
    let bash = |cmd: &str| json!({ "tool_name": "Bash", "tool_input": { "command": cmd } });
    assert_eq!(
        run(json!({ "tool_name": "Write", "tool_input": { "file_path": "a.txt" } })),
        Some(2)
    );
    assert_eq!(
        run(
            json!({ "tool_name": "Write", "agent_id": "x", "agent_type": "engineer", "tool_input": { "file_path": "a.txt" } })
        ),
        Some(0)
    );
    for ok in [
        "npm test 2>&1 | tail -20",
        "cargo build > /dev/null 2>&1",
        "git log --format='%h -> %s'",
        "npm test > /tmp/out.log",
        "cat package.json",
        "ls -la src",
    ] {
        assert_eq!(run(bash(ok)), Some(0), "{ok}");
    }
    for blocked in [
        "echo hi > a.txt",
        "cat >> notes.md <<EOF",
        "sed -i '' 's/a/b/' x.js",
        "echo x | tee out.txt",
        "perl -pi -e 's/a/b/' f",
    ] {
        assert_eq!(run(bash(blocked)), Some(2), "{blocked}");
    }
    assert_eq!(
        run(
            json!({ "tool_name": "Bash", "agent_id": "y", "tool_input": { "command": "echo hi > a.txt" } })
        ),
        Some(0)
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn session_ids_are_uuid_v4() {
    let id = new_session_id();
    assert_eq!(id.len(), 36);
    assert_eq!(
        id.split('-').map(str::len).collect::<Vec<_>>(),
        [8, 4, 4, 4, 12]
    );
    assert_eq!(&id[14..15], "4");
    assert_ne!(id, new_session_id());
}

#[test]
fn old_run_files_still_load() {
    let v = json!({
        "id": "r1", "projectId": "p", "prompt": "x", "requestedWorkflow": "auto", "workflow": "feature", "status": "completed",
        "createdAt": "", "updatedAt": "", "baseBranch": "main", "baseCommit": "abc", "branch": "b", "worktree": "/w", "artifactsDir": "/a",
        "stages": [{"id": "spec", "type": "agent", "status": "done"}], "criteria": [], "tasks": [],
        "invocations": [{"id": "spec-1", "agent": "pm", "model": "opus", "stageId": "spec", "label": "spec", "status": "done", "startedAt": ""}],
        "followUps": [{"n": 1, "message": "m", "createdAt": "", "startCommit": "abc", "stageIds": []}]
    });
    let r: Run = serde_json::from_value(v).unwrap();
    assert_eq!(r.invocations[0].agent, "pm");
    assert!(!r.follow_ups[0].delivered);
    assert!(r.session_id.is_none());
}

#[test]
fn node_module_dirs_finds_installed_packages() {
    let d = std::env::temp_dir().join(format!("shipyard-nm-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    for p in [
        "node_modules",
        "web/node_modules",
        "web/node_modules/x/node_modules",
        "api",
    ] {
        fs::create_dir_all(d.join(p)).unwrap();
    }
    for p in ["package.json", "web/package.json", "api/package.json"] {
        fs::write(d.join(p), "{}").unwrap();
    }
    assert_eq!(node_module_dirs(&d), [PathBuf::new(), PathBuf::from("web")]);
    let _ = fs::remove_dir_all(&d);
}
