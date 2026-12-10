//! JSON shapes of the API. Types that serialize both ways in `crew` are re-exported; the rest are
//! mirrored from the API's JSON (camelCase on the wire).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use crew::chat::{ChatMessage, Proposal, ProposalKind, ProposalStatus, ToolUse};
pub use crew::settings::{
    Accent, Density, FontSize, Landing as LandingPage, Settings, Theme as ThemeMode,
};
pub use crew::types::{
    FollowUp, Invocation, InvocationStatus, Layer, Learned, LogEvent, LogKind, Project, Run,
    RunStatus,
};

/// A registered project plus whether its folder still exists (`GET /projects`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRow {
    /// Project id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Absolute folder path.
    pub path: String,
    /// ISO timestamp.
    pub added_at: String,
    /// False when the folder was deleted or moved.
    pub exists: bool,
}

/// A skill an agent uses.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AgentSkillRef {
    /// Skill name.
    pub name: String,
    /// Where to install it from (owner/repo, git URL or folder).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Not installed anywhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing: Option<bool>,
}

/// An agent definition as the API returns it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgentDef {
    /// Name.
    pub name: String,
    /// One-line description.
    #[serde(default)]
    pub description: String,
    /// Model alias or id.
    #[serde(default)]
    pub model: Option<String>,
    /// Effort level.
    #[serde(default)]
    pub effort: Option<String>,
    /// Allowed tools.
    #[serde(default)]
    pub tools: Vec<String>,
    /// Skills it uses.
    #[serde(default)]
    pub skills: Vec<AgentSkillRef>,
    /// Group heading; none = ungrouped.
    #[serde(default)]
    pub group: Option<String>,
    /// System prompt.
    #[serde(default)]
    pub prompt: String,
    /// Layer it was loaded from.
    pub source: Layer,
    /// File path.
    #[serde(default)]
    pub path: String,
    /// Layers this name is also defined in, lower priority first.
    #[serde(default)]
    pub overrides: Vec<Layer>,
    /// Legacy; no longer sent.
    #[serde(default)]
    pub disabled: Option<bool>,
}

/// Where a catalog item comes from.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CatalogSource {
    /// Shipped with the app.
    Builtin,
    /// In the user's global library.
    Global,
}

/// A library agent as offered to a project; `added` = enabled in it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct CatalogItem {
    /// Name.
    pub name: String,
    /// Description.
    #[serde(default)]
    pub description: String,
    /// Model.
    #[serde(default)]
    pub model: Option<String>,
    /// Effort.
    #[serde(default)]
    pub effort: Option<String>,
    /// Origin.
    pub source: CatalogSource,
    /// Group.
    #[serde(default)]
    pub group: Option<String>,
    /// Enabled in the project.
    #[serde(default)]
    pub added: bool,
}

/// A group made in the Library; `agents` are agent names.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LibraryGroup {
    /// Group id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Member agent names.
    #[serde(default)]
    pub agents: Vec<String>,
}

/// `GET /library`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Library {
    /// All agents.
    #[serde(default)]
    pub agents: Vec<AgentDef>,
    /// User-made groups.
    #[serde(default)]
    pub groups: Option<Vec<LibraryGroup>>,
}

/// Per-project settings (`.orchestrator/config.yaml`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProjectConfig {
    /// Extra context for every agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    /// Command that runs the tests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_command: Option<String>,
    /// Per-agent model override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<BTreeMap<String, String>>,
    /// Passed to `claude --setting-sources`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setting_sources: Option<String>,
    /// Claude permission mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    /// Start chat proposals immediately.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_auto_start: Option<bool>,
    /// Compact a chat before the next message once above the threshold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_auto_compact: Option<bool>,
    /// Context fill (percent) that triggers auto-compact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_compact_threshold: Option<u32>,
}

/// How Claude is signed in.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AuthMethod {
    /// Signed in through the CLI.
    CliLogin,
    /// Not signed in.
    None,
}

/// Claude CLI status.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeConnection {
    /// CLI found.
    pub installed: bool,
    /// CLI version.
    #[serde(default)]
    pub version: Option<String>,
    /// Signed in.
    pub authenticated: bool,
    /// How.
    pub auth_method: AuthMethod,
    /// Non-fatal notice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// Where GitHub access comes from.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum GithubSource {
    /// The `gh` CLI.
    Gh,
    /// A token in the environment.
    Token,
    /// None.
    None,
}

/// GitHub status.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GithubConnection {
    /// `gh` found.
    pub gh_installed: bool,
    /// Signed in.
    pub authenticated: bool,
    /// Where from.
    pub source: GithubSource,
    /// Account name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
}

/// `GET /connections`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Connections {
    /// Claude CLI.
    pub claude: ClaudeConnection,
    /// GitHub.
    pub github: GithubConnection,
}

/// `POST /connections/claude/test`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeTest {
    /// Test succeeded.
    pub ok: bool,
    /// Result text.
    pub message: String,
    /// How Claude is signed in.
    pub auth_method: AuthMethod,
    /// Round-trip time.
    pub duration_ms: u64,
}

/// A run from the cross-project latest list.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LatestRun {
    /// The run.
    #[serde(flatten)]
    pub run: Run,
    /// Display title.
    pub title: String,
    /// Project name.
    pub project_name: String,
    /// Project folder.
    pub project_path: String,
}

/// A chat in the list and in live `chat` events.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChatSummary {
    /// Chat id.
    pub id: String,
    /// Title.
    pub title: String,
    /// ISO timestamp.
    pub created_at: String,
    /// ISO timestamp.
    pub updated_at: String,
    /// A reply is streaming.
    #[serde(default)]
    pub streaming: bool,
    /// Tokens in the context.
    #[serde(default)]
    pub context_tokens: Option<u64>,
    /// Model context window.
    #[serde(default)]
    pub context_window: Option<u64>,
    /// Last handoff write.
    #[serde(default)]
    pub handoff_at: Option<String>,
    /// Compaction in progress.
    #[serde(default)]
    pub compacting: bool,
    /// Model picked for this chat; none = default.
    #[serde(default)]
    pub model: Option<String>,
    /// Model alias for the next turn.
    #[serde(default)]
    pub effective_model: Option<String>,
}

/// A live chat event (`Msg::Chat`).
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ChatEvent {
    /// A reply started.
    Start {
        /// Message id.
        message_id: String,
    },
    /// Text appended to a reply.
    Text {
        /// Message id.
        message_id: String,
        /// Appended text.
        delta: String,
    },
    /// A tool call in a reply.
    Tool {
        /// Message id.
        message_id: String,
        /// Tool name.
        name: String,
        /// Tool argument.
        arg: String,
    },
    /// A whole message was added.
    Message {
        /// The message.
        message: ChatMessage,
    },
    /// The chat's summary changed.
    Chat {
        /// New summary.
        chat: ChatSummary,
    },
    /// A reply ended.
    Done {
        /// Message id.
        message_id: String,
        /// The user stopped it.
        #[serde(default)]
        stopped: bool,
        /// Error text.
        #[serde(default)]
        error: Option<String>,
    },
}

/// `GET /projects/:id/chats/:cid/handoff`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChatHandoff {
    /// Markdown.
    pub content: String,
    /// Last write.
    #[serde(default)]
    pub updated_at: Option<String>,
}

/// An agent the AI drafted.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct GeneratedAgent {
    /// Name.
    pub name: String,
    /// Description.
    pub description: String,
    /// Model.
    pub model: String,
    /// Effort.
    #[serde(default)]
    pub effort: Option<String>,
    /// Tools.
    #[serde(default)]
    pub tools: Vec<String>,
    /// Installed skills it preloads.
    #[serde(default)]
    pub skills: Vec<AgentSkillRef>,
    /// Prompt.
    pub prompt: String,
}

/// Result of Generate with AI.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct GenerateResult {
    /// The draft.
    pub agent: GeneratedAgent,
}

/// Body of Edit with AI.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReviseRequest {
    /// Agent name.
    pub name: String,
    /// What to change.
    pub instruction: String,
    /// Project context.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// Model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// What a project's agents have learned.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct Lessons {
    /// Rules for the whole team.
    #[serde(default)]
    pub project: Vec<String>,
    /// Rules per agent.
    #[serde(default)]
    pub agents: BTreeMap<String, Vec<String>>,
}

/// A how-to guide kept by the orchestrator.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Guide {
    /// Name.
    pub name: String,
    /// Description.
    pub description: String,
    /// Markdown body.
    pub body: String,
}

/// Each agent's brief for a project.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct Briefs {
    /// Brief by agent name.
    #[serde(default)]
    pub agents: BTreeMap<String, String>,
}

/// A skill in the global Library (`GET /library/skills`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SkillSummary {
    /// Name.
    pub name: String,
    /// Description.
    #[serde(default)]
    pub description: String,
    /// Script files.
    #[serde(default)]
    pub scripts: Vec<String>,
    /// Where it was installed from.
    #[serde(default)]
    pub source: Option<String>,
    /// Agents using it.
    #[serde(default)]
    pub attached_to: Vec<String>,
}

/// A skill with its files.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SkillDetail {
    /// Summary fields.
    #[serde(flatten)]
    pub summary: SkillSummary,
    /// `SKILL.md` contents.
    pub skill_md: String,
    /// All files.
    #[serde(default)]
    pub files: Vec<String>,
}

/// A skill being created.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SkillDraft {
    /// Name.
    pub name: String,
    /// Description.
    pub description: String,
    /// Body.
    pub body: String,
}

/// One skill found in a source being previewed.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SkillPreviewItem {
    /// Name.
    pub name: String,
    /// Description.
    #[serde(default)]
    pub description: String,
    /// `SKILL.md` contents.
    pub skill_md: String,
    /// Files.
    #[serde(default)]
    pub files: Vec<String>,
    /// Scripts.
    #[serde(default)]
    pub scripts: Vec<String>,
    /// Already installed.
    #[serde(default)]
    pub exists: bool,
}

/// Preview of a skill source before install.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SkillPreview {
    /// Preview id.
    pub id: String,
    /// What was asked for.
    pub source: String,
    /// What it resolved to.
    pub resolved: String,
    /// Commit sha.
    #[serde(default)]
    pub sha: Option<String>,
    /// Skills found.
    #[serde(default)]
    pub skills: Vec<SkillPreviewItem>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn project_row_parses() {
        let r: ProjectRow = serde_json::from_value(json!({
            "id": "p1", "name": "demo", "path": "/tmp/demo", "addedAt": "2026-01-01T00:00:00Z", "exists": true
        }))
        .expect("row");
        assert_eq!((r.id.as_str(), r.exists), ("p1", true));
    }

    #[test]
    fn chat_events_parse() {
        let e: ChatEvent =
            serde_json::from_value(json!({"kind": "text", "messageId": "m1", "delta": "hi"}))
                .expect("text");
        assert!(matches!(e, ChatEvent::Text { ref delta, .. } if delta == "hi"));
        let e: ChatEvent =
            serde_json::from_value(json!({"kind": "done", "messageId": "m1", "stopped": false}))
                .expect("done");
        assert!(matches!(e, ChatEvent::Done { error: None, .. }));
        let e: ChatEvent = serde_json::from_value(json!({
            "kind": "chat", "chat": {"id": "c", "title": "t", "createdAt": "a", "updatedAt": "b"}
        }))
        .expect("chat");
        assert!(matches!(e, ChatEvent::Chat { .. }));
        let e: ChatEvent = serde_json::from_value(json!({
            "kind": "message", "message": {"kind": "user", "id": "u", "ts": "x", "text": "hello"}
        }))
        .expect("message");
        assert!(matches!(
            e,
            ChatEvent::Message {
                message: ChatMessage::User { .. }
            }
        ));
    }

    #[test]
    fn settings_and_agent_defs_deserialize() {
        let s: Settings = serde_json::from_value(
            json!({"theme": "dark", "landingPage": "last", "chatModel": "opus"}),
        )
        .expect("settings");
        assert_eq!(
            (s.theme, s.landing_page),
            (ThemeMode::Dark, LandingPage::Last)
        );
        let a: AgentDef = serde_json::from_value(json!({
            "name": "tester", "description": "d", "tools": ["Read"], "prompt": "p", "source": "builtin", "path": "x", "overrides": ["global"],
            "skills": [{"name": "e2e", "missing": true}]
        }))
        .expect("agent");
        assert_eq!(a.source, Layer::Builtin);
        assert_eq!(a.skills[0].missing, Some(true));
    }

    #[test]
    fn latest_run_flattens_a_run() {
        let r: LatestRun = serde_json::from_value(json!({
            "id": "r1", "projectId": "p", "prompt": "x", "status": "awaiting_approval", "createdAt": "a", "updatedAt": "b",
            "baseBranch": "main", "baseCommit": "c", "branch": "b", "worktree": "w", "artifactsDir": "d", "invocations": [],
            "title": "T", "projectName": "N", "projectPath": "/p"
        }))
        .expect("latest");
        assert_eq!(
            (r.run.status, r.title.as_str()),
            (RunStatus::AwaitingApproval, "T")
        );
    }
}
