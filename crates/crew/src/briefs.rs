//! Agents tailored to a project: a short brief per agent (what it owns here, how to check its work, the project's
//! hard rules), written once from a read-only look at the code and given to the agent in every run. Kept in
//! Shipyard's data; regenerated on request from the Team tab.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Result, bail};
use indexmap::IndexMap;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::claude::{self, AgentCall};
use crate::fsutil::{read_json, write_json};
use crate::paths::{clip, orch_home};
use crate::types::AgentDef;

/// Longest brief kept for one agent.
const BRIEF_MAX: usize = 1500;

/// The briefs on disk: one short text per agent name, in `$ORCH_HOME/briefs/<project>.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Briefs {
    #[serde(default)]
    pub agents: IndexMap<String, String>,
}

static LOCK: Mutex<()> = Mutex::new(());

fn store_file(project_id: &str) -> PathBuf {
    orch_home()
        .join("briefs")
        .join(format!("{project_id}.json"))
}

/// The project's briefs (empty when none were written yet).
pub fn load(project_id: &str) -> Briefs {
    let _g = LOCK.lock();
    load_from(&store_file(project_id))
}

/// [`load`] off the async executor.
pub async fn load_async(project_id: &str) -> Briefs {
    let id = project_id.to_string();
    tokio::task::spawn_blocking(move || load(&id))
        .await
        .unwrap_or_default()
}

/// [`save`] off the async executor.
pub async fn save_async(project_id: &str, new: IndexMap<String, String>) -> Result<Briefs> {
    let id = project_id.to_string();
    tokio::task::spawn_blocking(move || save(&id, &new)).await?
}

/// Replace the briefs of the given agents (others stay).
pub fn save(project_id: &str, new: &IndexMap<String, String>) -> Result<Briefs> {
    let _g = LOCK.lock();
    let file = store_file(project_id);
    let mut briefs = load_from(&file);
    for (agent, brief) in new {
        briefs.agents.insert(agent.clone(), brief.clone());
    }
    write_json(&file, &briefs)?;
    Ok(briefs)
}

fn load_from(file: &Path) -> Briefs {
    read_json(file).unwrap_or_default()
}

/// Write briefs for `agents` from a read-only look at the project in `dir`.
pub async fn generate(
    dir: &Path,
    agents: &[&AgentDef],
    model: &str,
    log_file: PathBuf,
    cancel: CancellationToken,
) -> Result<IndexMap<String, String>> {
    if agents.is_empty() {
        return Ok(IndexMap::new());
    }
    let list = agents
        .iter()
        .map(|a| format!("- {}: {}", a.name, a.description))
        .collect::<Vec<_>>()
        .join("\n");
    let res = claude::run_agent(AgentCall {
        cwd: dir.to_path_buf(),
        system_prompt: SYSTEM.into(),
        prompt: format!("The agents to brief:\n{list}"),
        model: model.into(),
        effort: None,
        tools: ["Read", "Glob", "Grep"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
        add_dirs: vec![],
        json_schema: Some(schema()),
        setting_sources: "project".into(),
        permission_mode: "default".into(),
        log_file,
        cancel,
        on_activity: Arc::new(|_, _| {}),
        on_spawn: Arc::new(|_| {}),
        env: vec![],
        session: None,
        agents_file: None,
        settings_file: None,
        on_subagent: None,
    })
    .await;
    if !res.ok {
        bail!(
            "couldn't tailor the agents: {}",
            res.error.unwrap_or_default()
        );
    }
    Ok(parse(res.structured.as_ref(), agents))
}

const SYSTEM: &str = "You tailor a team of AI agents to one software project. Look at the project quickly, only as much as you need: the README, CLAUDE.md, package or build files, the folder layout and a few typical files.

Then write each listed agent's brief for this project, as 3 to 8 short bullet lines:
- What it owns here: the folders and files its kind of work touches, and what it must leave to others (only when the project has such a split).
- How it checks its work here: the exact commands (typecheck, lint, tests, how to run one test).
- Hard rules: commands it must never run (e.g. ones that drop data), conventions it must match, where config and secrets go.
For an adviser or other non-coding role, give the 2 to 4 facts about this product and stack that matter for its advice.

Only facts that are true in this repository, no general advice. Skip any line that doesn't apply rather than guessing.";

fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "briefs": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "agent": { "type": "string" },
                        "brief": { "type": "string", "description": "3 to 8 short markdown bullet lines." }
                    },
                    "required": ["agent", "brief"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["briefs"],
        "additionalProperties": false
    })
}

/// The briefs for the requested agents only, trimmed and capped.
fn parse(out: Option<&Value>, agents: &[&AgentDef]) -> IndexMap<String, String> {
    let mut briefs = IndexMap::new();
    for item in out
        .and_then(|v| v.get("briefs"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let (Some(agent), Some(brief)) = (
            item.get("agent").and_then(Value::as_str),
            item.get("brief").and_then(Value::as_str),
        ) else {
            continue;
        };
        let brief = brief.trim();
        if agents.iter().any(|a| a.name == agent) && !brief.is_empty() {
            briefs.insert(agent.to_string(), clip(brief, BRIEF_MAX));
        }
    }
    briefs
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn def(name: &str) -> AgentDef {
        AgentDef {
            name: name.into(),
            description: format!("{name} role"),
            model: None,
            effort: None,
            tools: vec![],
            skills: vec![],
            group: None,
            prompt: String::new(),
            source: crate::types::Layer::Builtin,
            path: String::new(),
            overrides: vec![],
        }
    }

    #[test]
    fn parse_keeps_only_requested_agents() {
        let (eng, tester) = (def("engineer"), def("tester"));
        let out = json!({ "briefs": [
            { "agent": "engineer", "brief": "  - Owns src/api\n- Check: `npm test`  " },
            { "agent": "stranger", "brief": "- nope" },
            { "agent": "tester", "brief": "   " }
        ] });
        let briefs = parse(Some(&out), &[&eng, &tester]);
        assert_eq!(briefs.len(), 1);
        assert_eq!(briefs["engineer"], "- Owns src/api\n- Check: `npm test`");
    }

    #[test]
    fn briefs_round_trip_and_merge() {
        let file =
            std::env::temp_dir().join(format!("shipyard-briefs-{}.json", std::process::id()));
        let _ = fs::remove_file(&file);
        assert_eq!(load_from(&file), Briefs::default());
        fs::write(&file, r#"{"agents":{"engineer":"- a"}}"#).unwrap();
        assert_eq!(load_from(&file).agents["engineer"], "- a");
        let _ = fs::remove_file(&file);
    }
}
