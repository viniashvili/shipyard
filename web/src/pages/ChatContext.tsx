import { useEffect, useRef, useState } from 'react';
import { FileText, Minimize2 } from 'lucide-react';
import { api, ApiError, type ChatMessage, type ChatSummary } from '../api.ts';
import type { ChatHandoff } from '../types.ts';
import { Action, ago } from '../components.tsx';
import { StatusIcon } from '../icons.tsx';
import './chatContext.css';

export const HANDOFF_LIMIT = 64 * 1024;
export const COMPACT_HINT = 'Compacting the conversation — you can send when it finishes';

export type MeterLevel = 'ok' | 'warn' | 'crit' | 'unknown';
const known = (tokens?: number | null, win?: number | null) => tokens != null && win != null && win > 0;

export function contextPct(tokens: number, win: number) {
  return Math.round((tokens / win) * 100);
}

export function meterLevel(tokens?: number | null, win?: number | null): MeterLevel {
  if (!known(tokens, win)) return 'unknown';
  const r = (tokens! / win!) * 100;
  return r >= 85 ? 'crit' : r >= 60 ? 'warn' : 'ok';
}

export function formatTokens(n: number) {
  if (n < 1000) return String(n);
  if (n < 1_000_000) return `${Math.round(n / 1000)}k`;
  return `${Number((n / 1e6).toFixed(1))}M`;
}

const agoText = (iso: string) => { const a = ago(iso); return a === 'now' ? 'just now' : `${a} ago`; };
const byteLen = (s: string) => new TextEncoder().encode(s).length;

/** Copy for a failed compact request, shared by the button and the command palette. */
export function compactErrorText(e: unknown): string {
  const msg = (e as Error).message ?? String(e);
  if (e instanceof ApiError) {
    if (e.code === 'NOT_FOUND') return 'This chat no longer exists.';
    if (e.code === 'CONFLICT') return /compact/i.test(msg) ? 'Already compacting.' : 'Wait for the reply to finish before compacting.';
  }
  return msg;
}

export async function requestCompact(projectId: string, chatId: string) {
  await api('POST', `/projects/${projectId}/chats/${chatId}/compact`);
}

// ---------------------------------------------------------------- meter
export function ContextMeter({ tokens, window: win, busy }: { tokens?: number | null; window?: number | null; busy?: boolean }) {
  const level = meterLevel(tokens, win);
  let text = '—';
  let tip = 'Context usage not known yet. It appears after the first reply.';
  let pct = 0;
  if (tokens != null && win != null && known(tokens, win)) {
    pct = contextPct(tokens, win);
    text = `${pct}% · ${formatTokens(tokens)} / ${formatTokens(win)}`;
    tip = `${tokens.toLocaleString('en-US')} of ${win.toLocaleString('en-US')} tokens used (${pct}%)`;
    if (level === 'warn' || level === 'crit') tip += ' — consider compacting';
    if (busy) tip += ' (updates when the reply finishes)';
  }
  return (
    <span
      className={`ctx-meter ctx-${level} mono ${busy ? 'ctx-busy' : ''}`}
      role="meter"
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={Math.min(pct, 100)}
      aria-label={tip}
      title={tip}
      tabIndex={0}
    >
      <span className="ctx-bar" aria-hidden><i style={{ width: `${Math.min(pct, 100)}%` }} /></span>
      <span className="ctx-text">{text}</span>
    </span>
  );
}

// ---------------------------------------------------------------- compact button
export function CompactButton({ projectId, chatId, summary, streaming, disabled, hasMessages, onError }: {
  projectId: string; chatId?: string; summary?: ChatSummary; streaming: boolean; disabled?: boolean; hasMessages: boolean;
  onError: (msg?: string) => void;
}) {
  const [inflight, setInflight] = useState(false);
  const compacting = inflight || !!summary?.compacting;
  const prev = useRef(false);
  const [live, setLive] = useState('');
  useEffect(() => {
    if (prev.current && !summary?.compacting) setLive('Compaction finished');
    prev.current = !!summary?.compacting;
  }, [summary?.compacting]);
  const off = !!disabled || streaming || compacting || !chatId || !hasMessages;
  const tip = !chatId || !hasMessages ? 'Nothing to compact yet'
    : streaming ? 'Wait for the reply to finish'
    : 'Save a handoff, then start a fresh context. History stays visible.';
  const run = async () => {
    if (!chatId) return;
    setInflight(true);
    onError(undefined);
    setLive('Compacting conversation');
    try {
      await requestCompact(projectId, chatId);
    } catch (e) {
      const t = compactErrorText(e);
      onError(t);
      setLive(t);
    } finally {
      setInflight(false);
    }
  };
  return (
    <span className="ctx-compact">
      <button className="btn ghost small" disabled={off} aria-busy={compacting} title={tip} onClick={run}>
        {compacting ? <StatusIcon status="running" size={13} /> : <Minimize2 size={13} />} {compacting ? 'Compacting…' : 'Compact'}
      </button>
      <span className="ctx-sr" aria-live="polite">{live}</span>
    </span>
  );
}

// ---------------------------------------------------------------- handoff chip
export function HandoffChip({ summary, onOpen }: { summary?: ChatSummary; onOpen: () => void }) {
  const [, tick] = useState(0);
  useEffect(() => { const t = setInterval(() => tick((n) => n + 1), 60_000); return () => clearInterval(t); }, []);
  if (!summary) return null;
  const compacting = !!summary.compacting;
  const label = compacting ? 'Writing handoff…'
    : summary.handoffAt ? `Handoff written ${agoText(summary.handoffAt)}` : 'No handoff yet';
  return (
    <button
      className="btn ghost small ctx-chip"
      disabled={compacting}
      aria-label={label}
      title={summary.handoffAt && !compacting ? new Date(summary.handoffAt).toLocaleString() : undefined}
      onClick={onOpen}
    >
      {compacting ? <StatusIcon status="running" size={13} /> : <FileText size={13} />}
      <span className="ctx-chip-text">{label}</span>
    </button>
  );
}

// ---------------------------------------------------------------- handoff dialog
const PLACEHOLDER = '# Handoff\n\n## Goal\n\n## Decisions made and why\n\n## Current state\n\n## Open questions\n\n## Relevant files/branches/run ids\n\n## Next steps\n';

export function HandoffDialog({ projectId, chatId, summary, onClose, onSaved }: {
  projectId: string; chatId: string; summary?: ChatSummary; onClose: () => void; onSaved?: (h: ChatHandoff) => void;
}) {
  const base = `/projects/${projectId}/chats/${chatId}/handoff`;
  const [saved, setSaved] = useState<ChatHandoff>();
  const [text, setText] = useState('');
  const [error, setError] = useState<string>();
  const [loading, setLoading] = useState(true);
  const [ok, setOk] = useState(false);
  const [replaced, setReplaced] = useState(false);
  const [n, setN] = useState(0);
  const area = useRef<HTMLTextAreaElement>(null);
  const compacting = !!summary?.compacting;
  const dirtyRef = useRef(false);
  const wasCompacting = useRef(compacting);
  const dirty = !!saved && text !== saved.content;
  dirtyRef.current = dirty;

  useEffect(() => {
    let on = true;
    setLoading(true);
    api<ChatHandoff>('GET', base)
      .then((h) => {
        if (!on) return;
        if (dirtyRef.current && wasCompacting.current) setReplaced(true);
        setSaved(h); setText(h.content ?? ''); setError(undefined);
      })
      .catch((e) => on && setError((e as Error).message))
      .finally(() => on && setLoading(false));
    return () => { on = false; };
  }, [base, n]);

  useEffect(() => {
    if (wasCompacting.current && !compacting) setN((x) => x + 1);
    wasCompacting.current = compacting;
  }, [compacting]);
  useEffect(() => { if (!loading && !error) area.current?.focus(); }, [loading, error]);

  const close = () => {
    if (dirtyRef.current && !window.confirm('Discard unsaved changes?')) return;
    onClose();
  };
  useEffect(() => {
    const h = (e: KeyboardEvent) => { if (e.key === 'Escape') close(); };
    window.addEventListener('keydown', h);
    return () => window.removeEventListener('keydown', h);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const size = byteLen(text);
  const over = size > HANDOFF_LIMIT;
  const kb = (b: number) => `${(b / 1024).toFixed(1)} KB`;
  const empty = !!saved && !saved.content.trim();

  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && close()}>
      <div className="dialog wide" role="dialog" aria-modal aria-labelledby="ctx-handoff-title">
        <div className="dialog-head">
          <span id="ctx-handoff-title">Handoff</span>
          <span className="spacer" />
          <button className="icon-btn" aria-label="Close" onClick={close}>✕</button>
        </div>
        <div className="dialog-body">
          {error ? (
            <div className="stack">
              <div className="note bad">{error}</div>
              <div><button className="btn small" onClick={() => setN((x) => x + 1)}>Retry</button></div>
            </div>
          ) : (
            <>
              <p className="hint">
                {empty ? 'No handoff yet. One is written automatically before every compaction. ' : saved?.updatedAt ? `Written ${agoText(saved.updatedAt)}. ` : ''}
                Injected into the assistant's context after a compaction. Each new compaction overwrites this file, including your edits.
              </p>
              {compacting && <div className="note info">A compaction is running and will overwrite this file.</div>}
              {replaced && <div className="note warn">Your unsaved edits were replaced by the new handoff.</div>}
              <textarea
                ref={area}
                className="code ctx-handoff-text"
                rows={18}
                spellCheck={false}
                aria-label="Handoff content"
                value={text}
                readOnly={compacting}
                disabled={loading}
                placeholder={loading ? 'Loading…' : PLACEHOLDER}
                onChange={(e) => { setText(e.target.value); setOk(false); setReplaced(false); }}
              />
              <span className={`hint ${over ? 'action-error ctx-over' : ''}`}>{kb(size)} of 64 KB{over ? ' — too large to save' : ''}</span>
            </>
          )}
        </div>
        <div className="dialog-foot">
          <Action
            kind="primary"
            disabled={!dirty || over || compacting || loading || !!error}
            onRun={async () => {
              const h = await api<ChatHandoff>('PUT', base, { content: text });
              const next = { content: h?.content ?? text, updatedAt: h?.updatedAt ?? new Date().toISOString() };
              setSaved(next); setText(next.content); setOk(true);
              onSaved?.(next);
            }}
          >Save</Action>
          {dirty && !ok && <span className="hint">Unsaved changes</span>}
          {ok && !dirty && <span className="ok-text">Saved</span>}
          <span className="spacer" />
          <button className="btn ghost" onClick={close}>Close</button>
        </div>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------- divider
export function CompactedDivider({ msg }: { msg: Extract<ChatMessage, { kind: 'compacted' }> }) {
  const d = new Date(msg.ts);
  const time = isNaN(d.getTime()) ? '' : d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false });
  const label = msg.auto ? (msg.pct != null ? `Auto-compacted at ${msg.pct}%` : 'Auto-compacted') : 'Conversation compacted';
  return (
    <div className={`ctx-divider ${msg.auto ? 'ctx-auto' : ''}`} role="separator" aria-label={`${label}${time ? ` at ${time}` : ''}`} title={isNaN(d.getTime()) ? undefined : d.toLocaleString()}>
      <div className="ctx-divider-body">
        <span className="ctx-divider-label"><Minimize2 size={12} /> {label}{time && ` · ${time}`}</span>
        <span className="ctx-divider-sub">Earlier messages are kept here. The assistant continues from the handoff.</span>
      </div>
    </div>
  );
}
