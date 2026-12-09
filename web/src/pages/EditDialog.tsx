import { useRef, useState } from 'react';
import { Pencil, Sparkles, Trash2 } from 'lucide-react';
import type { AgentDef } from '../api.ts';
import { Modal, RadioSeg } from '../components.tsx';
import { AgentForm } from './Library.tsx';
import { EditWithAi } from './EditWithAi.tsx';

type How = 'manual' | 'ai';

/** The one way to edit (or customize) an agent: a dialog where you edit it yourself or describe the change to the AI. */
export function EditDialog({ current, customize, projectId, existingNames, onSaved, onAiApplied, onClose, onDelete }: {
  current: AgentDef;
  /** A library definition: saving creates the project's own copy. */
  customize: boolean;
  projectId?: string;
  existingNames: string[];
  onSaved: (name: string) => void;
  onAiApplied: (name: string) => void;
  onClose: () => void;
  /** Shown as a Delete button (e.g. your own version in the Library). */
  onDelete?: () => Promise<unknown>;
}) {
  const [how, setHow] = useState<How>('manual');
  const dirty = useRef(false);
  const leave = (fn: () => void) => {
    if (dirty.current && !window.confirm('Discard your unsaved changes?')) return;
    dirty.current = false;
    fn();
  };
  const close = () => leave(onClose);
  const remove = async () => {
    if (!window.confirm(`Delete ${current.name}?`)) return;
    await onDelete?.();
    onClose();
  };
  const footStart = onDelete && (
    <button type="button" className="btn danger" onClick={remove}><Trash2 size={14} aria-hidden /> Delete</button>
  );
  const formProps = { projectId, existingNames, bare: true, customize, footStart, onCancel: close, onSaved, onDirty: (d: boolean) => { dirty.current = d; } };

  return (
    <Modal wide className="soft tall" title={`${customize ? 'Customize' : 'Edit'} ${current.name}`} onClose={close}>
      <div className="edit-how">
        <RadioSeg<How>
          label="How to edit"
          value={how}
          onChange={(v) => v !== how && leave(() => setHow(v))}
          items={[
            { id: 'manual', label: 'Manual', icon: <Pencil size={13} aria-hidden /> },
            { id: 'ai', label: 'With AI', icon: <Sparkles size={13} aria-hidden className="ai" /> },
          ]}
        />
        <span className="hint">{how === 'manual' ? 'Change the fields yourself.' : 'Describe the change. You review it before anything is saved.'}</span>
      </div>
      {how === 'manual'
        ? <AgentForm {...formProps} agent={customize ? undefined : current} prefill={customize ? current : undefined} />
        : <EditWithAi embedded current={current} projectId={projectId} onClose={close} onApplied={onAiApplied} />}
    </Modal>
  );
}
