import { useCallback, useEffect, useId, useMemo, useRef, useState, type ReactNode } from 'react';
import { Check, Loader2, Monitor, Moon, RefreshCw, Settings as SettingsIcon, Sun, Zap } from 'lucide-react';
import {
  fetchConnections, fetchModes, fetchSettings, saveSettings, testClaude, useFetch,
  type AuthMethod, type ClaudeTest, type Connections, type Library, type LibraryMode, type ModePreview, type Settings, type SkippableStage,
} from '../api.ts';
import { RadioSeg, Swatches, toast } from '../components.tsx';
import { MODELS, modelLabel } from '../models.ts';
import { applyAppearance, normalizeAppearance, ACCENTS } from '../appearance.ts';
import { useUi } from '../ui.tsx';
import { Topbar } from '../App.tsx';
import './settings.css';

type SaveState = 'idle' | 'saving' | 'saved' | 'error';
interface SaveOpts { revert?: () => void; onError?: (e: Error) => void }

/** Saving… → Saved → idle, or error with Retry. The latest request wins. */
export function useSectionSave() {
  const ui = useUi();
  const [state, setState] = useState<SaveState>('idle');
  const [error, setError] = useState<string>();
  const seq = useRef(0);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const last = useRef<{ patch: Partial<Settings>; opts: SaveOpts }>(undefined);
  const setSettings = useRef(ui.setSettings);
  setSettings.current = ui.setSettings;
  useEffect(() => () => clearTimeout(timer.current), []);

  const save = useCallback(async (patch: Partial<Settings>, opts: SaveOpts = {}): Promise<Settings | undefined> => {
    const n = ++seq.current;
    last.current = { patch, opts };
    clearTimeout(timer.current);
    setState('saving');
    setError(undefined);
    try {
      const resp = await saveSettings(patch);
      setSettings.current(resp);
      if (n === seq.current) {
        setState('saved');
        timer.current = setTimeout(() => setState((s) => (s === 'saved' ? 'idle' : s)), 2500);
      }
      return resp;
    } catch (e) {
      opts.revert?.();
      opts.onError?.(e as Error);
      if (n === seq.current) {
        setState('error');
        setError((e as Error).message || 'Unknown error');
      }
      return undefined;
    }
  }, []);

  const retry = useCallback(() => { if (last.current) void save(last.current.patch, last.current.opts); }, [save]);
  return { state, error, save, retry };
}

function SaveStatus({ s }: { s: ReturnType<typeof useSectionSave> }) {
  return (
    <span className={`save-status ${s.state}`} role="status" aria-live="polite">
      {s.state === 'saving' && <><Loader2 size={13} className="spin" /> Saving…</>}
      {s.state === 'saved' && <><Check size={13} /> Saved</>}
      {s.state === 'error' && (
        <>
          <span>Couldn't save: {s.error}</span>
          <button type="button" className="btn small" onClick={s.retry}>Retry</button>
        </>
      )}
    </span>
  );
}

function Section({ id, title, intro, status, children }: { id: string; title: string; intro: string; status?: ReactNode; children: ReactNode }) {
  return (
    <section className="card stack settings-section" aria-labelledby={`${id}-h`}>
      <div className="settings-head">
        <h2 id={`${id}-h`}>{title}</h2>
        {status}
      </div>
      <p className="hint settings-intro">{intro}</p>
      {children}
    </section>
  );
}

function Skeletons() {
  return (
    <div className="stack" aria-busy="true" aria-label="Loading settings">
      {[0, 1, 2].map((i) => (
        <div key={i} className="card stack"><div className="skeleton title" /><div className="skeleton" /><div className="skeleton" /><div className="skeleton" /></div>
      ))}
    </div>
  );
}

export function SettingsPage() {
  const ui = useUi();
  const [loadError, setLoadError] = useState<string>();
  const [busy, setBusy] = useState(false);
  const settings = ui.settings;

  const retry = async () => {
    setBusy(true);
    setLoadError(undefined);
    try { ui.setSettings(await fetchSettings()); } catch (e) { setLoadError((e as Error).message); } finally { setBusy(false); }
  };

  let body: ReactNode;
  if (!settings) {
    body = loadError ? (
      <div className="note bad" role="alert">
        <div>Couldn't load settings: {loadError}</div>
        <div className="row"><button className="btn small" onClick={retry}>Retry</button></div>
      </div>
    ) : (
      <>
        <div className="note bad" role="alert">
          <div>Settings aren't available yet.</div>
          <div className="row"><button className="btn small" onClick={retry} disabled={busy}>Retry</button></div>
        </div>
        <Skeletons />
      </>
    );
  } else {
    body = (
      <>
        <WorkspaceDefaults settings={settings} />
        <AppearanceSection settings={settings} />
        <ConnectionsSection />
      </>
    );
  }

  return (
    <>
      <Topbar icon={<SettingsIcon size={16} />} title="Settings" />
      <div className="scroll">
        <div className="page settings-page">{body}</div>
      </div>
    </>
  );
}

// ---------------------------------------------------------------- workspace defaults

const MODES: { value: LibraryMode; title: string; text: string }[] = [
  { value: 'empty', title: 'None', text: 'Lead agent only. No built-in workflows.' },
  { value: 'starter', title: 'Minimal', text: 'Quick, Bugfix and Feature workflows and the agents they use.' },
  { value: 'full', title: 'Full build', text: 'Every built-in agent and workflow.' },
];
const plural = (n: number, w: string) => `${n} ${w}${n === 1 ? '' : 's'}`;

function WorkspaceDefaults({ settings }: { settings: Settings }) {
  const id = useId();
  const sv = useSectionSave();
  const modes = useFetch<ModePreview>('/settings/modes');
  const lib = useFetch<Library>('/library', [settings.libraryMode]);
  const [pendingMode, setPendingMode] = useState<LibraryMode>();
  const [pendingWf, setPendingWf] = useState<string>();
  const [pendingModels, setPendingModels] = useState<Record<string, string>>();
  const [pendingSkip, setPendingSkip] = useState<SkippableStage[]>();
  const queue = useRef<Promise<unknown>>(Promise.resolve());
  const latestModels = useRef(settings.models);
  latestModels.current = pendingModels ?? settings.models;

  const mode = pendingMode ?? settings.libraryMode;
  const wf = pendingWf ?? settings.defaultWorkflow;
  const models = pendingModels ?? settings.models;
  const skip = pendingSkip ?? settings.skipStages;

  const agents = lib.data?.agents ?? [];
  const workflows = lib.data?.workflows ?? [];
  const agentNames = new Set(agents.map((a) => a.name));
  const wfNames = new Set(workflows.map((w) => w.name));

  const chooseMode = async (m: LibraryMode) => {
    if (m === mode) return;
    setPendingMode(m);
    const r = await sv.save({ libraryMode: m }, { revert: () => setPendingMode(undefined) });
    if (r) lib.reload();
    setPendingMode(undefined);
  };
  const chooseWf = async (w: string) => {
    setPendingWf(w);
    await sv.save({ defaultWorkflow: w }, { revert: () => setPendingWf(undefined) });
    setPendingWf(undefined);
  };
  const saveModels = (next: Record<string, string>) => {
    setPendingModels(next);
    latestModels.current = next;
    // Serialized: each save sends the latest local map, so a fast second change can't be overwritten.
    queue.current = queue.current.then(async () => {
      const r = await sv.save({ models: latestModels.current }, { revert: () => { latestModels.current = settings.models; setPendingModels(undefined); } });
      if (r && latestModels.current === next) setPendingModels(undefined);
    });
  };
  const setModel = (agent: string, value: string) => {
    const next = { ...latestModels.current };
    if (value) next[agent] = value; else delete next[agent];
    saveModels(next);
  };
  const cheap = () => saveModels({ ...latestModels.current, ...Object.fromEntries(agents.map((a) => [a.name, 'haiku'])) });
  const toggleSkip = async (stage: SkippableStage, on: boolean) => {
    const next = (['design', 'review'] as SkippableStage[]).filter((s) => (s === stage ? on : skip.includes(s)));
    setPendingSkip(next);
    await sv.save({ skipStages: next }, { revert: () => setPendingSkip(undefined) });
    setPendingSkip(undefined);
  };

  const hiddenWf = wf !== 'auto' && lib.data && !wfNames.has(wf) ? wf : undefined;
  const hiddenModels = lib.data ? Object.keys(models).filter((k) => !agentNames.has(k)) : [];
  const modeTitle = MODES.find((m) => m.value === mode)?.title ?? mode;
  const allCheap = agents.length > 0 && agents.every((a) => models[a.name] === 'haiku');

  return (
    <Section id={`${id}-ws`} title="Workspace defaults" intro="Choose what's available and how new runs start." status={<SaveStatus s={sv} />}>
      <fieldset className="settings-fs stack" disabled={!!pendingMode}>
        <legend><h3>Built-in agents and workflows</h3></legend>
        {modes.error && (
          <div className="note bad" role="alert">
            Couldn't load mode details: {modes.error} <button className="btn small" onClick={modes.reload}>Retry</button>
          </div>
        )}
        <div className="settings-grid">
          {MODES.map((m) => {
            const p = modes.data?.[m.value];
            return (
              <label key={m.value} className={`choice ${mode === m.value ? 'on' : ''}`}>
                <input type="radio" name="settings-library-mode" value={m.value} checked={mode === m.value} onChange={() => chooseMode(m.value)} />
                <span className="stack choice-body">
                  <span className="row"><b>{m.title}</b>{mode === m.value && <span className="badge tone-ok">Active</span>}</span>
                  <span className="hint">{m.text}</span>
                  <span className="hint">{p ? `${plural(p.agents.length, 'agent')} · ${plural(p.workflows.length, 'workflow')}` : '…'}</span>
                  {p && (
                    <details>
                      <summary>What's included</summary>
                      <div className="chips">{p.agents.map((a) => <code key={`a-${a}`}>{a}</code>)}</div>
                      {p.workflows.length > 0 && <div className="chips">{p.workflows.map((w) => <code key={`w-${w}`}>{w}</code>)}</div>}
                    </details>
                  )}
                </span>
              </label>
            );
          })}
        </div>
        <p className="hint">Nothing is deleted. Your own agents and workflows are always shown.</p>
      </fieldset>

      {(hiddenWf || hiddenModels.length > 0) && (
        <div className="note warn stack" role="status">
          {hiddenWf && <div>Your default workflow “{hiddenWf}” isn't available in {modeTitle} mode. New runs use Auto-triage until you switch back or pick another.</div>}
          {hiddenModels.length > 0 && <div>Model settings for {hiddenModels.join(', ')} are saved but unused in {modeTitle} mode.</div>}
        </div>
      )}

      {lib.error && (
        <div className="note bad" role="alert">
          Couldn't load agents and workflows: {lib.error} <button className="btn small" onClick={lib.reload}>Retry</button>
        </div>
      )}

      <div className="settings-row">
        <label htmlFor={`${id}-wf`}>Default workflow</label>
        <select id={`${id}-wf`} value={wf} onChange={(e) => chooseWf(e.target.value)}>
          <option value="auto">Auto-triage</option>
          {workflows.map((w) => <option key={w.name} value={w.name}>{w.name}</option>)}
          {wf !== 'auto' && !wfNames.has(wf) && <option value={wf}>{wf} (unavailable)</option>}
        </select>
      </div>
      <p className="hint">Used for new runs when the task or project doesn't choose one.</p>

      <div className="stack">
        <div className="row">
          <h3 style={{ flex: 1 }}>Default model per role</h3>
          <button type="button" className="btn small" onClick={cheap} disabled={!agents.length || allCheap}><Zap size={13} /> Use cheap models</button>
        </div>
        <p className="hint">Applies when neither the run nor the project sets a model. “Use cheap models” sets every role below to Haiku.</p>
        {lib.data && !agents.length && <p className="hint">No agents available.</p>}
        {agents.map((a) => {
          const cur = models[a.name] ?? '';
          const known = !cur || MODELS.some((m) => m.id === cur) || ['opus', 'sonnet', 'haiku'].includes(cur);
          return (
            <div key={a.name} className="model-row">
              <label htmlFor={`${id}-m-${a.name}`}>{a.name}</label>
              <select id={`${id}-m-${a.name}`} value={cur} onChange={(e) => setModel(a.name, e.target.value)}>
                <option value="">Agent default</option>
                <option value="haiku">Haiku (cheap)</option>
                {MODELS.map((m) => <option key={m.id} value={m.id}>{m.label}</option>)}
                {!known && <option value={cur}>{modelLabel(cur)}</option>}
              </select>
            </div>
          );
        })}
      </div>

      <div className="stack">
        <h3>Optional stages</h3>
        {(['design', 'review'] as SkippableStage[]).map((st) => (
          <label key={st} className="row switch-row">
            <input type="checkbox" role="switch" checked={skip.includes(st)} onChange={(e) => toggleSkip(st, e.target.checked)} />
            <span className="stack" style={{ gap: 2 }}>
              <span>Skip {st === 'design' ? 'Design' : 'Review'} stage by default</span>
              <span className="hint">{st === 'design'
                ? 'New runs start with this stage skipped. Only applies to workflows where the stage is optional.'
                : 'Review is only skipped where the workflow marks it optional. Required stages always run.'}</span>
            </span>
          </label>
        ))}
      </div>
    </Section>
  );
}

// ---------------------------------------------------------------- appearance

function AppearanceSection({ settings }: { settings: Settings }) {
  const id = useId();
  const sv = useSectionSave();
  const settingsRef = useRef(settings);
  settingsRef.current = settings;
  const [pending, setPending] = useState<Partial<Settings>>({});
  const cur = { ...settings, ...pending };

  const change = async (patch: Partial<Settings>) => {
    const next = normalizeAppearance({ ...cur, ...patch });
    setPending((p) => ({ ...p, ...patch }));
    applyAppearance(next);
    const keys = Object.keys(patch);
    const clear = () => setPending((p) => { const q = { ...p } as Record<string, unknown>; keys.forEach((k) => delete q[k]); return q as Partial<Settings>; });
    const r = await sv.save(patch, {
      revert: () => { clear(); applyAppearance(normalizeAppearance(settingsRef.current)); },
      onError: () => toast({ text: "Couldn't save appearance", kind: 'error' }),
    });
    if (r) clear();
  };

  return (
    <Section id={`${id}-ap`} title="Appearance" intro="Changes apply immediately." status={<SaveStatus s={sv} />}>
      <div className="settings-row">
        <span className="lbl" id={`${id}-theme`}>Theme</span>
        <RadioSeg labelledBy={`${id}-theme`} value={cur.theme} onChange={(theme) => change({ theme })} items={[
          { id: 'light', label: 'Light', icon: <Sun size={13} /> }, { id: 'dark', label: 'Dark', icon: <Moon size={13} /> }, { id: 'system', label: 'System', icon: <Monitor size={13} /> },
        ]} />
        <span className="lbl">Accent</span>
        <Swatches label="Accent colour" value={cur.accent} onChange={(accent) => change({ accent })}
          items={ACCENTS.map((a) => ({ id: a, label: a[0].toUpperCase() + a.slice(1) }))} />
        <span className="lbl" id={`${id}-density`}>Density</span>
        <RadioSeg labelledBy={`${id}-density`} value={cur.density} onChange={(density) => change({ density })} items={[
          { id: 'comfortable', label: 'Comfortable' }, { id: 'compact', label: 'Compact' },
        ]} />
        <span className="lbl" id={`${id}-fs`}>Font size</span>
        <RadioSeg labelledBy={`${id}-fs`} value={cur.fontSize} onChange={(fontSize) => change({ fontSize })} items={[
          { id: 'small', label: 'Small' }, { id: 'medium', label: 'Medium' }, { id: 'large', label: 'Large' },
        ]} />
      </div>
      <label className="row switch-row">
        <input type="checkbox" role="switch" checked={cur.reducedMotion} onChange={(e) => change({ reducedMotion: e.target.checked })} />
        <span className="stack" style={{ gap: 2 }}>
          <span>Reduce motion</span>
          <span className="hint">Turns off animations and transitions. “System” motion settings are also respected.</span>
        </span>
      </label>
    </Section>
  );
}

// ---------------------------------------------------------------- connections

const AUTH_LABEL: Record<AuthMethod, string> = { api_key: 'API key', cli_login: 'Claude CLI sign-in', none: 'None' };

function ConnectionsSection() {
  const id = useId();
  const [data, setData] = useState<Connections>();
  const [error, setError] = useState<string>();
  const [loading, setLoading] = useState(true);
  const [testing, setTesting] = useState(false);
  const [result, setResult] = useState<{ ok: boolean; text: string }>();

  const load = useCallback(async () => {
    setLoading(true);
    setError(undefined);
    setResult(undefined);
    try { setData(await fetchConnections()); } catch (e) { setError((e as Error).message); } finally { setLoading(false); }
  }, []);
  useEffect(() => { void load(); }, [load]);

  const runTest = async () => {
    setTesting(true);
    setResult(undefined);
    try {
      const r: ClaudeTest = await testClaude();
      setResult({ ok: r.ok, text: r.ok ? `${r.message} (${(r.durationMs / 1000).toFixed(1)} s, ${AUTH_LABEL[r.authMethod] ?? r.authMethod})` : r.message });
    } catch (e) {
      setResult({ ok: false, text: `Couldn't run the test: ${(e as Error).message}` });
    } finally { setTesting(false); }
  };

  const c = data?.claude;
  const g = data?.github;
  return (
    <Section id={`${id}-cn`} title="Connections" intro="Check that Shipyard can reach Claude and GitHub."
      status={<button type="button" className="icon-btn" aria-label="Refresh status" title="Refresh" onClick={load} disabled={loading}><RefreshCw size={14} className={loading ? 'spin' : ''} /></button>}>
      {error && (
        <div className="note bad" role="alert">
          <div>Couldn't check connections: {error}</div>
          <div className="row"><button className="btn small" onClick={load}>Retry</button></div>
        </div>
      )}
      {loading && !data && !error && <div className="stack" aria-busy="true"><div className="skeleton" /><div className="skeleton" /></div>}
      {c && !error && (
        <div className="conn-card">
          <div className="row">
            <b style={{ flex: 1 }}>Claude</b>
            {!c.installed ? <span className="badge tone-bad">Not installed</span>
              : c.authenticated ? <span className="badge tone-ok">Connected</span>
              : <span className="badge tone-warn">Not signed in</span>}
          </div>
          <dl>
            <dt>Auth method</dt><dd>{AUTH_LABEL[c.authMethod] ?? 'None'}</dd>
            <dt>Version</dt><dd>{c.version ? <code>{c.version}</code> : '—'}</dd>
          </dl>
          {!c.installed && <p className="hint">Install the Claude CLI, then reopen Shipyard.</p>}
          {c.installed && !c.authenticated && <p className="hint">Run <code>claude</code> in a terminal and sign in, or set ANTHROPIC_API_KEY before launching Shipyard.</p>}
          <div className="row">
            <button type="button" className="btn small" onClick={runTest} disabled={testing || !c.installed} aria-busy={testing}
              title={c.installed ? undefined : 'The Claude CLI is not installed'}>
              {testing ? <><Loader2 size={13} className="spin" /> Testing…</> : 'Test connection'}
            </button>
          </div>
          <div role="status" aria-live="polite">
            {result && <div className={`note ${result.ok ? 'info' : 'bad'}`}>{result.text}</div>}
          </div>
        </div>
      )}
      {g && !error && (
        <div className="conn-card">
          <div className="row">
            <b style={{ flex: 1 }}>GitHub</b>
            {g.source === 'gh' ? <span className="badge tone-ok">Connected via gh</span>
              : g.source === 'token' ? <span className="badge tone-ok">Connected via token</span>
              : <span className="badge tone-muted">Not connected</span>}
          </div>
          {g.account && <p className="hint">Signed in as {g.account}</p>}
          {!g.ghInstalled && g.source === 'none' && <p className="hint">GitHub CLI (gh) not found.</p>}
          <p className="hint">Status only. PR and issue features come later.</p>
        </div>
      )}
    </Section>
  );
}
