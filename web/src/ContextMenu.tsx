import { useEffect, useRef, useState } from 'react';
import { installNativeApp, runMenuAction, type MenuItem } from './nativeApp.ts';

interface Open { items: MenuItem[]; x: number; y: number; field: HTMLElement | null; opener: HTMLElement | null }

/** Native-style Cut/Copy/Paste menu; also installs the app-only handlers (no-op outside Tauri). */
export function NativeContextMenu() {
  const [open, setOpen] = useState<Open | null>(null);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => installNativeApp((d, x, y, field) => {
    setOpen({ items: d.items, x, y, field, opener: document.activeElement as HTMLElement | null });
  }), []);

  const close = (restore = true) => {
    if (restore) open?.opener?.focus?.();
    setOpen(null);
  };

  useEffect(() => {
    if (!open) return;
    ref.current?.querySelector<HTMLElement>('button:not(:disabled)')?.focus();
    const down = (e: MouseEvent) => { if (!ref.current?.contains(e.target as Node)) close(); };
    const blur = () => setOpen(null);
    window.addEventListener('mousedown', down, true);
    window.addEventListener('blur', blur);
    window.addEventListener('resize', blur);
    return () => {
      window.removeEventListener('mousedown', down, true);
      window.removeEventListener('blur', blur);
      window.removeEventListener('resize', blur);
    };
  }, [open]);

  if (!open) return null;
  const btns = () => [...(ref.current?.querySelectorAll<HTMLButtonElement>('button:not(:disabled)') ?? [])];
  const onKey = (e: React.KeyboardEvent) => {
    if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); close(); return; }
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      const b = btns();
      if (!b.length) return;
      const i = b.indexOf(document.activeElement as HTMLButtonElement);
      b[(i + (e.key === 'ArrowDown' ? 1 : -1) + b.length) % b.length].focus();
    }
    if (e.key === 'Tab') e.preventDefault();
  };
  const pick = (item: MenuItem) => {
    const { field, opener } = open;
    setOpen(null);
    (field ?? opener)?.focus?.();
    void runMenuAction(item.action, field);
  };
  const left = Math.min(open.x, window.innerWidth - 168);
  const top = Math.min(open.y, window.innerHeight - open.items.length * 30 - 16);
  return (
    <div ref={ref} className="native-menu" role="menu" style={{ left: Math.max(4, left), top: Math.max(4, top) }}
      onKeyDown={onKey} onContextMenu={(e) => e.preventDefault()}>
      {open.items.map((it) => (
        <button key={it.action} role="menuitem" disabled={it.disabled} onClick={() => pick(it)}>{it.label}</button>
      ))}
    </div>
  );
}
