import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { LibraryEditor } from './Library.tsx';

const agent = (name: string, group?: string) => ({ name, description: '', source: 'builtin', overrides: [], model: 'sonnet', tools: [], prompt: 'p', group });
afterEach(() => vi.unstubAllGlobals());

function stub(groups: unknown[]) {
  const calls: string[] = [];
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    calls.push(`${init?.method ?? 'GET'} ${url} ${init?.body ?? ''}`.trim());
    if (url === '/api/library') return new Response(JSON.stringify({ agents: [agent('engineer', 'Engineering'), agent('tester'), agent('writer')], groups }));
    return new Response('{}');
  }));
  return calls;
}

describe('Library groups', () => {
  it('shows your groups first, ungrouped agents under built-in groups', async () => {
    stub([{ id: 'g1', name: 'Mine', agents: ['engineer'] }]);
    render(<LibraryEditor />);
    const mine = await screen.findByRole('region', { name: 'Mine' });
    expect(mine.textContent).toContain('engineer');
    expect(screen.getByRole('region', { name: 'Other' }).textContent).toContain('tester');
    expect(screen.queryByRole('region', { name: 'Engineering' })).toBeNull();
  });

  it('assigns an agent to a group and creates a group', async () => {
    const calls = stub([{ id: 'g1', name: 'Mine', agents: [] }]);
    render(<LibraryEditor />);
    fireEvent.change(await screen.findByLabelText('Group for tester'), { target: { value: 'g1' } });
    await waitFor(() => expect(calls).toContain('POST /api/library/groups/g1/agents {"agent":"tester"}'));
    vi.spyOn(window, 'prompt').mockReturnValue('Fresh');
    fireEvent.click(screen.getByRole('button', { name: /New group/ }));
    await waitFor(() => expect(calls).toContain('POST /api/library/groups {"name":"Fresh"}'));
  });

  it('shows a duplicate-name error', async () => {
    stub([]);
    render(<LibraryEditor />);
    await screen.findByRole('button', { name: /New group/ });
    vi.stubGlobal('fetch', vi.fn(async () => new Response(JSON.stringify({ error: 'group exists' }), { status: 409 })));
    vi.spyOn(window, 'prompt').mockReturnValue('Dup');
    fireEvent.click(screen.getByRole('button', { name: /New group/ }));
    expect((await screen.findByRole('alert')).textContent).toContain('group exists');
  });
});
