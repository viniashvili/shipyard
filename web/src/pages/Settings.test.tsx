import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { SettingsPage } from './Settings.tsx';
import { landingTarget } from '../App.tsx';
import { UiContext, type Ui } from '../ui.tsx';
import { ToastHost } from '../components.tsx';
import type { Settings } from '../types.ts';

const base: Settings = {
  libraryMode: 'starter', onboardingCompleted: true, defaultWorkflow: 'auto', models: {}, skipStages: [],
  theme: 'dark', accent: 'blue', density: 'comfortable', fontSize: 'medium', reducedMotion: false,
  defaultModel: null, maxParallelRuns: 6, confirmDestructive: true, landingPage: 'runs',
};
const modes = {
  empty: { agents: [], workflows: [] },
  starter: { agents: ['engineer', 'reviewer'], workflows: ['quick', 'bugfix', 'feature'] },
  full: { agents: ['engineer', 'reviewer', 'architect', 'designer'], workflows: ['quick', 'bugfix', 'feature', 'full-build'] },
};
const library = {
  agents: ['engineer', 'reviewer'].map((name) => ({ name, description: '', tools: [], prompt: '', source: 'builtin', path: '', overrides: [] })),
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

function mount(settings: Settings | null = base, group = 'workspace') {
  const setSettings = vi.fn();
  const ui = { settings, setSettings, projects: [], runs: [], toggleNav: () => {}, openPalette: () => {} } as unknown as Ui;
  render(<UiContext.Provider value={ui}><SettingsPage group={group} /><ToastHost /></UiContext.Provider>);
  return { setSettings };
}
const puts = () => calls.filter((c) => c.key === 'PUT /api/settings');
const html = document.documentElement;

describe('SettingsPage', () => {
  it('renders the workspace group with mode counts, and the group nav', async () => {
    mount();
    for (const n of ['Built-in agents and workflows', 'New runs', 'Models']) expect(screen.getByRole('heading', { name: n })).toBeInTheDocument();
    expect(await screen.findByText('0 agents · 0 workflows')).toBeInTheDocument();
    expect(screen.getByText('2 agents · 3 workflows')).toBeInTheDocument();
    expect(screen.getByText('4 agents · 4 workflows')).toBeInTheDocument();
    expect(screen.getByText('Active')).toBeInTheDocument();
    const nav = screen.getByRole('navigation', { name: 'Settings groups' });
    expect(Array.from(nav.querySelectorAll('a')).map((a) => a.textContent)).toEqual(['General', 'Workspace', 'Connections']);
    expect(nav.querySelector('[aria-current="page"]')?.textContent).toBe('Workspace');
    expect(nav.querySelectorAll('a')).toHaveLength(3);
    expect(screen.queryByText('Usage')).toBeNull();
  });

  it('shows one group at a time and falls back to General', () => {
    mount(base, 'bogus');
    expect(screen.getByRole('heading', { name: 'Appearance' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Behaviour' })).toBeInTheDocument();
    expect(screen.queryByRole('heading', { name: 'Models' })).toBeNull();
  });

  it('saves the practical settings and sends only the changed key', async () => {
    mount(base, 'general');
    fireEvent.change(screen.getByLabelText('Open on'), { target: { value: 'chat' } });
    await waitFor(() => expect(puts()).toHaveLength(1));
    expect(puts()[0].body).toEqual({ landingPage: 'chat' });
    fireEvent.click(screen.getByRole('switch', { name: /Confirm before deleting/ }));
    await waitFor(() => expect(puts()).toHaveLength(2));
    expect(puts()[1].body).toEqual({ confirmDestructive: false });
  });

  it('saves the fallback model and the parallel limit', async () => {
    mount();
    fireEvent.change(await screen.findByLabelText('Fallback model'), { target: { value: 'haiku' } });
    await waitFor(() => expect(puts()).toHaveLength(1));
    expect(puts()[0].body).toEqual({ defaultModel: 'haiku' });
    fireEvent.change(screen.getByLabelText('Parallel agents'), { target: { value: '12' } });
    await waitFor(() => expect(puts()).toHaveLength(2));
    expect(puts()[1].body).toEqual({ maxParallelRuns: 12 });
  });

  it('shows General for a stale /settings/usage link', () => {
    mount(base, 'usage');
    expect(screen.getByRole('heading', { name: 'Appearance' })).toBeInTheDocument();
    expect(screen.queryByText(/credits|spend/i)).toBeNull();
  });

  it('picks the landing page', () => {
    const projects = [{ id: 'a' }, { id: 'b' }] as never;
    const runs = [{ projectId: 'b' }] as never;
    expect(landingTarget('runs', projects, runs, '/library')).toBeNull();
    expect(landingTarget('chat', projects, runs, null)).toBe('/projects/b');
    expect(landingTarget('chat', [], [], null)).toBeNull();
    expect(landingTarget('last', projects, runs, '/library')).toBe('/library');
    expect(landingTarget('last', projects, runs, '/')).toBeNull();
    expect(landingTarget('last', projects, runs, 'http://evil')).toBeNull();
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
    mount(base, 'general');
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

  it('lists Graphite (default) first and applies graphite and silver', async () => {
    routes['PUT /api/settings'] = () => ({ status: 200, json: base });
    mount(base, 'general');
    const themes = screen.getByRole('radiogroup', { name: /Theme/ });
    expect(Array.from(themes.querySelectorAll('[role=radio]')).map((r) => r.textContent?.trim())).toEqual(['Graphite (default)', 'Light', 'Dark', 'System']);
    expect(themes.querySelector('.theme-chip')).not.toBeNull();
    fireEvent.click(screen.getByRole('radio', { name: /Graphite/ }));
    expect(html.getAttribute('data-theme')).toBe('graphite');
    fireEvent.click(screen.getByRole('radio', { name: 'Silver' }));
    expect(html.getAttribute('data-accent')).toBe('silver');
  });

  it('keeps the page usable when connections fail', async () => {
    routes['GET /api/connections'] = () => ({ status: 500, json: { error: 'boom' } });
    mount(base, 'connections');
    expect(await screen.findByText(/Couldn't check connections: boom/)).toBeInTheDocument();
    expect(screen.getAllByRole('button', { name: 'Retry' }).length).toBeGreaterThan(0);
    // The nav still works, so the other groups stay reachable.
    expect(screen.getByRole('link', { name: 'Workspace' })).toBeInTheDocument();
  });

  it('Use cheap models sends every listed role as haiku', async () => {
    mount({ ...base, models: { architect: 'opus' } });
    const btn = await screen.findByRole('button', { name: /Use cheap models/ });
    await waitFor(() => expect(btn).not.toBeDisabled());
    fireEvent.click(btn);
    await waitFor(() => expect(puts()).toHaveLength(1));
    expect(puts()[0].body).toEqual({ models: { architect: 'opus', engineer: 'haiku', reviewer: 'haiku' } });
  });

  it('warns about a hidden default workflow without clearing it', async () => {
    mount({ ...base, defaultWorkflow: 'full-build' });
    expect(await screen.findByText(/“full-build” isn't available/)).toBeInTheDocument();
    expect(screen.getByRole('option', { name: 'full-build (unavailable)' })).toBeInTheDocument();
    expect(puts()).toHaveLength(0);
  });

  it('shows Claude status and runs the connection test', async () => {
    routes['POST /api/connections/claude/test'] = () => ({ json: { ok: true, message: 'Connection works', authMethod: 'cli_login', durationMs: 1800 } });
    mount(base, 'connections');
    expect(await screen.findByText('Connected')).toBeInTheDocument();
    expect(screen.getByText('Connected via gh')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Test connection' }));
    expect(await screen.findByText(/Connection works \(1\.8 s, Claude subscription\)/)).toBeInTheDocument();
  });

  it('signed out: shows claude auth login and never mentions an API key', async () => {
    routes['GET /api/connections'] = () => ({ json: { ...connections, claude: { installed: true, version: '2.0.0', authenticated: false, authMethod: 'none' } } });
    mount(base, 'connections');
    expect(await screen.findByText('Not signed in')).toBeInTheDocument();
    expect(screen.getByText('claude auth login')).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/api key/i);
  });

  it('shows a Claude warning as a warning note, not an error, and stays Connected', async () => {
    const warning = 'ANTHROPIC_API_KEY is set in your environment. Shipyard ignores it and uses your Claude subscription login.';
    routes['GET /api/connections'] = () => ({ json: { ...connections, claude: { ...connections.claude, warning } } });
    mount(base, 'connections');
    const note = await screen.findByText(warning);
    expect(note.closest('.note.warn')).not.toBeNull();
    expect(note.closest('.note.bad')).toBeNull();
    expect(screen.getByText('Connected')).toBeInTheDocument();
  });

  it('shows a load error with Retry when settings are missing', async () => {
    mount(null);
    expect(screen.getByRole('button', { name: 'Retry' })).toBeInTheDocument();
    expect(screen.queryByRole('heading', { name: 'Models' })).toBeNull();
  });

  it('keeps the nav and scroll container mounted and resets scroll when the group changes', async () => {
    const ui = { settings: base, setSettings: vi.fn(), projects: [], runs: [], toggleNav: () => {}, openPalette: () => {} } as unknown as Ui;
    const tree = (g: string) => <UiContext.Provider value={ui}><SettingsPage group={g} /></UiContext.Provider>;
    const { container, rerender } = render(tree('general'));
    const nav = container.querySelector('.settings-nav');
    const scroll = container.querySelector('.settings-body') as HTMLElement;
    scroll.scrollTo = vi.fn() as never;
    rerender(tree('connections'));
    expect(container.querySelector('.settings-nav')).toBe(nav);
    expect(container.querySelector('.settings-body')).toBe(scroll);
    expect(scroll.scrollTo).toHaveBeenCalledWith({ top: 0 });
    expect(container.querySelector('.conn-list')).not.toBeNull();
  });

  it('saves the chat model, clears it with Default, and reverts on error', async () => {
    mount();
    const sel = await screen.findByLabelText('Chat model');
    fireEvent.change(sel, { target: { value: 'haiku' } });
    await waitFor(() => expect(puts()).toHaveLength(1));
    expect(puts()[0].body).toEqual({ chatModel: 'haiku' });
    fireEvent.change(sel, { target: { value: '' } });
    await waitFor(() => expect(puts()).toHaveLength(2));
    expect(puts()[1].body).toEqual({ chatModel: null });
    routes['PUT /api/settings'] = () => ({ status: 400, json: { error: 'nope' } });
    fireEvent.change(sel, { target: { value: 'opus' } });
    expect(await screen.findByText(/Couldn't save/)).toBeInTheDocument();
    expect((sel as HTMLSelectElement).value).toBe('');
  });

  it('hints which model chat will use, including the models.lead-only case', async () => {
    mount({ ...base, chatModel: 'haiku' });
    expect(await screen.findByText(/Chat will use Haiku 4.5\./)).toBeInTheDocument();
    expect(screen.getByLabelText('Chat model')).toHaveAccessibleDescription(/Chat will use Haiku 4.5/);
  });

  it('uses the legacy models.lead value for the hint without showing a lead row or warning', async () => {
    mount({ ...base, models: { lead: 'opus' } });
    expect(await screen.findByText(/Chat will use Opus 5.5\./)).toBeInTheDocument();
    expect((screen.getByLabelText('Chat model') as HTMLSelectElement).value).toBe('');
    await screen.findByLabelText('engineer');
    expect(screen.queryByLabelText('lead')).toBeNull();
    expect(screen.queryByText(/saved but unused/)).toBeNull();
  });

  it('empty mode card shows nothing built in', async () => {
    mount({ ...base, libraryMode: 'empty' });
    expect(await screen.findByText('0 agents · 0 workflows')).toBeInTheDocument();
    expect(screen.getByText('Nothing built in.')).toBeInTheDocument();
    expect(screen.queryByText(/lead/i)).toBeNull();
  });
});
