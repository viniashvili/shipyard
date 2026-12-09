import { useEffect, useRef, useState } from 'react';
import { Library as LibraryIcon, Plus } from 'lucide-react';
import { api, setEnabled, useFetch, type AgentDef, type Library } from '../api.ts';
import { Action, toast } from '../components.tsx';
import { useUi } from '../ui.tsx';
import { DefCard } from './Library.tsx';
import { EditDialog } from './EditDialog.tsx';
import { LibraryPickerDialog } from './LibraryPicker.tsx';
import { CreateChat } from './CreateChat.tsx';

const SOURCE_LABEL: Record<string, string> = { project: 'Project', global: 'Your library', builtin: 'Built-in' };

/** A project's agents: the Library's card grid, plus "Add from library". Click a card to edit it. */
export function ProjectDefs({ projectId }: { projectId: string }) {
  const ui = useUi();
  const lib = useFetch<Library>(`/library?project=${projectId}`);
  const needed = useFetch<{ needed: { name: string; source?: string; agents: string[] }[] }>(`/projects/${projectId}/agent-skills`);
  /** The agent open in the edit dialog; `customize` for a library one (saving makes a project copy). */
  const [editing, setEditing] = useState<{ def: AgentDef; customize: boolean }>();
  const [creating, setCreating] = useState(false);
  const [picker, setPicker] = useState(false);
  const addBtn = useRef<HTMLButtonElement>(null);
  const items = lib.data?.agents ?? [];

  useEffect(() => { setCreating(false); setEditing(undefined); }, [projectId]);

  const reload = () => { lib.reload(); needed.reload(); ui.reloadProjects(); };
  const missing = needed.data?.needed ?? [];
  const installSkills = async () => {
    const r = await api<{ names: string[] }>('POST', `/projects/${projectId}/agent-skills/install`, { names: missing.map((s) => s.name) });
    needed.reload();
    toast({ text: `Installed ${r.names.join(', ')}` });
  };

  /** A library agent leaves this project only (with undo); the project's own file is deleted. */
  const remove = async (item: AgentDef) => {
    if (item.source === 'project') {
      await api('DELETE', `/library/agents/${item.name}?layer=project&project=${projectId}`);
      reload();
      toast({ text: `Deleted ${item.name} from this project` });
      return;
    }
    await setEnabled(projectId, 'remove', [item.name]);
    reload();
    toast({
      text: `Removed “${item.name}” from this project`,
      action: { label: 'Undo', run: async () => { await setEnabled(projectId, 'add', [item.name]); reload(); toast({ text: `Restored ${item.name}` }); } },
    });
  };

  const saved = (name: string, verb: string) => { setEditing(undefined); reload(); toast({ text: `${verb} ${name}` }); };

  const editor = editing && (
    <EditDialog
      current={editing.def}
      customize={editing.customize}
      projectId={projectId}
      existingNames={items.map((i) => i.name)}
      onSaved={(n) => saved(n, editing.customize ? 'Customized' : 'Saved')}
      onAiApplied={(n) => saved(n, 'Updated with AI:')}
      onClose={() => setEditing(undefined)}
      onDelete={() => remove(editing.def)}
    />
  );

  if (creating) {
    return (
      <div className="stack">
        <CreateChat projectId={projectId} existingNames={items.map((i) => i.name)}
          onOpen={(n) => { const d = items.find((x) => x.name === n); if (d) setEditing({ def: d, customize: false }); }}
          onDone={() => reload()}
          onBack={() => setCreating(false)} />
        {editor}
      </div>
    );
  }

  return (
    <div className="stack">
      {lib.error && !lib.data ? (
        <div className="note bad row"><span>{lib.error}</span><span className="spacer" /><button className="btn small" onClick={lib.reload}>Retry</button></div>
      ) : !lib.data ? <p className="hint">Loading…</p> : (
        <>
        {missing.length > 0 && (
          <div className="note info row wrap">
            <span>
              Your agents use skills this project doesn't have yet:{' '}
              {missing.map((s, i) => <span key={s.name}>{i > 0 && ', '}<b>{s.name}</b> ({s.agents.join(', ')})</span>)}.
            </span>
            <span className="spacer" />
            <Action small onRun={installSkills}>Install {missing.length === 1 ? 'it' : 'them'}</Action>
          </div>
        )}
        <div className="def-grid">
          {items.map((i) => (
            <DefCard key={i.name} def={i} onOpen={() => setEditing({ def: i, customize: i.source !== 'project' })}
              tag={<span className={`def-source ${i.source}`}>{SOURCE_LABEL[i.source] ?? i.source}</span>} />
          ))}
          <button className="def-card new" onClick={() => setCreating(true)}><Plus size={18} /> New agent</button>
          <button ref={addBtn} className="def-card new" onClick={() => setPicker(true)}><LibraryIcon size={18} /> Add from library</button>
        </div>
        </>
      )}
      {editor}
      {picker && (
        <LibraryPickerDialog
          projectId={projectId}
          focusFallback={addBtn}
          onClose={() => setPicker(false)}
          onAdded={(names) => {
            reload();
            toast({ text: `Added ${names.length} ${names.length === 1 ? 'agent' : 'agents'}${names.length <= 3 ? `: ${names.join(', ')}` : ''}` });
          }}
        />
      )}
    </div>
  );
}
