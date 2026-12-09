import {
  Bot, Building2, CalendarCheck, CircleCheck, CircleDot, CircleX, ClipboardList, Compass, Container, Cpu, Crown, FlaskConical,
  Landmark, LoaderCircle, Megaphone, Monitor, Network, Palette, PauseCircle, PenLine, PenTool, ScanEye, SearchCheck, Server,
  ShieldCheck, TrendingUp, Wrench, CircleSlash, type LucideIcon,
} from 'lucide-react';
import type { Run } from './api.ts';

const AGENTS: Record<string, [LucideIcon, string]> = {
  orchestrator: [Crown, 'var(--ag-lead)'],
  'product-manager': [ClipboardList, 'var(--ag-pm)'],
  designer: [Palette, 'var(--ag-designer)'],
  architect: [Network, 'var(--ag-architect)'],
  'backend-engineer': [Server, 'var(--ag-backend)'],
  'frontend-engineer': [Monitor, 'var(--ag-frontend)'],
  engineer: [Wrench, 'var(--ag-engineer)'],
  tester: [FlaskConical, 'var(--ag-tester)'],
  reviewer: [ScanEye, 'var(--ag-reviewer)'],
  'devops-engineer': [Container, 'var(--ag-f6)'],
  'ux-writer': [PenLine, 'var(--ag-f2)'],
  'security-reviewer': [ShieldCheck, 'var(--ag-f7)'],
  'tech-lead': [Compass, 'var(--ag-f1)'],
  'engineering-manager': [CalendarCheck, 'var(--ag-f3)'],
  ceo: [Building2, 'var(--ag-f4)'],
  cto: [Cpu, 'var(--ag-f1)'],
  cfo: [Landmark, 'var(--ag-f3)'],
  cmo: [Megaphone, 'var(--ag-f2)'],
  copywriter: [PenTool, 'var(--ag-f5)'],
  'seo-specialist': [SearchCheck, 'var(--ag-f6)'],
  'growth-marketer': [TrendingUp, 'var(--ag-f7)'],
};
const FALLBACK = ['var(--ag-f1)', 'var(--ag-f2)', 'var(--ag-f3)', 'var(--ag-f4)', 'var(--ag-f5)', 'var(--ag-f6)', 'var(--ag-f7)'];

export function agentStyle(name?: string): [LucideIcon, string] {
  if (name && AGENTS[name]) return AGENTS[name];
  let h = 0;
  for (const c of name ?? '') h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return [Bot, FALLBACK[h % FALLBACK.length]];
}

export const agentLabel = (agent: string) => (agent === 'orchestrator' ? 'Orchestrator' : agent);

export function AgentIcon({ name, size = 'md' }: { name?: string; size?: 'md' | 'lg' }) {
  const [Icon, color] = agentStyle(name);
  return (
    <span className={`agent-ico ${size === 'lg' ? 'lg' : ''}`} style={{ background: `color-mix(in srgb, ${color} 13%, transparent)`, color }} title={name}>
      <Icon size={size === 'lg' ? 16 : 13} strokeWidth={2.2} />
    </span>
  );
}

export type Tone = 'blue' | 'red' | 'amber' | 'green' | 'violet' | 'muted';

/** Board column + colour + short label for a run. */
export function runState(run: Run): { column: 'working' | 'needs' | 'ready' | 'done'; tone: Tone; label: string } {
  switch (run.status) {
    case 'queued':
    case 'running':
      return { column: 'working', tone: 'blue', label: 'Working' };
    case 'awaiting_approval':
      return { column: 'needs', tone: 'amber', label: 'Has a question' };
    case 'failed':
      return { column: 'needs', tone: 'red', label: 'Failed' };
    case 'interrupted':
      return { column: 'needs', tone: 'amber', label: 'Interrupted' };
    case 'completed':
      return run.merged
        ? { column: 'done', tone: 'violet', label: 'Merged' }
        : { column: 'ready', tone: 'green', label: 'Ready to merge' };
    case 'cancelled':
      return { column: 'done', tone: 'muted', label: 'Cancelled' };
  }
}

const STATUS_ICON: Record<string, [LucideIcon, Tone, boolean?]> = {
  running: [LoaderCircle, 'blue', true],
  queued: [LoaderCircle, 'blue', true],
  awaiting_approval: [PauseCircle, 'amber'],
  interrupted: [PauseCircle, 'amber'],
  done: [CircleCheck, 'green'],
  completed: [CircleCheck, 'green'],
  failed: [CircleX, 'red'],
  cancelled: [CircleSlash, 'muted'],
  pending: [CircleDot, 'muted'],
};

export function StatusIcon({ status, size = 15 }: { status: string; size?: number }) {
  const [Icon, tone, spin] = STATUS_ICON[status] ?? [CircleDot, 'muted'];
  return <Icon size={size} className={`c-${tone} ${spin ? 'spin' : ''}`} strokeWidth={2.2} />;
}

/** The one status pill, used on the board, crew pages and the run header: colours come from the --st-* variables. */
export function StatusBadge({ run }: { run: Run }) {
  const s = runState(run);
  return <span className={`badge st st-${s.tone}`}>{s.label}</span>;
}

export const toneOf = (status: string): Tone => STATUS_ICON[status]?.[1] ?? 'muted';
