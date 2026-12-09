import { Orbit } from 'lucide-react';
import { navigate, useFetch, usePath, type Library, type Run } from '../api.ts';
import { AgentIcon, StatusIcon, agentLabel } from '../icons.tsx';
import { useUi } from '../ui.tsx';
import { Topbar } from '../App.tsx';
import { firstLine } from '../util.ts';

type Inv = Run['invocations'][number];
type State = 'working' | 'done' | 'failed' | 'idle';
interface Node { name: string; state: State; label?: string; activity?: string }

const shorten = (s: string) => s.replace(/(?:\/[^\s/]+)+\/([^\s/]+)/g, '$1');

/** Each agent of the run's team, with what it is doing now or last did in this run. Agents the orchestrator
 *  called that aren't in the team (e.g. general-purpose) are included. */
export function crewNodes(run: Run, team: string[]): Node[] {
  const calls = run.invocations.filter((i) => i.agent !== 'orchestrator');
  const names = [...team, ...calls.map((c) => c.agent).filter((a) => !team.includes(a))];
  return [...new Set(names)].map((name) => {
    const mine = calls.filter((c) => c.agent === name);
    const running = mine.find((c) => c.status === 'running');
    const last: Inv | undefined = running ?? mine[mine.length - 1];
    const state: State = running ? 'working' : !last ? 'idle' : last.status === 'failed' ? 'failed' : 'done';
    return { name, state, label: last?.label, activity: running?.activity };
  });
}

/** The run's crew as a star: the orchestrator in the middle, its agents around it, the working ones lit. */
export function CrewPage() {
  const ui = useUi();
  const path = usePath();
  const picked = new URLSearchParams(path.split('?')[1] ?? '').get('run');
  // The chosen run, else the most recent working one, else the most recent run.
  const runs = [...ui.runs].sort((a, b) => b.updatedAt.localeCompare(a.updatedAt));
  const run = runs.find((r) => r.id === picked) ?? runs.find((r) => r.status === 'running' || r.status === 'queued') ?? runs[0];
  const lib = useFetch<Library>(run ? `/library?project=${run.projectId}` : null, [run?.projectId]);
  const project = ui.projects.find((p) => p.id === run?.projectId);

  const picker = runs.length > 0 && (
    <select aria-label="Run" value={run?.id} onChange={(e) => navigate(`/crew?run=${e.target.value}`)} className="crew-pick">
      {runs.slice(0, 30).map((r) => (
        <option key={r.id} value={r.id}>{r.status === 'running' ? '● ' : ''}{firstLine(r.prompt).slice(0, 60)}</option>
      ))}
    </select>
  );

  return (
    <>
      <Topbar icon={<Orbit size={17} className="muted" />} title="Crew" sub={project?.name} actions={picker} />
      <div className="scroll">
        <div className="page">
          {!run ? <p className="hint">No runs yet. Start one from a project's chat, and its crew shows up here.</p>
            : <Star run={run} team={lib.data?.agents.map((a) => a.name) ?? []} />}
        </div>
      </div>
    </>
  );
}

function Star({ run, team }: { run: Run; team: string[] }) {
  const nodes = crewNodes(run, team);
  const orch = [...run.invocations].reverse().find((i) => i.agent === 'orchestrator');
  const live = run.status === 'running' || run.status === 'queued';
  const working = nodes.filter((n) => n.state === 'working').length;
  // Positions on a circle, in percent of the square stage; the first agent sits at the top.
  const at = (k: number) => {
    const a = (2 * Math.PI * k) / Math.max(nodes.length, 1) - Math.PI / 2;
    return { x: 50 + 38 * Math.cos(a), y: 50 + 38 * Math.sin(a) };
  };

  // Each card gets at most its share of the ring's circumference, so a big team doesn't overlap.
  const slot = `${(2 * Math.PI * 38) / Math.max(nodes.length, 1)}%`;
  return (
    <div className="crew" style={{ '--slot': slot } as React.CSSProperties}>
      <p className="crew-status">
        <StatusIcon status={run.merged ? 'done' : run.status} size={14} />
        <span>{live ? (working ? `${working} agent${working === 1 ? '' : 's'} working` : 'Orchestrator is planning') : firstLine(run.prompt)}</span>
        <button className="btn small ghost" onClick={() => navigate(`/runs/${run.id}`)}>Open run</button>
      </p>
      <div className="crew-stage">
        <svg className="crew-lines" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden>
          {nodes.map((n, k) => {
            const p = at(k);
            return <line key={n.name} x1="50" y1="50" x2={p.x} y2={p.y} className={`crew-line ${n.state}`} vectorEffect="non-scaling-stroke" />;
          })}
        </svg>
        <div className={`crew-node center ${live ? 'working' : ''}`} style={{ left: '50%', top: '50%', '--slot': '100%' } as React.CSSProperties}>
          <AgentIcon name="orchestrator" size="lg" />
          <b>Orchestrator</b>
          <span className="crew-act">{live ? shorten(orch?.activity ?? 'Thinking…') : run.status === 'completed' ? 'Done' : run.status.replace('_', ' ')}</span>
        </div>
        {nodes.map((n, k) => {
          const p = at(k);
          return (
            <div key={n.name} className={`crew-node ${n.state}`} style={{ left: `${p.x}%`, top: `${p.y}%` }} title={n.label}>
              <AgentIcon name={n.name} size="lg" />
              <b>{agentLabel(n.name)}</b>
              <span className="crew-act">
                {n.state === 'working' ? shorten(n.activity ?? n.label ?? 'Working…') : n.state === 'idle' ? 'Not called' : n.label}
              </span>
            </div>
          );
        })}
      </div>
    </div>
  );
}
