// Mirrors the Rust types in crates/crew/src/types.rs (JSON shape of the API).
export type Layer = 'builtin' | 'global' | 'project';

export interface AgentDef {
  name: string;
  description: string;
  model?: string;
  effort?: string;
  tools: string[];
  /** Skills it uses; `source` is where to install one from (owner/repo, git URL or folder). */
  skills?: { name: string; source?: string; missing?: boolean }[];
  /** The group it belongs to, e.g. "Engineering"; absent = ungrouped. */
  group?: string;
  prompt: string;
  source: Layer;
  path: string;
  /** Layers this name is also defined in, lower priority first. */
  overrides: Layer[];
  /** Legacy; no longer sent. Projects opt in to library items instead. */
  disabled?: boolean;
}

/** One library (built-in/global) item as offered to a project; `added` = enabled in it. */
export interface CatalogItem {
  name: string;
  description: string;
  model?: string | null;
  effort?: string | null;
  source: 'builtin' | 'global';
  group?: string | null;
  added: boolean;
}

export type Theme = 'light' | 'dark' | 'system';
export type Accent = 'silver' | 'blue' | 'violet' | 'green' | 'orange' | 'rose';
export type Density = 'comfortable' | 'compact';
export type FontSize = 'small' | 'medium' | 'large';
export interface Settings {
  models: Record<string, string>;
  theme: Theme;
  accent: Accent;
  density: Density;
  fontSize: FontSize;
  reducedMotion: boolean;
  /** Model for agents with no model set anywhere else; null = Sonnet. */
  defaultModel: string | null;
  /** Most runs working at once (1-16). */
  maxParallelRuns: number;
  confirmDestructive: boolean;
  landingPage: LandingPage;
  /** Model for chat, the orchestrator and Generate with AI: opus, sonnet or haiku; null = follow the fallback. */
  chatModel?: string | null;
}
export type LandingPage = 'runs' | 'chat' | 'last';
export type AuthMethod = 'cli_login' | 'none';
export interface Connections {
  claude: { installed: boolean; version: string | null; authenticated: boolean; authMethod: AuthMethod; warning?: string };
  github: { ghInstalled: boolean; authenticated: boolean; source: 'gh' | 'token' | 'none'; account?: string };
}
export interface ClaudeTest { ok: boolean; message: string; authMethod: AuthMethod; durationMs: number }

export interface ProjectConfig {
  context?: string;
  testCommand?: string;
  /** Per-agent model override, e.g. { architect: opus }. */
  models?: Record<string, string>;
  /** Passed to `claude --setting-sources`. Default "project". */
  settingSources?: string;
  permissionMode?: string;
  /** Start the assistant's chat proposals immediately. Absent = false. */
  chatAutoStart?: boolean;
}

export interface Project {
  id: string;
  name: string;
  path: string;
  addedAt: string;
}

export type RunStatus =
  | 'queued' | 'running' | 'awaiting_approval' | 'completed' | 'failed' | 'cancelled' | 'interrupted';

export interface Invocation {
  id: string;
  agent: string;
  model: string;
  effort?: string;
  label: string;
  status: 'running' | 'done' | 'failed' | 'cancelled';
  startedAt: string;
  endedAt?: string;
  summary?: string;
  error?: string;
  /** OS pid while running; used to reap agents orphaned by a server crash. */
  pid?: number;
  /** Latest tool call while it runs, e.g. "Edit: src/app.ts". */
  activity?: string;
  /** When it last did something, while it runs. */
  activityAt?: string;
}

export interface FollowUp {
  n: number;
  message: string;
  createdAt: string;
  startCommit: string;
  /** Sent to the orchestrator. */
  delivered: boolean;
}

export interface Run {
  id: string;
  projectId: string;
  prompt: string;
  status: RunStatus;
  createdAt: string;
  updatedAt: string;
  baseBranch: string;
  baseCommit: string;
  baseDirty: boolean;
  branch: string;
  worktree: string;
  artifactsDir: string;
  modelOverride?: string;
  /** The orchestrator's session; follow-ups resume it. */
  sessionId?: string;
  /** The orchestrator's last report, or its question when the run needs you. */
  summary?: string;
  /** Lessons this run added: for one agent, or (no agent) for the whole team. */
  learned?: Learned[];
  /** How-to guides this run wrote or updated. */
  guides?: string[];
  /** The orchestrator's sessions and every agent call it made, in order. */
  invocations: Invocation[];
  error?: string;
  merged?: boolean;
  followUps?: FollowUp[];
  /** Latest tool call of any running agent, for live status lines. */
  activity?: string;
}

export interface LogEvent {
  ts: string;
  invocationId?: string;
  kind: 'text' | 'tool' | 'info' | 'error' | 'result';
  text: string;
}

// ---- chat
export interface ChatSummary {
  id: string;
  title: string;
  createdAt: string;
  updatedAt: string;
  streaming?: boolean;
  contextTokens?: number | null;
  contextWindow?: number | null;
  handoffAt?: string | null;
  compacting?: boolean;
  /** The model picked for this chat; null/absent = default. */
  model?: string | null;
  /** Server-resolved model alias for the next turn. */
  effectiveModel?: string;
}

export interface ToolUse {
  name: string;
  arg: string;
}

export interface Proposal {
  id: string;
  kind: 'run' | 'follow-up';
  prompt: string;
  targetRunId?: string;
  reason?: string;
  status: 'pending' | 'started' | 'dismissed';
  runId?: string;
  error?: string;
}

export type ChatMessage =
  | { kind: 'user'; id: string; ts: string; text: string }
  | { kind: 'assistant'; id: string; ts: string; text: string; tools: ToolUse[]; stopped: boolean }
  | { kind: 'error'; id: string; ts: string; text: string }
  | { kind: 'proposal'; id: string; ts: string; proposal: Proposal }
  | { kind: 'compacted'; id: string; ts: string; auto: boolean; pct?: number | null };

export interface ChatHandoff { content: string; updatedAt: string | null }

export type ChatEvent =
  | { kind: 'start'; messageId: string }
  | { kind: 'text'; messageId: string; delta: string }
  | { kind: 'tool'; messageId: string; name: string; arg: string }
  | { kind: 'message'; message: ChatMessage }
  | { kind: 'chat'; chat: ChatSummary }
  | { kind: 'done'; messageId: string; stopped: boolean; error?: string };

export interface GeneratedAgent {
  name: string;
  description: string;
  model: string;
  effort?: string;
  tools: string[];
  prompt: string;
}

export interface GenerateResult { agent: GeneratedAgent }

export interface ReviseRequest { name: string; instruction: string; projectId?: string; model?: string }

export interface Learned { agent?: string; rule: string }

/** What a project's agents have learned: rules for the whole team and for each agent. */
export interface Lessons { project: string[]; agents: Record<string, string[]> }

/** A how-to guide: how one kind of change is done in a project (a project skill kept by the orchestrator). */
export interface Guide { name: string; description: string; body: string }

/** Each agent's brief for a project: what it owns there, how it checks its work, the project's hard rules. */
export interface Briefs { agents: Record<string, string> }

/** A group you made in the Library; `agents` are agent names. */
export interface LibraryGroup { id: string; name: string; agents: string[] }

/** A run from the cross-project latest list. */
export type LatestRun = Run & { title: string; projectName: string; projectPath: string };

/** A skill in the global Library (`GET /library/skills`). */
export interface SkillSummary { name: string; description: string; scripts: string[]; source: string | null; attachedTo: string[] }
export interface SkillDetail extends SkillSummary { skillMd: string; files: string[] }
export interface SkillDraft { name: string; description: string; body: string }
export interface SkillPreviewItem { name: string; description: string; skillMd: string; files: string[]; scripts: string[]; exists: boolean }
export interface SkillPreview { id: string; source: string; resolved: string; sha: string | null; skills: SkillPreviewItem[] }
