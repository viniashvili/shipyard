import { useRef, useState, type KeyboardEvent, type ReactNode } from 'react';
import { Check, Monitor, Moon, Palette, Sun } from 'lucide-react';
import { MODES, TEMPLATES, setMode, setTemplate, useAppearance, type Mode, type Resolved, type TemplateId } from '../appearance.ts';
import { Topbar } from '../App.tsx';
import '../appearance.css';

const MODE_META: Record<Mode, { label: string; icon: ReactNode }> = {
  dark: { label: 'Dark', icon: <Moon size={14} /> },
  light: { label: 'Light', icon: <Sun size={14} /> },
  system: { label: 'System', icon: <Monitor size={14} /> },
};

/** Roving-tabindex keyboard model shared by both radio groups: arrows move and select, Home/End jump. */
function useRadioKeys<T>(values: readonly T[], current: T, select: (v: T) => void) {
  const group = useRef<HTMLDivElement>(null);
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const i = values.indexOf(current);
    let n = -1;
    if (e.key === 'ArrowRight' || e.key === 'ArrowDown') n = (i + 1) % values.length;
    else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') n = (i - 1 + values.length) % values.length;
    else if (e.key === 'Home') n = 0;
    else if (e.key === 'End') n = values.length - 1;
    else return;
    e.preventDefault();
    select(values[n]);
    group.current?.querySelectorAll<HTMLElement>('[role=radio]')[n]?.focus();
  };
  return { group, onKeyDown };
}

function TemplateCard({ id, name, vibe, selected, resolved, onPick }: { id: TemplateId; name: string; vibe: string; selected: boolean; resolved: Resolved; onPick: () => void }) {
  return (
    <button type="button" role="radio" aria-checked={selected} aria-label={`${name} template — ${vibe}`} tabIndex={selected ? 0 : -1} className="tpl-card" onClick={onPick}>
      <div className="tpl-preview" aria-hidden="true" data-template={id} data-theme={resolved}>
        <div className="tp-side"><i /><i /></div>
        <div className="tp-main">
          <div className="tp-card">
            <b>Aa Task</b>
            <span className="t2">Second level</span>
            <span className="t3">Third level</span>
            <span className="tp-row"><span className="tp-btn">Lay keel</span><span className="tp-chip">Ready</span></span>
          </div>
        </div>
      </div>
      <div className="tpl-foot">
        <span>
          <span className="tpl-name">{name}</span>
          <span className="hint">{vibe}</span>
        </span>
        {selected && <span className="tpl-check"><Check size={14} />Selected</span>}
      </div>
    </button>
  );
}

export function AppearancePage() {
  const { mode, template, resolved, persistFailed } = useAppearance();
  const [announce, setAnnounce] = useState('');
  const pickMode = (m: Mode) => { setMode(m); setAnnounce(`Theme set to ${MODE_META[m].label}`); };
  const pickTemplate = (t: TemplateId) => { setTemplate(t); setAnnounce(`Template set to ${TEMPLATES.find((x) => x.id === t)!.name}`); };
  const modeKeys = useRadioKeys(MODES, mode, pickMode);
  const tplIds = TEMPLATES.map((t) => t.id);
  const tplKeys = useRadioKeys(tplIds, template, pickTemplate);

  return (
    <>
      <Topbar icon={<Palette size={16} />} title="Appearance" />
      <div className="scroll">
        <div className="page narrow">
          <section className="card">
            <h2>Theme mode</h2>
            <p className="hint">Choose how Shipyard looks. System follows your device.</p>
            <div className="row wrap">
              <div className="seg mode-seg" role="radiogroup" aria-label="Theme mode" ref={modeKeys.group} onKeyDown={modeKeys.onKeyDown}>
                {MODES.map((m) => (
                  <button key={m} type="button" role="radio" aria-checked={mode === m} tabIndex={mode === m ? 0 : -1} className={mode === m ? 'active' : ''} onClick={() => pickMode(m)}>
                    {MODE_META[m].icon}{MODE_META[m].label}
                  </button>
                ))}
              </div>
              <span className="hint" aria-live="polite">
                Currently showing: {resolved === 'dark' ? 'Dark' : 'Light'}{mode === 'system' ? ' (from your device)' : ''}
              </span>
            </div>
          </section>
          <section className="card">
            <h2>Style template</h2>
            <p className="hint">A skin for colors and corners. Layout and sizes stay the same.</p>
            <div className="tpl-grid" role="radiogroup" aria-label="Style template" ref={tplKeys.group} onKeyDown={tplKeys.onKeyDown}>
              {TEMPLATES.map((t) => (
                <TemplateCard key={t.id} {...t} selected={template === t.id} resolved={resolved} onPick={() => pickTemplate(t.id)} />
              ))}
            </div>
          </section>
          {persistFailed && (
            <div className="note warn" role="status">Couldn't save your preference on this device. It will apply until you close this tab.</div>
          )}
          <p className="hint">Saved on this device.</p>
          <div className="sr-only" role="status">{announce}</div>
        </div>
      </div>
    </>
  );
}
