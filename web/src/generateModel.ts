export const MODELS = ['opus', 'sonnet', 'haiku'] as const;
export type GenModel = typeof MODELS[number];
/** Selected value meaning "send no model; the server uses the Chat model setting". */
export type GenChoice = GenModel | 'default';
export const MODEL_KEY = 'shipyard.generateModel';

export function storedModel(): GenChoice {
  try {
    const v = localStorage.getItem(MODEL_KEY);
    return MODELS.find((m) => m === v) ?? 'default';
  } catch { return 'default'; }
}

/** The `model` request field: omitted for the default choice. */
export const modelField = (m: GenChoice): { model?: GenModel } => (m === 'default' ? {} : { model: m });

export function saveModel(m: GenChoice): void {
  try { localStorage.setItem(MODEL_KEY, m); } catch { /* storage unavailable */ }
}
