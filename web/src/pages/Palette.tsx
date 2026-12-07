import { useMemo, useState, type ReactNode } from 'react';
import { Folder, LayoutGrid, Library, Plus, Search } from 'lucide-react';
import { navigate } from '../api.ts';
import { StatusIcon } from '../icons.tsx';
import { useUi } from '../ui.tsx';
import { firstLine } from '../util.ts';

interface Item { group: string; label: string; icon: ReactNode; run: () => void }

export function Palette({ onClose }: { onClose: () => void }) {
  const ui = useUi();
  const [q, setQ] = useState('');
  const [sel, setSel] = useState(0);

  const items = useMemo(() => {
    const all: Item[] = [
      { group: 'Actions', label: 'New task', icon: <Plus size={15} />, run: () => ui.newTask() },
      { group: 'Actions', label: 'Add project', icon: <Plus size={15} />, run: () => ui.addProject() },
      { group: 'Go to', label: 'Board', icon: <LayoutGrid size={15} />, run: () => navigate('/') },
      { group: 'Go to', label: 'Library', icon: <Library size={15} />, run: () => navigate('/library') },
      ...ui.projects.map((p) => ({ group: 'Projects', label: p.name, icon: <Folder size={15} />, run: () => navigate(`/projects/${p.id}`) })),
      ...ui.runs.map((r) => ({
        group: 'Runs', label: firstLine(r.prompt), icon: <StatusIcon status={r.merged ? 'done' : r.status} size={15} />, run: () => navigate(`/runs/${r.id}`),
      })),
    ];
    const needle = q.trim().toLowerCase();
    return (needle ? all.filter((i) => i.label.toLowerCase().includes(needle)) : all).slice(0, 40);
  }, [q, ui]);

  const choose = (i: Item) => {
    onClose();
    i.run();
  };

  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="dialog" role="dialog" aria-modal>
        <div className="palette-input">
          <Search size={16} className="muted" />
          <input
            autoFocus
            value={q}
            placeholder="Search projects, runs, actions…"
            onChange={(e) => { setQ(e.target.value); setSel(0); }}
            onKeyDown={(e) => {
              if (e.key === 'Escape') onClose();
              if (e.key === 'ArrowDown') { e.preventDefault(); setSel((s) => Math.min(s + 1, items.length - 1)); }
              if (e.key === 'ArrowUp') { e.preventDefault(); setSel((s) => Math.max(s - 1, 0)); }
              if (e.key === 'Enter' && items[sel]) choose(items[sel]);
            }}
          />
        </div>
        <div className="palette-list">
          {items.map((i, n) => (
            <div key={`${i.group}-${n}`}>
              {(n === 0 || items[n - 1].group !== i.group) && <div className="palette-group">{i.group}</div>}
              <div className={`palette-item ${n === sel ? 'active' : ''}`} onMouseEnter={() => setSel(n)} onClick={() => choose(i)}>
                {i.icon}<span className="label">{i.label}</span>
              </div>
            </div>
          ))}
          {!items.length && <div className="palette-group">No matches</div>}
        </div>
      </div>
    </div>
  );
}
