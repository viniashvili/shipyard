import { afterEach, describe, expect, it, vi } from 'vitest';
import { decideContextMenu, externalHref, installNativeApp, isBlockedShortcut, isTauri } from './nativeApp.ts';

const prod = { tauri: true, dev: false };
const key = (key: string, o: Partial<KeyboardEventInit> = {}) => ({ key, ctrlKey: false, metaKey: false, shiftKey: false, altKey: false, ...o });

afterEach(() => { document.body.innerHTML = ''; window.getSelection()?.removeAllRanges(); });

describe('decideContextMenu', () => {
  it('blocks on chrome', () => {
    document.body.innerHTML = '<aside class="sidebar"><button id="b">x</button></aside>';
    expect(decideContextMenu(document.getElementById('b'), prod)).toEqual({ kind: 'block' });
  });
  it('shows the full menu on inputs and textareas', () => {
    document.body.innerHTML = '<input id="i" /><textarea id="t"></textarea><div id="c" contenteditable="true"></div>';
    for (const id of ['i', 't', 'c']) {
      const d = decideContextMenu(document.getElementById(id), prod);
      expect(d.kind).toBe('menu');
      if (d.kind === 'menu') expect(d.items.map((i) => i.label)).toEqual(['Cut', 'Copy', 'Paste', 'Select All']);
    }
  });
  it('disables paste on read-only fields', () => {
    document.body.innerHTML = '<input id="i" readonly />';
    const d = decideContextMenu(document.getElementById('i'), prod);
    expect(d.kind === 'menu' && d.items.find((i) => i.action === 'paste')?.disabled).toBe(true);
  });
  it('offers Copy + Select All on selected text', () => {
    document.body.innerHTML = '<p id="p">hello</p>';
    const p = document.getElementById('p')!;
    window.getSelection()!.selectAllChildren(p);
    const d = decideContextMenu(p, prod);
    expect(d.kind === 'menu' && d.items.map((i) => i.label)).toEqual(['Copy', 'Select All']);
  });
  it('never lists browser items', () => {
    document.body.innerHTML = '<input id="i" />';
    const d = decideContextMenu(document.getElementById('i'), prod);
    const labels = d.kind === 'menu' ? d.items.map((i) => i.label).join(' ') : '';
    expect(labels).not.toMatch(/Back|Forward|Reload|Save|Print|Inspect/);
  });
  it('is untouched outside Tauri and in dev', () => {
    document.body.innerHTML = '<button id="b"></button>';
    expect(decideContextMenu(document.getElementById('b'), { tauri: false, dev: false })).toEqual({ kind: 'default' });
    expect(decideContextMenu(document.getElementById('b'), { tauri: true, dev: true })).toEqual({ kind: 'default' });
  });
});

describe('isBlockedShortcut', () => {
  it.each([
    key('F5'), key('r', { metaKey: true }), key('R', { ctrlKey: true, shiftKey: true }),
    key('ArrowLeft', { altKey: true }), key('ArrowRight', { altKey: true }),
    key('[', { metaKey: true }), key(']', { metaKey: true }),
    key('=', { metaKey: true }), key('-', { ctrlKey: true }), key('0', { metaKey: true }),
  ])('blocks %o in production Tauri', (e) => expect(isBlockedShortcut(e, prod)).toBe(true));
  it('allows Cmd+K and ordinary keys', () => {
    expect(isBlockedShortcut(key('k', { metaKey: true }), prod)).toBe(false);
    expect(isBlockedShortcut(key('a'), prod)).toBe(false);
    expect(isBlockedShortcut(key('ArrowLeft'), prod)).toBe(false);
  });
  it('keeps reload keys in dev, and touches nothing outside Tauri', () => {
    expect(isBlockedShortcut(key('F5'), { tauri: true, dev: true })).toBe(false);
    expect(isBlockedShortcut(key('F5'), { tauri: false, dev: false })).toBe(false);
    expect(isBlockedShortcut(key('=', { metaKey: true }), { tauri: false, dev: false })).toBe(false);
  });
});

describe('externalHref', () => {
  const base = 'http://127.0.0.1:4317/';
  it('returns external http(s) links only', () => {
    document.body.innerHTML = '<a id="e" href="https://example.com/x"><span id="s">x</span></a><a id="h" href="#top"></a><a id="l" href="/chat"></a><a id="m" href="mailto:a@b.c"></a>';
    expect(externalHref(document.getElementById('s'), base)).toBe('https://example.com/x');
    expect(externalHref(document.getElementById('h'), base)).toBeNull();
    expect(externalHref(document.getElementById('l'), base)).toBeNull();
    expect(externalHref(document.getElementById('m'), base)).toBeNull();
  });
});

describe('isTauri', () => {
  it('detects the desktop app by the window.orch marker its init script sets', () => {
    expect(isTauri()).toBe(false);
    window.orch = { desktop: true, pickFolder: async () => null };
    try { expect(isTauri()).toBe(true); } finally { delete window.orch; }
  });
});

describe('installNativeApp', () => {
  it('does nothing outside Tauri', () => {
    document.body.innerHTML = '<button id="b"></button><a id="a" href="https://example.com"></a>';
    const dispose = installNativeApp(() => {}, { tauri: false });
    expect(document.documentElement.classList.contains('native-app')).toBe(false);
    const open = vi.spyOn(window, 'open').mockImplementation(() => null);
    const evs = [
      new MouseEvent('contextmenu', { bubbles: true, cancelable: true }),
      new MouseEvent('click', { bubbles: true, cancelable: true }),
      new WheelEvent('wheel', { bubbles: true, cancelable: true, ctrlKey: true }),
    ];
    document.getElementById('a')!.dispatchEvent(evs[0]); document.getElementById('a')!.dispatchEvent(evs[1]);
    document.getElementById('b')!.dispatchEvent(evs[2]);
    const k = new KeyboardEvent('keydown', { key: 'F5', bubbles: true, cancelable: true }); document.body.dispatchEvent(k);
    expect([...evs, k].some((e) => e.defaultPrevented)).toBe(false);
    expect(open).not.toHaveBeenCalled();
    dispose(); open.mockRestore();
  });
  it('prevents contextmenu on chrome, wheel zoom, keys and external clicks in Tauri', () => {
    document.body.innerHTML = '<button id="b"></button><a id="a" href="https://example.com/"></a>';
    const onMenu = vi.fn();
    const open = vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response('{}'));
    const dispose = installNativeApp(onMenu, prod);
    expect(document.documentElement.classList.contains('native-app')).toBe(true);
    const ctx = new MouseEvent('contextmenu', { bubbles: true, cancelable: true });
    document.getElementById('b')!.dispatchEvent(ctx);
    expect(ctx.defaultPrevented).toBe(true);
    expect(onMenu).not.toHaveBeenCalled();
    const w = new WheelEvent('wheel', { bubbles: true, cancelable: true, metaKey: true });
    document.body.dispatchEvent(w); expect(w.defaultPrevented).toBe(true);
    const f5 = new KeyboardEvent('keydown', { key: 'F5', bubbles: true, cancelable: true });
    document.body.dispatchEvent(f5); expect(f5.defaultPrevented).toBe(true);
    const cmdK = new KeyboardEvent('keydown', { key: 'k', metaKey: true, bubbles: true, cancelable: true });
    document.body.dispatchEvent(cmdK); expect(cmdK.defaultPrevented).toBe(false);
    const click = new MouseEvent('click', { bubbles: true, cancelable: true });
    document.getElementById('a')!.dispatchEvent(click);
    expect(click.defaultPrevented).toBe(true);
    expect(open).toHaveBeenCalledWith('/api/open-external', expect.objectContaining({ body: JSON.stringify({ url: 'https://example.com/' }) }));
    dispose(); open.mockRestore();
    expect(document.documentElement.classList.contains('native-app')).toBe(false);
  });
});
