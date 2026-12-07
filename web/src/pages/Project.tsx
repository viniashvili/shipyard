import { useEffect, useState } from 'react';
import { FolderOpen } from 'lucide-react';
import { api, navigate, useFetch } from '../api.ts';
import { Action, ErrorNote, Tabs } from '../components.tsx';
import { useUi } from '../ui.tsx';
import { NewTaskButton, Topbar } from '../App.tsx';
import { DockBanner, Kanban } from './Board.tsx';
import { LibraryEditor } from './Library.tsx';

type Tab = 'board' | 'agents' | 'workflows' | 'settings';
const TABS: [Tab, string][] = [['board', 'Board'], ['agents', 'Agents'], ['workflows', 'Workflows'], ['settings', 'Settings']];

export function ProjectPage({ id, tab }: { id: string; tab?: string }) {
  const ui = useUi();
  const project = ui.projects.find((p) => p.id === id);
  const current = (TABS.some(([t]) => t === tab) ? tab : 'board') as Tab;

  if (!project) {
    return (
      <>
        <Topbar title="Project" />
        <div className="page">{ui.projects.length ? <ErrorNote error={`Unknown project ${id}`} /> : <p className="muted">Loading…</p>}</div>
      </>
    );
  }

  return (
    <>
      <Topbar
        icon={<FolderOpen size={17} className="muted" />}
        title={project.name}
        sub={<span className="mono">{project.path}</span>}
        actions={
          <>
            <Tabs<Tab> value={current} onChange={(t) => navigate(`/projects/${id}/${t === 'board' ? '' : t}`)} tabs={TABS} />
            <NewTaskButton projectId={id} />
          </>
        }
      />
      <div className="scroll">
        {!project.exists && <div className="page"><div className="note bad">This folder no longer exists: {project.path}</div></div>}
        {current === 'board' && (
          <>
            {!ui.runs.some((r) => r.projectId === id) && <DockBanner projectId={id} />}
            <Kanban runs={ui.runs.filter((r) => r.projectId === id)} />
          </>
        )}
        {current === 'agents' && <div className="page"><LibraryEditor kind="agents" projectId={id} /></div>}
        {current === 'workflows' && <div className="page"><LibraryEditor kind="workflows" projectId={id} /></div>}
        {current === 'settings' && <Settings projectId={id} name={project.name} path={project.path} />}
      </div>
    </>
  );
}

function Settings({ projectId, name, path }: { projectId: string; name: string; path: string }) {
  const ui = useUi();
  const cfg = useFetch<{ raw: string }>(`/projects/${projectId}/config`);
  const [raw, setRaw] = useState('');
  const [saved, setSaved] = useState(false);
  const [exportMsg, setExportMsg] = useState<string>();
  useEffect(() => { if (cfg.data) setRaw(cfg.data.raw); }, [cfg.data]);

  return (
    <div className="page narrow">
      <section className="card stack">
        <div className="row"><h2>config.yaml</h2><span className="spacer" /><span className="hint mono">.orchestrator/config.yaml</span></div>
        <p className="hint">Project notes every agent sees, test command, default workflow, per-agent models, budget and parallelism.</p>
        <textarea className="code" rows={24} value={raw} onChange={(e) => { setRaw(e.target.value); setSaved(false); }} spellCheck={false} />
        <div className="row">
          <Action kind="primary" onRun={async () => { await api('PUT', `/projects/${projectId}/config`, { raw }); setSaved(true); }}>Save</Action>
          {saved && <span className="ok-text">Saved</span>}
        </div>
      </section>
      <section className="card stack">
        <h2>Use these agents in Claude Code</h2>
        <p className="hint">Writes this project's resolved agents to <code>.claude/agents/</code> so you can call them interactively too.</p>
        <div className="row">
          <Action onRun={async () => {
            const r = await api<{ written: string[]; skipped: string[] }>('POST', `/projects/${projectId}/export-claude`, {});
            setExportMsg(`Wrote ${r.written.length}${r.skipped.length ? `, skipped existing: ${r.skipped.join(', ')}` : ''}`);
          }}>Export agents</Action>
          {exportMsg && <span className="muted">{exportMsg}</span>}
        </div>
      </section>
      <section className="card stack">
        <h2>Remove project</h2>
        <p className="hint">Unregisters it here. Files, branches and run history in {path} are left alone.</p>
        <div>
          <Action kind="danger" confirm={`Remove ${name} from Shipyard?`} onRun={async () => {
            await api('DELETE', `/projects/${projectId}`);
            ui.reloadProjects();
            navigate('/');
          }}>Remove project</Action>
        </div>
      </section>
    </div>
  );
}
