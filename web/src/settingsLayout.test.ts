import { describe, expect, it } from 'vitest';
import { readFileSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import { resolve } from 'node:path';

const css = readFileSync(resolve(__dirname, 'pages/settings.css'), 'utf8');
const rule = (sel: string) => {
  const m = css.match(new RegExp(`(?:^|\\n)${sel.replace(/[.[\]]/g, '\\$&')}\\s*\\{([^}]*)\\}`));
  if (!m) throw new Error(`rule ${sel} not found`);
  return m[1];
};

describe('settings shell CSS', () => {
  const shell = [rule('.page.settings-page'), rule('.settings-nav'), rule('.settings-body.stack')];
  it('uses fixed px sizes, no content-dependent sizing', () => {
    const text = shell.join('\n');
    expect(text).not.toMatch(/min-height|max-height\s*:\s*none/);
    expect(text).not.toMatch(/\d(rem|em|%)\b/);
    expect(text).not.toMatch(/var\(--(pad|gap|fs)/);
    expect(rule('.page.settings-page')).toMatch(/grid-template-columns:\s*200px 720px/);
    expect(rule('.page.settings-page')).toMatch(/height:\s*calc\(100vh - var\(--settings-chrome\)\)/);
    expect(rule('.settings-body.stack')).toMatch(/overflow-y:\s*auto/);
    expect(rule('.settings-body.stack')).toMatch(/scrollbar-gutter:\s*stable/);
  });
});

// Real-browser check; skipped (exit 77) when no Chrome is installed.
describe('settings layout in headless Chrome', () => {
  it('keeps nav/body boxes identical across groups, density and font size', () => {
    const r = spawnSync(process.execPath, [resolve(__dirname, '../scripts/check-settings-layout.mjs')], { encoding: 'utf8', timeout: 280_000 });
    if (r.status === 77) { console.warn(r.stdout.trim()); return; }
    expect(r.stdout + r.stderr).toContain('Settings layout OK');
    expect(r.status).toBe(0);
  }, 300_000);
});
