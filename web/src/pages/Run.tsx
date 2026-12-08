import { resolved } from '../types.ts';
import { useEffect, useRef, useState } from 'react';
import { Check, ChevronDown, ChevronRight, FileText, GitBranch, Play, Rocket, SendHorizontal, ShieldCheck, SkipForward, Square, Trash2, X } from 'lucide-react';
import { ApiError, api, navigate, useFetch, useLive, type Library, type LogEvent, type Run } from '../api.ts';
import { Action, ApprovalControls, ErrorNote, InvocationLog, Markdown, Modal, Tabs, ago, duration } from '../components.tsx';
import { AgentIcon, StatusIcon, agentLabel, runState, toneOf } from '../icons.tsx';
import { TaskList } from './TaskList.tsx';
import { useUi } from '../ui.tsx';
import { Topbar } from '../App.tsx';
import { AgentRows, useRunningAgents, type Row } from './Agents.tsx';
import { filterByRound, firstLine, roundOf, unfence } from '../util.ts';
import type { FollowUpSize, StageDef, StageState } from '../types.ts';

interface ChangedFile { path: string; added: number; removed: number; binary?: boolean }
interface RunDiff { stat: string; patch: string; files?: ChangedFile[] }
type DetailTab = 'files' | 'log';
const title = (s: string) => s.charAt(0).toUpperCase() + s.slice(1).replace(/-/g, ' ');
const FU_STAGE = /^follow-up-(\d+)-(.+)$/;
const followUpOf = (stageId: string) => { const m = FU_STAGE.exec(stageId); return m ? Number(m[1]) : undefined; };
/** "follow-up-2-spec" → "Follow-up 2 · Spec"; other ids as before. */
const stageTitle = (id: string) => { const m = FU_STAGE.exec(id); return m ? `Follow-up ${m[1]} · ${title(m[2])}` : title(id); };

export function RunPage({ id }: { id: string }) {
  const ui = useUi();
  const runQ = useFetch<Run>(`/runs/${id}`);
  const run = runQ.data;
  const events = useFetch<LogEvent[]>(`/runs/${id}/events`);
  const lib = useFetch<Library>(run ? `/library?project=${run.projectId}` : null, [run?.projectId]);
  const artifacts = useFetch<{ name: string; size: number }[]>(`/runs/${id}/artifacts`, [run?.updatedAt]);
  const [open, setOpen] = useState<string>();
  // The simple view is the default; details (pipeline, every step, criteria, agents, logs) are one click away.
  const [details, setDetailsState] = useState(() => { try { return localStorage.getItem('shipyard.runDetails') === '1'; } catch { return false; } });
  const setDetails = (v: boolean) => { setDetailsState(v); try { localStorage.setItem('shipyard.runDetails', v ? '1' : '0'); } catch { /* storage unavailable */ } };
  const [, tick] = useState(0);
  const running = useRunningAgents().filter((r) => r.run.id === id);

  useLive((m) => {
    if (m.type === 'run' && m.run.id === id) runQ.setData(m.run);
    if (m.type === 'log' && m.runId === id) events.setData((prev) => [...(prev ?? []), m.event]);
  }, [id]);

  useEffect(() => {
    if (run?.status !== 'running') return;
    const t = setInterval(() => tick((x) => x + 1), 1000);
    return () => clearInterval(t);
  }, [run?.status]);

  if (runQ.error) return <><Topbar title="Run" /><div className="page"><ErrorNote error={runQ.error} /></div></>;
  if (!run) return <><Topbar title="Run" /><div className="page muted">Loading…</div></>;

  const project = ui.projects.find((p) => p.id === run.projectId);
  const wf = lib.data?.workflows.find((w) => w.name === run.workflow);
  // A full follow-up's stages are the workflow's own, prefixed with follow-up-N-.
  const defOf = (sid: string) => {
    const m = FU_STAGE.exec(sid);
    const full = m && run.followUps?.find((f) => f.n === Number(m[1]))?.route?.size === 'full';
    return wf?.stages.find((s) => s.id === (full ? m[2] : sid));
  };
  const state = runState(run);
  const current = run.stages.find((s) => s.status === 'running' || s.status === 'awaiting_approval');
  const files = artifacts.data?.map((a) => a.name) ?? [];
  // While verification waits for your review, the criteria (with their review buttons) sit right under it.
  const reviewStage = run.stages.find((s) => s.type === 'verify' && s.status === 'awaiting_approval');
  const criteriaAfter = reviewStage?.id ?? run.stages.find((s) => defOf(s.id)?.output === 'criteria')?.id ?? run.stages[0]?.id;
  const original = run.stages.filter((s) => followUpOf(s.id) === undefined);
  const nums = [...new Set([...(run.followUps ?? []).map((f) => f.n), ...run.stages.flatMap((s) => followUpOf(s.id) ?? [])])].sort((x, y) => x - y);
  const groups = nums.map((n) => ({
    n,
    info: run.followUps?.find((f) => f.n === n),
    stages: run.stages.filter((s) => followUpOf(s.id) === n),
    run: { ...run, tasks: run.tasks.filter((t) => t.followUp === n) },
  }));
  const originalRun = groups.length ? { ...run, tasks: run.tasks.filter((t) => t.followUp === undefined) } : run;

  const renderStages = (stages: StageState[], scoped: Run, withCriteria: boolean) => {
    const skipped = stages.filter((s) => s.status === 'skipped');
    const upcoming = stages.filter((s) => s.status === 'pending');
    return (
      <>
        {stages.filter((s) => s.status !== 'pending' && s.status !== 'skipped').map((st) => (
          <div key={st.id} className="stack" style={{ gap: 18 }}>
            {st.type === 'fanout' ? (
              <TaskList tasks={scoped.tasks} expandable />
            ) : (
              <StageBlock run={scoped} st={st} def={defOf(st.id)} files={files} events={events.data ?? []} onOpen={setOpen} />
            )}
            {withCriteria && st.id === criteriaAfter && run.criteria.length > 0 && <Criteria run={run} />}
          </div>
        ))}
        {(skipped.length > 0 || upcoming.length > 0) && (
          <p className="hint">
            {upcoming.length > 0 && <>Up next: {upcoming.map((s) => s.id).join(' › ')}</>}
            {upcoming.length > 0 && skipped.length > 0 && ' · '}
            {skipped.length > 0 && <>Skipped: {skipped.map((s) => s.id).join(', ')}</>}
          </p>
        )}
      </>
    );
  };
  const act = (route: string) => () => api('POST', `/runs/${id}/${route}`);
  const stopped = ['failed', 'interrupted', 'cancelled'].includes(run.status);
  // The stage a resume would start with: the one to offer skipping.
  const nextUp = stopped ? run.stages.find((s) => ['failed', 'running', 'pending', 'awaiting_approval'].includes(s.status)) : undefined;
  const skipNext = nextUp && (
    <Action kind="ghost" confirm={`Skip "${stageTitle(nextUp.id)}" and continue from the next stage?`} onRun={() => api('POST', `/runs/${id}/skip`, { stageId: nextUp.id })}>
      <SkipForward size={14} /> Skip {stageTitle(nextUp.id).toLowerCase()}
    </Action>
  );

  return (
    <>
      <Topbar
        icon={current?.agent ? <AgentIcon name={current.agent} stageId={current.id} /> : <StatusIcon status={run.merged ? 'done' : run.status} size={17} />}
        title={firstLine(run.prompt)}
        sub={project?.name}
        actions={
          <>
            <span className={`badge tone-${{ blue: 'run', red: 'bad', amber: 'warn', green: 'ok', violet: 'accent', muted: 'muted' }[state.tone]}`}>
              {state.label}
            </span>
            {['running', 'queued', 'awaiting_approval'].includes(run.status) && (
              <Action kind="ghost" confirm="Stop all agents in this run?" destructive onRun={act('cancel')}><Square size={14} /> Stop</Action>
            )}
            {['failed', 'interrupted', 'cancelled'].includes(run.status) && (
              <><Action kind="primary" onRun={act('resume')}><Play size={14} /> Resume</Action>{skipNext}</>
            )}
            {run.status === 'completed' && !run.merged && (
              <LaunchButton run={run} projectPath={project?.path} />
            )}
            {!['running', 'queued'].includes(run.status) && (
              <Action kind="ghost" confirm="Delete this run with its worktrees, branches and artifacts?" destructive
                onRun={async () => { await api('DELETE', `/runs/${id}`); navigate(project ? `/projects/${project.id}` : '/'); }}>
                <Trash2 size={14} />
              </Action>
            )}
          </>
        }
      />
      <div className="scroll">
        {!details ? (
          <div className="run-layout">
            <aside className="agents-side" aria-label="Agents and artifacts">
              <SideColumn run={run} running={running} files={files} onOpen={setOpen} />
            </aside>
            <Timeline key={run.id} run={run} current={current} defOf={defOf} files={files} events={events.data ?? []} criteriaStage={criteriaAfter} onDetails={() => setDetails(true)} />
          </div>
        ) : (
        <div className="run-layout">
        <aside className="agents-side" aria-label="Agents and artifacts">
          <SideColumn run={run} running={running} files={files} onOpen={setOpen} />
        </aside>
        <div className="convo">
          <div className="bubble">{unfence(run.prompt)}</div>
          <div className="meta-line">
            <span>Workflow <b>{run.workflow || `${run.requestedWorkflow}…`}</b></span>
            <span><GitBranch size={12} style={{ verticalAlign: -1 }} /> <span className="mono">{run.branch}</span></span>
            <span>from <span className="mono">{run.baseBranch}@{run.baseCommit.slice(0, 7)}</span></span>
            {run.modelOverride && <span>all agents on <b>{run.modelOverride}</b></span>}
          </div>
          <Pipeline run={run} defOf={defOf} />
          {run.baseDirty && <div className="note warn">Your project had uncommitted changes when this started — they aren't part of this run.</div>}

          {run.triage ? (
            <p className="say">
              Picked the <b>{run.triage.workflow}</b> workflow{run.triage.skipStages.length ? <>, skipping {run.triage.skipStages.join(' and ')}</> : null}.{' '}
              <span className="muted">{run.triage.reasoning}</span>
            </p>
          ) : !run.stages.length && run.status === 'running' ? (
            <p className="say row"><StatusIcon status="running" /> The assistant is reading the request and choosing a workflow…</p>
          ) : null}

          {renderStages(original, originalRun, true)}

          {groups.map((g) => (
            <div key={g.n} className="stack" style={{ gap: 18 }}>
              {g.info && (
                <>
                  <div className="bubble">{g.info.message}</div>
                  <div className="meta-line"><span>Follow-up {g.n} · {ago(g.info.createdAt)}</span></div>
                  {g.info.route && <RouteNote route={g.info.route} chosen={!!g.info.requestedSize} workflow={run.workflow} />}
                </>
              )}
              {renderStages(g.stages, g.run, false)}
            </div>
          ))}

          {run.status === 'completed' && (
            <div className="block">
              <div className="block-head">
                <StatusIcon status="done" size={18} />
                <span className="title">{run.merged ? `Merged into ${run.baseBranch}` : 'Ready to merge'}</span>
              </div>
              <div className="block-body say">
                {run.criteria.length > 0 && (() => {
                  const unverified = run.criteria.filter((c) => c.reviewed === 'auto').map((c) => c.id);
                  return unverified.length
                    ? <>{run.criteria.length - unverified.length} of {run.criteria.length} criteria verified; <b>not verified: {unverified.join(', ')}</b> — check those before merging. </>
                    : <>All {run.criteria.length} acceptance criteria verified. </>;
                })()}
                The work is on <span className="mono">{run.branch}</span>
                {run.merged ? '.' : ' — check the changed files below and merge when you\'re happy.'}
              </div>
            </div>
          )}
          {run.error && ['failed', 'cancelled', 'interrupted'].includes(run.status) && (
            <div className="block bad">
              <div className="block-head">
                <StatusIcon status={run.status === 'interrupted' ? 'interrupted' : 'failed'} size={18} />
                <span className="title">{run.status === 'interrupted' ? 'Interrupted' : run.status === 'cancelled' ? 'Stopped' : 'Stopped with a problem'}</span>
              </div>
              <div className="block-body">
                <p className="say" style={{ margin: 0 }}>{run.error}</p>
                <p className="hint" style={{ marginTop: 8 }}>
                  Resume picks up from the first unfinished stage or task{nextUp ? <> (<b>{stageTitle(nextUp.id)}</b>); Skip moves past it</> : null}. A follow-up message also
                  continues the run, with your message passed to that stage; say “skip it” in the message to move past it instead.
                </p>
              </div>
            </div>
          )}

          <FollowUpBox run={run} />

          <Details run={run} events={events.data ?? []} />
          <button className="btn ghost small" onClick={() => setDetails(false)}>Hide details</button>
        </div>
        </div>
        )}
      </div>
      {open && <ArtifactModal runId={id} name={open} version={run.updatedAt} onClose={() => setOpen(undefined)} />}
    </>
  );
}

// ---------------------------------------------------------------- simple view

/** The run page by default: the prompt, then each agent call in order (live while it runs, its output once done),
 *  acceptance criteria folded in, one card for what needs you, and the reply box. */
function Timeline({ run, current, defOf, files, events, criteriaStage, onDetails }: {
  run: Run; current?: StageState; defOf: (sid: string) => StageDef | undefined; files: string[]; events: LogEvent[];
  criteriaStage?: string; onDetails: () => void;
}) {
  const invs = run.invocations;
  const firstOfFollowUp = new Map<number, string>();
  for (const i of invs) {
    const n = followUpOf(i.stageId);
    if (n !== undefined && !firstOfFollowUp.has(n)) firstOfFollowUp.set(n, i.id);
  }
  const acAfter = criteriaStage ? [...invs].reverse().find((i) => i.stageId === criteriaStage)?.id : undefined;
  const pendingFollowUps = (run.followUps ?? []).filter((f) => !firstOfFollowUp.has(f.n));
  const working = run.status === 'running' || run.status === 'queued';
  const waitingVerify = current?.status === 'awaiting_approval' && current.type === 'verify';
  const produced = current ? (defOf(current.id)?.produces ?? []).filter((f) => files.includes(f)) : [];
  const checks = run.criteria.length;
  const passed = run.criteria.filter((c) => c.status === 'pass').length;
  // Calls already finished when the page opens start folded; ones running then, or started later, stay open.
  const foldedAtLoad = useRef<Set<string> | null>(null);
  if (foldedAtLoad.current === null) foldedAtLoad.current = new Set(invs.filter((i) => i.status !== 'running').map((i) => i.id));
  const [toggled, setToggled] = useState<Record<string, boolean>>({});
  const isOpen = (id: string) => toggled[id] ?? !foldedAtLoad.current!.has(id);
  const followUpBubble = (n: number) => {
    const f = run.followUps?.find((x) => x.n === n);
    return f ? <div className="bubble">{f.message}</div> : null;
  };

  return (
    <div className="convo timeline">
      <div className="bubble prompt">{unfence(run.prompt)}</div>
      {invs.map((inv) => {
        const n = followUpOf(inv.stageId);
        return (
          <div key={inv.id} className="stack" style={{ gap: 14 }}>
            {n !== undefined && firstOfFollowUp.get(n) === inv.id && followUpBubble(n)}
            <Call inv={inv} open={isOpen(inv.id)} onToggle={() => setToggled((t) => ({ ...t, [inv.id]: !isOpen(inv.id) }))} />
            {inv.id === acAfter && checks > 0 && (
              <details className="ac-box">
                <summary>Acceptance criteria <span className="muted">· {checks} {passed ? `· ${passed} passed` : ''}</span></summary>
                <Criteria run={run} />
              </details>
            )}
          </div>
        );
      })}
      {pendingFollowUps.map((f) => <div key={f.n}>{followUpBubble(f.n)}</div>)}
      {working && !invs.some((i) => i.status === 'running') && <p className="muted row" style={{ gap: 8, margin: 0 }}><StatusIcon status="running" size={13} /> Working…</p>}

      {run.status === 'awaiting_approval' && current && (
        <div className="block needs">
          <div className="block-head"><StatusIcon status="awaiting_approval" size={18} /><span className="title">Needs you</span></div>
          <div className="block-body stack">{waitingVerify ? <ReviewGate run={run} /> : <Approval run={run} st={current} file={produced[0]} />}</div>
        </div>
      )}
      {run.status === 'completed' && (
        <div className="block">
          <div className="block-head">
            <StatusIcon status="done" size={18} />
            <span className="title">{run.merged ? `Merged into ${run.baseBranch}` : 'Ready to merge'}</span>
            {checks > 0 && <span className="aside">{passed} of {checks} checks passed</span>}
          </div>
          {!run.merged && <div className="block-body say">Look at the changes, then <b>Accept & merge</b> at the top. Not right? Say what to change below.</div>}
        </div>
      )}
      {run.status === 'completed' && !run.merged && <Details run={run} events={events} />}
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
      <button className="btn ghost small simple-details" onClick={onDetails}>Pipeline view</button>
    </div>
  );
}

/** One agent call: who and what; while running, what it's doing; once done, what it said. */
function Call({ inv, open, onToggle }: { inv: Run['invocations'][number]; open: boolean; onToggle: () => void }) {
  const running = inv.status === 'running';
  return (
    <div className={`call ${inv.status}${open ? '' : ' folded'}`}>
      <button type="button" className="call-head" aria-expanded={open} onClick={onToggle}>
        <ChevronRight size={13} className={`call-chev${open ? ' rot' : ''}`} aria-hidden />
        <AgentIcon name={inv.agent} stageId={inv.stageId} />
        <b>{agentLabel(inv.agent, inv.stageId) ?? inv.agent}</b>
        <span className="muted call-label">{inv.label}</span>
        <span className="spacer" />
        {(running || inv.status === 'failed') && <StatusIcon status={inv.status} size={13} />}
        <span className="muted small">{duration(inv.startedAt, inv.endedAt)}</span>
      </button>
      {!open ? null : running ? (
        <div className="call-activity">{inv.activity ? inv.activity.replace(/(?:\/[^\s/]+)+\/([^\s/]+)/g, '$1') : 'Thinking…'}</div>
      ) : inv.status !== 'done' && inv.error ? (
        <div className="call-out bad">{inv.error.split('\n')[0]}</div>
      ) : inv.summary ? (
        <div className="call-out"><Collapsible text={inv.summary} /></div>
      ) : null}
    </div>
  );
}

// ---------------------------------------------------------------- pipeline

const HULL_WORD = { done: 'Done', running: 'Running', awaiting: 'Needs you', pending: 'Waiting', failed: 'Failed', skipped: 'Skipped' } as const;

function Pipeline({ run, defOf }: { run: Run; defOf: (sid: string) => { optional?: boolean } | undefined }) {
  if (!run.stages.length) return null;
  return (
    <div className="hull-wrap">
      <ol className="hull" aria-label="Pipeline">
        {run.stages.map((st) => {
          const state: keyof typeof HULL_WORD =
            st.status === 'awaiting_approval' ? 'awaiting'
              : st.status === 'done' || st.status === 'running' || st.status === 'failed' || st.status === 'skipped' ? st.status
                : 'pending';
          const optional = !!defOf(st.id)?.optional || state === 'skipped';
          return (
            <li key={st.id} className={`hull-seg ${state}${optional ? ' optional' : ''}`} aria-current={state === 'running' ? 'step' : undefined}>
              <span className="hull-name">
                {state === 'done' && <Check size={11} aria-hidden className="hull-glyph" />}
                {state === 'failed' && <X size={11} aria-hidden className="hull-glyph" />}
                {st.id}
              </span>
              <span className="hull-agent">{agentLabel(st.agent, st.id) ?? '\u00a0'}{state === 'awaiting' ? ' · needs you' : ''}{state === 'skipped' ? ' · skipped' : ''}</span>
              <span className="sr-only">{HULL_WORD[state]}</span>
            </li>
          );
        })}
      </ol>
    </div>
  );
}

// ---------------------------------------------------------------- stages

function StageBlock({ run, st, def, files, events, onOpen }: {
  run: Run; st: StageState; def?: StageDef; files: string[]; events: LogEvent[]; onOpen: (f: string) => void;
}) {
  const [showLog, setShowLog] = useState(false);
  const invs = run.invocations.filter((i) => i.stageId === st.id && !i.taskId);
  const produced = (def?.produces ?? []).filter((f) => files.includes(f));
  const awaiting = st.status === 'awaiting_approval';
  const steps = events.filter((e) => e.kind === 'tool' && invs.some((i) => i.id === e.invocationId)).length;
  const isVerify = st.type === 'verify';

  return (
    <div className={`block ${awaiting ? 'needs' : st.status === 'failed' ? 'bad' : ''}`}>
      <div className="block-head">
        {isVerify ? <span className="agent-ico lg ok"><ShieldCheck size={16} /></span> : <AgentIcon name={st.agent} size="lg" stageId={st.id} />}
        <div>
          <div className="title">{followUpOf(st.id) !== undefined ? stageTitle(st.id) : isVerify ? 'Verification' : title(st.id)}</div>
          <div className="muted small">{agentLabel(st.agent, st.id)}{isVerify && def?.fixAgent ? ` · fixes by ${def.fixAgent}` : ''}</div>
        </div>
        <span className="aside">
          {isVerify && st.iterations ? <span>round {st.iterations}{def?.maxIterations ? ` of ${def.maxIterations}` : ''}</span> : null}
          {st.startedAt && (
            // Agents' working time only; the wait for you is shown separately.
            <span title="Time the agents spent on this stage">{duration(st.startedAt, st.awaitingSince ?? st.endedAt)}</span>
          )}
          {awaiting && st.awaitingSince && (
            <span title={new Date(st.awaitingSince).toLocaleString()}>
              waiting for you since {new Date(st.awaitingSince).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' })}
            </span>
          )}
          <span className={`row c-${toneOf(st.status)}`} style={{ gap: 6, fontWeight: 550 }}>
            <StatusIcon status={st.status} size={14} />
            {awaiting ? <span className="badge tone-warn">Needs you</span> : title(st.status)}
          </span>
        </span>
      </div>
      <div className="block-body stack">
        {st.status === 'running' && run.activity && invs.some((i) => i.status === 'running') && (
          <div className="row small c-blue" style={{ gap: 6 }}><StatusIcon status="running" size={13} />{run.activity.replace(/(?:\/[^\s/]+)+\/([^\s/]+)/g, '$1')}</div>
        )}
        {awaiting && isVerify ? (
          <ReviewGate run={run} />
        ) : awaiting ? (
          <Approval run={run} st={st} file={produced[0]} />
        ) : st.summary ? (
          <Collapsible text={st.summary} />
        ) : st.status === 'running' ? null : (
          <p className="hint">No summary.</p>
        )}
        {st.error && <div className="note bad">{st.error}</div>}
        {st.feedback.length > 0 && (
          <div className="hint">Your feedback: {st.feedback.map((f, i) => <div key={i}>“{f}”</div>)}</div>
        )}
        <div className="row wrap">
          {produced.length > 0 && (
            <div className="chips">
              {produced.map((f) => <button key={f} className="chip" onClick={() => onOpen(f)}><FileText size={13} />{f}</button>)}
            </div>
          )}
          <span className="spacer" />
          {invs.length > 0 && (
            <button className="disclose" onClick={() => setShowLog(!showLog)}>
              {steps} step{steps === 1 ? '' : 's'}{invs.length > 1 ? ` · ${invs.length} calls` : ''} {showLog ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
            </button>
          )}
        </div>
      </div>
      {showLog && <InvocationLog events={events} ids={invs.map((i) => i.id)} />}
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
      {long && <button className="disclose" onClick={() => setFull(!full)}>{full ? 'Show less' : 'Show more'}</button>}
    </div>
  );
}

function Approval({ run, st, file }: { run: Run; st: StageState; file?: string }) {
  const [doc, setDoc] = useState<string>();
  useEffect(() => {
    if (file) api<string>('GET', `/runs/${run.id}/artifacts/${file}`).then((t) => setDoc(String(t))).catch(() => setDoc(undefined));
  }, [file, run.id, run.updatedAt]);
  const plan = run.tasks.length > 0 && run.stages.findIndex((s) => s.id === st.id) < run.stages.findIndex((s) => s.type === 'fanout');

  return (
    <div className="stack">
      <div className="gate-head"><span className="badge tone-warn">Needs you</span></div>
      <p className="say" style={{ margin: 0 }}>
        Check this before the team continues. Approve, or tell the {agentLabel(st.agent, st.id) ?? 'agent'} what to change and it will redo this step.
      </p>
      {doc && <div className="doc-preview"><div className="doc-name">{file}</div><Markdown source={doc} /></div>}
      {plan && <TaskList tasks={run.tasks} />}
      <ApprovalControls run={run} />
    </div>
  );
}

const REVIEW_TAG: Record<string, string> = { needs_review: 'needs your review', fail: 'failing', waived: 'waived by you' };
// Auto-resolved criteria keep status "waived"; the tag above is chosen from `reviewed` first.
const REASON_TAG: Record<string, string> = { not_run: 'tester couldn\u2019t run the check', needs_human: 'needs a person to check', criterion_wrong: 'criterion looks wrong' };

function Criteria({ run }: { run: Run }) {
  const passed = run.criteria.filter(resolved).length;
  const reviewing = run.stages.some((s) => s.type === 'verify' && s.status === 'awaiting_approval');
  // Decisions can be changed whenever no agent is working on the run.
  const editable = !['running', 'queued'].includes(run.status);
  return (
    <div className="block">
      <div className="block-head">
        <ShieldCheck size={16} className="muted" />
        <span className="title">Acceptance criteria</span>
        <span className="aside">{passed}/{run.criteria.length} verified</span>
      </div>
      <div className="tl">
        {run.criteria.map((c) => (
          <div key={c.id} className={`tl-item ${c.status === 'waived' && c.reviewed !== 'auto' ? 'waived' : ''}`}>
            <span className="ico"><StatusIcon status={c.status} size={17} /></span>
            <div className="text">
              {c.text}<span className="tag">{c.id}</span>
              {c.check && c.check !== 'code' && <span className="tag" title="How the tester checks it">{c.check === 'ui' ? 'browser' : 'live app'}</span>}
              {REVIEW_TAG[c.status] && (
                <span className={`tag c-${c.reviewed === 'auto' ? 'amber' : c.status === 'fail' ? 'red' : c.status === 'waived' ? 'muted' : 'amber'}`}>
                  {c.reviewed === 'auto' ? 'not verified — check it' : c.reviewed === 'superseded' ? 'superseded by a follow-up'
                    : c.status === 'needs_review' && c.reviewReason ? REASON_TAG[c.reviewReason] : REVIEW_TAG[c.status]}
                </span>
              )}
              {c.reviewed === 'confirmed' && <span className="tag c-green">confirmed by you</span>}
            </div>
            <span className="right">{c.coveredBy.join(', ')}</span>
            {c.evidence && <div className="detail">+ {c.evidence.length > 300 ? `${c.evidence.slice(0, 300)}…` : c.evidence}</div>}
            {c.reviewNote && <div className="detail">{c.reviewed === 'superseded' || c.reviewed === 'auto' ? c.reviewNote : `Your note: ${c.reviewNote}`}</div>}
            {editable && (reviewing ? !resolved(c) || c.reviewed : c.reviewed) && <CriterionReview run={run} c={c} />}
          </div>
        ))}
      </div>
    </div>
  );
}

/** Confirm / waive one criterion during review, or undo an earlier decision. */
function CriterionReview({ run, c }: { run: Run; c: Run['criteria'][number] }) {
  const [note, setNote] = useState('');
  const review = (action: 'confirm' | 'waive' | 'reopen') =>
    api('POST', `/runs/${run.id}/criteria/${c.id}/review`, { action, note: note.trim() || undefined });
  if (c.reviewed) {
    return (
      <div className="review-row">
        <Action small kind="ghost" onRun={() => review('reopen')}>Undo — check it again</Action>
      </div>
    );
  }
  return (
    <div className="review-row">
      <input value={note} onChange={(e) => setNote(e.target.value)} placeholder="Note (optional): what you checked, or why it doesn't apply" />
      <Action small onRun={() => review('confirm')}>Confirm: it works</Action>
      <Action small kind="ghost" onRun={() => review('waive')}>Waive</Action>
    </div>
  );
}

/** Verification paused: the user decides the open criteria, then completes or sends it back. */
function ReviewGate({ run }: { run: Run }) {
  const open = run.criteria.filter((c) => !resolved(c));
  const failing = open.filter((c) => c.status === 'fail').length;
  const unsure = open.filter((c) => c.status !== 'fail').length;
  const [feedback, setFeedback] = useState('');
  const [note, setNote] = useState('');
  const bulk = (action: 'confirm' | 'waive') => async () => {
    const verb = action === 'confirm' ? 'Confirm' : 'Waive';
    if (!window.confirm(`${verb} all ${open.length} open criteria? You can undo each one afterwards.`)) return;
    await api('POST', `/runs/${run.id}/criteria/review`, { action, note: note.trim() || undefined });
  };
  return (
    <div className="stack">
      <p className="say" style={{ margin: 0 }}>
        {open.length
          ? <>Verification needs your decision on <b>{open.length}</b> criteria
              {failing > 0 && <> ({failing} still failing after the fix rounds)</>}
              {unsure > 0 && <>{failing > 0 ? ', and' : ' —'} {unsure} the tester couldn't check or thinks are wrong</>}.
              For each one in the list below: <b>Confirm</b> it if you checked it yourself, or <b>Waive</b> it if it's wrong or not needed.
              Or send the run back with feedback for another round of fixes.</>
          : <>Every criterion is decided. Complete verification to finish the run.</>}
      </p>
      {open.length > 1 && (
        <div className="review-row bulk">
          <input value={note} onChange={(e) => setNote(e.target.value)} placeholder="Note for all of them (optional), e.g. “checked the app myself”" />
          <Action small onRun={bulk('confirm')}>Confirm all {open.length}</Action>
          <Action small kind="ghost" onRun={bulk('waive')}>Waive all {open.length}</Action>
        </div>
      )}
      <textarea rows={2} value={feedback} onChange={(e) => setFeedback(e.target.value)} placeholder="Instructions for the engineer, to send it back for another round of fixes. To accept criteria, use Confirm instead." />
      <div className="row wrap">
        <Action kind="primary" disabled={open.length > 0} onRun={() => api('POST', `/runs/${run.id}/approve`)}>
          {open.length ? `Decide ${open.length} more to complete` : 'Complete verification'}
        </Action>
        <Action disabled={!feedback.trim()} onRun={() => api('POST', `/runs/${run.id}/reject`, { feedback })}>Send back for fixes</Action>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------- details

function Details({ run, events }: { run: Run; events: LogEvent[] }) {
  const diff = useFetch<RunDiff>(`/runs/${run.id}/diff`, [run.updatedAt]);
  const changed = diff.data ? `Changed files (${diff.data.files?.length ?? 0})` : 'Changed files';
  const [tab, setTab] = useState<DetailTab>('files');
  return (
    <section className="stack" style={{ marginTop: 12 }}>
      <div className="row wrap">
        <h2>Details</h2>
        <span className="spacer" />
        <Tabs<DetailTab> value={tab} onChange={setTab} tabs={[['files', changed], ['log', 'Full log']]} />
      </div>
      {tab === 'files' && <ChangedFiles d={diff} />}
      {tab === 'log' && <InvocationLog events={events} tall />}
    </section>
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

/** Left column: live agents first, then the run's finished calls and the artifacts its agents produced. */
function SideColumn({ run, running, files, onOpen }: { run: Run; running: Row[]; files: string[]; onOpen: (f: string) => void }) {
  const [sel, setSel] = useState<number | 'all'>('all');
  const rounds = [...new Set([0, ...run.stages.map((s) => roundOf(s.id)), ...run.invocations.map((i) => roundOf(i.stageId)), ...(run.followUps ?? []).map((f) => f.n)])].sort((a, b) => a - b);
  const round = typeof sel === 'number' && !rounds.includes(sel) ? 'all' : sel;
  const shownRunning = running.filter((r) => round === 'all' || roundOf(r.inv.stageId) === round);
  const calls = filterByRound(run.invocations, round);
  const past = calls.filter((i) => i.status !== 'running').reverse();
  return (
    <>
      {rounds.length > 1 && (
        <select className="round-select" aria-label="Show agent calls of" value={round}
          onChange={(e) => setSel(e.target.value === 'all' ? 'all' : Number(e.target.value))}>
          <option value="all">All</option>
          {rounds.map((n) => <option key={n} value={n}>{n === 0 ? 'Original' : `Follow-up ${n}`}</option>)}
        </select>
      )}
      {shownRunning.length > 0 && (
        <div className="side-group">
          <div className="side-title">Working now</div>
          <AgentRows rows={shownRunning} showProject={false} />
        </div>
      )}
      {past.length > 0 && (
        <div className="side-group">
          <div className="side-title">Agent calls ({calls.length})</div>
          <div className="block" role="list">
            {past.map((i) => (
              <div key={i.id} role="listitem" className="call-row" title={i.error ?? i.summary ?? ''}>
                <AgentIcon name={i.agent} stageId={i.stageId} />
                <div style={{ minWidth: 0 }}>
                  <div className="name">{agentLabel(i.agent, i.stageId)}</div>
                  <div className="sub">{i.label}</div>
                </div>
                <div className="call-meta">
                  <span className={`row c-${toneOf(i.status)}`} style={{ gap: 5, justifyContent: 'flex-end' }}><StatusIcon status={i.status} size={12} />{i.status}</span>
                  <div>{duration(i.startedAt, i.endedAt)}</div>
                  <a className="c-blue" href={`/api/runs/${run.id}/logs/${i.id}`} target="_blank" rel="noreferrer">raw</a>
                </div>
              </div>
            ))}
          </div>
        </div>
      )}
      {calls.length === 0 && rounds.length > 1 && <p className="hint">No agent calls in this round.</p>}
      <div className="side-group">
        <div className="side-title">Artifacts ({files.length})</div>
        {files.length
          ? <div className="chips">{files.map((f) => <button key={f} className="chip" onClick={() => onOpen(f)}><FileText size={13} /><span>{f}</span></button>)}</div>
          : <p className="hint">No artifacts yet.</p>}
      </div>
    </>
  );
}

// ---------------------------------------------------------------- follow-up box

const FOLLOW_UP_DISABLED: Record<string, string> = {
  running: 'Agents are working. You can send a follow-up when this run finishes.',
  queued: 'Agents are working. You can send a follow-up when this run finishes.',
  awaiting_approval: 'Waiting for your approval. Approve or send back first.',
  interrupted: 'Resume this run first, then you can follow up.',
};

function FollowUpBox({ run }: { run: Run }) {
  const [message, setMessage] = useState('');
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string>();
  const enabled = ['completed', 'failed', 'cancelled'].includes(run.status);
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
      <div className="followup-row">
        <textarea
          rows={2}
          value={message}
          disabled={!enabled || busy}
          placeholder="Ask for a change or something more…"
          aria-label="Follow-up message"
          onChange={(e) => setMessage(e.target.value)}
          onKeyDown={(e) => {
            if (e.key !== 'Enter' || e.nativeEvent.isComposing || e.keyCode === 229) return;
            if (e.shiftKey && !e.metaKey && !e.ctrlKey) return;
            e.preventDefault();
            void send();
          }}
        />
        <button className="btn light" disabled={!enabled || busy || !message.trim()} onClick={send} aria-label="Send follow-up">
          <SendHorizontal size={14} /> Send <span className="kbd">↵</span>
        </button>
      </div>
      {err && <span className="action-error">{err}</span>}
      {!enabled && <p className="hint">{FOLLOW_UP_DISABLED[run.status]}</p>}
      {enabled && (run.status === 'failed' || run.status === 'cancelled') && (
        <p className="hint">Unfinished stages pick up where they stopped, with your message as a note. Ask to skip one, or ask for something new, and it does that instead.</p>
      )}
      {enabled && run.merged && <p className="hint">Follow-ups reopen this run; you'll merge the new commits again.</p>}
    </div>
  );
}

/** How a follow-up on a stopped run was read: which stages resumed or were skipped, and whether new work follows. */
function RouteNote({ route, chosen, workflow }: { route: NonNullable<NonNullable<Run['followUps']>[number]['route']>; chosen: boolean; workflow: string }) {
  const list = (ids: string[]) => ids.map(stageTitle).join(', ');
  const stopped = route.resumed.length > 0 || route.skipped.length > 0;
  const size = route.size === 'full'
    ? <>{stopped ? 'Then runs' : 'Runs'} the full <b>{workflow}</b> workflow for it.</>
    : route.size === 'small'
      ? <>{stopped ? 'Then a' : 'A'} <b>small follow-up</b>: spec, build, verify.</>
      : route.newWork ? <>{stopped ? 'Then builds' : 'Builds'} what you asked for.</> : <>No new work.</>;
  return (
    <p className="say">
      {route.resumed.length > 0 && <>Resumed <b>{list(route.resumed)}</b>. </>}
      {route.skipped.length > 0 && <>Skipped <b>{list(route.skipped)}</b>. </>}
      {size}{route.size && chosen ? ' (your choice)' : ''}{' '}
      {route.reasoning && <span className="muted">{route.reasoning}</span>}
    </p>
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
