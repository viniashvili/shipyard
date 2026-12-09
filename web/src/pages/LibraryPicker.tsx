import { useEffect, useId, useMemo, useRef, useState, type RefObject } from 'react';
import { Check } from 'lucide-react';
import { fetchCatalog, setEnabled, type CatalogItem } from '../api.ts';
import { Badge, Tabs, Modal } from '../components.tsx';
import { AgentIcon } from '../icons.tsx';
import { modelLabel } from '../models.ts';

type Source = 'all' | 'builtin' | 'global';

/** Ready-made teams of built-in agents: one click selects them. */
export const TEAMS: { name: string; agents: string[] }[] = [
  { name: 'Small fixes', agents: ['engineer', 'reviewer'] },
  { name: 'Web app', agents: ['product-manager', 'designer', 'frontend-engineer', 'backend-engineer', 'reviewer', 'tester'] },
  { name: 'Backend API', agents: ['product-manager', 'architect', 'backend-engineer', 'reviewer', 'tester'] },
];

/** "Add from library" dialog: search, multi-select and one-click add of built-in/global agents. */
export function LibraryPickerDialog({ projectId, onClose, onAdded, focusFallback }: {
  projectId: string; onClose: () => void; onAdded: (names: string[]) => void;
  focusFallback?: RefObject<HTMLElement | null>;
}) {
  const [items, setItems] = useState<CatalogItem[]>();
  const [loadError, setLoadError] = useState<string>();
  const [attempt, setAttempt] = useState(0);
  const [query, setQuery] = useState('');
  const [source, setSource] = useState<Source>('all');
  const [selected, setSelected] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [submitError, setSubmitError] = useState<string>();
  const search = useRef<HTMLInputElement>(null);
  const listId = useId();

  useEffect(() => {
    let live = true;
    setItems(undefined);
    setLoadError(undefined);
    fetchCatalog(projectId).then((r) => live && setItems(r)).catch((e) => live && setLoadError((e as Error).message));
    return () => { live = false; };
  }, [projectId, attempt]);

  const q = query.trim().toLowerCase();
  const visible = useMemo(
    () => (items ?? []).filter((i) => (source === 'all' || i.source === source) && (!q || i.name.toLowerCase().includes(q) || i.description.toLowerCase().includes(q))),
    [items, source, q],
  );
  const selectable = visible.filter((i) => !i.added);
  const allSelected = selectable.length > 0 && selectable.every((i) => selected.includes(i.name));
  const hasGlobal = !!items?.some((i) => i.source === 'global');
  const everythingAdded = !!items?.length && items.every((i) => i.added);

  // Teams whose agents the library has; picking one selects those not added yet.
  const teams = TEAMS.map((t) => ({ ...t, agents: t.agents.filter((a) => items?.some((i) => i.name === a)) })).filter((t) => t.agents.length > 1);
  const pickTeam = (agents: string[]) =>
    setSelected((s) => [...new Set([...s, ...agents.filter((a) => items?.some((i) => i.name === a && !i.added))])]);
  const toggle = (name: string) => setSelected((s) => (s.includes(name) ? s.filter((n) => n !== name) : [...s, name]));
  const toggleAll = () => setSelected((s) => (allSelected ? s.filter((n) => !selectable.some((i) => i.name === n)) : [...new Set([...s, ...selectable.map((i) => i.name)])]));

  const submit = async () => {
    if (!selected.length || busy) return;
    setBusy(true);
    setSubmitError(undefined);
    try {
      await setEnabled(projectId, 'add', selected);
      onAdded(selected);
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
      title="Add agents from library"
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
        <input
          ref={search}
          type="search"
          aria-label="Search agents"
          aria-controls={listId}
          placeholder="Search by name or description"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter') e.preventDefault();
            if (e.key === 'Escape' && query) { e.stopPropagation(); setQuery(''); }
          }}
        />
        {teams.length > 0 && (
          <div className="row wrap" role="group" aria-label="Teams">
            <span className="hint">Teams:</span>
            {teams.map((t) => (
              <button key={t.name} type="button" className="chip" title={t.agents.join(', ')} disabled={busy} onClick={() => pickTeam(t.agents)}>{t.name}</button>
            ))}
          </div>
        )}
        {hasGlobal && <div><Tabs<Source> value={source} onChange={setSource} tabs={[['all', 'All'], ['builtin', 'Built-in'], ['global', 'Global']]} /></div>}
        {!items && !loadError && <p className="muted">Loading library…</p>}
        {loadError && (
          <div className="note bad row">
            <span>{loadError}</span><span className="spacer" />
            <button className="btn small" onClick={() => setAttempt((n) => n + 1)}>Retry</button>
          </div>
        )}
        {items && items.length === 0 && <p className="muted">The library has no agents. Create one in Library.</p>}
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
                  return (
                    <li key={i.name}>
                      <label className={`pick-card ${on ? 'selected' : ''} ${i.added ? 'added' : ''}`}>
                        <input type="checkbox" checked={i.added || on} disabled={i.added || busy} onChange={() => toggle(i.name)} aria-describedby={`${listId}-${i.name}`} />
                        <span className="pick-main">
                          <span className="pick-top">
                            <AgentIcon name={i.name} />
                            <span className="pick-name">{i.name}</span>
                            {i.added ? <span className="pick-added"><Check size={13} aria-hidden /> Added</span> : <Badge value={i.source} />}
                          </span>
                          <span id={`${listId}-${i.name}`} className="pick-text">{i.description || 'No description for this agent.'}</span>
                          <span className="pick-meta">
                            <span>{modelLabel(i.model ?? undefined) || 'Default model'}</span>{i.effort && <span>· {i.effort}</span>}
                          </span>
                        </span>
                      </label>
                    </li>
                  );
                })}
              </ul>
            )}
          </>
        )}
        {submitError && <div className="note bad" role="alert">{submitError}</div>}
      </div>
    </Modal>
  );
}
