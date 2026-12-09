import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { ChatTab } from './Chat.tsx';
import { CreateChat } from './CreateChat.tsx';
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
  lib = { agents: [{ name: 'engineer' }] };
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

describe('chat composer', () => {
  it('has no model picker: chat always uses the built-in agent and its configured model', async () => {
    mount();
    await screen.findByLabelText('Send');
    expect(screen.queryByLabelText('Chat model')).toBeNull();
  });

});

describe('generate model', () => {
  it('has no model picker and sends no model', async () => {
    render(<UiContext.Provider value={ui}><CreateChat projectId="p" existingNames={[]} onOpen={() => {}} onDone={() => {}} onBack={() => {}} /></UiContext.Provider>);
    expect(screen.queryByRole('combobox', { name: 'Model' })).toBeNull();
    fireEvent.change(screen.getByRole('textbox'), { target: { value: 'a reviewer' } });
    fireEvent.click(screen.getByRole('button', { name: /Build/ }));
    await waitFor(() => expect(calls.some((c) => c.key === 'POST /api/library/generate')).toBe(true));
    const body = calls.find((c) => c.key === 'POST /api/library/generate')!.body;
    expect('model' in body).toBe(false);
  });
});

describe('agent label', () => {
  it('names the orchestrator and leaves other agents as they are', () => {
    expect(agentLabel('orchestrator')).toBe('Orchestrator');
    expect(agentLabel('engineer')).toBe('engineer');
    render(<AgentIcon name="engineer" />);
    expect(screen.getByTitle('engineer')).toBeInTheDocument();
  });
});
