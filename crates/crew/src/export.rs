//! Write the resolved agents as Claude Code subagents so the same roles work interactively.

use std::fs;
use std::path::Path;

use anyhow::Result;
use serde::Serialize;
use serde_yaml::Value;

use crate::library::{agent_to_markdown, load_project_agents};
use crate::types::Project;

#[derive(Serialize)]
pub struct ExportResult {
    pub dir: String,
    pub written: Vec<String>,
    pub skipped: Vec<String>,
}

pub fn export_claude_agents(project: &Project, overwrite: bool) -> Result<ExportResult> {
    let dir = Path::new(&project.path).join(".claude").join("agents");
    fs::create_dir_all(&dir)?;
    let (mut written, mut skipped) = (vec![], vec![]);
    for a in load_project_agents(project).values() {
        let file = dir.join(format!("{}.md", a.name));
        if file.exists() && !overwrite {
            skipped.push(a.name.clone());
            continue;
        }
        let tools = Value::String(a.tools.join(", "));
        fs::write(&file, agent_to_markdown(&a.name, &a.description, a.group.as_deref(), a.model.as_deref(), None, tools, &a.skills, &a.prompt))?;
        written.push(a.name.clone());
    }
    Ok(ExportResult { dir: dir.display().to_string(), written, skipped })
}
