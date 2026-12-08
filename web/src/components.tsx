import { useContext, useEffect, useId, useMemo, useRef, useState, useSyncExternalStore, type ReactNode, type MouseEvent, type RefObject } from 'react';
import { marked } from 'marked';
import { Check, ChevronRight, X } from 'lucide-react';
import { UiContext } from './ui.tsx';
import { api, navigate, type LogEvent, type Run } from './api.ts';

export function Link({ to, children, className, title, 'aria-current': ariaCurrent }: { to: string; children: ReactNode; className?: string; title?: string; 'aria-current'?: 'page' }) {
  return (
    <a
      href={to}
      className={className}
      title={title}
      aria-current={ariaCurrent}
      onClick={(e: MouseEvent) => {
        if (e.metaKey || e.ctrlKey || e.button !== 0) return;
        e.preventDefault();
        navigate(to);
      }}
    >
      {children}
    </a>
  );
}

const STATUS_TONE: Record<string, string> = {
  completed: 'ok', done: 'ok', pass: 'ok',
  running: 'run', merging: 'run', queued: 'run',
  awaiting_approval: 'warn', interrupted: 'warn', blocked: 'warn',
  failed: 'bad', fail: 'bad', cancelled: 'muted',
  pending: 'muted', skipped: 'muted',
  builtin: 'muted', global: 'info', project: 'accent',
};

export function Badge({ value, label }: { value: string; label?: string }) {
  const text = label ?? value.replace(/_/g, ' ');
  return <span className={`badge tone-${STATUS_TONE[value] ?? 'muted'}`}>{text.charAt(0).toUpperCase() + text.slice(1)}</span>;
}

export function Markdown({ source }: { source: string }) {
  const html = useMemo(() => marked.parse(source, { async: false }) as string, [source]);
  return <div className="markdown" dangerouslySetInnerHTML={{ __html: html }} />;
}

export function ErrorNote({ error }: { error?: string }) {
  return error ? <div className="note bad">{error}</div> : null;
}

/** Button that runs an async action, shows progress and surfaces the error. */
export function Action({
  onRun, children, kind = 'secondary', confirm, destructive, disabled, small,
}: {
  onRun: () => Promise<unknown>;
  children: ReactNode;
  kind?: 'primary' | 'secondary' | 'danger' | 'ghost';
  confirm?: string;
  /** A delete or cancel that the "Confirm before destructive actions" setting can switch off. */
  destructive?: boolean;
  disabled?: boolean;
  small?: boolean;
}) {
  const ui = useContext(UiContext);
  const ask = confirm && (!destructive || ui?.settings?.confirmDestructive !== false);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string>();
  const cls = { primary: 'light', secondary: '', danger: 'danger', ghost: 'ghost' }[kind];
  return (
    <span className="action">
      <button
        className={`btn ${cls} ${small ? 'small' : ''}`}
        disabled={busy || disabled}
        onClick={async () => {
          if (ask && !window.confirm(confirm)) return;
          setBusy(true);
          setErr(undefined);
          try {
            await onRun();
          } catch (e) {
            setErr((e as Error).message);
          } finally {
            setBusy(false);
          }
        }}
      >
        {children}
      </button>
      {err && <span className="action-error">{err}</span>}
    </span>
  );
}

/** Segmented control. */
export function Tabs<T extends string>({ tabs, value, onChange, ariaLabelledBy, disabled }: { tabs: [T, string][]; value: T; onChange: (t: T) => void; ariaLabelledBy?: string; disabled?: boolean }) {
  return (
    <div className="seg" role="tablist" aria-labelledby={ariaLabelledBy}>
      {tabs.map(([id, label]) => (
        <button key={id} role="tab" aria-selected={value === id} disabled={disabled} className={value === id ? 'active' : ''} onClick={() => onChange(id)}>
          {label}
        </button>
      ))}
    </div>
  );
}

/** Roving-tabindex radiogroup helper: arrows move focus and select. */
function useRadioKeys<T extends string>(ids: T[], value: T | undefined, onChange: (v: T) => void) {
  return (e: React.KeyboardEvent<HTMLElement>) => {
    const dir = e.key === 'ArrowRight' || e.key === 'ArrowDown' ? 1 : e.key === 'ArrowLeft' || e.key === 'ArrowUp' ? -1 : 0;
    if (!dir || !ids.length) return;
    e.preventDefault();
    const i = value ? ids.indexOf(value) : -1;
    const next = ids[(i + dir + ids.length) % ids.length];
    onChange(next);
    const group = e.currentTarget.closest('[role=radiogroup]');
    requestAnimationFrame(() => group?.querySelectorAll<HTMLElement>('[role=radio]')[ids.indexOf(next)]?.focus());
  };
}

/** Segmented control with radiogroup semantics, for settings (Tabs is for views). */
export function RadioSeg<T extends string>({ items, value, onChange, label, labelledBy, disabled }: {
  items: { id: T; label: ReactNode; icon?: ReactNode }[]; value: T; onChange: (v: T) => void; label?: string; labelledBy?: string; disabled?: boolean;
}) {
  const onKey = useRadioKeys(items.map((i) => i.id), value, onChange);
  const tabbable = items.some((i) => i.id === value) ? value : items[0]?.id;
  return (
    <div className="seg" role="radiogroup" aria-label={label} aria-labelledby={labelledBy}>
      {items.map((it) => (
        <button key={it.id} type="button" role="radio" aria-checked={value === it.id} tabIndex={tabbable === it.id ? 0 : -1} disabled={disabled}
          className={value === it.id ? 'active' : ''} onClick={() => onChange(it.id)} onKeyDown={onKey}>
          {it.icon}{it.label}
        </button>
      ))}
    </div>
  );
}

/** Accent colour picker: round swatches, one tab stop, check mark on the selected one. */
export function Swatches<T extends string>({ items, value, onChange, label, disabled }: {
  items: { id: T; label: string }[]; value: T; onChange: (v: T) => void; label: string; disabled?: boolean;
}) {
  const onKey = useRadioKeys(items.map((i) => i.id), value, onChange);
  const tabbable = items.some((i) => i.id === value) ? value : items[0]?.id;
  return (
    <div className="swatches" role="radiogroup" aria-label={label}>
      {items.map((it) => (
        <button key={it.id} type="button" role="radio" aria-checked={value === it.id} aria-label={it.label} title={it.label}
          tabIndex={tabbable === it.id ? 0 : -1} disabled={disabled} className={`swatch ${value === it.id ? 'on' : ''}`}
          style={{ background: `var(--swatch-${it.id})` }} onClick={() => onChange(it.id)} onKeyDown={onKey}>
          {value === it.id && <Check size={14} aria-hidden="true" />}
        </button>
      ))}
    </div>
  );
}

const FOCUSABLE = 'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

/**
 * Dialog with focus management: focuses `initialFocus` (else the first focusable control in the
 * body/footer), traps Tab, and restores focus to the opener on close (or to `focusFallback` if the
 * opener has unmounted meanwhile).
 */
export function Modal({ title, onClose, children, footer, wide, initialFocus, focusFallback, className }: {
  title: ReactNode; onClose: () => void; children: ReactNode; footer?: ReactNode; wide?: boolean; className?: string;
  initialFocus?: RefObject<HTMLElement | null>; focusFallback?: RefObject<HTMLElement | null>;
}) {
  const box = useRef<HTMLDivElement>(null);
  const closeRef = useRef(onClose);
  closeRef.current = onClose;
  const titleId = useId();
  const fallback = useRef(focusFallback);
  fallback.current = focusFallback;
  const initial = useRef(initialFocus);

  useEffect(() => {
    const opener = document.activeElement as HTMLElement | null;
    const el = box.current;
    const target = initial.current?.current
      ?? el?.querySelector<HTMLElement>(`.dialog-body :is(${FOCUSABLE}), .dialog-foot :is(${FOCUSABLE})`)
      ?? el?.querySelector<HTMLElement>('.dialog-head button');
    target?.focus();
    return () => {
      if (opener && opener.isConnected && opener !== document.body) opener.focus();
      else fallback.current?.current?.focus();
    };
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') { closeRef.current(); return; }
      if (e.key !== 'Tab' || !box.current) return;
      const items = Array.from(box.current.querySelectorAll<HTMLElement>(FOCUSABLE)).filter((n) => n.offsetParent !== null || n === document.activeElement);
      if (!items.length) return;
      const first = items[0];
      const last = items[items.length - 1];
      const active = document.activeElement as HTMLElement | null;
      if (!box.current.contains(active)) { e.preventDefault(); first.focus(); }
      else if (e.shiftKey && active === first) { e.preventDefault(); last.focus(); }
      else if (!e.shiftKey && active === last) { e.preventDefault(); first.focus(); }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className={`dialog ${wide ? 'wide' : ''} ${className ?? ''}`} role="dialog" aria-modal="true" aria-labelledby={titleId} ref={box}>
        <div className="dialog-head">
          <h2 id={titleId}>{title}</h2>
          <span className="spacer" />
          <button className="icon-btn" onClick={onClose} aria-label="Close"><X size={16} /></button>
        </div>
        <div className="dialog-body">{children}</div>
        {footer && <div className="dialog-foot">{footer}</div>}
      </div>
    </div>
  );
}

// ---- toasts: a tiny global store so any component can post one
export interface ToastInput { text: string; action?: { label: string; run: () => void | Promise<unknown> }; kind?: 'info' | 'error' }
interface ToastItem extends ToastInput { id: number }
let toasts: ToastItem[] = [];
let toastSeq = 0;
const toastListeners = new Set<() => void>();
const emitToasts = () => toastListeners.forEach((l) => l());
const dismissToast = (id: number) => { toasts = toasts.filter((t) => t.id !== id); emitToasts(); };
export function toast(t: ToastInput) {
  toasts = [...toasts, { ...t, id: ++toastSeq }].slice(-3);
  emitToasts();
}
export const useToast = () => toast;

function ToastView({ t }: { t: ToastItem }) {
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const start = () => { clearTimeout(timer.current); timer.current = setTimeout(() => dismissToast(t.id), 8000); };
  const stop = () => clearTimeout(timer.current);
  useEffect(() => { start(); return stop; }, []); // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <div className={`toast ${t.kind === 'error' ? 'bad' : ''}`} role={t.kind === 'error' ? 'alert' : undefined}
      onMouseEnter={stop} onMouseLeave={start} onFocus={stop} onBlur={start}>
      <span className="toast-text">{t.text}</span>
      {t.action && (
        <button className="btn small" onClick={async () => { dismissToast(t.id); try { await t.action!.run(); } catch (e) { toast({ text: (e as Error).message, kind: 'error' }); } }}>
          {t.action.label}
        </button>
      )}
      <button className="icon-btn" aria-label="Dismiss" onClick={() => dismissToast(t.id)}><X size={14} /></button>
    </div>
  );
}

/** Mount once near the app root. */
export function ToastHost() {
  const list = useSyncExternalStore(
    (cb) => { toastListeners.add(cb); return () => void toastListeners.delete(cb); },
    () => toasts,
  );
  return <div className="toasts" role="status" aria-live="polite">{list.map((t) => <ToastView key={t.id} t={t} />)}</div>;
}

export function ago(iso: string) {
  const s = (Date.now() - new Date(iso).getTime()) / 1000;
  if (s < 60) return 'now';
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  if (s < 86400) return `${Math.floor(s / 3600)}h`;
  return `${Math.floor(s / 86400)}d`;
}

export function duration(from?: string, to?: string) {
  if (!from) return '';
  const s = Math.max(0, ((to ? new Date(to) : new Date()).getTime() - new Date(from).getTime()) / 1000);
  return s < 60 ? `${Math.round(s)}s` : `${Math.floor(s / 60)}m ${Math.round(s % 60)}s`;
}

export function InvocationLog({ events, ids, tall }: { events: LogEvent[]; ids?: string[]; tall?: boolean }) {
  const box = useRef<HTMLDivElement>(null);
  const shown = useMemo(() => (ids ? events.filter((e) => e.invocationId && ids.includes(e.invocationId)) : events), [events, ids]);
  useEffect(() => {
    if (box.current) box.current.scrollTop = box.current.scrollHeight;
  }, [shown.length]);
  return (
    <div className={`log ${tall ? 'tall' : 'compact'}`} ref={box}>
      {shown.map((e, i) => (
        <div key={i} className={`log-line kind-${e.kind}`}>
          <span className="log-time">{new Date(e.ts).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23' })}</span>
          {tall && <span className="log-who">{e.invocationId?.replace(/-\d+$/, '') ?? 'orchestrator'}</span>}
          <span className="log-text">{e.text}</span>
        </div>
      ))}
      {!shown.length && <div className="muted">Nothing yet.</div>}
    </div>
  );
}

/** Feedback box with Approve / Send back for a run waiting at an approval gate. */
export function ApprovalControls({ run }: { run: Run }) {
  const [feedback, setFeedback] = useState('');
  return (
    <div className="stack">
      <textarea rows={2} value={feedback} onChange={(e) => setFeedback(e.target.value)} placeholder="What should change? (only needed to send it back)" />
      <div className="row">
        <Action kind="primary" onRun={async () => {
          // Approving ignores the box: don't let written feedback be thrown away silently.
          if (feedback.trim()) {
            if (window.confirm('Approve ignores what you wrote in the box. Send it back to the agent instead?')) {
              await api('POST', `/runs/${run.id}/reject`, { feedback });
              setFeedback('');
            }
            return;
          }
          await api('POST', `/runs/${run.id}/approve`);
        }}>Approve & continue</Action>
        <Action disabled={!feedback.trim()} onRun={() => api('POST', `/runs/${run.id}/reject`, { feedback })}>Send back</Action>
      </div>
    </div>
  );
}

/** Empty dry-dock line art for empty states. Inline SVG, no external assets. */
export function DryDock({ size = 'lg', className = '' }: { size?: 'lg' | 'sm'; className?: string }) {
  return (
    <svg
      className={`dry-dock ${size === 'sm' ? 'sm' : ''} ${className}`.trim()}
      viewBox="0 0 220 120"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.25"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      role="presentation"
    >
      {/* dock walls, stepped */}
      <path d="M6 40h34v14h22v14h18v36" />
      <path d="M214 40h-34v14h-22v14h-18v36" />
      <path d="M6 40v76h208V40" opacity=".35" />
      {/* keel-block cradle */}
      <path d="M92 108h36M100 108v-6M110 108v-6M120 108v-6" strokeDasharray="3 3" />
      {/* gantry crane */}
      <path d="M150 40V8h50v32M150 16h50M138 8h24" />
      <path d="M176 16v6" />
      {/* waterlines */}
      <path d="M96 84h28M102 92h16" strokeDasharray="4 3" />
      {/* dimension ticks */}
      <path d="M62 78v6M62 81h18M80 78v6M84 118v-4M136 118v-4M84 116h52" opacity=".6" />
      <g className="dry-dock-accent">
        <path d="M176 22v26M176 48a4 4 0 1 1-4 4" />
        <path d="M88 100h44" />
      </g>
    </svg>
  );
}

/** The one disclosure chevron: put it first in a `.disclose` button or a `<summary>`; it turns when open. */
export function Chev() {
  return <ChevronRight size={13} className="chev" aria-hidden />;
}
