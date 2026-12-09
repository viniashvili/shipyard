//! Data model. Field names match the JSON the UI and the on-disk run files use (camelCase).

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

/// Where a library definition comes from; later layers override earlier ones.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Layer {
    Builtin,
    Global,
    Project,
}

impl Layer {
    pub fn as_str(self) -> &'static str {
        match self {
            Layer::Builtin => "builtin",
            Layer::Global => "global",
            Layer::Project => "project",
        }
    }
}

/// An agent as resolved from its definition file.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AgentDef {
    pub name: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    pub tools: Vec<String>,
    /// Skills the agent uses, offered for install when the agent is in a project.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<AgentSkill>,
    /// The group it belongs to, e.g. "Engineering"; None = ungrouped.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    pub prompt: String,
    pub source: Layer,
    pub path: String,
    /// Layers this name is also defined in, lower priority first.
    pub overrides: Vec<Layer>,
}

/// A skill an agent uses, and where to get it (anything Add skill accepts: owner/repo, a git URL, a folder).
/// No source: it must already be installed or be one of your personal skills.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AgentSkill {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// Parsed `.orchestrator/config.yaml`.
#[derive(Deserialize, Default, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectConfig {
    pub context: Option<String>,
    pub test_command: Option<String>,
    /// Per-agent model override, e.g. { architect: opus }.
    pub models: Option<IndexMap<String, String>>,
    /// Passed to `claude --setting-sources`. Default "project".
    pub setting_sources: Option<String>,
    pub permission_mode: Option<String>,
    /// Chat proposals start immediately instead of waiting for the user. Absent = false.
    pub chat_auto_start: Option<bool>,
    /// Compact a chat before the next message once its context is above the threshold. Absent = false.
    pub chat_auto_compact: Option<bool>,
    /// Context fill (percent) that triggers auto-compact. Absent = 80; read clamped to 50–95.
    pub chat_compact_threshold: Option<u32>,
    /// Library (built-in/global) agents enabled for this project. None = legacy config, migrated on first use.
    pub enabled_agents: Option<Vec<String>>,
    /// Legacy; read only by the migration to enabledAgents.
    pub disabled_agents: Option<Vec<String>>,
    /// Skills an agent starts with in this project, on top of its own `skills:` line, e.g. { tester: [e2e] }.
    pub agent_skills: Option<IndexMap<String, Vec<String>>>,
}

/// A registered project.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    pub path: String,
    pub added_at: String,
}

/// Lifecycle state of a run.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Queued,
    Running,
    AwaitingApproval,
    Completed,
    Failed,
    Cancelled,
    Interrupted,
}

/// State of one agent invocation within a run.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum InvocationStatus {
    Running,
    Done,
    Failed,
    Cancelled,
}

/// One agent's turn within a run.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Invocation {
    pub id: String,
    pub agent: String,
    pub model: String,
    /// Effort actually sent to the CLI (after the model-support check).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    pub label: String,
    pub status: InvocationStatus,
    pub started_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// OS pid while running; used to reap agents orphaned by a crash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// Latest tool call of this agent while it runs (e.g. "Edit: src/app.ts").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
    /// When it last did something (a tool call or text), while it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_at: Option<String>,
}

/// A message sent to a finished run's agent.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FollowUp {
    pub n: u32,
    pub message: String,
    pub created_at: String,
    /// Worktree HEAD when the follow-up was created.
    pub start_commit: String,
    /// Sent to the orchestrator.
    #[serde(default)]
    pub delivered: bool,
}

/// A run: one prompt worked on in its own git worktree.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub id: String,
    pub project_id: String,
    pub prompt: String,
    pub status: RunStatus,
    pub created_at: String,
    pub updated_at: String,
    pub base_branch: String,
    pub base_commit: String,
    #[serde(default)]
    pub base_dirty: bool,
    pub branch: String,
    pub worktree: String,
    pub artifacts_dir: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_override: Option<String>,
    /// The orchestrator's Claude Code session; follow-ups resume it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The orchestrator's last report: what was done, or its question when the run needs you.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Lessons this run added: for every agent, or for one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub learned: Vec<Learned>,
    /// How-to guides this run wrote or updated.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guides: Vec<String>,
    #[serde(default)]
    pub invocations: Vec<Invocation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged: Option<bool>,
    /// Latest tool call of any running agent, for live status lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub follow_ups: Vec<FollowUp>,
}

/// Kind of a run log event.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LogKind {
    Text,
    Tool,
    Info,
    Error,
    Result,
}

/// One line of a run's event log.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LogEvent {
    pub ts: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invocation_id: Option<String>,
    pub kind: LogKind,
    pub text: String,
}

/// A lesson a run added. `agent` is None for a rule every agent gets.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Learned {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    pub rule: String,
}

// Older runs saved plain strings (project rules).
impl<'de> Deserialize<'de> for Learned {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Any {
            Rule(String),
            Full {
                #[serde(default)]
                agent: Option<String>,
                rule: String,
            },
        }
        Ok(match Any::deserialize(d)? {
            Any::Rule(rule) => Learned { agent: None, rule },
            Any::Full { agent, rule } => Learned { agent, rule },
        })
    }
}
