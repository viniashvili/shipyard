import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { LibraryPickerDialog } from './LibraryPicker.tsx';

const item = (name: string, group: string, added = false) => ({ name, description: '', source: 'builtin', group, added });
let posted: unknown[];

beforeEach(() => {
  posted = [];
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    if (url.endsWith('/library/catalog')) {
      return new Response(JSON.stringify({ items: [
        item('cto', 'C-level'), item('engineer', 'Engineering', true), item('reviewer', 'Quality'), item('ceo', 'C-level'), item('tester', 'Quality'),
      ] }));
    }
    posted.push(JSON.parse(init?.body as string));
    return new Response(JSON.stringify({ ok: true, enabled: [] }));
  }));
});
afterEach(() => vi.unstubAllGlobals());

describe('library picker groups', () => {
  it('shows agents under their groups in order and selects a whole group in one click', async () => {
    const onAdded = vi.fn();
    render(<LibraryPickerDialog projectId="p" onClose={() => {}} onAdded={onAdded} />);
    const groups = await screen.findAllByRole('region');
    expect(groups.map((g) => g.getAttribute('aria-label'))).toEqual(['Engineering', 'Quality', 'C-level']);
    // Engineering is all added: nothing to select there.
    expect(within(groups[0]).queryByRole('button', { name: 'Select group' })).toBeNull();
    fireEvent.click(within(groups[2]).getByRole('button', { name: 'Select group' }));
    fireEvent.click(screen.getByRole('button', { name: 'Add 2 selected' }));
    await waitFor(() => expect(onAdded).toHaveBeenCalledWith(['cto', 'ceo']));
    expect(posted).toEqual([{ names: ['cto', 'ceo'] }]);
  });
});
