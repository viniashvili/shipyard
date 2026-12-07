import { useEffect, useState } from 'react';
import { Folder } from 'lucide-react';
import { api, navigate, useFetch, ApiError, type Library, type Run } from '../api.ts';
import { ErrorNote, Modal } from '../components.tsx';
import { workflowAgents } from './Library.tsx';
import { useUi } from '../ui.tsx';

export function NewTaskDialog({ projectId, onClose }: { projectId?: string; onClose: () => void }) {
  const ui = useUi();
  const [project, setProject] = useState(projectId ?? ui.projects[0]?.id ?? '');
  const lib = useFetch<Library>(project ? `/library?project=${project}` : null);
  const [prompt, setPrompt] = useState('');
  const [workflow, setWorkflow] = useState('');
  const [economy, setEconomy] = useState(false);
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);

  const start = async () => {
    if (!prompt.trim() || busy) return;
    setBusy(true);
    setError(undefined);
    try {
      const run = await api<Run>('POST', '/runs', { projectId: project, prompt, workflow: workflow || undefined, modelOverride: economy ? 'haiku' : undefined });
      onClose();
      navigate(`/runs/${run.id}`);
    } catch (e) {
      setError((e as Error).message);
      setBusy(false);
    }
  };
  const wf = lib.data?.workflows.find((w) => w.name === workflow);
  const agentNames = (lib.data?.agents ?? []).map((a) => a.name);
  const workflows = lib.data?.workflows ?? [];
  const noAgents = !!lib.data && agentNames.length === 0;
  const missingOf = (w: (typeof workflows)[number]) => workflowAgents(w).filter((a) => !agentNames.includes(a));
  const agentsLink = `/projects/${project}/agents/definitions`;
  // the selection may vanish when the project changes
  useEffect(() => { if (lib.data && workflow && workflow !== 'auto' && !workflows.some((w) => w.name === workflow)) setWorkflow(''); }, [lib.data]); // eslint-disable-line react-hooks/exhaustive-deps

  return (
    <Modal
      title="New task"
      onClose={onClose}
      footer={
        <>
          <label className="check"><input type="checkbox" checked={economy} onChange={(e) => setEconomy(e.target.checked)} /> Economy (all agents on Haiku)</label>
          <span className="spacer" />
          <span className="hint">⌘↵</span>
          <button className="btn light" disabled={busy || !prompt.trim() || !project} onClick={start}>{busy ? 'Starting…' : 'Start'}</button>
        </>
      }
    >
      <textarea
        className="composer"
        autoFocus
        value={prompt}
        onChange={(e) => setPrompt(e.target.value)}
        onKeyDown={(e) => { if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) void start(); }}
        placeholder="Describe the outcome you want. e.g. Ship usage-based billing: meter API calls per workspace, chart usage on the billing page, and email a monthly invoice."
      />
      <div className="row wrap">
        <label className="field inline">
          <Folder size={14} />
          <select value={project} onChange={(e) => setProject(e.target.value)} aria-label="Project">
            {ui.projects.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
          </select>
        </label>
        <label className="field inline">
          <span>Workflow</span>
          {lib.data && workflows.length === 0 ? (
            <select value="" disabled aria-label="Workflow"><option value="">Default (single build step)</option></select>
          ) : (
            <select value={workflow} onChange={(e) => setWorkflow(e.target.value)} aria-label="Workflow">
              <option value="">Project default</option>
              <option value="auto">auto — assistant decides</option>
              {workflows.map((w) => {
                const miss = missingOf(w);
                return <option key={w.name} value={w.name} disabled={miss.length > 0}>{w.name}{miss.length ? ` — needs ${miss.join(', ')}` : ''}</option>;
              })}
            </select>
          )}
        </label>
      </div>
      {noAgents && (
        <p className="hint">
          No agents added — this task will run with the default generalist.{' '}
          <a href={agentsLink} onClick={(e) => { e.preventDefault(); onClose(); navigate(agentsLink); }}>Add agents</a>
        </p>
      )}
      {wf && <p className="hint">{wf.description} · {wf.stages.map((s) => s.id).join(' › ')}</p>}
      <ErrorNote error={error} />
    </Modal>
  );
}

export function AddProjectDialog({ onClose }: { onClose: () => void }) {
  const ui = useUi();
  const [path, setPath] = useState('');
  const [needsGit, setNeedsGit] = useState(false);
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);
  useEffect(() => setNeedsGit(false), [path]);

  const submit = async (initGit = false) => {
    setBusy(true);
    setError(undefined);
    try {
      const r = await api<{ project: { id: string } }>('POST', '/projects', { path, initGit });
      ui.reloadProjects();
      onClose();
      navigate(`/projects/${r.project.id}`);
    } catch (e) {
      if (e instanceof ApiError && e.code === 'NEEDS_GIT') setNeedsGit(true);
      else setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      title="Add project"
      onClose={onClose}
      footer={
        <>
          <span className="hint">Tip: <code>shipyard init</code> inside a folder does the same.</span>
          <span className="spacer" />
          {needsGit
            ? <button className="btn light" disabled={busy} onClick={() => submit(true)}>Initialise git & add</button>
            : <button className="btn light" disabled={busy || !path.trim()} onClick={() => submit()}>Add</button>}
        </>
      }
    >
      <label className="field">
        <span>Folder path</span>
        <span className="row">
          <input style={{ flex: 1 }} autoFocus value={path} onChange={(e) => setPath(e.target.value)} placeholder="~/code/my-app"
            onKeyDown={(e) => e.key === 'Enter' && path.trim() && void submit(needsGit)} />
          {window.orch && (
            <button type="button" className="btn" onClick={async () => { const p = await window.orch!.pickFolder(); if (p) setPath(p); }}>
              Browse…
            </button>
          )}
        </span>
      </label>
      {needsGit && <div className="note warn">This folder isn't a git repository with a commit yet. Agents work on git branches, so it needs one.</div>}
      <ErrorNote error={error} />
    </Modal>
  );
}
