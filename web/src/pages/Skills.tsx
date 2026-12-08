import { useRef, useState } from 'react';
import { BookOpen, ChevronRight, Download, FileCode2, Plus, Trash2, Wand2 } from 'lucide-react';
import { ApiError, api, navigate, useFetch, type Library, type Run } from '../api.ts';
import { Action, DryDock, ErrorNote, Modal, toast } from '../components.tsx';

interface Skill { name: string; description: string; linked: boolean; scripts: string[]; setup: boolean }
interface Found { name: string; description: string; skillMd: string; files: string[]; scripts: string[]; exists: boolean; setup: boolean }
interface Preview { id: string; source: string; skills: Found[] }
interface Change { names: string[]; committed: boolean }

const COMMIT_HINT = 'Runs work on a copy of your last commit, so a skill that isn\'t committed won\'t reach the agents.';

/** Start a setup run for an installed skill and open it. A skill that isn't committed is committed first, after asking. */
async function setUp(projectId: string, name: string) {
  const start = (commitSkill: boolean) => api<Run>('POST', `/projects/${projectId}/skills/${name}/setup`, { commitSkill });
  let run: Run;
  try {
    run = await start(false);
  } catch (e) {
    if (!(e instanceof ApiError && e.code === 'NOT_COMMITTED')) throw e;
    if (!window.confirm(`${name} isn't committed, so a run can't see it. Commit just the skill's files and continue?`)) return;
    run = await start(true);
  }
  navigate(`/runs/${run.id}`);
}

const SETUP_TIP = 'An agent prepares what this skill needs in the project (e.g. context files) from your code, lists what it can\'t know as questions, and waits for your approval.';

/** Claude Code skills installed in the project (.claude/skills): list, add from a repo or folder, remove. */
export function SkillsPage({ projectId }: { projectId: string }) {
  const data = useFetch<{ skills: Skill[]; personal: Skill[] }>(`/projects/${projectId}/skills`);
  const lib = useFetch<Library>(`/library?project=${projectId}`);
  const [adding, setAdding] = useState(false);
  const [removing, setRemoving] = useState<Skill>();
  const skills = data.data?.skills ?? [];
  // Agents that can't call skills: they need the Skill tool.
  const blind = (lib.data?.agents ?? []).filter((a) => !a.tools.includes('Skill'));
  const reload = () => { data.reload(); lib.reload(); };

  return (
    <div className="stack">
      <div className="defs-head">
        <h2 style={{ margin: 0 }}>Skills</h2>
        {data.data && <span className="muted">{skills.length} in this project</span>}
        <span className="spacer" />
        <button className="btn light" disabled={!data.data} onClick={() => setAdding(true)}><Plus size={14} /> Add skill</button>
      </div>
      <p className="hint" style={{ margin: 0 }}>
        Skills are instructions (and sometimes scripts) that agents load when a task calls for them. They live in <code>.claude/skills</code>; an agent can use them only if it has the <b>Skill</b> tool.
      </p>

      {skills.length > 0 && blind.length > 0 && (
        <div className="note warn stack">
          <span>{blind.length === 1 ? 'This agent can\'t' : `These ${blind.length} agents can't`} use skills (no Skill tool): {blind.map((a) => a.name).join(', ')}.</span>
          <span className="row wrap">
            {blind.map((a) => (
              <Action key={a.name} small onRun={async () => {
                const r = await api<{ copied: boolean }>('POST', `/projects/${projectId}/agents/${a.name}/allow-skills`);
                toast({ text: r.copied ? `${a.name} can use skills (as a project copy)` : `${a.name} can use skills` });
                lib.reload();
              }}>Allow {a.name}</Action>
            ))}
          </span>
          <span className="hint">For built-in or library agents this saves a project copy with the Skill tool added.</span>
        </div>
      )}

      {data.error && !data.data ? (
        <div className="note bad row"><span>{data.error}</span><span className="spacer" /><button className="btn small" onClick={data.reload}>Retry</button></div>
      ) : !data.data ? (
        <div className="card"><p className="muted">Loading…</p></div>
      ) : skills.length === 0 ? (
        <div className="card defs-empty">
          <DryDock size="sm" />
          <h3>No skills yet</h3>
          <p className="hint">Add one from a GitHub repository, a link to a skill folder, or a folder on this computer.</p>
          <button className="btn light" onClick={() => setAdding(true)}><Plus size={14} /> Add skill</button>
        </div>
      ) : (
        <ul className="card skill-list" aria-label="Skills">
          {skills.map((s) => (
            <li key={s.name} className="skill-row">
              <span className="def-glyph sm"><BookOpen size={14} /></span>
              <div className="skill-main">
                <div className="row" style={{ gap: 8 }}>
                  <b className="skill-name">{s.name}</b>
                  {s.linked && <span className="track-tag" title="Installed as a link, e.g. by npx skills">linked</span>}
                  {s.scripts.length > 0 && <span className="track-tag approval" title={s.scripts.join('\n')}>{s.scripts.length} script{s.scripts.length > 1 ? 's' : ''}</span>}
                </div>
                <div className="skill-desc" title={s.description}>{s.description || <span className="muted">No description.</span>}</div>
              </div>
              <div className="toolbar">
                <Action small kind={s.setup ? 'secondary' : 'ghost'} onRun={() => setUp(projectId, s.name)}><span title={SETUP_TIP} className="row" style={{ gap: 6 }}><Wand2 size={13} /> Set up</span></Action>
                <span className="divider" aria-hidden />
                <button className="tool-btn icon danger" data-tip="Remove" aria-label={`Remove ${s.name}`} onClick={() => setRemoving(s)}><Trash2 size={14} /></button>
              </div>
            </li>
          ))}
        </ul>
      )}

      {adding && <AddSkill projectId={projectId} personal={data.data?.personal ?? []} onClose={() => setAdding(false)} onDone={() => { setAdding(false); reload(); }} />}
      {removing && <RemoveSkill projectId={projectId} skill={removing} onClose={() => setRemoving(undefined)} onDone={() => { setRemoving(undefined); reload(); }} />}
    </div>
  );
}

function RemoveSkill({ projectId, skill, onClose, onDone }: { projectId: string; skill: Skill; onClose: () => void; onDone: () => void }) {
  const [commit, setCommit] = useState(true);
  const [err, setErr] = useState<string>();
  const [busy, setBusy] = useState(false);
  return (
    <Modal title={`Remove ${skill.name}`} onClose={onClose} footer={
      <>
        <span className="spacer" />
        <button className="btn" onClick={onClose}>Cancel</button>
        <button className="btn danger" disabled={busy} onClick={async () => {
          setBusy(true); setErr(undefined);
          try {
            const r = await api<Change>('DELETE', `/projects/${projectId}/skills/${skill.name}?commit=${commit}`);
            toast({ text: `Removed ${skill.name}${r.committed ? ' and committed' : ''}` });
            onDone();
          } catch (e) { setErr((e as Error).message); setBusy(false); }
        }}>{busy ? 'Removing…' : 'Remove'}</button>
      </>
    }>
      <p className="say" style={{ margin: 0 }}>
        Deletes <code>.claude/skills/{skill.name}</code>{skill.linked ? ', the folder it links to, and its entry in skills-lock.json' : ''}.
      </p>
      <label className="check"><input type="checkbox" checked={commit} onChange={(e) => setCommit(e.target.checked)} /> Commit the removal (only these files)</label>
      <ErrorNote error={err} />
    </Modal>
  );
}

function AddSkill({ projectId, personal, onClose, onDone }: { projectId: string; personal: Skill[]; onClose: () => void; onDone: () => void }) {
  const [source, setSource] = useState('');
  const [preview, setPreview] = useState<Preview>();
  const [chosen, setChosen] = useState<string[]>([]);
  const [open, setOpen] = useState<string>();
  const [replace, setReplace] = useState(false);
  const [commit, setCommit] = useState(true);
  const [busy, setBusy] = useState<'find' | 'install'>();
  const [err, setErr] = useState<string>();
  /** After installing: the installed skills, to offer setting them up. */
  const [done, setDone] = useState<{ names: string[]; committed: boolean }>();
  const input = useRef<HTMLInputElement>(null);

  const find = async (src = source) => {
    if (!src.trim() || busy) return;
    setBusy('find'); setErr(undefined); setPreview(undefined);
    try {
      const p = await api<Preview>('POST', `/projects/${projectId}/skills/preview`, { source: src });
      setPreview(p);
      setChosen(p.skills.length === 1 ? [p.skills[0].name] : []);
      setOpen(p.skills.length === 1 ? p.skills[0].name : undefined);
      setReplace(false);
    } catch (e) { setErr((e as Error).message); }
    setBusy(undefined);
  };

  const install = async () => {
    if (!preview || !chosen.length) return;
    setBusy('install'); setErr(undefined);
    try {
      const r = await api<Change>('POST', `/projects/${projectId}/skills/install`, { previewId: preview.id, names: chosen, replace, commit });
      toast({ text: `Installed ${r.names.join(', ')}${r.committed ? ' and committed' : ''}` });
      const needs = preview.skills.filter((s) => r.names.includes(s.name) && s.setup).map((s) => s.name);
      if (needs.length) { setDone({ names: needs, committed: r.committed }); setBusy(undefined); } else onDone();
    } catch (e) { setErr((e as Error).message); setBusy(undefined); }
  };

  const picked = preview?.skills.filter((s) => chosen.includes(s.name)) ?? [];
  const clash = picked.filter((s) => s.exists).map((s) => s.name);
  const scripts = picked.filter((s) => s.scripts.length);
  const toggle = (n: string) => setChosen((c) => (c.includes(n) ? c.filter((x) => x !== n) : [...c, n]));

  if (done) {
    return (
      <Modal title="Set it up?" onClose={onDone} footer={
        <>
          <span className="spacer" />
          <button className="btn" onClick={onDone}>Later</button>
          {done.names.map((n) => (
            <Action key={n} kind="primary" onRun={async () => { await setUp(projectId, n); onDone(); }}><Wand2 size={14} /> Set up {n}</Action>
          ))}
        </>
      }>
        <p className="say" style={{ margin: 0 }}>
          {done.names.join(', ')} {done.names.length === 1 ? 'has' : 'have'} a setup step: {done.names.length === 1 ? 'it works' : 'they work'} best once the project has the context files {done.names.length === 1 ? 'it reads' : 'they read'}.
        </p>
        <p className="hint" style={{ margin: 0 }}>
          Set up starts a short run: an agent prepares those files from your code, lists what it can't know as questions, and waits for your
          approval. Answer the questions with <b>Send back</b>; launching the run commits the files. You can also do this later from the Skills tab.
        </p>
        {!done.committed && <p className="note info" style={{ margin: 0 }}>The skill isn't committed yet; Set up will ask to commit it first.</p>}
      </Modal>
    );
  }

  return (
    <Modal wide title="Add a skill" onClose={() => !busy && onClose()} initialFocus={input} footer={
      <>
        {preview && <button className="btn ghost" disabled={!!busy} onClick={() => { setPreview(undefined); setErr(undefined); setTimeout(() => input.current?.focus(), 0); }}>Back</button>}
        <span className="spacer" />
        <button className="btn" disabled={!!busy} onClick={onClose}>Cancel</button>
        {preview && (
          <button className="btn light" disabled={!chosen.length || !!busy || (clash.length > 0 && !replace)} onClick={install}>
            <Download size={14} /> {busy === 'install' ? 'Installing…' : `Install ${chosen.length || ''} skill${chosen.length === 1 ? '' : 's'}`}
          </button>
        )}
      </>
    }>
      {!preview ? (
        <div className="stack">
          <label className="field">
            <span>Where is it?</span>
            <div className="row">
              <input ref={input} value={source} placeholder="pbakaus/impeccable, a GitHub link to a skill folder, or ~/path/to/skill" disabled={!!busy}
                onChange={(e) => setSource(e.target.value)} onKeyDown={(e) => { if (e.key === 'Enter') { e.preventDefault(); find(); } }} style={{ flex: 1 }} />
              <button className="btn light" disabled={!source.trim() || !!busy} onClick={() => find()}>{busy === 'find' ? 'Looking…' : 'Find skills'}</button>
            </div>
          </label>
          <p className="hint" style={{ margin: 0 }}>
            Shipyard downloads it with git (nothing in it is run), shows what's inside, and installs only what you pick.
          </p>
          {personal.length > 0 && (
            <div className="stack" style={{ gap: 6 }}>
              <span className="hint">From your personal skills (~/.claude/skills):</span>
              <div className="chips">
                {personal.map((p) => (
                  <button key={p.name} className="chip" title={p.description} disabled={!!busy}
                    onClick={() => { const s = `~/.claude/skills/${p.name}`; setSource(s); find(s); }}>{p.name}</button>
                ))}
              </div>
            </div>
          )}
          {busy === 'find' && <p className="muted" role="status">Downloading and looking for skills…</p>}
        </div>
      ) : (
        <div className="stack">
          <p className="say" style={{ margin: 0 }}>
            Found <b>{preview.skills.length}</b> skill{preview.skills.length === 1 ? '' : 's'} in <code>{preview.source}</code>. Pick what to install, and read it first: agents will follow these instructions.
          </p>
          <ul className="found-list">
            {preview.skills.map((s) => (
              <li key={s.name} className={chosen.includes(s.name) ? 'on' : ''}>
                <div className="found-head">
                  <label className="check" style={{ flex: 1, minWidth: 0 }}>
                    <input type="checkbox" checked={chosen.includes(s.name)} onChange={() => toggle(s.name)} />
                    <span className="skill-main">
                      <span className="row" style={{ gap: 8 }}>
                        <b className="skill-name">{s.name}</b>
                        {s.exists && <span className="track-tag changed">installed</span>}
                        {s.scripts.length > 0 && <span className="track-tag approval">{s.scripts.length} script{s.scripts.length > 1 ? 's' : ''}</span>}
                        <span className="muted small">{s.files.length} file{s.files.length === 1 ? '' : 's'}</span>
                      </span>
                      <span className="skill-desc">{s.description || 'No description.'}</span>
                    </span>
                  </label>
                  <button className="tool-btn" aria-expanded={open === s.name} onClick={() => setOpen(open === s.name ? undefined : s.name)}>
                    <FileCode2 size={14} /> SKILL.md <ChevronRight size={13} className={open === s.name ? 'rot' : ''} />
                  </button>
                </div>
                {open === s.name && (
                  <div className="found-body">
                    <pre className="code-block found-md">{s.skillMd}</pre>
                    {s.files.length > 1 && <details className="hint"><summary>All files</summary><pre className="code-block">{s.files.join('\n')}</pre></details>}
                  </div>
                )}
              </li>
            ))}
          </ul>
          {scripts.length > 0 && (
            <div className="note warn">
              {scripts.map((s) => s.name).join(', ')} include{scripts.length === 1 ? 's' : ''} scripts that agents may run with their Bash tool: {scripts.flatMap((s) => s.scripts.map((f) => `${s.name}/${f}`)).slice(0, 6).join(', ')}{scripts.reduce((n, s) => n + s.scripts.length, 0) > 6 ? ', …' : ''}. Install only what you trust.
            </div>
          )}
          {clash.length > 0 && (
            <label className="check"><input type="checkbox" checked={replace} onChange={(e) => setReplace(e.target.checked)} /> Replace the installed {clash.join(', ')}</label>
          )}
          <label className="check" title={COMMIT_HINT}>
            <input type="checkbox" checked={commit} onChange={(e) => setCommit(e.target.checked)} /> Commit to the project (only the skill's files)
          </label>
          {!commit && <p className="note info" style={{ margin: 0 }}>{COMMIT_HINT}</p>}
        </div>
      )}
      <ErrorNote error={err} />
    </Modal>
  );
}
