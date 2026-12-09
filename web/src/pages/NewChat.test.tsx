import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { BoardPage } from './Board.tsx';
import { ProjectPage } from './Project.tsx';
import { Palette } from './Palette.tsx';
import { UiContext, type Ui } from '../ui.tsx';
import type { ChatMessage } from '../api.ts';

type Resp = { status?: number; json: unknown };
let routes: Record<string, (body: any) => Resp>;
let calls: { key: string; body: any }[];

const proj = (id: string) => ({ id, name: `P-${id}`, path: `/tmp/${id}`, exists: true });
const run = (id: string, projectId: string) => ({ id, projectId, prompt: 'x', status: 'running', branch: 'b/main', updatedAt: '2026-01-01T00:00:00Z', invocations: [] });

beforeEach(() => {
  calls = [];
  routes = {
    'POST /api/projects/b/chats': () => ({ json: { id: 'c1', title: 'New chat', updatedAt: '2026-01-01' } }),
    'POST /api/projects/a/chats': () => ({ json: { id: 'c9', title: 'New chat', updatedAt: '2026-01-01' } }),
    'GET /api/projects/a/chats': () => ({ json: [] }),
    'GET /api/projects/b/chats': () => ({ json: [] }),
  };
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const key = `${init?.method ?? 'GET'} ${url}`;
    calls.push({ key, body: init?.body ? JSON.parse(init.body as string) : undefined });
    const h = routes[key];
    if (!h) return new Response(JSON.stringify({ error: `no route ${key}` }), { status: 404 });
    const r = h(calls[calls.length - 1].body);
    return new Response(JSON.stringify(r.json), { status: r.status ?? 200 });
  }));
  window.history.replaceState(null, '', '/');
});
afterEach(() => vi.unstubAllGlobals());

function ui(over: Partial<Ui> = {}): Ui {
  return { projects: [proj('a'), proj('b')], runs: [run('r1', 'b')], addProject: vi.fn(), openPalette: () => {}, toggleNav: () => {}, reloadProjects: () => {}, settings: null, setSettings: () => {}, ...over } as unknown as Ui;
}
const withUi = (u: Ui, el: React.ReactElement) => render(<UiContext.Provider value={u}>{el}</UiContext.Provider>);
const chatPosts = () => calls.filter((c) => /^POST \/api\/projects\/\w+\/chats$/.test(c.key)).map((c) => c.key);

describe('New chat entry points', () => {
  it('Board has neither New task nor New chat in its top bar', () => {
    withUi(ui(), <BoardPage />);
    expect(screen.queryByText(/new task/i)).toBeNull();
    expect(screen.queryByRole('button', { name: 'New chat' })).toBeNull();
  });

  it('Board with no projects opens Add project and creates no chat', async () => {
    const u = ui({ projects: [], runs: [] });
    withUi(u, <BoardPage />);
    fireEvent.click(screen.getByRole('button', { name: 'Add project' }));
    expect(u.addProject).toHaveBeenCalled();
    expect(chatPosts()).toEqual([]);
  });

  it('Project page shows New chat for its project', async () => {
    withUi(ui(), <ProjectPage id="a" tab="board" />);
    expect(screen.queryByLabelText('New task')).toBeNull();
    fireEvent.click(screen.getAllByRole('button', { name: 'New chat' })[0]);
    await waitFor(() => expect(window.location.pathname).toBe('/projects/a/chat/new'));
    expect(chatPosts()).toEqual([]);
  });

  it('palette lists New chat, not New task, and runs it', async () => {
    const onClose = vi.fn();
    withUi(ui(), <Palette onClose={onClose} />);
    expect(screen.queryByText('New task')).toBeNull();
    fireEvent.click(screen.getByText('New chat'));
    await waitFor(() => expect(window.location.pathname).toBe('/projects/b/chat/new'));
    expect(chatPosts()).toEqual([]);
  });

  it('opening a project shows a draft: no chat is created or listed until the first send', async () => {
    const { ChatTab } = await import('./Chat.tsx');
    routes['POST /api/projects/a/chats/c9/messages'] = () => ({ json: { message: { id: 'm1', kind: 'user', text: 'hi', createdAt: '2026-01-01' } } });
    routes['GET /api/projects/a/chats/c9'] = () => ({ json: { chat: { id: 'c9', title: 'hi', updatedAt: '2026-01-01' }, messages: [] } });
    withUi(ui(), <ChatTab projectId="a" />);
    await screen.findByText('No chats yet');
    expect(chatPosts()).toEqual([]);
    fireEvent.change(screen.getByLabelText('Message'), { target: { value: 'hi' } });
    fireEvent.click(screen.getByRole('button', { name: 'Send' }));
    await waitFor(() => expect(window.location.pathname).toBe('/projects/a/chat/c9'));
    expect(chatPosts()).toEqual(['POST /api/projects/a/chats']);
    expect(calls.some((c) => c.key === 'POST /api/projects/a/chats/c9/messages' && c.body.text === 'hi')).toBe(true);
  });

  it('Start on a chat proposal creates a run through the start endpoint', async () => {
    const { ChatTab } = await import('./Chat.tsx');
    const proposal: ChatMessage = {
      id: 'm1', kind: 'proposal', createdAt: '2026-01-01',
      proposal: { id: 'p1', kind: 'run', prompt: 'Do it', status: 'pending' },
    } as unknown as ChatMessage;
    routes['GET /api/projects/a/chats'] = () => ({ json: [{ id: 'c1', title: 'T', updatedAt: '2026-01-01' }] });
    routes['GET /api/projects/a/chats/c1'] = () => ({ json: { chat: { id: 'c1', title: 'T', updatedAt: '2026-01-01' }, messages: [proposal] } });
    routes['GET /api/projects/a/chats/c1/messages'] = routes['GET /api/projects/a/chats/c1'];
    routes['POST /api/projects/a/chats/c1/proposals/p1/start'] = () => ({ json: { message: { ...proposal, proposal: { ...(proposal as any).proposal, status: 'started', runId: 'run-1' } } } });
    withUi(ui(), <ChatTab projectId="a" chatId="c1" />);
    fireEvent.click(await screen.findByRole('button', { name: /Start/ }));
    await waitFor(() => expect(calls.some((c) => c.key === 'POST /api/projects/a/chats/c1/proposals/p1/start')).toBe(true));
    expect(calls.find((c) => c.key.endsWith('/start'))!.body.prompt).toBe('Do it');
  });
});
