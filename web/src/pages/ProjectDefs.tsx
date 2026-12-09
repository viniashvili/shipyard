import { useEffect, useRef, useState } from 'react';
import { GraduationCap, Library as LibraryIcon, Plus, X } from 'lucide-react';
import { api, fetchCatalog, setEnabled, useFetch, type AgentDef, type CatalogItem, type Library } from '../api.ts';
import { Action, toast } from '../components.tsx';
import { useUi } from '../ui.tsx';
import { agentLabel } from '../icons.tsx';
import type { Lessons } from '../types.ts';
import { DefCard, GroupSection } from './Library.tsx';
import { byGroup } from '../groups.ts';
import { EditDialog } from './EditDialog.tsx';
import { LibraryPickerDialog } from './LibraryPicker.tsx';
import { CreateChat } from './CreateChat.tsx';

const SOURCE_LABEL: Record<string, string> = { project: 'Project', global: 'Your library', builtin: 'Built-in' };

/** A project's agents: the Library's card grid, plus "Add from library". Click a card to edit it. */
export function ProjectDefs({ projectId }: { projectId: string }) {
  const ui = useUi();
  const lib = useFetch<Library>(`/library?project=${projectId}`);
  const needed = useFetch<{ needed: { name: string; source?: string; agents: string[] }[] }>(`/projects/${projectId}/agent-skills`);
  const lessons = useFetch<Lessons>(`/projects/${projectId}/lessons`);
  /** The agent open in the edit dialog; `customize` for a library one (saving makes a project copy). */
  const [editing, setEditing] = useState<{ def: AgentDef; customize: boolean }>();
  const [creating, setCreating] = useState(false);
  const [picker, setPicker] = useState(false);
  const addBtn = useRef<HTMLButtonElement>(null);
  const items = lib.data?.agents ?? [];
  const [catalog, setCatalog] = useState<CatalogItem[]>([]);
  useEffect(() => { fetchCatalog(projectId).then(setCatalog).catch(() => setCatalog([])); }, [projectId, lib.data]);
  // Library groups with agents this project doesn't have yet: one click adds the rest of the group.
  const addable = byGroup(catalog.filter((c) => c.group)).map(([g, list]) => [g, list.filter((c) => !c.added).map((c) => c.name)] as const).filter(([, names]) => names.length > 0);
  const addGroup = async (group: string, names: readonly string[]) => {
    await setEnabled(projectId, 'add', [...names]);
    reload();
    toast({
      text: `Added ${group}: ${names.join(', ')}`,
      action: { label: 'Undo', run: async () => { await setEnabled(projectId, 'remove', [...names]); reload(); } },
    });
  };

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
        <div className="row wrap">
          {addable.length > 0 && <span className="hint">Add a group:</span>}
          {addable.map(([g, names]) => (
            <button key={g} type="button" className="chip" title={names.join(', ')} onClick={() => addGroup(g, names)}><Plus size={12} /> {g} <span className="muted">{names.length}</span></button>
          ))}
          <span className="spacer" />
          <button ref={addBtn} className="btn" onClick={() => setPicker(true)}><LibraryIcon size={14} /> Add from library</button>
          <button className="btn light" onClick={() => setCreating(true)}><Plus size={14} /> New agent</button>
        </div>
        {items.length === 0 && <p className="hint">No agents yet. Add a group, or pick agents from the library.</p>}
        {byGroup(items).map(([group, list]) => (
          <GroupSection key={group} title={group} count={list.length}>
            {list.map((i) => (
              <DefCard key={i.name} def={i} learned={lessons.data?.agents[i.name]?.length} onOpen={() => setEditing({ def: i, customize: i.source !== 'project' })}
                tag={<span className={`def-source ${i.source}`}>{SOURCE_LABEL[i.source] ?? i.source}</span>} />
            ))}
          </GroupSection>
        ))}
        {lessons.data && <LessonsSection projectId={projectId} lessons={lessons.data} onChange={lessons.setData} />}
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

/** What the agents have learned in this project, for the whole team and for each agent; any rule can be removed. */
function LessonsSection({ projectId, lessons, onChange }: { projectId: string; lessons: Lessons; onChange: (l: Lessons) => void }) {
  const lists: [string, string, string[]][] = [
    ...(lessons.project.length ? [['project', 'Whole team', lessons.project] as [string, string, string[]]] : []),
    ...Object.entries(lessons.agents).map(([a, rules]) => [a, agentLabel(a), rules] as [string, string, string[]]),
  ];
  const remove = async (scope: string, rule: string) => {
    onChange(await api<Lessons>('POST', `/projects/${projectId}/lessons/remove`, { for: scope, rule }));
    toast({ text: 'Removed the lesson' });
  };
  return (
    <section className="def-group" aria-label="What the team learned">
      <h2 className="def-group-title"><GraduationCap size={13} /> What the team learned <span className="def-group-count">{lists.reduce((n, [, , r]) => n + r.length, 0)}</span></h2>
      {lists.length === 0 ? (
        <p className="hint">Nothing yet. After each run the orchestrator keeps what it had to find out, for the whole team or for one agent, and every later run gets it.</p>
      ) : (
        <div className="lessons">
          {lists.map(([scope, label, rules]) => (
            <div key={scope} className="lessons-group">
              <b>{label}</b>
              <ul>
                {rules.map((r) => (
                  <li key={r}>
                    <span>{r}</span>
                    <button className="icon-btn" title="Remove this lesson" aria-label={`Remove lesson: ${r}`} onClick={() => remove(scope, r)}><X size={13} /></button>
                  </li>
                ))}
              </ul>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}
