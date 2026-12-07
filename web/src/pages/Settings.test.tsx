import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { SettingsPage } from './Settings.tsx';
import { UiContext, type Ui } from '../ui.tsx';
import { ToastHost } from '../components.tsx';
import type { Settings } from '../types.ts';

const base: Settings = {
  libraryMode: 'starter', onboardingCompleted: true, defaultWorkflow: 'auto', models: {}, skipStages: [],
  theme: 'dark', accent: 'blue', density: 'comfortable', fontSize: 'medium', reducedMotion: false,
};
const modes = {
  empty: { agents: ['lead'], workflows: [] },
  starter: { agents: ['lead', 'engineer', 'reviewer'], workflows: ['quick', 'bugfix', 'feature'] },
  full: { agents: ['lead', 'engineer', 'reviewer', 'architect', 'designer'], workflows: ['quick', 'bugfix', 'feature', 'full-build'] },
};
const library = {
  agents: ['lead', 'engineer', 'reviewer'].map((name) => ({ name, description: '', tools: [], prompt: '', source: 'builtin', path: '', overrides: [] })),
  workflows: ['quick', 'bugfix', 'feature'].map((name) => ({ name, description: '', stages: [], source: 'builtin', path: '', overrides: [], raw: '' })),
  errors: [],
};
const connections = {
  claude: { installed: true, version: '2.0.1', authenticated: true, authMethod: 'cli_login' },
  github: { ghInstalled: true, authenticated: true, source: 'gh', account: 'octo' },
};

type Handler = (body: any) => { status?: number; json: unknown } | Promise<{ status?: number; json: unknown }>;
let routes: Record<string, Handler>;
let calls: { key: string; body: any }[];

beforeEach(() => {
  calls = [];
  routes = {
    'GET /api/settings/modes': () => ({ json: modes }),
    'GET /api/library': () => ({ json: library }),
    'GET /api/connections': () => ({ json: connections }),
    'PUT /api/settings': (b) => ({ json: { ...base, ...b } }),
  };
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const key = `${init?.method ?? 'GET'} ${url}`;
    const body = init?.body ? JSON.parse(init.body as string) : undefined;
    calls.push({ key, body });
    const h = routes[key];
    if (!h) return new Response(JSON.stringify({ error: `no route ${key}` }), { status: 404 });
    const r = await h(body);
    return new Response(JSON.stringify(r.json), { status: r.status ?? 200 });
  }));
});
afterEach(() => vi.unstubAllGlobals());

function mount(settings: Settings | null = base) {
  const setSettings = vi.fn();
  const ui = { settings, setSettings, projects: [], runs: [], toggleNav: () => {}, openPalette: () => {} } as unknown as Ui;
  render(<UiContext.Provider value={ui}><SettingsPage /><ToastHost /></UiContext.Provider>);
  return { setSettings };
}
const puts = () => calls.filter((c) => c.key === 'PUT /api/settings');
const html = document.documentElement;

describe('SettingsPage', () => {
  it('renders three sections and mode counts', async () => {
    mount();
    for (const n of ['Workspace defaults', 'Appearance', 'Connections']) expect(screen.getByRole('heading', { name: n })).toBeInTheDocument();
    expect(await screen.findByText('1 agent · 0 workflows')).toBeInTheDocument();
    expect(screen.getByText('3 agents · 3 workflows')).toBeInTheDocument();
    expect(screen.getByText('5 agents · 4 workflows')).toBeInTheDocument();
    expect(screen.getByText('Active')).toBeInTheDocument();
    expect(screen.queryByPlaceholderText(/key|token/i)).toBeNull();
  });

  it('saves a change: Saving… then Saved, only the changed key, updates ui', async () => {
    let release!: () => void;
    const gate = new Promise<void>((r) => { release = r; });
    routes['PUT /api/settings'] = async (b) => { await gate; return { json: { ...base, ...b } }; };
    const { setSettings } = mount();
    const sw = await screen.findByRole('switch', { name: /Skip Review/ });
    fireEvent.click(sw);
    expect(await screen.findByText('Saving…')).toBeInTheDocument();
    await act(async () => release());
    expect(await screen.findByText('Saved')).toBeInTheDocument();
    expect(puts()).toHaveLength(1);
    expect(puts()[0].body).toEqual({ skipStages: ['review'] });
    expect(setSettings).toHaveBeenCalledWith({ ...base, skipStages: ['review'] });
  });

  it('shows the error and Retry on a failed save and reverts the control', async () => {
    routes['PUT /api/settings'] = () => ({ status: 400, json: { error: 'bad value', code: 'BAD_REQUEST' } });
    const { setSettings } = mount();
    const sw = await screen.findByRole('switch', { name: /Skip Design/ });
    fireEvent.click(sw);
    expect(await screen.findByText(/Couldn't save: bad value/)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Retry' })).toBeInTheDocument();
    expect(sw).not.toBeChecked();
    expect(setSettings).not.toHaveBeenCalled();
  });

  it('applies appearance immediately and reverts on failure', async () => {
    let fail!: () => void;
    routes['PUT /api/settings'] = () => new Promise((res) => { fail = () => res({ status: 500, json: { error: 'disk full' } }); });
    mount();
    fireEvent.click(screen.getByRole('radio', { name: 'Light' }));
    expect(html.getAttribute('data-theme')).toBe('light');
    fireEvent.click(screen.getByRole('radio', { name: 'Violet' }));
    expect(html.getAttribute('data-accent')).toBe('violet');
    fireEvent.click(screen.getByRole('radio', { name: 'Compact' }));
    expect(html.getAttribute('data-density')).toBe('compact');
    fireEvent.click(screen.getByRole('switch', { name: /Reduce motion/ }));
    expect(html.getAttribute('data-reduced-motion')).toBe('true');
    await act(async () => fail());
    await waitFor(() => expect(html.getAttribute('data-reduced-motion')).toBe('false'));
    expect(await screen.findByText(/Couldn't save appearance/)).toBeInTheDocument();
  });

  it('keeps the workspace section usable when connections fail', async () => {
    routes['GET /api/connections'] = () => ({ status: 500, json: { error: 'boom' } });
    mount();
    expect(await screen.findByText(/Couldn't check connections: boom/)).toBeInTheDocument();
    const retry = screen.getAllByRole('button', { name: 'Retry' });
    expect(retry.length).toBeGreaterThan(0);
    const sw = await screen.findByRole('switch', { name: /Skip Review/ });
    fireEvent.click(sw);
    await waitFor(() => expect(puts()).toHaveLength(1));
  });

  it('Use cheap models sends every listed role as haiku', async () => {
    mount({ ...base, models: { architect: 'opus' } });
    const btn = await screen.findByRole('button', { name: /Use cheap models/ });
    await waitFor(() => expect(btn).not.toBeDisabled());
    fireEvent.click(btn);
    await waitFor(() => expect(puts()).toHaveLength(1));
    expect(puts()[0].body).toEqual({ models: { architect: 'opus', lead: 'haiku', engineer: 'haiku', reviewer: 'haiku' } });
  });

  it('warns about a hidden default workflow without clearing it', async () => {
    mount({ ...base, defaultWorkflow: 'full-build' });
    expect(await screen.findByText(/“full-build” isn't available/)).toBeInTheDocument();
    expect(screen.getByRole('option', { name: 'full-build (unavailable)' })).toBeInTheDocument();
    expect(puts()).toHaveLength(0);
  });

  it('shows Claude status and runs the connection test', async () => {
    routes['POST /api/connections/claude/test'] = () => ({ json: { ok: true, message: 'Connection works', authMethod: 'cli_login', durationMs: 1800 } });
    mount();
    expect(await screen.findByText('Connected')).toBeInTheDocument();
    expect(screen.getByText('Connected via gh')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Test connection' }));
    expect(await screen.findByText(/Connection works \(1\.8 s/)).toBeInTheDocument();
  });

  it('shows a load error with Retry when settings are missing', async () => {
    mount(null);
    expect(screen.getByRole('button', { name: 'Retry' })).toBeInTheDocument();
    expect(screen.queryByRole('heading', { name: 'Appearance' })).toBeNull();
  });
});
