import { useEffect, useState } from 'react';
import { ArrowUp, ChevronRight, FileText, Orbit, Play, Rocket, Square, Trash2 } from 'lucide-react';
import { ApiError, api, navigate, useFetch, useLive, type Run } from '../api.ts';
import { Chev, Action, ErrorNote, Link, Markdown, Modal, duration } from '../components.tsx';
import { AgentIcon, StatusBadge, StatusIcon, agentLabel } from '../icons.tsx';
import { useUi } from '../ui.tsx';
import { Topbar } from '../App.tsx';
import { firstLine, unfence } from '../util.ts';

interface ChangedFile { path: string; added: number; removed: number; binary?: boolean }
interface RunDiff { stat: string; patch: string; files?: ChangedFile[] }
type Inv = Run['invocations'][number];

export function RunPage({ id }: { id: string }) {
  const ui = useUi();
  const runQ = useFetch<Run>(`/runs/${id}`);
  const run = runQ.data;
  const artifacts = useFetch<{ name: string; size: number }[]>(`/runs/${id}/artifacts`, [run?.updatedAt]);
  const [open, setOpen] = useState<string>();
  const [, tick] = useState(0);

  useLive((m) => {
    if (m.type === 'run' && m.run.id === id) runQ.setData(m.run);
  }, [id]);

  useEffect(() => {
    if (run?.status !== 'running') return;
    const t = setInterval(() => tick((x) => x + 1), 1000);
    return () => clearInterval(t);
  }, [run?.status]);

  if (runQ.error) return <><Topbar title="Run" /><div className="page"><ErrorNote error={runQ.error} /></div></>;
  if (!run) return <><Topbar title="Run" /><div className="page muted">Loading…</div></>;

  const project = ui.projects.find((p) => p.id === run.projectId);
  const current = [...run.invocations].reverse().find((i) => i.status === 'running' && i.agent !== 'orchestrator');
  const act = (route: string) => () => api('POST', `/runs/${id}/${route}`);

  return (
    <>
      <Topbar
        icon={current ? <AgentIcon name={current.agent} /> : <StatusIcon status={run.merged ? 'done' : run.status} size={17} />}
        title={firstLine(run.prompt)}
        sub={project?.name}
        actions={
          <>
            <Link to={`/crew?run=${run.id}`} className="btn ghost" title="See this run's crew"><Orbit size={14} /> Crew</Link>
            {['failed', 'interrupted', 'cancelled'].includes(run.status) && (
              <Action kind="primary" onRun={act('resume')}><Play size={14} /> Resume</Action>
            )}
            {run.status === 'completed' && !run.merged && (
              <LaunchButton run={run} projectPath={project?.path} />
            )}
            {!['running', 'queued'].includes(run.status) && (
              <Action kind="ghost" confirm="Delete this run with its worktree, branch and artifacts?" destructive
                onRun={async () => { await api('DELETE', `/runs/${id}`); navigate(project ? `/projects/${project.id}` : '/'); }}>
                <Trash2 size={14} />
              </Action>
            )}
          </>
        }
      />
      <div className="scroll">
        <Timeline key={run.id} run={run} project={project?.name} files={artifacts.data?.map((a) => a.name) ?? []} onOpen={setOpen} />
      </div>
      {open && <ArtifactModal runId={id} name={open} version={run.updatedAt} onClose={() => setOpen(undefined)} />}
    </>
  );
}

/** One orchestrator session and the agent calls it made: they show first, its own box (live, then its report) last. */
interface Session { orchestrator?: Inv; calls: Inv[]; followUp?: number }

function sessions(invs: Inv[]): Session[] {
  const out: Session[] = [];
  for (const inv of invs) {
    if (inv.agent === 'orchestrator') {
      const m = /^Follow-up (\d+)$/.exec(inv.label);
      out.push({ orchestrator: inv, calls: [], followUp: m ? Number(m[1]) : undefined });
    } else {
      // Runs from before the orchestrator have agent calls without one.
      if (!out.length) out.push({ calls: [] });
      out[out.length - 1].calls.push(inv);
    }
  }
  return out;
}

/** The run page: the prompt, then each orchestrator session (its agents' calls, then its report), your follow-ups
 *  in between, one card for where the run stands, and the reply box. */
function Timeline({ run, project, files, onOpen }: { run: Run; project?: string; files: string[]; onOpen: (f: string) => void }) {
  const groups = sessions(run.invocations);
  const shown = new Set(groups.flatMap((g) => (g.followUp === undefined ? [] : [g.followUp])));
  const pending = (run.followUps ?? []).filter((f) => !shown.has(f.n));
  const working = run.status === 'running' || run.status === 'queued';
  // Calls are open; click one to fold it.
  const [toggled, setToggled] = useState<Record<string, boolean>>({});
  const isOpen = (id: string) => toggled[id] ?? true;
  const call = (inv: Inv) => <Call key={inv.id} inv={inv} open={isOpen(inv.id)} onToggle={() => setToggled((t) => ({ ...t, [inv.id]: !isOpen(inv.id) }))} />;
  const bubble = (n: number) => {
    const f = run.followUps?.find((x) => x.n === n);
    return f ? <div key={`f${n}`} className="bubble">{f.message}</div> : null;
  };

  return (
    <div className="timeline">
      <div className="run-meta" aria-label="Run status">
        <StatusBadge run={run} />
        {project && <b>{project}</b>}
        {run.branch && <span className="mono">{run.branch}</span>}
        <span>{duration(run.createdAt, working ? undefined : run.updatedAt)}</span>
      </div>
      <div className="bubble prompt">{unfence(run.prompt)}</div>
      {files.length > 0 && (
        <div className="chips run-files" aria-label="Files the agents wrote">
          {files.map((f) => <button key={f} className="chip" onClick={() => onOpen(f)}><FileText size={13} />{f}</button>)}
        </div>
      )}
      {groups.map((g, k) => (
        <div key={g.orchestrator?.id ?? k} className="stack" style={{ gap: 14 }}>
          {g.followUp !== undefined && bubble(g.followUp)}
          {g.calls.map(call)}
          {g.orchestrator && call(g.orchestrator)}
        </div>
      ))}
      {pending.map((f) => bubble(f.n))}
      {working && !run.invocations.some((i) => i.status === 'running') && <p className="muted row" style={{ gap: 8, margin: 0 }}><StatusIcon status="running" size={13} /> Working…</p>}

      {run.status === 'awaiting_approval' && (
        <div className="block needs">
          <div className="block-head"><StatusIcon status="awaiting_approval" size={18} /><span className="title">Needs you</span></div>
          <div className="block-body say">The orchestrator has a question (above). Answer it below to continue.</div>
        </div>
      )}
      {run.status === 'completed' && (
        <div className="block">
          <div className="block-head">
            <StatusIcon status="done" size={18} />
            <span className="title">{run.merged ? `Merged into ${run.baseBranch}` : 'Ready to merge'}</span>
          </div>
          {!run.merged && <div className="block-body say">Look at the changes, then <b>Accept & merge</b> at the top. Not right? Say what to change below.</div>}
        </div>
      )}
      {run.status === 'completed' && !run.merged && <Details run={run} />}
      {(!!run.learned?.length || !!run.guides?.length) && (
        <details className="ac-box">
          <summary><Chev /> Learned for next runs <span className="muted">· {(run.learned?.length ?? 0) + (run.guides?.length ?? 0)}</span></summary>
          <ul className="learned">
            {run.guides?.map((g) => <li key={`guide/${g}`}><b>How-to guide:</b> {g}</li>)}
            {run.learned?.map((l) => <li key={`${l.agent}/${l.rule}`}><b>{l.agent ? agentLabel(l.agent) : 'Whole team'}:</b> {l.rule}</li>)}
          </ul>
          <p className="hint">Saved for this project already, so the next runs use it. It's written into the project's skills when you merge a run. See or remove lessons in the project's Team tab.</p>
        </details>
      )}
      {['failed', 'cancelled', 'interrupted'].includes(run.status) && (
        <div className="block bad">
          <div className="block-head"><StatusIcon status="failed" size={18} /><span className="title">{run.status === 'cancelled' ? 'Stopped' : 'Stopped with a problem'}</span></div>
          <div className="block-body">
            {run.error && <p className="say" style={{ margin: 0 }}>{run.error.split('\n')[0]}</p>}
            <p className="hint" style={{ marginBottom: 0 }}>Press <b>Resume</b> at the top to continue, or say below how to continue.</p>
          </div>
        </div>
      )}
      <FollowUpBox run={run} />
    </div>
  );
}

/** After a minute without a step, says how long: a long quiet stretch usually means it's writing something big,
 *  and a very long one that it may be stuck. */
function Quiet({ since }: { since: string }) {
  const secs = (Date.now() - new Date(since).getTime()) / 1000;
  if (!(secs >= 60)) return null;
  return <span className={`call-quiet${secs > 600 ? ' long' : ''}`}> · no new step for {duration(since)}{secs > 600 ? ' (it may be stuck: Stop, then Resume)' : ''}</span>;
}

/** One call: who and what; while running, what it's doing; once done, what it said. */
function Call({ inv, open, onToggle }: { inv: Inv; open: boolean; onToggle: () => void }) {
  const running = inv.status === 'running';
  const error = inv.status !== 'done' && inv.error;
  const head = (
    <>
      <AgentIcon name={inv.agent} />
      <b>{agentLabel(inv.agent)}</b>
      <span className="muted call-label">{inv.label}</span>
      <span className="spacer" />
      {(running || inv.status === 'failed') && <StatusIcon status={inv.status} size={13} />}
      <span className="muted small">{duration(inv.startedAt, inv.endedAt)}</span>
    </>
  );
  // Nothing to show under the header: no arrow, no folding.
  if (!running && !error && !inv.summary) {
    return <div className={`call ${inv.status}`}><div className="call-head static">{head}</div></div>;
  }
  return (
    <div className={`call ${inv.status}${open ? '' : ' folded'}`}>
      <button type="button" className="call-head" aria-expanded={open} onClick={onToggle}>
        <ChevronRight size={13} className={`call-chev${open ? ' rot' : ''}`} aria-hidden />
        {head}
      </button>
      {!open ? null : running ? (
        <div className="call-activity">
          {inv.activity ? inv.activity.replace(/(?:\/[^\s/]+)+\/([^\s/]+)/g, '$1') : 'Thinking…'}
          <Quiet since={inv.activityAt ?? inv.startedAt} />
        </div>
      ) : error ? (
        <div className="call-out bad">{error.split('\n')[0]}</div>
      ) : inv.summary ? (
        <div className="call-out"><Collapsible text={inv.summary} /></div>
      ) : null}
    </div>
  );
}

/** Older runs stored the structured-output JSON as the summary; show its summary field instead. */
function readable(text: string) {
  if (!text.trimStart().startsWith('{')) return text;
  try {
    return String((JSON.parse(text) as { summary?: string }).summary ?? '');
  } catch {
    return text.replace(/^\{.*?\}\s*/s, '');
  }
}

function Collapsible({ text: raw }: { text: string }) {
  const text = readable(raw);
  const [full, setFull] = useState(false);
  if (!text.trim()) return null;
  const long = text.length > 420;
  return (
    <div>
      <Markdown source={full || !long ? text : `${text.slice(0, 420).trimEnd()}…`} />
      {long && <button className="disclose" aria-expanded={full} onClick={() => setFull(!full)}><Chev /> {full ? 'Show less' : 'Show more'}</button>}
    </div>
  );
}

// ---------------------------------------------------------------- details

function Details({ run }: { run: Run }) {
  const diff = useFetch<RunDiff>(`/runs/${run.id}/diff`, [run.updatedAt]);
  return (
    <details className="ac-box run-changes">
      <summary><Chev /> {diff.data ? `Changed files (${diff.data.files?.length ?? 0})` : 'Changed files'}</summary>
      <ChangedFiles d={diff} />
    </details>
  );
}

function ArtifactModal({ runId, name, version, onClose }: { runId: string; name: string; version: string; onClose: () => void }) {
  const [content, setContent] = useState<string>();
  useEffect(() => {
    api<unknown>('GET', `/runs/${runId}/artifacts/${encodeURIComponent(name)}`)
      .then((t) => setContent(typeof t === 'string' ? t : JSON.stringify(t, null, 2)))
      .catch((e) => setContent(`Could not load: ${e.message}`));
  }, [runId, name, version]);
  return (
    <Modal title={<span className="row" style={{ gap: 8 }}><FileText size={15} className="muted" />{name}</span>} onClose={onClose} wide>
      {content === undefined ? <p className="muted">Loading…</p> : name.endsWith('.md') ? <Markdown source={content} /> : <pre className="pre-wrap">{content}</pre>}
    </Modal>
  );
}

function ChangedFiles({ d }: { d: { data?: RunDiff; error?: string } }) {
  if (d.error && !d.data) return <ErrorNote error={d.error} />;
  if (!d.data) return <p className="hint">Loading…</p>;
  const files = d.data.files ?? [];
  if (!files.length) return <p className="hint">No code changes on the run branch yet.</p>;
  const added = files.reduce((n, f) => n + f.added, 0);
  const removed = files.reduce((n, f) => n + f.removed, 0);
  return (
    <ul className="block" aria-label="Changed files">
      {files.map((f) => (
        <li key={f.path} className="file-row">
          <span className="file-path" title={f.path}>{f.path}</span>
          {f.binary ? <span className="muted small file-bin">binary</span> : (
            <>
              <span className="file-add"><span className="sr-only">added </span>+{f.added}</span>
              <span className="file-del"><span className="sr-only">removed </span>−{f.removed}</span>
            </>
          )}
        </li>
      ))}
      <li className="file-total">
        {files.length} file{files.length === 1 ? '' : 's'} changed, <span className="file-add">+{added}</span> <span className="file-del">−{removed}</span>
      </li>
    </ul>
  );
}

// ---------------------------------------------------------------- follow-up box

const FOLLOW_UP_DISABLED: Record<string, string> = {
  running: 'Agents are working. You can send a follow-up when this run stops.',
  queued: 'Agents are working. You can send a follow-up when this run stops.',
};

export function FollowUpBox({ run }: { run: Run }) {
  const [message, setMessage] = useState('');
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string>();
  const [stopping, setStopping] = useState(false);
  const enabled = !FOLLOW_UP_DISABLED[run.status];
  const working = !enabled;
  useEffect(() => { if (!working) setStopping(false); }, [working]);
  const stop = async () => {
    setStopping(true);
    setErr(undefined);
    try {
      await api('POST', `/runs/${run.id}/cancel`);
    } catch (e) {
      setErr((e as Error).message);
      setStopping(false);
    }
  };
  const send = async () => {
    if (!enabled || busy || !message.trim()) return;
    setBusy(true);
    setErr(undefined);
    try {
      await api('POST', `/runs/${run.id}/follow-up`, { message: message.trim() });
      setMessage('');
    } catch (e) {
      setErr((e as Error).message);
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="followup-box">
      <div className="card chat-composer-card">
        <textarea
          className="composer"
          rows={1}
          value={message}
          disabled={busy}
          placeholder={run.status === 'awaiting_approval' ? 'Answer the question…' : 'Ask for a change or something more…'}
          aria-label="Follow-up message"
          onChange={(e) => setMessage(e.target.value)}
          onKeyDown={(e) => {
            if (e.key !== 'Enter' || e.nativeEvent.isComposing || e.keyCode === 229) return;
            if (e.shiftKey && !e.metaKey && !e.ctrlKey) return;
            e.preventDefault();
            if (!working) void send();
          }}
        />
        <div className="row chat-composer-foot">
          <span className="spacer" />
          {working ? (
            <button className="btn danger" onClick={stop} disabled={stopping} aria-label="Stop">
              {stopping ? <StatusIcon status="running" size={13} /> : <Square size={13} />} Stop
            </button>
          ) : (
            <button className="btn light" disabled={busy || !message.trim()} onClick={send} aria-label="Send follow-up">
              <ArrowUp size={14} /> Send
            </button>
          )}
        </div>
      </div>
      {err && <span className="action-error">{err}</span>}
      {!enabled && <p className="hint">{FOLLOW_UP_DISABLED[run.status]}</p>}
    </div>
  );
}

// ---------------------------------------------------------------- launch (merge)

/**
 * Merges the run into its base branch. If the project folder has uncommitted changes, offers to
 * commit them first or to set them aside and restore them, instead of a dead-end error.
 */
function LaunchButton({ run, projectPath }: { run: Run; projectPath?: string }) {
  const [dirty, setDirty] = useState<string>();
  const [message, setMessage] = useState('');
  const [note, setNote] = useState<string>();
  const where = projectPath ?? 'your project';
  const merge = async (uncommitted?: 'commit' | 'stash') => {
    try {
      const r = await api<{ note?: string }>('POST', `/runs/${run.id}/merge`, uncommitted ? { uncommitted, message: message.trim() || undefined } : {});
      setDirty(undefined);
      if (r.note) setNote(r.note);
    } catch (e) {
      if (e instanceof ApiError && e.code === 'DIRTY') setDirty(e.message);
      else throw e;
    }
  };
  return (
    <>
      <Action kind="primary" confirm={`Merge ${run.branch} into ${run.baseBranch} in ${where}?`} onRun={() => merge()}>
        <Rocket size={14} /> <span title={`Merge into ${run.baseBranch}`}>Accept & merge</span>
      </Action>
      {dirty && (
        <Modal title="Your project has uncommitted changes" onClose={() => setDirty(undefined)}
          footer={
            <>
              <span className="spacer" />
              <button className="btn ghost" onClick={() => setDirty(undefined)}>Cancel</button>
              <Action onRun={() => merge('stash')}>Set aside, merge, restore</Action>
              <Action kind="primary" onRun={() => merge('commit')}>Commit them, then merge</Action>
            </>
          }>
          <p className="say" style={{ margin: 0 }}>
            Merging puts this task's changes into <b>{run.baseBranch}</b> in {where}. Git won't merge on top of unsaved work, so decide what
            happens to it first.
          </p>
          <pre className="pre-wrap">{dirty.replace(/^.*?uncommitted changes: /, '')}</pre>
          <label className="field">
            <span>Commit message</span>
            <input value={message} onChange={(e) => setMessage(e.target.value)} placeholder={`Work in progress (saved before merging Shipyard run ${run.id})`} />
          </label>
          <p className="hint">
            <b>Commit them</b> saves your changes as a commit before the merge. <b>Set aside</b> stashes them, merges, then puts them back;
            if they clash with the merged work they stay safe in <code>git stash</code>.
          </p>
        </Modal>
      )}
      {note && (
        <Modal title="Merged" onClose={() => setNote(undefined)} footer={<><span className="spacer" /><button className="btn light" onClick={() => setNote(undefined)}>OK</button></>}>
          <p className="say" style={{ margin: 0 }}>{note}</p>
        </Modal>
      )}
    </>
  );
}
