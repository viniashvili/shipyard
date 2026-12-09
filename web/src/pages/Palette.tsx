import { useEffect, useMemo, useState, type ReactNode } from 'react';
import { Folder, LayoutGrid, Library, MessageSquare, Minimize2, Monitor, Moon, Orbit, Palette as PaletteIcon, Plus, Search, Settings as SettingsIcon, Sun } from 'lucide-react';
import { api, navigate, type ChatSummary } from '../api.ts';
import { StatusIcon } from '../icons.tsx';
import { useUi } from '../ui.tsx';
import { firstLine } from '../util.ts';
import { useNewChat } from './Chat.tsx';
import { compactErrorText, requestCompact } from './ChatContext.tsx';

interface Item { group: string; label: string; detail?: string; keywords?: string; icon: ReactNode; run: () => void | Promise<void> }

export function Palette({ onClose }: { onClose: () => void }) {
  const ui = useUi();
  const newChat = useNewChat();
  const [q, setQ] = useState('');
  const [sel, setSel] = useState(0);
  const [actionErr, setActionErr] = useState<string>();
  const [chats, setChats] = useState<{ project: string; projectId: string; chat: ChatSummary }[]>([]);

  useEffect(() => {
    let on = true;
    Promise.all(ui.projects.map((p) =>
      api<ChatSummary[]>('GET', `/projects/${p.id}/chats`)
        .then((l) => l.slice(0, 20).map((chat) => ({ project: p.name, projectId: p.id, chat })))
        .catch(() => []),
    )).then((l) => on && setChats(l.flat()));
    return () => { on = false; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const items = useMemo(() => {
    const all: Item[] = [
      { group: 'Actions', label: 'New chat', icon: <MessageSquare size={15} />, run: () => newChat() },
      { group: 'Actions', label: 'Add project', icon: <Plus size={15} />, run: () => ui.addProject() },
      { group: 'Go to', label: 'Board', icon: <LayoutGrid size={15} />, run: () => navigate('/') },
      { group: 'Go to', label: 'Crew', keywords: 'agents working', icon: <Orbit size={15} />, run: () => navigate('/crew') },
      { group: 'Go to', label: 'Library', icon: <Library size={15} />, run: () => navigate('/library') },
      { group: 'Go to', label: 'Settings', keywords: 'preferences theme appearance connections', icon: <SettingsIcon size={15} />, run: () => navigate('/settings') },
      ...ui.projects.map((p) => ({ group: 'Projects', label: p.name, icon: <Folder size={15} />, run: () => navigate(`/projects/${p.id}`) })),
      ...chats.map((c) => ({
        group: 'Chats', label: c.chat.title, detail: c.project, icon: <MessageSquare size={15} />, run: () => navigate(`/projects/${c.projectId}/chat/${c.chat.id}`),
      })),
      ...ui.runs.map((r) => ({
        group: 'Runs', label: firstLine(r.prompt), icon: <StatusIcon status={r.merged ? 'done' : r.status} size={15} />, run: () => navigate(`/runs/${r.id}`),
      })),
    ];
    const m = window.location.pathname.match(/^\/projects\/([^/]+)\/chat(?:\/([^/]+))?/);
    if (m) {
      const pid = decodeURIComponent(m[1]);
      const cid = m[2] ? decodeURIComponent(m[2]) : chats.filter((c) => c.projectId === pid).map((c) => c.chat).sort((a, b) => b.updatedAt.localeCompare(a.updatedAt))[0]?.id;
      if (cid) all.splice(2, 0, { group: 'Actions', label: 'Compact current chat', icon: <Minimize2 size={15} />, run: () => requestCompact(pid, cid) });
    }
    const needle = q.trim().toLowerCase();
    return (needle ? all.filter((i) => `${i.label} ${i.keywords ?? ''}`.toLowerCase().includes(needle)) : all).slice(0, 40);
  }, [q, ui, chats]);

  const choose = async (i: Item) => {
    setActionErr(undefined);
    try {
      const r = i.run();
      if (r instanceof Promise) { await r; onClose(); return; }
    } catch (e) {
      setActionErr(compactErrorText(e));
      return;
    }
    onClose();
  };

  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="dialog" role="dialog" aria-modal>
        <div className="palette-input">
          <Search size={16} className="muted" />
          <input
            autoFocus
            value={q}
            placeholder="Search projects, chats, runs, actions…"
            onChange={(e) => { setQ(e.target.value); setSel(0); setActionErr(undefined); }}
            onKeyDown={(e) => {
              if (e.key === 'Escape') onClose();
              if (e.key === 'ArrowDown') { e.preventDefault(); setSel((s) => Math.min(s + 1, items.length - 1)); }
              if (e.key === 'ArrowUp') { e.preventDefault(); setSel((s) => Math.max(s - 1, 0)); }
              if (e.key === 'Enter' && items[sel]) choose(items[sel]);
            }}
          />
        </div>
        <div className="palette-list">
          {actionErr && <div className="palette-group action-error" role="alert">{actionErr}</div>}
          {items.map((i, n) => (
            <div key={`${i.group}-${n}`}>
              {(n === 0 || items[n - 1].group !== i.group) && <div className="palette-group">{i.group}</div>}
              <div className={`palette-item ${n === sel ? 'active' : ''}`} onMouseEnter={() => setSel(n)} onClick={() => choose(i)}>
                {i.icon}<span className="label">{i.label}</span>{i.detail && <span className="hint">{i.detail}</span>}
              </div>
            </div>
          ))}
          {!items.length && <div className="palette-group">No matches</div>}
        </div>
      </div>
    </div>
  );
}
