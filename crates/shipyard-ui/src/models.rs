//! The selectable Claude models and effort levels. Adding a model is one entry here plus one line in
//! `crates/crew/src/models.rs`. Models not listed (e.g. Sonnet 4.6, which lacks xhigh) are "custom" and
//! get all effort levels; the backend is the authority and drops what the CLI can't take.

use crate::types::Settings;

/// Reasoning effort levels, lowest first.
pub const EFFORT_LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// A selectable model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelInfo {
    /// Full model id.
    pub id: &'static str,
    /// Display name.
    pub label: &'static str,
    /// One-line hint under the name.
    pub hint: &'static str,
    /// Supported effort levels.
    pub efforts: &'static [&'static str],
    /// Level Claude Code uses when effort is unset; none when not documented.
    pub default_effort: Option<&'static str>,
}

/// Selectable models, in picker order.
pub const MODELS: [ModelInfo; 4] = [
    ModelInfo {
        id: "claude-fable-5-1",
        label: "Fable 5.1",
        hint: "most capable",
        efforts: &EFFORT_LEVELS,
        default_effort: None,
    },
    ModelInfo {
        id: "claude-opus-5-5",
        label: "Opus 5.5",
        hint: "strong all-rounder",
        efforts: &EFFORT_LEVELS,
        default_effort: Some("medium"),
    },
    ModelInfo {
        id: "claude-sonnet-5-5",
        label: "Sonnet 5.5",
        hint: "balanced",
        efforts: &EFFORT_LEVELS,
        default_effort: Some("medium"),
    },
    ModelInfo {
        id: "claude-haiku-4-5-20251001",
        label: "Haiku 4.5",
        hint: "fastest and cheapest",
        efforts: &[],
        default_effort: None,
    },
];

/// Select value only, never saved.
pub const CUSTOM: &str = "__custom__";

/// Short CLI aliases and the model each resolves to. They are not listed as options.
pub const ALIASES: [(&str, &str); 3] = [
    ("opus", "claude-opus-5-5"),
    ("sonnet", "claude-sonnet-5-5"),
    ("haiku", "claude-haiku-4-5-20251001"),
];

/// The aliases chat, the orchestrator and Generate accept.
pub const CHAT_MODELS: [&str; 3] = ["opus", "sonnet", "haiku"];

/// Alias to full id; anything else is returned as is.
pub fn resolve_model(id: &str) -> &str {
    ALIASES
        .iter()
        .find(|(a, _)| *a == id)
        .map_or(id, |(_, m)| m)
}

/// The listed model for an id or alias.
pub fn model_info(id: &str) -> Option<&'static ModelInfo> {
    let r = resolve_model(id);
    MODELS.iter().find(|m| m.id == r)
}

/// Level Claude Code uses when effort is unset, if documented.
pub fn default_effort_for(id: &str) -> Option<&'static str> {
    model_info(id).and_then(|m| m.default_effort)
}

/// Label for the unset effort option. Never guesses a level.
pub fn default_effort_label(id: &str) -> String {
    if model_info(id).is_some_and(|m| m.efforts.is_empty()) {
        return "Default (not supported by this model)".into();
    }
    match default_effort_for(id) {
        Some(d) => format!("Default ({d})"),
        None => "Default (set by Claude Code)".into(),
    }
}

/// Effort levels the model takes; all of them for an unlisted model.
pub fn effort_levels(id: &str) -> &'static [&'static str] {
    model_info(id).map_or(&EFFORT_LEVELS[..], |m| m.efforts)
}

/// Display name, or the id itself for an unlisted model.
pub fn model_label(id: &str) -> &str {
    model_info(id).map_or(id, |m| m.label)
}

/// Model chat, the orchestrator and Generate use at the Settings level:
/// `chat_model`, then `models.lead` (legacy key), `default_model`, then sonnet.
pub fn settings_chat_model(s: &Settings) -> String {
    chat_model_from(
        s.chat_model.as_deref(),
        s.models.get("lead").map(String::as_str),
        s.default_model.as_deref(),
    )
}

/// [`settings_chat_model`] from the three raw values.
pub fn chat_model_from(
    chat_model: Option<&str>,
    lead: Option<&str>,
    default_model: Option<&str>,
) -> String {
    let cm = chat_model.map(|c| c.trim().to_lowercase());
    if let Some(cm) = cm.filter(|c| CHAT_MODELS.contains(&c.as_str())) {
        return cm;
    }
    [lead, default_model]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|v| !v.is_empty())
        .unwrap_or("sonnet")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_model_follows_chat_model_lead_default_sonnet() {
        assert_eq!(
            chat_model_from(Some("opus"), Some("haiku"), Some("haiku")),
            "opus"
        );
        assert_eq!(chat_model_from(None, Some("haiku"), Some("opus")), "haiku");
        assert_eq!(
            chat_model_from(None, None, Some("claude-opus-5-5")),
            "claude-opus-5-5"
        );
        assert_eq!(chat_model_from(None, None, None), "sonnet");
    }

    #[test]
    fn chat_model_skips_invalid_or_empty_values() {
        assert_eq!(
            chat_model_from(Some("gpt"), Some("  "), Some(" haiku ")),
            "haiku"
        );
        assert_eq!(chat_model_from(Some(""), Some(""), Some("")), "sonnet");
        assert_eq!(chat_model_from(Some(" Haiku "), None, None), "haiku");
    }

    #[test]
    fn settings_value_reads_the_lead_key() {
        let mut s = Settings::default();
        s.models.insert("lead".into(), "haiku".into());
        assert_eq!(settings_chat_model(&s), "haiku");
        s.chat_model = Some("opus".into());
        assert_eq!(settings_chat_model(&s), "opus");
    }

    #[test]
    fn aliases_resolve_and_efforts_follow_the_model() {
        assert_eq!(resolve_model("opus"), "claude-opus-5-5");
        assert_eq!(model_label("haiku"), "Haiku 4.5");
        assert_eq!(model_label("custom-x"), "custom-x");
        assert!(effort_levels("haiku").is_empty());
        assert_eq!(effort_levels("something-else").len(), 5);
        assert_eq!(default_effort_label("sonnet"), "Default (medium)");
        assert_eq!(
            default_effort_label("haiku"),
            "Default (not supported by this model)"
        );
        assert_eq!(
            default_effort_label("claude-fable-5-1"),
            "Default (set by Claude Code)"
        );
    }
}
