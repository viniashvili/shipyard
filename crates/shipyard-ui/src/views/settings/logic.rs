//! Pure logic of the Settings page: groups, save tracking, model tables.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::models::{CHAT_MODELS, MODELS, model_label};
use crate::types::{AuthMethod, ClaudeTest, LandingPage, Settings};

use crate::views::dialogs::SelectOption;

/// A settings group (a nav tab).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    /// Appearance and behaviour.
    General,
    /// Runs and models.
    Workspace,
    /// Claude and GitHub status.
    Connections,
}

/// Groups in nav order with label and tooltip hint.
pub const GROUPS: [(Group, &str, &str, &str); 3] = [
    (
        Group::General,
        "general",
        "General",
        "Appearance and how the app behaves",
    ),
    (
        Group::Workspace,
        "workspace",
        "Workspace",
        "Agents, runs and models",
    ),
    (
        Group::Connections,
        "connections",
        "Connections",
        "Claude and GitHub status",
    ),
];

/// `/settings/<group>`; anything else opens General.
pub fn group_from(param: Option<&str>) -> Group {
    GROUPS
        .iter()
        .find(|(_, id, _, _)| Some(*id) == param)
        .map_or(Group::General, |(g, _, _, _)| *g)
}

/// Where a section is in its save cycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SaveState {
    /// Nothing to show.
    #[default]
    Idle,
    /// Request in flight.
    Saving,
    /// Saved a moment ago.
    Saved,
    /// Failed; see the error.
    Error,
}

/// Saving… to Saved to idle, or error with Retry. The latest request wins the status.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SaveTracker {
    seq: u64,
    /// Current state.
    pub state: SaveState,
    /// Message of the last failure.
    pub error: Option<String>,
}

impl SaveTracker {
    /// A request starts; returns its number.
    pub fn begin(&mut self) -> u64 {
        self.seq += 1;
        self.state = SaveState::Saving;
        self.error = None;
        self.seq
    }

    /// Request `n` succeeded. True if it was the latest.
    pub fn ok(&mut self, n: u64) -> bool {
        let latest = n == self.seq;
        if latest {
            self.state = SaveState::Saved;
        }
        latest
    }

    /// Request `n` failed. True if it was the latest.
    pub fn fail(&mut self, n: u64, message: &str) -> bool {
        let latest = n == self.seq;
        if latest {
            self.state = SaveState::Error;
            self.error = Some(if message.is_empty() {
                "Unknown error".into()
            } else {
                message.to_string()
            });
        }
        latest
    }

    /// The "Saved" label times out after request `n`.
    pub fn expire(&mut self, n: u64) {
        if n == self.seq && self.state == SaveState::Saved {
            self.state = SaveState::Idle;
        }
    }
}

/// Settings with the not yet confirmed `pending` fields laid over them.
pub fn merged(settings: &Settings, pending: &Map<String, Value>) -> Settings {
    if pending.is_empty() {
        return settings.clone();
    }
    let mut v = serde_json::to_value(settings).unwrap_or(Value::Null);
    if let Some(obj) = v.as_object_mut() {
        for (k, val) in pending {
            obj.insert(k.clone(), val.clone());
        }
    }
    serde_json::from_value(v).unwrap_or_else(|_| settings.clone())
}

/// Options of a model select: cheap Haiku first, the listed models, and the current value if unknown.
pub(crate) fn model_choices(cur: &str) -> Vec<SelectOption> {
    let known = cur.is_empty()
        || MODELS.iter().any(|m| m.id == cur)
        || ["opus", "sonnet", "haiku"].contains(&cur);
    std::iter::once(SelectOption::new("haiku", "Haiku (cheap)"))
        .chain(MODELS.iter().map(|m| SelectOption::new(m.id, m.label)))
        .chain((!known).then(|| SelectOption::new(cur, model_label(cur))))
        .collect()
}

/// Options of the chat model select.
pub(crate) fn chat_choices() -> Vec<SelectOption> {
    std::iter::once(SelectOption::new("", "Default (follows fallback model)"))
        .chain(CHAT_MODELS.iter().map(|m| {
            let label = if *m == "haiku" {
                "Haiku (cheap)".to_string()
            } else {
                m[..1].to_uppercase() + &m[1..]
            };
            SelectOption::new(*m, label)
        }))
        .collect()
}

/// The models map after setting (or, with an empty value, clearing) one agent's model.
pub fn with_model(models: &Models, agent: &str, value: &str) -> Models {
    let mut next = models.clone();
    if value.is_empty() {
        next.remove(agent);
    } else {
        next.insert(agent.to_string(), value.to_string());
    }
    next
}

/// The models map with every listed agent set to Haiku.
pub fn all_cheap(models: &Models, agents: &[String]) -> Models {
    let mut next = models.clone();
    for a in agents {
        next.insert(a.clone(), "haiku".to_string());
    }
    next
}

/// Agent name to model, as the settings save it.
pub type Models = BTreeMap<String, String>;

/// The models map of `s`.
pub fn models_of(s: &Settings) -> Models {
    s.models
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

pub(super) fn landing_id(l: LandingPage) -> &'static str {
    match l {
        LandingPage::Runs => "runs",
        LandingPage::Chat => "chat",
        LandingPage::Last => "last",
    }
}

pub(super) fn landing_from(id: &str) -> LandingPage {
    match id {
        "chat" => LandingPage::Chat,
        "last" => LandingPage::Last,
        _ => LandingPage::Runs,
    }
}

pub(super) const LANDING: [(&str, &str); 3] = [
    ("runs", "Runs"),
    ("chat", "Chat"),
    ("last", "Last visited page"),
];

pub(super) fn auth_label(a: AuthMethod) -> &'static str {
    match a {
        AuthMethod::CliLogin => "Claude subscription (CLI sign-in)",
        AuthMethod::None => "None",
    }
}

/// Text of the Test connection result.
pub fn test_result_text(r: &ClaudeTest) -> (bool, String) {
    if r.ok {
        (
            true,
            format!(
                "{} ({:.1} s, Claude subscription)",
                r.message,
                r.duration_ms as f64 / 1000.0
            ),
        )
    } else {
        (false, r.message.clone())
    }
}

pub(super) fn patch<const N: usize>(pairs: [(&str, Value); N]) -> Map<String, Value> {
    pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

pub(super) fn default_settings() -> Settings {
    serde_json::from_value(json!({})).unwrap_or_else(|_| Settings::default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ThemeMode;

    #[test]
    fn unknown_groups_open_general() {
        assert_eq!(group_from(Some("workspace")), Group::Workspace);
        assert_eq!(group_from(Some("connections")), Group::Connections);
        assert_eq!(group_from(Some("nope")), Group::General);
        assert_eq!(group_from(None), Group::General);
    }

    #[test]
    fn the_latest_request_wins_the_status() {
        let mut t = SaveTracker::default();
        let a = t.begin();
        let b = t.begin();
        assert!(!t.ok(a), "an older reply does not change the status");
        assert_eq!(t.state, SaveState::Saving);
        assert!(t.ok(b));
        assert_eq!(t.state, SaveState::Saved);
        t.expire(a);
        assert_eq!(t.state, SaveState::Saved, "stale timer");
        t.expire(b);
        assert_eq!(t.state, SaveState::Idle);
    }

    #[test]
    fn failures_keep_the_message_and_retry_clears_it() {
        let mut t = SaveTracker::default();
        let a = t.begin();
        assert!(t.fail(a, ""));
        assert_eq!(t.error.as_deref(), Some("Unknown error"));
        assert_eq!(t.state, SaveState::Error);
        t.begin();
        assert_eq!((t.state, t.error.clone()), (SaveState::Saving, None));
        let b = t.begin();
        let c = t.begin();
        assert!(!t.fail(b, "late"));
        assert_ne!(t.state, SaveState::Error);
        let _ = c;
    }

    #[test]
    fn pending_fields_lie_over_settings() {
        let s = default_settings();
        let mut p = Map::new();
        p.insert("maxParallelRuns".into(), json!(9));
        p.insert("theme".into(), json!("light"));
        p.insert("bogus".into(), json!(1));
        let m = merged(&s, &p);
        assert_eq!((m.max_parallel_runs, m.theme), (9, ThemeMode::Light));
        assert_eq!(merged(&s, &Map::new()), s);
        let mut bad = Map::new();
        bad.insert("maxParallelRuns".into(), json!("x"));
        assert_eq!(merged(&s, &bad), s, "an unreadable overlay is ignored");
    }

    #[test]
    fn model_edits() {
        let mut m = Models::new();
        m.insert("pm".into(), "opus".into());
        let m2 = with_model(&m, "tester", "haiku");
        assert_eq!(m2.get("tester").map(String::as_str), Some("haiku"));
        let m3 = with_model(&m2, "pm", "");
        assert!(!m3.contains_key("pm"));
        let cheap = all_cheap(&m, &["pm".into(), "x".into()]);
        assert!(cheap.values().all(|v| v == "haiku") && cheap.len() == 2);
    }

    #[test]
    fn model_options() {
        let o = model_choices("");
        assert_eq!(o[0].value, "haiku");
        assert_eq!(o.len(), MODELS.len() + 1);
        let o = model_choices("claude-old-1");
        assert_eq!(o.last().map(|x| x.value.as_str()), Some("claude-old-1"));
        assert_eq!(model_choices("opus").len(), MODELS.len() + 1);
        let c = chat_choices();
        assert_eq!(c.len(), 4);
        assert_eq!(c[2].label, "Sonnet");
        assert_eq!(c[3].label, "Haiku (cheap)");
    }

    #[test]
    fn test_result_formats_seconds() {
        let r = ClaudeTest {
            ok: true,
            message: "Works".into(),
            auth_method: AuthMethod::CliLogin,
            duration_ms: 1234,
        };
        assert_eq!(
            test_result_text(&r),
            (true, "Works (1.2 s, Claude subscription)".to_string())
        );
        let bad = ClaudeTest { ok: false, ..r };
        assert_eq!(test_result_text(&bad), (false, "Works".to_string()));
    }

    #[test]
    fn landing_ids_round_trip() {
        for (id, _) in LANDING {
            assert_eq!(landing_id(landing_from(id)), id);
        }
    }
}
