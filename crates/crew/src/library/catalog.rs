//! The catalog: every library agent, flagged with whether a project has it.

use serde::Serialize;

use super::agents::{agent_names, load_agents};
use super::config::migrate_logged;
use crate::projects;
use crate::types::{Layer, Project};

/// One library agent as listed in the catalog.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CatalogItem {
    pub name: String,
    pub description: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub source: Layer,
    pub group: Option<String>,
    /// Whether the project has the agent (enabled, or defined in the project layer).
    pub added: bool,
}

/// Every builtin/global agent, flagged with whether the project has it.
pub fn catalog(project: &Project) -> Vec<CatalogItem> {
    migrate_logged(project);
    let enabled = projects::load_config(project)
        .enabled_agents
        .unwrap_or_default();
    let (_, project_layer) = agent_names(project);
    let added =
        |name: &str| enabled.iter().any(|n| n == name) || project_layer.iter().any(|n| n == name);
    load_agents(None)
        .into_values()
        .map(|a| CatalogItem {
            added: added(&a.name),
            name: a.name,
            description: a.description,
            model: a.model,
            effort: a.effort,
            source: a.source,
            group: a.group,
        })
        .collect()
}
