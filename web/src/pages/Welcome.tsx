import { useId, useState } from 'react';
import { saveSettings, navigate, type LibraryMode, type Settings } from '../api.ts';
import { ErrorNote } from '../components.tsx';
import { Logo } from '../Logo.tsx';

const OPTIONS: { value: LibraryMode; title: string; badge?: string; text: string }[] = [
  { value: 'starter', title: 'Starter', badge: 'Recommended', text: 'Quick, Bugfix and Feature workflows and the agents they need. A small set that covers most day-to-day work.' },
  { value: 'full', title: 'Full', text: 'Everything Shipyard ships with: all built-in agents and workflows.' },
  { value: 'empty', title: 'None', text: 'Start clean. No built-in agents or workflows are shown, apart from the lead agent Shipyard needs to triage and chat. You can generate your own agents and workflows with AI in the Library.' },
];

/** First-launch gate: pick which built-in definitions to show. Nothing is deleted; it's a visibility setting. */
export function Welcome({ initial, onDone }: { initial: LibraryMode; onDone: (s: Settings) => void }) {
  const id = useId();
  const [mode, setMode] = useState<LibraryMode>(initial);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (busy) return;
    setBusy(true);
    setError(undefined);
    try {
      const s = await saveSettings({ libraryMode: mode, onboardingCompleted: true });
      onDone(s);
      if (mode === 'empty') navigate('/library?generate=agents');
    } catch (err) {
      setError((err as Error).message || "Couldn't save your choice. Try again.");
      setBusy(false);
    }
  };

  return (
    <div className="window welcome">
      <div className="drag-strip" data-tauri-drag-region />
      <form className="card stack" onSubmit={submit} aria-busy={busy}>
        <div className="brand"><Logo />Shipyard</div>
        <h1>Welcome to Shipyard</h1>
        <p className="welcome-intro">Shipyard runs teams of AI agents on your code. You describe a task, a workflow moves it through agents like an engineer and a reviewer, and you inspect the result before it is merged.</p>
        <fieldset className="stack welcome-choices" disabled={busy}>
          <legend><h2>Choose which built-in agents and workflows to show</h2></legend>
          {OPTIONS.map((o) => (
            <label key={o.value} className={`choice ${mode === o.value ? 'on' : ''}`}>
              <input type="radio" name="library-mode" value={o.value} checked={mode === o.value} autoFocus={mode === o.value}
                aria-describedby={`${id}-${o.value}`} onChange={() => setMode(o.value)} />
              <span className="stack choice-body">
                <span className="row"><b>{o.title}</b>{o.badge && <span className="badge tone-ok">{o.badge}</span>}</span>
                <span id={`${id}-${o.value}`} className="hint">{o.text}</span>
              </span>
            </label>
          ))}
        </fieldset>
        <p className="hint">Nothing is deleted. You can change this any time in the Library.</p>
        <ErrorNote error={error} />
        <div className="row">
          <span className="spacer" />
          <button type="submit" className="btn light" disabled={busy}>{busy ? 'Saving…' : 'Continue'}</button>
        </div>
      </form>
    </div>
  );
}
