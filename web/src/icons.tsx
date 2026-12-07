import {
  Bot, CircleCheck, CircleDashed, CircleDot, CircleX, ClipboardList, Crown, FlaskConical, GitMerge, LoaderCircle,
  Monitor, Network, Palette, PauseCircle, ScanEye, Server, Wrench, CircleSlash, Eye, type LucideIcon,
} from 'lucide-react';
import type { Run } from './api.ts';

const AGENTS: Record<string, [LucideIcon, string]> = {
  lead: [Crown, '#f5b740'],
  'product-manager': [ClipboardList, '#f472b6'],
  designer: [Palette, '#c084fc'],
  architect: [Network, '#5ea3ff'],
  'backend-engineer': [Server, '#ff8a5c'],
  'frontend-engineer': [Monitor, '#38d1c6'],
  engineer: [Wrench, '#a3e635'],
  integrator: [GitMerge, '#a78bfa'],
  tester: [FlaskConical, '#45d27c'],
  reviewer: [ScanEye, '#fbbf24'],
};
const FALLBACK = ['#5ea3ff', '#f472b6', '#45d27c', '#f5b740', '#a78bfa', '#38d1c6', '#ff8a5c'];

export function agentStyle(name?: string): [LucideIcon, string] {
  if (name && AGENTS[name]) return AGENTS[name];
  let h = 0;
  for (const c of name ?? '') h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return [Bot, FALLBACK[h % FALLBACK.length]];
}

export function AgentIcon({ name, size = 'md' }: { name?: string; size?: 'md' | 'lg' }) {
  const [Icon, color] = agentStyle(name);
  return (
    <span className={`agent-ico ${size === 'lg' ? 'lg' : ''}`} style={{ background: `${color}22`, color }} title={name}>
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
    case 'awaiting_approval': {
      const st = run.stages.find((s) => s.status === 'awaiting_approval');
      if (st?.type === 'verify') return { column: 'needs', tone: 'amber', label: 'Review results' };
      return { column: 'needs', tone: 'amber', label: `Approve ${st?.id ?? 'stage'}` };
    }
    case 'failed':
      return { column: 'needs', tone: 'red', label: 'Failed' };
    case 'interrupted':
      return { column: 'needs', tone: 'amber', label: 'Interrupted' };
    case 'completed':
      return run.merged
        ? { column: 'done', tone: 'violet', label: 'Launched' }
        : { column: 'ready', tone: 'green', label: 'Ready to launch' };
    case 'cancelled':
      return { column: 'done', tone: 'muted', label: 'Cancelled' };
  }
}

const STATUS_ICON: Record<string, [LucideIcon, Tone, boolean?]> = {
  running: [LoaderCircle, 'blue', true],
  queued: [LoaderCircle, 'blue', true],
  merging: [LoaderCircle, 'violet', true],
  awaiting_approval: [PauseCircle, 'amber'],
  interrupted: [PauseCircle, 'amber'],
  done: [CircleCheck, 'green'],
  completed: [CircleCheck, 'green'],
  pass: [CircleCheck, 'green'],
  failed: [CircleX, 'red'],
  fail: [CircleX, 'red'],
  cancelled: [CircleSlash, 'muted'],
  blocked: [CircleSlash, 'amber'],
  skipped: [CircleDashed, 'muted'],
  needs_review: [Eye, 'amber'],
  waived: [CircleSlash, 'muted'],
  pending: [CircleDot, 'muted'],
};

export function StatusIcon({ status, size = 15 }: { status: string; size?: number }) {
  const [Icon, tone, spin] = STATUS_ICON[status] ?? [CircleDot, 'muted'];
  return <Icon size={size} className={`c-${tone} ${spin ? 'spin' : ''}`} strokeWidth={2.2} />;
}

export const toneOf = (status: string): Tone => STATUS_ICON[status]?.[1] ?? 'muted';
