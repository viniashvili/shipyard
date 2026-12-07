import { useEffect, useId, useMemo, useRef, useState, type RefObject } from 'react';
import { Check, Workflow } from 'lucide-react';
import { fetchCatalog, setEnabled, type CatalogItem, type DefKind } from '../api.ts';
import { Badge, Tabs, Modal } from '../components.tsx';
import { AgentIcon } from '../icons.tsx';
import { modelLabel } from '../models.ts';

type Source = 'all' | 'builtin' | 'global';

/** "Add from library" dialog: search, multi-select and one-click add of built-in/global items. */
export function LibraryPickerDialog({ kind, projectId, onClose, onAdded, focusFallback }: {
  kind: DefKind; projectId: string; onClose: () => void; onAdded: (names: string[], extraAgents: string[]) => void;
  focusFallback?: RefObject<HTMLElement | null>;
}) {
  const noun = kind === 'agents' ? 'agent' : 'workflow';
  const [items, setItems] = useState<CatalogItem[]>();
  const [agentCatalog, setAgentCatalog] = useState<CatalogItem[]>([]);
  const [loadError, setLoadError] = useState<string>();
  const [attempt, setAttempt] = useState(0);
  const [query, setQuery] = useState('');
  const [source, setSource] = useState<Source>('all');
  const [selected, setSelected] = useState<string[]>([]);
  const [alsoAgents, setAlsoAgents] = useState(true);
  const [busy, setBusy] = useState(false);
  const [submitError, setSubmitError] = useState<string>();
  const search = useRef<HTMLInputElement>(null);
  const listId = useId();

  useEffect(() => {
    let live = true;
    setItems(undefined);
    setLoadError(undefined);
    fetchCatalog(projectId, kind).then((r) => live && setItems(r)).catch((e) => live && setLoadError((e as Error).message));
    if (kind === 'workflows') fetchCatalog(projectId, 'agents').then((r) => live && setAgentCatalog(r)).catch(() => {});
    return () => { live = false; };
  }, [projectId, kind, attempt]);

  const q = query.trim().toLowerCase();
  const visible = useMemo(
    () => (items ?? []).filter((i) => (source === 'all' || i.source === source) && (!q || i.name.toLowerCase().includes(q) || i.description.toLowerCase().includes(q))),
    [items, source, q],
  );
  const selectable = visible.filter((i) => !i.added);
  const allSelected = selectable.length > 0 && selectable.every((i) => selected.includes(i.name));
  const hasGlobal = !!items?.some((i) => i.source === 'global');
  const everythingAdded = !!items?.length && items.every((i) => i.added);

  // Agents the selected workflows use that the project doesn't have yet (and the library can supply).
  const agentAdded = useMemo(() => new Map(agentCatalog.map((a) => [a.name, a.added])), [agentCatalog]);
  const needed = (i: CatalogItem) => i.agents.filter((a) => agentAdded.get(a) === false);
  const toAddAgents = kind === 'workflows'
    ? [...new Set((items ?? []).filter((i) => selected.includes(i.name)).flatMap(needed))]
    : [];

  const toggle = (name: string) => setSelected((s) => (s.includes(name) ? s.filter((n) => n !== name) : [...s, name]));
  const toggleAll = () => setSelected((s) => (allSelected ? s.filter((n) => !selectable.some((i) => i.name === n)) : [...new Set([...s, ...selectable.map((i) => i.name)])]));

  const submit = async () => {
    if (!selected.length || busy) return;
    setBusy(true);
    setSubmitError(undefined);
    try {
      let extra: string[] = [];
      if (alsoAgents && toAddAgents.length) {
        await setEnabled(projectId, 'agents', 'add', toAddAgents);
        extra = toAddAgents;
      }
      await setEnabled(projectId, kind, 'add', selected);
      onAdded(selected, extra);
      onClose();
    } catch (e) {
      setSubmitError((e as Error).message);
      setBusy(false);
    }
  };

  const count = selected.length;
  return (
    <Modal
      wide
      title={`Add ${kind} from library`}
      onClose={onClose}
      initialFocus={search}
      focusFallback={focusFallback}
      footer={
        <div className="row wrap picker-foot" style={{ width: '100%' }}>
          <span className="hint" aria-hidden>{count} selected</span>
          <span className="spacer" />
          <button className="btn" onClick={onClose}>Cancel</button>
          <button className="btn light" disabled={!count || busy || !items} onClick={submit}>
            {busy ? 'Adding…' : count ? `Add ${count} selected` : 'Add selected'}
          </button>
        </div>
      }
    >
      <div className="stack picker-body">
        <p className="hint">Pick the ones this project should use. The originals stay in the library and are never changed.</p>
        <input
          ref={search}
          type="search"
          aria-label={`Search ${kind}`}
          aria-controls={listId}
          placeholder="Search by name or description"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter') e.preventDefault();
            if (e.key === 'Escape' && query) { e.stopPropagation(); setQuery(''); }
          }}
        />
        {hasGlobal && <div><Tabs<Source> value={source} onChange={setSource} tabs={[['all', 'All'], ['builtin', 'Built-in'], ['global', 'Global']]} /></div>}
        {!items && !loadError && <p className="muted">Loading library…</p>}
        {loadError && (
          <div className="note bad row">
            <span>{loadError}</span><span className="spacer" />
            <button className="btn small" onClick={() => setAttempt((n) => n + 1)}>Retry</button>
          </div>
        )}
        {items && items.length === 0 && <p className="muted">The library has no {kind}. Create one in Library.</p>}
        {items && items.length > 0 && (
          <>
            {everythingAdded && <p className="note info">Everything in the library is already added to this project.</p>}
            <div className="picker-tools">
              <label className="check">
                <input type="checkbox" checked={allSelected} disabled={!selectable.length || busy} onChange={toggleAll} /> Select all visible
              </label>
              <span className="hint" aria-live="polite">{visible.length} of {items.length}</span>
            </div>
            {visible.length === 0 ? (
              <div className="empty" style={{ padding: '24px 10px' }}>
                <p>No matches for “{query}”</p>
                <button className="btn ghost small" onClick={() => { setQuery(''); setSource('all'); search.current?.focus(); }}>Clear search</button>
              </div>
            ) : (
              <ul className="pick-grid" id={listId}>
                {visible.map((i) => {
                  const on = selected.includes(i.name);
                  const need = kind === 'workflows' ? needed(i) : [];
                  return (
                    <li key={i.name}>
                      <label className={`pick-card ${on ? 'selected' : ''} ${i.added ? 'added' : ''}`}>
                        <input type="checkbox" checked={i.added || on} disabled={i.added || busy} onChange={() => toggle(i.name)} aria-describedby={`${listId}-${i.name}`} />
                        <span className="pick-main">
                          <span className="pick-top">
                            {kind === 'agents' ? <AgentIcon name={i.name} /> : <span className="agent-ico" style={{ background: 'var(--accent-soft)', color: 'var(--run)' }}><Workflow size={13} /></span>}
                            <span className="pick-name">{i.name}</span>
                            {i.added ? <span className="pick-added"><Check size={13} aria-hidden /> Added</span> : <Badge value={i.source} />}
                          </span>
                          <span id={`${listId}-${i.name}`} className="pick-text">{i.description || `No description for this ${noun}.`}</span>
                          <span className="pick-meta">
                            {kind === 'agents'
                              ? <><span>{modelLabel(i.model ?? undefined) || 'Default model'}</span>{i.effort && <span>· {i.effort}</span>}</>
                              : <><span className="mono">{i.stages.join(' → ')}</span><span>· {i.stages.length} stages</span></>}
                          </span>
                          {need.length > 0 && !i.added && <span className="pick-meta" style={{ color: 'var(--amber-fg)' }}>Needs: {need.join(', ')}</span>}
                        </span>
                      </label>
                    </li>
                  );
                })}
              </ul>
            )}
          </>
        )}
        {toAddAgents.length > 0 && (
          <label className="check note info">
            <input type="checkbox" checked={alsoAgents} onChange={(e) => setAlsoAgents(e.target.checked)} />
            Also add the agents these workflows need ({toAddAgents.join(', ')})
          </label>
        )}
        {submitError && <div className="note bad" role="alert">{submitError}</div>}
      </div>
    </Modal>
  );
}
