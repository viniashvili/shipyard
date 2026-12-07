import fs from 'node:fs';
import path from 'node:path';
import { loadAgents } from './library.ts';
import { stringifyFrontmatter } from './frontmatter.ts';
import type { Project } from './types.ts';

/** Write the resolved agents as Claude Code subagents so the same roles work interactively. */
export function exportClaudeAgents(project: Project, overwrite = false) {
  const dir = path.join(project.path, '.claude', 'agents');
  fs.mkdirSync(dir, { recursive: true });
  const written: string[] = [];
  const skipped: string[] = [];
  for (const a of loadAgents(project.path).values()) {
    const file = path.join(dir, `${a.name}.md`);
    if (fs.existsSync(file) && !overwrite) {
      skipped.push(a.name);
      continue;
    }
    fs.writeFileSync(file, stringifyFrontmatter(
      { name: a.name, description: a.description, model: a.model, tools: a.tools.join(', ') },
      a.prompt,
    ));
    written.push(a.name);
  }
  return { dir, written, skipped };
}
