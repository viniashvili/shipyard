import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { WORKTREES_ROOT, ensureDir, projectRunsDir } from '../paths.ts';
import { getProject, loadConfig } from '../projects.ts';
import { loadAgents, loadWorkflows } from '../library.ts';
import * as g from '../git.ts';
import { runAgent, type AgentResult } from '../claude.ts';
import { criteriaSchema, tasksSchema, triageSchema, verdictSchema } from '../schemas.ts';
import { store } from './store.ts';
import type {
  AgentDef, Criterion, Invocation, Project, ProjectConfig, Run, StageDef, StageState, Task, WorkflowDef,
} from '../types.ts';

class StageError extends Error {}
class StopRun extends Error {}

class Semaphore {
  private queue: (() => void)[] = [];
  constructor(private free: number) {}
  async acquire() {
    if (this.free > 0) {
      this.free--;
      return;
    }
    await new Promise<void>((r) => this.queue.push(r));
  }
  release() {
    const next = this.queue.shift();
    if (next) next();
    else this.free++;
  }
}

/** Caps agents across all runs on this machine. */
const globalSlots = new Semaphore(Number(process.env.ORCH_MAX_AGENTS ?? 6));
const active = new Set<string>();
const controllers = new Map<string, Set<AbortController>>();
/** Why a run must stop (user cancel, budget). Checked before every agent starts. */
const stopReason = new Map<string, { status: 'cancelled' | 'failed'; message: string }>();

function stopRun(runId: string, status: 'cancelled' | 'failed', message: string) {
  stopReason.set(runId, { status, message });
  for (const c of controllers.get(runId) ?? []) c.abort();
}

interface Ctx {
  run: Run;
  project: Project;
  config: ProjectConfig;
  agents: Map<string, AgentDef>;
  workflows: Map<string, WorkflowDef>;
  slots: Semaphore;
}

const now = () => new Date().toISOString();
const clip = (s: string, n: number) => (s.length > n ? `${s.slice(0, n)}…` : s);

function context(run: Run): Ctx {
  const project = getProject(run.projectId);
  const config = loadConfig(project);
  return {
    run,
    project,
    config,
    agents: loadAgents(project.path),
    workflows: loadWorkflows(project.path).workflows,
    slots: new Semaphore(Math.max(1, config.maxParallelAgents ?? 3)),
  };
}

// ---------------------------------------------------------------- public API

export async function createRun(opts: { projectId: string; prompt: string; workflow?: string; modelOverride?: string }) {
  const project = getProject(opts.projectId);
  const config = loadConfig(project);
  const requested = opts.workflow || config.defaultWorkflow || 'auto';
  if (requested !== 'auto' && !loadWorkflows(project.path).workflows.has(requested)) {
    throw new Error(`unknown workflow "${requested}"`);
  }
  if (!opts.prompt.trim()) throw new Error('prompt is empty');

  const stamp = new Date().toISOString().replace(/[-:T]/g, '').slice(0, 14);
  const id = `${stamp}-${crypto.randomBytes(2).toString('hex')}`;
  const dir = ensureDir(path.join(projectRunsDir(project.path), id));
  const artifactsDir = ensureDir(path.join(dir, 'artifacts'));
  const branch = `orch/${id}/main`;
  const worktree = path.join(WORKTREES_ROOT, project.id, id, 'main');
  const baseCommit = await g.headCommit(project.path);
  const run: Run = {
    id,
    projectId: project.id,
    prompt: opts.prompt.trim(),
    requestedWorkflow: requested,
    workflow: requested === 'auto' ? '' : requested,
    status: 'queued',
    createdAt: now(),
    updatedAt: now(),
    baseBranch: await g.currentBranch(project.path),
    baseCommit,
    baseDirty: await g.isDirty(project.path),
    branch,
    worktree,
    artifactsDir,
    modelOverride: opts.modelOverride || undefined,
    stages: [],
    tasks: [],
    criteria: [],
    invocations: [],
    costUsd: 0,
  };
  await g.addWorktree(project.path, worktree, branch, baseCommit);
  store.create(run, dir);
  if (run.baseDirty) {
    store.log(id, { kind: 'info', text: `Note: ${project.path} has uncommitted changes; the run starts from the last commit (${baseCommit.slice(0, 8)}) and does not include them.` });
  }
  void execute(id);
  return run;
}

export function approve(runId: string) {
  const run = store.get(runId);
  const st = run.stages.find((s) => s.status === 'awaiting_approval');
  if (!st) throw new Error('nothing is waiting for approval');
  st.status = 'done';
  st.endedAt = now();
  store.log(runId, { kind: 'info', text: `Stage "${st.id}" approved.` });
  store.save(run);
  void execute(runId);
}

export function reject(runId: string, feedback: string) {
  const run = store.get(runId);
  const st = run.stages.find((s) => s.status === 'awaiting_approval');
  if (!st) throw new Error('nothing is waiting for approval');
  if (!feedback.trim()) throw new Error('say what should change');
  st.feedback.push(feedback.trim());
  st.status = 'pending';
  store.log(runId, { kind: 'info', text: `Stage "${st.id}" sent back with feedback: ${feedback.trim()}` });
  store.save(run);
  void execute(runId);
}

export function cancel(runId: string) {
  const run = store.get(runId);
  if (['completed', 'failed', 'cancelled'].includes(run.status)) return;
  stopRun(runId, 'cancelled', 'cancelled by user');
  if (!active.has(runId)) {
    run.status = 'cancelled';
    store.save(run);
  }
  store.log(runId, { kind: 'info', text: 'Run cancelled.' });
}

export function resume(runId: string) {
  const run = store.get(runId);
  if (active.has(runId)) throw new Error('run is already executing');
  if (!['failed', 'interrupted', 'cancelled'].includes(run.status)) throw new Error(`cannot resume a ${run.status} run`);
  for (const s of run.stages) {
    if (s.status === 'failed' || s.status === 'running') {
      s.status = 'pending';
      s.error = undefined;
      s.iterations = 0;
    }
  }
  for (const t of run.tasks) {
    if (t.status !== 'done') {
      t.status = 'pending';
      t.error = undefined;
      t.attempts = 0;
    }
  }
  run.error = undefined;
  store.log(runId, { kind: 'info', text: 'Resuming run.' });
  store.save(run);
  void execute(runId);
}

export async function mergeRun(runId: string) {
  const run = store.get(runId);
  const project = getProject(run.projectId);
  if (run.status !== 'completed') throw new Error('only completed runs can be merged — resume or fix it first');
  if (run.merged) throw new Error('already merged');
  if (await g.isDirty(project.path)) throw new Error(`${project.path} has uncommitted changes; commit or stash them first`);
  const current = await g.currentBranch(project.path);
  if (current !== run.baseBranch) throw new Error(`check out "${run.baseBranch}" in ${project.path} first (currently on "${current}")`);
  const r = await g.merge(project.path, run.branch, `Merge orchestrator run ${run.id}: ${clip(run.prompt.split('\n')[0], 60)}`);
  if (!r.ok) {
    await g.abortMerge(project.path);
    throw new Error(`merge conflicts in: ${r.conflicts.join(', ')} — merge ${run.branch} manually`);
  }
  run.merged = true;
  store.log(runId, { kind: 'info', text: `Merged ${run.branch} into ${run.baseBranch}.` });
  store.save(run);
}

export async function deleteRun(runId: string) {
  const run = store.get(runId);
  if (active.has(runId)) throw new Error('cancel the run first');
  const project = getProject(run.projectId);
  const runWt = path.join(WORKTREES_ROOT, project.id, run.id);
  for (const t of run.tasks) {
    await g.removeWorktree(project.path, path.join(runWt, `t-${t.id}`));
    await g.deleteBranch(project.path, `orch/${run.id}/t-${t.id}`);
  }
  await g.removeWorktree(project.path, run.worktree);
  await g.deleteBranch(project.path, run.branch);
  fs.rmSync(runWt, { recursive: true, force: true });
  fs.rmSync(store.dir(runId), { recursive: true, force: true });
  store.forget(runId);
}

export async function runDiff(runId: string) {
  const run = store.get(runId);
  return g.diff(getProject(run.projectId).path, run.baseCommit, run.branch);
}

// ---------------------------------------------------------------- execution

async function execute(runId: string) {
  if (active.has(runId)) return;
  active.add(runId);
  stopReason.delete(runId);
  const run = store.get(runId);
  run.status = 'running';
  run.error = undefined;
  store.save(run);
  try {
    const ctx = context(run);
    await triage(ctx);
    const wf = ctx.workflows.get(run.workflow);
    if (!wf) throw new StopRun(`workflow "${run.workflow}" no longer exists`);
    syncStages(run, wf);
    store.save(run);

    for (const def of wf.stages) {
      const st = run.stages.find((s) => s.id === def.id)!;
      if (st.status === 'done' || st.status === 'skipped') continue;
      if (st.status === 'awaiting_approval') {
        run.status = 'awaiting_approval';
        store.save(run);
        return;
      }
      st.status = 'running';
      st.startedAt = now();
      st.error = undefined;
      store.log(run.id, { kind: 'info', text: `▶ Stage "${def.id}" (${def.type}${def.agent ? `: ${def.agent}` : ''})` });
      store.save(run);
      try {
        if (def.type === 'agent') await agentStage(ctx, def, st);
        else if (def.type === 'fanout') await fanoutStage(ctx, def, st);
        else await verifyStage(ctx, def, st);
      } catch (e) {
        st.status = 'failed';
        st.endedAt = now();
        st.error = (e as Error).message;
        throw e;
      }
      if (def.approval) {
        st.status = 'awaiting_approval';
        run.status = 'awaiting_approval';
        store.log(run.id, { kind: 'info', text: `⏸ Stage "${def.id}" is waiting for your approval.` });
        store.save(run);
        return;
      }
      st.status = 'done';
      st.endedAt = now();
      store.save(run);
    }

    const unmet = run.criteria.filter((c) => c.status !== 'pass');
    if (unmet.length) {
      run.status = 'failed';
      run.error = `unverified acceptance criteria: ${unmet.map((c) => c.id).join(', ')}`;
    } else {
      run.status = 'completed';
      store.log(run.id, { kind: 'info', text: `✔ Run completed. Review branch ${run.branch} and merge when ready.` });
    }
    store.save(run);
  } catch (e) {
    const reason = stopReason.get(runId);
    run.status = reason?.status ?? 'failed';
    run.error = reason?.message ?? (e as Error).message;
    for (const inv of run.invocations) if (inv.status === 'running') inv.status = 'cancelled';
    store.log(run.id, { kind: 'error', text: run.error });
    store.save(run);
  } finally {
    if (run.activity) {
      run.activity = undefined;
      store.save(run);
    }
    controllers.delete(runId);
    active.delete(runId);
  }
}

function syncStages(run: Run, wf: WorkflowDef) {
  const skip = new Set(run.triage?.skipStages ?? []);
  run.stages = wf.stages.map((def): StageState => {
    const prev = run.stages.find((s) => s.id === def.id);
    if (prev) return prev;
    return {
      id: def.id,
      type: def.type,
      agent: def.agent,
      status: def.optional && skip.has(def.id) ? 'skipped' : 'pending',
      feedback: [],
    };
  });
}

async function triage(ctx: Ctx) {
  const { run, workflows } = ctx;
  if (run.triage || (run.workflow && run.stages.length)) return;
  const candidates = run.requestedWorkflow === 'auto' ? [...workflows.values()] : [workflows.get(run.requestedWorkflow)!];
  const optional = [...new Set(candidates.flatMap((w) => w.stages.filter((s) => s.optional).map((s) => s.id)))];
  if (run.requestedWorkflow !== 'auto' && !optional.length) {
    run.workflow = run.requestedWorkflow;
    return;
  }
  if (!ctx.agents.has('lead')) {
    run.workflow = run.requestedWorkflow === 'auto' ? (workflows.has('feature') ? 'feature' : candidates[0].name) : run.requestedWorkflow;
    run.triage = { workflow: run.workflow, skipStages: [], reasoning: 'no lead agent defined; default workflow used' };
    return;
  }
  const list = candidates
    .map((w) => `- **${w.name}** — ${w.description}\n  stages: ${w.stages.map((s) => `${s.id}${s.optional ? ' (optional)' : ''}`).join(' → ')}`)
    .join('\n');
  const res = await invoke(ctx, {
    agent: 'lead',
    stageId: 'triage',
    label: 'Triage request',
    cwd: run.worktree,
    schema: triageSchema(candidates.map((w) => w.name), optional),
    prompt: `# Request\n${run.prompt}\n\n# Workflows you can choose from\n${list}\n\nPick the workflow and list the optional stages to skip (only ones marked optional). Return structured output.`,
  });
  if (!res.ok) throw new StopRun(`triage failed: ${res.error}`);
  const out = res.structured as { workflow: string; skipStages: string[]; reasoning: string };
  const chosen = workflows.get(out.workflow) ?? candidates[0];
  const allowed = new Set(chosen.stages.filter((s) => s.optional).map((s) => s.id));
  run.workflow = chosen.name;
  run.triage = { workflow: chosen.name, skipStages: (out.skipStages ?? []).filter((s) => allowed.has(s)), reasoning: out.reasoning };
  store.log(run.id, {
    kind: 'info',
    text: `Lead chose workflow "${chosen.name}"${run.triage.skipStages.length ? `, skipping ${run.triage.skipStages.join(', ')}` : ''}. ${out.reasoning}`,
  });
}

// ---------------------------------------------------------------- stages

async function agentStage(ctx: Ctx, def: StageDef, st: StageState) {
  const { run } = ctx;
  const implementers = [...ctx.agents.values()].filter((a) => a.name !== 'lead');
  const schema =
    def.output === 'criteria' ? criteriaSchema
      : def.output === 'tasks' ? tasksSchema(implementers.map((a) => a.name))
        : def.output === 'verdict' ? verdictSchema
          : undefined;

  let problems: string[] = [];
  for (let attempt = 1; attempt <= 3; attempt++) {
    const res = await invoke(ctx, {
      agent: def.agent!,
      stageId: def.id,
      label: attempt > 1 ? `${def.id} (retry ${attempt - 1})` : def.id,
      cwd: run.worktree,
      schema,
      prompt: stagePrompt(ctx, def, st, [
        def.output === 'tasks' ? implementerList(implementers) : '',
        problems.length ? `# Your previous attempt was rejected\nFix these problems:\n${problems.map((p) => `- ${p}`).join('\n')}` : '',
      ]),
    });
    if (!res.ok) throw new StageError(`${def.agent} failed: ${res.error}`);
    problems = missingArtifacts(run, def);
    if (def.output === 'criteria') problems.push(...applyCriteria(run, res.structured));
    if (def.output === 'tasks') problems.push(...applyTasks(ctx, res.structured));
    if (def.output === 'verdict') applyVerdict(run, res.structured);
    st.summary = clip((res.structured as { summary?: string } | undefined)?.summary || res.text, 3000);
    if (!problems.length) break;
    store.log(run.id, { kind: 'error', text: `Stage "${def.id}" output rejected:\n- ${problems.join('\n- ')}` });
    if (attempt === 3) throw new StageError(`stage output still invalid after 3 attempts: ${problems.join('; ')}`);
  }
  await g.commitAll(run.worktree, `[orch] ${def.id} (${def.agent})`);
  store.save(run);
}

async function fanoutStage(ctx: Ctx, def: StageDef, st: StageState) {
  const { run } = ctx;
  if (!run.tasks.length) throw new StageError('no tasks to run — an earlier stage must produce `output: tasks`');
  const cap = Math.max(1, def.maxParallel ?? ctx.config.maxParallelAgents ?? 3);
  for (const t of run.tasks) if (t.status !== 'done') t.status = 'pending';

  let mergeChain = Promise.resolve();
  const withMergeLock = <T>(fn: () => Promise<T>) => {
    const p = mergeChain.then(fn);
    mergeChain = p.then(() => undefined, () => undefined);
    return p;
  };

  const running = new Map<string, Promise<void>>();
  for (;;) {
    for (const t of run.tasks) {
      if (t.status === 'pending' && t.dependsOn.some((d) => ['failed', 'blocked'].includes(run.tasks.find((x) => x.id === d)?.status ?? ''))) {
        t.status = 'blocked';
        t.error = 'a dependency failed';
      }
    }
    const ready = run.tasks.filter((t) => t.status === 'pending' && t.dependsOn.every((d) => run.tasks.find((x) => x.id === d)?.status === 'done'));
    for (const t of ready.slice(0, cap - running.size)) {
      t.status = 'running';
      running.set(t.id, runTask(ctx, t, withMergeLock).finally(() => running.delete(t.id)));
    }
    store.save(run);
    if (!running.size) break;
    await Promise.race(running.values());
  }

  const bad = run.tasks.filter((t) => t.status !== 'done');
  st.summary = `${run.tasks.length - bad.length}/${run.tasks.length} tasks merged into ${run.branch}`;
  if (bad.length) throw new StageError(`tasks not completed: ${bad.map((t) => `${t.id} (${t.status}${t.error ? `: ${t.error}` : ''})`).join(', ')}`);
}

async function runTask(ctx: Ctx, task: Task, withMergeLock: <T>(fn: () => Promise<T>) => Promise<T>) {
  const { run, project } = ctx;
  const branch = `orch/${run.id}/t-${task.id}`;
  const wt = path.join(WORKTREES_ROOT, project.id, run.id, `t-${task.id}`);
  try {
    await g.removeWorktree(project.path, wt);
    await g.deleteBranch(project.path, branch);
    await g.addWorktree(project.path, wt, branch, await g.headCommit(run.worktree));
    task.branch = branch;

    const others = run.tasks.filter((t) => t.id !== task.id);
    const taskSection = [
      `# Your task: ${task.id} — ${task.title}`,
      task.description,
      task.covers.length ? `Acceptance criteria this task covers: ${task.covers.join(', ')}` : '',
      task.dependsOn.length ? `Already merged into your branch (dependencies): ${task.dependsOn.join(', ')}` : '',
      others.length ? `Other tasks owned by other agents — do not do their work or edit their files:\n${others.map((t) => `- ${t.id}: ${t.title} (${t.agent})`).join('\n')}` : '',
    ].filter(Boolean).join('\n\n');

    let res: AgentResult | undefined;
    while (task.attempts < 2) {
      task.attempts++;
      res = await invoke(ctx, {
        agent: task.agent,
        stageId: 'build',
        taskId: task.id,
        label: `${task.id}${task.attempts > 1 ? ` (retry)` : ''}`,
        cwd: wt,
        prompt: stagePrompt(ctx, undefined, undefined, [
          taskSection,
          task.attempts > 1 && res?.error ? `# Previous attempt failed\n${res.error}\nContinue from the current state of the worktree.` : '',
        ]),
      });
      if (res.ok || res.cancelled) break;
    }
    if (!res?.ok) throw new Error(res?.error ?? 'agent failed');
    task.summary = clip(res.text, 2000);
    await g.commitAll(wt, `[orch] task ${task.id}: ${task.title}`);

    task.status = 'merging';
    store.save(run);
    await withMergeLock(() => mergeTask(ctx, task, branch));
    await g.removeWorktree(project.path, wt);
    task.status = 'done';
    task.error = undefined;
    store.log(run.id, { kind: 'info', text: `✔ Task "${task.id}" merged.` });
  } catch (e) {
    task.status = 'failed';
    task.error = (e as Error).message;
    store.log(run.id, { kind: 'error', text: `Task "${task.id}" failed: ${task.error}` });
  }
  store.save(run);
}

async function mergeTask(ctx: Ctx, task: Task, branch: string) {
  const { run } = ctx;
  const r = await g.merge(run.worktree, branch, `[orch] merge task ${task.id}`);
  if (r.ok) return;
  store.log(run.id, { kind: 'info', text: `Merge conflict for "${task.id}" in ${r.conflicts.join(', ')} — handing to integrator.` });
  const res = await invoke(ctx, {
    agent: ctx.agents.has('integrator') ? 'integrator' : 'engineer',
    stageId: 'build',
    taskId: task.id,
    label: `resolve conflicts: ${task.id}`,
    cwd: run.worktree,
    prompt: stagePrompt(ctx, undefined, undefined, [
      `# Resolve merge conflicts\nBranch \`${branch}\` (task "${task.id}: ${task.title}") is being merged into this worktree and conflicts in:\n${r.conflicts.map((f) => `- ${f}`).join('\n')}\n\nTask description:\n${task.description}\n\nKeep the intent of both sides. Remove every conflict marker. Do not commit — the orchestrator commits the merge.`,
    ]),
  });
  const markers = r.conflicts.filter((f) => {
    try {
      return /^(<{7}|>{7}) /m.test(fs.readFileSync(path.join(run.worktree, f), 'utf8'));
    } catch {
      return false;
    }
  });
  if (!res.ok || markers.length) {
    await g.abortMerge(run.worktree);
    throw new Error(`could not resolve merge conflicts (${res.error ?? `markers left in ${markers.join(', ')}`})`);
  }
  await g.commitAll(run.worktree, `[orch] merge task ${task.id} (conflicts resolved)`);
}

async function verifyStage(ctx: Ctx, def: StageDef, st: StageState) {
  const { run } = ctx;
  if (!run.criteria.length) throw new StageError('no acceptance criteria to verify — an earlier stage must produce `output: criteria`');
  const max = def.maxIterations ?? 3;
  st.iterations = st.iterations ?? 0;
  for (;;) {
    st.iterations++;
    for (const c of run.criteria) c.status = 'pending';
    store.save(run);
    const res = await invoke(ctx, {
      agent: def.agent!,
      stageId: def.id,
      label: `verify #${st.iterations}`,
      cwd: run.worktree,
      schema: verdictSchema,
      prompt: stagePrompt(ctx, def, st, [
        `# Verification round ${st.iterations} of ${max}\nReturn a verdict (pass/fail + evidence) for **every** acceptance criterion: ${run.criteria.map((c) => c.id).join(', ')}.`,
      ]),
    });
    if (!res.ok) throw new StageError(`${def.agent} failed: ${res.error}`);
    applyVerdict(run, res.structured);
    st.summary = clip((res.structured as { summary?: string })?.summary ?? res.text, 3000);
    await g.commitAll(run.worktree, `[orch] ${def.id} #${st.iterations}`);
    store.save(run);

    const failing = run.criteria.filter((c) => c.status !== 'pass');
    if (!failing.length) return;
    if (st.iterations >= max) throw new StageError(`criteria still failing after ${max} round(s): ${failing.map((c) => c.id).join(', ')}`);

    const fixer = def.fixAgent ?? 'engineer';
    const fix = await invoke(ctx, {
      agent: fixer,
      stageId: def.id,
      label: `fix #${st.iterations}`,
      cwd: run.worktree,
      prompt: stagePrompt(ctx, undefined, undefined, [
        `# Fix failed verification (round ${st.iterations})\nThe tester reported these acceptance criteria as failing:\n\n${failing.map((c) => `## ${c.id}: ${c.text}\nEvidence: ${c.evidence ?? '(none)'}`).join('\n\n')}\n\nFix the root causes in the code. Re-run the failing checks yourself before finishing.`,
      ]),
    });
    if (!fix.ok) throw new StageError(`${fixer} failed while fixing: ${fix.error}`);
    await g.commitAll(run.worktree, `[orch] fix #${st.iterations} (${fixer})`);
  }
}

// ---------------------------------------------------------------- outputs

function missingArtifacts(run: Run, def: StageDef) {
  return (def.produces ?? [])
    .filter((f) => !fs.existsSync(path.join(run.artifactsDir, f)))
    .map((f) => `required artifact "${f}" was not written to ${run.artifactsDir}`);
}

function applyCriteria(run: Run, out: unknown): string[] {
  const list = (out as { acceptanceCriteria?: { id: string; text: string }[] })?.acceptanceCriteria ?? [];
  if (!list.length) return ['no acceptance criteria returned'];
  const seen = new Set<string>();
  const problems: string[] = [];
  run.criteria = list.map((c, i): Criterion => {
    let id = (c.id || `AC-${i + 1}`).trim().toUpperCase();
    if (seen.has(id)) {
      problems.push(`duplicate criterion id ${id}`);
      id = `${id}-${i + 1}`;
    }
    seen.add(id);
    return { id, text: c.text, status: 'pending', coveredBy: [] };
  });
  return problems;
}

function applyTasks(ctx: Ctx, out: unknown): string[] {
  const { run } = ctx;
  const raw = (out as { tasks?: Partial<Task>[] })?.tasks ?? [];
  const problems: string[] = [];
  if (!raw.length) return ['no tasks returned'];
  const ids = new Set<string>();
  const tasks: Task[] = raw.map((t, i) => {
    const id = (t.id ?? `task-${i + 1}`).toLowerCase().replace(/[^a-z0-9-]+/g, '-').replace(/^-|-$/g, '') || `task-${i + 1}`;
    if (ids.has(id)) problems.push(`duplicate task id "${id}"`);
    ids.add(id);
    if (!t.agent || !ctx.agents.has(t.agent)) problems.push(`task "${id}" uses unknown agent "${t.agent}"`);
    return {
      id,
      title: t.title ?? id,
      description: t.description ?? '',
      agent: t.agent ?? 'engineer',
      dependsOn: (t.dependsOn ?? []).map((d) => d.toLowerCase()),
      covers: (t.covers ?? []).map((c) => c.toUpperCase()),
      status: 'pending',
      attempts: 0,
    };
  });
  for (const t of tasks) {
    for (const d of t.dependsOn) if (!ids.has(d)) problems.push(`task "${t.id}" depends on unknown task "${d}"`);
    for (const c of t.covers) if (!run.criteria.some((x) => x.id === c)) problems.push(`task "${t.id}" covers unknown criterion "${c}"`);
  }
  // Cycle check (DFS).
  const state = new Map<string, number>();
  const visit = (id: string): boolean => {
    if (state.get(id) === 1) return true;
    if (state.get(id) === 2) return false;
    state.set(id, 1);
    const cyc = (tasks.find((t) => t.id === id)?.dependsOn ?? []).some(visit);
    state.set(id, 2);
    return cyc;
  };
  if (tasks.some((t) => visit(t.id))) problems.push('task dependencies contain a cycle');
  const uncovered = run.criteria.filter((c) => !tasks.some((t) => t.covers.includes(c.id)));
  if (uncovered.length) problems.push(`acceptance criteria not covered by any task: ${uncovered.map((c) => c.id).join(', ')}`);

  if (!problems.length) {
    run.tasks = tasks;
    for (const c of run.criteria) c.coveredBy = tasks.filter((t) => t.covers.includes(c.id)).map((t) => t.id);
  }
  return problems;
}

function applyVerdict(run: Run, out: unknown) {
  const verdicts = (out as { criteria?: { id: string; status: string; evidence: string }[] })?.criteria ?? [];
  for (const c of run.criteria) {
    const v = verdicts.find((x) => x.id?.toUpperCase() === c.id);
    if (!v) {
      c.status = 'fail';
      c.evidence = 'no verdict returned by the verifier for this criterion';
    } else {
      c.status = v.status === 'pass' ? 'pass' : 'fail';
      c.evidence = v.evidence;
    }
  }
}

// ---------------------------------------------------------------- prompts

function implementerList(agents: AgentDef[]) {
  return `# Agents you can assign tasks to\n${agents.map((a) => `- ${a.name}: ${a.description}`).join('\n')}`;
}

function listArtifacts(run: Run) {
  try {
    const files = fs.readdirSync(run.artifactsDir);
    return files.length ? files.map((f) => `- ${path.join(run.artifactsDir, f)}`).join('\n') : '(none yet)';
  } catch {
    return '(none yet)';
  }
}

function stagePrompt(ctx: Ctx, def: StageDef | undefined, st: StageState | undefined, extra: string[]) {
  const { run } = ctx;
  const parts = [
    `# Request\n${run.prompt}`,
    `# Artifacts from earlier steps (read the ones relevant to you)\n${listArtifacts(run)}`,
  ];
  if (run.criteria.length && def?.output !== 'criteria') {
    parts.push(`# Acceptance criteria\n${run.criteria.map((c) => `- ${c.id}: ${c.text}`).join('\n')}`);
  }
  if (def) {
    parts.push(`# Your step: ${def.id}${def.instructions ? `\n${def.instructions}` : ''}`);
    if (def.produces?.length) {
      parts.push(`# Required outputs\nWrite these files into the artifacts directory (${run.artifactsDir}):\n${def.produces.map((f) => `- ${f}`).join('\n')}`);
    }
    if (def.output === 'criteria') parts.push('When done, return the acceptance criteria as structured output. They must match the ones in your spec.');
    if (def.output === 'tasks') parts.push('When done, return the task breakdown as structured output. Every acceptance criterion must be covered by at least one task.');
  }
  if (st?.feedback.length) {
    parts.push(`# Feedback from the human reviewer on your previous version — address all of it\n${st.feedback.map((f) => `- ${f}`).join('\n')}`);
  }
  return [...parts, ...extra].filter(Boolean).join('\n\n');
}

function systemPrompt(ctx: Ctx, agent: AgentDef, cwd: string) {
  const { run, config } = ctx;
  return [
    agent.prompt,
    '# Orchestration context',
    `You are the "${agent.name}" agent in an automated multi-agent pipeline. No human is available during your step: do not ask questions — make reasonable assumptions and write them down.`,
    `- Your working directory is a git worktree of the project: ${cwd}`,
    `- Shared artifacts directory (specs, designs, reports from other agents): ${run.artifactsDir}. Write documents you are asked for there, with exactly the requested file names.`,
    '- Do not run git commands that change history or branches (commit, merge, rebase, checkout, reset, stash, push). The orchestrator commits your work when you finish.',
    config.testCommand ? `- Test command for this project: \`${config.testCommand}\`` : '',
    config.context?.trim() ? `\n# Project notes\n${config.context.trim()}` : '',
  ].filter(Boolean).join('\n');
}

// ---------------------------------------------------------------- invocation

const lastActivitySave = new Map<string, number>();
/** Record what agents are doing; persisted at most every 2s to keep disk writes low. */
function noteActivity(run: Run, text: string) {
  run.activity = clip(text, 120);
  const t = Date.now();
  if (t - (lastActivitySave.get(run.id) ?? 0) > 2000) {
    lastActivitySave.set(run.id, t);
    store.save(run);
  }
}

async function invoke(
  ctx: Ctx,
  opts: { agent: string; stageId: string; taskId?: string; label: string; cwd: string; prompt: string; schema?: object },
): Promise<AgentResult> {
  const { run, config } = ctx;
  const agent = ctx.agents.get(opts.agent);
  if (!agent) throw new StageError(`agent "${opts.agent}" is not defined`);
  const stopped = stopReason.get(run.id);
  if (stopped) throw new StopRun(stopped.message);
  const model = run.modelOverride || config.models?.[agent.name] || agent.model || 'sonnet';

  await ctx.slots.acquire();
  await globalSlots.acquire();
  const controller = new AbortController();
  if (!controllers.has(run.id)) controllers.set(run.id, new Set());
  controllers.get(run.id)!.add(controller);

  const inv: Invocation = {
    id: `${opts.stageId}${opts.taskId ? `-${opts.taskId}` : ''}-${run.invocations.length + 1}`,
    agent: agent.name,
    model,
    stageId: opts.stageId,
    taskId: opts.taskId,
    label: opts.label,
    status: 'running',
    startedAt: now(),
  };
  run.invocations.push(inv);
  store.save(run);
  store.log(run.id, { invocationId: inv.id, kind: 'info', text: `${agent.name} (${model}) started: ${opts.label}` });

  let res: AgentResult;
  try {
    if (stopReason.has(run.id)) controller.abort();
    res = await runAgent({
      cwd: opts.cwd,
      systemPrompt: systemPrompt(ctx, agent, opts.cwd),
      prompt: opts.prompt,
      model,
      tools: agent.tools,
      addDirs: [run.artifactsDir],
      jsonSchema: opts.schema,
      maxBudgetUsd: agent.maxBudgetUsd,
      settingSources: config.settingSources ?? 'project',
      permissionMode: config.permissionMode ?? 'acceptEdits',
      logFile: path.join(store.dir(run.id), 'logs', `${inv.id}.jsonl`),
      signal: controller.signal,
      onActivity: (kind, text) => {
        store.log(run.id, { invocationId: inv.id, kind, text });
        if (kind === 'tool') noteActivity(run, `${agent.name} · ${text}`);
      },
      onSpawn: (pid) => {
        inv.pid = pid;
        store.save(run);
      },
    });
  } finally {
    globalSlots.release();
    ctx.slots.release();
    controllers.get(run.id)?.delete(controller);
  }

  inv.pid = undefined;
  inv.status = res.cancelled ? 'cancelled' : res.ok ? 'done' : 'failed';
  inv.endedAt = now();
  inv.costUsd = res.costUsd;
  inv.summary = clip(res.text ?? '', 2000);
  inv.error = res.error;
  run.costUsd += res.costUsd;
  store.log(run.id, {
    invocationId: inv.id,
    kind: res.ok ? 'result' : 'error',
    text: res.ok ? `${agent.name} finished ($${res.costUsd.toFixed(3)})` : `${agent.name} failed: ${res.error}`,
  });
  store.save(run);

  const budget = config.budgetUsd;
  if (budget && run.costUsd > budget && !stopReason.has(run.id)) {
    stopRun(run.id, 'failed', `budget of $${budget} exceeded ($${run.costUsd.toFixed(2)} spent) — raise budgetUsd in config.yaml and resume`);
  }
  const reason = stopReason.get(run.id);
  if (reason) throw new StopRun(reason.message);
  return res;
}
