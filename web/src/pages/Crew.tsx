import { useEffect, useState } from 'react';
import { ArrowLeft, ArrowUpRight, Orbit } from 'lucide-react';
import { navigate, useFetch, usePath, type LatestRun, type Run } from '../api.ts';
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

/** Runs the list shows: every working run (oldest first), else the most recent run. */
export function crewRuns(runs: Run[]): Run[] {
  const sorted = [...runs].sort((a, b) => b.updatedAt.localeCompare(a.updatedAt));
  const live = sorted.filter(isLive).sort((a, b) => a.createdAt.localeCompare(b.createdAt));
  return live.length ? live : sorted.slice(0, 1);
}

/** The short "what is happening now" line of a run. */
export function crewDoing(run: Run): string | undefined {
  if (!isLive(run)) return undefined;
  const working = crewNodes(run).filter((n) => n.state === 'working').length;
  return working ? `${working} agent${working === 1 ? '' : 's'} working` : run.status === 'queued' ? 'Waiting to start' : 'Orchestrator is planning';
}

/** Working runs as compact cards; a card opens that run's crew (?run=<id>). */
export function CrewPage() {
  const ui = useUi();
  const path = usePath();
  const picked = new URLSearchParams(path.split('?')[1] ?? '').get('run');
  const detail = picked ? ui.runs.find((r) => r.id === picked) : undefined;
  const shown = crewRuns(ui.runs);
  const live = ui.runs.filter(isLive).length;
  const [, tick] = useState(0);
  const ticking = detail ? isLive(detail) : shown.some(isLive);

  useEffect(() => {
    if (!ticking) return;
    const t = setInterval(() => tick((x) => x + 1), 1000);
    return () => clearInterval(t);
  }, [ticking]);

  if (detail) {
    return (
      <>
        <Topbar icon={<Orbit size={17} className="muted" />} title="Crew" />
        <div className="scroll"><div className="page"><CrewDetail run={detail} /></div></div>
      </>
    );
  }

  return (
    <>
      <Topbar icon={<Orbit size={17} className="muted" />} title="Crew" sub={live ? `${live} working` : 'nothing working'} />
      <div className="scroll">
        <div className="page">
          {picked && <p className="hint">That run no longer exists.</p>}
          {shown.length === 0 ? <p className="hint">No runs yet. Start one from a project's chat, and its crew shows up here.</p> : (
            <>
              {!live && <p className="hint">Nothing is working right now. This is the latest run.</p>}
              <div className="crew-list">
                {shown.map((r) => <CrewCard key={r.id} run={r} />)}
              </div>
            </>
          )}
          <LatestRuns key={ui.runs.map((r) => r.id + r.status).join()} />
        </div>
      </div>
    </>
  );
}

/** The newest runs of every project, newest first; a row opens the run. */
export function LatestRuns({ limit = 10 }: { limit?: number }) {
  const { data, error } = useFetch<LatestRun[]>(`/runs/latest?limit=${limit}`);
  return (
    <section className="def-group crew-latest" aria-label="Latest runs">
      <h2 className="def-group-title">Latest runs {data && <span className="def-group-count">{data.length}</span>}</h2>
      {error ? <p className="note bad">{error}</p>
        : !data ? <p className="hint">Loading…</p>
        : data.length === 0 ? <p className="hint">No runs in any project yet.</p>
        : (
          <div className="crew-list">
            {data.map((r) => {
              const state = runState(r);
              const open = () => navigate(`/runs/${r.id}`);
              return (
                <div key={r.id} className="block run-card" role="link" tabIndex={0} aria-label={`Open run: ${r.title}`}
                  onClick={open} onKeyDown={(e) => { if (e.key === 'Enter' && e.target === e.currentTarget) open(); }}>
                  <div className="block-head">
                    <StatusIcon status={r.merged ? 'done' : r.status} size={16} />
                    <span className="title run-card-title">{r.title}</span>
                    <span className="aside"><span className={`badge tone-${BADGE[state.tone]}`}>{state.label}</span></span>
                  </div>
                  <div className="block-body"><div className="meta-line"><b>{r.projectName}</b><span>{new Date(r.createdAt).toLocaleString()}</span></div></div>
                </div>
              );
            })}
          </div>
        )}
    </section>
  );
}

function useMeta(run: Run) {
  const ui = useUi();
  const project = ui.projects.find((p) => p.id === run.projectId);
  const live = isLive(run);
  const calls = run.invocations.filter((i) => i.agent && i.agent !== 'orchestrator').length;
  return { project, live, calls, state: runState(run), doing: crewDoing(run) };
}

function Meta({ run }: { run: Run }) {
  const { project, live, calls, doing } = useMeta(run);
  return (
    <div className="meta-line">
      {project && <b>{project.name}</b>}
      <span>{duration(run.createdAt, live ? undefined : run.updatedAt)}</span>
      <span>{calls} agent call{calls === 1 ? '' : 's'}</span>
      {doing && <span className="crew-doing">{doing}</span>}
    </div>
  );
}

/** Metadata only: title, project, status, time, calls, what is happening now. */
function CrewCard({ run }: { run: Run }) {
  const { state } = useMeta(run);
  const open = () => navigate(`/crew?run=${run.id}`);
  return (
    <div
      className="block run-card"
      role="link"
      tabIndex={0}
      aria-label={`Show crew: ${firstLine(run.prompt)}`}
      onClick={open}
      onKeyDown={(e) => { if (e.key === 'Enter' && e.target === e.currentTarget) open(); }}
    >
      <div className="block-head">
        <StatusIcon status={run.merged ? 'done' : run.status} size={16} />
        <span className="title run-card-title">{firstLine(run.prompt)}</span>
        <span className="aside"><span className={`badge tone-${BADGE[state.tone]}`}>{state.label}</span></span>
      </div>
      <div className="block-body"><Meta run={run} /></div>
    </div>
  );
}

/** One run's full schema: the orchestrator in the middle, the agents it called around it. */
function CrewDetail({ run }: { run: Run }) {
  const { state } = useMeta(run);
  const nodes = crewNodes(run);
  return (
    <section className="crew-detail" aria-label={firstLine(run.prompt)}>
      <Link to="/crew" className="btn small ghost crew-back"><ArrowLeft size={13} /> All crews</Link>
      <div className="crew-detail-head">
        <StatusIcon status={run.merged ? 'done' : run.status} size={16} />
        <h2 className="crew-title">{firstLine(run.prompt)}</h2>
        <span className={`badge tone-${BADGE[state.tone]}`}>{state.label}</span>
        <Link to={`/runs/${run.id}`} className="btn small ghost">Open run <ArrowUpRight size={13} /></Link>
      </div>
      <Meta run={run} />
      <Star run={run} nodes={nodes} />
    </section>
  );
}

const NODE_STATUS: Record<State, string> = { working: 'running', done: 'done', failed: 'failed', stopped: 'cancelled' };

function Star({ run, nodes }: { run: Run; nodes: Node[] }) {
  const orch = [...run.invocations].reverse().find((i) => i.agent === 'orchestrator');
  const live = isLive(run);
  // Points on an ellipse in percent of the stage, so the ring fills a wide stage; the first agent sits at the top.
  const at = (k: number) => {
    const a = (2 * Math.PI * k) / Math.max(nodes.length, 1) - Math.PI / 2;
    return { x: 50 + 38 * Math.cos(a), y: 50 + 44 * Math.sin(a) };
  };
  const center = live ? shorten(orch?.activity ?? 'Thinking…') : run.status === 'completed' ? 'Done' : run.status.replace('_', ' ');

  return (
    <div className="crew-stage">
      <svg className="crew-lines" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden>
        {nodes.map((n, k) => {
          const p = at(k);
          return <line key={n.name} x1="50" y1="50" x2={p.x} y2={p.y} className={`crew-line ${n.state}`} vectorEffect="non-scaling-stroke" />;
        })}
      </svg>
      <div className={`crew-node center ${live ? 'working' : ''}`} style={{ left: '50%', top: '50%' }}>
        <AgentIcon name="orchestrator" size="lg" />
        <span className="crew-text">
          <b>Orchestrator</b>
          <span className="crew-act">{center}</span>
        </span>
        <StatusIcon status={run.merged ? 'done' : run.status} size={14} />
      </div>
      {nodes.length === 0 && <p className="crew-empty hint">No agents called yet</p>}
      {nodes.map((n, k) => {
        const p = at(k);
        return (
          <div key={n.name} className={`crew-node ${n.state}`} style={{ left: `${p.x}%`, top: `${p.y}%` }} title={n.label}>
            <AgentIcon name={n.name} size="lg" />
            <span className="crew-text">
              <b>{agentLabel(n.name)}{n.calls > 1 && <span className="crew-calls">×{n.calls}</span>}</b>
              <span className="crew-act">{n.state === 'working' ? shorten(n.activity ?? n.label ?? 'Working…') : n.label}</span>
            </span>
            <StatusIcon status={NODE_STATUS[n.state]} size={14} />
          </div>
        );
      })}
    </div>
  );
}
