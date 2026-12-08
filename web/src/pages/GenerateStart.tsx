import { useEffect, useId, useRef, useState } from 'react';
import { Loader2, Sparkles } from 'lucide-react';
import { api, ApiError } from '../api.ts';
import type { GenerateResult } from '../types.ts';
import { MODELS, modelField, saveModel, storedModel, type GenChoice } from '../generateModel.ts';
import { modelLabel, settingsChatModel } from '../models.ts';
import { useUi } from '../ui.tsx';

/** Start phase of "new agent / workflow": describe it for the model, or go straight to the blank form. Persists nothing. */
export function GenerateStart({ kind, projectId, onGenerated, onManual, onCancel }: {
  kind: 'agent' | 'workflow'; projectId?: string;
  onGenerated: (r: GenerateResult) => void; onManual: () => void; onCancel?: () => void;
}) {
  const id = useId();
  const [description, setDescription] = useState('');
  const [status, setStatus] = useState<'idle' | 'loading' | 'error'>('idle');
  const [error, setError] = useState('');
  const [model, setModel] = useState<GenChoice>(storedModel);
  const settings = useUi()?.settings;
  const abort = useRef<AbortController | null>(null);
  const area = useRef<HTMLTextAreaElement>(null);
  const loading = status === 'loading';

  useEffect(() => {
    area.current?.focus();
    return () => abort.current?.abort();
  }, []);

  const generate = async () => {
    const text = (area.current?.value ?? description).trim();
    if (!text || loading) return;
    const ctl = new AbortController();
    abort.current = ctl;
    setStatus('loading');
    setError('');
    try {
      const r = await api<GenerateResult>('POST', '/library/generate', { kind, description: text, projectId, ...modelField(model) }, ctl.signal);
      if (ctl.signal.aborted) return;
      onGenerated(r);
    } catch (e) {
      if (ctl.signal.aborted || (e as Error).name === 'AbortError') return;
      setError(e instanceof ApiError ? e.message : "Couldn't reach the server. Try again.");
      setStatus('error');
    }
  };

  const cancel = () => {
    abort.current?.abort();
    setStatus('idle');
    setError('');
    setTimeout(() => area.current?.focus(), 0);
  };

  return (
    <div className="stack">
      <h2>{kind === 'agent' ? 'New agent' : 'New workflow'}</h2>
      <section className="gen-box" aria-busy={loading}>
        <label htmlFor={`${id}-desc`}>Describe what you want</label>
        <textarea id={`${id}-desc`} ref={area} rows={4} value={description} readOnly={loading}
          placeholder={kind === 'agent' ? 'A reviewer that checks for security issues' : 'Plan, build and review a small fix'}
          onChange={(e) => setDescription(e.target.value)}
          onKeyDown={(e) => { if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) { e.preventDefault(); generate(); } }} />
        <div className="row">
          <select aria-label="Model" title="Uses your Chat model setting" value={model} disabled={loading}
            onChange={(e) => {
              const m = e.target.value as GenChoice;
              setModel(m);
              saveModel(m);
            }}>
            <option value="default">{`Default (${modelLabel(settingsChatModel(settings ?? {}))})`}</option>
            {MODELS.map((m) => <option key={m} value={m}>{m}</option>)}
          </select>
          <button type="button" className="btn light" disabled={!description.trim() || loading} onClick={generate}>
            {loading ? <><Loader2 size={14} className="spin" aria-hidden /> Generating…</> : <><Sparkles size={14} aria-hidden /> Generate</>}
          </button>
          {loading && <button type="button" className="btn" onClick={cancel}>Cancel</button>}
        </div>
        <div aria-live="polite">
          {loading && <p role="status" className="muted">Generating your {kind}…</p>}
          {status === 'error' && (
            <div className="note bad row" role="alert">
              <span>{error}</span>
              <span className="spacer" />
              <button type="button" className="btn small" onClick={generate}>Retry</button>
            </div>
          )}
        </div>
      </section>
      <div className="or-divider">or</div>
      <div className="row">
        <button type="button" className="btn" disabled={loading} onClick={onManual}>Create manually</button>
        <span className="spacer" />
        {onCancel && !loading && <button type="button" className="btn ghost" onClick={onCancel}>Cancel</button>}
      </div>
    </div>
  );
}
