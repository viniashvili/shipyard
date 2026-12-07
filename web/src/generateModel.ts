export const MODELS = ['opus', 'sonnet', 'haiku'] as const;
export type GenModel = typeof MODELS[number];
export const MODEL_KEY = 'shipyard.generateModel';

export function storedModel(): GenModel {
  try {
    const v = localStorage.getItem(MODEL_KEY);
    return MODELS.find((m) => m === v) ?? 'sonnet';
  } catch { return 'sonnet'; }
}

export function saveModel(m: GenModel): void {
  try { localStorage.setItem(MODEL_KEY, m); } catch { /* storage unavailable */ }
}
