import { useEffect, useId, useRef, useState } from 'react';
import { AlertTriangle, Check, Download, Pencil, Plus, Sparkles, Trash2, X } from 'lucide-react';
import { api, ApiError, useFetch } from '../api.ts';
import type { SkillDetail, SkillDraft, SkillPreview, SkillSummary } from '../types.ts';
import { ErrorNote, Markdown, Modal, toast } from '../components.tsx';
import { agentLabel } from '../icons.tsx';
import { Menu } from '../Menu.tsx';
import { GroupSection } from './Library.tsx';

const NAME_RE = /^[a-z0-9][a-z0-9-]{1,59}$/;
const slug = (s: string) => s.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '');
/** SKILL.md without its `---` frontmatter: the editable instructions. */
export const skillBody = (md: string) => md.replace(/^---\r?\n[\s\S]*?\r?\n---\r?\n?/, '').replace(/^\n+/, '');
const msg = (e: unknown) => (e instanceof Error ? e.message : String(e));
const sourceTag = (s: SkillSummary) => (s.source ? 'Installed' : 'Yours');
const hostOf = (url: string) => url.replace(/^https?:\/\//, '').replace(/\.git$/, '');

/** Library > Skills: the global skills as a grid of cards, plus write / generate / install. */
export function SkillsEditor() {
  const list = useFetch<{ skills: SkillSummary[] }>('/library/skills');
  const [open, setOpen] = useState<{ name?: string; generate?: boolean } | null>(null);
  const [installing, setInstalling] = useState(false);
  const skills = list.data?.skills ?? [];
  const group = (title: string, items: SkillSummary[]) =>
    items.length > 0 && <GroupSection key={title} title={title} count={items.length}>{items.map((s) => <SkillCard key={s.name} skill={s} onOpen={() => setOpen({ name: s.name })} />)}</GroupSection>;

  return (
    <>
      <div className="row">
        <span className="spacer" />
        <Menu label="Add skill" triggerClass="btn light" trigger={<><Plus size={14} /> Add skill</>} entries={[
          { kind: 'item', label: 'Write', icon: <Pencil size={14} />, onSelect: () => setOpen({}) },
          { kind: 'item', label: 'Generate with AI', icon: <Sparkles size={14} />, onSelect: () => setOpen({ generate: true }) },
          { kind: 'item', label: 'Install from GitHub', icon: <Download size={14} />, onSelect: () => setInstalling(true) },
        ]} />
      </div>
      {list.error && !list.data ? (
        <div className="note bad row"><span>{list.error}</span><span className="spacer" /><button className="btn small" onClick={list.reload}>Retry</button></div>
      ) : !list.data ? <p className="hint">Loading…</p> : skills.length === 0 ? (
        <div className="def-card new empty-group">
          <b>No skills yet</b>
          <span className="hint">A skill teaches agents how to do something well: a release checklist, a design system.</span>
          <div className="row">
            <button className="btn light" onClick={() => setOpen({})}><Plus size={14} /> New skill</button>
            <button className="btn" onClick={() => setInstalling(true)}><Download size={14} /> Install from GitHub</button>
          </div>
        </div>
      ) : (
        <>
          {group('Yours', skills.filter((s) => !s.source))}
          {group('Installed', skills.filter((s) => !!s.source))}
        </>
      )}
      {open && (
        <SkillModal name={open.name} generate={open.generate} taken={skills.map((s) => s.name)} onClose={() => setOpen(null)}
          onSaved={(n) => { setOpen(null); list.reload(); toast({ text: `Saved ${n}` }); }}
          onDeleted={(n) => { setOpen(null); list.reload(); toast({ text: `Deleted ${n}` }); }} />
      )}
      {installing && (
        <InstallSkillModal onClose={() => setInstalling(false)}
          onInstalled={(names) => {
            setInstalling(false);
            list.reload();
            toast({
              text: `Installed ${names.join(', ')}`,
              action: { label: 'Undo', run: async () => {
                for (const n of names) {
                  try { await api('DELETE', `/library/skills/${n}`); }
                  catch (e) { toast({ text: e instanceof ApiError && e.code === 'CONFLICT' ? e.message : `Couldn't remove ${n}: ${msg(e)}` }); }
                }
                list.reload();
              } },
            });
          }} />
      )}
    </>
  );
}

export function SkillCard({ skill, onOpen }: { skill: SkillSummary; onOpen: () => void }) {
  const n = skill.attachedTo.length;
  return (
    <div className="def-card" role="button" tabIndex={0} aria-label={`Edit ${skill.name}`} onClick={onOpen}
      onKeyDown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); onOpen(); } }}>
      <div className="def-card-top">
        <Sparkles size={20} aria-hidden />
        <span className="spacer" />
        <span className={`def-source ${skill.source ? 'project' : 'global'}`}>{sourceTag(skill)}</span>
      </div>
      <b className="def-card-name">{skill.name}</b>
      <span className="def-card-desc">{skill.description || 'No description.'}</span>
      <span className="def-card-meta">{skill.source ? `${hostOf(skill.source)} · ` : ''}{n ? `In use by ${n} ${n === 1 ? 'agent' : 'agents'}` : 'Not used yet'}</span>
    </div>
  );
}

function SkillModal({ name, generate, taken, onClose, onSaved, onDeleted }: {
  name?: string; generate?: boolean; taken: string[]; onClose: () => void; onSaved: (n: string) => void; onDeleted: (n: string) => void;
}) {
  const detail = useFetch<SkillDetail>(name ? `/library/skills/${name}` : null);
  const [mode, setMode] = useState<'write' | 'generate'>(generate ? 'generate' : 'write');
  const [draft, setDraft] = useState<SkillDraft>();
  const [dirtyFlag, setDirty] = useState(false);
  const [discard, setDiscard] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const close = () => (dirtyFlag ? setDiscard(true) : onClose());
  const current = detail.data;

  return (
    <>
      <Modal wide className="soft" title={name ? name : 'New skill'} onClose={close}>
        {name && detail.error && !current ? (
          <div className="note bad row"><span>{detail.error}</span><span className="spacer" /><button className="btn small" onClick={detail.reload}>Retry</button></div>
        ) : name && !current ? <p className="hint">Loading…</p> : mode === 'generate' ? (
          <GeneratePanel onBack={() => setMode('write')} onDraft={(d) => { setDraft(d); setMode('write'); }} onCancel={close} />
        ) : (
          <SkillForm key={draft?.name ?? name ?? 'new'} detail={current} draft={draft} taken={taken} onGenerate={name ? undefined : () => setMode('generate')}
            onDirty={setDirty} onCancel={close} onSaved={onSaved} onDelete={name ? () => setDeleting(true) : undefined} />
        )}
      </Modal>
      {discard && (
        <Modal title="Discard changes?" className="soft compact" onClose={() => setDiscard(false)} footer={
          <>
            <button className="btn" autoFocus onClick={() => setDiscard(false)}>Keep editing</button>
            <button className="btn danger" onClick={onClose}>Discard</button>
          </>
        }><p>Your unsaved changes to this skill will be lost.</p></Modal>
      )}
      {deleting && name && <DeleteSkillModal name={name} agents={current?.attachedTo ?? []} onClose={() => setDeleting(false)} onDeleted={() => onDeleted(name)} />}
    </>
  );
}

function SkillForm({ detail, draft, taken, onGenerate, onDirty, onCancel, onSaved, onDelete }: {
  detail?: SkillDetail; draft?: SkillDraft; taken: string[]; onGenerate?: () => void;
  onDirty: (d: boolean) => void; onCancel: () => void; onSaved: (n: string) => void; onDelete?: () => void;
}) {
  const id = useId();
  const saved = !!detail;
  const [name, setName] = useState(detail?.name ?? draft?.name ?? '');
  const [description, setDescription] = useState(detail?.description ?? draft?.description ?? '');
  const [body, setBody] = useState(detail ? skillBody(detail.skillMd) : draft?.body ?? '');
  const [touched, setTouched] = useState<Record<string, boolean>>({});
  const [submitted, setSubmitted] = useState(false);
  const [busy, setBusy] = useState(false);
  const [serverError, setServerError] = useState<string>();
  const first = useRef(JSON.stringify([name, description, body]));
  const form = useRef<HTMLFormElement>(null);
  const dirty = draft ? true : JSON.stringify([name, description, body]) !== first.current;
  useEffect(() => onDirty(dirty), [dirty]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => { if (!saved) form.current?.querySelector<HTMLElement>('input')?.focus(); }, []); // eslint-disable-line react-hooks/exhaustive-deps

  const t = name.trim();
  const errors = {
    name: !t ? 'Name is required'
      : !NAME_RE.test(t) ? 'Skill names use lowercase letters, numbers and dashes (e.g. release-checklist)'
      : !saved && taken.includes(t) ? `A skill named “${t}” already exists` : undefined,
    description: !description.trim() ? 'Add what the skill should teach so agents know when to use it' : undefined,
    body: !body.trim() ? 'Add instructions for the skill' : undefined,
  };
  const shown = (k: keyof typeof errors) => (touched[k] || submitted ? errors[k] : undefined);
  const touch = (k: string) => setTouched((s) => ({ ...s, [k]: true }));
  const count = Object.values(errors).filter(Boolean).length;
  const suggestion = slug(name);
  const err = (k: keyof typeof errors) => shown(k) ? { 'aria-invalid': true as const, 'aria-describedby': `${id}-${k}-err` } : {};
  const Err = ({ k }: { k: keyof typeof errors }) => shown(k) ? <small id={`${id}-${k}-err`} className="field-error">{shown(k)}</small> : null;

  const save = async (e: React.FormEvent) => {
    e.preventDefault();
    setSubmitted(true);
    setServerError(undefined);
    if (count) { setTimeout(() => form.current?.querySelector<HTMLElement>('[aria-invalid="true"]')?.focus(), 0); return; }
    setBusy(true);
    try {
      if (saved) await api('PUT', `/library/skills/${detail!.name}`, { description: description.trim(), body });
      else await api('POST', '/library/skills', { name: t, description: description.trim(), body });
      onDirty(false);
      onSaved(saved ? detail!.name : t);
    } catch (e2) { setServerError(msg(e2)); setBusy(false); }
  };

  return (
    <form ref={form} className="stack" onSubmit={save} noValidate>
      {onGenerate && (
        <div className="row"><button type="button" className="btn" onClick={onGenerate}><Sparkles size={14} aria-hidden /> Generate with AI</button></div>
      )}
      <fieldset className="group">
        <legend>Basics</legend>
        <div className="field">
          <label htmlFor={`${id}-name`}><span>Name</span></label>
          <input id={`${id}-name`} value={name} readOnly={saved} autoComplete="off" placeholder="release-checklist"
            onChange={(e) => setName(e.target.value)} onBlur={() => touch('name')} {...err('name')} />
          <Err k="name" />
          {shown('name') && suggestion && suggestion !== t && !saved && (
            <span><button type="button" className="btn small" onClick={() => setName(suggestion)}>Use “{suggestion}”</button></span>
          )}
        </div>
        <div className="field">
          <label htmlFor={`${id}-desc`}><span>When to use it</span></label>
          <input id={`${id}-desc`} value={description} placeholder="How we release: version, changelog, tag. Use for any release."
            onChange={(e) => setDescription(e.target.value)} onBlur={() => touch('description')} {...err('description')} />
          <Err k="description" />
        </div>
        {detail && (
          detail.attachedTo.length
            ? <div className="chips" aria-label="Used by"><span className="hint">Used by:</span>{detail.attachedTo.map((a) => <span key={a} className="chip static">{agentLabel(a)}</span>)}</div>
            : <p className="hint">Not used by any agent yet.</p>
        )}
        {detail?.source && <p className="hint">Installed from {detail.source}</p>}
      </fieldset>
      <fieldset className="group">
        <legend>Instructions</legend>
        <div className="field">
          <label htmlFor={`${id}-body`}><span>Instructions</span></label>
          <textarea id={`${id}-body`} className="code prompt" rows={20} value={body} spellCheck={false} placeholder="Steps, conventions, how to check, common mistakes."
            onChange={(e) => setBody(e.target.value)} onBlur={() => touch('body')} {...err('body')} />
          <div className="row"><Err k="body" /><span className="spacer" /><span className="hint">{body.length.toLocaleString()} chars</span></div>
        </div>
      </fieldset>
      <ErrorNote error={serverError} />
      <div className="form-foot">
        {onDelete && <button type="button" className="btn danger" onClick={onDelete}><Trash2 size={14} aria-hidden /> Delete skill</button>}
        {submitted && count > 0 && <span role="alert" className="field-error">Fix {count} {count === 1 ? 'field' : 'fields'} to save</span>}
        <span className="spacer" />
        <button type="button" className="btn" onClick={onCancel}>Cancel</button>
        <button type="submit" className="btn light" disabled={busy}>{busy ? 'Saving…' : 'Save'}</button>
      </div>
    </form>
  );
}

function GeneratePanel({ onBack, onDraft, onCancel }: { onBack: () => void; onDraft: (d: SkillDraft) => void; onCancel: () => void }) {
  const [text, setText] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const run = async () => {
    setBusy(true);
    setError(undefined);
    try { onDraft(await api<SkillDraft>('POST', '/library/skills/generate', { description: text.trim() })); }
    catch (e) { setError(msg(e)); setBusy(false); }
  };
  return (
    <div className="stack">
      <div className="field">
        <label htmlFor="skill-gen"><span>Describe what the skill should teach</span></label>
        <textarea id="skill-gen" rows={6} autoFocus value={text} disabled={busy} onChange={(e) => setText(e.target.value)}
          placeholder="Our release checklist: bump the version, update the changelog, tag, and publish." />
      </div>
      <p className="hint">Uses the chat model and costs one model call. Nothing is saved until you press Save on the draft.{busy && ' Usually under a minute.'}</p>
      {error && <div className="note bad" role="alert">{error}</div>}
      <div className="form-foot">
        <button type="button" className="btn ghost" onClick={onBack}>Write it myself</button>
        <span className="spacer" />
        <button type="button" className="btn" onClick={onCancel}>Cancel</button>
        <button type="button" className="btn light" disabled={busy || !text.trim()} onClick={() => void run()}>
          {busy ? 'Writing…' : error ? 'Retry' : 'Generate'}
        </button>
      </div>
    </div>
  );
}

function DeleteSkillModal({ name, agents, onClose, onDeleted }: { name: string; agents: string[]; onClose: () => void; onDeleted: () => void }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const cancel = useRef<HTMLButtonElement>(null);
  const run = async () => {
    setBusy(true);
    try { await api('DELETE', `/library/skills/${name}?force=true`); onDeleted(); }
    catch (e) { setError(msg(e)); setBusy(false); }
  };
  return (
    <Modal title="Delete skill?" className="soft compact" onClose={onClose} initialFocus={cancel} footer={
      <>
        <button ref={cancel} type="button" className="btn" onClick={onClose}>Cancel</button>
        <button type="button" className="btn danger" disabled={busy} onClick={() => void run()}>{busy ? 'Deleting…' : 'Delete skill'}</button>
      </>
    }>
      <p>{agents.length
        ? `“${name}” will be removed. It's used by ${agents.length} ${agents.length === 1 ? 'agent' : 'agents'} (${agents.join(', ')}); they will lose it and keep working without it.`
        : `“${name}” will be removed. Nothing uses it.`}</p>
      {error && <div className="note bad" role="alert">{error}</div>}
    </Modal>
  );
}

/** Two steps in one modal: look up a GitHub source (the only call that fetches), then install the ones you tick. */
export function InstallSkillModal({ onClose, onInstalled }: { onClose: () => void; onInstalled: (names: string[]) => void }) {
  const [url, setUrl] = useState('');
  const [preview, setPreview] = useState<SkillPreview>();
  const [picked, setPicked] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const input = useRef<HTMLInputElement>(null);

  const look = async () => {
    if (!url.trim() || busy) return;
    setBusy(true);
    setError(undefined);
    try {
      const p = await api<SkillPreview>('POST', '/library/skills/preview', { source: url.trim() });
      if (!p.skills.length) setError('No skills found there.');
      else { setPreview(p); setPicked(p.skills.filter((s) => !s.exists).map((s) => s.name)); }
    } catch (e) { setError(msg(e)); }
    setBusy(false);
  };
  const install = async () => {
    if (!preview) return;
    setBusy(true);
    setError(undefined);
    try {
      const r = await api<{ installed: string[] }>('POST', '/library/skills/install', { previewId: preview.id, names: picked, replace: false });
      onInstalled(r.installed);
    } catch (e) { setError(msg(e)); setBusy(false); }
  };
  const toggle = (n: string) => setPicked((c) => (c.includes(n) ? c.filter((x) => x !== n) : [...c, n]));

  return (
    <Modal wide title="Install from GitHub" className="soft" onClose={onClose} initialFocus={input} footer={
      <>
        {preview && <button className="btn ghost" disabled={busy} onClick={() => { setPreview(undefined); setError(undefined); }}>Back</button>}
        <button className="btn" onClick={onClose}>Cancel</button>
        {preview
          ? <button className="btn light" disabled={busy || picked.length === 0} onClick={() => void install()}>{busy ? 'Installing…' : `Install ${picked.length} ${picked.length === 1 ? 'skill' : 'skills'}`}</button>
          : <button className="btn light" disabled={busy || !url.trim()} onClick={() => void look()}>{busy ? 'Fetching…' : 'Preview'}</button>}
      </>
    }>
      {!preview ? (
        <div className="stack">
          <label className="field">
            <span>GitHub URL</span>
            <input ref={input} className="mono" value={url} disabled={busy} placeholder="https://github.com/owner/repo" autoComplete="off"
              onChange={(e) => setUrl(e.target.value)} onKeyDown={(e) => { if (e.key === 'Enter') { e.preventDefault(); void look(); } }} />
          </label>
          <p className="hint">Nothing is installed until you confirm.</p>
        </div>
      ) : (
        <div className="stack">
          <p className="hint">From {preview.resolved}{preview.sha ? ` at ${preview.sha.slice(0, 7)}` : ''}</p>
          <p className="note warn">Skills are instructions your agents will follow. Read them before you install.</p>
          {preview.skills.map((s) => (
            <div key={s.name} className="ac-box">
              <label className="row">
                <input type="checkbox" checked={picked.includes(s.name)} disabled={s.exists || busy} onChange={() => toggle(s.name)} />
                <b>{s.name}</b>
                <span className="muted guide-desc">{s.description}</span>
                {s.exists && <span className="hint">Already in your library</span>}
              </label>
              {s.scripts.length > 0 && (
                <span className="chip static"><AlertTriangle size={12} aria-hidden /> Has scripts: {s.scripts.join(', ')}</span>
              )}
              <details className="ac-box guide">
                <summary>Show instructions</summary>
                <div className="brief"><Markdown source={skillBody(s.skillMd)} /></div>
              </details>
            </div>
          ))}
        </div>
      )}
      {error && <div className="note bad" role="alert">{error}</div>}
    </Modal>
  );
}

/** Agent editor: toggle chips for every library skill; attached ones first. Unknown (deleted) skills stay, flagged. */
export function SkillPicker({ value, onChange, skills, loaded }: {
  value: string[]; onChange: (v: string[]) => void; skills: SkillSummary[]; loaded: boolean;
}) {
  const [q, setQ] = useState('');
  const known = new Set(skills.map((s) => s.name));
  const missing = value.filter((n) => loaded && !known.has(n));
  const sorted = [...skills].sort((a, b) => Number(value.includes(b.name)) - Number(value.includes(a.name)) || a.name.localeCompare(b.name));
  const shown = sorted.filter((s) => !q.trim() || `${s.name} ${s.description}`.toLowerCase().includes(q.trim().toLowerCase()));
  const toggle = (n: string) => onChange(value.includes(n) ? value.filter((x) => x !== n) : [...value, n]);
  return (
    <fieldset className="group">
      <legend>Skills · {value.length} of {skills.length + missing.length}</legend>
      {loaded && skills.length === 0 && missing.length === 0 && (
        <p className="hint">No skills yet. Create one in <a href="/library?tab=skills">Library &gt; Skills</a>.</p>
      )}
      {skills.length > 12 && <input aria-label="Search skills" placeholder="Search skills" value={q} onChange={(e) => setQ(e.target.value)} />}
      <div className="chips" role="group" aria-label="Skills">
        {shown.map((s) => (
          <button key={s.name} type="button" title={s.description} className={`chip ${value.includes(s.name) ? 'on' : ''}`} aria-pressed={value.includes(s.name)} onClick={() => toggle(s.name)}>
            {value.includes(s.name) && <Check size={12} aria-hidden />}{s.name}
          </button>
        ))}
        {missing.map((n) => (
          <span key={n} className="chip on" title="This skill no longer exists">
            <AlertTriangle size={12} aria-hidden />{n} <span className="muted">not in library</span>
            <button type="button" className="x" aria-label={`Remove skill ${n}`} onClick={() => toggle(n)}><X size={12} /></button>
          </span>
        ))}
      </div>
    </fieldset>
  );
}
