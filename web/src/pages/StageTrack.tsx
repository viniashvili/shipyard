import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties } from 'react';
import { Split } from 'lucide-react';
import { Chev } from '../components.tsx';
import { AgentIcon } from '../icons.tsx';

export interface TrackStage {
  id: string;
  type: string;
  agent?: string;
  fixAgent?: string;
  maxParallel?: number;
  optional?: boolean;
  approval?: boolean;
}

/** Stage count above which the track gets smaller so every stage still fits. */
const COMPACT_FROM = 8;
const DENSE_FROM = 11;

/** A workflow's stages as a connected track: agent, number, name and who runs it, with approval/optional tags.
 *  Always the same height; with many stages the steps get smaller instead of the track growing. */
export function StageTrack({ stages, label, note }: { stages: TrackStage[]; label: string; note?: (s: TrackStage) => string | undefined }) {
  const density = stages.length >= DENSE_FROM ? ' dense' : stages.length >= COMPACT_FROM ? ' compact' : '';
  return (
    <ol className={`track${density}`} aria-label={label}>
      {stages.map((s, i) => {
        const tags = [s.approval && 'approval', s.optional && 'optional', note?.(s)].filter((t): t is string => !!t);
        const who = `${s.type === 'fanout' ? `${s.maxParallel ?? 3} agents in parallel` : s.agent ?? ''}${s.type === 'verify' ? ` · fixes by ${s.fixAgent ?? 'engineer'}` : ''}`;
        return (
          <li key={s.id} className={`track-step${s.optional ? ' optional' : ''}`} title={density === ' dense' ? `${s.id} — ${who}` : undefined}>
            <div className="track-top">
              {s.type === 'fanout'
                ? <span className="agent-ico neutral" title="Parallel tasks"><Split size={13} strokeWidth={2.2} /></span>
                : <AgentIcon name={s.agent} />}
            </div>
            <div className="track-name" title={s.id}><span className="track-n">{String(i + 1).padStart(2, '0')}</span>{s.id}</div>
            <div className="track-who" title={who}>{who}</div>
            {/* Always rendered, so every step has the same height and the centred row stays aligned. */}
            <div className="track-tags">{tags.map((t) => <span key={t} className={`track-tag ${t.replace(/[^a-z]/g, '')}`}>{t}</span>)}</div>
          </li>
        );
      })}
    </ol>
  );
}

/** Text clamped to `lines` lines, always taking exactly that height. When it doesn't fit, "Show more" opens
 *  the full text in a panel over the content below, so the surrounding layout never changes size. */
export function ClampedText({ text, lines = 2, empty }: { text?: string; lines?: number; empty: string }) {
  const box = useRef<HTMLDivElement>(null);
  const para = useRef<HTMLParagraphElement>(null);
  const [over, setOver] = useState(false);
  const [open, setOpen] = useState(false);

  useLayoutEffect(() => {
    const el = para.current;
    if (!el) return;
    const check = () => setOver(el.scrollHeight > el.clientHeight + 1);
    check();
    const ro = new ResizeObserver(check);
    ro.observe(el);
    return () => ro.disconnect();
  }, [text]);
  useEffect(() => setOpen(false), [text]);
  useEffect(() => {
    if (!open) return;
    const key = (e: KeyboardEvent) => { if (e.key === 'Escape') setOpen(false); };
    const click = (e: MouseEvent) => { if (!box.current?.contains(e.target as Node)) setOpen(false); };
    document.addEventListener('keydown', key);
    document.addEventListener('mousedown', click);
    return () => { document.removeEventListener('keydown', key); document.removeEventListener('mousedown', click); };
  }, [open]);

  return (
    <div className="clamp" ref={box} style={{ '--lines': lines } as CSSProperties}>
      <p ref={para} className={`clamp-text${text ? '' : ' empty'}`}>{text || empty}</p>
      {over && <button type="button" className="disclose" aria-expanded={open} onClick={() => setOpen((o) => !o)}><Chev /> Show more</button>}
      {open && (
        <div className="clamp-pop" role="region" aria-label="Full description">
          <p>{text}</p>
          <button type="button" className="disclose" aria-expanded onClick={() => setOpen(false)}><Chev /> Show less</button>
        </div>
      )}
    </div>
  );
}
