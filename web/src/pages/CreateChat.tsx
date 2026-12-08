import { useEffect, useRef, useState } from 'react';
import { ArrowLeft, ArrowUp, Check, Pencil, Sparkles, Workflow } from 'lucide-react';
import { api, ApiError } from '../api.ts';
import type { GenerateResult, GeneratedAgent } from '../types.ts';
import { Chev, RadioSeg } from '../components.tsx';
import { AgentIcon, StatusIcon } from '../icons.tsx';
import { modelLabel } from '../models.ts';
import { AgentForm, WorkflowForm } from './Library.tsx';

type Kind = 'agent' | 'workflow';
type Built = { name: string; verb: 'Created' | 'Updated'; result: GenerateResult; extra: string[] };
type Msg =
  | { t: 'user'; text: string }
  | { t: 'status'; text: string }
  | { t: 'built'; built: Built }
  | { t: 'error'; text: string };

/**
 * "New agent / workflow" as a conversation: describe it, the AI builds and saves it (adding any agents a workflow
 * needs), and every later message changes what was built. "Create manually" opens the plain form instead.
 */
export function CreateChat({ kind, projectId, existingNames, agentNames, onAddAgent, onOpen, onDone, onBack }: {
  kind: Kind;
  projectId?: string;
  existingNames: string[];
  agentNames?: string[];
  /** Enables a library agent in the project; used for agents a new workflow needs. */
  onAddAgent?: (name: string) => Promise<unknown>;
  /** Opens a saved definition in the edit dialog. */
  onOpen: (name: string) => void;
  /** Something was saved; refresh lists. */
  onDone: (name: string) => void;
  onBack: () => void;
}) {
  const [msgs, setMsgs] = useState<Msg[]>([]);
  const [text, setText] = useState('');
  const [busy, setBusy] = useState(false);
  const [how, setHow] = useState<'ai' | 'manual'>('ai');
  /** The definition this conversation built; later messages revise it. */
  const name = useRef<string | undefined>(undefined);
  const taken = useRef(new Set(existingNames));
  const abort = useRef<AbortController | null>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  const end = useRef<HTMLDivElement>(null);
  const q = projectId ? `?project=${projectId}` : '';
  const layer = projectId ? 'project' : 'global';
  const noun = kind === 'agent' ? 'agent' : 'workflow';

  useEffect(() => { input.current?.focus(); return () => abort.current?.abort(); }, []);
  useEffect(() => { end.current?.scrollIntoView?.({ block: 'end', behavior: 'smooth' }); }, [msgs]);

  const push = (m: Msg) => setMsgs((cur) => [...cur.filter((x) => x.t !== 'status'), m]);
  const status = (s: string) => setMsgs((cur) => [...cur.filter((x) => x.t !== 'status'), { t: 'status', text: s }]);
  const free = (n: string) => {
    let out = n, i = 2;
    while (taken.current.has(out)) out = `${n}-${i++}`;
    return out;
  };
  const saveAgent = (a: GeneratedAgent, as: string) => api('PUT', `/library/agents${q}`, {
    layer, agent: { name: as, description: a.description, model: a.model, effort: a.effort || undefined, tools: a.tools, prompt: a.prompt },
  });

  /** Makes every agent a workflow names exist: enable it from the library, or have the AI write it. */
  const addMissing = async (missing: string[], workflow: string, signal: AbortSignal) => {
    const added: string[] = [];
    for (const a of missing) {
      if (onAddAgent) {
        try { await onAddAgent(a); added.push(a); continue; } catch { /* not in the library: write it */ }
      }
      status(`Writing the ${a} agent it needs…`);
      const r = await api<GenerateResult>('POST', '/library/generate',
        { kind: 'agent', description: `An agent named "${a}" for the "${workflow}" workflow. Its name says what it does.`, projectId }, signal);
      if (r.kind !== 'agent') continue;
      await saveAgent(r.agent, a);
      taken.current.add(a);
      added.push(a);
    }
    return added;
  };

  const send = async () => {
    const t = text.trim();
    if (!t || busy) return;
    setText('');
    push({ t: 'user', text: t });
    setBusy(true);
    const ctl = new AbortController();
    abort.current = ctl;
    const first = !name.current;
    status(first ? `Building the ${noun}…` : `Changing ${name.current}…`);
    try {
      const r = first
        ? await api<GenerateResult>('POST', '/library/generate', { kind, description: t, projectId }, ctl.signal)
        : await api<GenerateResult>('POST', '/library/revise', { kind, name: name.current, instruction: t, projectId }, ctl.signal);
      let saved: string;
      let extra: string[] = [];
      if (r.kind === 'agent') {
        saved = first ? free(r.agent.name) : name.current!;
        status(`Saving ${saved}…`);
        await saveAgent(r.agent, saved);
      } else {
        saved = r.workflow.name;
        if (first && taken.current.has(saved)) {
          const renamed = free(saved);
          r.raw = r.raw.replace(/^name:.*$/m, `name: ${renamed}`);
          saved = renamed;
        }
        if (r.missingAgents.length) extra = await addMissing(r.missingAgents, saved, ctl.signal);
        status(`Saving ${saved}…`);
        await api('PUT', `/library/workflows${q}`, { layer, raw: r.raw });
      }
      name.current = saved;
      taken.current.add(saved);
      push({ t: 'built', built: { name: saved, verb: first ? 'Created' : 'Updated', result: r, extra } });
      onDone(saved);
    } catch (e) {
      if (ctl.signal.aborted) push({ t: 'error', text: 'Stopped.' });
      else push({ t: 'error', text: e instanceof ApiError ? e.message : "Couldn't reach the server. Try again." });
    } finally {
      setBusy(false);
      setTimeout(() => input.current?.focus(), 0);
    }
  };

  const empty = msgs.length === 0;
  const composer = (
    <div className="card chat-composer-card">
      <textarea ref={input} className="composer" rows={1} value={text} aria-label="Message"
        placeholder={empty
          ? (kind === 'agent' ? 'A reviewer that checks every change for security issues…' : 'Plan the change, build it, then review it…')
          : `Ask for a change to ${name.current ?? `the ${noun}`}…`}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key !== 'Enter' || e.shiftKey || e.nativeEvent.isComposing) return;
          e.preventDefault();
          send();
        }} />
      <div className="row chat-composer-foot">
        <span className="spacer" />
        {busy
          ? <button type="button" className="btn" onClick={() => abort.current?.abort()}>Stop</button>
          : <button type="button" className="btn light" disabled={!text.trim()} onClick={send}><ArrowUp size={14} /> {empty ? 'Build' : 'Send'}</button>}
      </div>
    </div>
  );

  const plural = kind === 'agent' ? 'agents' : 'workflows';
  const backBtn = (
    <button type="button" className="btn ghost create-back" onClick={onBack}><ArrowLeft size={14} /> Back to {plural}</button>
  );
  const switcher = (
    <div className="edit-how create-how">
      <RadioSeg<'ai' | 'manual'>
        label={`How to create the ${noun}`}
        value={how}
        onChange={setHow}
        items={[
          { id: 'ai', label: 'With AI', icon: <Sparkles size={13} aria-hidden className="ai" /> },
          { id: 'manual', label: 'Manual', icon: <Pencil size={13} aria-hidden /> },
        ]}
      />
    </div>
  );

  return (
    <div className="create-chat">
      {how === 'manual' ? (
        <div className="create-manual">
          <div className="create-col">
            <div className="create-title">
              <Pencil size={24} className="muted" aria-hidden />
              <h2>New {noun}</h2>
              {switcher}
              <p className="hint">Fill in the fields yourself. You can switch to AI any time.</p>
            </div>
            <div className="card create-form">
              {kind === 'agent'
                ? <AgentForm bare projectId={projectId} existingNames={existingNames} onCancel={onBack}
                    onSaved={(n) => { onDone(n); onBack(); }} />
                : <WorkflowForm bare projectId={projectId} existingNames={existingNames} agentNames={agentNames} onAddAgent={onAddAgent}
                    onCancel={onBack} onSaved={(n) => { onDone(n); onBack(); }} />}
            </div>
          </div>
        </div>
      ) : empty ? (
        <div className="create-hero">
          <Sparkles size={26} className="ai" aria-hidden />
          <h2>New {noun}</h2>
          {switcher}
          <p className="hint">Describe it and the AI builds and saves it. Keep talking to change it.</p>
          {composer}
          {backBtn}
        </div>
      ) : (
        <>
          <div className="chat-thread" role="log" aria-live="polite">
            <div className="chat-thread-inner">
              {msgs.map((m, i) => m.t === 'user' ? <div key={i} className="bubble">{m.text}</div>
                : m.t === 'status' ? <div key={i} className="say row muted"><StatusIcon status="running" size={14} /> {m.text}</div>
                : m.t === 'error' ? <div key={i} className="note bad">{m.text}</div>
                : <BuiltCard key={i} built={m.built} onOpen={() => onOpen(m.built.name)} />)}
              {!busy && <div className="create-finish">{name.current
                ? <button type="button" className="btn light" onClick={onBack}><Check size={14} /> Done, back to {plural}</button>
                : backBtn}</div>}
              <div ref={end} />
            </div>
          </div>
          <div className="chat-composer">{composer}</div>
        </>
      )}
    </div>
  );
}

function BuiltCard({ built, onOpen }: { built: Built; onOpen: () => void }) {
  const r = built.result;
  return (
    <div className="card built-card">
      <div className="row">
        {r.kind === 'agent' ? <AgentIcon name={built.name} size="lg" /> : <span className="def-glyph sm"><Workflow size={14} /></span>}
        <div className="built-title">
          <span className="built-verb"><Check size={13} aria-hidden /> {built.verb}</span>
          <b>{built.name}</b>
        </div>
        <span className="spacer" />
        <button type="button" className="btn small" onClick={onOpen}><Pencil size={13} /> Open</button>
      </div>
      <p className="built-desc">{r.kind === 'agent' ? r.agent.description : r.workflow.description}</p>
      {r.kind === 'agent' ? (
        <>
          <span className="hint">{modelLabel(r.agent.model) || 'default model'} · {r.agent.tools.length} tools</span>
          <details className="built-more"><summary><Chev /> Prompt</summary><pre className="code-block">{r.agent.prompt}</pre></details>
        </>
      ) : (
        <>
          <span className="hint">{(r.workflow.stages as { id: string }[]).map((s) => s.id).join(' → ')}</span>
          {built.extra.length > 0 && <span className="hint">Also added the agents it needs: {built.extra.join(', ')}</span>}
          <details className="built-more"><summary><Chev /> YAML</summary><pre className="code-block">{r.raw}</pre></details>
        </>
      )}
    </div>
  );
}
