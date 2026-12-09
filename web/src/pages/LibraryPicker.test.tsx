import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { LibraryPickerDialog } from './LibraryPicker.tsx';

const item = (name: string, added = false) => ({ name, description: '', source: 'builtin', added });
let posted: unknown[];

beforeEach(() => {
  posted = [];
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    if (url.endsWith('/library/catalog')) {
      return new Response(JSON.stringify({ items: [item('engineer', true), item('reviewer'), item('designer'), item('tester')] }));
    }
    posted.push(JSON.parse(init?.body as string));
    return new Response(JSON.stringify({ ok: true, enabled: [] }));
  }));
});
afterEach(() => vi.unstubAllGlobals());

describe('team presets', () => {
  it('selects the team agents the library has and the project lacks, then adds them', async () => {
    const onAdded = vi.fn();
    render(<LibraryPickerDialog projectId="p" onClose={() => {}} onAdded={onAdded} />);
    // Backend API needs architect and backend-engineer, which this library lacks; it still offers what it has.
    fireEvent.click(await screen.findByRole('button', { name: 'Small fixes' }));
    expect(screen.getByRole('button', { name: 'Add 1 selected' })).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Web app' }));
    fireEvent.click(screen.getByRole('button', { name: 'Add 3 selected' }));
    await waitFor(() => expect(onAdded).toHaveBeenCalledWith(['reviewer', 'designer', 'tester']));
    expect(posted).toEqual([{ names: ['reviewer', 'designer', 'tester'] }]);
  });
});
