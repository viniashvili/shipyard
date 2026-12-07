import { resolved } from '../types.ts';
import { useEffect, useState } from 'react';
import { Folder, GitBranch, LayoutGrid, Users } from 'lucide-react';
import { navigate, type Run } from '../api.ts';
import { DryDock, ago } from '../components.tsx';
import { AgentIcon, StatusIcon, runState } from '../icons.tsx';
import { useUi } from '../ui.tsx';
import { NewTaskButton, Topbar } from '../App.tsx';
import { firstLine, shortId } from '../util.ts';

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
      <Topbar icon={<LayoutGrid size={17} className="muted" />} title="Board" sub="all projects" actions={<NewTaskButton />} />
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
      <NewTaskButton projectId={projectId} />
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
          <div className="col-head" style={{ color: c.color }}>
            <span className="sq" style={{ background: c.color }} />
            {c.label}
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
    return st ? `${st.id}${st.agent ? ` · ${st.agent}` : ''}` : run.stages.length ? 'Starting…' : 'Lead is triaging';
  }
  if (run.status === 'failed') return run.error ? tidy(run.error) : 'Failed';
  if (s.column === 'ready' && run.criteria.length) return `${run.criteria.filter(resolved).length}/${run.criteria.length} criteria verified`;
  return s.label;
}

export function RunCard({ run, showProject }: { run: Run; showProject?: boolean }) {
  const ui = useUi();
  const s = runState(run);
  const project = ui.projects.find((p) => p.id === run.projectId);
  const current = run.stages.find((x) => x.status === 'running' || x.status === 'awaiting_approval');
  const done = run.tasks.filter((t) => t.status === 'done').length;

  return (
    <article className={`tcard ${s.column === 'needs' ? 'needs' : ''}`} onClick={() => navigate(`/runs/${run.id}`)} tabIndex={0}
      onKeyDown={(e) => e.key === 'Enter' && navigate(`/runs/${run.id}`)}>
      <div className="tcard-body">
        <span className="tcard-id mono">{shortId(run.id)}</span>
        {current?.agent ? <AgentIcon name={current.agent} /> : <span className="agent-ico" style={{ background: 'rgba(255,255,255,.06)' }}><StatusIcon status={run.merged ? 'done' : run.status} size={13} /></span>}
        <div className="tcard-title">{firstLine(run.prompt)}</div>
        {showProject && project && (
          <div className="tcard-line"><Folder size={13} /><span>{project.name} · {run.workflow || run.requestedWorkflow}</span></div>
        )}
        <div className="tcard-line"><GitBranch size={13} /><span className="mono">{run.branch.replace(/\/main$/, '')}</span></div>
        {run.tasks.length > 0 && (
          <div className="tcard-line"><Users size={13} /><span>{done}/{run.tasks.length} workers merged</span></div>
        )}
      </div>
      <div className="tcard-foot">
        <span className={`status c-${s.tone}`}>
          {s.column === 'working' && <StatusIcon status="running" size={13} />}
          <span>{footerText(run)}</span>
        </span>
        <time dateTime={run.updatedAt}>{ago(run.updatedAt)}</time>
      </div>
    </article>
  );
}
