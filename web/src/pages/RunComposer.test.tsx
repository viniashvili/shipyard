import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { FollowUpBox } from './Run.tsx';
import { StatusBadge } from '../icons.tsx';
import type { Run } from '../types.ts';

const run = (status: string, merged = false) => ({ id: 'r1', status, merged, invocations: [] }) as unknown as Run;
afterEach(() => vi.unstubAllGlobals());

describe('run composer', () => {
  it('shows Stop instead of Send while the run works, and Enter sends nothing', async () => {
    const fetchMock = vi.fn(async () => new Response('{}'));
    vi.stubGlobal('fetch', fetchMock);
    render(<FollowUpBox run={run('running')} />);
    expect(screen.queryByLabelText('Send follow-up')).toBeNull();
    const box = screen.getByLabelText('Follow-up message') as HTMLTextAreaElement;
    expect(box.disabled).toBe(false);
    fireEvent.change(box, { target: { value: 'more' } });
    fireEvent.keyDown(box, { key: 'Enter' });
    expect(fetchMock).not.toHaveBeenCalled();
    fireEvent.click(screen.getByLabelText('Stop'));
    await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(1));
    expect((fetchMock.mock.calls[0] as unknown[])[0]).toMatch(/\/runs\/r1\/cancel$/);
  });

  it('shows Send once the run is no longer running', () => {
    render(<FollowUpBox run={run('completed')} />);
    expect(screen.getByLabelText('Send follow-up')).toBeTruthy();
    expect(screen.queryByLabelText('Stop')).toBeNull();
  });
});

describe('StatusBadge', () => {
  it('uses the shared status tone classes', () => {
    const { container } = render(<><StatusBadge run={run('failed')} /><StatusBadge run={run('completed', true)} /></>);
    const badges = [...container.querySelectorAll('.badge')];
    expect(badges.map((b) => [b.textContent, b.classList.contains('st-red'), b.classList.contains('st-violet')])).toEqual([
      ['Failed', true, false], ['Merged', false, true],
    ]);
  });
});
