import { useEffect, useMemo, useRef, useState, type ReactNode, type MouseEvent } from 'react';
import { marked } from 'marked';
import { X } from 'lucide-react';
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
  onRun, children, kind = 'secondary', confirm, disabled, small,
}: {
  onRun: () => Promise<unknown>;
  children: ReactNode;
  kind?: 'primary' | 'secondary' | 'danger' | 'ghost';
  confirm?: string;
  disabled?: boolean;
  small?: boolean;
}) {
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string>();
  const cls = { primary: 'light', secondary: '', danger: 'danger', ghost: 'ghost' }[kind];
  return (
    <span className="action">
      <button
        className={`btn ${cls} ${small ? 'small' : ''}`}
        disabled={busy || disabled}
        onClick={async () => {
          if (confirm && !window.confirm(confirm)) return;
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
export function Tabs<T extends string>({ tabs, value, onChange }: { tabs: [T, string][]; value: T; onChange: (t: T) => void }) {
  return (
    <div className="seg" role="tablist">
      {tabs.map(([id, label]) => (
        <button key={id} role="tab" aria-selected={value === id} className={value === id ? 'active' : ''} onClick={() => onChange(id)}>
          {label}
        </button>
      ))}
    </div>
  );
}

export function Modal({ title, onClose, children, footer, wide }: {
  title: ReactNode; onClose: () => void; children: ReactNode; footer?: ReactNode; wide?: boolean;
}) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && onClose();
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [onClose]);
  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className={`dialog ${wide ? 'wide' : ''}`} role="dialog" aria-modal>
        <div className="dialog-head">
          <h2>{title}</h2>
          <span className="spacer" />
          <button className="icon-btn" onClick={onClose} aria-label="Close"><X size={16} /></button>
        </div>
        <div className="dialog-body">{children}</div>
        {footer && <div className="dialog-foot">{footer}</div>}
      </div>
    </div>
  );
}

export const money = (n: number) => `$${n.toFixed(n < 1 ? 3 : 2)}`;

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
        <Action kind="primary" onRun={() => api('POST', `/runs/${run.id}/approve`)}>Approve & continue</Action>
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
