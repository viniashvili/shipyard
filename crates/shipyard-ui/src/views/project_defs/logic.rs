//! Pure logic of the project definitions page: catalog types, labels, grouping and card text.
use super::super::run_card::agent_label;
use crate::api::ApiError;
use crate::groups::by_group;
use crate::models::model_label;
use crate::types::{AgentDef, CatalogItem, Layer, Lessons};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// `GET /projects/:id/library/catalog`.
#[derive(Deserialize, Default)]
pub(super) struct Catalog {
    #[serde(default)]
    pub(super) items: Vec<CatalogItem>,
}

/// Where a piece of loaded data stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Load<T> {
    /// Requested.
    Loading,
    /// Arrived.
    Ready(T),
    /// The request failed with this message.
    Failed(String),
}

impl<T> Load<T> {
    /// `Ready` for an `Ok`, `Failed` with the message otherwise.
    pub fn from_result(r: Result<T, ApiError>) -> Self {
        match r {
            Ok(v) => Load::Ready(v),
            Err(e) => Load::Failed(e.message),
        }
    }
}

/// Parse an API reply into `T`.
pub(super) fn parse<T: DeserializeOwned>(res: Result<Value, ApiError>) -> Result<T, ApiError> {
    res.and_then(|v| {
        serde_json::from_value(v).map_err(|e| ApiError::new(format!("unexpected reply: {e}")))
    })
}

/// Label of an agent's origin on its card.
pub fn source_label(layer: Layer) -> &'static str {
    match layer {
        Layer::Project => "Project",
        Layer::Global => "Your library",
        Layer::Builtin => "Built-in",
    }
}

/// Library groups with agents this project lacks: `(group, names to add)`.
pub fn addable_groups(catalog: &[CatalogItem]) -> Vec<(String, Vec<String>)> {
    let grouped: Vec<CatalogItem> = catalog
        .iter()
        .filter(|c| c.group.as_deref().is_some_and(|g| !g.is_empty()))
        .cloned()
        .collect();
    by_group(&grouped)
        .into_iter()
        .map(|(g, list)| {
            let names = list
                .iter()
                .filter(|c| !c.added)
                .map(|c| c.name.clone())
                .collect::<Vec<_>>();
            (g, names)
        })
        .filter(|(_, names)| !names.is_empty())
        .collect()
}

/// Card footer: model, tool count (without the `Skill` tool) and lessons learned.
pub fn card_meta(def: &AgentDef, learned: usize) -> String {
    let model = def.model.as_deref().filter(|m| !m.is_empty()).map_or_else(
        || "default model".to_string(),
        |m| model_label(m).to_string(),
    );
    let tools = def.tools.iter().filter(|t| *t != "Skill").count();
    let learned = if learned > 0 {
        format!(" · {learned} learned")
    } else {
        String::new()
    };
    format!("{model} · {tools} tools{learned}")
}

/// "3 skills, 1 missing" under a card; `None` when the agent has no skills.
pub fn skills_meta(def: &AgentDef) -> Option<(String, bool)> {
    let n = def.skills.len();
    if n == 0 {
        return None;
    }
    let missing = def
        .skills
        .iter()
        .filter(|k| k.missing == Some(true))
        .count();
    let noun = if n == 1 { "skill" } else { "skills" };
    let tail = if missing > 0 {
        format!(", {missing} missing")
    } else {
        String::new()
    };
    Some((format!("{n} {noun}{tail}"), missing > 0))
}

/// A brief's first point, without its bullet and markup, as a one-line preview.
pub fn first_point(brief: &str) -> String {
    let line = brief.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let line = line.trim_start();
    let line = line
        .strip_prefix(['-', '*'])
        .map_or(line, |rest| rest.trim_start());
    line.chars().filter(|c| *c != '`' && *c != '*').collect()
}

/// Lessons to show: `(scope, label, rules)`: the whole team first, then each agent.
pub fn lesson_lists(l: &Lessons) -> Vec<(String, String, Vec<String>)> {
    let team = (!l.project.is_empty()).then(|| {
        (
            "project".to_string(),
            "Whole team".to_string(),
            l.project.clone(),
        )
    });
    team.into_iter()
        .chain(
            l.agents
                .iter()
                .map(|(a, rules)| (a.clone(), agent_label(a).to_string(), rules.clone())),
        )
        .collect()
}

/// Toast text after adding agents from the picker or a group.
pub fn added_text(names: &[String]) -> String {
    let noun = if names.len() == 1 { "agent" } else { "agents" };
    let list = if names.len() <= 3 {
        format!(": {}", names.join(", "))
    } else {
        String::new()
    };
    format!("Added {} {noun}{list}", names.len())
}

/// How many grid columns of at least 240px fit in `width` with 12px gaps.
pub fn grid_columns(width: f32) -> u16 {
    let cols = ((width + 12.0) / (240.0 + 12.0)).floor();
    // Truncation is the intent: cols is a small non-negative whole number.
    (cols.max(1.0)) as u16
}
