import YAML from 'yaml';

/** Split `---\nyaml\n---\nbody` into data + body. */
export function parseFrontmatter(src: string): { data: Record<string, unknown>; body: string } {
  const m = /^---\r?\n([\s\S]*?)\r?\n---\r?\n?([\s\S]*)$/.exec(src);
  if (!m) return { data: {}, body: src };
  return { data: (YAML.parse(m[1]) ?? {}) as Record<string, unknown>, body: m[2] };
}

export function stringifyFrontmatter(data: Record<string, unknown>, body: string) {
  const clean = Object.fromEntries(Object.entries(data).filter(([, v]) => v !== undefined && v !== ''));
  return `---\n${YAML.stringify(clean).trimEnd()}\n---\n${body.trim()}\n`;
}
