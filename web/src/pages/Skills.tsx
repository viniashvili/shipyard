import { useEffect, useRef, useState } from 'react';
import { BookOpen, Check, ChevronRight, Download, FileCode2, Loader2, Plus, Trash2, Wand2 } from 'lucide-react';
import { ApiError, api, useFetch, type Library } from '../api.ts';
import { Chev, Action, DryDock, ErrorNote, Modal, toast } from '../components.tsx';

interface Skill { name: string; description: string; linked: boolean; scripts: string[]; setup: boolean }
interface Found { name: string; description: string; skillMd: string; files: string[]; scripts: string[]; exists: boolean; setup: boolean }
interface Preview { id: string; source: string; skills: Found[] }
interface Change { names: string[]; committed: boolean }

const COMMIT_HINT = 'Runs work on a copy of your last commit, so a skill that isn\'t committed won\'t reach the agents.';

interface Question { id: string; question: string; help: string; suggestion: string; options: string[] }
interface Plan { setupId: string; needsSetup: boolean; summary: string; files: { path: string; purpose: string }[]; questions: Question[] }
interface ChangedFile { path: string; status: string; diff: string }

const SETUP_TIP = 'Prepare what this skill needs in the project (for example context files): a few questions, then review and save.';

/** Claude Code skills installed in the project (.claude/skills): list, add from a repo or folder, remove. */
export function SkillsPage({ projectId }: { projectId: string }) {
  const data = useFetch<{ skills: Skill[]; personal: Skill[]; setUp: string[] }>(`/projects/${projectId}/skills`);
  const lib = useFetch<Library>(`/library?project=${projectId}`);
  const [adding, setAdding] = useState(false);
  const [removing, setRemoving] = useState<Skill>();
  const [settingUp, setSettingUp] = useState<string>();
  const done = new Set(data.data?.setUp ?? []);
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
                  {done.has(s.name) && <span className="track-tag new" title="Set up in this project"><Check size={10} /> set up</span>}
                </div>
                <div className="skill-desc" title={s.description}>{s.description || <span className="muted">No description.</span>}</div>
              </div>
              <div className="toolbar">
                <button className={`tool-btn${s.setup && !done.has(s.name) ? ' hot' : ''}`} title={SETUP_TIP} onClick={() => setSettingUp(s.name)}>
                  <Wand2 size={13} /> {done.has(s.name) ? 'Set up again' : 'Set up'}
                </button>
                <span className="divider" aria-hidden />
                <button className="tool-btn icon danger" data-tip="Remove" aria-label={`Remove ${s.name}`} onClick={() => setRemoving(s)}><Trash2 size={14} /></button>
              </div>
            </li>
          ))}
        </ul>
      )}

      {adding && <AddSkill projectId={projectId} personal={data.data?.personal ?? []} onClose={() => setAdding(false)} onDone={() => { setAdding(false); reload(); }}
        onSetUp={(n) => { setAdding(false); reload(); setSettingUp(n); }} />}
      {settingUp && <SetupDialog projectId={projectId} skill={settingUp} onClose={() => { setSettingUp(undefined); reload(); }} />}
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

function AddSkill({ projectId, personal, onClose, onDone, onSetUp }: { projectId: string; personal: Skill[]; onClose: () => void; onDone: () => void; onSetUp: (name: string) => void }) {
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
            <button key={n} className="btn light" onClick={() => onSetUp(n)}><Wand2 size={14} /> Set up {n}</button>
          ))}
        </>
      }>
        <p className="say" style={{ margin: 0 }}>
          {done.names.join(', ')} {done.names.length === 1 ? 'has' : 'have'} a setup step: {done.names.length === 1 ? 'it works' : 'they work'} best once the project has the context files {done.names.length === 1 ? 'it reads' : 'they read'}.
        </p>
        <p className="hint" style={{ margin: 0 }}>
          Set up reads your project, asks a few questions with suggested answers, then shows the files for you to save. You can also do it later from the Skills tab.
        </p>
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
                    {s.files.length > 1 && <details className="hint"><summary><Chev /> All files</summary><pre className="code-block">{s.files.join('\n')}</pre></details>}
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

type Phase = 'reading' | 'commit' | 'questions' | 'none' | 'writing' | 'review' | 'saving';

/** Setting up a skill: the agent reads the project, you answer a few questions (prefilled), review the files, save. */
function SetupDialog({ projectId, skill, onClose }: { projectId: string; skill: string; onClose: () => void }) {
  const [phase, setPhase] = useState<Phase>('reading');
  const [plan, setPlan] = useState<Plan>();
  const [answers, setAnswers] = useState<Record<string, string>>({});
  const [review, setReview] = useState<{ summary: string; files: ChangedFile[] }>();
  const [open, setOpen] = useState<string>();
  const [err, setErr] = useState<string>();
  const [since, setSince] = useState(Date.now());
  const [, tick] = useState(0);
  const abort = useRef<AbortController | null>(null);
  const sid = useRef<string | undefined>(undefined);
  const busy = phase === 'reading' || phase === 'writing' || phase === 'saving';

  useEffect(() => {
    if (!busy) return;
    const t = setInterval(() => tick((x) => x + 1), 1000);
    return () => clearInterval(t);
  }, [busy]);

  const call = async <T,>(method: string, path: string, body?: unknown) => {
    const ctl = new AbortController();
    abort.current = ctl;
    return api<T>(method, path, body, ctl.signal);
  };

  const begin = async (commitSkill: boolean) => {
    setPhase('reading'); setErr(undefined); setSince(Date.now());
    try {
      const p = await call<Plan>('POST', `/projects/${projectId}/skills/${skill}/setup`, { commitSkill });
      sid.current = p.setupId;
      setPlan(p);
      setAnswers(Object.fromEntries(p.questions.map((q) => [q.id, q.suggestion])));
      setPhase(p.needsSetup ? 'questions' : 'none');
    } catch (e) {
      if ((e as Error).name === 'AbortError') return;
      if (e instanceof ApiError && e.code === 'NOT_COMMITTED') { setPhase('commit'); return; }
      setErr((e as Error).message); setPhase('none');
    }
  };
  useEffect(() => { begin(false); return () => abort.current?.abort(); }, []); // eslint-disable-line react-hooks/exhaustive-deps

  const write = async () => {
    if (!sid.current) return;
    setPhase('writing'); setErr(undefined); setSince(Date.now());
    try {
      const r = await call<{ summary: string; files: ChangedFile[] }>('POST', `/skill-setups/${sid.current}/write`, { answers });
      setReview(r);
      setOpen(r.files[0]?.path);
      setPhase('review');
    } catch (e) {
      if ((e as Error).name === 'AbortError') return;
      setErr((e as Error).message); setPhase('questions');
    }
  };

  const save = async (overwrite = false) => {
    if (!sid.current) return;
    setPhase('saving'); setErr(undefined);
    try {
      const r = await api<{ paths: string[]; committed: boolean }>('POST', `/skill-setups/${sid.current}/save`, { overwrite });
      sid.current = undefined;
      toast({ text: `Set up ${skill}: ${r.committed ? 'committed' : 'saved'} ${r.paths.join(', ')}` });
      onClose();
    } catch (e) {
      if (e instanceof ApiError && e.code === 'CONFLICT' && window.confirm(`${e.message}. Replace them?`)) { await save(true); return; }
      setErr((e as Error).message); setPhase('review');
    }
  };

  const close = () => {
    abort.current?.abort();
    if (sid.current) api('DELETE', `/skill-setups/${sid.current}`).catch(() => {});
    onClose();
  };

  const secs = Math.round((Date.now() - since) / 1000);
  const files = plan?.files.map((f) => f.path).join(', ');
  const footer = phase === 'questions' ? (
    <>
      <span className="hint">Suggested answers come from your project; change only what's wrong.</span>
      <span className="spacer" />
      <button className="btn" onClick={close}>Cancel</button>
      <button className="btn light" onClick={write}>Write {plan?.files.length === 1 ? 'the file' : 'the files'} <ChevronRight size={14} /></button>
    </>
  ) : phase === 'review' ? (
    <>
      <button className="btn ghost" onClick={() => setPhase('questions')}>Back to answers</button>
      <span className="spacer" />
      <button className="btn" onClick={close}>Cancel</button>
      <button className="btn light" onClick={() => save()}><Check size={14} /> Save to project</button>
    </>
  ) : phase === 'commit' ? (
    <>
      <span className="spacer" />
      <button className="btn" onClick={close}>Cancel</button>
      <button className="btn light" onClick={() => begin(true)}>Commit it and continue</button>
    </>
  ) : phase === 'none' ? (
    <><span className="spacer" /><button className="btn light" onClick={close}>Close</button></>
  ) : (
    <><span className="spacer" /><button className="btn" onClick={close}>Cancel</button></>
  );

  return (
    <Modal wide title={`Set up ${skill}`} onClose={close} footer={footer}>
      <ol className="setup-steps" aria-label="Steps">
        {(['Read the project', 'Your answers', 'Review and save'] as const).map((label, i) => {
          const at = phase === 'reading' || phase === 'commit' ? 0 : phase === 'questions' || phase === 'writing' || phase === 'none' ? 1 : 2;
          return <li key={label} className={i < at ? 'done' : i === at ? 'now' : ''}>{i < at ? <Check size={12} /> : <span>{i + 1}</span>}{label}</li>;
        })}
      </ol>

      {phase === 'reading' && (
        <p className="say row" role="status" style={{ gap: 8, margin: 0 }}><Loader2 size={15} className="spin" /> Reading {skill} and your project… {secs}s <span className="muted">(usually about a minute)</span></p>
      )}
      {phase === 'commit' && (
        <p className="say" style={{ margin: 0 }}>{skill} isn't committed, so the agent can't see it. Commit just the skill's files and continue?</p>
      )}
      {phase === 'none' && !err && (
        <p className="say" style={{ margin: 0 }}><b>{skill}</b> doesn't need any setup in this project. {plan?.summary}</p>
      )}
      {(phase === 'questions' || phase === 'writing') && plan && (
        <div className="stack">
          <p className="say" style={{ margin: 0 }}>{plan.summary}</p>
          {plan.questions.length === 0 && <p className="hint" style={{ margin: 0 }}>No questions: everything could be worked out from the project.</p>}
          <fieldset className="setup-form" disabled={phase === 'writing'}>
            {plan.questions.map((q) => (
              <div key={q.id} className="field">
                <label htmlFor={`sq-${q.id}`}><span>{q.question}</span></label>
                {q.help && <small className="hint">{q.help}</small>}
                {q.options.length > 0 ? (
                  <div className="chips" role="radiogroup" aria-label={q.question}>
                    {[...new Set([...q.options, ...(q.options.includes(answers[q.id]) ? [] : [answers[q.id]])])].filter(Boolean).map((o) => (
                      <button key={o} type="button" role="radio" aria-checked={answers[q.id] === o} className={`chip${answers[q.id] === o ? ' on' : ''}`}
                        onClick={() => setAnswers({ ...answers, [q.id]: o })}>{o}</button>
                    ))}
                  </div>
                ) : (
                  <textarea id={`sq-${q.id}`} rows={Math.min(4, Math.max(1, Math.ceil((answers[q.id] ?? '').length / 90)))} value={answers[q.id] ?? ''}
                    onChange={(e) => setAnswers({ ...answers, [q.id]: e.target.value })} />
                )}
              </div>
            ))}
          </fieldset>
          {phase === 'writing' && <p className="say row" role="status" style={{ gap: 8, margin: 0 }}><Loader2 size={15} className="spin" /> Writing {files}… {secs}s</p>}
        </div>
      )}
      {(phase === 'review' || phase === 'saving') && review && (
        <div className="stack">
          <p className="say" style={{ margin: 0 }}>{review.summary}</p>
          <ul className="found-list">
            {review.files.map((f) => (
              <li key={f.path} className="on">
                <div className="found-head">
                  <span className={`track-tag ${f.status === 'A' ? 'new' : 'changed'}`}>{f.status === 'A' ? 'new' : f.status === 'D' ? 'deleted' : 'changed'}</span>
                  <b className="skill-name" style={{ flex: 1 }}>{f.path}</b>
                  <button className="tool-btn" aria-expanded={open === f.path} onClick={() => setOpen(open === f.path ? undefined : f.path)}>
                    {open === f.path ? 'Hide' : 'Show'} <ChevronRight size={13} className={open === f.path ? 'rot' : ''} />
                  </button>
                </div>
                {open === f.path && (
                  <pre className="code-block found-md diff-pre">
                    {f.diff.split('\n').filter((l) => !/^(diff --git|index |--- |\+\+\+ |new file mode)/.test(l)).map((l, i) => (
                      <span key={i} className={l.startsWith('+') ? 'add' : l.startsWith('-') ? 'del' : l.startsWith('@@') ? 'hunk' : ''}>{l}{'\n'}</span>
                    ))}
                  </pre>
                )}
              </li>
            ))}
          </ul>
          <p className="hint" style={{ margin: 0 }}>Saving copies {review.files.length === 1 ? 'this file' : 'these files'} into your project and commits just {review.files.length === 1 ? 'it' : 'them'}.</p>
          {phase === 'saving' && <p className="say row" role="status" style={{ gap: 8, margin: 0 }}><Loader2 size={15} className="spin" /> Saving…</p>}
        </div>
      )}
      <ErrorNote error={err} />
    </Modal>
  );
}
