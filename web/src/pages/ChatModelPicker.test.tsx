import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { ChatTab } from './Chat.tsx';
import { GenerateStart } from './GenerateStart.tsx';
import { AgentIcon, agentLabel } from '../icons.tsx';
import { UiContext, type Ui } from '../ui.tsx';

type Resp = { status?: number; json: unknown };
let routes: Record<string, (body: any) => Resp>;
let calls: { key: string; body: any }[];
let chat: any;
let lib: any;

beforeEach(() => {
  calls = [];
  chat = { id: 'c1', title: 'T', createdAt: '2026-01-01', updatedAt: '2026-01-01', model: null, effectiveModel: 'sonnet' };
  lib = { agents: [{ name: 'engineer' }], workflows: [{ name: 'quick' }], errors: [] };
  routes = {
    'GET /api/projects/p/chats': () => ({ json: [chat] }),
    'GET /api/projects/p/chats/c1': () => ({ json: { chat, messages: [] } }),
    'GET /api/library?project=p': () => ({ json: lib }),
    'PATCH /api/projects/p/chats/c1': (b) => { chat = { ...chat, model: b.model, effectiveModel: b.model ?? 'sonnet' }; return { json: chat }; },
    'POST /api/library/generate': () => ({ status: 500, json: { error: 'stop' } }),
  };
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const key = `${init?.method ?? 'GET'} ${url}`;
    const body = init?.body ? JSON.parse(init.body as string) : undefined;
    calls.push({ key, body });
    const h = routes[key];
    if (!h) return new Response(JSON.stringify({ error: `no route ${key}` }), { status: 404 });
    const r = h(body);
    return new Response(JSON.stringify(r.json), { status: r.status ?? 200 });
  }));
  localStorage.clear();
});
afterEach(() => vi.unstubAllGlobals());

const ui = { projects: [{ id: 'p', name: 'P', path: '/p', exists: true }], runs: [], settings: { chatModel: 'haiku', models: {}, defaultModel: null }, setSettings: () => {} } as unknown as Ui;
const mount = () => render(<UiContext.Provider value={ui}><ChatTab projectId="p" chatId="c1" /></UiContext.Provider>);
const patches = () => calls.filter((c) => c.key.startsWith('PATCH'));

describe('chat model picker', () => {
  it('shows the server default, PATCHes a choice and clears it', async () => {
    mount();
    const sel = (await screen.findByLabelText('Chat model')) as HTMLSelectElement;
    await waitFor(() => expect(sel).not.toBeDisabled());
    expect(screen.getByRole('option', { name: 'Default (Sonnet 5.5)' })).toBeInTheDocument();
    fireEvent.change(sel, { target: { value: 'haiku' } });
    await waitFor(() => expect(patches()).toHaveLength(1));
    expect(patches()[0].body).toEqual({ model: 'haiku' });
    await waitFor(() => expect(sel.value).toBe('haiku'));
    fireEvent.change(sel, { target: { value: '' } });
    await waitFor(() => expect(patches()).toHaveLength(2));
    expect(patches()[1].body).toEqual({ model: null });
  });

  it('takes the value from summary.model and reverts with an error on failure', async () => {
    chat.model = 'opus';
    routes['PATCH /api/projects/p/chats/c1'] = () => ({ status: 400, json: { error: 'bad model' } });
    mount();
    const sel = (await screen.findByLabelText('Chat model')) as HTMLSelectElement;
    await waitFor(() => expect(sel.value).toBe('opus'));
    fireEvent.change(sel, { target: { value: 'haiku' } });
    expect(await screen.findByText(/bad model/)).toBeInTheDocument();
    expect(sel.value).toBe('opus');
  });

  it('is disabled while compacting', async () => {
    chat.compacting = true;
    mount();
    const sel = await screen.findByLabelText('Chat model');
    await waitFor(() => expect(screen.getByLabelText('Message')).toBeInTheDocument());
    expect(sel).toBeDisabled();
  });

  it('shows the empty-library note only when both lists are empty', async () => {
    lib = { agents: [], workflows: [], errors: [] };
    const { unmount } = mount();
    expect(await screen.findByText(/Your library is empty/)).toBeInTheDocument();
    expect(screen.queryByText('Add a dark-mode toggle')).toBeNull();
    unmount();
    lib = { agents: [], workflows: [{ name: 'quick' }], errors: [] };
    mount();
    await screen.findByText('Add a dark-mode toggle');
    expect(screen.queryByText(/Your library is empty/)).toBeNull();
  });
});

describe('generate default model', () => {
  it('omits model from the request when Default is selected', async () => {
    render(<UiContext.Provider value={ui}><GenerateStart kind="agent" projectId="p" onGenerated={() => {}} onManual={() => {}} onCancel={() => {}} /></UiContext.Provider>);
    expect(screen.getByRole('option', { name: 'Default (Haiku 4.5)' })).toBeInTheDocument();
    fireEvent.change(screen.getByRole('textbox'), { target: { value: 'a reviewer' } });
    fireEvent.click(screen.getByRole('button', { name: /Generate/ }));
    await waitFor(() => expect(calls.some((c) => c.key === 'POST /api/library/generate')).toBe(true));
    const body = calls.find((c) => c.key === 'POST /api/library/generate')!.body;
    expect('model' in body).toBe(false);
  });
});

describe('triage label', () => {
  it('never shows the agent name for the triage stage', () => {
    expect(agentLabel('pilot', 'triage')).toBe('Triage');
    expect(agentLabel('lead', 'triage')).toBe('Triage');
    expect(agentLabel('lead', 'build')).toBe('lead');
    render(<AgentIcon name="pilot" stageId="triage" />);
    expect(screen.getByTitle('Triage')).toBeInTheDocument();
    expect(screen.queryByTitle('pilot')).toBeNull();
  });
});
