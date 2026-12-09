import { useEffect, useRef, useState } from 'react';
import { BookOpen, GraduationCap, Library as LibraryIcon, Plus, RefreshCw, Sparkles, Target, Trash2, X } from 'lucide-react';
import { api, fetchCatalog, setEnabled, useFetch, type AgentDef, type CatalogItem, type Library } from '../api.ts';
import { Action, Chev, ErrorNote, Markdown, Modal, Tabs, toast } from '../components.tsx';
import { useUi } from '../ui.tsx';
import { agentLabel } from '../icons.tsx';
import type { Briefs, Guide, Lessons } from '../types.ts';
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
  const briefs = useFetch<Briefs>(`/projects/${projectId}/briefs`);
  const guides = useFetch<Guide[]>(`/projects/${projectId}/guides`);
  const skills = useFetch<ProjectSkills>(`/projects/${projectId}/skills`);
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
        {skills.data && (
          <SkillsSection data={skills.data}
            shipyard={['project-playbook', ...(guides.data ?? []).map((g) => g.name)]} />
        )}
        {briefs.data && <BriefsSection projectId={projectId} briefs={briefs.data} agents={items.map((i) => i.name)} onChange={briefs.setData} />}
        {guides.data && <GuidesSection projectId={projectId} guides={guides.data} onChange={guides.setData} />}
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

/** A brief's first point, without its bullet and markup, as a one-line preview. */
const firstPoint = (brief: string) => (brief.split('\n').find((l) => l.trim()) ?? '').replace(/^\s*[-*]\s*/, '').replace(/[`*]/g, '');

/** Each agent's brief for this project: what it owns here, how it checks its work, the hard rules. */
function BriefsSection({ projectId, briefs, agents, onChange }: { projectId: string; briefs: Briefs; agents: string[]; onChange: (b: Briefs) => void }) {
  const shown = agents.filter((a) => briefs.agents[a]);
  const regenerate = async () => {
    onChange(await api<Briefs>('POST', `/projects/${projectId}/briefs/regenerate`));
    toast({ text: 'Re-read the project and rewrote the briefs' });
  };
  return (
    <section className="def-group" aria-label="Tailored to this project">
      <h2 className="def-group-title">
        <Target size={13} /> Tailored to this project <span className="def-group-count">{shown.length}</span>
        <span className="spacer" />
        <Action small kind="ghost" onRun={regenerate}><RefreshCw size={12} /> {shown.length ? 'Re-read the project' : 'Tailor now'}</Action>
      </h2>
      {shown.length === 0 ? (
        <p className="hint">Before the first run, Shipyard reads the project and writes each agent a short brief: what it owns here, the commands that check its work, and the rules it must keep.</p>
      ) : (
        <div className="stack" style={{ gap: 8 }}>
          {shown.map((a) => (
            <details key={a} className="ac-box guide">
              <summary><Chev /> <b>{agentLabel(a)}</b> <span className="muted guide-desc">{firstPoint(briefs.agents[a])}</span></summary>
              <div className="brief"><Markdown source={briefs.agents[a]} /></div>
            </details>
          ))}
        </div>
      )}
    </section>
  );
}

/** How-to guides the orchestrator keeps: one per kind of change, loaded by agents as project skills. */
function GuidesSection({ projectId, guides, onChange }: { projectId: string; guides: Guide[]; onChange: (g: Guide[]) => void }) {
  const remove = async (name: string) => {
    onChange(await api<Guide[]>('POST', `/projects/${projectId}/guides/remove`, { name }));
    toast({ text: `Removed the ${name} guide` });
  };
  return (
    <section className="def-group" aria-label="How-to guides">
      <h2 className="def-group-title"><BookOpen size={13} /> How-to guides <span className="def-group-count">{guides.length}</span></h2>
      {guides.length === 0 ? (
        <p className="hint">None yet. When a run does a kind of change that will come up again (adding an endpoint, a migration…), the orchestrator writes down how it's done here, and later runs follow it.</p>
      ) : (
        <div className="stack" style={{ gap: 8 }}>
          {guides.map((g) => (
            <details key={g.name} className="ac-box guide">
              <summary>
                <Chev /> <b>{g.name}</b> <span className="muted guide-desc">{g.description}</span>
                <button className="icon-btn" title="Remove this guide" aria-label={`Remove guide ${g.name}`} onClick={(e) => { e.preventDefault(); remove(g.name); }}><X size={13} /></button>
              </summary>
              <div className="brief"><Markdown source={g.body} /></div>
            </details>
          ))}
        </div>
      )}
    </section>
  );
}

interface ProjectSkills { skills: { name: string; description: string }[]; agentSkills?: Record<string, string[]> }

/** The project's own skills (committed in its repo), read-only. Add and manage skills in Library > Skills. */
function SkillsSection({ data, shipyard }: { data: ProjectSkills; shipyard: string[] }) {
  const list = data.skills.filter((s) => !shipyard.includes(s.name) && !s.name.startsWith('lessons-'));
  if (list.length === 0) return null;
  return (
    <section className="def-group" aria-label="Skills">
      <h2 className="def-group-title"><Sparkles size={13} /> Project skills <span className="def-group-count">{list.length}</span></h2>
      <div className="stack" style={{ gap: 8 }}>
        {list.map((s) => (
          <div key={s.name} className="ac-box skill-row">
            <div className="skill-head"><b>{s.name}</b><span className="muted guide-desc">{s.description}</span></div>
          </div>
        ))}
      </div>
      <p className="hint">Skills for all your projects live in Library &gt; Skills.</p>
    </section>
  );
}
