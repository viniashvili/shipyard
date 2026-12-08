import { useEffect, useRef, useState } from 'react';
import { Library as LibraryIcon, Plus } from 'lucide-react';
import { api, setEnabled, useFetch, type AgentDef, type DefKind, type Library, type WorkflowDef } from '../api.ts';
import { Action, toast } from '../components.tsx';
import { useUi } from '../ui.tsx';
import { DefCard, workflowAgents } from './Library.tsx';
import { EditDialog } from './EditDialog.tsx';
import { LibraryPickerDialog } from './LibraryPicker.tsx';
import { CreateChat } from './CreateChat.tsx';

type Def = AgentDef | WorkflowDef;

const SOURCE_LABEL: Record<string, string> = { project: 'Project', global: 'Your library', builtin: 'Built-in' };

/** A project's agents or workflows: the Library's card grid, plus "Add from library". Click a card to edit it. */
export function ProjectDefs({ kind, projectId }: { kind: DefKind; projectId: string }) {
  const noun = kind === 'agents' ? 'agent' : 'workflow';
  const ui = useUi();
  const lib = useFetch<Library>(`/library?project=${projectId}`, [kind]);
  /** The definition open in the edit dialog; `customize` for a library one (saving makes a project copy). */
  const [editing, setEditing] = useState<{ def: Def; customize: boolean }>();
  const [creating, setCreating] = useState(false);
  const [picker, setPicker] = useState(false);
  const addBtn = useRef<HTMLButtonElement>(null);

  const agents = lib.data?.agents ?? [];
  const items: Def[] = kind === 'agents' ? agents : lib.data?.workflows ?? [];
  const agentNames = agents.map((a) => a.name);

  useEffect(() => { setCreating(false); setEditing(undefined); }, [kind, projectId]);

  const reload = () => { lib.reload(); ui.reloadProjects(); };
  const missingFor = (w: WorkflowDef) => workflowAgents(w).filter((a) => !agentNames.includes(a));

  /** A library definition leaves this project only (with undo); the project's own file is deleted. */
  const remove = async (item: Def) => {
    if (item.source === 'project') {
      await api('DELETE', `/library/${kind}/${item.name}?layer=project&project=${projectId}`);
      reload();
      toast({ text: `Deleted ${item.name} from this project` });
      return;
    }
    await setEnabled(projectId, kind, 'remove', [item.name]);
    reload();
    toast({
      text: `Removed “${item.name}” from this project`,
      action: { label: 'Undo', run: async () => { await setEnabled(projectId, kind, 'add', [item.name]); reload(); toast({ text: `Restored ${item.name}` }); } },
    });
  };

  const addAgent = async (name: string) => {
    await setEnabled(projectId, 'agents', 'add', [name]);
    reload();
    toast({ text: `Added ${name}` });
  };

  const saved = (name: string, verb: string) => { setEditing(undefined); reload(); toast({ text: `${verb} ${name}` }); };

  if (creating) {
    return (
      <div className="stack">
        <CreateChat kind={noun} projectId={projectId} existingNames={items.map((i) => i.name)} agentNames={agentNames} onAddAgent={addAgent}
          onOpen={(n) => { const d = items.find((x) => x.name === n); if (d) setEditing({ def: d, customize: false }); }}
          onDone={() => reload()}
          onBack={() => setCreating(false)} />
        {editor()}
      </div>
    );
  }

  const missing = kind === 'workflows' ? items.flatMap((w) => missingFor(w as WorkflowDef).map((a) => ({ w: w.name, a }))) : [];
  return (
    <div className="stack">
      {lib.error && !lib.data ? (
        <div className="note bad row"><span>{lib.error}</span><span className="spacer" /><button className="btn small" onClick={lib.reload}>Retry</button></div>
      ) : !lib.data ? <p className="hint">Loading…</p> : (
        <>
          {missing.map(({ w, a }) => (
            <div key={`${w}-${a}`} className="note warn row wrap">
              <span>{w} needs the agent “{a}”, which isn't in this project. Runs using it will fail.</span>
              <span className="spacer" />
              <Action small onRun={() => addAgent(a)}>Add {a}</Action>
            </div>
          ))}
          <div className="def-grid">
            {items.map((i) => {
              const need = kind === 'workflows' ? missingFor(i as WorkflowDef) : [];
              return (
                <DefCard key={i.name} def={i} onOpen={() => setEditing({ def: i, customize: i.source !== 'project' })}
                  tag={need.length ? <span className="badge tone-warn">Needs {need[0]}{need.length > 1 ? ` +${need.length - 1}` : ''}</span>
                    : <span className={`def-source ${i.source}`}>{SOURCE_LABEL[i.source] ?? i.source}</span>} />
              );
            })}
            <button className="def-card new" onClick={() => setCreating(true)}><Plus size={18} /> New {noun}</button>
            <button ref={addBtn} className="def-card new" onClick={() => setPicker(true)}><LibraryIcon size={18} /> Add from library</button>
          </div>
          {lib.data.errors.length > 0 && (
            <div className="note bad">{lib.data.errors.map((e) => <div key={e.path}><b>{e.path}</b>: {e.error}</div>)}</div>
          )}
        </>
      )}
      {editor()}
      {picker && (
        <LibraryPickerDialog
          kind={kind}
          projectId={projectId}
          focusFallback={addBtn}
          onClose={() => setPicker(false)}
          onAdded={(names, extra) => {
            reload();
            toast({ text: `Added ${names.length} ${names.length === 1 ? noun : kind}${names.length <= 3 ? `: ${names.join(', ')}` : ''}${extra.length ? ` (+ ${extra.length} agent${extra.length === 1 ? '' : 's'} they need)` : ''}` });
          }}
        />
      )}
    </div>
  );

  function editor() {
    if (!editing) return null;
    const { def, customize } = editing;
    return (
      <EditDialog
        kind={noun}
        current={def}
        customize={customize}
        projectId={projectId}
        existingNames={items.map((i) => i.name)}
        agentNames={agentNames}
        onAddAgent={addAgent}
        onSaved={(n) => saved(n, customize ? 'Customized' : 'Saved')}
        onAiApplied={(n) => saved(n, 'Updated with AI:')}
        onClose={() => setEditing(undefined)}
        onDelete={() => remove(def)}
      />
    );
  }
}
