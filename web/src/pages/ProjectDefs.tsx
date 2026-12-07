import { useEffect, useMemo, useRef, useState } from 'react';
import { ArrowLeft, Library as LibraryIcon, Plus, Trash2, Workflow } from 'lucide-react';
import { api, setEnabled, useFetch, type AgentDef, type DefKind, type Library, type WorkflowDef } from '../api.ts';
import { Action, Badge, DryDock, ErrorNote, Modal, toast } from '../components.tsx';
import { AgentIcon } from '../icons.tsx';
import { useUi } from '../ui.tsx';
import { modelLabel } from '../models.ts';
import { navigate } from '../api.ts';
import { AgentForm, WarnIcon, WorkflowForm, workflowAgents } from './Library.tsx';
import { EditWithAiButton } from './EditWithAi.tsx';
import { LibraryPickerDialog } from './LibraryPicker.tsx';
import { GenerateStart } from './GenerateStart.tsx';
import type { GenerateResult } from '../types.ts';

type Def = AgentDef | WorkflowDef;
type Mode = { t: 'view' } | { t: 'new'; phase: 'start' | 'form'; generated?: GenerateResult } | { t: 'edit' } | { t: 'customize' };

/** A project's enabled agents or workflows: empty state, list + detail, add from library, create, remove with undo. */
export function ProjectDefs({ kind, projectId }: { kind: DefKind; projectId: string }) {
  const noun = kind === 'agents' ? 'agent' : 'workflow';
  const ui = useUi();
  const lib = useFetch<Library>(`/library?project=${projectId}`, [kind]);
  const [selected, setSelected] = useState<string | null>(null);
  const [mode, setMode] = useState<Mode>({ t: 'view' });
  const [picker, setPicker] = useState(false);
  const [removing, setRemoving] = useState<Def>();
  const [deleting, setDeleting] = useState<Def>();
  const [removeError, setRemoveError] = useState<string>();
  const dirty = useRef(false);
  const heading = useRef<HTMLHeadingElement>(null);

  const agents = lib.data?.agents ?? [];
  const items: Def[] = kind === 'agents' ? agents : lib.data?.workflows ?? [];
  const current = items.find((i) => i.name === selected);
  const agentNames = agents.map((a) => a.name);
  const wide = () => window.matchMedia('(min-width: 901px)').matches;

  // reset when switching kind/project
  useEffect(() => { setSelected(null); setMode({ t: 'view' }); dirty.current = false; }, [kind, projectId]);
  useEffect(() => {
    if (selected === null && mode.t === 'view' && items.length && wide()) setSelected(items[0].name);
  }, [items, selected, mode.t]); // eslint-disable-line react-hooks/exhaustive-deps

  const leave = (fn: () => void) => {
    if (dirty.current && !window.confirm('Discard changes?')) return;
    dirty.current = false;
    fn();
  };
  const reload = () => { lib.reload(); ui.reloadProjects(); };
  const select = (name: string | null, m: Mode = { t: 'view' }) => leave(() => { setSelected(name); setMode(m); });
  const missingFor = (w: WorkflowDef) => workflowAgents(w).filter((a) => !agentNames.includes(a));
  const usedBy = (a: string) => (lib.data?.workflows ?? []).filter((w) => workflowAgents(w).includes(a)).map((w) => w.name);

  const remove = async (item: Def) => {
    setRemoveError(undefined);
    try {
      await setEnabled(projectId, kind, 'remove', [item.name]);
    } catch (e) {
      setRemoveError((e as Error).message);
      return;
    }
    setRemoving(undefined);
    if (selected === item.name) {
      const next = items.find((i) => i.name !== item.name);
      setSelected(wide() && next ? next.name : null);
      setMode({ t: 'view' });
    }
    reload();
    toast({
      text: `Removed “${item.name}” from this project`,
      action: { label: 'Undo', run: async () => { await setEnabled(projectId, kind, 'add', [item.name]); reload(); toast({ text: `Restored ${item.name}` }); } },
    });
  };

  const hardDelete = async (item: Def) => {
    await api('DELETE', `/library/${kind}/${item.name}?layer=project&project=${projectId}`);
    setDeleting(undefined);
    setSelected(null);
    setMode({ t: 'view' });
    reload();
    toast({ text: `Deleted ${item.name} from this project` });
  };

  const addAgent = async (name: string) => {
    await setEnabled(projectId, 'agents', 'add', [name]);
    reload();
    toast({ text: `Added ${name}` });
  };

  const formDone = (name: string, verb: string, suffix = '') => { dirty.current = false; setSelected(name); setMode({ t: 'view' }); reload(); toast({ text: `${verb} ${name}${suffix}` }); };
  const aiApplied = (name: string) => formDone(name, 'Updated', ' with AI');

  const header = (
    <div className="defs-head">
      <h2 ref={heading} tabIndex={-1} style={{ margin: 0 }}>{kind === 'agents' ? 'Agents' : 'Workflows'}</h2>
      {lib.data && <span className="muted">{items.length} in this project</span>}
      <span className="spacer" />
      <button className="btn" disabled={!lib.data} onClick={() => setPicker(true)}><LibraryIcon size={14} /> Add from library</button>
      <button className="btn light" disabled={!lib.data} onClick={() => select('', { t: 'new', phase: 'start' })}><Plus size={14} /> Create new</button>
    </div>
  );

  let body;
  if (lib.error && !lib.data) {
    body = (
      <div className="note bad row"><span>{lib.error}</span><span className="spacer" /><button className="btn small" onClick={lib.reload}>Retry</button></div>
    );
  } else if (!lib.data) {
    body = <div className="card"><p className="muted">Loading…</p></div>;
  } else if (items.length === 0 && mode.t === 'view') {
    body = (
      <div className="card defs-empty">
        <DryDock size="sm" />
        <h3>{kind === 'agents' ? 'No agents yet' : 'No workflows yet'}</h3>
        {kind === 'workflows' && agents.length === 0 && (
          <div className="row wrap" style={{ justifyContent: 'center' }}>
            <span>Add agents first</span>
            <button className="btn small" onClick={() => navigate(`/projects/${projectId}/agents/definitions`)}>Go to Agents</button>
          </div>
        )}
        <div className="row wrap" style={{ justifyContent: 'center' }}>
          <button className="btn light" onClick={() => setPicker(true)}><LibraryIcon size={14} /> Add from library</button>
          <button className="btn" onClick={() => select('', { t: 'new', phase: 'start' })}><Plus size={14} /> Create new</button>
        </div>
      </div>
    );
  } else {
    const showDetail = selected !== null || mode.t !== 'view';
    const existing = items.map((i) => i.name);
    const back = (
      <button className="btn ghost small back-btn" onClick={() => select(null)}><ArrowLeft size={13} /> Back to list</button>
    );
    let detail;
    if (mode.t === 'new' || ((mode.t === 'edit' || mode.t === 'customize') && current)) {
      const cancel = () => { setMode({ t: 'view' }); if (mode.t === 'new') setSelected(wide() ? items[0]?.name ?? null : null); };
      const props = {
        projectId, onCancel: cancel, onDirty: (d: boolean) => { dirty.current = d; },
      };
      const gen = mode.t === 'new' ? mode.generated : undefined;
      detail = mode.t === 'new' && mode.phase === 'start' ? (
        <GenerateStart key="gen-start" kind={noun} projectId={projectId} onCancel={cancel}
          onGenerated={(g) => setMode({ t: 'new', phase: 'form', generated: g })} onManual={() => setMode({ t: 'new', phase: 'form' })} />
      ) : kind === 'agents' ? (
        <AgentForm key={`${mode.t}-${selected}-${mode.t === 'new' ? mode.phase : ''}`} generated={gen?.kind === 'agent' ? gen.agent : undefined} {...props} existingNames={existing} agent={mode.t === 'edit' ? current as AgentDef : undefined}
          prefill={mode.t === 'customize' ? current as AgentDef : undefined} customize={mode.t === 'customize'}
          onSaved={(n) => formDone(n, mode.t === 'new' ? 'Created' : 'Saved')} onAiApplied={aiApplied} />
      ) : (
        <WorkflowForm key={`${mode.t}-${selected}-${mode.t === 'new' ? mode.phase : ''}`} generated={gen?.kind === 'workflow' ? gen : undefined} {...props} existingNames={existing} agentNames={agentNames} onAddAgent={addAgent}
          workflow={mode.t === 'edit' ? current as WorkflowDef : undefined} prefill={mode.t === 'customize' ? current as WorkflowDef : undefined}
          customize={mode.t === 'customize'} onSaved={(n) => formDone(n, mode.t === 'new' ? 'Created' : 'Saved')} onAiApplied={aiApplied} />
      );
    } else if (current) {
      const missing = kind === 'workflows' ? missingFor(current as WorkflowDef) : [];
      detail = (
        <div className="stack">
          <div className="row wrap">
            {kind === 'agents' ? <AgentIcon name={current.name} /> : <Workflow size={16} />}
            <h2>{current.name}</h2><Badge value={current.source} />
            <span className="spacer" />
            <EditWithAiButton key={`${current.name}-${current.source}`} kind={noun} current={current} projectId={projectId} onApplied={aiApplied} />
            {current.source === 'project'
              ? <>
                  <button className="btn small" onClick={() => setMode({ t: 'edit' })}>Edit</button>
                  <button className="btn danger small" onClick={() => setDeleting(current)}><Trash2 size={13} /> Delete from project</button>
                </>
              : <>
                  <button className="btn small" onClick={() => setMode({ t: 'customize' })}>Customize</button>
                  <button className="btn danger small" onClick={() => { setRemoveError(undefined); setRemoving(current); }}>Remove</button>
                </>}
          </div>
          {current.description && <p>{current.description}</p>}
          {missing.map((a) => (
            <div key={a} className="note warn row wrap">
              <span>This workflow needs agent “{a}”, which isn't added to this project. Runs using it will fail.</span>
              <span className="spacer" />
              <Action small onRun={() => addAgent(a)}>Add {a}</Action>
            </div>
          ))}
          {kind === 'agents' ? <AgentSummary agent={current as AgentDef} /> : <WorkflowSummary workflow={current as WorkflowDef} />}
        </div>
      );
    } else detail = null;

    body = (
      <div className={`split defs ${showDetail ? 'show-detail' : ''}`}>
        <div className="card list-card">
          <ul className="pick-list" style={{ marginTop: 0 }} aria-label={kind}>
            {items.map((i) => {
              const missing = kind === 'workflows' ? missingFor(i as WorkflowDef) : [];
              return (
                <li key={i.name} className="pick-row">
                  <button className={selected === i.name ? 'pick active' : 'pick'} onClick={() => select(i.name)} aria-current={selected === i.name || undefined}>
                    {kind === 'agents' ? <AgentIcon name={i.name} /> : <span className="agent-ico" style={{ background: 'var(--accent-soft)', color: 'var(--run)' }}><Workflow size={13} /></span>}
                    <span className="pick-name">{i.name}</span>
                    <WarnIcon warnings={(i as WorkflowDef).warnings} />
                    {missing.length ? <span className="badge tone-warn">Needs {missing[0]}{missing.length > 1 ? ` +${missing.length - 1}` : ''}</span> : <Badge value={i.source} />}
                    <span className="pick-desc">{i.description}</span>
                  </button>
                  {i.source !== 'project' && (
                    <button className="icon-btn row-x" aria-label={`Remove ${i.name} from this project`} onClick={() => { setRemoveError(undefined); setRemoving(i); }}><Trash2 size={13} /></button>
                  )}
                </li>
              );
            })}
          </ul>
          {lib.data.errors.length > 0 && (
            <div className="note bad">{lib.data.errors.map((e) => <div key={e.path}><b>{e.path}</b>: {e.error}</div>)}</div>
          )}
        </div>
        <div className="card editor-card">{back}{detail}</div>
      </div>
    );
  }

  const usedWf = removing && kind === 'agents' ? usedBy(removing.name) : [];
  return (
    <div className="stack">
      {header}
      {body}
      {picker && (
        <LibraryPickerDialog
          kind={kind}
          projectId={projectId}
          focusFallback={heading}
          onClose={() => setPicker(false)}
          onAdded={(names, extra) => {
            reload();
            toast({ text: `Added ${names.length} ${names.length === 1 ? noun : kind}${names.length <= 3 ? `: ${names.join(', ')}` : ''}${extra.length ? ` (+ ${extra.length} agent${extra.length === 1 ? '' : 's'} they need)` : ''}` });
          }}
        />
      )}
      {removing && (
        <ConfirmModal
          title={`Remove “${removing.name}”?`}
          confirmLabel="Remove"
          onCancel={() => setRemoving(undefined)}
          onConfirm={() => remove(removing)}
          error={removeError}
          focusFallback={heading}
        >
          <p>It will be removed from this project only. You can add it back from the library any time.</p>
          {usedWf.length > 0 && <p className="note warn">Used by workflows: {usedWf.join(', ')}. They will fail until you add it back.</p>}
        </ConfirmModal>
      )}
      {deleting && (
        <ConfirmModal
          title={`Delete “${deleting.name}”?`}
          confirmLabel="Delete"
          onCancel={() => setDeleting(undefined)}
          onConfirm={() => hardDelete(deleting)}
          error={undefined}
          focusFallback={heading}
        >
          <p>This removes its file from the project and can't be undone.</p>
        </ConfirmModal>
      )}
    </div>
  );
}

function ConfirmModal({ title, confirmLabel, onCancel, onConfirm, error, children, focusFallback }: {
  title: string; confirmLabel: string; onCancel: () => void; onConfirm: () => Promise<unknown>; error?: string;
  children: React.ReactNode; focusFallback: React.RefObject<HTMLElement | null>;
}) {
  const cancel = useRef<HTMLButtonElement>(null);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string>();
  return (
    <Modal title={title} onClose={onCancel} initialFocus={cancel} focusFallback={focusFallback}
      footer={
        <>
          <span className="spacer" />
          <button ref={cancel} className="btn" onClick={onCancel}>Cancel</button>
          <button className="btn danger" disabled={busy} onClick={async () => {
            setBusy(true); setErr(undefined);
            try { await onConfirm(); } catch (e) { setErr((e as Error).message); setBusy(false); }
          }}>{busy ? `${confirmLabel}…` : confirmLabel}</button>
        </>
      }>
      {children}
      <ErrorNote error={err ?? error} />
    </Modal>
  );
}

function AgentSummary({ agent }: { agent: AgentDef }) {
  return (
    <>
      <div className="row wrap hint">
        <span>Model: {modelLabel(agent.model) || 'default'}</span>
        {agent.effort && <span>· Effort: {agent.effort}</span>}
        {agent.maxBudgetUsd != null && <span>· Max ${agent.maxBudgetUsd} per invocation</span>}
      </div>
      <div className="chips" aria-label="Tools">
        {agent.tools.length ? agent.tools.map((t) => <span key={t} className="chip on" style={{ cursor: 'default' }}>{t}</span>) : <span className="hint">No tools</span>}
      </div>
      <pre className="code-block" style={{ whiteSpace: 'pre-wrap', maxHeight: 420, overflow: 'auto' }}>{agent.prompt}</pre>
    </>
  );
}

function WorkflowSummary({ workflow }: { workflow: WorkflowDef }) {
  return (
    <>
      <div className="pipeline" aria-label="Pipeline">
        {workflow.stages.map((s) => (
          <div key={s.id} className={`stage-chip ${s.optional ? 'optional' : ''}`}>
            <b>{s.id}</b>
            <small>{s.type === 'fanout' ? `parallel tasks ×${s.maxParallel ?? 3}` : s.agent}{s.type === 'verify' ? ` ↺ ${s.fixAgent ?? 'engineer'}` : ''}</small>
          </div>
        ))}
      </div>
      <details className="hint"><summary>Definition</summary><pre className="code-block">{workflow.raw}</pre></details>
    </>
  );
}
