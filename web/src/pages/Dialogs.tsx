import { useEffect, useState } from 'react';
import { api, navigate, ApiError } from '../api.ts';
import { ErrorNote, Modal } from '../components.tsx';
import { useUi } from '../ui.tsx';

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
