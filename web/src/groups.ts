/** The built-in agent groups, in the order they are shown (mirrors `GROUPS` in crates/crew/src/library.rs). */
export const GROUPS = ['Engineering', 'Product & design', 'Quality', 'Leadership', 'C-level', 'Marketing & growth'];

/** Heading for agents without a group. */
export const NO_GROUP = 'Other';

/** Items under their group, in the built-in order; other groups follow alphabetically, ungrouped ones last. */
export function byGroup<T extends { group?: string | null }>(items: T[]): [string, T[]][] {
  const map = new Map<string, T[]>();
  for (const i of items) {
    const g = i.group || NO_GROUP;
    map.set(g, [...(map.get(g) ?? []), i]);
  }
  const rank = (g: string) => (g === NO_GROUP ? Infinity : GROUPS.includes(g) ? GROUPS.indexOf(g) : GROUPS.length);
  return [...map.entries()].sort(([a], [b]) => rank(a) - rank(b) || a.localeCompare(b));
}
