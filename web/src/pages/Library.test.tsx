import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { LibraryEditor } from './Library.tsx';
import { ToastHost } from '../components.tsx';

const agent = (name: string, group?: string) => ({ name, description: '', source: 'builtin', overrides: [], model: 'sonnet', tools: [], prompt: 'p', group });
afterEach(() => vi.unstubAllGlobals());

function stub(groups: unknown[], fail?: (call: string) => Response | undefined) {
  const calls: string[] = [];
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const call = `${init?.method ?? 'GET'} ${url} ${init?.body ?? ''}`.trim();
    calls.push(call);
    const failed = fail?.(call);
    if (failed) return failed;
    if (url === '/api/library') return new Response(JSON.stringify({ agents: [agent('engineer', 'Engineering'), agent('tester'), agent('writer')], groups }));
    if (call.startsWith('POST /api/library/groups {')) return new Response(JSON.stringify({ id: 'new-id', name: 'Fresh', agents: [] }));
    return new Response('{}');
  }));
  return calls;
}
const openMenu = async (name: string) => fireEvent.click(await screen.findByRole('button', { name }));
const item = (name: string | RegExp) => screen.getByRole('menuitem', { name });

describe('Library groups', () => {
  it('shows your groups first, ungrouped agents under built-in groups', async () => {
    stub([{ id: 'g1', name: 'Mine', agents: ['engineer'] }]);
    render(<LibraryEditor />);
    const mine = await screen.findByRole('region', { name: 'Mine' });
    expect(mine.textContent).toContain('engineer');
    expect(screen.getByRole('region', { name: 'Other' }).textContent).toContain('tester');
    expect(screen.queryByRole('region', { name: 'Engineering' })).toBeNull();
    expect(screen.queryByRole('combobox')).toBeNull();
    expect(document.body.textContent).not.toContain('No group of mine');
  });

  it('creates a group in a modal without window.prompt', async () => {
    const prompt = vi.spyOn(window, 'prompt');
    const calls = stub([]);
    render(<LibraryEditor />);
    fireEvent.click(await screen.findByRole('button', { name: /New group/ }));
    const create = screen.getByRole('button', { name: 'Create group' });
    expect((create as HTMLButtonElement).disabled).toBe(true);
    fireEvent.change(screen.getByLabelText('Name'), { target: { value: '  Fresh  ' } });
    fireEvent.click(create);
    await waitFor(() => expect(calls).toContain('POST /api/library/groups {"name":"Fresh"}'));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(prompt).not.toHaveBeenCalled();
  });

  it('moves an agent into a group, then out again', async () => {
    const calls = stub([{ id: 'g1', name: 'Mine', agents: [] }]);
    render(<><LibraryEditor /><ToastHost /></>);
    await openMenu('Move tester to a group');
    fireEvent.click(item('Mine'));
    await waitFor(() => expect(calls).toContain('POST /api/library/groups/g1/agents {"agent":"tester"}'));
    expect((await screen.findByText('Moved tester to Mine'))).toBeTruthy();
  });

  it('removes an agent from its group', async () => {
    const calls = stub([{ id: 'g1', name: 'Mine', agents: ['tester'] }]);
    render(<LibraryEditor />);
    await openMenu('Move tester to a group');
    expect((item('Mine') as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(item('Remove from group'));
    await waitFor(() => expect(calls).toContain('DELETE /api/library/groups/agents/tester'));
  });

  it('only offers Remove from group to agents in one of your groups', async () => {
    stub([{ id: 'g1', name: 'Mine', agents: [] }]);
    render(<LibraryEditor />);
    await openMenu('Move writer to a group');
    expect(screen.queryByRole('menuitem', { name: 'Remove from group' })).toBeNull();
  });

  it('creates a group from an agent menu and moves the agent into it', async () => {
    const calls = stub([]);
    render(<LibraryEditor />);
    await openMenu('Move writer to a group');
    fireEvent.click(item('New group…'));
    fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Fresh' } });
    fireEvent.click(screen.getByRole('button', { name: 'Create group' }));
    await waitFor(() => expect(calls).toContain('POST /api/library/groups/new-id/agents {"agent":"writer"}'));
  });

  it('renames a group', async () => {
    const calls = stub([{ id: 'g1', name: 'Mine', agents: [] }]);
    render(<LibraryEditor />);
    await openMenu('Actions for group Mine');
    fireEvent.click(item('Rename'));
    const input = screen.getByLabelText('Name') as HTMLInputElement;
    expect(input.value).toBe('Mine');
    fireEvent.change(input, { target: { value: 'Crew' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(calls).toContain('PATCH /api/library/groups/g1 {"name":"Crew"}'));
  });

  it('asks before deleting a group', async () => {
    const confirm = vi.spyOn(window, 'confirm');
    const calls = stub([{ id: 'g1', name: 'Mine', agents: ['tester'] }]);
    render(<LibraryEditor />);
    await openMenu('Actions for group Mine');
    fireEvent.click(item('Delete group'));
    const dialog = screen.getByRole('dialog');
    expect(dialog.textContent).toContain('Its 1 agent stays in the Library');
    expect(calls.some((c) => c.startsWith('DELETE'))).toBe(false);
    fireEvent.click(within(dialog).getByRole('button', { name: 'Delete group' }));
    await waitFor(() => expect(calls).toContain('DELETE /api/library/groups/g1'));
    expect(confirm).not.toHaveBeenCalled();
  });

  it('shows a duplicate-name error from the list (any case, built-in names too) without calling the server', async () => {
    const calls = stub([{ id: 'g1', name: 'Mine', agents: [] }]);
    render(<LibraryEditor />);
    fireEvent.click(await screen.findByRole('button', { name: /New group/ }));
    fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'mine' } });
    fireEvent.click(screen.getByRole('button', { name: 'Create group' }));
    expect(screen.getByText('A group named “mine” already exists')).toBeTruthy();
    expect(screen.getByLabelText('Name').getAttribute('aria-invalid')).toBe('true');
    fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Quality' } });
    fireEvent.click(screen.getByRole('button', { name: 'Create group' }));
    expect(screen.getByText('A group named “Quality” already exists')).toBeTruthy();
    expect(calls.some((c) => c.startsWith('POST'))).toBe(false);
  });

  it('keeps the modal open and shows a server error', async () => {
    stub([], (c) => (c.startsWith('POST /api/library/groups') ? new Response(JSON.stringify({ error: 'group exists' }), { status: 409 }) : undefined));
    render(<LibraryEditor />);
    fireEvent.click(await screen.findByRole('button', { name: /New group/ }));
    fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Dup' } });
    fireEvent.click(screen.getByRole('button', { name: 'Create group' }));
    expect(await screen.findByText('group exists')).toBeTruthy();
    expect(screen.getByRole('dialog')).toBeTruthy();
  });
});
