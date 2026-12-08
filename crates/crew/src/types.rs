//! Data model. Field names match the JSON the UI and the on-disk run files use (camelCase).

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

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
    pub prompt: String,
    pub source: Layer,
    pub path: String,
    /// Layers this name is also defined in, lower priority first.
    pub overrides: Vec<Layer>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum StageType {
    Agent,
    Fanout,
    Verify,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum OutputKind {
    Criteria,
    Tasks,
    Verdict,
    Followup,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct StageDef {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: StageType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix_agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub produces: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<OutputKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optional: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_parallel: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_iterations: Option<u32>,
}

impl StageDef {
    pub fn is_optional(&self) -> bool {
        self.optional == Some(true)
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowDef {
    pub name: String,
    pub description: String,
    pub stages: Vec<StageDef>,
    pub source: Layer,
    pub path: String,
    pub overrides: Vec<Layer>,
    pub raw: String,
}

#[derive(Deserialize, Default, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectConfig {
    pub context: Option<String>,
    pub test_command: Option<String>,
    pub default_workflow: Option<String>,
    /// Per-agent model override, e.g. { architect: opus }.
    pub models: Option<IndexMap<String, String>>,
    pub max_parallel_agents: Option<u32>,
    /// Split verification across parallel testers from this many criteria (default 8; 0 = never).
    pub parallel_verify_from: Option<u32>,
    /// "auto" (default): verification never stops for the user; what couldn't be verified is marked and the
    /// run completes. "pause": wait for the user to confirm or waive open criteria.
    pub review_mode: Option<String>,
    /// Most acceptance criteria a spec may have (default 10); follow-ups add at most half of it.
    pub max_criteria: Option<u32>,
    /// Starts the app for verification, e.g. `npm run dev -- --port $PORT`. Shipyard runs it in the run's worktree
    /// with a free port in `$PORT` (also substituted for `{PORT}`), waits for the port, and gives the tester its URL.
    pub preview_command: Option<String>,
    /// Paths (prefixes) that count as UI, e.g. [web/]. Absent = files with UI extensions (.tsx, .css, .vue, …).
    /// Browser checks only happen when the change touches one of them.
    pub ui_paths: Option<Vec<String>>,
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
    /// Library (built-in/global) workflows enabled for this project. None = legacy config.
    pub enabled_workflows: Option<Vec<String>>,
    /// Legacy; read only by the migration to enabledAgents.
    pub disabled_agents: Option<Vec<String>>,
}


#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    pub path: String,
    pub added_at: String,
}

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

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CriterionStatus {
    Pending,
    Pass,
    Fail,
    /// The tester could not verify it automatically, or thinks the criterion itself is wrong.
    NeedsReview,
    /// Dropped by the user during review.
    Waived,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Criterion {
    pub id: String,
    pub text: String,
    pub status: CriterionStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<String>,
    #[serde(default)]
    pub covered_by: Vec<String>,
    /// Set when the user decided this criterion during review ("confirmed" or "waived").
    /// Reviewed criteria are not re-verified or reset by later rounds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_note: Option<String>,
    /// Why the tester marked it needs_review: "not_run", "needs_human" or "criterion_wrong".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_reason: Option<String>,
    /// How it is checked: "code" (tests, commands, reading code), "service" (needs the app running) or "ui" (needs a browser).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
}

impl Criterion {
    pub fn new(id: String, text: String, covered_by: Vec<String>) -> Self {
        Self { id, text, status: CriterionStatus::Pending, evidence: None, covered_by, reviewed: None, review_note: None, review_reason: None, check: None }
    }

    /// Counts toward completion: verified, confirmed by the user, or waived by the user.
    pub fn resolved(&self) -> bool {
        matches!(self.status, CriterionStatus::Pass | CriterionStatus::Waived)
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TaskStatus {
    Pending,
    Running,
    Merging,
    Done,
    Failed,
    Blocked,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub title: String,
    pub description: String,
    pub agent: String,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub covers: Vec<String>,
    pub status: TaskStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Follow-up number this task belongs to; none for the original plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_up: Option<u32>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StageStatus {
    Pending,
    Running,
    AwaitingApproval,
    Done,
    Failed,
    Skipped,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct StageState {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: StageType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    pub status: StageStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// When the stage started waiting for the user (approval or review); None while agents work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub awaiting_since: Option<String>,
    /// Criteria that already got a verdict in an interrupted verification attempt; the next
    /// attempt skips them instead of starting over.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub partial_verdicts: Vec<String>,
    #[serde(default)]
    pub feedback: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iterations: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum InvocationStatus {
    Running,
    Done,
    Failed,
    Cancelled,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Invocation {
    pub id: String,
    pub agent: String,
    pub model: String,
    /// Effort actually sent to the CLI (after the model-support check).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    pub stage_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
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
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Triage {
    pub workflow: String,
    pub skip_stages: Vec<String>,
    pub reasoning: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FollowUp {
    pub n: u32,
    pub message: String,
    pub created_at: String,
    /// Worktree HEAD when the follow-up was created.
    pub start_commit: String,
    /// Set by the follow-up spec stage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub large: Option<bool>,
    #[serde(default)]
    pub stage_ids: Vec<String>,
    /// How the follow-up was read: stages resumed or skipped, new work or not, its size. Unset until decided
    /// at the start of execution.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<FollowUpRoute>,
    /// The size the user chose when sending it. None = auto (the router decides).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_size: Option<FollowUpSize>,
    /// Agent for a small follow-up's build step and fixes: the one that built most of the run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builder: Option<String>,
}

/// Small: spec → build by one engineer → verify. Full: the run's whole workflow again, for this message.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FollowUpSize {
    Small,
    Full,
}

/// How a follow-up on a stopped run continues: unfinished stages run again unless listed in
/// `skipped`; the follow-up's own spec/build/verify stages only run when `new_work`.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FollowUpRoute {
    /// Unfinished stages that run again, with the follow-up message as a note from the user.
    #[serde(default)]
    pub resumed: Vec<String>,
    #[serde(default)]
    pub skipped: Vec<String>,
    pub new_work: bool,
    /// Size of the new work. None on follow-ups from before sizes existed (they ran small).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<FollowUpSize>,
    #[serde(default)]
    pub reasoning: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub id: String,
    pub project_id: String,
    pub prompt: String,
    pub requested_workflow: String,
    pub workflow: String,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub triage: Option<Triage>,
    #[serde(default)]
    pub stages: Vec<StageState>,
    #[serde(default)]
    pub tasks: Vec<Task>,
    #[serde(default)]
    pub criteria: Vec<Criterion>,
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

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LogKind {
    Text,
    Tool,
    Info,
    Error,
    Result,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LogEvent {
    pub ts: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invocation_id: Option<String>,
    pub kind: LogKind,
    pub text: String,
}
