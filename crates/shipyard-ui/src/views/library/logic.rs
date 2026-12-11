//! Pure logic of the Library page: names, validation, request bodies.

use serde_json::{Value, json};

use crate::groups::GROUPS;
use crate::models::{effort_levels, model_label};
use crate::types::LibraryGroup;

/// Tools an agent can be given. `Skill` is implicit when skills are attached and never shown.
pub(crate) const TOOLS: [&str; 9] = [
    "Read",
    "Glob",
    "Grep",
    "Write",
    "Edit",
    "Bash",
    "WebSearch",
    "WebFetch",
    "NotebookEdit",
];

/// Longest group name; the same as the backend (`crates/crew/src/groups.rs`).
pub(crate) const GROUP_NAME_MAX: usize = 60;

/// `Data Engineer!` to `data-engineer`.
pub(crate) fn slugify(s: &str) -> String {
    crate::views::skills::slug(s)
}

/// Agent names: lowercase letters, digits and dashes, not starting with a dash.
pub(crate) fn valid_agent_name(s: &str) -> bool {
    let mut it = s.chars();
    it.next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && it.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Validation of the agent form.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct AgentErrors {
    /// Name problem.
    pub name: Option<String>,
    /// Custom model problem.
    pub model: Option<String>,
    /// Prompt problem.
    pub prompt: Option<String>,
}

impl AgentErrors {
    /// How many fields fail.
    pub fn count(&self) -> usize {
        [&self.name, &self.model, &self.prompt]
            .iter()
            .filter(|e| e.is_some())
            .count()
    }
}

/// Check the agent form fields.
pub(crate) fn agent_errors(
    name: &str,
    name_locked: bool,
    existing: &[String],
    custom: bool,
    model: &str,
    prompt: &str,
) -> AgentErrors {
    let t = name.trim();
    AgentErrors {
        name: if t.is_empty() {
            Some("Name is required".into())
        } else if !valid_agent_name(t) {
            Some("Use lowercase letters, numbers and dashes only (e.g. data-engineer)".into())
        } else if !name_locked && existing.iter().any(|n| n.to_lowercase() == t) {
            Some(format!("A project agent named “{t}” already exists"))
        } else {
            None
        },
        model: (custom && model.trim().is_empty()).then(|| "Choose a model".to_string()),
        prompt: prompt
            .trim()
            .is_empty()
            .then(|| "Add a role prompt so the agent knows what to do".to_string()),
    }
}

/// After the model changed: the effort to keep and an explanation when it had to be reset.
pub(crate) fn effort_after_model(model: &str, custom: bool, effort: &str) -> (String, String) {
    let supported = effort_levels(if custom { "" } else { model });
    if !effort.is_empty() && !supported.contains(&effort) {
        (
            String::new(),
            format!(
                "Effort reset to Default: {} doesn't support {effort}.",
                model_label(model)
            ),
        )
    } else {
        (effort.to_string(), String::new())
    }
}

/// Words in `text`, split on whitespace.
pub(crate) fn word_count(text: &str) -> usize {
    text.split_whitespace().count()
}

/// `1284` as `1,284`.
pub(crate) fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "0 words", "1 word", "1,284 words".
pub(crate) fn words_label(n: usize) -> String {
    format!("{} {}", thousands(n), if n == 1 { "word" } else { "words" })
}

/// Value of the Tools settings row: "All", "5 of 9" or "None".
pub(crate) fn tools_value(tools: &[String]) -> String {
    if tools.is_empty() {
        "None".into()
    } else if TOOLS.iter().all(|x| tools.iter().any(|y| y == x)) {
        "All".into()
    } else {
        format!("{} of {}", tools.len(), TOOLS.len())
    }
}

/// Value of the Skills settings row: "review, tdd +2", or "Add" when none are attached.
pub(crate) fn skills_value(names: &[String]) -> String {
    const SHOWN: usize = 2;
    if names.is_empty() {
        return "Add".into();
    }
    let mut out = names
        .iter()
        .take(SHOWN)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    if names.len() > SHOWN {
        out.push_str(&format!(" +{}", names.len() - SHOWN));
    }
    out
}

/// "Fix 2 fields to save" / "Fix 1 field to save".
pub(crate) fn fix_text(count: usize) -> String {
    format!(
        "Fix {count} {} to save",
        if count == 1 { "field" } else { "fields" }
    )
}

/// What the footer's left slot says. The first match wins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FootHint {
    /// The server refused the save.
    ServerError(String),
    /// Fields fail validation after a save attempt.
    Fix(usize),
    /// Edits not saved yet.
    Unsaved,
    /// Customising a built-in agent.
    Customize,
    /// Nothing to say.
    Empty,
}

/// Pick the footer's left slot: server error, then field errors, then unsaved changes, then the
/// customize hint.
pub(crate) fn footer_hint(
    server_error: Option<&str>,
    submitted: bool,
    error_count: usize,
    dirty: bool,
    customize: bool,
) -> FootHint {
    if let Some(e) = server_error {
        FootHint::ServerError(e.to_string())
    } else if submitted && error_count > 0 {
        FootHint::Fix(error_count)
    } else if dirty {
        FootHint::Unsaved
    } else if customize {
        FootHint::Customize
    } else {
        FootHint::Empty
    }
}

/// Why a group name can't be used, if it can't.
pub(crate) fn group_name_clash(name: &str, taken: &[String]) -> Option<String> {
    let t = name.trim();
    let lower = t.to_lowercase();
    let clash = !t.is_empty()
        && taken
            .iter()
            .map(String::as_str)
            .chain(GROUPS)
            .any(|n| n.to_lowercase() == lower);
    clash.then(|| format!("A group named “{t}” already exists"))
}

/// Request that puts `agent` into `to`, or out of its group when `to` is `None`.
pub(crate) fn group_request(
    agent: &str,
    to: Option<&LibraryGroup>,
) -> (&'static str, String, Option<Value>) {
    match to {
        Some(g) => (
            "POST",
            format!("/library/groups/{}/agents", g.id),
            Some(json!({ "agent": agent })),
        ),
        None => ("DELETE", format!("/library/groups/agents/{agent}"), None),
    }
}

/// Toast text after moving an agent.
pub(crate) fn move_text(agent: &str, to: Option<&str>, from: Option<&str>) -> String {
    match to {
        Some(to) => format!("Moved {agent} to {to}"),
        None => format!("Removed {agent} from {}", from.unwrap_or("its group")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(id: &str, name: &str) -> LibraryGroup {
        LibraryGroup {
            id: id.into(),
            name: name.into(),
            agents: vec![],
        }
    }

    #[test]
    fn word_counts_and_labels() {
        assert_eq!(word_count("  a  b\nc\t"), 3);
        assert_eq!(words_label(0), "0 words");
        assert_eq!(words_label(1), "1 word");
        assert_eq!(words_label(2), "2 words");
        assert_eq!(words_label(999), "999 words");
        assert_eq!(words_label(1284), "1,284 words");
        assert_eq!(words_label(1_000_000), "1,000,000 words");
    }

    #[test]
    fn row_values() {
        let all: Vec<String> = TOOLS.iter().map(|s| s.to_string()).collect();
        assert_eq!(tools_value(&all), "All");
        assert_eq!(tools_value(&[]), "None");
        assert_eq!(tools_value(&all[..5]), format!("5 of {}", TOOLS.len()));
        let n = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(skills_value(&[]), "Add");
        assert_eq!(skills_value(&n(&["review"])), "review");
        assert_eq!(skills_value(&n(&["review", "tdd"])), "review, tdd");
        assert_eq!(
            skills_value(&n(&["review", "tdd", "a", "b"])),
            "review, tdd +2"
        );
    }

    #[test]
    fn footer_hint_priority() {
        use FootHint::*;
        assert_eq!(
            footer_hint(Some("boom"), true, 2, true, true),
            ServerError("boom".into())
        );
        assert_eq!(footer_hint(None, true, 2, true, true), Fix(2));
        assert_eq!(
            footer_hint(None, false, 2, true, true),
            Unsaved,
            "errors show only after a save attempt"
        );
        assert_eq!(footer_hint(None, true, 0, true, true), Unsaved);
        assert_eq!(footer_hint(None, false, 0, false, true), Customize);
        assert_eq!(footer_hint(None, false, 0, false, false), Empty);
        assert_eq!(fix_text(1), "Fix 1 field to save");
        assert_eq!(fix_text(2), "Fix 2 fields to save");
    }

    #[test]
    fn agent_names() {
        assert!(valid_agent_name("data-engineer"));
        assert!(valid_agent_name("a"));
        assert!(!valid_agent_name(""));
        assert!(!valid_agent_name("-x"));
        assert!(!valid_agent_name("Data"));
        assert!(!valid_agent_name("a b"));
        assert_eq!(slugify("Data Engineer!"), "data-engineer");
    }

    #[test]
    fn agent_form_errors() {
        let ex = vec!["Taken".to_string()];
        let e = agent_errors("", false, &ex, false, "sonnet", "");
        assert_eq!((e.count(), e.model), (2, None));
        let e = agent_errors("taken", false, &ex, false, "sonnet", "p");
        assert!(e.name.is_some(), "duplicate is case-insensitive");
        assert_eq!(
            agent_errors("taken", true, &ex, false, "sonnet", "p").count(),
            0
        );
        let e = agent_errors("ok", false, &[], true, "  ", "p");
        assert_eq!(e.model.as_deref(), Some("Choose a model"));
    }

    #[test]
    fn effort_resets_when_the_model_lacks_it() {
        let (e, note) = effort_after_model("haiku", false, "high");
        assert_eq!(e, "");
        assert!(note.contains("doesn't support high"));
        let (e, note) = effort_after_model("opus", false, "high");
        assert_eq!((e.as_str(), note.as_str()), ("high", ""));
        let (e, _) = effort_after_model("some-custom-model", true, "max");
        assert_eq!(e, "max", "custom models take every level");
    }

    #[test]
    fn group_names_clash_with_yours_and_built_ins_ignoring_case() {
        let taken = vec!["Release crew".to_string()];
        assert!(group_name_clash("release CREW", &taken).is_some());
        assert!(group_name_clash("engineering", &taken).is_some());
        assert!(group_name_clash("Fresh", &taken).is_none());
        assert!(group_name_clash("  ", &taken).is_none());
    }

    #[test]
    fn move_requests_and_text() {
        let g = group("g1", "Crew");
        let (m, r, b) = group_request("pm", Some(&g));
        assert_eq!((m, r.as_str()), ("POST", "/library/groups/g1/agents"));
        assert_eq!(b, Some(json!({ "agent": "pm" })));
        let (m, r, b) = group_request("pm", None);
        assert_eq!(
            (m, r.as_str(), b),
            ("DELETE", "/library/groups/agents/pm", None)
        );
        assert_eq!(move_text("pm", Some("Crew"), None), "Moved pm to Crew");
        assert_eq!(move_text("pm", None, Some("Crew")), "Removed pm from Crew");
    }
}
