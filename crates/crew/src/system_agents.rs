//! Built-in system agents: `harbormaster` (project chat) and `pilot` (run triage). They exist only in code,
//! are never part of any library listing and cannot be overridden by a user file of the same name.

use indexmap::IndexMap;

use crate::projects;
use crate::settings::{self, Settings};
use crate::types::{AgentDef, Layer, Project};

pub const HARBORMASTER: &str = "harbormaster";
pub const PILOT: &str = "pilot";
pub const CHAT_MODELS: [&str; 3] = ["opus", "sonnet", "haiku"];
pub const EMPTY_LIBRARY_MSG: &str =
    "No agents or workflows are available yet. Ask the user to create an agent or workflow first, for example with Generate with AI.";

pub fn is_system_agent(name: &str) -> bool {
    name == HARBORMASTER || name == PILOT
}

fn system_agent(name: &str, description: &str, prompt: &str) -> AgentDef {
    AgentDef {
        name: name.into(),
        description: description.into(),
        model: None,
        effort: None,
        tools: ["Read", "Glob", "Grep"].iter().map(|s| s.to_string()).collect(),
        prompt: prompt.into(),
        source: Layer::Builtin,
        path: String::new(),
        overrides: vec![],
    }
}

pub fn harbormaster() -> AgentDef {
    system_agent(HARBORMASTER, "Project chat assistant.", include_str!("../prompts/harbormaster.md"))
}

pub fn pilot() -> AgentDef {
    system_agent(PILOT, "Run triage.", include_str!("../prompts/pilot.md"))
}

/// The pilot reading a follow-up on a stopped run: resume, skip stages, or new work.
pub fn router() -> AgentDef {
    system_agent(PILOT, "Follow-up routing.", include_str!("../prompts/router.md"))
}

/// Some(normalized) when `m` (trimmed, lowercased) is one of `CHAT_MODELS`.
pub fn normalize_chat_model(m: &str) -> Option<String> {
    let m = m.trim().to_lowercase();
    CHAT_MODELS.contains(&m.as_str()).then_some(m)
}

fn non_empty(m: Option<&String>) -> Option<&str> {
    m.map(|s| s.trim()).filter(|s| !s.is_empty())
}

/// choice (alias only) > project `models.lead` > settings `chatModel` (alias only) > settings `models.lead`
/// > settings `defaultModel` > sonnet. Invalid or empty values are skipped.
pub fn resolve_chat_model(choice: Option<&str>, project_models: Option<&IndexMap<String, String>>, settings: &Settings) -> String {
    choice
        .and_then(normalize_chat_model)
        .or_else(|| non_empty(project_models.and_then(|m| m.get("lead"))).map(String::from))
        .or_else(|| settings.chat_model.as_deref().and_then(normalize_chat_model))
        .or_else(|| non_empty(settings.models.get("lead")).map(String::from))
        .or_else(|| settings.default_model.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(String::from))
        .unwrap_or_else(|| "sonnet".to_string())
}

/// `resolve_chat_model` with the project's config.yaml (when given) and the current settings.
pub fn chat_model(project: Option<&Project>, choice: Option<&str>) -> String {
    let cfg = project.map(projects::load_config);
    resolve_chat_model(choice, cfg.as_ref().and_then(|c| c.models.as_ref()), &settings::current())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s() -> Settings {
        let mut s = Settings::new(settings::LibraryMode::Full, true);
        s.chat_model = Some("haiku".into());
        s.models.insert("lead".into(), "opus-4".into());
        s.default_model = Some("custom".into());
        s
    }

    fn pm(v: &str) -> IndexMap<String, String> {
        IndexMap::from([("lead".to_string(), v.to_string())])
    }

    #[test]
    fn resolve_layer_by_layer() {
        let mut st = s();
        let p = pm("proj-model");
        assert_eq!(resolve_chat_model(Some(" Opus "), Some(&p), &st), "opus");
        assert_eq!(resolve_chat_model(None, Some(&p), &st), "proj-model");
        assert_eq!(resolve_chat_model(None, None, &st), "haiku");
        st.chat_model = None;
        assert_eq!(resolve_chat_model(None, None, &st), "opus-4");
        st.models.clear();
        assert_eq!(resolve_chat_model(None, None, &st), "custom");
        st.default_model = None;
        assert_eq!(resolve_chat_model(None, None, &st), "sonnet");
    }

    #[test]
    fn invalid_and_empty_values_are_skipped() {
        let mut st = s();
        assert_eq!(resolve_chat_model(Some("gpt"), Some(&pm("  ")), &st), "haiku");
        assert_eq!(resolve_chat_model(Some(""), None, &st), "haiku");
        st.chat_model = Some("bogus".into());
        assert_eq!(resolve_chat_model(None, None, &st), "opus-4");
        st.models.insert("lead".into(), " ".into());
        st.default_model = Some("".into());
        assert_eq!(resolve_chat_model(None, None, &st), "sonnet");
    }

    #[test]
    fn system_agents_have_prompts_without_lead() {
        for a in [harbormaster(), pilot(), router()] {
            assert!(!a.prompt.trim().is_empty());
            assert!(!a.prompt.to_lowercase().contains("lead"), "{}", a.name);
            assert_eq!(a.effort, None);
            assert_eq!(a.tools, ["Read", "Glob", "Grep"]);
        }
        assert!(is_system_agent("pilot") && is_system_agent("harbormaster") && !is_system_agent("lead"));
    }
}
