import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { SkillsEditor, SkillPicker, skillBody } from './Skills.tsx';
import { ToastHost } from '../components.tsx';

afterEach(() => vi.unstubAllGlobals());

const skill = (name: string, attachedTo: string[] = []) => ({ name, description: `about ${name}`, scripts: [], source: null, attachedTo });
function stub(skills: unknown[], extra?: (call: string) => Response | undefined) {
  const calls: string[] = [];
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const call = `${init?.method ?? 'GET'} ${url} ${init?.body ?? ''}`.trim();
    calls.push(call);
    const r = extra?.(call);
    if (r) return r;
    if (url === '/api/library/skills') return new Response(JSON.stringify({ skills }));
    return new Response('{}');
  }));
  return calls;
}

describe('Skills page', () => {
  it('shows the empty state', async () => {
    stub([]);
    render(<SkillsEditor />);
    expect(await screen.findByText('No skills yet')).toBeTruthy();
    expect(screen.getAllByRole('button', { name: /Create|Install from GitHub/ })).toHaveLength(4);
  });

  it('Create opens the write form and switches to AI generation', async () => {
    stub([skill('a')]);
    render(<SkillsEditor />);
    fireEvent.click(await screen.findByRole('button', { name: /Create/ }));
    expect(screen.getByRole('tab', { name: 'Write it' }).getAttribute('aria-selected')).toBe('true');
    expect(screen.getByLabelText('Name')).toBeTruthy();
    fireEvent.click(screen.getByRole('tab', { name: 'Generate with AI' }));
    expect(screen.getByLabelText('Describe what the skill should teach')).toBeTruthy();
    expect(screen.queryByRole('menuitem')).toBeNull();
  });

  it('lists cards with usage and deletes through a Modal, not window.confirm', async () => {
    const confirm = vi.spyOn(window, 'confirm');
    const calls = stub([skill('release', ['qa', 'backend']), skill('lonely')], (c) =>
      c.startsWith('GET /api/library/skills/release')
        ? new Response(JSON.stringify({ ...skill('release', ['qa', 'backend']), skillMd: '---\nname: release\n---\n\nSteps', files: ['SKILL.md'] }))
        : undefined);
    render(<><SkillsEditor /><ToastHost /></>);
    expect((await screen.findByLabelText('Edit release')).textContent).toContain('In use by 2 agents');
    expect(screen.getByLabelText('Edit lonely').textContent).toContain('Not used yet');
    fireEvent.click(screen.getByLabelText('Edit release'));
    fireEvent.click(await screen.findByRole('button', { name: /Delete skill/ }));
    expect(await screen.findByText(/used by 2 agents \(qa, backend\)/)).toBeTruthy();
    fireEvent.click(screen.getAllByRole('button', { name: 'Delete skill' }).at(-1)!);
    await waitFor(() => expect(calls).toContain('DELETE /api/library/skills/release?force=true'));
    expect(confirm).not.toHaveBeenCalled();
  });

  it('installs in two steps and shows backend errors inline', async () => {
    const calls = stub([], (c) => {
      if (c.startsWith('POST /api/library/skills/preview')) {
        return c.includes('bad') ? new Response(JSON.stringify({ error: "Couldn't reach GitHub." }), { status: 400 })
          : new Response(JSON.stringify({ id: 'p1', source: 'x', resolved: 'github.com/o/r', sha: 'abcdef123', skills: [
            { name: 'a', description: 'da', skillMd: 'x', files: [], scripts: [], exists: false },
            { name: 'b', description: 'db', skillMd: 'x', files: [], scripts: ['run.sh'], exists: true }] }));
      }
      if (c.startsWith('POST /api/library/skills/install')) return new Response(JSON.stringify({ installed: ['a'], skipped: [] }));
    });
    render(<SkillsEditor />);
    fireEvent.click(await screen.findByRole('button', { name: /Install from GitHub/ }));
    const input = screen.getByLabelText('GitHub URL');
    fireEvent.change(input, { target: { value: 'bad' } });
    fireEvent.click(screen.getByRole('button', { name: 'Preview' }));
    expect((await screen.findByRole('alert')).textContent).toContain("Couldn't reach GitHub.");
    fireEvent.change(input, { target: { value: 'https://github.com/o/r' } });
    fireEvent.click(screen.getByRole('button', { name: 'Preview' }));
    expect(await screen.findByText('Already in your library')).toBeTruthy();
    expect(calls.filter((c) => c.includes('/install'))).toHaveLength(0);
    const cb = (n: string) => screen.getByRole('checkbox', { name: new RegExp(`^${n}`) }) as HTMLInputElement;
    expect(cb('a').checked).toBe(false);
    expect((screen.getByRole('button', { name: 'Install 0 skills' }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByRole('button', { name: 'Check all' }));
    expect(cb('a').checked).toBe(true);
    expect(cb('b').checked).toBe(false);
    fireEvent.click(screen.getByRole('button', { name: 'Uncheck all' }));
    expect(cb('a').checked).toBe(false);
    fireEvent.click(cb('a'));
    fireEvent.click(screen.getByRole('button', { name: 'Install 1 skill' }));
    await waitFor(() => expect(calls.some((c) => c.includes('/install') && c.includes('"names":["a"]') && c.includes('"previewId":"p1"'))).toBe(true));
  });
});

describe('Install filter', () => {
  it('filters, keeps picks, and check all only touches visible skills', async () => {
    const calls = stub([], (c) => {
      if (c.startsWith('POST /api/library/skills/preview')) {
        return new Response(JSON.stringify({ id: 'p1', source: 'x', resolved: 'github.com/o/r', sha: 'abcdef123', skills: [
          { name: 'alpha', description: 'Deploy things', skillMd: 'x', files: [], scripts: [], exists: false },
          { name: 'beta', description: 'Write docs', skillMd: 'x', files: [], scripts: [], exists: false },
          { name: 'gamma', description: 'More docs', skillMd: 'x', files: [], scripts: [], exists: false }] }));
      }
      if (c.startsWith('POST /api/library/skills/install')) return new Response(JSON.stringify({ installed: [], skipped: [] }));
    });
    render(<SkillsEditor />);
    fireEvent.click(await screen.findByRole('button', { name: /Install from GitHub/ }));
    fireEvent.change(screen.getByLabelText('GitHub URL'), { target: { value: 'https://github.com/o/r' } });
    fireEvent.click(screen.getByRole('button', { name: 'Preview' }));
    const cb = (n: string) => screen.queryByRole('checkbox', { name: new RegExp(`^${n}`) }) as HTMLInputElement | null;
    const search = await screen.findByLabelText('Filter skills');
    fireEvent.click(cb('alpha')!);
    fireEvent.change(search, { target: { value: 'DOCS' } });
    expect(cb('alpha')).toBeNull();
    expect(cb('beta')).toBeTruthy();
    expect(cb('gamma')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Check all' }));
    expect(screen.getByText('3 selected')).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Uncheck all' })).toBeTruthy();
    fireEvent.change(search, { target: { value: 'beta' } });
    fireEvent.click(screen.getByRole('button', { name: 'Uncheck all' }));
    expect(screen.getByText('2 selected')).toBeTruthy();
    fireEvent.change(search, { target: { value: 'zzz' } });
    expect(screen.getByText(/No skills match/)).toBeTruthy();
    fireEvent.change(search, { target: { value: '' } });
    expect(cb('alpha')!.checked).toBe(true);
    expect(cb('beta')!.checked).toBe(false);
    expect(cb('gamma')!.checked).toBe(true);
    fireEvent.click(screen.getByRole('button', { name: 'Install 2 skills' }));
    await waitFor(() => expect(calls.some((c) => c.includes('/install') && c.includes('"names":["alpha","gamma"]'))).toBe(true));
  });
});

describe('SkillPicker', () => {
  it('lists attached skills, flags a missing one and removes', () => {
    const onChange = vi.fn();
    render(<SkillPicker value={['gone', 'a']} onChange={onChange} loaded skills={[skill('a') as never]} />);
    expect(screen.getByText('not in your library')).toBeTruthy();
    expect(screen.getByText('about a')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Remove skill gone' }));
    expect(onChange).toHaveBeenLastCalledWith(['a']);
  });
  it('adds skills through the modal and Cancel discards', () => {
    const onChange = vi.fn();
    render(<SkillPicker value={[]} onChange={onChange} loaded skills={[skill('a') as never, skill('b') as never]} />);
    expect(screen.getByText("This agent doesn't use skills.")).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: /Add skills/ }));
    fireEvent.change(screen.getByLabelText('Search skills'), { target: { value: 'zzz' } });
    expect(screen.getByText(/No skills match/)).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Clear search' }));
    fireEvent.click(screen.getByRole('checkbox', { name: /^a/ }));
    expect(screen.getByText('1 selected')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(onChange).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: /Add skills/ }));
    fireEvent.click(screen.getByRole('checkbox', { name: /^b/ }));
    fireEvent.click(screen.getByRole('button', { name: 'Done' }));
    expect(onChange).toHaveBeenCalledWith(['b']);
  });
  it('Create a new skill navigates in-app and closes the picker; selected row is marked', () => {
    render(<SkillPicker value={[]} onChange={vi.fn()} loaded skills={[skill('a') as never]} />);
    fireEvent.click(screen.getByRole('button', { name: /Add skills/ }));
    fireEvent.click(screen.getByRole('checkbox', { name: /^a/ }));
    expect(screen.getByRole('checkbox', { name: /^a/ }).closest('label')?.className).toContain('on');
    fireEvent.click(screen.getByRole('button', { name: 'Create a new skill' }));
    expect(window.location.pathname + window.location.search).toBe('/library?tab=skills');
    expect(screen.queryByLabelText('Search skills')).toBeNull();
  });
  it('strips frontmatter', () => expect(skillBody('---\nname: a\n---\n\nHi')).toBe('Hi'));
});
