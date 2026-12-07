#!/usr/bin/env node
// Agent Crew CLI. Talks to the local server; starts it in the background when needed.
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import readline from 'node:readline/promises';
import { fileURLToPath } from 'node:url';

const APP_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const HOME = process.env.ORCH_HOME ?? path.join(os.homedir(), '.agents-orchestrator');
const PORT = Number(process.env.PORT ?? 4317);
const BASE = `http://127.0.0.1:${PORT}`;
const PID_FILE = path.join(HOME, 'server.pid');
const LOG_FILE = path.join(HOME, 'server.log');

const [, , cmd, ...rest] = process.argv;
const flags = {};
const positional = [];
for (let i = 0; i < rest.length; i++) {
  const a = rest[i];
  if (a.startsWith('--')) {
    const [k, v] = a.slice(2).split('=');
    if (v !== undefined) flags[k] = v;
    else if (rest[i + 1] && !rest[i + 1].startsWith('-')) flags[k] = rest[++i];
    else flags[k] = true;
  } else if (a === '-w') flags.workflow = rest[++i];
  else positional.push(a);
}

const HELP = `aorch — Agent Crew

  aorch start [--foreground]       start the server (UI at ${BASE})
  aorch stop                       stop the background server
  aorch open                       open the UI in your browser
  aorch init [dir] [--yes]         register a project (default: current dir)
  aorch run "<request>" [-w workflow] [--economy] [--model m]
                                   start a run in the current project
  aorch status                     recent runs for the current project
  aorch export-claude [--overwrite]
                                   write agents to .claude/agents/ for interactive Claude Code use
`;

async function api(method, route, body) {
  const res = await fetch(`${BASE}/api${route}`, {
    method,
    headers: body ? { 'content-type': 'application/json' } : undefined,
    body: body ? JSON.stringify(body) : undefined,
  });
  const data = await res.json().catch(() => ({}));
  if (!res.ok) throw Object.assign(new Error(data.error ?? res.statusText), { code: data.code });
  return data;
}

async function isUp() {
  try {
    await fetch(`${BASE}/api/projects`, { signal: AbortSignal.timeout(800) });
    return true;
  } catch {
    return false;
  }
}

function ensureBuilt() {
  if (!fs.existsSync(path.join(APP_ROOT, 'web', 'dist', 'index.html'))) {
    console.log('Building UI (first start)…');
    execFileSync('npm', ['run', 'build', '--silent'], { cwd: APP_ROOT, stdio: 'inherit' });
  }
}

// One node process (no tsx wrapper), so the pid we record is the server itself.
const serverArgs = ['--import', 'tsx/esm', path.join(APP_ROOT, 'server', 'src', 'index.ts')];

async function start({ quiet = false } = {}) {
  if (await isUp()) {
    if (!quiet) console.log(`Already running at ${BASE}`);
    return;
  }
  ensureBuilt();
  if (flags.foreground) {
    spawn(process.execPath, serverArgs, { cwd: APP_ROOT, stdio: 'inherit', env: { ...process.env, PORT: String(PORT) } });
    return;
  }
  fs.mkdirSync(HOME, { recursive: true });
  const out = fs.openSync(LOG_FILE, 'a');
  const child = spawn(process.execPath, serverArgs, { cwd: APP_ROOT, detached: true, stdio: ['ignore', out, out], env: { ...process.env, PORT: String(PORT) } });
  child.unref();
  fs.writeFileSync(PID_FILE, String(child.pid));
  for (let i = 0; i < 50; i++) {
    if (await isUp()) {
      if (!quiet) console.log(`Agent Crew running at ${BASE} (logs: ${LOG_FILE})`);
      return;
    }
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error(`server did not start — see ${LOG_FILE}`);
}

async function currentProject() {
  const cwd = process.cwd();
  const projects = await api('GET', '/projects');
  const p = projects
    .filter((x) => cwd === x.path || cwd.startsWith(x.path + path.sep))
    .sort((a, b) => b.path.length - a.path.length)[0];
  if (!p) throw new Error(`${cwd} is not a registered project — run "aorch init" first`);
  return p;
}

async function confirm(q) {
  if (flags.yes) return true;
  const rl = readline.createInterface({ input: process.stdin, output: process.stdout });
  const a = (await rl.question(`${q} [y/N] `)).trim().toLowerCase();
  rl.close();
  return a === 'y' || a === 'yes';
}

function openUrl(url) {
  const opener = process.platform === 'darwin' ? 'open' : process.platform === 'win32' ? 'start' : 'xdg-open';
  spawn(opener, [url], { stdio: 'ignore', detached: true }).unref();
}

async function main() {
  switch (cmd) {
    case 'start':
      return start();
    case 'stop': {
      try {
        process.kill(Number(fs.readFileSync(PID_FILE, 'utf8')), 'SIGTERM');
        fs.rmSync(PID_FILE);
      } catch {
        console.log('No background server found.');
        return;
      }
      for (let i = 0; i < 50 && (await isUp()); i++) await new Promise((r) => setTimeout(r, 100));
      console.log('Stopped. Runs in progress are marked interrupted; resume them after the next start.');
      return;
    }
    case 'open':
      await start({ quiet: true });
      return openUrl(BASE);
    case 'init': {
      await start({ quiet: true });
      const dir = path.resolve(positional[0] ?? '.');
      let result;
      try {
        result = await api('POST', '/projects', { path: dir });
      } catch (e) {
        if (e.code !== 'NEEDS_GIT') throw e;
        if (!(await confirm(`${dir} is not a git repo with commits. Run "git init" and make an initial commit?`))) return;
        result = await api('POST', '/projects', { path: dir, initGit: true });
      }
      console.log(`Registered "${result.project.name}" (${result.project.id}).`);
      console.log(`Settings: ${path.join(dir, '.orchestrator', 'config.yaml')}`);
      console.log(`Project-only agents/workflows go in .orchestrator/agents and .orchestrator/workflows.`);
      return;
    }
    case 'run': {
      const prompt = positional.join(' ').trim();
      if (!prompt) throw new Error('usage: aorch run "<request>"');
      await start({ quiet: true });
      const project = await currentProject();
      const model = flags.model ?? (flags.economy ? 'haiku' : undefined);
      const run = await api('POST', '/runs', { projectId: project.id, prompt, workflow: flags.workflow, modelOverride: model });
      console.log(`Started run ${run.id} (${run.requestedWorkflow}) on branch ${run.branch}`);
      console.log(`Watch it: ${BASE}/runs/${run.id}`);
      return;
    }
    case 'status': {
      await start({ quiet: true });
      const project = await currentProject();
      const runs = await api('GET', `/runs?project=${project.id}`);
      if (!runs.length) return console.log('No runs yet.');
      for (const r of runs.slice(0, 15)) {
        console.log(`${r.id}  ${r.status.padEnd(17)} $${r.costUsd.toFixed(2).padStart(6)}  ${r.workflow || r.requestedWorkflow}  ${r.prompt.split('\n')[0].slice(0, 60)}`);
      }
      return;
    }
    case 'export-claude': {
      await start({ quiet: true });
      const project = await currentProject();
      const r = await api('POST', `/projects/${project.id}/export-claude`, { overwrite: !!flags.overwrite });
      console.log(`Wrote ${r.written.length} agent(s) to ${r.dir}${r.skipped.length ? `; skipped existing: ${r.skipped.join(', ')} (use --overwrite)` : ''}`);
      return;
    }
    default:
      console.log(HELP);
  }
}

main().catch((e) => {
  console.error(`aorch: ${e.message}`);
  process.exit(1);
});
