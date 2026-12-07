import { resolved } from '../types.ts';
import { useEffect, useState, type KeyboardEvent, type MouseEvent } from 'react';
import { ChevronRight, LoaderCircle } from 'lucide-react';
import { api, navigate, useLastActions, type Run } from '../api.ts';
import { ApprovalControls, money } from '../components.tsx';
import { AgentIcon, StatusIcon, runState } from '../icons.tsx';
import { useUi } from '../ui.tsx';
import { firstLine } from '../util.ts';

const BADGE = { blue: 'run', red: 'bad', amber: 'warn', green: 'ok', violet: 'accent', muted: 'muted' } as const;
const shorten = (text: string) => text.replace(/(?:\/[^\s/]+)+\/([^\s/]+)/g, '$1');
const stageName = (id: string) => {
  const m = /^follow-up-(\d+)-(.+)$/.exec(id);
  const t = (s: string) => s.charAt(0).toUpperCase() + s.slice(1).replace(/-/g, ' ');
  return m ? `Follow-up ${m[1]} · ${t(m[2])}` : t(id);
};

/** Live card for a run, shown inside a chat. Clicking it opens the run page. */
export function RunCard({ runId }: { runId: string }) {
  const ui = useUi();
  const live = ui.runs.find((r) => r.id === runId);
  const [fetched, setFetched] = useState<Run>();
  const [missing, setMissing] = useState(false);
  const last = useLastActions();
  const run = live ?? fetched;

  useEffect(() => {
    if (live) return;
    let on = true;
    api<Run>('GET', `/runs/${runId}`).then((r) => on && setFetched(r)).catch(() => on && setMissing(true));
    return () => { on = false; };
  }, [runId, live]);

  if (!run) {
    return missing
      ? <div className="note warn">This run was deleted</div>
      : <div className="block"><div className="block-head"><LoaderCircle size={15} className="spin c-blue" /><span className="title">Starting…</span></div></div>;
  }

  const state = runState(run);
  const stage = run.stages.find((s) => s.status === 'running' || s.status === 'awaiting_approval')
    ?? [...run.stages].reverse().find((s) => s.status === 'done');
  const passed = run.criteria.filter(resolved).length;
  const running = run.invocations.filter((i) => i.status === 'running');
  const open = () => navigate(`/runs/${run.id}`);
  const stop = (e: MouseEvent | KeyboardEvent) => e.stopPropagation();

  return (
    <div
      className={`block run-card ${run.status === 'awaiting_approval' ? 'needs' : ''} ${run.status === 'failed' ? 'bad' : ''}`}
      role="link"
      tabIndex={0}
      aria-label={`Open run: ${firstLine(run.prompt)}`}
      onClick={open}
      onKeyDown={(e) => { if (e.key === 'Enter' && e.target === e.currentTarget) open(); }}
    >
      <div className="block-head">
        <StatusIcon status={run.merged ? 'done' : run.status} size={16} />
        <span className="title run-card-title">{firstLine(run.prompt)}</span>
        <span className="aside">
          <span className={`badge tone-${BADGE[state.tone]}`}>{state.label}</span>
          {run.costUsd > 0 && <span>{money(run.costUsd)}</span>}
        </span>
      </div>
      <div className="block-body stack">
        <div className="meta-line">
          <span>Workflow <b>{run.workflow || `${run.requestedWorkflow}…`}</b></span>
          {stage && <span>Stage <b>{stageName(stage.id)}</b></span>}
          {run.criteria.length > 0 && <span>Criteria <b>{passed}/{run.criteria.length}</b></span>}
          {run.branch && <span className="mono">{run.branch}</span>}
        </div>
        {running.length > 0 && (
          <div className="stack" style={{ gap: 6 }}>
            {running.map((inv) => (
              <div key={inv.id} className="run-card-agent">
                <AgentIcon name={inv.agent} />
                <span className="run-card-role">{inv.agent}</span>
                <span className="run-card-act mono">
                  {shorten(last[inv.id] ?? (running.length === 1 ? run.activity : undefined) ?? inv.label ?? 'Working…')}
                </span>
                <StatusIcon status="running" size={13} />
              </div>
            ))}
          </div>
        )}
        {run.status === 'awaiting_approval' && stage?.type === 'verify' && (
          <div className="say">
            Verification needs your decision on <b>{run.criteria.filter((c) => !resolved(c)).length}</b> criteria. Open the run to confirm or waive them.
          </div>
        )}
        {run.status === 'awaiting_approval' && stage?.type !== 'verify' && (
          <div className="stack" onClick={stop} onKeyDown={stop}>
            <div className="say">Paused for your review of <b>{stage ? stageName(stage.id) : 'the stage'}</b>. Open the run to read the document.</div>
            <ApprovalControls run={run} />
          </div>
        )}
        {run.status === 'completed' && (
          <div className="say">
            {run.merged ? `Merged into ${run.baseBranch}.` : `All ${run.criteria.length} criteria verified. Ready to merge.`}
          </div>
        )}
        {['failed', 'cancelled', 'interrupted'].includes(run.status) && (
          <>
            {run.error && <div className="note bad clamp-2">{run.error}</div>}
            <div className="hint">Open the run to resume, or ask the assistant for a follow-up.</div>
          </>
        )}
        <div className="hint run-card-foot">Open run <ChevronRight size={13} /></div>
      </div>
    </div>
  );
}
