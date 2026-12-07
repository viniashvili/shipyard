// Mirrors the Rust types in crates/crew/src/types.rs (JSON shape of the API).
export type Layer = 'builtin' | 'global' | 'project';

export interface AgentDef {
  name: string;
  description: string;
  model?: string;
  tools: string[];
  maxBudgetUsd?: number;
  prompt: string;
  source: Layer;
  path: string;
  /** Layers this name is also defined in, lower priority first. */
  overrides: Layer[];
}

export type OutputKind = 'criteria' | 'tasks' | 'verdict';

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
}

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
  status: 'pending' | 'pass' | 'fail';
  evidence?: string;
  coveredBy: string[];
}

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
}

export interface StageState {
  id: string;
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
}

export interface Triage {
  workflow: string;
  skipStages: string[];
  reasoning: string;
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
  /** Latest tool call of any running agent, for live status lines. */
  activity?: string;
}

export interface LogEvent {
  ts: string;
  invocationId?: string;
  kind: 'text' | 'tool' | 'info' | 'error' | 'result';
  text: string;
}
