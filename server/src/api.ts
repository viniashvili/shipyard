import fs from 'node:fs';
import path from 'node:path';
import express, { type Request, type Response, type NextFunction } from 'express';
import { addProject, getProject, listProjects, readConfigRaw, removeProject, saveConfigRaw } from './projects.ts';
import { deleteFromLayer, loadAgents, loadWorkflows, parseWorkflow, saveAgent, saveWorkflow, type AgentInput } from './library.ts';
import { approve, cancel, createRun, deleteRun, mergeRun, reject, resume, runDiff } from './engine/engine.ts';
import { exportClaudeAgents } from './export.ts';
import { store } from './engine/store.ts';
import { stringifyFrontmatter } from './frontmatter.ts';
import type { Layer } from './types.ts';

type H = (req: Request, res: Response) => unknown;
const wrap = (fn: H) => (req: Request, res: Response, next: NextFunction) =>
  Promise.resolve(fn(req, res)).then((v) => { if (!res.headersSent) res.json(v ?? { ok: true }); }).catch(next);

const editableLayer = (v: unknown): Exclude<Layer, 'builtin'> => {
  if (v === 'global' || v === 'project') return v;
  throw new Error('layer must be "global" or "project"');
};

/** Optional project scope for library endpoints: ?project=<id>. */
const scopePath = (req: Request) => (req.query.project ? getProject(String(req.query.project)).path : undefined);

export function api() {
  const r = express.Router();
  r.use(express.json({ limit: '2mb' }));

  // ---- projects
  r.get('/projects', wrap(() => listProjects().map((p) => ({ ...p, exists: fs.existsSync(p.path) }))));
  r.post('/projects', wrap(async (req) => addProject(String(req.body.path ?? ''), { initGit: !!req.body.initGit, name: req.body.name })));
  r.delete('/projects/:id', wrap((req) => removeProject(String(req.params.id))));
  r.get('/projects/:id/config', wrap((req) => ({ raw: readConfigRaw(getProject(String(req.params.id))) })));
  r.put('/projects/:id/config', wrap((req) => saveConfigRaw(getProject(String(req.params.id)), String(req.body.raw ?? ''))));
  r.post('/projects/:id/export-claude', wrap((req) => exportClaudeAgents(getProject(String(req.params.id)), !!req.body?.overwrite)));

  // ---- library (layered: builtin < global < project)
  r.get('/library', wrap((req) => {
    const p = scopePath(req);
    const { workflows, errors } = loadWorkflows(p);
    return { agents: [...loadAgents(p).values()], workflows: [...workflows.values()], errors };
  }));
  r.put('/library/agents', wrap((req) => {
    const layer = editableLayer(req.body.layer);
    const a = req.body.agent as AgentInput;
    if (!a?.name || !a.prompt) throw new Error('agent needs a name and a prompt');
    return { path: saveAgent(layer, a, layer === 'project' ? scopePath(req) : undefined) };
  }));
  r.delete('/library/agents/:name', wrap((req) => {
    const layer = editableLayer(req.query.layer);
    deleteFromLayer('agents', layer, String(req.params.name), layer === 'project' ? scopePath(req) : undefined);
  }));
  r.post('/library/workflows/validate', wrap((req) => {
    try {
      return { ok: true, workflow: parseWorkflow(String(req.body.raw ?? '')) };
    } catch (e) {
      return { ok: false, error: (e as Error).message };
    }
  }));
  r.put('/library/workflows', wrap((req) => {
    const layer = editableLayer(req.body.layer);
    return { path: saveWorkflow(layer, String(req.body.raw ?? ''), layer === 'project' ? scopePath(req) : undefined) };
  }));
  r.delete('/library/workflows/:name', wrap((req) => {
    const layer = editableLayer(req.query.layer);
    deleteFromLayer('workflows', layer, String(req.params.name), layer === 'project' ? scopePath(req) : undefined);
  }));
  r.get('/library/agents/:name/raw', wrap((req) => {
    const a = loadAgents(scopePath(req)).get(String(req.params.name));
    if (!a) throw new Error('not found');
    return { raw: stringifyFrontmatter({ name: a.name, description: a.description, model: a.model, tools: a.tools, maxBudgetUsd: a.maxBudgetUsd }, a.prompt) };
  }));

  // ---- runs
  r.get('/runs', wrap((req) => store.list(req.query.project ? String(req.query.project) : undefined)));
  r.post('/runs', wrap((req) => createRun({
    projectId: String(req.body.projectId),
    prompt: String(req.body.prompt ?? ''),
    workflow: req.body.workflow,
    modelOverride: req.body.modelOverride,
  })));
  r.get('/runs/:id', wrap((req) => store.get(String(req.params.id))));
  r.get('/runs/:id/events', wrap((req) => store.events(String(req.params.id))));
  r.post('/runs/:id/approve', wrap((req) => approve(String(req.params.id))));
  r.post('/runs/:id/reject', wrap((req) => reject(String(req.params.id), String(req.body.feedback ?? ''))));
  r.post('/runs/:id/cancel', wrap((req) => cancel(String(req.params.id))));
  r.post('/runs/:id/resume', wrap((req) => resume(String(req.params.id))));
  r.post('/runs/:id/merge', wrap((req) => mergeRun(String(req.params.id))));
  r.delete('/runs/:id', wrap((req) => deleteRun(String(req.params.id))));
  r.get('/runs/:id/diff', wrap((req) => runDiff(String(req.params.id))));
  r.get('/runs/:id/artifacts', wrap((req) => {
    const run = store.get(String(req.params.id));
    try {
      return fs.readdirSync(run.artifactsDir).map((name) => ({ name, size: fs.statSync(path.join(run.artifactsDir, name)).size }));
    } catch {
      return [];
    }
  }));
  r.get('/runs/:id/artifacts/:name', (req, res, next) => {
    try {
      const run = store.get(String(req.params.id));
      const file = path.resolve(run.artifactsDir, String(req.params.name));
      if (!file.startsWith(run.artifactsDir + path.sep)) throw new Error('bad path');
      res.type('text/plain').send(fs.readFileSync(file, 'utf8'));
    } catch (e) {
      next(e);
    }
  });
  r.get('/runs/:id/logs/:inv', (req, res, next) => {
    try {
      const file = path.join(store.dir(String(req.params.id)), 'logs', `${path.basename(String(req.params.inv))}.jsonl`);
      res.type('text/plain').send(fs.readFileSync(file, 'utf8'));
    } catch (e) {
      next(e);
    }
  });

  r.use((err: Error & { code?: string }, _req: Request, res: Response, _next: NextFunction) => {
    res.status(400).json({ error: err.message, code: err.code });
  });
  return r;
}
