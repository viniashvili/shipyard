//! Library tests: agent files, layers, enable lists, migration and the catalog.

use std::fs;
use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use serde_yaml::Value;

use super::*;
use crate::paths::builtin_library;
use crate::projects;
use crate::types::{AgentDef, AgentSkill, Layer, Project};

fn md(effort: Option<&str>) -> String {
    let tools = Value::Sequence(vec![
        Value::String("Read".into()),
        Value::String("Edit".into()),
    ]);
    agent_to_markdown(
        "dev",
        "Does things",
        None,
        Some("claude-opus-4-1"),
        effort,
        tools,
        &[],
        "Be careful.\n\nSecond.",
    )
}

#[test]
fn round_trip_with_effort() {
    let out = md(Some("high"));
    assert!(out.contains("\neffort: high\n"));
    let a = agent_from_markdown(&out, Path::new("dev.md"), Layer::Global);
    assert_eq!(a.name, "dev");
    assert_eq!(a.description, "Does things");
    assert_eq!(a.model.as_deref(), Some("claude-opus-4-1"));
    assert_eq!(a.effort.as_deref(), Some("high"));
    assert_eq!(a.tools, vec!["Read", "Edit"]);
    assert_eq!(a.prompt, "Be careful.\n\nSecond.");
}

#[test]
fn skills_round_trip_as_a_list_or_with_sources() {
    let tools = Value::Sequence(vec![]);
    let plain = [AgentSkill {
        name: "polish".into(),
        source: None,
    }];
    let out = agent_to_markdown("d", "", None, None, None, tools.clone(), &plain, "p");
    assert!(out.contains("skills:\n- polish\n"), "{out}");
    assert_eq!(
        agent_from_markdown(&out, Path::new("d.md"), Layer::Global).skills,
        plain
    );
    let sourced = [
        AgentSkill {
            name: "impeccable".into(),
            source: Some("pbakaus/impeccable".into()),
        },
        AgentSkill {
            name: "polish".into(),
            source: None,
        },
    ];
    let out = agent_to_markdown("d", "", None, None, None, tools, &sourced, "p");
    assert!(
        out.contains("skills:\n  impeccable: pbakaus/impeccable\n  polish: null\n"),
        "{out}"
    );
    assert_eq!(
        agent_from_markdown(&out, Path::new("d.md"), Layer::Global).skills,
        sourced
    );
    assert!(
        agent_from_markdown("---\nname: d\n---\np", Path::new("d.md"), Layer::Global)
            .skills
            .is_empty()
    );
}

#[test]
fn builtin_designer_uses_impeccable() {
    // Parse the builtin file itself: load_agents also merges the machine's global library.
    let file = builtin_library().join("agents/designer.md");
    let d = agent_from_markdown(&fs::read_to_string(&file).unwrap(), &file, Layer::Builtin);
    assert_eq!(
        d.skills,
        [AgentSkill {
            name: "impeccable".into(),
            source: Some("pbakaus/impeccable".into())
        }]
    );
}

#[test]
fn round_trip_without_effort_matches_old_format() {
    let out = md(None);
    assert!(!out.contains("effort"));
    assert_eq!(
        out,
        "---\nname: dev\ndescription: Does things\nmodel: claude-opus-4-1\ntools:\n- Read\n- Edit\n---\nBe careful.\n\nSecond.\n"
    );
    let a = agent_from_markdown(&out, Path::new("dev.md"), Layer::Global);
    assert_eq!(a.effort, None);
    assert_eq!(a.model.as_deref(), Some("claude-opus-4-1"));
}

#[test]
fn old_agent_file_with_max_budget_still_loads_and_is_not_written_back() {
    let raw = "---\nname: dev\ndescription: Does things\nmodel: sonnet\ntools:\n- Read\nmaxBudgetUsd: 1.5\n---\nBe careful.\n";
    let a = agent_from_markdown(raw, Path::new("dev.md"), Layer::Global);
    assert_eq!(a.name, "dev");
    assert_eq!(a.tools, vec!["Read"]);
    assert_eq!(a.prompt, "Be careful.");
    let tools = Value::Sequence(vec![Value::String("Read".into())]);
    let out = agent_to_markdown(
        &a.name,
        &a.description,
        a.group.as_deref(),
        a.model.as_deref(),
        a.effort.as_deref(),
        tools,
        &a.skills,
        &a.prompt,
    );
    assert!(!out.contains("maxBudgetUsd"));
    assert!(!md(Some("high")).contains("maxBudgetUsd"));
}

#[test]
fn unknown_effort_in_file_is_ignored() {
    let a = agent_from_markdown(
        "---\nname: x\nmodel: sonnet\neffort: turbo\n---\nhi\n",
        Path::new("x.md"),
        Layer::Global,
    );
    assert_eq!(a.effort, None);
    assert_eq!(a.model.as_deref(), Some("sonnet"));
    assert_eq!(a.prompt, "hi");
}

#[test]
fn save_agent_rejects_bad_effort_before_writing() {
    let dir = std::env::temp_dir().join(format!("shipyard-effort-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let input = AgentInput {
        name: "bad".into(),
        description: String::new(),
        model: Some("sonnet".into()),
        effort: Some("turbo".into()),
        tools: vec![],
        skills: vec![],
        group: None,
        prompt: "p".into(),
    };
    let err = save_agent(Layer::Project, &input, Some(dir.to_str().unwrap()))
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("effort must be one of low, medium, high, xhigh, max"),
        "{err}"
    );
    assert!(!dir.exists(), "nothing may be created");
}

#[test]
fn save_agent_does_not_store_the_skill_tool() {
    let dir = std::env::temp_dir().join(format!("shipyard-skilltool-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join(".claude/agents")).unwrap();
    let input = AgentInput {
        name: "dev".into(),
        description: String::new(),
        model: None,
        effort: None,
        tools: vec!["Read".into(), "Skill".into()],
        skills: vec![],
        group: None,
        prompt: "p".into(),
    };
    let file = save_agent(Layer::Project, &input, Some(dir.to_str().unwrap())).unwrap();
    assert_eq!(
        agent_from_markdown(&fs::read_to_string(&file).unwrap(), &file, Layer::Project).tools,
        vec!["Read"]
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn builtin_agents_have_no_effort() {
    let agents = load_agents(None);
    assert!(!agents.is_empty());
    // only the bundled layer: the machine's global library may legitimately set effort
    assert!(
        agents
            .values()
            .filter(|a| a.source == Layer::Builtin)
            .all(|a| a.effort.is_none())
    );
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("shipyard-disable-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn names<T>(m: &IndexMap<String, T>) -> Vec<String> {
    m.keys().cloned().collect()
}

fn fake(name: &str, source: Layer) -> AgentDef {
    AgentDef {
        name: name.into(),
        description: String::new(),
        model: None,
        effort: None,
        tools: vec![],
        skills: vec![],
        group: None,
        prompt: "p".into(),
        source,
        path: String::new(),
        overrides: vec![],
    }
}

fn project_at(dir: &Path) -> Project {
    Project {
        id: "t".into(),
        name: "t".into(),
        path: dir.display().to_string(),
        added_at: String::new(),
    }
}

fn project_with_config(tag: &str, config: &str) -> (PathBuf, Project) {
    let dir = tmp(tag);
    fs::create_dir_all(dir.join(".orchestrator")).unwrap();
    fs::write(dir.join(".orchestrator/config.yaml"), config).unwrap();
    let p = project_at(&dir);
    (dir, p)
}

fn cfg_path(dir: &Path) -> PathBuf {
    dir.join(".orchestrator/config.yaml")
}

fn lib_hash() -> String {
    let mut files = vec![];
    files.extend(list_files(&builtin_library().join("agents"), &["md"]));
    let mut all = String::new();
    for f in files {
        all.push_str(&f.display().to_string());
        all.push_str(&fs::read_to_string(f).unwrap());
    }
    sha1_smol::Sha1::from(&all).digest().to_string()
}

const LEGACY: &str =
    "# my note\nbudgetUsd: 5\ndisabledAgents: [reviewer]\n# trailing comment\nmodels: {}\n";

#[test]
fn filter_enabled_cases() {
    let mut m = IndexMap::new();
    m.insert("p".to_string(), fake("p", Layer::Project));
    m.insert("a".to_string(), fake("a", Layer::Builtin));
    m.insert("b".to_string(), fake("b", Layer::Global));
    let src = |a: &AgentDef| a.source;
    assert_eq!(
        names(&filter_enabled(m.clone(), None, src)),
        ["p", "a", "b"]
    );
    assert_eq!(names(&filter_enabled(m.clone(), Some(&[]), src)), ["p"]);
    assert_eq!(
        names(&filter_enabled(
            m.clone(),
            Some(&["b".to_string(), "ghost".to_string()]),
            src
        )),
        ["p", "b"]
    );
}

#[test]
fn fresh_config_resolves_to_nothing() {
    let (dir, p) = project_with_config("fresh", projects::DEFAULT_CONFIG_YAML);
    assert!(load_project_agents(&p).is_empty());
    assert_eq!(
        fs::read_to_string(cfg_path(&dir)).unwrap(),
        projects::DEFAULT_CONFIG_YAML,
        "no migration write"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn resolve_model_precedence() {
    let map = |k: &str, v: &str| IndexMap::from([(k.to_string(), v.to_string())]);
    let (proj, sett) = (map("eng", "opus"), map("eng", "haiku"));
    assert_eq!(
        resolve_model(Some("x"), Some(&proj), &sett, "eng", Some("sonnet"), None),
        "x"
    );
    assert_eq!(
        resolve_model(None, Some(&proj), &sett, "eng", Some("sonnet"), None),
        "opus"
    );
    assert_eq!(
        resolve_model(None, None, &sett, "eng", Some("sonnet"), None),
        "haiku"
    );
    assert_eq!(
        resolve_model(None, Some(&proj), &sett, "other", Some("fable"), None),
        "fable"
    );
    assert_eq!(
        resolve_model(None, None, &IndexMap::new(), "other", None, None),
        "sonnet"
    );
    assert_eq!(
        resolve_model(None, None, &IndexMap::new(), "other", None, Some("haiku")),
        "haiku"
    );
    // The fallback never beats an agent's own model or any explicit setting.
    assert_eq!(
        resolve_model(
            None,
            None,
            &IndexMap::new(),
            "other",
            Some("opus"),
            Some("haiku")
        ),
        "opus"
    );
    assert_eq!(
        resolve_model(None, None, &sett, "eng", None, Some("opus")),
        "haiku"
    );
}

#[test]
fn a_hidden_file_deletes_the_agent_including_a_builtin() {
    let (dir, _) = project_with_config("hidden", "enabledAgents: [architect]\n");
    let path = dir.display().to_string();
    assert!(load_agents(Some(&path)).contains_key("architect"));
    fs::create_dir_all(dir.join(".orchestrator/agents")).unwrap();
    fs::write(
        dir.join(".orchestrator/agents/architect.md"),
        "---\nname: architect\nhidden: true\n---\n",
    )
    .unwrap();
    assert!(!load_agents(Some(&path)).contains_key("architect"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn project_layer_is_always_on_and_overrides_library() {
    let (dir, p) = project_with_config("layer", "enabledAgents: [reviewer]\n");
    fs::create_dir_all(dir.join(".orchestrator/agents")).unwrap();
    fs::write(
        dir.join(".orchestrator/agents/zed.md"),
        "---\nname: zed\n---\nhi",
    )
    .unwrap();
    fs::write(
        dir.join(".orchestrator/agents/reviewer.md"),
        "---\nname: reviewer\n---\nmine",
    )
    .unwrap();
    let agents = load_project_agents(&p);
    assert_eq!(names(&agents), ["reviewer", "zed"]);
    assert_eq!(agents.len(), 2);
    assert_eq!(agents["reviewer"].source, Layer::Project);
    assert_eq!(agents["reviewer"].prompt, "mine");
    assert_eq!(agents["zed"].source, Layer::Project);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn enabled_library_agents_resolve_and_unknown_names_are_ignored() {
    let (dir, p) = project_with_config("enabled", "enabledAgents: [engineer, ghost]\n");
    assert_eq!(names(&load_project_agents(&p)), ["engineer"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn migration_enables_what_resolved_before_and_drops_disabled_agents() {
    let (dir, p) = project_with_config("migrate", LEGACY);
    let mut before = names(&load_agents(Some(&p.path)));
    before.retain(|n| n != "reviewer");
    assert!(migrate_project(&p).unwrap());
    let text = fs::read_to_string(cfg_path(&dir)).unwrap();
    assert!(!text.contains("disabledAgents"), "{text}");
    assert!(
        text.contains("# my note")
            && text.contains("# trailing comment")
            && text.contains("budgetUsd: 5")
            && text.contains("models: {}")
    );
    assert_eq!(names(&load_project_agents(&p)), before);
    assert!(!migrate_project(&p).unwrap());
    assert_eq!(
        fs::read_to_string(cfg_path(&dir)).unwrap(),
        text,
        "second run is a no-op"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn migration_handles_block_style_disabled_agents() {
    let (dir, p) = project_with_config(
        "block",
        "budgetUsd: 5\ndisabledAgents:\n  - reviewer\n  - architect\n# end\n",
    );
    assert!(migrate_project(&p).unwrap());
    let agents = load_project_agents(&p);
    assert!(
        !agents.contains_key("reviewer")
            && !agents.contains_key("architect")
            && agents.contains_key("engineer")
    );
    let text = fs::read_to_string(cfg_path(&dir)).unwrap();
    assert!(
        !text.contains("disabledAgents") && !text.contains("- reviewer") && text.contains("# end"),
        "{text}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn migration_never_touches_broken_yaml() {
    let (dir, p) = project_with_config("broken", "budgetUsd: [oops\n");
    assert!(migrate_project(&p).is_err());
    assert_eq!(
        fs::read_to_string(cfg_path(&dir)).unwrap(),
        "budgetUsd: [oops\n"
    );
    assert!(migrated_config("budgetUsd: [oops\n").is_err());
    // Resolution falls back to keeping everything.
    assert!(load_project_agents(&p).contains_key("engineer"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn migrated_config_is_none_when_lists_exist() {
    assert_eq!(
        migrated_config(projects::DEFAULT_CONFIG_YAML).unwrap(),
        None
    );
    assert_eq!(migrated_config("enabledAgents: []\n").unwrap(), None);
    assert!(
        migrated_config("models: {}\n")
            .unwrap()
            .unwrap()
            .contains("enabledAgents: [")
    );
}

#[test]
fn set_enabled_adds_many_removes_and_is_idempotent() {
    let (dir, p) = project_with_config("set", "# note\nenabledAgents: []\nbudgetUsd: 5\n");
    let before_lib = lib_hash();
    let two = vec!["engineer".to_string(), "reviewer".to_string()];
    assert_eq!(set_enabled(&p, &two, true).unwrap(), two);
    let text = fs::read(cfg_path(&dir)).unwrap();
    assert_eq!(set_enabled(&p, &two, true).unwrap(), two);
    assert_eq!(
        fs::read(cfg_path(&dir)).unwrap(),
        text,
        "re-add must not rewrite"
    );
    assert_eq!(names(&load_project_agents(&p)), ["engineer", "reviewer"]);
    assert_eq!(
        set_enabled(&p, &["engineer".to_string()], false).unwrap(),
        ["reviewer"]
    );
    let s = fs::read_to_string(cfg_path(&dir)).unwrap();
    assert!(s.contains("# note") && s.contains("budgetUsd: 5"));
    assert_eq!(lib_hash(), before_lib, "builtin library untouched");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn set_enabled_rejects_unknown_and_empty_without_writing() {
    let (dir, p) = project_with_config("setbad", "enabledAgents: []\n");
    let before = fs::read(cfg_path(&dir)).unwrap();
    let err = set_enabled(&p, &["engineer".to_string(), "ghost".to_string()], true).unwrap_err();
    assert_eq!(err.to_string(), "no agent named \"ghost\" in the library");
    assert_eq!(
        err.downcast_ref::<crate::error::Coded>().unwrap().code,
        "BAD_REQUEST"
    );
    assert!(set_enabled(&p, &[], true).is_err());
    assert_eq!(fs::read(cfg_path(&dir)).unwrap(), before);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn set_enabled_on_a_project_layer_name_is_a_noop_and_keeps_the_file() {
    let (dir, p) = project_with_config("setproj", "enabledAgents: []\n");
    fs::create_dir_all(dir.join(".orchestrator/agents")).unwrap();
    let file = dir.join(".orchestrator/agents/zed.md");
    fs::write(&file, "---\nname: zed\n---\nhi").unwrap();
    let before = fs::read(cfg_path(&dir)).unwrap();
    assert!(
        set_enabled(&p, &["zed".to_string()], true)
            .unwrap()
            .is_empty()
    );
    assert!(
        set_enabled(&p, &["zed".to_string()], false)
            .unwrap()
            .is_empty()
    );
    assert_eq!(fs::read(cfg_path(&dir)).unwrap(), before);
    assert!(file.exists());
    assert!(load_project_agents(&p).contains_key("zed"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn set_enabled_never_overwrites_a_broken_config() {
    let (dir, p) = project_with_config("setbroken", "budgetUsd: [oops\n");
    assert!(set_enabled(&p, &["engineer".to_string()], true).is_err());
    assert_eq!(
        fs::read_to_string(cfg_path(&dir)).unwrap(),
        "budgetUsd: [oops\n"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn catalog_flags_added_items() {
    let (dir, p) = project_with_config("catalog", "enabledAgents: [engineer]\n");
    fs::create_dir_all(dir.join(".orchestrator/agents")).unwrap();
    fs::write(
        dir.join(".orchestrator/agents/architect.md"),
        "---\nname: architect\n---\nmine",
    )
    .unwrap();
    let agents = catalog(&p);
    let added = |n: &str| agents.iter().find(|a| a.name == n).unwrap().added;
    assert!(added("engineer") && added("architect") && !added("reviewer"));
    assert!(agents.iter().all(|a| a.source != Layer::Project));
    let json = serde_json::to_value(&agents[0]).unwrap();
    assert!(json.get("added").is_some() && json.get("source").is_some());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn every_builtin_agent_is_in_a_known_group_and_the_defaults_cover_the_core() {
    let all: IndexMap<String, AgentDef> = load_agents(None)
        .into_iter()
        .filter(|(_, a)| a.source == Layer::Builtin)
        .collect();
    for a in all.values() {
        let g = a.group.as_deref().unwrap_or_default();
        assert!(GROUPS.contains(&g), "{} has group {g:?}", a.name);
    }
    for g in GROUPS {
        assert!(
            all.values()
                .filter(|a| a.group.as_deref() == Some(g))
                .count()
                >= 2,
            "{g} has fewer than 2 agents"
        );
    }
    let defaults = default_agents();
    for n in [
        "engineer",
        "product-manager",
        "designer",
        "reviewer",
        "tester",
    ] {
        assert!(defaults.contains(&n.to_string()), "{n}");
    }
    assert!(
        !defaults.contains(&"cto".to_string()) && !defaults.contains(&"copywriter".to_string())
    );
}

#[test]
fn group_round_trips_through_the_file() {
    let out = agent_to_markdown(
        "d",
        "",
        Some("C-level"),
        None,
        None,
        Value::Sequence(vec![]),
        &[],
        "p",
    );
    assert!(out.contains("\ngroup: C-level\n"), "{out}");
    assert_eq!(
        agent_from_markdown(&out, Path::new("d.md"), Layer::Global)
            .group
            .as_deref(),
        Some("C-level")
    );
    assert_eq!(
        agent_from_markdown("---\nname: d\n---\np", Path::new("d.md"), Layer::Global).group,
        None
    );
}

#[test]
fn system_agents_never_listed_and_user_files_are_ordinary_agents() {
    let (dir, p) = project_with_config("sysnames", "enabledAgents: []\n");
    for loaded in [load_agents(Some(&p.path)), load_agents(None)] {
        for n in ["lead", "harbormaster", "orchestrator"] {
            assert!(!loaded.contains_key(n), "{n}");
        }
    }
    fs::create_dir_all(dir.join(".orchestrator/agents")).unwrap();
    for n in ["lead", "harbormaster", "orchestrator"] {
        fs::write(
            dir.join(format!(".orchestrator/agents/{n}.md")),
            format!("---\nname: {n}\n---\nmine"),
        )
        .unwrap();
    }
    let loaded = load_agents(Some(&p.path));
    for n in ["lead", "harbormaster", "orchestrator"] {
        assert_eq!(
            (loaded[n].source, loaded[n].prompt.as_str()),
            (Layer::Project, "mine"),
            "{n}"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn project_skill_attachments_live_in_its_config() {
    let dir = std::env::temp_dir().join(format!("shipyard-attach-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let project = Project {
        id: "p".into(),
        name: "p".into(),
        path: dir.display().to_string(),
        added_at: String::new(),
    };
    set_agent_skill(&project, "tester", "e2e", true).unwrap();
    let map = set_agent_skill(&project, "designer", "brand", true).unwrap();
    assert_eq!(map["tester"], ["e2e"]);
    assert_eq!(
        projects::load_config(&project).agent_skills.unwrap()["designer"],
        ["brand"]
    );
    set_agent_skill(&project, "tester", "e2e", false).unwrap();
    let map = set_agent_skill(&project, "designer", "brand", false).unwrap();
    assert!(map.is_empty());
    assert!(
        projects::load_config(&project).agent_skills.is_none(),
        "an empty map leaves the config"
    );
    let _ = fs::remove_dir_all(&dir);
}
