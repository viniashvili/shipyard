//! Pure logic of the edit-with-AI dialog: field diffs, collapsed diff rows, request body.
use super::{COLLAPSE_OVER, CONTEXT};
use crate::diff::{DiffKind, DiffLine, diff_list};
use crate::types::{AgentDef, AgentSkillRef, GeneratedAgent, Layer};
use serde_json::{Value, json};
use std::collections::HashSet;

/// Which fields of the definition differ.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FieldChanges {
    /// Description differs.
    pub description: bool,
    /// Model differs.
    pub model: bool,
    /// Effort differs.
    pub effort: bool,
    /// Tools differ.
    pub tools: bool,
    /// Skills differ.
    pub skills: bool,
    /// Prompt differs.
    pub prompt: bool,
}

impl FieldChanges {
    /// Number of changed fields.
    pub fn count(self) -> usize {
        [
            self.description,
            self.model,
            self.effort,
            self.tools,
            self.skills,
            self.prompt,
        ]
        .into_iter()
        .filter(|c| *c)
        .count()
    }

    /// `1 field changed` / `3 fields changed`.
    pub fn label(self) -> String {
        let n = self.count();
        format!("{n} {} changed", if n == 1 { "field" } else { "fields" })
    }

    /// Names of the unchanged fields, for the "Unchanged:" line.
    pub fn unchanged(self) -> Vec<&'static str> {
        [
            (self.description, "Description"),
            (self.model, "Model"),
            (self.effort, "Effort"),
            (self.tools, "Tools"),
            (self.skills, "Skills"),
            (self.prompt, "Prompt"),
        ]
        .into_iter()
        .filter(|(c, _)| !c)
        .map(|(_, n)| n)
        .collect()
    }
}

/// Compare the current definition with the AI's proposal.
pub fn fields_changed(a: &AgentDef, b: &GeneratedAgent) -> FieldChanges {
    let (removed, added) = diff_list(&a.tools, &b.tools);
    let (skills_removed, skills_added) =
        diff_list(&skill_names(&a.skills), &skill_names(&b.skills));
    FieldChanges {
        description: a.description != b.description,
        model: a.model.as_deref().unwrap_or("") != b.model,
        effort: a.effort.as_deref().unwrap_or("") != b.effort.as_deref().unwrap_or(""),
        tools: !removed.is_empty() || !added.is_empty(),
        skills: !skills_removed.is_empty() || !skills_added.is_empty(),
        prompt: a.prompt != b.prompt,
    }
}

/// The names of `skills`, in order.
pub fn skill_names(skills: &[AgentSkillRef]) -> Vec<String> {
    skills.iter().map(|s| s.name.clone()).collect()
}

/// Where Apply saves, in words.
pub fn saves_hint(current: &AgentDef, project_id: Option<&str>) -> String {
    if project_id.is_some() {
        if current.source == Layer::Project {
            "Applying replaces this project's definition.".into()
        } else {
            format!(
                "Applying creates a project copy of {}. The {} version isn't changed.",
                current.name,
                current.source.as_str()
            )
        }
    } else if current.source == Layer::Builtin {
        "Applying creates a global copy that overrides the built-in. The built-in itself isn't changed."
            .into()
    } else {
        "Applying replaces the global definition.".into()
    }
}

/// A row of the prompt diff: a line, or a collapsed run of unchanged lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    /// One line.
    Line(DiffLine),
    /// Hidden unchanged lines; `start` identifies the run for expanding it.
    Gap {
        /// Index of the run's first line in the full diff.
        start: usize,
        /// Number of hidden lines.
        hidden: usize,
    },
}

/// Collapse long unchanged runs (except the runs in `open`), keeping [`CONTEXT`] lines next to changes.
pub fn collapse_rows(lines: &[DiffLine], open: &HashSet<usize>) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].kind != DiffKind::Same {
            rows.push(Row::Line(lines[i].clone()));
            i += 1;
            continue;
        }
        let mut j = i;
        while j < lines.len() && lines[j].kind == DiffKind::Same {
            j += 1;
        }
        let run = &lines[i..j];
        if run.len() > COLLAPSE_OVER && !open.contains(&i) {
            let head = if i == 0 { 0 } else { CONTEXT };
            let tail = if j == lines.len() { 0 } else { CONTEXT };
            rows.extend(run[..head].iter().cloned().map(Row::Line));
            rows.push(Row::Gap {
                start: i,
                hidden: run.len() - head - tail,
            });
            rows.extend(run[run.len() - tail..].iter().cloned().map(Row::Line));
        } else {
            rows.extend(run.iter().cloned().map(Row::Line));
        }
        i = j;
    }
    rows
}

/// Gutter of a diff line.
pub fn diff_prefix(kind: DiffKind) -> &'static str {
    match kind {
        DiffKind::Add => "+ ",
        DiffKind::Del => "− ",
        DiffKind::Same => "  ",
    }
}

/// `(empty)`, `default`, ... for an empty value.
pub fn show(v: Option<&str>, empty: &str) -> String {
    match v {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => empty.to_string(),
    }
}

/// Body of `PUT /library/agents` that saves the proposal over `current`.
pub fn apply_body(current: &AgentDef, a: &GeneratedAgent, project_id: Option<&str>) -> Value {
    let mut agent = json!({
        "name": current.name, "description": a.description, "model": a.model, "tools": a.tools,
        "skills": a.skills, "prompt": a.prompt,
    });
    if let Some(e) = a.effort.as_ref().filter(|e| !e.is_empty()) {
        agent["effort"] = json!(e);
    }
    json!({ "layer": if project_id.is_some() { "project" } else { "global" }, "agent": agent })
}
