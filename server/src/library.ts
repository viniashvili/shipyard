import fs from 'node:fs';
import path from 'node:path';
import YAML from 'yaml';
import { z } from 'zod';
import { BUILTIN_LIBRARY, GLOBAL_LIBRARY, ensureDir, projectLibrary, slugify } from './paths.ts';
import { parseFrontmatter, stringifyFrontmatter } from './frontmatter.ts';
import type { AgentDef, Layer, WorkflowDef } from './types.ts';

const StageSchema = z.object({
  id: z.string().regex(/^[a-z0-9-]+$/, 'stage id must be lowercase letters, digits, dashes'),
  type: z.enum(['agent', 'fanout', 'verify']),
  agent: z.string().optional(),
  fixAgent: z.string().optional(),
  produces: z.array(z.string()).optional(),
  output: z.enum(['criteria', 'tasks', 'verdict']).optional(),
  approval: z.boolean().optional(),
  optional: z.boolean().optional(),
  instructions: z.string().optional(),
  maxParallel: z.number().int().min(1).max(16).optional(),
  maxIterations: z.number().int().min(1).max(10).optional(),
});

const WorkflowSchema = z.object({
  name: z.string().regex(/^[a-z0-9-]+$/),
  description: z.string().default(''),
  stages: z.array(StageSchema).min(1),
});

function layerDirs(projectPath?: string): [Layer, string][] {
  const dirs: [Layer, string][] = [
    ['builtin', BUILTIN_LIBRARY],
    ['global', GLOBAL_LIBRARY],
  ];
  if (projectPath) dirs.push(['project', projectLibrary(projectPath)]);
  return dirs;
}

function listFiles(dir: string, ext: string[]) {
  try {
    return fs.readdirSync(dir).filter((f) => ext.some((e) => f.endsWith(e))).map((f) => path.join(dir, f));
  } catch {
    return [];
  }
}

function parseAgent(file: string, source: Layer): AgentDef {
  const { data, body } = parseFrontmatter(fs.readFileSync(file, 'utf8'));
  const tools = Array.isArray(data.tools)
    ? data.tools.map(String)
    : typeof data.tools === 'string'
      ? data.tools.split(',').map((s) => s.trim()).filter(Boolean)
      : ['Read', 'Glob', 'Grep', 'Write', 'Edit', 'Bash'];
  return {
    name: String(data.name ?? path.basename(file, '.md')),
    description: String(data.description ?? ''),
    model: data.model ? String(data.model) : undefined,
    tools,
    maxBudgetUsd: typeof data.maxBudgetUsd === 'number' ? data.maxBudgetUsd : undefined,
    prompt: body.trim(),
    source,
    path: file,
    overrides: [],
  };
}

export function parseWorkflow(raw: string): Omit<WorkflowDef, 'source' | 'path' | 'overrides' | 'raw'> {
  const parsed = WorkflowSchema.parse(YAML.parse(raw));
  const ids = new Set<string>();
  for (const s of parsed.stages) {
    if (ids.has(s.id)) throw new Error(`duplicate stage id "${s.id}"`);
    ids.add(s.id);
    if ((s.type === 'agent' || s.type === 'verify') && !s.agent) throw new Error(`stage "${s.id}" needs an agent`);
  }
  const hasTasks = parsed.stages.some((s) => s.output === 'tasks');
  if (parsed.stages.some((s) => s.type === 'fanout') && !hasTasks) {
    throw new Error('a fanout stage needs an earlier stage with `output: tasks`');
  }
  const verify = parsed.stages.findIndex((s) => s.type === 'verify');
  if (verify >= 0 && !parsed.stages.slice(0, verify).some((s) => s.output === 'criteria')) {
    throw new Error('a verify stage needs an earlier stage with `output: criteria`');
  }
  return parsed;
}

export function loadAgents(projectPath?: string): Map<string, AgentDef> {
  const out = new Map<string, AgentDef>();
  for (const [layer, dir] of layerDirs(projectPath)) {
    for (const file of listFiles(path.join(dir, 'agents'), ['.md'])) {
      try {
        const a = parseAgent(file, layer);
        const prev = out.get(a.name);
        if (prev) a.overrides = [...prev.overrides, prev.source];
        out.set(a.name, a);
      } catch (e) {
        console.warn(`[library] skipping agent ${file}: ${(e as Error).message}`);
      }
    }
  }
  return out;
}

export interface WorkflowLoadError { path: string; source: Layer; error: string }

export function loadWorkflows(projectPath?: string): { workflows: Map<string, WorkflowDef>; errors: WorkflowLoadError[] } {
  const workflows = new Map<string, WorkflowDef>();
  const errors: WorkflowLoadError[] = [];
  for (const [layer, dir] of layerDirs(projectPath)) {
    for (const file of listFiles(path.join(dir, 'workflows'), ['.yaml', '.yml'])) {
      const raw = fs.readFileSync(file, 'utf8');
      try {
        const w = parseWorkflow(raw);
        const prev = workflows.get(w.name);
        workflows.set(w.name, {
          ...w,
          source: layer,
          path: file,
          raw,
          overrides: prev ? [...prev.overrides, prev.source] : [],
        });
      } catch (e) {
        errors.push({ path: file, source: layer, error: (e as Error).message });
      }
    }
  }
  return { workflows, errors };
}

function targetDir(layer: Exclude<Layer, 'builtin'>, kind: 'agents' | 'workflows', projectPath?: string) {
  if (layer === 'project') {
    if (!projectPath) throw new Error('project layer needs a project');
    return ensureDir(path.join(projectLibrary(projectPath), kind));
  }
  return ensureDir(path.join(GLOBAL_LIBRARY, kind));
}

export interface AgentInput {
  name: string;
  description: string;
  model?: string;
  tools: string[];
  maxBudgetUsd?: number;
  prompt: string;
}

export function saveAgent(layer: Exclude<Layer, 'builtin'>, input: AgentInput, projectPath?: string) {
  const name = slugify(input.name);
  const file = path.join(targetDir(layer, 'agents', projectPath), `${name}.md`);
  fs.writeFileSync(
    file,
    stringifyFrontmatter(
      { name, description: input.description, model: input.model, tools: input.tools, maxBudgetUsd: input.maxBudgetUsd },
      input.prompt,
    ),
  );
  return file;
}

export function saveWorkflow(layer: Exclude<Layer, 'builtin'>, raw: string, projectPath?: string) {
  const w = parseWorkflow(raw); // throws with a readable message on invalid input
  const file = path.join(targetDir(layer, 'workflows', projectPath), `${w.name}.yaml`);
  fs.writeFileSync(file, raw.endsWith('\n') ? raw : `${raw}\n`);
  return file;
}

/** Delete from one editable layer; lower layers (if any) become visible again. */
export function deleteFromLayer(kind: 'agents' | 'workflows', layer: Exclude<Layer, 'builtin'>, name: string, projectPath?: string) {
  const dir = targetDir(layer, kind, projectPath);
  const exts = kind === 'agents' ? ['.md'] : ['.yaml', '.yml'];
  let removed = false;
  for (const ext of exts) {
    const f = path.join(dir, `${slugify(name)}${ext}`);
    if (fs.existsSync(f)) {
      fs.unlinkSync(f);
      removed = true;
    }
  }
  if (!removed) throw new Error(`${kind.slice(0, -1)} "${name}" not found in ${layer} layer`);
}
