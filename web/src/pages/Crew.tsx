import { useEffect, useState } from 'react';
import { ArrowUpRight, Check, Minus, Orbit, X } from 'lucide-react';
import { navigate, usePath, type Run } from '../api.ts';
import { Link, duration } from '../components.tsx';
import { AgentIcon, StatusIcon, agentLabel, runState } from '../icons.tsx';
import { useUi } from '../ui.tsx';
import { Topbar } from '../App.tsx';
import { firstLine } from '../util.ts';

type Inv = Run['invocations'][number];
type State = 'working' | 'done' | 'failed' | 'stopped';
interface Node { name: string; state: State; calls: number; label?: string; activity?: string }

const BADGE = { blue: 'run', red: 'bad', amber: 'warn', green: 'ok', violet: 'accent', muted: 'muted' } as const;
const shorten = (s: string) => s.replace(/(?:\/[^\s/]+)+\/([^\s/]+)/g, '$1');
const isLive = (r: Run) => r.status === 'running' || r.status === 'queued';

/** Each agent this run has called, in order of first call, with what it is doing now or last did. */
export function crewNodes(run: Run): Node[] {
  const calls = run.invocations.filter((i) => i.agent && i.agent !== 'orchestrator');
  return [...new Set(calls.map((c) => c.agent))].map((name) => {
    const mine = calls.filter((c) => c.agent === name);
    const running = mine.find((c) => c.status === 'running');
    const last: Inv = running ?? mine[mine.length - 1];
    const state: State = running ? 'working' : last.status === 'failed' ? 'failed' : last.status === 'done' ? 'done' : 'stopped';
    return { name, state, calls: mine.length, label: last.label, activity: running?.activity };
  });
}

/** Runs the Crew page shows: the picked one, else every working run, else the most recent run. */
export function crewRuns(runs: Run[], picked?: string | null): Run[] {
  const sorted = [...runs].sort((a, b) => b.updatedAt.localeCompare(a.updatedAt));
  const chosen = picked && sorted.find((r) => r.id === picked);
  if (chosen) return [chosen];
  const live = sorted.filter(isLive).sort((a, b) => a.createdAt.localeCompare(b.createdAt));
  return live.length ? live : sorted.slice(0, 1);
}

/** Every working run's crew: the orchestrator in the middle, the agents it called around it. One box per run. */
export function CrewPage() {
  const ui = useUi();
  const path = usePath();
  const picked = new URLSearchParams(path.split('?')[1] ?? '').get('run');
  const shown = crewRuns(ui.runs, picked);
  const live = ui.runs.filter(isLive).length;
  const [, tick] = useState(0);

  useEffect(() => {
    if (!shown.some(isLive)) return;
    const t = setInterval(() => tick((x) => x + 1), 1000);
    return () => clearInterval(t);
  }, [shown.some(isLive)]);

  const recent = [...ui.runs].sort((a, b) => b.updatedAt.localeCompare(a.updatedAt)).slice(0, 30);
  const picker = recent.length > 0 && (
    <select aria-label="Show a run" value={picked && shown[0]?.id === picked ? picked : ''} onChange={(e) => navigate(e.target.value ? `/crew?run=${e.target.value}` : '/crew')} className="crew-pick">
      <option value="">{live ? `Working now (${live})` : 'Latest run'}</option>
      {recent.map((r) => <option key={r.id} value={r.id}>{isLive(r) ? '● ' : ''}{firstLine(r.prompt).slice(0, 60)}</option>)}
    </select>
  );
  const sub = picked && shown[0]?.id === picked ? undefined : live ? `${live} working` : 'nothing working';

  return (
    <>
      <Topbar icon={<Orbit size={17} className="muted" />} title="Crew" sub={sub} actions={picker} />
      <div className="scroll">
        <div className="page">
          {shown.length === 0 ? <p className="hint">No runs yet. Start one from a project's chat, and its crew shows up here.</p> : (
            <>
              {!live && !picked && <p className="hint">Nothing is working right now. This is the latest run.</p>}
              <div className={`crew-grid ${shown.length > 1 ? 'many' : ''}`}>
                {shown.map((r) => <CrewBox key={r.id} run={r} compact={shown.length > 1} />)}
              </div>
            </>
          )}
        </div>
      </div>
    </>
  );
}

/** One run: what it is, where, how long and how busy on the outside; its crew as a star inside. */
function CrewBox({ run, compact }: { run: Run; compact: boolean }) {
  const ui = useUi();
  const project = ui.projects.find((p) => p.id === run.projectId);
  const nodes = crewNodes(run);
  const working = nodes.filter((n) => n.state === 'working').length;
  const state = runState(run);
  const live = isLive(run);
  const calls = run.invocations.filter((i) => i.agent && i.agent !== 'orchestrator').length;
  const doing = live ? (working ? `${working} agent${working === 1 ? '' : 's'} working` : 'Orchestrator is planning') : undefined;

  return (
    <section className="block crew-box" aria-label={firstLine(run.prompt)}>
      <div className="block-head">
        <StatusIcon status={run.merged ? 'done' : run.status} size={15} />
        <span className="title crew-title">{firstLine(run.prompt)}</span>
        <span className="aside">
          <span className={`badge tone-${BADGE[state.tone]}`}>{state.label}</span>
          <Link to={`/runs/${run.id}`} className="btn small ghost">Open run <ArrowUpRight size={13} /></Link>
        </span>
      </div>
      <div className="meta-line crew-meta">
        {project && <b>{project.name}</b>}
        <span>{duration(run.createdAt, live ? undefined : run.updatedAt)}</span>
        <span>{calls} agent call{calls === 1 ? '' : 's'}</span>
        {doing && <span className="crew-doing">{doing}</span>}
      </div>
      <Star run={run} nodes={nodes} compact={compact} />
    </section>
  );
}

function Star({ run, nodes, compact }: { run: Run; nodes: Node[]; compact: boolean }) {
  const orch = [...run.invocations].reverse().find((i) => i.agent === 'orchestrator');
  const live = isLive(run);
  // Positions on an ellipse in percent of the stage, so the ring fills a wide stage; the first agent sits at the top.
  const at = (k: number) => {
    const a = (2 * Math.PI * k) / Math.max(nodes.length, 1) - Math.PI / 2;
    return { x: 50 + 40 * Math.cos(a), y: 50 + 44 * Math.sin(a) };
  };
  const center = live ? shorten(orch?.activity ?? 'Thinking…') : run.status === 'completed' ? 'Done' : run.status.replace('_', ' ');

  return (
    <div className={`crew-stage ${compact ? 'compact' : ''}`}>
      <svg className="crew-lines" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden>
        {nodes.map((n, k) => {
          const p = at(k);
          return <line key={n.name} x1="50" y1="50" x2={p.x} y2={p.y} className={`crew-line ${n.state}`} vectorEffect="non-scaling-stroke" />;
        })}
      </svg>
      <div className={`crew-node center ${live ? 'working' : ''}`} style={{ left: '50%', top: '50%' }}>
        <span className="crew-avatar"><AgentIcon name="orchestrator" size="lg" /></span>
        <span className="crew-text">
          <b>Orchestrator</b>
          <span className="crew-act">{center}</span>
        </span>
      </div>
      {nodes.length === 0 && <p className="crew-empty hint">No agents called yet</p>}
      {nodes.map((n, k) => {
        const p = at(k);
        return (
          // Labels sit on the far side of the avatar from the centre, so the line never crosses them.
          <div key={n.name} className={`crew-node ${n.state} ${p.y < 50 ? 'above' : ''}`} style={{ left: `${p.x}%`, top: `${p.y}%` }} title={n.label}>
            <span className="crew-avatar">
              <AgentIcon name={n.name} size="lg" />
              {n.state !== 'working' && <span className="crew-mark">{{ done: <Check size={9} strokeWidth={3} />, failed: <X size={9} strokeWidth={3} />, stopped: <Minus size={9} strokeWidth={3} /> }[n.state]}</span>}
            </span>
            <span className="crew-text">
              <b>{agentLabel(n.name)}{n.calls > 1 && <span className="crew-calls">×{n.calls}</span>}</b>
              <span className="crew-act">{n.state === 'working' ? shorten(n.activity ?? n.label ?? 'Working…') : n.label}</span>
            </span>
          </div>
        );
      })}
    </div>
  );
}
