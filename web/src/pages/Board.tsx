import { resolved } from '../types.ts';
import { useEffect, useState, type CSSProperties } from 'react';
import { LayoutGrid } from 'lucide-react';
import { navigate, type Run } from '../api.ts';
import { DryDock, ago } from '../components.tsx';
import { StatusIcon, runState } from '../icons.tsx';
import { useUi } from '../ui.tsx';
import { NewChatButton, Topbar } from '../App.tsx';
import { firstLine } from '../util.ts';

const COLUMNS = [
  { id: 'working', label: 'On the slipway', color: 'var(--run)' },
  { id: 'needs', label: 'Awaiting inspection', color: 'var(--red)' },
  { id: 'ready', label: 'Ready to launch', color: 'var(--green)' },
  { id: 'done', label: 'Launched', color: 'var(--violet)' },
] as const;

export function BoardPage() {
  const ui = useUi();
  return (
    <>
      <Topbar icon={<LayoutGrid size={17} className="muted" />} title="Board" sub="all projects" />
      <div className="scroll">
        {ui.projects.length ? <>
            {!ui.runs.length && <DockBanner />}
            <Kanban runs={ui.runs} showProject />
          </> : <Welcome />}
      </div>
    </>
  );
}

export function DockBanner({ projectId }: { projectId?: string }) {
  return (
    <div className="dock-banner">
      <DryDock size="sm" />
      <span>Nothing on the slipway yet.</span>
      <NewChatButton projectId={projectId} />
    </div>
  );
}

function Welcome() {
  const ui = useUi();
  return (
    <div className="empty">
      <DryDock />
      <h2>The dry dock is empty</h2>
      <p className="muted">Add a project folder to lay your first keel.</p>
      <button className="btn light" onClick={ui.addProject}>Add project</button>
      <p className="hint">or run <code>shipyard init</code> inside the folder</p>
    </div>
  );
}

export function Kanban({ runs, showProject }: { runs: Run[]; showProject?: boolean }) {
  // Tick so relative times and live durations stay fresh.
  const [, tick] = useState(0);
  useEffect(() => {
    const t = setInterval(() => tick((x) => x + 1), 15000);
    return () => clearInterval(t);
  }, []);
  const grouped = Object.fromEntries(COLUMNS.map((c) => [c.id, runs.filter((r) => runState(r).column === c.id)]));

  return (
    <div className="board">
      {COLUMNS.map((c) => (
        <section key={c.id} className="board-col">
          <div className="col-head" style={{ '--col': c.color } as CSSProperties}>
            <span>{c.label}</span>
            <span className="count">{grouped[c.id].length}</span>
          </div>
          <div className="col-body">
            {grouped[c.id].map((r) => <RunCard key={r.id} run={r} showProject={showProject} />)}
            {!grouped[c.id].length && <div className="col-empty">{c.id === 'needs' ? 'No inspections pending.' : 'Empty'}</div>}
          </div>
        </section>
      ))}
    </div>
  );
}

/** Shorten absolute paths in activity text to file names. */
const tidy = (s: string) => s.replace(/(?:\/[^\s/]+)+\/([^\s/]+)/g, '$1');

function footerText(run: Run): string {
  const s = runState(run);
  if (s.column === 'working') {
    if (run.activity) return tidy(run.activity);
    const st = run.stages.find((x) => x.status === 'running');
    return st ? `${st.id}${st.agent ? ` · ${st.agent}` : ''}` : run.stages.length ? 'Starting…' : 'Assistant is triaging';
  }
  if (run.status === 'failed') return run.error ? tidy(run.error) : 'Failed';
  if (s.column === 'ready' && run.criteria.length) return `${run.criteria.filter(resolved).length}/${run.criteria.length} criteria verified`;
  return s.label;
}

/** One bar per pipeline stage, in order: the run's progress at a glance. */
function StageStrip({ run }: { run: Run }) {
  if (!run.stages.length) return null;
  return (
    <div className="tcard-strip" aria-hidden>
      {run.stages.map((st) => (
        <span key={st.id} className={`seg ${st.status}`} title={`${st.id}: ${st.status.replace('_', ' ')}`} />
      ))}
    </div>
  );
}

export function RunCard({ run, showProject }: { run: Run; showProject?: boolean }) {
  const ui = useUi();
  const s = runState(run);
  const project = ui.projects.find((p) => p.id === run.projectId);
  const workflow = run.workflow || run.requestedWorkflow;
  const verified = run.criteria.filter(resolved).length;

  return (
    <article className="tcard" onClick={() => navigate(`/runs/${run.id}`)} tabIndex={0}
      onKeyDown={(e) => e.key === 'Enter' && navigate(`/runs/${run.id}`)}>
      <div className="tcard-meta">
        <span>{[showProject && project?.name, workflow].filter(Boolean).join(' · ')}</span>
        <time dateTime={run.updatedAt}>{ago(run.updatedAt)}</time>
      </div>
      <div className="tcard-title">{firstLine(run.prompt)}</div>
      <StageStrip run={run} />
      <div className="tcard-status">
        <span className={`status c-${s.tone}`}>
          {s.column === 'working' && <StatusIcon status="running" size={12} />}
          <span>{footerText(run)}</span>
        </span>
        {run.criteria.length > 0 && s.column !== 'ready' && <span className="tcard-crit mono">{verified}/{run.criteria.length}</span>}
      </div>
    </article>
  );
}
