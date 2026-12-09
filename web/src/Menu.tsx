import { useEffect, useRef, useState } from 'react';

export type MenuEntry =
  | { kind: 'heading'; text: string }
  | { kind: 'sep' }
  | { kind: 'item'; label: string; icon?: React.ReactNode; onSelect: () => void; disabled?: boolean; danger?: boolean };

/** A small popover menu under a trigger button. Esc / outside click close it; arrows move focus; focus returns to the trigger. */
export function Menu({ label, trigger, entries, triggerClass = 'icon-btn' }: { label: string; trigger: React.ReactNode; entries: MenuEntry[]; triggerClass?: string }) {
  const [open, setOpen] = useState(false);
  const wrap = useRef<HTMLSpanElement>(null);
  const btn = useRef<HTMLButtonElement>(null);
  const items = () => Array.from(wrap.current?.querySelectorAll<HTMLElement>('[role="menuitem"]:not([disabled])') ?? []);

  useEffect(() => {
    if (!open) return;
    items()[0]?.focus();
    const down = (e: MouseEvent) => { if (!wrap.current?.contains(e.target as Node)) setOpen(false); };
    document.addEventListener('mousedown', down);
    return () => document.removeEventListener('mousedown', down);
  }, [open]);

  const close = () => { setOpen(false); btn.current?.focus(); };
  const onKey = (e: React.KeyboardEvent) => {
    e.stopPropagation();
    if (e.key === 'Escape') { e.preventDefault(); close(); return; }
    const list = items();
    const at = list.indexOf(document.activeElement as HTMLElement);
    const go = (n: number) => { e.preventDefault(); list[(n + list.length) % list.length]?.focus(); };
    if (e.key === 'ArrowDown') go(at + 1);
    else if (e.key === 'ArrowUp') go(at - 1);
    else if (e.key === 'Home') go(0);
    else if (e.key === 'End') go(list.length - 1);
    else if (e.key === 'Tab') setOpen(false);
  };

  return (
    // The wrapper swallows clicks and keys so a menu inside a clickable card does not open the card.
    <span ref={wrap} className="menu-wrap" onClick={(e) => e.stopPropagation()} onKeyDown={onKey}>
      <button ref={btn} type="button" className={`${triggerClass} menu-trigger`} aria-label={label} aria-haspopup="menu" aria-expanded={open}
        onClick={() => setOpen(!open)}>{trigger}</button>
      {open && (
        <div className="menu" role="menu" aria-label={label}>
          {entries.map((en, i) => en.kind === 'sep' ? <div key={i} className="menu-sep" role="separator" />
            : en.kind === 'heading' ? <div key={i} className="menu-heading hint">{en.text}</div>
            : (
              <button key={i} type="button" role="menuitem" className={`menu-item ${en.danger ? 'danger' : ''}`} disabled={en.disabled}
                onClick={() => { close(); en.onSelect(); }}>
                {en.icon}<span>{en.label}</span>
              </button>
            ))}
        </div>
      )}
    </span>
  );
}
