import { useEffect, useRef, useState } from 'react';
import { Bot, ChevronDown, ChevronRight } from 'lucide-react';
import { api, useConnected, useLive, type LogEvent, type Run } from '../api.ts';
import { InvocationLog, Link, duration } from '../components.tsx';
import { AgentIcon } from '../icons.tsx';
import { useUi } from '../ui.tsx';
import { Topbar } from '../App.tsx';
import { firstLine } from '../util.ts';
import type { Invocation } from '../types.ts';

const stageName = (id: string) => {
  const m = /^follow-up-(\d+)-(.+)$/.exec(id);
  const t = (s: string) => s.charAt(0).toUpperCase() + s.slice(1).replace(/-/g, ' ');
  return m ? `Follow-up ${m[1]} · ${t(m[2])}` : t(id);
};
const shorten = (text: string) => text.replace(/(?:\/[^\s/]+)+\/([^\s/]+)/g, '$1');

interface Row { run: Run; inv: Invocation; project: string }

/** Running agent invocations across all runs, or just one project's. */
export function useRunningAgents(projectId?: string): Row[] {
  const ui = useUi();
  const rows: Row[] = [];
  for (const run of ui.runs) {
    if (projectId && run.projectId !== projectId) continue;
    const project = ui.projects.find((p) => p.id === run.projectId)?.name ?? run.projectId;
    for (const inv of run.invocations) if (inv.status === 'running') rows.push({ run, inv, project });
  }
  return rows.sort((a, b) => a.inv.startedAt.localeCompare(b.inv.startedAt));
}

export function AgentsPanel({ projectId }: { projectId?: string }) {
  const ui = useUi();
  const connected = useConnected();
  const rows = useRunningAgents(projectId);
  const [last, setLast] = useState<Record<string, string>>({});
  const [, tick] = useState(0);

  useLive((m) => {
    if (m.type === 'log' && m.event.kind === 'tool' && m.event.invocationId) {
      const id = m.event.invocationId;
      setLast((prev) => ({ ...prev, [id]: m.event.text }));
    }
  }, []);

  useEffect(() => {
    if (!rows.length) return;
    const t = setInterval(() => tick((x) => x + 1), 1000);
    return () => clearInterval(t);
  }, [rows.length > 0]);

  if (!ui.runs.length && !ui.projects.length) return <p className="hint">Loading…</p>;

  return (
    <div className="stack">
      {!connected && <div className="note warn">Live updates paused — reconnecting…</div>}
      {rows.length === 0 ? (
        <div className="empty">
          <Bot size={28} className="muted" />
          <h2>No agents working right now</h2>
          <p className="hint">Start a task or ask the lead in a project chat — agents show up here while they work.</p>
        </div>
      ) : (
        <div className="block" role="list">
          {rows.map((r) => {
            const same = r.run.invocations.filter((i) => i.status === 'running').length === 1;
            const action = last[r.inv.id] ?? (same ? r.run.activity : undefined) ?? 'Working…';
            return <AgentRow key={`${r.run.id}/${r.inv.id}`} row={r} action={shorten(action)} showProject={!projectId} />;
          })}
        </div>
      )}
    </div>
  );
}

function AgentRow({ row, action, showProject }: { row: Row; action: string; showProject: boolean }) {
  const { run, inv, project } = row;
  const [open, setOpen] = useState(false);
  const [events, setEvents] = useState<LogEvent[]>();
  const buffer = useRef<LogEvent[]>([]);
  const task = inv.taskId ? run.tasks.find((t) => t.id === inv.taskId) : undefined;
  const where = task ? `Task: ${task.title}` : `Stage: ${stageName(inv.stageId)}`;
  const elapsed = duration(inv.startedAt);

  useLive((m) => {
    if (!open || m.type !== 'log' || m.runId !== run.id) return;
    if (events) setEvents((prev) => [...(prev ?? []), m.event]);
    else buffer.current.push(m.event);
  }, [open, run.id, !!events]);

  useEffect(() => {
    if (!open || events) return;
    let live = true;
    api<LogEvent[]>('GET', `/runs/${run.id}/events`)
      .then((d) => live && setEvents([...d, ...buffer.current]))
      .catch(() => live && setEvents([...buffer.current]));
    return () => { live = false; };
  }, [open]);

  const toggle = () => setOpen((x) => !x);
  return (
    <div role="listitem" className="agent-item">
      <div
        className="agent-row"
        role="button"
        tabIndex={0}
        aria-expanded={open}
        aria-label={`${inv.agent}, ${action}, ${elapsed}`}
        onClick={toggle}
        onKeyDown={(e) => {
          if (e.target !== e.currentTarget) return;
          if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); toggle(); }
        }}
      >
        <AgentIcon name={inv.agent} size="lg" />
        <div className="agent-main">
          <div className="agent-name">{inv.agent} <span className="mono small muted">{inv.model}</span></div>
          <div className="sub agent-action">{action}</div>
          <div className="sub agent-where">{showProject && `${project} · `}{firstLine(run.prompt)} · {where}</div>
        </div>
        <div className="agent-run">
          <Link to={`/runs/${run.id}`} className="agent-run-link"><span onClick={(e) => e.stopPropagation()}>{showProject && <span className="muted">{project} · </span>}{firstLine(run.prompt)}</span></Link>
          <div className="sub">{where}</div>
        </div>
        <div className="agent-time" aria-hidden>
          <span>{elapsed}</span>
          {open ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
        </div>
      </div>
      {open && (
        <div className="agent-log" aria-live="off">
          {events ? <InvocationLog events={events} ids={[inv.id]} tall /> : <p className="hint">Loading…</p>}
          <div className="row" style={{ marginTop: 8 }}><Link to={`/runs/${run.id}`} className="c-blue small">Open run</Link></div>
        </div>
      )}
    </div>
  );
}

export function AgentsPage() {
  const rows = useRunningAgents();
  return (
    <>
      <Topbar icon={<Bot size={17} className="muted" />} title="Agents" sub={`${rows.length} working`} />
      <div className="scroll"><div className="page"><AgentsPanel /></div></div>
    </>
  );
}
