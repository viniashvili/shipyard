import { useEffect, useId, useMemo, useRef, useState } from 'react';
import { Loader2, Sparkles } from 'lucide-react';
import { api, ApiError, type AgentDef, type WorkflowDef } from '../api.ts';
import type { GenerateResult, GeneratedAgent, ReviseRequest } from '../types.ts';
import { Modal } from '../components.tsx';
import { diffLines, diffList, type DiffLine } from '../diff.ts';
import { MODELS, saveModel, storedModel, type GenModel } from '../generateModel.ts';
import { modelLabel } from '../models.ts';

const MAX_INSTRUCTION = 4000;
const COLLAPSE_OVER = 6;
const CONTEXT = 2;

type Kind = 'agent' | 'workflow';
type Current = AgentDef | WorkflowDef;
type Result = Extract<GenerateResult, { kind: 'agent' }> | Extract<GenerateResult, { kind: 'workflow' }>;

/** "Edit with AI" button plus its modal. */
export function EditWithAiButton({ kind, current, projectId, dirty, onApplied }: {
  kind: Kind; current: Current; projectId?: string; dirty?: boolean; onApplied: (name: string) => void;
}) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button type="button" className="btn small" onClick={() => setOpen(true)}><Sparkles size={13} aria-hidden /> Edit with AI</button>
      {open && (
        <EditWithAi kind={kind} current={current} projectId={projectId} dirty={dirty}
          onClose={() => setOpen(false)} onApplied={(n) => { setOpen(false); onApplied(n); }} />
      )}
    </>
  );
}

const show = (v: unknown, empty: string) => (v === undefined || v === null || v === '' ? empty : String(v));

function savesHint(current: Current, projectId: string | undefined): string {
  if (projectId) {
    return current.source === 'project'
      ? "Applying replaces this project's definition."
      : `Applying creates a project copy of ${current.name}. The ${current.source} version isn't changed.`;
  }
  return current.source === 'builtin'
    ? "Applying creates a global copy that overrides the built-in. The built-in itself isn't changed."
    : 'Applying replaces the global definition.';
}

export function EditWithAi({ kind, current, projectId, dirty, onClose, onApplied }: {
  kind: Kind; current: Current; projectId?: string; dirty?: boolean; onClose: () => void; onApplied: (name: string) => void;
}) {
  const id = useId();
  const name = current.name;
  const [phase, setPhase] = useState<'prompt' | 'preview'>('prompt');
  const [text, setText] = useState('');
  const [model, setModel] = useState<GenModel>(storedModel);
  const [status, setStatus] = useState<'idle' | 'loading' | 'error'>('idle');
  const [error, setError] = useState('');
  const [result, setResult] = useState<Result>();
  const [saving, setSaving] = useState(false);
  const [applyError, setApplyError] = useState('');
  const abort = useRef<AbortController | null>(null);
  const area = useRef<HTMLTextAreaElement>(null);
  const loading = status === 'loading';
  const trimmed = text.trim();
  const tooLong = trimmed.length > MAX_INSTRUCTION;
  const canGenerate = !!trimmed && !tooLong && !loading;

  useEffect(() => () => abort.current?.abort(), []);

  const generate = async () => {
    const instruction = (area.current?.value ?? text).trim();
    if (!instruction || instruction.length > MAX_INSTRUCTION || loading) return;
    const ctl = new AbortController();
    abort.current = ctl;
    setStatus('loading');
    setError('');
    try {
      const body: ReviseRequest = { kind, name, instruction, projectId, model };
      const r = await api<GenerateResult>('POST', '/library/revise', body, ctl.signal);
      if (ctl.signal.aborted) return;
      setResult(r as Result);
      setApplyError('');
      setStatus('idle');
      setPhase('preview');
    } catch (e) {
      if (ctl.signal.aborted || (e as Error).name === 'AbortError') return;
      setError(e instanceof ApiError ? e.message : "Couldn't reach the server. Try again.");
      setStatus('error');
    }
  };

  const cancelRequest = () => {
    abort.current?.abort();
    setStatus('idle');
    setError('');
    setTimeout(() => area.current?.focus(), 0);
  };

  const close = () => {
    if (saving) return;
    abort.current?.abort();
    onClose();
  };

  const changes = useMemo(() => (result ? summarize(kind, current, result) : { count: 0, label: '' }), [kind, current, result]);

  const apply = async () => {
    if (!result || saving || changes.count === 0) return;
    if (dirty && !window.confirm('Discard changes?')) return;
    setSaving(true);
    setApplyError('');
    const q = projectId ? `?project=${projectId}` : '';
    const layer = projectId ? 'project' : 'global';
    try {
      if (result.kind === 'agent') {
        const a = result.agent;
        await api('PUT', `/library/agents${q}`, {
          layer,
          agent: { name, description: a.description, model: a.model, effort: a.effort || undefined, tools: a.tools, maxBudgetUsd: a.maxBudgetUsd, prompt: a.prompt },
        });
      } else {
        await api('PUT', `/library/workflows${q}`, { layer, raw: result.raw });
      }
      onApplied(name);
    } catch (e) {
      setApplyError((e as Error).message);
      setSaving(false);
    }
  };

  const footer = phase === 'preview' ? (
    <>
      <button type="button" className="btn ghost" disabled={saving} onClick={() => { setPhase('prompt'); setApplyError(''); }}>Change instruction</button>
      <span className="spacer" />
      <button type="button" className="btn" disabled={saving} onClick={close}>Cancel</button>
      <button type="button" className="btn light" disabled={saving || changes.count === 0} onClick={apply}>{saving ? 'Applying…' : 'Apply'}</button>
    </>
  ) : undefined;

  return (
    <Modal wide title={`Edit ${name} with AI`} onClose={close} footer={footer}>
      {phase === 'prompt' || !result ? (
        <section className="gen-box" aria-busy={loading}>
          <label htmlFor={`${id}-text`}>What should change?</label>
          <textarea id={`${id}-text`} ref={area} rows={4} autoFocus value={text} readOnly={loading}
            placeholder={kind === 'agent' ? 'Make this agent stricter about tests' : 'Add a review stage before the final build'}
            aria-invalid={tooLong || undefined}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={(e) => { if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) { e.preventDefault(); generate(); } }} />
          {trimmed.length > 3500 && (
            <small className={tooLong ? 'field-error' : 'hint'}>{trimmed.length} / {MAX_INSTRUCTION}</small>
          )}
          <p className="hint">The AI sees the current definition and proposes a full replacement. Nothing is saved until you apply it.</p>
          {dirty && <p className="note warn">AI edits the saved version. Unsaved changes in the form are not included.</p>}
          <div className="row">
            <select aria-label="Model" value={model} disabled={loading}
              onChange={(e) => { const m = e.target.value as GenModel; setModel(m); saveModel(m); }}>
              {MODELS.map((m) => <option key={m} value={m}>{m}</option>)}
            </select>
            <button type="button" className="btn light" disabled={!canGenerate} onClick={generate}>
              {loading ? <><Loader2 size={14} className="spin" aria-hidden /> Generating…</> : <><Sparkles size={14} aria-hidden /> Generate</>}
            </button>
            {loading
              ? <button type="button" className="btn" onClick={cancelRequest}>Cancel</button>
              : <button type="button" className="btn ghost" onClick={close}>Cancel</button>}
          </div>
          <div aria-live="polite">
            {loading && <p role="status" className="muted">Revising {name}…</p>}
            {status === 'error' && (
              <div className="note bad row" role="alert">
                <span>{error}</span>
                <span className="spacer" />
                <button type="button" className="btn small" onClick={generate}>Retry</button>
              </div>
            )}
          </div>
        </section>
      ) : (
        <div className="stack">
          <div className="row wrap">
            <h3 style={{ margin: 0 }} tabIndex={-1}>Proposed changes to <b>{name}</b></h3>
            <span className="spacer" />
            {changes.count > 0 && <span className="badge">{changes.label}</span>}
          </div>
          {changes.count === 0 && <p className="note info">The AI returned the same definition. Nothing would change.</p>}
          {result.kind === 'workflow' && result.missingAgents.length > 0 && (
            <p className="note warn">
              This workflow needs {result.missingAgents.map((a) => `“${a}”`).join(', ')}, which {result.missingAgents.length === 1 ? "isn't" : "aren't"} in the {projectId ? 'project' : 'library'}.
            </p>
          )}
          <p className="hint">{savesHint(current, projectId)}</p>
          {result.kind === 'agent'
            ? <AgentDiff before={current as AgentDef} after={result.agent} />
            : <WorkflowDiff before={current as WorkflowDef} after={result} />}
          {applyError && <div className="note bad" role="alert">{applyError}</div>}
        </div>
      )}
    </Modal>
  );
}

function agentFieldsChanged(a: AgentDef, b: GeneratedAgent) {
  const { removed, added } = diffList(a.tools, b.tools);
  return {
    description: a.description !== b.description,
    model: (a.model ?? '') !== (b.model ?? ''),
    effort: (a.effort ?? '') !== (b.effort ?? ''),
    tools: removed.length + added.length > 0,
    budget: a.maxBudgetUsd !== b.maxBudgetUsd,
    prompt: a.prompt !== b.prompt,
  };
}

function summarize(kind: Kind, current: Current, r: Result): { count: number; label: string } {
  if (kind === 'agent' && r.kind === 'agent') {
    const n = Object.values(agentFieldsChanged(current as AgentDef, r.agent)).filter(Boolean).length;
    return { count: n, label: `${n} ${n === 1 ? 'field' : 'fields'} changed` };
  }
  if (r.kind === 'workflow') {
    const d = diffLines((current as WorkflowDef).raw, r.raw);
    const add = d.filter((l) => l.type === 'add').length;
    const del = d.filter((l) => l.type === 'del').length;
    return { count: add + del, label: `+${add} −${del} lines` };
  }
  return { count: 0, label: '' };
}

function Field({ label, changed, children }: { label: string; changed: boolean; children: React.ReactNode }) {
  if (!changed) return null;
  return (
    <section className="diff-field">
      <h4>{label}</h4>
      {children}
    </section>
  );
}

function Pair({ before, after }: { before: React.ReactNode; after: React.ReactNode }) {
  return (
    <div className="diff-cols">
      <div><small className="hint">Current</small><div className="diff-line del"><span aria-hidden>− </span><span className="sr-only">removed: </span>{before}</div></div>
      <div><small className="hint">Proposed</small><div className="diff-line add"><span aria-hidden>+ </span><span className="sr-only">added: </span>{after}</div></div>
    </div>
  );
}

const muted = (s: string) => <span className="muted">{s}</span>;

function AgentDiff({ before, after }: { before: AgentDef; after: GeneratedAgent }) {
  const ch = agentFieldsChanged(before, after);
  const tools = diffList(before.tools, after.tools);
  const unchanged = [
    !ch.description && 'Description', !ch.model && 'Model', !ch.effort && 'Effort', !ch.tools && 'Tools', !ch.budget && 'Max budget', !ch.prompt && 'Prompt',
  ].filter(Boolean) as string[];
  return (
    <div className="diff-fields">
      <Field label="Description" changed={ch.description}>
        <Pair before={show(before.description, '(empty)')} after={show(after.description, '(empty)')} />
      </Field>
      <Field label="Model" changed={ch.model}>
        <Pair before={before.model ? modelLabel(before.model) : muted('default')} after={after.model ? modelLabel(after.model) : muted('default')} />
      </Field>
      <Field label="Effort" changed={ch.effort}>
        <Pair before={show(before.effort, 'default')} after={show(after.effort, 'default')} />
      </Field>
      <Field label="Tools" changed={ch.tools}>
        <div className="diff-cols">
          <div>
            <small className="hint">Current</small>
            <div className="chips">
              {before.tools.map((t) => tools.removed.includes(t)
                ? <span key={t} className="chip diff-line del"><span aria-hidden>− </span><span className="sr-only">removed: </span>{t}</span>
                : <span key={t} className="chip" style={{ cursor: 'default' }}>{t}</span>)}
              {before.tools.length === 0 && muted('none')}
            </div>
          </div>
          <div>
            <small className="hint">Proposed</small>
            <div className="chips">
              {after.tools.map((t) => tools.added.includes(t)
                ? <span key={t} className="chip diff-line add"><span aria-hidden>+ </span><span className="sr-only">added: </span>{t}</span>
                : <span key={t} className="chip" style={{ cursor: 'default' }}>{t}</span>)}
              {after.tools.length === 0 && muted('none')}
            </div>
          </div>
        </div>
      </Field>
      <Field label="Max budget" changed={ch.budget}>
        <Pair before={before.maxBudgetUsd != null ? `$${before.maxBudgetUsd}` : muted('no limit')} after={after.maxBudgetUsd != null ? `$${after.maxBudgetUsd}` : muted('no limit')} />
      </Field>
      <Field label="Prompt" changed={ch.prompt}>
        <DiffView lines={diffLines(before.prompt, after.prompt)} />
      </Field>
      {unchanged.length > 0 && <p className="hint">Unchanged: {unchanged.join(', ')}</p>}
    </div>
  );
}

function WorkflowDiff({ before, after }: { before: WorkflowDef; after: Extract<Result, { kind: 'workflow' }> }) {
  const stages = after.workflow.stages as { id: string; type: string; agent?: string; fixAgent?: string; maxParallel?: number; optional?: boolean }[];
  const old = new Map(before.stages.map((s) => [s.id, JSON.stringify(s)]));
  const tag = (s: unknown & { id: string }) => (!old.has(s.id) ? 'new' : old.get(s.id) !== JSON.stringify(s) ? 'changed' : '');
  return (
    <div className="diff-fields">
      <section className="diff-field">
        <h4>Proposed stages</h4>
        <div className="pipeline" aria-label="Proposed pipeline">
          {stages.map((s) => (
            <div key={s.id} className={`stage-chip ${s.optional ? 'optional' : ''}`}>
              <b>{s.id}</b>
              <small>{s.type === 'fanout' ? `parallel tasks ×${s.maxParallel ?? 3}` : s.agent}{s.type === 'verify' ? ` ↺ ${s.fixAgent ?? 'engineer'}` : ''}</small>
              {tag(s) && <span className="chip-flags"><i>{tag(s) === 'new' ? '+ new' : '~ changed'}</i></span>}
            </div>
          ))}
        </div>
      </section>
      <section className="diff-field">
        <h4>Definition</h4>
        <DiffView lines={diffLines(before.raw, after.raw)} />
      </section>
    </div>
  );
}

type Row = { kind: 'line'; line: DiffLine } | { kind: 'gap'; start: number; lines: DiffLine[] };

/** Unified line diff; long unchanged runs collapse into an expandable gap. */
function DiffView({ lines }: { lines: DiffLine[] }) {
  const [open, setOpen] = useState<Set<number>>(new Set());
  const rows: Row[] = [];
  for (let i = 0; i < lines.length;) {
    if (lines[i].type !== 'same') { rows.push({ kind: 'line', line: lines[i] }); i++; continue; }
    let j = i;
    while (j < lines.length && lines[j].type === 'same') j++;
    const run = lines.slice(i, j);
    if (run.length > COLLAPSE_OVER && !open.has(i)) {
      const head = i === 0 ? 0 : CONTEXT;
      const tail = j === lines.length ? 0 : CONTEXT;
      run.slice(0, head).forEach((line) => rows.push({ kind: 'line', line }));
      rows.push({ kind: 'gap', start: i, lines: run.slice(head, run.length - tail) });
      run.slice(run.length - tail).forEach((line) => rows.push({ kind: 'line', line }));
    } else run.forEach((line) => rows.push({ kind: 'line', line }));
    i = j;
  }
  return (
    <div className="code-block diff" tabIndex={0} role="group" aria-label="Differences">
      {rows.map((r, k) => r.kind === 'gap' ? (
        <button key={k} type="button" className="diff-collapse" onClick={() => setOpen(new Set(open).add(r.start))}>
          … {r.lines.length} unchanged lines
        </button>
      ) : (
        <div key={k} className={`diff-line ${r.line.type}`}>
          <span aria-hidden>{r.line.type === 'add' ? '+ ' : r.line.type === 'del' ? '− ' : '  '}</span>
          {r.line.type !== 'same' && <span className="sr-only">{r.line.type === 'add' ? 'added: ' : 'removed: '}</span>}
          {r.line.text || ' '}
        </div>
      ))}
    </div>
  );
}
