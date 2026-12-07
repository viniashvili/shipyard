import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

/** One headless Claude Code invocation: an agent with a role prompt working in a directory. */
export interface AgentCall {
  cwd: string;
  systemPrompt: string;
  prompt: string;
  model: string;
  tools: string[];
  addDirs: string[];
  jsonSchema?: object;
  maxBudgetUsd?: number;
  settingSources: string;
  permissionMode: string;
  logFile: string;
  signal: AbortSignal;
  onActivity: (kind: 'text' | 'tool', text: string) => void;
  onSpawn?: (pid: number) => void;
}

export interface AgentResult {
  ok: boolean;
  text: string;
  structured?: unknown;
  costUsd: number;
  error?: string;
  cancelled?: boolean;
}

export const CLAUDE_BIN = process.env.ORCH_CLAUDE_BIN ?? 'claude';

/** Live agent processes, so the server can stop them when it shuts down. */
const children = new Set<import('node:child_process').ChildProcess>();

export function killAllAgents() {
  for (const c of children) c.kill('SIGTERM');
}

/** Kill an agent left over from a crashed server, but only if the pid is still a claude agent. */
export function reapOrphan(pid: number) {
  try {
    const cmd = execFileSync('ps', ['-p', String(pid), '-o', 'command='], { encoding: 'utf8' });
    if (cmd.includes(CLAUDE_BIN) && cmd.includes(' -p ')) process.kill(pid, 'SIGTERM');
  } catch {
    /* already gone */
  }
}

const clip = (s: string, n: number) => (s.length > n ? `${s.slice(0, n)}…` : s);

/** "Edit: src/app.ts" — file paths shown relative to the agent's worktree. */
function describeTool(name: string, input: Record<string, unknown> = {}, cwd = '') {
  const file = input.file_path ?? input.path ?? input.notebook_path;
  if (typeof file === 'string') {
    const rel = path.relative(cwd, file);
    return `${name}: ${rel && !rel.startsWith('..') ? rel : path.basename(file)}`;
  }
  const pick = input.command ?? input.pattern ?? input.url ?? input.query ?? input.description;
  const text = pick ? String(pick).replace(/\s+/g, ' ').replaceAll(`${cwd}/`, '') : '';
  return text ? `${name}: ${clip(text, 200)}` : name;
}

export function runAgent(call: AgentCall): Promise<AgentResult> {
  const args = [
    '-p',
    '--output-format', 'stream-json',
    '--verbose',
    '--model', call.model,
    '--append-system-prompt', call.systemPrompt,
    '--permission-mode', call.permissionMode,
    '--setting-sources', call.settingSources,
    '--no-session-persistence',
    '--tools', call.tools.join(','),
    '--allowedTools', call.tools.join(','),
  ];
  for (const d of call.addDirs) args.push('--add-dir', d);
  if (call.jsonSchema) args.push('--json-schema', JSON.stringify(call.jsonSchema));
  if (call.maxBudgetUsd) args.push('--max-budget-usd', String(call.maxBudgetUsd));

  fs.mkdirSync(path.dirname(call.logFile), { recursive: true });
  const log = fs.createWriteStream(call.logFile, { flags: 'a' });

  return new Promise((resolve) => {
    const child = spawn(CLAUDE_BIN, args, {
      cwd: call.cwd,
      env: { ...process.env, CLAUDE_CODE_ENTRYPOINT: 'agents-orchestrator' },
      stdio: ['pipe', 'pipe', 'pipe'],
    });
    children.add(child);
    if (child.pid) call.onSpawn?.(child.pid);
    let result: AgentResult | undefined;
    let stderr = '';
    let buf = '';
    let lastText = '';

    const onAbort = () => child.kill('SIGTERM');
    call.signal.addEventListener('abort', onAbort, { once: true });

    child.stdin.end(call.prompt);
    child.stderr.on('data', (d) => {
      stderr = clip(stderr + d.toString(), 8000);
    });
    child.stdout.on('data', (chunk) => {
      buf += chunk.toString();
      let nl: number;
      while ((nl = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, nl).trim();
        buf = buf.slice(nl + 1);
        if (!line) continue;
        log.write(`${line}\n`);
        let ev: any;
        try {
          ev = JSON.parse(line);
        } catch {
          continue;
        }
        if (ev.type === 'assistant' && ev.parent_tool_use_id == null) {
          for (const block of ev.message?.content ?? []) {
            if (block.type === 'text' && block.text?.trim()) {
              lastText = block.text;
              call.onActivity('text', clip(block.text.trim(), 4000));
            } else if (block.type === 'tool_use' && block.name !== 'StructuredOutput') {
              call.onActivity('tool', describeTool(block.name, block.input, call.cwd));
            }
          }
        } else if (ev.type === 'result') {
          const ok = ev.subtype === 'success' && !ev.is_error;
          result = {
            ok,
            // With structured output the result is the JSON itself; keep the agent's own closing words.
            text: ev.structured_output === undefined && typeof ev.result === 'string' && ev.result ? ev.result : lastText,
            structured: ev.structured_output,
            costUsd: Number(ev.total_cost_usd ?? 0),
            error: ok ? undefined : `${ev.subtype}${ev.result ? `: ${clip(String(ev.result), 500)}` : ''}`,
          };
        }
      }
    });
    child.on('error', (err) => {
      result = { ok: false, text: '', costUsd: 0, error: `could not start ${CLAUDE_BIN}: ${err.message}` };
    });
    child.on('close', (code) => {
      children.delete(child);
      call.signal.removeEventListener('abort', onAbort);
      log.end();
      if (call.signal.aborted) {
        resolve({ ok: false, text: lastText, costUsd: result?.costUsd ?? 0, error: 'cancelled', cancelled: true });
      } else if (result) {
        if (result.ok && call.jsonSchema && result.structured === undefined) {
          result = { ...result, ok: false, error: 'agent finished without returning the required structured output' };
        }
        resolve(result);
      } else {
        resolve({ ok: false, text: lastText, costUsd: 0, error: `claude exited with code ${code}: ${clip(stderr.trim(), 1000)}` });
      }
    });
  });
}
