// Single source of the selectable Claude models. Adding a model is one entry
// here plus one line in crates/crew/src/models.rs.
// Models not listed (e.g. Sonnet 4.6, which lacks xhigh) are "Custom" and get all
// effort levels enabled; the backend is the authority and drops what the CLI can't take.
export type Effort = 'low' | 'medium' | 'high' | 'xhigh' | 'max';
export const EFFORT_LEVELS: Effort[] = ['low', 'medium', 'high', 'xhigh', 'max'];
const ALL = EFFORT_LEVELS;

export interface ModelInfo {
  id: string;
  label: string;
  hint: string;
  efforts: Effort[];
  /** Level Claude Code uses when effort is unset; absent when not documented. */
  defaultEffort?: Effort;
}

export const MODELS: ModelInfo[] = [
  { id: 'claude-fable-5-1', label: 'Fable 5.1', hint: 'most capable', efforts: ALL },
  { id: 'claude-opus-5-5', label: 'Opus 5.5', hint: 'strong all-rounder', efforts: ALL, defaultEffort: 'medium' },
  { id: 'claude-sonnet-5-5', label: 'Sonnet 5.5', hint: 'balanced', efforts: ALL, defaultEffort: 'medium' },
  { id: 'claude-haiku-4-5-20251001', label: 'Haiku 4.5', hint: 'fastest and cheapest', efforts: [] },
];

/** Select value only, never saved. */
export const CUSTOM = '__custom__';
/** Short CLI aliases map to the model they resolve to. They are not listed as options. */
export const ALIASES: Record<string, string> = {
  opus: 'claude-opus-5-5',
  sonnet: 'claude-sonnet-5-5',
  haiku: 'claude-haiku-4-5-20251001',
};
export const resolveModel = (id?: string) => (id && ALIASES[id]) || id;
export const modelInfo = (id?: string) => { const r = resolveModel(id); return MODELS.find((m) => m.id === r); };
export const defaultEffortFor = (id?: string): Effort | undefined => modelInfo(id)?.defaultEffort;
/** Label for the unset effort option. Never guesses a level. */
export const defaultEffortLabel = (id?: string): string => {
  const info = modelInfo(id);
  if (info && info.efforts.length === 0) return 'Default (not supported by this model)';
  const d = defaultEffortFor(id);
  return d ? `Default (${d})` : 'Default (set by Claude Code)';
};
export const effortsFor = (id?: string): Effort[] => modelInfo(id)?.efforts ?? EFFORT_LEVELS;
export const modelLabel = (id?: string) => modelInfo(id)?.label ?? id ?? '';

export const CHAT_MODELS = ['opus', 'sonnet', 'haiku'] as const;
/** Model chat, the orchestrator and Generate use at the Settings level: chatModel, then models.lead (legacy key), defaultModel, then sonnet. */
export function settingsChatModel(s: { chatModel?: string | null; models?: Record<string, string>; defaultModel?: string | null }): string {
  const cm = s.chatModel?.trim().toLowerCase();
  if (cm && (CHAT_MODELS as readonly string[]).includes(cm)) return cm;
  return s.models?.lead?.trim() || s.defaultModel?.trim() || 'sonnet';
}
