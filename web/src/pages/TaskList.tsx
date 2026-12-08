import { useState } from 'react';
import { Circle } from 'lucide-react';
import { Markdown } from '../components.tsx';
import { StatusIcon } from '../icons.tsx';
import type { Task } from '../types.ts';

const ICON: Record<Task['status'], [string, string]> = {
  done: ['Done', 'done'], running: ['Working', 'running'], merging: ['Working', 'merging'],
  pending: ['Waiting', 'pending'], failed: ['Failed', 'failed'], blocked: ['Blocked', 'blocked'],
};

export function TaskList({ tasks, expandable }: { tasks: Task[]; expandable?: boolean }) {
  const [open, setOpen] = useState<string>();
  if (tasks.length === 0) return null;
  return (
    <div>
      <div className="tasks-label">Tasks</div>
      <ul className="tasks" aria-label="Tasks">
        {tasks.map((t) => {
          const [label, status] = ICON[t.status];
          const isOpen = expandable && open === t.id;
          const row = (
            <>
              <span className="task-ico" role="img" aria-label={label}>
                {status === 'pending' ? <Circle size={15} strokeWidth={2.2} className="c-muted" /> : <StatusIcon status={status} />}
              </span>
              <span className="name" title={t.title}>{t.title}</span>
            </>
          );
          return (
            <li key={t.id} className="task">
              {expandable ? (
                <button type="button" className="task-row" aria-expanded={isOpen} aria-controls={`task-detail-${t.id}`}
                  onClick={() => setOpen(isOpen ? undefined : t.id)}>{row}</button>
              ) : <div className="task-row">{row}</div>}
              {t.status === 'failed' && t.error && !isOpen && <div className="task-err">{t.error}</div>}
              {isOpen && (
                <div className="task-detail stack" id={`task-detail-${t.id}`}>
                  {t.description && <Markdown source={t.description} />}
                  {t.summary && <><h3>Result</h3><Markdown source={t.summary} /></>}
                  {t.error && <div className="note bad">{t.error}</div>}
                </div>
              )}
            </li>
          );
        })}
      </ul>
    </div>
  );
}
