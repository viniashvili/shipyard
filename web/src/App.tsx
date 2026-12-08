import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { Bot, ChevronDown, ChevronRight, Folder, FolderOpen, LayoutGrid, Library, Menu, Plus, Search, Settings as SettingsIcon } from 'lucide-react';
import { useFetch, useLive, usePath, navigate, type ProjectRow, type Run, type Settings } from './api.ts';
import { DryDock, Link, ToastHost, toast } from './components.tsx';
import { StatusIcon } from './icons.tsx';
import { UiContext, useUi, type Ui } from './ui.tsx';
import { BoardPage } from './pages/Board.tsx';
import { ProjectPage } from './pages/Project.tsx';
import { RunPage } from './pages/Run.tsx';
import { AgentsPage } from './pages/Agents.tsx';
import { LibraryPage } from './pages/Library.tsx';
import { AddProjectDialog } from './pages/Dialogs.tsx';
import { useNewChat } from './pages/Chat.tsx';
import { Logo } from './Logo.tsx';
import { firstLine } from './util.ts';
import { Palette as CommandPalette } from './pages/Palette.tsx';
import { upsert } from './util.ts';
import { SettingsPage } from './pages/Settings.tsx';
import { Welcome } from './pages/Welcome.tsx';
import { applyAppearance, normalizeAppearance } from './appearance.ts';

const LAST_PATH_KEY = 'shipyard.lastPath';

/** Where to go on app open, from the "Open on" setting. null = stay on the board (Runs). */
export function landingTarget(landing: Settings['landingPage'], projects: ProjectRow[], runs: Run[], last: string | null): string | null {
  if (landing === 'last') return last && last.startsWith('/') && last !== '/' ? last : null;
  if (landing === 'chat') {
    const id = runs.find((r) => projects.some((p) => p.id === r.projectId))?.projectId ?? projects[0]?.id;
    return id ? `/projects/${id}` : null;
  }
  return null;
}

/** Status changes worth telling the user about. */
const STATUS_NOTICE: Partial<Record<Run['status'], string>> = {
  awaiting_approval: 'Needs you',
  completed: 'Ready to merge',
  failed: 'Stopped with a problem',
};

export function App() {
  const path = usePath();
  const projects = useFetch<ProjectRow[]>('/projects');
  const runsQ = useFetch<Run[]>('/runs');
  const settings = useFetch<Settings>('/settings');
  const [dialog, setDialog] = useState<null | { kind: 'project' } | { kind: 'palette' }>(null);
  const [navOpen, setNavOpen] = useState(false);

  // Tell the user when a task needs them or is done, wherever they are in the app.
  const lastStatus = useRef(new Map<string, string>());
  useLive((m) => {
    if (m.type !== 'run') return;
    runsQ.setData((prev) => upsert(prev ?? [], m.run));
    const before = lastStatus.current.get(m.run.id);
    lastStatus.current.set(m.run.id, m.run.status);
    const notice = before && before !== m.run.status ? STATUS_NOTICE[m.run.status] : undefined;
    const here = window.location.pathname === `/runs/${m.run.id}`;
    if (notice && !here) {
      const title = m.run.prompt.split('\n')[0].slice(0, 60);
      toast({ text: `${notice}: ${title}`, kind: m.run.status === 'failed' ? 'error' : 'info', action: { label: 'Open', run: () => navigate(`/runs/${m.run.id}`) } });
    }
  }, []);
  useEffect(() => {
    for (const r of runsQ.data ?? []) if (!lastStatus.current.has(r.id)) lastStatus.current.set(r.id, r.status);
    const waiting = (runsQ.data ?? []).filter((r) => r.status === 'awaiting_approval').length;
    document.title = waiting ? `(${waiting}) Shipyard` : 'Shipyard';
  }, [runsQ.data]);

  // Runs deleted elsewhere disappear on the next navigation.
  useEffect(() => {
    setNavOpen(false);
    runsQ.reload();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [path]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setDialog({ kind: 'palette' });
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  // Remember the page for "Open on: Last visited page".
  useEffect(() => {
    const p = path.split('?')[0];
    try { if (p !== '/') localStorage.setItem(LAST_PATH_KEY, path); } catch { /* storage unavailable */ }
  }, [path]);

  // Once, when the app opens at the board: honour the "Open on" setting.
  const landed = useRef(false);
  useEffect(() => {
    if (landed.current || !settings.data || !projects.data || !runsQ.data) return;
    landed.current = true;
    if (!settings.data.onboardingCompleted || location.pathname !== '/') return;
    let last: string | null = null;
    try { last = localStorage.getItem(LAST_PATH_KEY); } catch { /* storage unavailable */ }
    const to = landingTarget(settings.data.landingPage, projects.data, runsQ.data, last);
    if (to) navigate(to);
  }, [settings.data, projects.data, runsQ.data]);

  const close = useCallback(() => setDialog(null), []);
  const ui: Ui = useMemo(() => ({
    projects: projects.data ?? [],
    runs: runsQ.data ?? [],
    reloadProjects: projects.reload,
    addProject: () => setDialog({ kind: 'project' }),
    openPalette: () => setDialog({ kind: 'palette' }),
    toggleNav: () => setNavOpen((x) => !x),
    settings: settings.data ?? null,
    setSettings: (s: Settings) => settings.setData(s),
  }), [projects.data, runsQ.data, projects.reload, settings.data]);

  // Before any early return so the loading and Welcome screens get the saved look too.
  useEffect(() => { if (settings.data) applyAppearance(normalizeAppearance(settings.data)); }, [settings.data]);

  // A failed settings load must never lock existing users out: show the app and say so.
  useEffect(() => {
    if (settings.error) toast({ text: "Couldn't load settings", kind: 'error' });
  }, [settings.error]);

  if (!settings.data && !settings.error) return <><div className="window" /><ToastHost /></>;
  if (settings.data && !settings.data.onboardingCompleted) {
    return <><Welcome initial={settings.data.libraryMode} onDone={(s) => settings.setData(s)} /><ToastHost /></>;
  }

  const [, section, id, tab, sub] = path.split('?')[0].split('/');
  let page: ReactNode;
  if (section === 'projects' && id) page = <ProjectPage id={id} tab={tab} sub={sub} />;
  else if (section === 'runs' && id) page = <RunPage id={id} />;
  else if (section === 'agents') page = <AgentsPage />;
  else if (section === 'library') page = <LibraryPage />;
  else if (section === 'settings') page = <SettingsPage group={id} />;
  else page = <BoardPage />;

  return (
    <UiContext.Provider value={ui}>
      <div className={`window ${navOpen ? 'nav-open' : ''}`}>
        <Sidebar section={section} id={id} />
        <div className="main" onClick={() => navOpen && setNavOpen(false)}>{page}</div>
      </div>
      <ToastHost />
      {dialog?.kind === 'project' && <AddProjectDialog onClose={close} />}
      {dialog?.kind === 'palette' && <CommandPalette onClose={close} />}
    </UiContext.Provider>
  );
}

function Sidebar({ section, id }: { section?: string; id?: string }) {
  const ui = useUi();
  const activeProject = section === 'projects' ? id : section === 'runs' ? ui.runs.find((r) => r.id === id)?.projectId : undefined;
  const working = ui.runs.reduce((n, r) => n + r.invocations.filter((i) => i.status === 'running').length, 0);
  const [collapsed, setCollapsed] = useState<Record<string, boolean>>({});

  return (
    <aside className="sidebar">
      <div className="drag-strip" data-tauri-drag-region />
      <Link to="/" className="brand" aria-label="Shipyard">
        <Logo />
        <span className="brand-name">Shipyard</span>
      </Link>
      <button className="side-search" onClick={ui.openPalette}>
        <Search size={15} /> Search <span className="kbd">⌘K</span>
      </button>
      <Link to="/" className={`side-item ${!section ? 'active' : ''}`}><LayoutGrid size={15} /><span className="label">Board</span></Link>
      <Link to="/agents" className={`side-item ${section === 'agents' ? 'active' : ''}`}>
        <Bot size={15} /><span className="label">Agents</span>
        {working > 0 && <span className="count-pill">{working}</span>}
      </Link>
      <Link to="/library" className={`side-item ${section === 'library' ? 'active' : ''}`}><Library size={15} /><span className="label">Library</span></Link>

      <div className="side-section">
        Projects
        <button className="icon-btn" onClick={ui.addProject} title="Add project" aria-label="Add project"><Plus size={15} /></button>
      </div>
      {ui.projects.map((p) => {
        const runs = ui.runs.filter((r) => r.projectId === p.id).slice(0, 6);
        const open = collapsed[p.id] === undefined ? p.id === activeProject || runs.some((r) => r.status === 'running' || r.status === 'awaiting_approval') : !collapsed[p.id];
        const isActive = section === 'projects' && id === p.id;
        return (
          <div key={p.id}>
            <div className="row" style={{ gap: 0 }}>
              <Link to={`/projects/${p.id}`} className={`side-item ${isActive ? 'active' : ''}`} title={p.path}>
                {open ? <FolderOpen size={15} /> : <Folder size={15} />}
                <span className="label">{p.name}</span>
              </Link>
              {runs.length > 0 && (
                <button className="icon-btn" onClick={() => setCollapsed({ ...collapsed, [p.id]: open })} aria-label={open ? 'Collapse' : 'Expand'}>
                  {open ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
                </button>
              )}
            </div>
            {open && runs.map((r) => (
              <Link key={r.id} to={`/runs/${r.id}`} className={`side-item sub ${section === 'runs' && id === r.id ? 'active' : ''}`} title={r.prompt}>
                <StatusIcon status={r.merged ? 'done' : r.status} size={14} />
                <span className="label">{firstLine(r.prompt)}</span>
              </Link>
            ))}
          </div>
        );
      })}
      {!ui.projects.length && <DryDock size="sm" />}
      {!ui.projects.length && (
        <button className="side-item" onClick={ui.addProject}><Plus size={15} /><span className="label">Add your first project</span></button>
      )}

      <div className="side-bottom">
        <Link to="/settings" className={`side-item ${section === 'settings' ? 'active' : ''}`} aria-current={section === 'settings' ? 'page' : undefined}>
          <SettingsIcon size={15} /><span className="label">Settings</span>
        </Link>
      </div>
    </aside>
  );
}

/** Page header inside the window. */
export function Topbar({ icon, title, sub, actions }: { icon?: ReactNode; title: ReactNode; sub?: ReactNode; actions?: ReactNode }) {
  const ui = useUi();
  return (
    <header className="topbar" data-tauri-drag-region>
      <button className="icon-btn menu-btn" onClick={(e) => { e.stopPropagation(); ui.toggleNav(); }} aria-label="Menu"><Menu size={17} /></button>
      <div className="topbar-title" data-tauri-drag-region>
        {icon}
        <h1 data-tauri-drag-region>{title}</h1>
        {sub && <span className="sub" data-tauri-drag-region>{sub}</span>}
      </div>
      <div className="topbar-actions">{actions}</div>
      <Link to="/" className="topbar-logo" aria-label="Shipyard"><Logo /></Link>
    </header>
  );
}

export function NewChatButton({ projectId }: { projectId?: string }) {
  const newChat = useNewChat();
  return (
    <button className="btn light" title="New chat" aria-label="New chat" onClick={() => void newChat(projectId).catch((e) => toast({ text: (e as Error).message, kind: 'error' }))}>
      <Plus size={15} /> New chat
    </button>
  );
}

export { navigate };
