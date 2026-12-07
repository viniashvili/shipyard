import fs from 'node:fs';
import path from 'node:path';
import { EventEmitter } from 'node:events';
import { projectRunsDir, readJson, writeJson } from '../paths.ts';
import { listProjects } from '../projects.ts';
import { reapOrphan } from '../claude.ts';
import type { LogEvent, Run } from '../types.ts';

/** Run state lives on disk inside the project; this keeps an in-memory index and broadcasts changes. */
class RunStore extends EventEmitter {
  private runs = new Map<string, Run>();
  private dirs = new Map<string, string>();

  load() {
    for (const project of listProjects()) {
      const root = projectRunsDir(project.path);
      let entries: string[] = [];
      try {
        entries = fs.readdirSync(root);
      } catch {
        continue;
      }
      for (const id of entries) {
        const run = readJson<Run | null>(path.join(root, id, 'run.json'), null);
        if (!run) continue;
        this.runs.set(run.id, run);
        this.dirs.set(run.id, path.join(root, id));
        if (run.status === 'running' || run.status === 'queued') {
          run.status = 'interrupted';
          run.error = 'server stopped while the run was in progress — resume it to continue';
          for (const inv of run.invocations) {
            if (inv.status !== 'running') continue;
            if (inv.pid) reapOrphan(inv.pid);
            inv.status = 'cancelled';
            inv.pid = undefined;
          }
          this.save(run);
        }
      }
    }
  }

  dir(runId: string) {
    const d = this.dirs.get(runId);
    if (!d) throw new Error(`unknown run ${runId}`);
    return d;
  }

  create(run: Run, dir: string) {
    this.runs.set(run.id, run);
    this.dirs.set(run.id, dir);
    this.save(run);
  }

  get(id: string) {
    const r = this.runs.get(id);
    if (!r) throw new Error(`unknown run ${id}`);
    return r;
  }

  list(projectId?: string) {
    return [...this.runs.values()]
      .filter((r) => !projectId || r.projectId === projectId)
      .sort((a, b) => b.createdAt.localeCompare(a.createdAt));
  }

  forget(id: string) {
    this.runs.delete(id);
    this.dirs.delete(id);
  }

  save(run: Run) {
    run.updatedAt = new Date().toISOString();
    writeJson(path.join(this.dir(run.id), 'run.json'), run);
    this.emit('run', run);
  }

  log(runId: string, ev: Omit<LogEvent, 'ts'>) {
    const full: LogEvent = { ts: new Date().toISOString(), ...ev };
    fs.appendFileSync(path.join(this.dir(runId), 'events.jsonl'), `${JSON.stringify(full)}\n`);
    this.emit('log', runId, full);
  }

  events(runId: string): LogEvent[] {
    try {
      return fs.readFileSync(path.join(this.dir(runId), 'events.jsonl'), 'utf8')
        .split('\n').filter(Boolean).map((l) => JSON.parse(l));
    } catch {
      return [];
    }
  }
}

export const store = new RunStore();
