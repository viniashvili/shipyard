import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import YAML from 'yaml';
import { PROJECTS_FILE, ensureDir, projectOrchDir, readJson, slugify, writeJson } from './paths.ts';
import { excludeFromGit, initRepo, isRepo, hasCommits } from './git.ts';
import type { Project, ProjectConfig } from './types.ts';

export const DEFAULT_CONFIG_YAML = `# Agent Crew — per-project settings.
# Agents and workflows placed in .orchestrator/agents and .orchestrator/workflows
# override the global and built-in ones with the same name, for this project only.

# Facts every agent should know about this project (stack, conventions, gotchas).
context: |

# Command agents should use to run the test suite (optional).
testCommand:

# Workflow used when you don't pick one: auto | feature | bugfix | quick | <your own>
defaultWorkflow: auto

# Per-agent model overrides, e.g.  architect: opus
models: {}

# Stop a run when its total cost passes this many USD.
budgetUsd: 20

# Max agents running at the same time for one run.
maxParallelAgents: 3

# Which Claude Code settings agents load: "project" keeps your personal plugins/hooks out.
settingSources: project
`;

export function listProjects(): Project[] {
  return readJson<Project[]>(PROJECTS_FILE, []);
}

export function getProject(id: string) {
  const p = listProjects().find((x) => x.id === id);
  if (!p) throw new Error(`unknown project ${id}`);
  return p;
}

export function findProjectByPath(dir: string) {
  const abs = path.resolve(dir);
  return listProjects().find((p) => abs === p.path || abs.startsWith(p.path + path.sep));
}

export interface AddProjectResult { project: Project; createdGit: boolean }

/** Register a directory. `initGit` must be true to turn a non-repo into one. */
export async function addProject(dir: string, opts: { initGit?: boolean; name?: string } = {}): Promise<AddProjectResult> {
  const abs = path.resolve(dir.replace(/^~(?=$|\/)/, process.env.HOME ?? '~'));
  if (!fs.existsSync(abs) || !fs.statSync(abs).isDirectory()) throw new Error(`not a directory: ${abs}`);

  let createdGit = false;
  if (!(await isRepo(abs)) || !(await hasCommits(abs))) {
    if (!opts.initGit) throw Object.assign(new Error(`${abs} is not a git repository with at least one commit`), { code: 'NEEDS_GIT' });
    await initRepo(abs);
    createdGit = true;
  }

  const orch = ensureDir(projectOrchDir(abs));
  ensureDir(path.join(orch, 'agents'));
  ensureDir(path.join(orch, 'workflows'));
  const cfg = path.join(orch, 'config.yaml');
  if (!fs.existsSync(cfg)) fs.writeFileSync(cfg, DEFAULT_CONFIG_YAML);
  await excludeFromGit(abs, '.orchestrator/runs/');

  const projects = listProjects();
  const existing = projects.find((p) => p.path === abs);
  if (existing) return { project: existing, createdGit };
  const name = opts.name || path.basename(abs);
  const project: Project = {
    id: `${slugify(name)}-${crypto.createHash('sha1').update(abs).digest('hex').slice(0, 6)}`,
    name,
    path: abs,
    addedAt: new Date().toISOString(),
  };
  writeJson(PROJECTS_FILE, [...projects, project]);
  return { project, createdGit };
}

export function removeProject(id: string) {
  writeJson(PROJECTS_FILE, listProjects().filter((p) => p.id !== id));
}

export function configPath(project: Project) {
  return path.join(projectOrchDir(project.path), 'config.yaml');
}

export function readConfigRaw(project: Project) {
  try {
    return fs.readFileSync(configPath(project), 'utf8');
  } catch {
    return DEFAULT_CONFIG_YAML;
  }
}

export function loadConfig(project: Project): ProjectConfig {
  return (YAML.parse(readConfigRaw(project)) ?? {}) as ProjectConfig;
}

export function saveConfigRaw(project: Project, raw: string) {
  const parsed = YAML.parse(raw);
  if (parsed !== null && typeof parsed !== 'object') throw new Error('config must be a YAML mapping');
  ensureDir(projectOrchDir(project.path));
  fs.writeFileSync(configPath(project), raw);
}
