import { useEffect, useRef, useState } from 'react';
import { ArrowLeft, ArrowUp, Check, Pencil, Sparkles } from 'lucide-react';
import { api, ApiError } from '../api.ts';
import type { GenerateResult, GeneratedAgent } from '../types.ts';
import { Chev, RadioSeg } from '../components.tsx';
import { AgentIcon, StatusIcon } from '../icons.tsx';
import { modelLabel } from '../models.ts';
import { AgentForm } from './Library.tsx';

type Built = { name: string; verb: 'Created' | 'Updated'; agent: GeneratedAgent };
type Msg =
  | { t: 'user'; text: string }
  | { t: 'status'; text: string }
  | { t: 'built'; built: Built }
  | { t: 'error'; text: string };

/**
 * "New agent" as a conversation: describe it, the AI builds and saves it, and every later message changes what was
 * built. "Manual" opens the plain form instead.
 */
export function CreateChat({ projectId, existingNames, onOpen, onDone, onBack }: {
  projectId?: string;
  existingNames: string[];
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

  const send = async () => {
    const t = text.trim();
    if (!t || busy) return;
    setText('');
    push({ t: 'user', text: t });
    setBusy(true);
    const ctl = new AbortController();
    abort.current = ctl;
    const first = !name.current;
    status(first ? 'Building the agent…' : `Changing ${name.current}…`);
    try {
      const r = first
        ? await api<GenerateResult>('POST', '/library/generate', { description: t, projectId }, ctl.signal)
        : await api<GenerateResult>('POST', '/library/revise', { name: name.current, instruction: t, projectId }, ctl.signal);
      const saved = first ? free(r.agent.name) : name.current!;
      status(`Saving ${saved}…`);
      await saveAgent(r.agent, saved);
      name.current = saved;
      taken.current.add(saved);
      push({ t: 'built', built: { name: saved, verb: first ? 'Created' : 'Updated', agent: r.agent } });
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
          ? 'A reviewer that checks every change for security issues…'
          : `Ask for a change to ${name.current ?? 'the agent'}…`}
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

  const backBtn = (
    <button type="button" className="btn ghost create-back" onClick={onBack}><ArrowLeft size={14} /> Back to agents</button>
  );
  const switcher = (
    <div className="edit-how create-how">
      <RadioSeg<'ai' | 'manual'>
        label="How to create the agent"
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
              <h2>New agent</h2>
              {switcher}
            </div>
            <div className="card create-form">
              <AgentForm bare projectId={projectId} existingNames={existingNames} onCancel={onBack}
                onSaved={(n) => { onDone(n); onBack(); }} />
            </div>
          </div>
        </div>
      ) : empty ? (
        <div className="create-hero">
          <Sparkles size={26} className="ai" aria-hidden />
          <h2>New agent</h2>
          {switcher}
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
                ? <button type="button" className="btn light" onClick={onBack}><Check size={14} /> Done, back to agents</button>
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
  const a = built.agent;
  return (
    <div className="card built-card">
      <div className="row">
        <AgentIcon name={built.name} size="lg" />
        <div className="built-title">
          <span className="built-verb"><Check size={13} aria-hidden /> {built.verb}</span>
          <b>{built.name}</b>
        </div>
        <span className="spacer" />
        <button type="button" className="btn small" onClick={onOpen}><Pencil size={13} /> Open</button>
      </div>
      <p className="built-desc">{a.description}</p>
      <span className="hint">{modelLabel(a.model) || 'default model'} · {a.tools.length} tools</span>
      <details className="built-more"><summary><Chev /> Prompt</summary><pre className="code-block">{a.prompt}</pre></details>
    </div>
  );
}
