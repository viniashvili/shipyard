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
  kind: 'model' | 'alias';
  efforts: Effort[];
}

export const MODELS: ModelInfo[] = [
  { id: 'claude-fable-5-1', label: 'Fable 5.1', hint: 'most capable', kind: 'model', efforts: ALL },
  { id: 'claude-opus-5-5', label: 'Opus 5.5', hint: 'strong all-rounder', kind: 'model', efforts: ALL },
  { id: 'claude-sonnet-5-5', label: 'Sonnet 5.5', hint: 'balanced', kind: 'model', efforts: ALL },
  { id: 'claude-haiku-4-5-20251001', label: 'Haiku 4.5', hint: 'fastest and cheapest', kind: 'model', efforts: [] },
  { id: 'opus', label: 'Opus', hint: 'latest alias · strong all-rounder', kind: 'alias', efforts: ALL },
  { id: 'sonnet', label: 'Sonnet', hint: 'latest alias · balanced', kind: 'alias', efforts: ALL },
  { id: 'haiku', label: 'Haiku', hint: 'latest alias · fastest and cheapest', kind: 'alias', efforts: [] },
];

/** Select value only, never saved. */
export const CUSTOM = '__custom__';
export const modelInfo = (id?: string) => MODELS.find((m) => m.id === id);
export const effortsFor = (id?: string): Effort[] => modelInfo(id)?.efforts ?? EFFORT_LEVELS;
export const modelLabel = (id?: string) => modelInfo(id)?.label ?? id ?? '';
