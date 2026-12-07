import { useEffect, useMemo, useRef, useState } from 'react';
import { Library as LibraryIcon, Plus, Workflow } from 'lucide-react';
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
            Built-ins ship with the app. Anything you save here applies to all projects; a project can override it by name in its own tabs.
          </p>
          <LibraryEditor kind={tab} />
        </div>
      </div>
    </>
  );
}

type Layer = 'global' | 'project';
const TOOLS = ['Read', 'Glob', 'Grep', 'Write', 'Edit', 'Bash', 'WebSearch', 'WebFetch', 'NotebookEdit'];

export function LibraryEditor({ kind, projectId }: { kind: 'agents' | 'workflows'; projectId?: string }) {
  const q = projectId ? `?project=${projectId}` : '';
  const lib = useFetch<Library>(`/library${q}`, [kind]);
  const [selected, setSelected] = useState<string | null>(null);
  // Project scope: 'new' shows built-in/global suggestions before the blank form.
  const [template, setTemplate] = useState<AgentDef | WorkflowDef | 'blank' | null>(null);
  const items: (AgentDef | WorkflowDef)[] = kind === 'agents' ? lib.data?.agents ?? [] : lib.data?.workflows ?? [];
  const current = items.find((i) => i.name === selected);
  const suggestions = items.filter((i) => i.source !== 'project');
  const choosing = !!projectId && selected === '' && template === null;
  const startNew = () => { setTemplate(null); setSelected(''); };
  const pick = (name: string) => { setTemplate(null); setSelected(name); };

  useEffect(() => {
    if (selected === null && items.length) setSelected(items[0].name);
  }, [items, selected]);

  return (
    <div className="split">
      <div className="card list-card">
        <div className="row">
          <h2>{kind === 'agents' ? 'Agents' : 'Workflows'}</h2>
          <span className="spacer" />
          <button className="btn small" onClick={startNew}><Plus size={13} /> New</button>
        </div>
        <ul className="pick-list">
          {items.map((i) => (
            <li key={i.name}>
              <button className={`${selected === i.name ? 'pick active' : 'pick'}${projectId && (i as AgentDef).disabled ? ' disabled' : ''}`} onClick={() => pick(i.name)}>
                {kind === 'agents' ? <AgentIcon name={i.name} /> : <span className="agent-ico" style={{ background: 'var(--accent-soft)', color: 'var(--run)' }}><Workflow size={13} /></span>}
                <span className="pick-name">{i.name}</span>
                {kind === 'agents' && projectId && (i as AgentDef).disabled
                  ? <span className="pick-badges"><Badge value={i.source} /><Badge value="disabled" /></span>
                  : <Badge value={i.source} />}
                <span className="pick-desc">{i.description}</span>
              </button>
            </li>
          ))}
        </ul>
        {lib.data?.errors.length ? (
          <div className="note bad">
            {lib.data.errors.map((e) => <div key={e.path}><b>{e.path}</b>: {e.error}</div>)}
          </div>
        ) : null}
      </div>
      <div className="card editor-card">
        {selected === null ? (
          <p className="muted">Select an item.</p>
        ) : choosing ? (
          <Suggestions kind={kind} items={suggestions} onPick={setTemplate} />
        ) : kind === 'agents' ? (
          <AgentForm key={`${selected}-${current?.source}-${template && template !== 'blank' ? template.name : ''}`} agent={current as AgentDef | undefined}
            prefill={template && template !== 'blank' ? template as AgentDef : undefined} projectId={projectId}
            onSaved={(name) => { setSelected(name); lib.reload(); }} onDeleted={() => { setSelected(null); lib.reload(); }}
            onToggled={() => lib.reload()} />
        ) : (
          <WorkflowForm key={`${selected}-${current?.source}-${template && template !== 'blank' ? template.name : ''}`} workflow={current as WorkflowDef | undefined}
            prefill={template && template !== 'blank' ? template as WorkflowDef : undefined} projectId={projectId}
            onSaved={(name) => { setSelected(name); lib.reload(); }} onDeleted={() => { setSelected(null); lib.reload(); }} />
        )}
      </div>
    </div>
  );
}

function Suggestions({ kind, items, onPick }: { kind: 'agents' | 'workflows'; items: (AgentDef | WorkflowDef)[]; onPick: (t: AgentDef | WorkflowDef | 'blank') => void }) {
  const noun = kind === 'agents' ? 'agent' : 'workflow';
  return (
    <div className="stack">
      <h2>New {noun}</h2>
      <p className="hint">Projects start empty and use the built-in and global {kind} automatically. Start from one of them to make your own project copy, or write one from scratch.</p>
      <button className="btn" onClick={() => onPick('blank')}><Plus size={13} /> Blank / custom {noun}</button>
      <ul className="pick-list">
        {items.map((i) => (
          <li key={i.name}>
            <button className="pick" onClick={() => onPick(i)}>
              <span className="pick-name">{i.name}</span>
              <Badge value={i.source} />
              <span className="pick-desc">{i.description}</span>
            </button>
          </li>
        ))}
      </ul>
    </div>
  );
}

function LayerPicker({ value, onChange, projectId }: { value: Layer; onChange: (l: Layer) => void; projectId?: string }) {
  if (!projectId) return <span className="muted">Saves to the global library</span>;
  return (
    <label className="field inline">
      <span>Save to</span>
      <select value={value} onChange={(e) => onChange(e.target.value as Layer)}>
        <option value="project">This project only</option>
        <option value="global">Global (all projects)</option>
      </select>
    </label>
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

function ModelField({ model, custom, onChange }: { model: string; custom: boolean; onChange: (model: string, custom: boolean) => void }) {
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
        <input ref={input} className="mono" aria-label="Custom model id" placeholder="claude-opus-4-1" value={model} onChange={(e) => onChange(e.target.value, true)} />
      )}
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

function AgentForm({ agent, prefill, projectId, onSaved, onDeleted, onToggled }: {
  agent?: AgentDef; prefill?: AgentDef; projectId?: string; onSaved: (name: string) => void; onDeleted: () => void; onToggled: () => void;
}) {
  const init = agent ?? prefill;
  const [name, setName] = useState(init?.name ?? '');
  const [description, setDescription] = useState(init?.description ?? '');
  const [model, setModel] = useState(init?.model ?? 'sonnet');
  const [custom, setCustom] = useState(() => !modelInfo(init?.model ?? 'sonnet'));
  const [effort, setEffort] = useState(init?.effort ?? '');
  const [effortNote, setEffortNote] = useState('');
  const [tools, setTools] = useState<string[]>(init?.tools ?? ['Read', 'Glob', 'Grep', 'Write', 'Edit', 'Bash']);
  const [budget, setBudget] = useState(init?.maxBudgetUsd?.toString() ?? '');
  const [prompt, setPrompt] = useState(init?.prompt ?? '');
  const [layer, setLayer] = useState<Layer>(agent?.source === 'global' || !projectId ? 'global' : 'project');
  const extraTools = tools.filter((t) => !TOOLS.includes(t));

  const changeModel = (next: string, nextCustom: boolean) => {
    setModel(next);
    setCustom(nextCustom);
    if (effort && !effortsFor(next).includes(effort as Effort)) {
      setEffort('');
      setEffortNote(`Effort reset to Default: ${modelLabel(next)} doesn't support ${effort}.`);
    } else setEffortNote('');
  };

  const save = async () => {
    await api('PUT', `/library/agents${projectId ? `?project=${projectId}` : ''}`, {
      layer,
      agent: { name, description, model: model.trim(), effort: effort || undefined, tools, maxBudgetUsd: budget ? Number(budget) : undefined, prompt },
    });
    onSaved(name.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, ''));
  };

  const canToggle = !!(projectId && agent);
  const toggle = async () => {
    await api('POST', `/projects/${projectId}/agents/${agent!.name}/${agent!.disabled ? 'enable' : 'disable'}`);
    onToggled();
  };

  return (
    <div className="stack">
      <div className="row">
        <h2>{agent ? agent.name : 'New agent'}</h2>
        {canToggle && agent!.disabled && <Badge value="disabled" />}
      </div>
      {canToggle && agent!.disabled && (
        <div className="note warn row" role="status">
          <span>This agent is disabled for this project. It isn't offered to the lead or planner, can't be used in workflows, and isn't exported to <code>.claude/agents</code>. Runs whose workflow uses it will fail.</span>
          <span className="spacer" />
          <Action kind="primary" small onRun={toggle}>Enable</Action>
        </div>
      )}
      {agent && <SourceLine item={agent} />}
      {agent?.source === 'builtin' && <p className="note info">Built-in agents can't be edited in place. Saving creates your own copy that overrides it.{projectId && ' Use “Disable for this project” to turn it off instead.'}</p>}
      <div className="grid-2">
        <label className="field"><span>Name</span><input value={name} onChange={(e) => setName(e.target.value)} placeholder="data-engineer" /></label>
        <ModelField model={model} custom={custom} onChange={changeModel} />
      </div>
      <div className="grid-2">
        <EffortField model={model} custom={custom} effort={effort} note={effortNote} onChange={(v) => { setEffort(v); setEffortNote(''); }} />
      </div>
      <label className="field"><span>Description <small>(used by the architect to assign tasks)</small></span>
        <input value={description} onChange={(e) => setDescription(e.target.value)} />
      </label>
      <div className="field">
        <span>Tools</span>
        <div className="row wrap">
          {TOOLS.map((t) => (
            <label key={t} className="check">
              <input type="checkbox" checked={tools.includes(t)} onChange={(e) => setTools(e.target.checked ? [...tools, t] : tools.filter((x) => x !== t))} />
              {t}
            </label>
          ))}
        </div>
        <input
          placeholder="Extra tools, comma separated (e.g. mcp__github__create_issue)"
          value={extraTools.join(', ')}
          onChange={(e) => setTools([...tools.filter((t) => TOOLS.includes(t)), ...e.target.value.split(',').map((s) => s.trim()).filter(Boolean)])}
        />
      </div>
      <label className="field inline"><span>Max $ per invocation</span>
        <input type="number" min="0" step="0.5" value={budget} onChange={(e) => setBudget(e.target.value)} placeholder="no limit" />
      </label>
      <label className="field"><span>Role prompt</span>
        <textarea className="code" rows={18} value={prompt} onChange={(e) => setPrompt(e.target.value)} spellCheck={false} />
      </label>
      <div className="row wrap">
        <LayerPicker value={layer} onChange={setLayer} projectId={projectId} />
        <span className="spacer" />
        {canToggle && (agent!.disabled
          ? <Action kind="primary" onRun={toggle}>Enable</Action>
          : <span title="Hides this agent in this project only. You can enable it again any time."><Action onRun={toggle}>{agent!.source === 'builtin' ? 'Disable for this project' : 'Disable'}</Action></span>)}
        {agent && agent.source !== 'builtin' && (agent.source === 'global' || projectId) && (
          <Action kind="danger" confirm={`Delete the ${agent.source} version of ${agent.name}?${agent.overrides.length ? ` The ${agent.overrides.at(-1)} version will be used again.` : ''}`}
            onRun={async () => { await api('DELETE', `/library/agents/${agent.name}?layer=${agent.source}${projectId ? `&project=${projectId}` : ''}`); onDeleted(); }}>
            Delete {agent.source} version
          </Action>
        )}
        <Action kind="primary" onRun={save} disabled={!name.trim() || !prompt.trim() || !model.trim()}>Save</Action>
      </div>
    </div>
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

function WorkflowForm({ workflow, prefill, projectId, onSaved, onDeleted }: {
  workflow?: WorkflowDef; prefill?: WorkflowDef; projectId?: string; onSaved: (name: string) => void; onDeleted: () => void;
}) {
  const [raw, setRaw] = useState(workflow?.raw ?? prefill?.raw ?? NEW_WORKFLOW);
  const [layer, setLayer] = useState<Layer>(workflow?.source === 'global' || !projectId ? 'global' : 'project');
  const [check, setCheck] = useState<{ ok: boolean; error?: string; workflow?: WorkflowDef }>();

  useEffect(() => {
    const t = setTimeout(() => {
      api('POST', '/library/workflows/validate', { raw }).then(setCheck).catch(() => {});
    }, 300);
    return () => clearTimeout(t);
  }, [raw]);

  const stages = useMemo(() => check?.workflow?.stages ?? [], [check]);

  return (
    <div className="stack">
      <h2>{workflow ? workflow.name : 'New workflow'}</h2>
      {workflow && <SourceLine item={workflow} />}
      {workflow?.source === 'builtin' && <p className="note info">Built-in workflows can't be edited in place. Saving creates your own copy that overrides it.</p>}
      {stages.length > 0 && (
        <div className="pipeline">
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
      <textarea className="code" rows={26} value={raw} onChange={(e) => setRaw(e.target.value)} spellCheck={false} />
      {check && !check.ok && <ErrorNote error={check.error} />}
      <details className="hint">
        <summary>Stage reference</summary>
        <pre className="code-block">{`type: agent | fanout | verify
agent: <agent name>            # agent and verify stages
produces: [file.md]            # must exist in the artifacts dir afterwards
output: criteria | tasks | verdict
approval: true                 # pause for your approval after this stage
optional: true                 # the lead may skip it
instructions: extra text for this step
maxParallel: 3                 # fanout
fixAgent: engineer             # verify: who fixes failures
maxIterations: 3               # verify: rounds before giving up`}</pre>
      </details>
      <div className="row wrap">
        <LayerPicker value={layer} onChange={setLayer} projectId={projectId} />
        <span className="spacer" />
        {workflow && workflow.source !== 'builtin' && (workflow.source === 'global' || projectId) && (
          <Action kind="danger" confirm={`Delete the ${workflow.source} version of ${workflow.name}?`}
            onRun={async () => { await api('DELETE', `/library/workflows/${workflow.name}?layer=${workflow.source}${projectId ? `&project=${projectId}` : ''}`); onDeleted(); }}>
            Delete {workflow.source} version
          </Action>
        )}
        <Action kind="primary" disabled={!check?.ok} onRun={async () => {
          await api('PUT', `/library/workflows${projectId ? `?project=${projectId}` : ''}`, { layer, raw });
          onSaved(check!.workflow!.name);
        }}>Save</Action>
      </div>
    </div>
  );
}
