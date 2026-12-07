import { useEffect, useId, useMemo, useRef, useState } from 'react';
import { Check, Library as LibraryIcon, Plus, Workflow, X } from 'lucide-react';
import { api, useFetch, type AgentDef, type Library, type WorkflowDef } from '../api.ts';
import { Action, Badge, ErrorNote, Tabs } from '../components.tsx';
import { AgentIcon } from '../icons.tsx';
import { Topbar } from '../App.tsx';
import { CUSTOM, defaultEffortLabel, resolveModel, EFFORT_LEVELS, type Effort, MODELS, effortsFor, modelInfo, modelLabel } from '../models.ts';

export function LibraryPage() {
  const [tab, setTab] = useState<'agents' | 'workflows'>('agents');
  return (
    <>
      <Topbar
        icon={<LibraryIcon size={17} className="muted" />}
        title="Library"
        sub="shared by every project"
        actions={<Tabs value={tab} onChange={setTab} tabs={[['agents', 'Agents'], ['workflows', 'Workflows']]} />}
      />
      <div className="scroll">
        <div className="page">
          <p className="hint">
            Built-ins ship with the app. Anything you save here joins the catalog every project can add from; a project can override it by name in its own tabs.
          </p>
          <LibraryEditor kind={tab} />
        </div>
      </div>
    </>
  );
}

type Layer = 'global' | 'project';
const TOOLS = ['Read', 'Glob', 'Grep', 'Write', 'Edit', 'Bash', 'WebSearch', 'WebFetch', 'NotebookEdit'];
const PRESETS: [string, string[]][] = [
  ['Read-only', ['Read', 'Glob', 'Grep']],
  ['Standard', ['Read', 'Glob', 'Grep', 'Write', 'Edit', 'Bash']],
  ['All', TOOLS],
];
const NAME_RE = /^[a-z0-9][a-z0-9-]*$/;
export const slugify = (s: string) => s.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '');

/** The global Library page: layered library (built-in, global) as a split list + editor. */
export function LibraryEditor({ kind }: { kind: 'agents' | 'workflows' }) {
  const lib = useFetch<Library>('/library', [kind]);
  const [selected, setSelected] = useState<string | null>(null);
  const items: (AgentDef | WorkflowDef)[] = kind === 'agents' ? lib.data?.agents ?? [] : lib.data?.workflows ?? [];
  const current = items.find((i) => i.name === selected);

  useEffect(() => {
    if (selected === null && items.length) setSelected(items[0].name);
  }, [items, selected]);

  return (
    <div className="split">
      <div className="card list-card">
        <div className="row">
          <h2>{kind === 'agents' ? 'Agents' : 'Workflows'}</h2>
          <span className="spacer" />
          <button className="btn small" onClick={() => setSelected('')}><Plus size={13} /> New</button>
        </div>
        <ul className="pick-list">
          {items.map((i) => (
            <li key={i.name}>
              <button className={selected === i.name ? 'pick active' : 'pick'} onClick={() => setSelected(i.name)}>
                {kind === 'agents' ? <AgentIcon name={i.name} /> : <span className="agent-ico" style={{ background: 'var(--accent-soft)', color: 'var(--run)' }}><Workflow size={13} /></span>}
                <span className="pick-name">{i.name}</span>
                <Badge value={i.source} />
                <span className="pick-desc">{i.description}</span>
              </button>
            </li>
          ))}
        </ul>
        {lib.error && <div className="note bad">{lib.error}</div>}
        {lib.data?.errors.length ? (
          <div className="note bad">
            {lib.data.errors.map((e) => <div key={e.path}><b>{e.path}</b>: {e.error}</div>)}
          </div>
        ) : null}
      </div>
      <div className="card editor-card">
        {selected === null ? (
          <p className="muted">Select an item.</p>
        ) : kind === 'agents' ? (
          <AgentForm key={`${selected}-${current?.source}`} agent={current as AgentDef | undefined}
            onSaved={(name) => { setSelected(name); lib.reload(); }} onDeleted={() => { setSelected(null); lib.reload(); }} />
        ) : (
          <WorkflowForm key={`${selected}-${current?.source}`} workflow={current as WorkflowDef | undefined}
            onSaved={(name) => { setSelected(name); lib.reload(); }} onDeleted={() => { setSelected(null); lib.reload(); }} />
        )}
      </div>
    </div>
  );
}

function SourceLine({ item }: { item: AgentDef | WorkflowDef }) {
  return (
    <p className="hint">
      Defined in <Badge value={item.source} /> <span className="mono">{item.path}</span>
      {item.overrides.length > 0 && <> · overrides {item.overrides.join(', ')}</>}
    </p>
  );
}

function ModelField({ model, custom, onChange, error, onBlur }: { model: string; custom: boolean; onChange: (model: string, custom: boolean) => void; error?: string; onBlur?: () => void }) {
  const input = useRef<HTMLInputElement>(null);
  const info = custom ? undefined : modelInfo(model);
  const option = (m: (typeof MODELS)[number]) => <option key={m.id} value={m.id}>{`${m.label} — ${m.id} — ${m.hint}`}</option>;
  return (
    <label className="field">
      <span>Model</span>
      <select
        value={custom ? CUSTOM : resolveModel(model)}
        aria-describedby="model-hint"
        onChange={(e) => {
          if (e.target.value === CUSTOM) { onChange(model, true); setTimeout(() => input.current?.focus(), 0); }
          else onChange(e.target.value, false);
        }}
      >
        {MODELS.map(option)}
        <option value={CUSTOM}>Custom…</option>
      </select>
      {custom && (
        <input ref={input} className="mono" aria-label="Custom model id" placeholder="claude-opus-4-1" value={model} onChange={(e) => onChange(e.target.value, true)}
          onBlur={onBlur} aria-invalid={error ? true : undefined} aria-describedby={error ? 'model-err' : undefined} />
      )}
      {error && <small id="model-err" className="field-error">{error}</small>}
      <small id="model-hint" className="hint">
        {info ? <><span className="mono">{info.id}</span> · {info.hint}</> : 'Any model id the claude CLI accepts, e.g. claude-opus-4-1 or sonnet[1m].'}
      </small>
    </label>
  );
}

function EffortField({ model, custom, effort, note, onChange }: { model: string; custom: boolean; effort: string; note: string; onChange: (v: string) => void }) {
  const info = custom ? undefined : modelInfo(model);
  const supported = effortsFor(custom ? undefined : model);
  const missing = EFFORT_LEVELS.filter((l) => !supported.includes(l));
  let hint = '';
  if (!info) hint = 'Custom model: all levels allowed; the CLI decides. Default leaves effort unset.';
  else if (supported.length === 0) hint = `${info.label} doesn't support effort. The setting is ignored.`;
  else if (missing.length) hint = `${info.label} doesn't support: ${missing.join(', ')}. Default leaves effort unset.`;
  else hint = `${info.label} supports all effort levels. Default leaves effort unset.`;
  return (
    <>
      <label className="field">
        <span>Effort <small>(how hard the agent thinks)</small></span>
        <select value={effort} disabled={supported.length === 0} aria-describedby="effort-hint" onChange={(e) => onChange(e.target.value)}>
          <option value="">{defaultEffortLabel(custom ? undefined : model)}</option>
          {EFFORT_LEVELS.map((l) => <option key={l} value={l} disabled={!supported.includes(l) && l !== effort}>{l}</option>)}
        </select>
      </label>
      <div>
        <p id="effort-hint" className="hint">{hint}</p>
        {note && <p role="status" className="hint">{note}</p>}
      </div>
    </>
  );
}

function FieldError({ id, error }: { id: string; error?: string }) {
  return error ? <small id={id} className="field-error">{error}</small> : null;
}

const confirmDiscard = (dirty: boolean) => !dirty || window.confirm('Discard changes?');

export function AgentForm({ agent, prefill, projectId, existingNames = [], onSaved, onCancel, onDeleted, onDirty, customize }: {
  agent?: AgentDef; prefill?: AgentDef; projectId?: string;
  /** Names already used in this project (project items and added library items), for the duplicate check. */
  existingNames?: string[];
  onSaved: (name: string) => void; onCancel?: () => void; onDeleted?: () => void; onDirty?: (dirty: boolean) => void;
  /** Shows the single "this creates a project version" note. */
  customize?: boolean;
}) {
  const init = agent ?? prefill;
  const layer: Layer = projectId ? 'project' : 'global';
  const [name, setName] = useState(init?.name ?? '');
  const [description, setDescription] = useState(init?.description ?? '');
  const [model, setModel] = useState(init?.model ?? 'sonnet');
  const [custom, setCustom] = useState(() => !modelInfo(init?.model ?? 'sonnet'));
  const [effort, setEffort] = useState(init?.effort ?? '');
  const [effortNote, setEffortNote] = useState('');
  const [tools, setTools] = useState<string[]>(init?.tools ?? PRESETS[1][1]);
  const [toolDraft, setToolDraft] = useState('');
  const [budget, setBudget] = useState(init?.maxBudgetUsd?.toString() ?? '');
  const [prompt, setPrompt] = useState(init?.prompt ?? '');
  const [touched, setTouched] = useState<Record<string, boolean>>({});
  const [submitted, setSubmitted] = useState(false);
  const [busy, setBusy] = useState(false);
  const [serverError, setServerError] = useState<string>();
  const form = useRef<HTMLFormElement>(null);
  const id = useId();
  const extraTools = tools.filter((t) => !TOOLS.includes(t));
  const nameLocked = !!init;

  const snapshot = JSON.stringify([name, description, model, effort, tools, budget, prompt]);
  const initial = useRef(snapshot);
  const dirty = snapshot !== initial.current;
  useEffect(() => onDirty?.(dirty), [dirty]); // eslint-disable-line react-hooks/exhaustive-deps

  const trimmed = name.trim();
  const errors = {
    name: !trimmed ? 'Name is required'
      : !NAME_RE.test(trimmed) ? 'Use lowercase letters, numbers and dashes only (e.g. data-engineer)'
      : !nameLocked && existingNames.some((n) => n.toLowerCase() === trimmed) ? `A project agent named “${trimmed}” already exists`
      : undefined,
    model: custom && !model.trim() ? 'Choose a model' : undefined,
    budget: budget && !(Number(budget) > 0) ? 'Enter a positive number or leave empty' : undefined,
    prompt: !prompt.trim() ? 'Add a role prompt so the agent knows what to do' : undefined,
  };
  const shown = (k: keyof typeof errors) => (touched[k] || submitted ? errors[k] : undefined);
  const touch = (k: string) => setTouched((t) => ({ ...t, [k]: true }));
  const errorCount = Object.values(errors).filter(Boolean).length;
  const suggestion = slugify(name);

  const changeModel = (next: string, nextCustom: boolean) => {
    setModel(next);
    setCustom(nextCustom);
    if (effort && !effortsFor(next).includes(effort as Effort)) {
      setEffort('');
      setEffortNote(`Effort reset to Default: ${modelLabel(next)} doesn't support ${effort}.`);
    } else setEffortNote('');
  };
  const toggleTool = (t: string) => setTools((cur) => (cur.includes(t) ? cur.filter((x) => x !== t) : [...cur, t]));
  const addCustomTool = () => {
    const t = toolDraft.trim();
    if (t && !tools.includes(t)) setTools([...tools, t]);
    setToolDraft('');
  };

  const save = async (e: React.FormEvent) => {
    e.preventDefault();
    setSubmitted(true);
    setServerError(undefined);
    if (errorCount) {
      setTimeout(() => form.current?.querySelector<HTMLElement>('[aria-invalid="true"]')?.focus(), 0);
      return;
    }
    setBusy(true);
    try {
      await api('PUT', `/library/agents${projectId ? `?project=${projectId}` : ''}`, {
        layer,
        agent: { name: trimmed, description, model: model.trim(), effort: effort || undefined, tools, maxBudgetUsd: budget ? Number(budget) : undefined, prompt },
      });
      initial.current = snapshot;
      onDirty?.(false);
      onSaved(trimmed);
    } catch (err) {
      setServerError((err as Error).message);
      setBusy(false);
    }
  };

  return (
    <form ref={form} className="stack" onSubmit={save} noValidate>
      <div className="row">
        <h2>{customize ? `Customize ${init?.name}` : agent ? agent.name : 'New agent'}</h2>
        {agent && <Badge value={agent.source} />}
      </div>
      {agent && !customize && <SourceLine item={agent} />}
      {customize && <p className="note info">This creates a project version named {init?.name} that replaces the library one in this project only. The library item isn't changed.</p>}
      {!projectId && agent?.source === 'builtin' && <p className="note info">Built-in items can't be edited in place. Saving creates a global version that overrides it.</p>}

      <fieldset className="group">
        <legend>Basics</legend>
        <div className="field">
          <label htmlFor={`${id}-name`}><span>Name</span></label>
          <input id={`${id}-name`} value={name} readOnly={nameLocked} placeholder="data-engineer" autoComplete="off"
            onChange={(e) => setName(e.target.value)} onBlur={() => touch('name')}
            aria-invalid={shown('name') ? true : undefined} aria-describedby={`${id}-name-help ${shown('name') ? `${id}-name-err` : ''}`} />
          <FieldError id={`${id}-name-err`} error={shown('name')} />
          {shown('name') && suggestion && suggestion !== trimmed && !nameLocked && (
            <span><button type="button" className="btn small" onClick={() => setName(suggestion)}>Use “{suggestion}”</button></span>
          )}
          <small id={`${id}-name-help`} className="hint">Lowercase letters, numbers and dashes.</small>
        </div>
        <div className="field">
          <label htmlFor={`${id}-desc`}><span>Description</span></label>
          <input id={`${id}-desc`} value={description} onChange={(e) => setDescription(e.target.value)} aria-describedby={`${id}-desc-help`} />
          <small id={`${id}-desc-help`} className="hint">Shown to the assistant and planner so they pick the right agent.</small>
        </div>
      </fieldset>

      <fieldset className="group">
        <legend>Model</legend>
        <div className="grid-2">
          <ModelField model={model} custom={custom} onChange={changeModel} error={shown('model')} onBlur={() => touch('model')} />
          <EffortField model={model} custom={custom} effort={effort} note={effortNote} onChange={(v) => { setEffort(v); setEffortNote(''); }} />
        </div>
      </fieldset>

      <fieldset className="group">
        <legend>Tools</legend>
        <div className="row wrap">
          {PRESETS.map(([label, set]) => (
            <button key={label} type="button" className="btn small" onClick={() => setTools([...set, ...extraTools])}>{label}</button>
          ))}
        </div>
        <div className="chips" role="group" aria-label="Tools">
          {TOOLS.map((t) => (
            <button key={t} type="button" className={`chip ${tools.includes(t) ? 'on' : ''}`} aria-pressed={tools.includes(t)} onClick={() => toggleTool(t)}>
              {tools.includes(t) && <Check size={12} aria-hidden />}{t}
            </button>
          ))}
          {extraTools.map((t) => (
            <span key={t} className="chip on mono">
              {t}
              <button type="button" className="x" aria-label={`Remove tool ${t}`} onClick={() => toggleTool(t)}><X size={12} /></button>
            </span>
          ))}
        </div>
        <input aria-label="Add custom tool" placeholder="Add custom tool, e.g. mcp__github__create_issue (Enter)" value={toolDraft}
          onChange={(e) => setToolDraft(e.target.value)}
          onKeyDown={(e) => { if (e.key === 'Enter') { e.preventDefault(); addCustomTool(); } }} onBlur={addCustomTool} />
        {tools.length === 0
          ? <p className="note warn">No tools selected: this agent can only reply with text.</p>
          : <small className="hint">Agents can only use the tools you turn on.</small>}
      </fieldset>

      <details className="group">
        <summary>Advanced</summary>
        <label className="field" style={{ marginTop: 10 }}>
          <span>Max $ per invocation</span>
          <input type="number" min="0" step="0.5" value={budget} placeholder="no limit" onChange={(e) => setBudget(e.target.value)} onBlur={() => touch('budget')}
            aria-invalid={shown('budget') ? true : undefined} aria-describedby={shown('budget') ? `${id}-budget-err` : undefined} />
          <FieldError id={`${id}-budget-err`} error={shown('budget')} />
        </label>
      </details>

      <fieldset className="group">
        <legend>Role prompt</legend>
        <div className="field">
          <label htmlFor={`${id}-prompt`} className="hint">What this agent is and how it should work. Markdown is fine.</label>
          <textarea id={`${id}-prompt`} className="code prompt" rows={20} value={prompt} spellCheck={false} placeholder="You are a careful backend engineer…"
            onChange={(e) => setPrompt(e.target.value)} onBlur={() => touch('prompt')}
            aria-invalid={shown('prompt') ? true : undefined} aria-describedby={shown('prompt') ? `${id}-prompt-err` : undefined} />
          <div className="row"><FieldError id={`${id}-prompt-err`} error={shown('prompt')} /><span className="spacer" /><span className="hint">{prompt.length.toLocaleString()} chars</span></div>
        </div>
      </fieldset>

      <ErrorNote error={serverError} />
      <div className="form-foot">
        {submitted && errorCount > 0 && <span role="alert" className="field-error">Fix {errorCount} {errorCount === 1 ? 'field' : 'fields'} to save</span>}
        <span className="spacer" />
        {!projectId && agent && agent.source === 'global' && (
          <Action kind="danger" confirm={`Delete the global version of ${agent.name}?${agent.overrides.length ? ` The ${agent.overrides.at(-1)} version will be used again.` : ''}`}
            onRun={async () => { await api('DELETE', `/library/agents/${agent.name}?layer=global`); onDeleted?.(); }}>
            Delete global version
          </Action>
        )}
        {onCancel && <button type="button" className="btn" onClick={() => confirmDiscard(dirty) && onCancel()}>Cancel</button>}
        <button type="submit" className="btn light" disabled={busy}>{busy ? 'Saving…' : 'Save'}</button>
      </div>
    </form>
  );
}

const NEW_WORKFLOW = `name: my-workflow
description: What this pipeline is for.
stages:
  - id: spec
    type: agent
    agent: product-manager
    produces: [spec.md]
    output: criteria        # emits acceptance criteria — required before a verify stage
  - id: build
    type: agent
    agent: engineer
  - id: verify
    type: verify
    agent: tester
    fixAgent: engineer
    maxIterations: 2
`;

/** Agent names a workflow's stages refer to. */
export const workflowAgents = (w: { stages: { agent?: string; fixAgent?: string; type: string }[] }) =>
  [...new Set(w.stages.flatMap((s) => [s.agent, s.type === 'verify' ? s.fixAgent : undefined]).filter((a): a is string => !!a))];

export function WorkflowForm({ workflow, prefill, projectId, existingNames = [], agentNames, onAddAgent, onSaved, onCancel, onDeleted, onDirty, customize }: {
  workflow?: WorkflowDef; prefill?: WorkflowDef; projectId?: string; existingNames?: string[];
  /** Agents enabled in the project; drives the "missing agents" warning. Omit on the global page. */
  agentNames?: string[]; onAddAgent?: (name: string) => Promise<unknown>;
  onSaved: (name: string) => void; onCancel?: () => void; onDeleted?: () => void; onDirty?: (dirty: boolean) => void; customize?: boolean;
}) {
  const init = workflow ?? prefill;
  const [raw, setRaw] = useState(init?.raw ?? NEW_WORKFLOW);
  const [check, setCheck] = useState<{ ok: boolean; error?: string; workflow?: WorkflowDef }>();
  const [busy, setBusy] = useState(false);
  const [serverError, setServerError] = useState<string>();
  const initial = useRef(raw);
  const dirty = raw !== initial.current;
  useEffect(() => onDirty?.(dirty), [dirty]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    const t = setTimeout(() => {
      api('POST', '/library/workflows/validate', { raw }).then(setCheck).catch(() => {});
    }, 300);
    return () => clearTimeout(t);
  }, [raw]);

  const stages = useMemo(() => check?.workflow?.stages ?? [], [check]);
  const wfName = check?.workflow?.name;
  const duplicate = !!wfName && !init && existingNames.some((n) => n.toLowerCase() === wfName.toLowerCase());
  const missing = agentNames ? workflowAgents({ stages }).filter((a) => !agentNames.includes(a)) : [];

  const save = async () => {
    setBusy(true);
    setServerError(undefined);
    try {
      await api('PUT', `/library/workflows${projectId ? `?project=${projectId}` : ''}`, { layer: projectId ? 'project' : 'global', raw });
      initial.current = raw;
      onDirty?.(false);
      onSaved(check!.workflow!.name);
    } catch (e) {
      setServerError((e as Error).message);
      setBusy(false);
    }
  };

  return (
    <div className="stack">
      <div className="row">
        <h2>{customize ? `Customize ${init?.name}` : workflow ? workflow.name : 'New workflow'}</h2>
        {workflow && <Badge value={workflow.source} />}
      </div>
      {workflow && !customize && <SourceLine item={workflow} />}
      {customize && <p className="note info">This creates a project version named {init?.name} that replaces the library one in this project only. The library item isn't changed.</p>}
      {!projectId && workflow?.source === 'builtin' && <p className="note info">Built-in items can't be edited in place. Saving creates a global version that overrides it.</p>}
      <fieldset className="group">
        <legend>Definition</legend>
        <p className="hint">Each stage names an agent.{projectId && ' Agents must be added to this project to run.'}</p>
        {stages.length > 0 && (
          <div className="pipeline" aria-label="Pipeline preview">
            {stages.map((s) => (
              <div key={s.id} className={`stage-chip ${s.optional ? 'optional' : ''}`}>
                <b>{s.id}</b>
                <small>{s.type === 'fanout' ? `parallel tasks ×${s.maxParallel ?? 3}` : s.agent}{s.type === 'verify' ? ` ↺ ${s.fixAgent ?? 'engineer'}` : ''}</small>
                <span className="chip-flags">
                  {s.output && <i>{s.output}</i>}
                  {s.approval && <i>inspection</i>}
                  {s.optional && <i>optional</i>}
                </span>
              </div>
            ))}
          </div>
        )}
        <textarea className="code" rows={26} value={raw} onChange={(e) => setRaw(e.target.value)} spellCheck={false} aria-label="Workflow YAML"
          aria-invalid={duplicate || (check && !check.ok) ? true : undefined} />
        {check && !check.ok && <ErrorNote error={check.error} />}
        {duplicate && <small className="field-error" role="alert">A workflow named “{wfName}” already exists in this project (edit it instead).</small>}
        {missing.length > 0 && (
          <div className="note warn stack">
            <span>This workflow needs {missing.map((a) => `“${a}”`).join(', ')}, which {missing.length === 1 ? "isn't" : "aren't"} added to this project. Runs using it will fail.</span>
            {onAddAgent && <span className="row wrap">{missing.map((a) => <Action key={a} small onRun={() => onAddAgent(a)}>Add {a}</Action>)}</span>}
          </div>
        )}
        <details className="hint">
          <summary>Stage reference</summary>
          <pre className="code-block">{`type: agent | fanout | verify
agent: <agent name>            # agent and verify stages
produces: [file.md]            # must exist in the artifacts dir afterwards
output: criteria | tasks | verdict
approval: true                 # pause for your approval after this stage
optional: true                 # the assistant may skip it
instructions: extra text for this step
maxParallel: 3                 # fanout
fixAgent: engineer             # verify: who fixes failures
maxIterations: 3               # verify: rounds before giving up`}</pre>
        </details>
      </fieldset>
      <ErrorNote error={serverError} />
      <div className="form-foot">
        <span className="spacer" />
        {!projectId && workflow && workflow.source === 'global' && (
          <Action kind="danger" confirm={`Delete the global version of ${workflow.name}?`}
            onRun={async () => { await api('DELETE', `/library/workflows/${workflow.name}?layer=global`); onDeleted?.(); }}>
            Delete global version
          </Action>
        )}
        {onCancel && <button type="button" className="btn" onClick={() => confirmDiscard(dirty) && onCancel()}>Cancel</button>}
        <button type="button" className="btn light" disabled={!check?.ok || duplicate || busy} onClick={save}>{busy ? 'Saving…' : 'Save'}</button>
      </div>
    </div>
  );
}
