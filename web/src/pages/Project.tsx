import { useEffect, useRef, useState } from 'react';
import { ArrowLeft, FolderOpen } from 'lucide-react';
import { api, navigate, useFetch } from '../api.ts';
import { Action, ErrorNote, Tabs } from '../components.tsx';
import { useUi } from '../ui.tsx';
import { NewChatButton, Topbar } from '../App.tsx';
import { DockBanner, Kanban } from './Board.tsx';
import { ProjectDefs } from './ProjectDefs.tsx';
import { SkillsPage } from './Skills.tsx';
import { ChatTab } from './Chat.tsx';
import { CompactSettings, DEFAULT_COMPACT_THRESHOLD } from './ChatCompactSettings.tsx';

type Tab = 'chat' | 'board' | 'team' | 'settings';
const TABS: [Tab, string][] = [['chat', 'Chat'], ['board', 'Board'], ['team', 'Team'], ['settings', 'Settings']];
/** The Team tab's sections; each keeps its own URL (/projects/<id>/agents, …). */
type Section = 'agents' | 'workflows' | 'skills';
const SECTIONS: { id: Section; label: string }[] = [{ id: 'agents', label: 'Agents' }, { id: 'workflows', label: 'Workflows' }, { id: 'skills', label: 'Skills' }];

const SECTION_HINT: Record<Section, string> = {
  agents: 'Who is on the team: each agent\'s role, instructions, tools and model.',
  workflows: 'Optional. Shipyard picks a workflow for each task by itself; add one here only if you want a fixed order of steps.',
  skills: 'Optional. Extra know-how agents can load, like design guidelines.',
};

export function ProjectPage({ id, tab, sub }: { id: string; tab?: string; sub?: string }) {
  const ui = useUi();
  const project = ui.projects.find((p) => p.id === id);
  const section = (SECTIONS.some((x) => x.id === tab) ? tab : tab === 'team' ? 'agents' : undefined) as Section | undefined;
  const current = (section ? 'team' : TABS.some(([t]) => t === tab) ? tab : 'chat') as Tab;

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
            <Tabs<Tab> value={current} onChange={(t) => navigate(`/projects/${id}${t === 'chat' ? '' : t === 'team' ? '/agents' : `/${t}`}`)} tabs={TABS} />
            <NewChatButton projectId={id} />
          </>
        }
      />
      {current === 'chat' ? (
        <>
          {!project.exists && <div className="note bad" style={{ margin: '10px 14px 0' }}>This folder no longer exists: {project.path}</div>}
          <ChatTab key={id} projectId={id} chatId={sub} />
        </>
      ) : (
      <div className="scroll">
        {!project.exists && <div className="page"><div className="note bad">This folder no longer exists: {project.path}</div></div>}
        {current === 'board' && (
          <>
            {!ui.runs.some((r) => r.projectId === id) && <DockBanner projectId={id} />}
            <Kanban runs={ui.runs.filter((r) => r.projectId === id)} />
          </>
        )}
        {current === 'team' && section && (
          <div className="page">
            <div className="team-switch">
              {section === 'agents'
                ? <span className="hint">{SECTION_HINT.agents} Shipyard picks how they work together for each task.</span>
                : <button className="btn ghost small" onClick={() => navigate(`/projects/${id}/agents`)}><ArrowLeft size={13} /> Agents</button>}
              <span className="spacer" />
              <span className="hint">Advanced:</span>
              {SECTIONS.filter((x) => x.id !== 'agents').map((x) => (
                <button key={x.id} className={`btn ghost small${section === x.id ? ' on' : ''}`} onClick={() => navigate(`/projects/${id}/${x.id}`)}>{x.label}</button>
              ))}
            </div>
            {section !== 'agents' && <p className="hint" style={{ marginTop: 0 }}>{SECTION_HINT[section]}</p>}
            {section === 'agents' && <ProjectDefs kind="agents" projectId={id} />}
            {section === 'workflows' && <ProjectDefs kind="workflows" projectId={id} />}
            {section === 'skills' && <SkillsPage key={id} projectId={id} />}
          </div>
        )}
        {current === 'settings' && <Settings projectId={id} name={project.name} path={project.path} />}
      </div>
      )}
    </>
  );
}

function ChatSettings({ projectId, value, loaded, onSaved, compact }: { projectId: string; value: boolean; loaded: boolean; onSaved: () => void; compact: { enabled: boolean; threshold: number } }) {
  const [auto, setAuto] = useState(value);
  const [err, setErr] = useState<string>();
  useEffect(() => setAuto(value), [value]);
  const toggle = async (next: boolean) => {
    const prev = auto;
    setAuto(next);
    setErr(undefined);
    try {
      await api('PATCH', `/projects/${projectId}/config`, { chatAutoStart: next });
    } catch (e) {
      setAuto(prev);
      setErr((e as Error).message);
    }
    onSaved();
  };
  return (
    <section className="card stack">
      <h2>Chat</h2>
      <label className="row switch-row">
        <input type="checkbox" role="switch" checked={auto} disabled={!loaded} onChange={(e) => toggle(e.target.checked)} />
        <span>
          <b>Start proposals automatically</b>
          <span className="hint" style={{ display: 'block' }}>When on, the assistant's proposed runs start immediately without asking.</span>
        </span>
      </label>
      <CompactSettings projectId={projectId} enabled={compact.enabled} threshold={compact.threshold} loaded={loaded} onSaved={onSaved} />
      {err && <span className="action-error">{err}</span>}
    </section>
  );
}

function Settings({ projectId, name, path }: { projectId: string; name: string; path: string }) {
  const ui = useUi();
  const cfg = useFetch<{ raw: string; chatAutoStart?: boolean; chatAutoCompact?: boolean; chatCompactThreshold?: number }>(`/projects/${projectId}/config`);
  const [raw, setRaw] = useState('');
  const [saved, setSaved] = useState(false);
  const [exportMsg, setExportMsg] = useState<string>();
  const dirty = useRef(false);
  useEffect(() => { if (cfg.data && !dirty.current) setRaw(cfg.data.raw); }, [cfg.data]);

  return (
    <div className="page narrow">
      <ChatSettings projectId={projectId} value={!!cfg.data?.chatAutoStart} loaded={!!cfg.data} onSaved={cfg.reload}
        compact={{ enabled: !!cfg.data?.chatAutoCompact, threshold: cfg.data?.chatCompactThreshold ?? DEFAULT_COMPACT_THRESHOLD }} />
      <section className="card stack">
        <div className="row"><h2>config.yaml</h2><span className="spacer" /><span className="hint mono">.orchestrator/config.yaml</span></div>
        <p className="hint">Project notes every agent sees, test command, default workflow, per-agent models and parallelism.</p>
        <textarea className="code" rows={24} value={raw} onChange={(e) => { setRaw(e.target.value); setSaved(false); dirty.current = true; }} spellCheck={false} />
        <div className="row">
          <Action kind="primary" onRun={async () => { await api('PUT', `/projects/${projectId}/config`, { raw }); dirty.current = false; setSaved(true); cfg.reload(); }}>Save</Action>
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
