import { useEffect, useState, useSyncExternalStore } from 'react';
import type { AgentDef, CatalogItem, ChatEvent, ChatMessage, ChatSummary, FollowUp, LogEvent, Project, Proposal, Run, Settings, ToolUse, WorkflowDef, ModePreview, Connections, ClaudeTest, Usage, UsagePeriod, UsageRow, LandingPage } from './types.ts';

export type { AgentDef, CatalogItem, ChatEvent, ChatMessage, ChatSummary, FollowUp, LogEvent, Project, Proposal, Run, Settings, ToolUse, WorkflowDef, ModePreview, Connections, ClaudeTest, Usage, UsagePeriod, UsageRow, LandingPage };
export type { LibraryMode, Theme, Accent, Density, FontSize, SkippableStage, AuthMethod } from './types.ts';
export type ProjectRow = Project & { exists: boolean };
export interface Library {
  agents: AgentDef[];
  workflows: WorkflowDef[];
  errors: { path: string; source: string; error: string }[];
}

export type DefKind = 'agents' | 'workflows';

/** Add (opt in) or remove (opt out) library items for a project. Idempotent; never touches definition files. */
export const setEnabled = (projectId: string, kind: DefKind, op: 'add' | 'remove', names: string[]) =>
  api<{ ok: boolean; enabled: string[] }>('POST', `/projects/${projectId}/library/${kind}/${op}`, { names });

export const fetchCatalog = (projectId: string, kind: DefKind) =>
  api<{ items: CatalogItem[] }>('GET', `/projects/${projectId}/library/catalog?kind=${kind}`).then((r) => r.items);

export const fetchSettings = () => api<Settings>('GET', '/settings');
export const saveSettings = (patch: Partial<Settings>) => api<Settings>('PUT', '/settings', patch);
export const fetchModes = () => api<ModePreview>('GET', '/settings/modes');
export const fetchUsage = () => api<Usage>('GET', '/usage');
export const fetchConnections = () => api<Connections>('GET', '/connections');
export const testClaude = () => api<ClaudeTest>('POST', '/connections/claude/test');
export const resetSettings = () => api<Settings>('POST', '/settings/reset');

export class ApiError extends Error {
  constructor(message: string, public code?: string) {
    super(message);
  }
}

export async function api<T = any>(method: string, route: string, body?: unknown, signal?: AbortSignal): Promise<T> {
  const res = await fetch(`/api${route}`, {
    method,
    headers: body !== undefined ? { 'content-type': 'application/json' } : undefined,
    body: body !== undefined ? JSON.stringify(body) : undefined,
    signal,
  });
  const text = await res.text();
  let data: any = text;
  try {
    data = JSON.parse(text);
  } catch {
    /* plain text endpoint */
  }
  if (!res.ok) throw new ApiError(data?.error ?? res.statusText, data?.code);
  return data as T;
}

// ---- live updates over one shared WebSocket
export type Msg =
  | { type: 'run'; run: Run }
  | { type: 'log'; runId: string; event: LogEvent }
  | { type: 'chat'; chatId: string; projectId: string; event: ChatEvent };
const listeners = new Set<(m: Msg) => void>();
let connected = false;
const statusListeners = new Set<() => void>();
// latest tool action per invocation, kept for the whole session so views opened later still have it
let lastActions: Record<string, string> = {};
const actionListeners = new Set<() => void>();

function connect() {
  const ws = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/ws`);
  ws.onopen = () => {
    connected = true;
    statusListeners.forEach((l) => l());
  };
  ws.onmessage = (e) => {
    const msg = JSON.parse(e.data) as Msg;
    if (msg.type === 'log' && msg.event.kind === 'tool' && msg.event.invocationId) {
      lastActions = { ...lastActions, [msg.event.invocationId]: msg.event.text };
      actionListeners.forEach((l) => l());
    }
    listeners.forEach((l) => l(msg));
  };
  ws.onclose = () => {
    connected = false;
    statusListeners.forEach((l) => l());
    setTimeout(connect, 1500);
  };
}
connect();

export function useLive(fn: (m: Msg) => void, deps: unknown[]) {
  useEffect(() => {
    listeners.add(fn);
    return () => void listeners.delete(fn);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, deps);
}

export function useLastActions(): Record<string, string> {
  return useSyncExternalStore(
    (cb) => {
      actionListeners.add(cb);
      return () => void actionListeners.delete(cb);
    },
    () => lastActions,
  );
}

export function useConnected() {
  return useSyncExternalStore(
    (cb) => {
      statusListeners.add(cb);
      return () => void statusListeners.delete(cb);
    },
    () => connected,
  );
}

/** Fetch on mount / when deps change; `reload` refetches. */
export function useFetch<T>(route: string | null, deps: unknown[] = []) {
  const [data, setData] = useState<T | undefined>();
  const [error, setError] = useState<string | undefined>();
  const [n, setN] = useState(0);
  useEffect(() => {
    if (!route) return;
    let live = true;
    api<T>('GET', route)
      .then((d) => live && (setData(d), setError(undefined)))
      .catch((e) => live && setError(e.message));
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [route, n, ...deps]);
  return { data, error, reload: () => setN((x) => x + 1), setData };
}

// ---- tiny router (History API)
const routeListeners = new Set<() => void>();
window.addEventListener('popstate', () => routeListeners.forEach((l) => l()));
export function navigate(to: string) {
  history.pushState(null, '', to);
  routeListeners.forEach((l) => l());
  window.scrollTo(0, 0);
}
export function usePath() {
  return useSyncExternalStore(
    (cb) => {
      routeListeners.add(cb);
      return () => void routeListeners.delete(cb);
    },
    () => location.pathname + location.search,
  );
}
