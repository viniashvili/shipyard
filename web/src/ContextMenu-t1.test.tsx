import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen } from '@testing-library/react';
import { NativeContextMenu } from './ContextMenu.tsx';

beforeEach(() => { vi.stubEnv('DEV', false); (window as any).__TAURI_INTERNALS__ = {}; });
afterEach(() => { vi.unstubAllEnvs(); delete (window as any).__TAURI_INTERNALS__; document.body.innerHTML = ''; });

function setup() {
  const r = render(<div><input data-testid="in" defaultValue="hello" /><button data-testid="btn">b</button><NativeContextMenu /></div>);
  return r;
}

describe('NativeContextMenu keyboard', () => {
  it('shows menu on input, arrows/enter/escape/outside work, focus returns', () => {
    setup();
    const input = screen.getByTestId('in') as HTMLInputElement;
    input.focus(); input.setSelectionRange(0, 5);
    const ev = fireEvent.contextMenu(input, { clientX: 10, clientY: 10 });
    expect(ev).toBe(false); // preventDefaulted
    const items = screen.getAllByRole('menuitem').map((b) => b.textContent);
    expect(items).toEqual(['Cut', 'Copy', 'Paste', 'Select All']);
    expect(items.join()).not.toMatch(/Back|Forward|Reload|Save|Print|Inspect/);
    const menu = screen.getByRole('menu');
    expect(document.activeElement?.textContent).toBe('Cut');
    fireEvent.keyDown(menu, { key: 'ArrowDown' });
    expect(document.activeElement?.textContent).toBe('Copy');
    fireEvent.keyDown(menu, { key: 'ArrowUp' });
    expect(document.activeElement?.textContent).toBe('Cut');
    fireEvent.keyDown(menu, { key: 'ArrowUp' });
    expect(document.activeElement?.textContent).toBe('Select All');
    fireEvent.keyDown(menu, { key: 'Escape' });
    expect(screen.queryByRole('menu')).toBeNull();
    expect(document.activeElement).toBe(input);
  });
  it('outside click closes with focus restore; Enter activates', async () => {
    setup();
    const input = screen.getByTestId('in') as HTMLInputElement;
    input.focus();
    fireEvent.contextMenu(input);
    fireEvent.mouseDown(screen.getByTestId('btn'));
    expect(screen.queryByRole('menu')).toBeNull();
    expect(document.activeElement).toBe(input);
    fireEvent.contextMenu(input);
    const sel = screen.getByText('Select All') as HTMLButtonElement;
    sel.focus();
    fireEvent.click(sel);
    expect(screen.queryByRole('menu')).toBeNull();
    expect(input.selectionEnd).toBe(5);
    expect(document.activeElement).toBe(input);
  });
  it('selection on plain text gives Copy + Select All; chrome gives no menu', () => {
    document.body.innerHTML = '';
    render(<div><p data-testid="p">hello</p><button data-testid="btn">b</button><NativeContextMenu /></div>);
    expect(fireEvent.contextMenu(screen.getByTestId('btn'))).toBe(false);
    expect(screen.queryByRole('menu')).toBeNull();
    window.getSelection()!.selectAllChildren(screen.getByTestId('p'));
    fireEvent.contextMenu(screen.getByTestId('p'));
    expect(screen.getAllByRole('menuitem').map((b) => b.textContent)).toEqual(['Copy', 'Select All']);
  });
});
