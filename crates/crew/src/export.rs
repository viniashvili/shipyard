//! Write the resolved agents as Claude Code subagents so the same roles work interactively.

use std::path::Path;

use anyhow::Result;
use serde::Serialize;
use serde_yaml::Value;

use crate::fsutil;
use crate::library::{agent_to_markdown, load_project_agents};
use crate::types::Project;

/// Outcome of an export: where the files went and which agents were written or left alone.
#[derive(Serialize)]
pub struct ExportResult {
    /// The `.claude/agents` directory.
    pub dir: String,
    /// Agents whose file was written.
    pub written: Vec<String>,
    /// Agents whose file already existed and was kept.
    pub skipped: Vec<String>,
}

/// Write the project's resolved agents to `.claude/agents`; existing files are kept unless `overwrite`.
pub fn export_claude_agents(project: &Project, overwrite: bool) -> Result<ExportResult> {
    let dir = Path::new(&project.path).join(".claude").join("agents");
    fsutil::ensure_dir(&dir)?;
    let (mut written, mut skipped) = (vec![], vec![]);
    for a in load_project_agents(project).values() {
        let file = dir.join(format!("{}.md", a.name));
        if file.exists() && !overwrite {
            skipped.push(a.name.clone());
            continue;
        }
        let tools = Value::String(a.tools.join(", "));
        let md = agent_to_markdown(
            &a.name,
            &a.description,
            a.group.as_deref(),
            a.model.as_deref(),
            None,
            tools,
            &a.skills,
            &a.prompt,
        );
        fsutil::write_atomic(&file, md.as_bytes())?;
        written.push(a.name.clone());
    }
    Ok(ExportResult {
        dir: dir.display().to_string(),
        written,
        skipped,
    })
}
