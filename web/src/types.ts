// Mirrors the Rust types in crates/crew/src/types.rs (JSON shape of the API).
export type Layer = 'builtin' | 'global' | 'project';

export interface AgentDef {
  name: string;
  description: string;
  model?: string;
  effort?: string;
  tools: string[];
  maxBudgetUsd?: number;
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
  added: boolean;
  stages: string[];
  agents: string[];
}

export type OutputKind = 'criteria' | 'tasks' | 'verdict' | 'followup';

export interface StageDef {
  id: string;
  type: 'agent' | 'fanout' | 'verify';
  agent?: string;
  fixAgent?: string;
  produces?: string[];
  output?: OutputKind;
  approval?: boolean;
  optional?: boolean;
  instructions?: string;
  maxParallel?: number;
  maxIterations?: number;
}

export interface WorkflowDef {
  name: string;
  description: string;
  stages: StageDef[];
  source: Layer;
  path: string;
  overrides: Layer[];
  raw: string;
  /** Set by the server when a stage uses an agent hidden by the library mode. */
  warnings?: string[];
}

export type LibraryMode = 'starter' | 'full' | 'empty';
export type Theme = 'light' | 'dark' | 'system';
export type Accent = 'blue' | 'violet' | 'green' | 'orange' | 'rose';
export type Density = 'comfortable' | 'compact';
export type FontSize = 'small' | 'medium' | 'large';
export type SkippableStage = 'design' | 'review';
export interface Settings {
  libraryMode: LibraryMode;
  onboardingCompleted: boolean;
  /** 'auto' or a workflow name. */
  defaultWorkflow: string;
  models: Record<string, string>;
  skipStages: SkippableStage[];
  theme: Theme;
  accent: Accent;
  density: Density;
  fontSize: FontSize;
  reducedMotion: boolean;
  /** Model for agents with no model set anywhere else; null = Sonnet. */
  defaultModel: string | null;
  /** Most agents running at once (1-16). */
  maxParallelRuns: number;
  confirmDestructive: boolean;
  landingPage: LandingPage;
}
export type LandingPage = 'runs' | 'chat' | 'last';
export interface UsagePeriod { costUsd: number; calls: number; runs: number }
export interface UsageRow { name: string; costUsd: number; calls: number }
export interface Usage {
  today: UsagePeriod; last7Days: UsagePeriod; allTime: UsagePeriod;
  byAgent: UsageRow[]; byModel: UsageRow[];
  creditsAvailable: boolean; creditsNote: string;
}
export type ModePreview = Record<LibraryMode, { agents: string[]; workflows: string[] }>;
export type AuthMethod = 'api_key' | 'cli_login' | 'none';
export interface Connections {
  claude: { installed: boolean; version: string | null; authenticated: boolean; authMethod: AuthMethod; warning?: string };
  github: { ghInstalled: boolean; authenticated: boolean; source: 'gh' | 'token' | 'none'; account?: string };
}
export interface ClaudeTest { ok: boolean; message: string; authMethod: AuthMethod; durationMs: number }

export interface ProjectConfig {
  context?: string;
  testCommand?: string;
  defaultWorkflow?: string;
  /** Per-agent model override, e.g. { architect: opus }. */
  models?: Record<string, string>;
  budgetUsd?: number;
  maxParallelAgents?: number;
  /** Passed to `claude --setting-sources`. Default "project". */
  settingSources?: string;
  permissionMode?: string;
  /** Starts the app for verification; Shipyard gives it a free port in $PORT / {PORT}. */
  previewCommand?: string;
  /** Path prefixes that count as UI; browser checks only run when a change touches them. */
  uiPaths?: string[];
  /** Start the lead's chat proposals immediately. Absent = false. */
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

export interface Criterion {
  id: string;
  text: string;
  status: 'pending' | 'pass' | 'fail' | 'needs_review' | 'waived';
  evidence?: string;
  coveredBy: string[];
  /** Set when you decided it during review; reviewed criteria aren't re-verified. */
  reviewed?: 'confirmed' | 'waived' | 'superseded' | 'auto';
  reviewNote?: string;
  /** Why the tester wants a person: not_run, needs_human or criterion_wrong. */
  reviewReason?: 'not_run' | 'needs_human' | 'criterion_wrong';
  /** How the tester checks it: code (tests, commands), service (app running) or ui (browser). */
  check?: 'code' | 'service' | 'ui';
}

/** Passed, confirmed by you, or waived by you. */
export const resolved = (c: Criterion) => c.status === 'pass' || c.status === 'waived';

export interface Task {
  id: string;
  title: string;
  description: string;
  agent: string;
  dependsOn: string[];
  covers: string[];
  status: 'pending' | 'running' | 'merging' | 'done' | 'failed' | 'blocked';
  branch?: string;
  attempts: number;
  error?: string;
  summary?: string;
  /** Set on tasks created by follow-up N's plan stage. */
  followUp?: number;
}

export interface StageState {
  id: string;
  /** When it started waiting for you (approval or review). */
  awaitingSince?: string;
  type: StageDef['type'];
  agent?: string;
  status: 'pending' | 'running' | 'awaiting_approval' | 'done' | 'failed' | 'skipped';
  startedAt?: string;
  endedAt?: string;
  error?: string;
  feedback: string[];
  iterations?: number;
  summary?: string;
}

export interface Invocation {
  id: string;
  agent: string;
  model: string;
  effort?: string;
  stageId: string;
  taskId?: string;
  label: string;
  status: 'running' | 'done' | 'failed' | 'cancelled';
  startedAt: string;
  endedAt?: string;
  costUsd?: number;
  summary?: string;
  error?: string;
  /** OS pid while running; used to reap agents orphaned by a server crash. */
  pid?: number;
  /** Latest tool call while it runs, e.g. "Edit: src/app.ts". */
  activity?: string;
}

export interface Triage {
  workflow: string;
  skipStages: string[];
  reasoning: string;
}

export interface FollowUp {
  n: number;
  message: string;
  createdAt: string;
  startCommit: string;
  /** Set by the follow-up spec stage. */
  large?: boolean;
  stageIds: string[];
}

export interface Run {
  id: string;
  projectId: string;
  prompt: string;
  requestedWorkflow: string;
  workflow: string;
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
  triage?: Triage;
  stages: StageState[];
  tasks: Task[];
  criteria: Criterion[];
  invocations: Invocation[];
  costUsd: number;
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
  costUsd: number;
  streaming?: boolean;
  contextTokens?: number | null;
  contextWindow?: number | null;
  handoffAt?: string | null;
  compacting?: boolean;
}

export interface ToolUse {
  name: string;
  arg: string;
}

export interface Proposal {
  id: string;
  kind: 'run' | 'follow-up';
  prompt: string;
  workflow?: string;
  targetRunId?: string;
  reason?: string;
  status: 'pending' | 'started' | 'dismissed';
  runId?: string;
  error?: string;
}

export type ChatMessage =
  | { kind: 'user'; id: string; ts: string; text: string }
  | { kind: 'assistant'; id: string; ts: string; text: string; tools: ToolUse[]; costUsd: number; stopped: boolean }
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
  | { kind: 'done'; messageId: string; stopped: boolean; costUsd: number; error?: string };

export interface GeneratedAgent {
  name: string;
  description: string;
  model: string;
  effort?: string;
  tools: string[];
  maxBudgetUsd?: number;
  prompt: string;
}

export type GenerateResult =
  | { kind: 'agent'; agent: GeneratedAgent }
  | { kind: 'workflow'; raw: string; workflow: { name: string; description: string; stages: unknown[] }; missingAgents: string[] };

export interface ReviseRequest { kind: 'agent' | 'workflow'; name: string; instruction: string; projectId?: string; model?: string }
