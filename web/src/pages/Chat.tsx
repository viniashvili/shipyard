import { useCallback, useEffect, useRef, useState } from 'react';
import { ArrowDown, ArrowUp, Check, MessageSquare, Pencil, Plus, Sparkles, Square, Trash2, X } from 'lucide-react';
import {
  api, ApiError, navigate, useConnected, useFetch, useLive,
  type ChatMessage, type ChatSummary, type Library, type Proposal, type ToolUse,
} from '../api.ts';
import { Action, ErrorNote, Link, Markdown, ago } from '../components.tsx';
import { StatusIcon } from '../icons.tsx';
import { useUi } from '../ui.tsx';
import { firstLine } from '../util.ts';
import { CHAT_MODELS, modelLabel, settingsChatModel } from '../models.ts';
import { RunCard } from './RunCard.tsx';
import { COMPACT_HINT, CompactButton, CompactedDivider, ContextMeter, HandoffChip, HandoffDialog } from './ChatContext.tsx';

type ProposalMsg = Extract<ChatMessage, { kind: 'proposal' }>;
interface Draft { id: string; text: string; tools: ToolUse[] }

const SUGGESTIONS = ['How is this project structured?', 'Where is authentication handled?', 'Add a dark-mode toggle'];
const HINT_BUSY = 'Wait for the reply or press Stop';

const byUpdated = (a: ChatSummary, b: ChatSummary) => b.updatedAt.localeCompare(a.updatedAt);
function upsertChat(list: ChatSummary[], c: ChatSummary) {
  const i = list.findIndex((x) => x.id === c.id);
  const next = i < 0 ? [c, ...list] : list.map((x, j) => (j === i ? { ...x, ...c } : x));
  return next.sort(byUpdated);
}
function upsertMessage(list: ChatMessage[], m: ChatMessage) {
  const i = list.findIndex((x) => x.id === m.id);
  if (i < 0) return [...list, m];
  const next = list.slice();
  next[i] = m;
  return next;
}
const shorten = (s: string, n = 80) => (s.length > n ? `${s.slice(0, n)}…` : s);

/** Create an empty chat in a project (shared by the chat tab, "New chat" buttons and the palette). */
export const createChat = (projectId: string, model?: string) => api<ChatSummary>('POST', `/projects/${projectId}/chats`, model ? { model } : {});

/**
 * "New chat" entry point: a fresh chat in `projectId`, else in the project with the latest run
 * (falling back to the first project); with no projects it opens Add project.
 */
export function useNewChat() {
  const ui = useUi();
  return async (projectId?: string) => {
    if (!ui.projects.length) { ui.addProject(); return; }
    const id = projectId ?? ui.runs.find((r) => ui.projects.some((p) => p.id === r.projectId))?.projectId ?? ui.projects[0].id;
    const c = await createChat(id);
    navigate(`/projects/${id}/chat/${c.id}`);
  };
}

// ---------------------------------------------------------------- tab (list + pane)
export function ChatTab({ projectId, chatId }: { projectId: string; chatId?: string }) {
  const connected = useConnected();
  const [chats, setChats] = useState<ChatSummary[]>();
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState<Set<string>>(new Set());
  const [drawer, setDrawer] = useState(false);
  const [version, setVersion] = useState(0);
  const wasConnected = useRef(connected);

  const load = useCallback(() => {
    api<ChatSummary[]>('GET', `/projects/${projectId}/chats`)
      .then((d) => { setChats([...d].sort(byUpdated)); setError(undefined); setBusy(new Set(d.filter((c) => c.streaming).map((c) => c.id))); })
      .catch((e) => setError(e.message));
  }, [projectId]);
  useEffect(() => { setChats(undefined); load(); }, [load]);
  useEffect(() => {
    if (connected && !wasConnected.current) { load(); setVersion((v) => v + 1); }
    wasConnected.current = connected;
  }, [connected, load]);

  useLive((m) => {
    if (m.type !== 'chat' || m.projectId !== projectId) return;
    const ev = m.event;
    if (ev.kind === 'chat') {
      setChats((l) => upsertChat(l ?? [], ev.chat));
      setBusy((s) => { const n = new Set(s); if (ev.chat.streaming) n.add(m.chatId); else n.delete(m.chatId); return n; });
    } else if (ev.kind === 'start') setBusy((s) => new Set(s).add(m.chatId));
    else if (ev.kind === 'done') setBusy((s) => { const n = new Set(s); n.delete(m.chatId); return n; });
  }, [projectId]);

  const selected = chatId ?? chats?.[0]?.id;
  const current = chats?.find((c) => c.id === selected);
  const open = (id: string) => { setDrawer(false); navigate(`/projects/${projectId}/chat/${id}`); };

  const create = async (model?: string) => {
    const c = await createChat(projectId, model);
    setChats((l) => upsertChat(l ?? [], c));
    return c;
  };

  return (
    <div className="chat-shell">
      <ChatList
        projectId={projectId} chats={chats} error={error} selected={selected} busy={busy} open={drawer}
        onPick={open}
        onNew={async () => { const c = await create(); open(c.id); }}
        onRenamed={(c) => setChats((l) => upsertChat(l ?? [], c))}
        onDeleted={(id) => {
          const rest = (chats ?? []).filter((c) => c.id !== id);
          setChats(rest);
          if (id === selected) { setDrawer(false); navigate(rest[0] ? `/projects/${projectId}/chat/${rest[0].id}` : `/projects/${projectId}`); }
        }}
        onClose={() => setDrawer(false)}
      />
      {drawer && <div className="chat-scrim" onClick={() => setDrawer(false)} />}
      <ChatPane
        key={`${selected ?? 'none'}-${version}`}
        projectId={projectId} chatId={selected} summary={current} streamingList={selected ? busy.has(selected) : false}
        onSummary={(c) => setChats((l) => upsertChat(l ?? [], c))}
        onCreate={create}
        onCreated={open}
        onToggleList={() => setDrawer((d) => !d)}
      />
    </div>
  );
}

// ---------------------------------------------------------------- left list
function ChatList({ projectId, chats, error, selected, busy, open, onPick, onNew, onRenamed, onDeleted, onClose }: {
  projectId: string; chats?: ChatSummary[]; error?: string; selected?: string; busy: Set<string>; open: boolean;
  onPick: (id: string) => void; onNew: () => Promise<void>; onRenamed: (c: ChatSummary) => void; onDeleted: (id: string) => void; onClose: () => void;
}) {
  const [editing, setEditing] = useState<string>();
  const [draft, setDraft] = useState('');
  const [err, setErr] = useState<{ id: string; text: string }>();
  const [creating, setCreating] = useState(false);

  const newChat = async () => {
    setCreating(true);
    try { await onNew(); } catch (e) { setErr({ id: '', text: (e as Error).message }); } finally { setCreating(false); }
  };
  const commit = async (c: ChatSummary) => {
    const title = draft.trim();
    setEditing(undefined);
    if (!title || title === c.title) return;
    try { onRenamed(await api<ChatSummary>('PATCH', `/projects/${projectId}/chats/${c.id}`, { title })); } catch (e) { setErr({ id: c.id, text: (e as Error).message }); }
  };
  const remove = async (c: ChatSummary) => {
    if (!window.confirm('Delete this chat and its messages?')) return;
    try { await api('DELETE', `/projects/${projectId}/chats/${c.id}`); onDeleted(c.id); } catch (e) { setErr({ id: c.id, text: (e as Error).message }); }
  };

  return (
    <aside className={`chat-list ${open ? 'open' : ''}`} aria-label="Chats">
      <div className="chat-list-head">
        <span className="label">Chats</span>
        <button className="icon-btn" aria-label="New chat" disabled={creating} onClick={newChat}><Plus size={15} /></button>
        <button className="icon-btn chat-list-close" aria-label="Close chat list" onClick={onClose}><X size={15} /></button>
      </div>
      <div className="chat-list-body">
        {err?.id === '' && <div className="action-error">{err.text}</div>}
        {error && <ErrorNote error={error} />}
        {!chats && !error && <p className="hint">Loading…</p>}
        {chats && !chats.length && (
          <div className="stack">
            <p className="hint">No chats yet</p>
            <button className="btn small" onClick={newChat} disabled={creating}><Plus size={13} /> New chat</button>
          </div>
        )}
        {chats?.map((c) => (
          <div key={c.id} className="chat-list-item">
            <div
              className={`pick ${c.id === selected ? 'active' : ''}`}
              role="button"
              tabIndex={0}
              aria-current={c.id === selected}
              onClick={() => editing !== c.id && onPick(c.id)}
              onKeyDown={(e) => { if (e.target === e.currentTarget && (e.key === 'Enter' || e.key === ' ')) { e.preventDefault(); onPick(c.id); } }}
            >
              {busy.has(c.id) ? <StatusIcon status="running" size={14} /> : <MessageSquare size={14} className="muted" />}
              {editing === c.id ? (
                <input
                  autoFocus
                  aria-label="Chat title"
                  value={draft}
                  onFocus={(e) => e.target.select()}
                  onClick={(e) => e.stopPropagation()}
                  onChange={(e) => setDraft(e.target.value)}
                  onBlur={() => commit(c)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') commit(c);
                    if (e.key === 'Escape') setEditing(undefined);
                  }}
                />
              ) : <span className="pick-name">{c.title}</span>}
              <span className="chat-list-actions">
                <button className="icon-btn" aria-label="Rename chat" onClick={(e) => { e.stopPropagation(); setDraft(c.title); setEditing(c.id); }}><Pencil size={13} /></button>
                <button className="icon-btn" aria-label="Delete chat" onClick={(e) => { e.stopPropagation(); remove(c); }}><Trash2 size={13} /></button>
              </span>
              <span className="pick-desc">{ago(c.updatedAt)}</span>
            </div>
            {err?.id === c.id && <div className="action-error">{err.text}</div>}
          </div>
        ))}
      </div>
    </aside>
  );
}

// ---------------------------------------------------------------- pane
function ChatPane({ projectId, chatId, summary, streamingList, onSummary, onCreate, onCreated, onToggleList }: {
  projectId: string; chatId?: string; summary?: ChatSummary; streamingList: boolean;
  onSummary: (c: ChatSummary) => void; onCreate: (model?: string) => Promise<ChatSummary>; onCreated: (id: string) => void; onToggleList: () => void;
}) {
  const ui = useUi();
  const project = ui.projects.find((p) => p.id === projectId);
  const lib = useFetch<Library>(`/library?project=${encodeURIComponent(projectId)}`);
  const [messages, setMessages] = useState<ChatMessage[]>([]);
  const [loaded, setLoaded] = useState(!chatId);
  const [error, setError] = useState<string>();
  const [draft, setDraft] = useState<Draft | null>(null);
  const [streaming, setStreaming] = useState(streamingList);
  const [stopping, setStopping] = useState(false);
  const [pending, setPending] = useState<string[]>([]);
  const [text, setText] = useState('');
  const [sending, setSending] = useState(false);
  const [composerErr, setComposerErr] = useState<string>();
  const [hint, setHint] = useState(false);
  const [handoffOpen, setHandoffOpen] = useState(false);
  const compacting = !!summary?.compacting;
  const [pendingModel, setPendingModel] = useState<string | null>(null);
  const [newBelow, setNewBelow] = useState(false);
  const thread = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const buf = useRef('');
  const raf = useRef(0);
  const input = useRef<HTMLTextAreaElement>(null);
  const base = chatId ? `/projects/${projectId}/chats/${chatId}` : '';

  const reload = useCallback(() => {
    if (!chatId) return;
    api<{ chat: ChatSummary; messages: ChatMessage[] }>('GET', base)
      .then((d) => { setMessages(d.messages); setStreaming(!!d.chat.streaming); setLoaded(true); setError(undefined); onSummary(d.chat); })
      .catch((e) => { setError(e.message); setLoaded(true); });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [chatId, projectId]);
  useEffect(() => { reload(); }, [reload]);

  const flush = useCallback(() => {
    raf.current = 0;
    const add = buf.current;
    buf.current = '';
    if (add) setDraft((d) => (d ? { ...d, text: d.text + add } : d));
  }, []);
  useEffect(() => () => { if (raf.current) cancelAnimationFrame(raf.current); }, []);

  useLive((m) => {
    if (m.type !== 'chat' || m.chatId !== chatId) return;
    const ev = m.event;
    switch (ev.kind) {
      case 'start':
        buf.current = '';
        setStreaming(true);
        setDraft({ id: ev.messageId, text: '', tools: [] });
        break;
      case 'text':
        setDraft((d) => d ?? { id: ev.messageId, text: '', tools: [] });
        buf.current += ev.delta;
        if (!raf.current) raf.current = requestAnimationFrame(flush);
        break;
      case 'tool':
        setStreaming(true);
        setDraft((d) => ({ id: ev.messageId, text: d?.text ?? '', tools: [...(d?.tools ?? []), { name: ev.name, arg: ev.arg }] }));
        break;
      case 'message':
        setMessages((l) => upsertMessage(l, ev.message));
        if (ev.message.kind === 'user') setPending((p) => p.slice(1));
        if (ev.message.kind === 'assistant') { buf.current = ''; setDraft(null); }
        break;
      case 'chat':
        onSummary(ev.chat);
        break;
      case 'done':
        buf.current = '';
        setDraft(null);
        setStreaming(false);
        setStopping(false);
        break;
    }
  }, [chatId, flush]);

  // scrolling
  const onScroll = () => {
    const el = thread.current;
    if (!el) return;
    stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 80;
    if (stick.current) setNewBelow(false);
  };
  const toBottom = () => {
    const el = thread.current;
    if (el) el.scrollTop = el.scrollHeight;
    stick.current = true;
    setNewBelow(false);
  };
  useEffect(() => {
    if (stick.current) toBottom();
    else setNewBelow(true);
  }, [messages, draft, pending, streaming]);
  useEffect(() => { if (loaded) toBottom(); }, [loaded]);

  /** Returns false when the message was not sent (so the caller can restore the draft). */
  const send = async (body: string): Promise<boolean> => {
    const value = body.trim();
    if (!value) return false;
    if (streaming || compacting) { setHint(true); return false; }
    setSending(true);
    setComposerErr(undefined);
    setHint(false);
    setPending((p) => [...p, value]);
    stick.current = true;
    try {
      let id = chatId;
      if (!id) id = (await onCreate(pendingModel ?? undefined)).id;
      const r = await api<{ message: ChatMessage }>('POST', `/projects/${projectId}/chats/${id}/messages`, { text: value });
      setMessages((l) => upsertMessage(l, r.message));
      setPending((p) => p.slice(1));
      setStreaming(true);
      if (!chatId) onCreated(id);
      return true;
    } catch (e) {
      setPending((p) => p.slice(1));
      if (e instanceof ApiError && (e.code === 'CONFLICT' || /already|streaming/i.test(e.message))) setHint(true);
      else setComposerErr((e as Error).message);
      return false;
    } finally {
      setSending(false);
    }
  };
  const submit = () => {
    const v = text;
    if (!v.trim() || sending) return;
    if (streaming || compacting) { setHint(true); return; }
    setText('');
    send(v).then((ok) => { if (!ok) setText((cur) => cur || v); });
  };

  const stop = async () => {
    if (!chatId) return;
    setStopping(true);
    try {
      await api('POST', `${base}/stop`);
    } catch (e) {
      setComposerErr((e as Error).message);
    }
    setTimeout(() => setStopping(false), 4000);
  };

  useEffect(() => {
    const el = input.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${Math.min(el.scrollHeight, 200)}px`;
  }, [text]);

  const lastUser = (idx: number) => {
    for (let i = idx - 1; i >= 0; i--) if (messages[i].kind === 'user') return (messages[i] as Extract<ChatMessage, { kind: 'user' }>).text;
    return undefined;
  };
  const chooseModel = async (model: string | null) => {
    setComposerErr(undefined);
    if (!chatId || !summary) { setPendingModel(model); return; }
    const before = summary;
    onSummary({ ...summary, model });
    try { onSummary(await api<ChatSummary>('PATCH', base, { model })); }
    catch (e) { onSummary(before); setComposerErr((e as Error).message); }
  };
  const patchMessage = (m: ChatMessage) => setMessages((l) => upsertMessage(l, m));
  const hasDraftContent = !!draft && (!!draft.text || draft.tools.length > 0);
  const empty = loaded && !messages.length && !pending.length && !streaming;
  const title = summary?.title ?? 'New chat';
  const disabled = project && !project.exists;
  const emptyLibrary = !!lib.data && lib.data.agents.length === 0 && lib.data.workflows.length === 0;

  return (
    <section className="chat-pane">
      <div className="chat-pane-head">
        <button className="btn ghost small chat-list-toggle" onClick={onToggleList}><MessageSquare size={14} /> Chats</button>
        <span className="chat-pane-title">{title}</span>
        {chatId && <HandoffChip summary={summary} onOpen={() => setHandoffOpen(true)} />}
      </div>
      <div className="chat-thread" ref={thread} onScroll={onScroll} role="log" aria-live="polite" aria-relevant="additions" aria-label="Conversation">
        <div className="chat-thread-inner">
          {!loaded && <p className="hint">Loading…</p>}
          {error && <div className="stack"><ErrorNote error={error} /><div><button className="btn small" onClick={reload}>Retry</button></div></div>}
          {empty && (
            <div className="empty chat-empty">
              <MessageSquare size={28} className="muted" aria-hidden />
              <h2>Chat about {project?.name ?? 'this project'}</h2>
              <p className="hint">The assistant can answer questions, look through the repo and propose tasks. Nothing starts until you press Start.</p>
              {emptyLibrary && (
                <div className="note info" role="status">
                  Your library is empty, so chat can't propose runs yet. Create an agent or workflow first, for example with Generate with AI, in <Link to={`/projects/${projectId}/agents/definitions`}>Definitions</Link>.
                </div>
              )}
              <div className="row wrap" style={{ justifyContent: 'center' }}>
                {(emptyLibrary ? SUGGESTIONS.slice(0, 2) : SUGGESTIONS).map((s) => (
                  <button key={s} className="chip" onClick={() => { setText(s); input.current?.focus(); }}>{s}</button>
                ))}
              </div>
            </div>
          )}
          {inTurnOrder(messages).map(({ m, i }) => {
            switch (m.kind) {
              case 'user': return <div key={m.id} className="bubble">{m.text}</div>;
              case 'assistant': return (
                <div key={m.id} className="chat-reply">
                  <ToolGroup tools={m.tools} />
                  {m.text && <div className="say"><Markdown source={m.text} /></div>}
                  {m.stopped && <div className="hint">Stopped</div>}
                </div>
              );
              case 'error': {
                const retry = lastUser(i);
                return (
                  <div key={m.id} className="note bad chat-error">
                    <span>{m.text}</span>
                    {retry && !/^(Compact|Auto-compact)/.test(m.text) && <button className="btn ghost small" disabled={streaming || sending} onClick={() => send(retry)}>Retry</button>}
                  </div>
                );
              }
              case 'compacted': return <CompactedDivider key={m.id} msg={m} />;
              case 'proposal': return (
                <ProposalCard key={m.id} projectId={projectId} chatId={chatId!} msg={m} workflows={lib.data?.workflows.map((w) => w.name) ?? []} onUpdate={patchMessage} />
              );
            }
          })}
          {pending.map((p, i) => <div key={`p${i}`} className="bubble pending">{p}</div>)}
          {streaming && draft && hasDraftContent && (
            <div className="chat-reply">
              <ToolGroup tools={draft.tools} live />
              {draft.text && <div className="say"><Markdown source={draft.text} /><span className="caret" aria-hidden /></div>}
            </div>
          )}
          {streaming && !hasDraftContent && messages[messages.length - 1]?.kind !== 'assistant' && (
            <div className="say row" style={{ color: 'var(--text-2)' }}><StatusIcon status="running" size={14} /> Reading the code…</div>
          )}
        </div>
      </div>
      {newBelow && <button className="chip chat-new" onClick={toBottom}><ArrowDown size={12} /> New messages</button>}
      <div className="chat-composer">
        <div className="card chat-composer-card">
          <textarea
            ref={input}
            className="composer"
            rows={1}
            value={text}
            disabled={disabled}
            aria-label="Message"
            placeholder={disabled ? 'This folder no longer exists' : 'Ask about the code, or describe a change…'}
            onChange={(e) => { setText(e.target.value); setHint(false); }}
            onKeyDown={(e) => {
              if (e.key !== 'Enter' || e.nativeEvent.isComposing || e.keyCode === 229) return;
              if (e.shiftKey && !e.metaKey && !e.ctrlKey) return;
              e.preventDefault();
              submit();
            }}
          />
          <div className="row chat-composer-foot">
            <span className="hint"><span className="mono">↵</span> to send · <span className="mono">⇧↵</span> for new line</span>
            {(hint || compacting) && <span className="action-error">{compacting ? COMPACT_HINT : HINT_BUSY}</span>}
            {composerErr && <span className="action-error">{composerErr}</span>}
            <span className="spacer" />
            <ChatModelPicker
              value={chatId ? summary?.model ?? null : pendingModel}
              defaultModel={summary?.effectiveModel ?? settingsChatModel(ui.settings ?? {})}
              disabled={!loaded || compacting || !!disabled} streaming={streaming} onChange={chooseModel}
            />
            <ContextMeter tokens={summary?.contextTokens} window={summary?.contextWindow} busy={streaming || compacting} />
            <CompactButton
              projectId={projectId} chatId={chatId} summary={summary} streaming={streaming} disabled={!!disabled}
              hasMessages={messages.length > 0} onError={setComposerErr}
            />
            {streaming ? (
              <button className="btn danger" onClick={stop} disabled={stopping} aria-label="Stop">
                {stopping ? <StatusIcon status="running" size={13} /> : <Square size={13} />} Stop
              </button>
            ) : (
              <button className="btn light" onClick={submit} disabled={disabled || compacting || sending || !text.trim()} aria-label="Send">
                {sending ? <StatusIcon status="running" size={13} /> : <ArrowUp size={14} />} Send
              </button>
            )}
          </div>
        </div>
      </div>
      {handoffOpen && chatId && (
        <HandoffDialog
          projectId={projectId} chatId={chatId} summary={summary} onClose={() => setHandoffOpen(false)}
          onSaved={(h) => summary && onSummary({ ...summary, handoffAt: h.updatedAt })}
        />
      )}
    </section>
  );
}

const CHAT_MODEL_LABELS: Record<string, string> = { opus: 'Opus', sonnet: 'Sonnet', haiku: 'Haiku' };

/** Per-chat model choice. Empty value = follow the project/Settings model. */
export function ChatModelPicker({ value, defaultModel, disabled, streaming, onChange }: {
  value: string | null; defaultModel: string; disabled: boolean; streaming?: boolean; onChange: (m: string | null) => void;
}) {
  return (
    <select
      className="chat-model-select" aria-label="Chat model" value={value ?? ''} disabled={disabled}
      title={streaming ? 'Applies to the next message' : 'Model for this chat'}
      onChange={(e) => onChange(e.target.value || null)}
    >
      <option value="">{`Default (${modelLabel(defaultModel)})`}</option>
      {CHAT_MODELS.map((m) => <option key={m} value={m}>{CHAT_MODEL_LABELS[m]}</option>)}
    </select>
  );
}

/**
 * The assistant proposes runs mid-reply, so a proposal is stored before the reply text it belongs to.
 * Show each turn's proposals after the assistant's reply, so the card follows its explanation.
 */
function inTurnOrder<M extends { kind: string }>(messages: M[]): { m: M; i: number }[] {
  const out: { m: M; i: number }[] = [];
  let held: { m: M; i: number }[] = [];
  messages.forEach((m, i) => {
    if (m.kind === 'proposal') held.push({ m, i });
    else if (m.kind === 'assistant') { out.push({ m, i }, ...held); held = []; }
    else { out.push(...held, { m, i }); held = []; }
  });
  return [...out, ...held];
}

/** The assistant's own tools read better as actions. */
const TOOL_LABELS: Record<string, string> = {
  mcp__shipyard__propose_run: 'Proposed a run',
  mcp__shipyard__propose_follow_up: 'Proposed a follow-up',
  mcp__shipyard__list_runs: 'Looked at runs',
  mcp__shipyard__get_run: 'Read a run',
};
const toolLabel = (name: string) => TOOL_LABELS[name] ?? name.replace(/^mcp__[^_]+__/, '');

// ---------------------------------------------------------------- tool activity
function ToolGroup({ tools, live }: { tools: ToolUse[]; live?: boolean }) {
  const [open, setOpen] = useState(false);
  if (!tools.length) return null;
  const counts = new Map<string, number>();
  for (const t of tools) counts.set(toolLabel(t.name), (counts.get(toolLabel(t.name)) ?? 0) + 1);
  const label = tools.length === 1
    ? `${toolLabel(tools[0].name)}${tools[0].arg ? `: ${shorten(tools[0].arg, 60)}` : ''}`
    : [...counts].map(([n, c]) => `${n} ${c}`).join(' · ');
  return (
    <div className="tool-group">
      <button className="disclose" aria-expanded={open} onClick={() => setOpen((o) => !o)}>
        <span aria-hidden>{open ? '▾' : '▸'}</span> {label}
      </button>
      {open && (
        <div className="log compact tool-list">
          {tools.map((t, i) => {
            const line = t.arg ? `${toolLabel(t.name)}: ${t.arg}` : toolLabel(t.name);
            return (
              <div key={i} className="log-line kind-tool" title={line}>
                <span className="log-text">{shorten(line)}{live && i === tools.length - 1 && <> <StatusIcon status="running" size={11} /></>}</span>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}

// ---------------------------------------------------------------- proposals
function ProposalCard({ projectId, chatId, msg, workflows, onUpdate }: {
  projectId: string; chatId: string; msg: ProposalMsg; workflows: string[]; onUpdate: (m: ChatMessage) => void;
}) {
  const p: Proposal = msg.proposal;
  const isRun = p.kind === 'run';
  const [prompt, setPrompt] = useState(p.prompt);
  const [workflow, setWorkflow] = useState(p.workflow || 'auto');
  const [economy, setEconomy] = useState(false);
  const base = `/projects/${projectId}/chats/${chatId}/proposals/${p.id}`;

  if (p.status === 'started') {
    return p.runId
      ? <RunCard runId={p.runId} />
      : <div className="block"><div className="block-head"><StatusIcon status="running" size={15} /><span className="title">Starting…</span></div></div>;
  }
  if (p.status === 'dismissed') {
    return <div className="hint chat-dismissed">Dismissed · {firstLine(p.prompt)}</div>;
  }

  const options = ['auto', ...workflows.filter((w) => w !== 'auto')];
  if (workflow && !options.includes(workflow)) options.push(workflow);
  return (
    <div className="block" role="group" aria-label="Run proposal">
      <div className="block-head">
        <Sparkles size={15} className="c-violet" />
        <span className="title">{isRun ? 'Proposed run' : 'Proposed follow-up'}</span>
      </div>
      <div className="block-body stack">
        {p.reason && <div className="say"><span className="muted">{p.reason}</span></div>}
        <label className="field">
          <span>{isRun ? 'Prompt' : 'Message'}</span>
          <textarea rows={4} aria-label={isRun ? 'Prompt' : 'Message'} value={prompt} onChange={(e) => setPrompt(e.target.value)} />
        </label>
        {isRun ? (
          <label className="field">
            <span>Workflow</span>
            <select value={workflow} onChange={(e) => setWorkflow(e.target.value)}>
              {options.map((w) => <option key={w} value={w}>{w === 'auto' ? 'auto — let the assistant decide' : w}</option>)}
            </select>
          </label>
        ) : p.targetRunId && (
          <div className="meta-line">Continues run <Link to={`/runs/${p.targetRunId}`} className="c-blue">{p.targetRunId}</Link> on its branch</div>
        )}
        {isRun && (
          <label className="check"><input type="checkbox" checked={economy} onChange={(e) => setEconomy(e.target.checked)} /> Economy (Haiku)</label>
        )}
        {p.error && <div className="note bad">{p.error}</div>}
        <div className="row wrap">
          <Action
            kind="primary"
            disabled={!prompt.trim()}
            onRun={async () => {
              const r = await api<{ message: ChatMessage }>('POST', `${base}/start`, {
                prompt, ...(isRun ? { workflow, modelOverride: economy ? 'haiku' : undefined } : {}),
              });
              onUpdate(r.message);
            }}
          ><Check size={14} /> Start</Action>
          <Action kind="ghost" onRun={async () => { const r = await api<{ message: ChatMessage }>('POST', `${base}/dismiss`); onUpdate(r.message); }}>Dismiss</Action>
        </div>
        <p className="hint">Nothing starts until you press Start.</p>
      </div>
    </div>
  );
}
