import { useEffect, useState, type CSSProperties } from 'react';
import { LayoutGrid } from 'lucide-react';
import { navigate, type Run } from '../api.ts';
import { DryDock, ago } from '../components.tsx';
import { StatusIcon, runState } from '../icons.tsx';
import { useUi } from '../ui.tsx';
import { NewChatButton, Topbar } from '../App.tsx';
import { firstLine } from '../util.ts';

const COLUMNS = [
  { id: 'working', label: 'Working', color: 'var(--st-run)' },
  { id: 'needs', label: 'Needs you', color: 'var(--st-bad)' },
  { id: 'ready', label: 'Ready to merge', color: 'var(--st-ok)' },
  { id: 'done', label: 'Merged', color: 'var(--st-done)' },
] as const;

export function BoardPage() {
  const ui = useUi();
  return (
    <>
      <Topbar icon={<LayoutGrid size={17} className="muted" />} title="Board" />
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
      <span>No tasks yet.</span>
      <NewChatButton projectId={projectId} />
    </div>
  );
}

function Welcome() {
  const ui = useUi();
  return (
    <div className="empty">
      <DryDock />
      <h2>No projects yet</h2>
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
            {!grouped[c.id].length && <div className="col-empty">{c.id === 'needs' ? 'Nothing needs you.' : 'Empty'}</div>}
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
    return run.activity ? tidy(run.activity) : 'Starting…';
  }
  if (run.status === 'failed') return run.error ? tidy(run.error) : 'Failed';
  return s.label;
}

export function RunCard({ run, showProject }: { run: Run; showProject?: boolean }) {
  const ui = useUi();
  const s = runState(run);
  const project = ui.projects.find((p) => p.id === run.projectId);

  return (
    <article className="tcard" onClick={() => navigate(`/runs/${run.id}`)} tabIndex={0}
      onKeyDown={(e) => e.key === 'Enter' && navigate(`/runs/${run.id}`)}>
      <div className="tcard-meta">
        <span>{showProject && project?.name}</span>
        <time dateTime={run.updatedAt}>{ago(run.updatedAt)}</time>
      </div>
      <div className="tcard-title">{firstLine(run.prompt)}</div>
      <div className="tcard-status">
        <span className={`status c-${s.tone}`}>
          {s.column === 'working' && <StatusIcon status="running" size={12} />}
          <span>{footerText(run)}</span>
        </span>
      </div>
    </article>
  );
}
