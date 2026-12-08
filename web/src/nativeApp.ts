// Makes the Tauri window behave like a native app (no browser context menu, reload/back keys, zoom, external links).
// Everything here is a no-op in a normal browser (`shipyard serve`).

export function isTauri(): boolean {
  // The app loads the UI from its embedded server, so Tauri's IPC globals are absent; its init script sets `window.orch`.
  return typeof window !== 'undefined' && (!!window.orch?.desktop || '__TAURI_INTERNALS__' in window);
}

const isDev = (): boolean => !!import.meta.env.DEV;

export type MenuAction = 'cut' | 'copy' | 'paste' | 'selectAll';
export interface MenuItem { action: MenuAction; label: string; disabled: boolean }
export type ContextMenuDecision =
  | { kind: 'default' }
  | { kind: 'block' }
  | { kind: 'menu'; items: MenuItem[] };

type EditableEl = HTMLInputElement | HTMLTextAreaElement | HTMLElement;

const NON_TEXT_INPUTS = new Set(['button', 'checkbox', 'radio', 'submit', 'reset', 'file', 'image', 'range', 'color']);

/** The nearest text input, textarea or contenteditable element around `target`, if any. */
export function editableOf(target: EventTarget | null): EditableEl | null {
  const el = target instanceof Element ? target : (target as Node | null)?.parentElement ?? null;
  if (!el) return null;
  const field = el.closest('input, textarea, [contenteditable]');
  if (!field) return null;
  if (field instanceof HTMLInputElement) return NON_TEXT_INPUTS.has(field.type) ? null : field;
  if (field instanceof HTMLTextAreaElement) return field;
  const ce = (field as HTMLElement).getAttribute('contenteditable');
  return ce === 'false' ? null : (field as HTMLElement);
}

function selectedText(): string {
  const a = document.activeElement;
  if ((a instanceof HTMLInputElement || a instanceof HTMLTextAreaElement) && a.selectionStart != null && a.selectionEnd != null) {
    return a.value.slice(a.selectionStart, a.selectionEnd);
  }
  return window.getSelection()?.toString() ?? '';
}

/** Pure decision for a contextmenu event: leave it alone, swallow it, or show our own menu. */
export function decideContextMenu(target: EventTarget | null, opts: { tauri?: boolean; dev?: boolean } = {}): ContextMenuDecision {
  const tauri = opts.tauri ?? isTauri();
  const dev = opts.dev ?? isDev();
  if (!tauri || dev) return { kind: 'default' };
  const field = editableOf(target);
  const hasSel = selectedText().length > 0;
  if (field) {
    const readOnly = (field as HTMLInputElement).readOnly || (field as HTMLInputElement).disabled;
    return { kind: 'menu', items: [
      { action: 'cut', label: 'Cut', disabled: readOnly || !hasSel },
      { action: 'copy', label: 'Copy', disabled: !hasSel },
      { action: 'paste', label: 'Paste', disabled: readOnly },
      { action: 'selectAll', label: 'Select All', disabled: false },
    ] };
  }
  if (hasSel) {
    return { kind: 'menu', items: [
      { action: 'copy', label: 'Copy', disabled: false },
      { action: 'selectAll', label: 'Select All', disabled: false },
    ] };
  }
  return { kind: 'block' };
}

interface KeyLike { key: string; ctrlKey: boolean; metaKey: boolean; shiftKey: boolean; altKey: boolean }

/** True for keys that would reload, navigate history or zoom the page. */
export function isBlockedShortcut(e: KeyLike, opts: { tauri?: boolean; dev?: boolean } = {}): boolean {
  const tauri = opts.tauri ?? isTauri();
  const dev = opts.dev ?? isDev();
  if (!tauri) return false;
  const mod = e.ctrlKey || e.metaKey;
  const k = e.key.toLowerCase();
  // Zoom stays blocked in dev too: the app has no zoom of its own.
  if (mod && !e.altKey && ['+', '=', '-', '_', '0'].includes(k)) return true;
  if (dev) return false;
  if (k === 'f5') return true;
  if (mod && k === 'r') return true;
  if (e.altKey && !mod && (k === 'arrowleft' || k === 'arrowright')) return true;
  if (e.metaKey && (k === '[' || k === ']')) return true;
  return false;
}

/** The external http(s) URL an anchor click should open in the system browser, or null to leave it alone. */
export function externalHref(target: EventTarget | null, base: string = window.location.href): string | null {
  const el = target instanceof Element ? target : null;
  const a = el?.closest('a[href]') as HTMLAnchorElement | null;
  if (!a) return null;
  try {
    const u = new URL(a.getAttribute('href') ?? '', base);
    if (u.protocol !== 'http:' && u.protocol !== 'https:') return null;
    return u.origin === new URL(base).origin ? null : u.href;
  } catch { return null; }
}

export type MenuHandler = (decision: Extract<ContextMenuDecision, { kind: 'menu' }>, x: number, y: number, field: EditableEl | null) => void;

/** Installs the app-wide handlers. Returns a disposer; does nothing outside Tauri. */
export function installNativeApp(onMenu: MenuHandler, opts: { tauri?: boolean; dev?: boolean } = {}): () => void {
  if (!(opts.tauri ?? isTauri())) return () => {};
  const root = document.documentElement;
  root.classList.add('native-app');
  const off: Array<() => void> = [() => root.classList.remove('native-app')];
  const on = <E extends Event>(t: EventTarget, type: string, fn: (e: E) => void, o?: AddEventListenerOptions) => {
    t.addEventListener(type, fn as EventListener, o);
    off.push(() => t.removeEventListener(type, fn as EventListener, o));
  };

  on<MouseEvent>(document, 'contextmenu', (e) => {
    const d = decideContextMenu(e.target, opts);
    if (d.kind === 'default') return;
    e.preventDefault();
    if (d.kind === 'menu') onMenu(d, e.clientX, e.clientY, editableOf(e.target));
  });
  on<KeyboardEvent>(window, 'keydown', (e) => { if (isBlockedShortcut(e, opts)) e.preventDefault(); }, { capture: true });
  on<WheelEvent>(window, 'wheel', (e) => { if (e.ctrlKey || e.metaKey) e.preventDefault(); }, { passive: false });
  for (const g of ['gesturestart', 'gesturechange', 'gestureend']) on(document, g, (e) => e.preventDefault());
  on<MouseEvent>(document, 'click', (e) => {
    const url = externalHref(e.target);
    if (!url) return;
    e.preventDefault();
    void fetch('/api/open-external', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ url }) });
  });
  return () => off.forEach((f) => f());
}

/** Runs a menu action against the field (or the page selection). */
export async function runMenuAction(action: MenuAction, field: EditableEl | null): Promise<void> {
  field?.focus();
  if (action === 'selectAll') {
    if (field instanceof HTMLInputElement || field instanceof HTMLTextAreaElement) field.select();
    else if (field) document.execCommand('selectAll');
    else window.getSelection()?.selectAllChildren(document.body);
    return;
  }
  if (action === 'paste') {
    try {
      const text = await navigator.clipboard.readText();
      if (!document.execCommand('insertText', false, text)) throw new Error('insertText failed');
    } catch { document.execCommand('paste'); }
    return;
  }
  const text = selectedText();
  try { await navigator.clipboard.writeText(text); } catch { document.execCommand('copy'); }
  if (action === 'cut') document.execCommand('delete');
}
