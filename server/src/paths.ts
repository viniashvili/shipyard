import os from 'node:os';
import path from 'node:path';
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';

/** Where library/ and web/dist live. The desktop app points this at its bundled resources. */
export const APP_ROOT = process.env.ORCH_APP_ROOT ?? path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
export const BUILTIN_LIBRARY = path.join(APP_ROOT, 'library');
export const ORCH_HOME = process.env.ORCH_HOME ?? path.join(os.homedir(), '.agents-orchestrator');
export const GLOBAL_LIBRARY = path.join(ORCH_HOME, 'library');
export const WORKTREES_ROOT = path.join(ORCH_HOME, 'worktrees');
export const PROJECTS_FILE = path.join(ORCH_HOME, 'projects.json');

export const projectOrchDir = (projectPath: string) => path.join(projectPath, '.orchestrator');
export const projectLibrary = (projectPath: string) => projectOrchDir(projectPath);
export const projectRunsDir = (projectPath: string) => path.join(projectOrchDir(projectPath), 'runs');

export function ensureDir(dir: string) {
  fs.mkdirSync(dir, { recursive: true });
  return dir;
}

export function readJson<T>(file: string, fallback: T): T {
  try {
    return JSON.parse(fs.readFileSync(file, 'utf8')) as T;
  } catch {
    return fallback;
  }
}

export function writeJson(file: string, data: unknown) {
  ensureDir(path.dirname(file));
  const tmp = `${file}.${process.pid}.tmp`;
  fs.writeFileSync(tmp, JSON.stringify(data, null, 2));
  fs.renameSync(tmp, file);
}

/** Names used in files and git branches: lowercase, [a-z0-9-]. */
export function slugify(s: string) {
  return s.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 40) || 'x';
}
