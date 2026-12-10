//! Pure logic of the Skills page: names, validation, picker ordering.

use crate::types::SkillSummary;

/// Skill names: lowercase letters, digits and dashes, 2 to 60 characters.
pub(crate) fn valid_skill_name(s: &str) -> bool {
    let b = s.as_bytes();
    (2..=60).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// `Release Checklist` to `release-checklist`.
pub(crate) fn slug(s: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in s.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if dash && !out.is_empty() {
                out.push('-');
            }
            dash = false;
            out.push(c);
        } else {
            dash = true;
        }
    }
    out
}

/// SKILL.md without its `---` frontmatter: the editable instructions.
pub(crate) fn skill_body(md: &str) -> String {
    let rest = md
        .strip_prefix("---\n")
        .or_else(|| md.strip_prefix("---\r\n"));
    let Some(rest) = rest else {
        return md.trim_start_matches('\n').to_string();
    };
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end_matches(['\r', '\n']) == "---" {
            return rest[offset + line.len()..]
                .trim_start_matches('\n')
                .to_string();
        }
        offset += line.len();
    }
    md.trim_start_matches('\n').to_string()
}

/// Where a skill came from, as a card tag.
pub(crate) fn source_tag(s: &SkillSummary) -> &'static str {
    if s.source.is_some() {
        "From GitHub"
    } else {
        "Created by you"
    }
}

/// `https://github.com/a/b.git` to `github.com/a/b`.
pub(crate) fn host_of(url: &str) -> String {
    let u = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    u.strip_suffix(".git").unwrap_or(u).to_string()
}

/// Card meta line: origin host and how many agents use the skill.
pub(crate) fn card_meta(s: &SkillSummary) -> String {
    let n = s.attached_to.len();
    let uses = if n == 0 {
        "Not used yet".to_string()
    } else {
        format!("In use by {n} {}", if n == 1 { "agent" } else { "agents" })
    };
    match &s.source {
        Some(src) => format!("{} · {uses}", host_of(src)),
        None => uses,
    }
}

/// Validation of the skill form.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SkillErrors {
    /// Name problem.
    pub name: Option<String>,
    /// Description problem.
    pub description: Option<String>,
    /// Instructions problem.
    pub body: Option<String>,
}

impl SkillErrors {
    /// How many fields fail.
    pub fn count(&self) -> usize {
        [&self.name, &self.description, &self.body]
            .iter()
            .filter(|e| e.is_some())
            .count()
    }
}

/// Check the skill form fields.
pub(crate) fn skill_errors(
    name: &str,
    description: &str,
    body: &str,
    saved: bool,
    taken: &[String],
) -> SkillErrors {
    let t = name.trim();
    SkillErrors {
        name: if t.is_empty() {
            Some("Name is required".into())
        } else if !valid_skill_name(t) {
            Some(
                "Skill names use lowercase letters, numbers and dashes (e.g. release-checklist)"
                    .into(),
            )
        } else if !saved && taken.iter().any(|n| n == t) {
            Some(format!("A skill named “{t}” already exists"))
        } else {
            None
        },
        description: description
            .trim()
            .is_empty()
            .then(|| "Add what the skill should teach so agents know when to use it".to_string()),
        body: body
            .trim()
            .is_empty()
            .then(|| "Add instructions for the skill".to_string()),
    }
}

/// Attached skills after the picker's Done: ones gone from the library stay until their row is removed.
pub(crate) fn apply_picked(value: &[String], staged: &[String]) -> Vec<String> {
    value
        .iter()
        .filter(|n| staged.contains(n))
        .chain(staged.iter().filter(|n| !value.contains(n)))
        .cloned()
        .collect()
}

/// Picker order: attached skills first, then by name.
pub(crate) fn picker_order(skills: &[SkillSummary], value: &[String]) -> Vec<SkillSummary> {
    let mut v = skills.to_vec();
    v.sort_by(|a, b| {
        value
            .contains(&b.name)
            .cmp(&value.contains(&a.name))
            .then_with(|| a.name.cmp(&b.name))
    });
    v
}

/// Whether `s` matches a search `q` (name or description, case-insensitive).
pub(crate) fn matches_query(name: &str, description: &str, q: &str) -> bool {
    let q = q.trim().to_lowercase();
    q.is_empty() || format!("{name} {description}").to_lowercase().contains(&q)
}
/// Add `name` to `list`, or remove it if present.
pub(crate) fn toggle_in(list: &mut Vec<String>, name: &str) {
    if let Some(i) = list.iter().position(|n| n == name) {
        list.remove(i);
    } else {
        list.push(name.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sum(name: &str, source: Option<&str>, attached: usize) -> SkillSummary {
        SkillSummary {
            name: name.into(),
            description: format!("{name} desc"),
            scripts: vec![],
            source: source.map(str::to_string),
            attached_to: (0..attached).map(|i| format!("a{i}")).collect(),
        }
    }

    #[test]
    fn names_follow_the_backend_rule() {
        assert!(valid_skill_name("release-checklist"));
        assert!(valid_skill_name("a1"));
        assert!(!valid_skill_name("a"));
        assert!(!valid_skill_name("-ab"));
        assert!(!valid_skill_name("Ab"));
        assert!(!valid_skill_name(&"a".repeat(61)));
    }

    #[test]
    fn slug_collapses_and_trims() {
        assert_eq!(slug("  Release Checklist! "), "release-checklist");
        assert_eq!(slug("--a__b--"), "a-b");
        assert_eq!(slug("***"), "");
    }

    #[test]
    fn body_drops_frontmatter() {
        assert_eq!(skill_body("---\nname: x\n---\n\nDo it.\n"), "Do it.\n");
        assert_eq!(skill_body("---\r\nname: x\r\n---\r\nDo it."), "Do it.");
        assert_eq!(skill_body("\n\nplain"), "plain");
        assert_eq!(skill_body("---\nunterminated"), "---\nunterminated");
    }

    #[test]
    fn card_meta_counts_agents_and_shows_host() {
        assert_eq!(card_meta(&sum("a", None, 0)), "Not used yet");
        assert_eq!(card_meta(&sum("a", None, 1)), "In use by 1 agent");
        assert_eq!(
            card_meta(&sum("a", Some("https://github.com/o/r.git"), 2)),
            "github.com/o/r · In use by 2 agents"
        );
        assert_eq!(source_tag(&sum("a", Some("x"), 0)), "From GitHub");
    }

    #[test]
    fn form_errors() {
        let taken = vec!["dup".to_string()];
        let e = skill_errors("", "", "", false, &taken);
        assert_eq!(e.count(), 3);
        let e = skill_errors("dup", "d", "b", false, &taken);
        assert!(e.name.as_deref().unwrap_or("").contains("already exists"));
        assert_eq!(skill_errors("dup", "d", "b", true, &taken).count(), 0);
        assert!(
            skill_errors("Bad Name", "d", "b", false, &[])
                .name
                .is_some()
        );
    }

    #[test]
    fn picker_keeps_gone_skills_until_removed() {
        let value = vec!["gone".to_string(), "a".to_string()];
        let staged = vec!["a".to_string(), "b".to_string(), "gone".to_string()];
        assert_eq!(apply_picked(&value, &staged), ["gone", "a", "b"]);
        let staged = vec!["b".to_string()];
        assert_eq!(apply_picked(&value, &staged), ["b"]);
    }

    #[test]
    fn picker_lists_attached_first_then_by_name() {
        let all = vec![sum("c", None, 0), sum("a", None, 0), sum("b", None, 0)];
        let order = picker_order(&all, &["c".to_string()]);
        let names: Vec<_> = order.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["c", "a", "b"]);
    }

    #[test]
    fn search_matches_name_or_description() {
        assert!(matches_query("deploy", "ship it", "SHIP"));
        assert!(matches_query("deploy", "x", ""));
        assert!(!matches_query("deploy", "ship", "zzz"));
        let mut l = vec!["a".to_string()];
        toggle_in(&mut l, "b");
        toggle_in(&mut l, "a");
        assert_eq!(l, ["b"]);
    }
}
