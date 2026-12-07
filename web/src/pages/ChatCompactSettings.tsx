import { useEffect, useRef, useState } from 'react';
import { api } from '../api.ts';
import './chatContext.css';

const MIN = 50;
const MAX = 95;
const DEFAULT = 80;

/** Auto-compact toggle and threshold, rendered inside the project's Chat settings card. */
export function CompactSettings({ projectId, enabled, threshold, loaded, onSaved }: {
  projectId: string; enabled: boolean; threshold: number; loaded: boolean; onSaved: () => void;
}) {
  const [on, setOn] = useState(enabled);
  const [value, setValue] = useState(String(threshold));
  const [err, setErr] = useState<string>();
  const [saved, setSaved] = useState(false);
  const last = useRef(threshold);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => setOn(enabled), [enabled]);
  useEffect(() => { last.current = threshold; setValue(String(threshold)); }, [threshold]);
  useEffect(() => () => clearTimeout(timer.current), []);

  const toggle = async (next: boolean) => {
    const prev = on;
    setOn(next);
    setErr(undefined);
    try {
      await api('PATCH', `/projects/${projectId}/config`, { chatAutoCompact: next });
    } catch (e) {
      setOn(prev);
      setErr((e as Error).message);
    }
    onSaved();
  };

  const commit = async () => {
    const t = value.trim();
    const n = Number(t);
    if (!/^\d+$/.test(t) || n < MIN || n > MAX) { setErr(`Enter a whole number from ${MIN} to ${MAX}.`); return; }
    setErr(undefined);
    if (n === last.current) return;
    try {
      await api('PATCH', `/projects/${projectId}/config`, { chatCompactThreshold: n });
      last.current = n;
      setSaved(true);
      clearTimeout(timer.current);
      timer.current = setTimeout(() => setSaved(false), 2000);
      onSaved();
    } catch (e) {
      setErr((e as Error).message);
      setValue(String(last.current));
    }
  };

  return (
    <>
      <label className="row switch-row">
        <input type="checkbox" role="switch" checked={on} disabled={!loaded} onChange={(e) => toggle(e.target.checked)} />
        <span>
          <b>Auto-compact long chats</b>
          <span className="hint" style={{ display: 'block' }}>
            When a chat's context is nearly full, the assistant saves a handoff and starts a fresh context before your next message. Pending run proposals are kept.
          </span>
        </span>
      </label>
      <div className={`ctx-settings-threshold ${on ? '' : 'ctx-dim'}`}>
        <label htmlFor="ctx-threshold">Compact at</label>
        <input
          id="ctx-threshold"
          type="number"
          min={MIN}
          max={MAX}
          step={1}
          inputMode="numeric"
          aria-label="Auto-compact threshold percent"
          aria-describedby="ctx-threshold-hint"
          value={value}
          disabled={!loaded}
          onChange={(e) => { setValue(e.target.value); setErr(undefined); }}
          onBlur={commit}
          onKeyDown={(e) => {
            if (e.key === 'Enter') commit();
            if (e.key === 'Escape') { setValue(String(last.current)); setErr(undefined); }
          }}
        />
        <span>% of the context window</span>
        <span id="ctx-threshold-hint" className="hint">Between {MIN} and {MAX}.</span>
        {saved && <span className="ok-text">Saved</span>}
      </div>
      {err && <span className="action-error" role="alert">{err}</span>}
    </>
  );
}

export { DEFAULT as DEFAULT_COMPACT_THRESHOLD };
