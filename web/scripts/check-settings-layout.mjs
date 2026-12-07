#!/usr/bin/env node
// Layout regression check for the Settings page: drives headless Chrome over CDP, clicks every group, toggles
// density and font size, and asserts .settings-nav / .settings-body boxes and the document scroll size never change.
//   node web/scripts/check-settings-layout.mjs [--url http://127.0.0.1:4399] [--shots <dir>] [--verbose]
// Without --url it builds the UI into a temp dir and serves it with a mocked /api (no backend, no model calls).
// Exit 0 = pass, 1 = layout changed, 77 = no Chrome found (skipped).
import { spawn, execFileSync } from 'node:child_process';
import { createServer } from 'node:http';
import { existsSync, mkdtempSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, extname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..');
const args = process.argv.slice(2);
const opt = (n) => { const i = args.indexOf(n); return i >= 0 ? args[i + 1] : undefined; };
const verbose = args.includes('--verbose');
const shots = opt('--shots');
const log = (...a) => verbose && console.log(...a);

const chrome = [process.env.CHROME_PATH, '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', '/Applications/Chromium.app/Contents/MacOS/Chromium',
  '/usr/bin/google-chrome', '/usr/bin/google-chrome-stable', '/usr/bin/chromium', '/usr/bin/chromium-browser'].find((p) => p && existsSync(p));
if (!chrome) { console.log('SKIP settings layout check: no Chrome/Chromium found (set CHROME_PATH to run it).'); process.exit(77); }

const settings = {
  libraryMode: 'starter', onboardingCompleted: true, defaultWorkflow: 'auto', models: {}, skipStages: [], theme: 'dark', accent: 'blue',
  density: 'comfortable', fontSize: 'medium', reducedMotion: false, defaultModel: null, maxParallelRuns: 6, confirmDestructive: true, landingPage: 'runs',
};
const connections = { claude: { installed: true, version: '2.0.1', authenticated: true, authMethod: 'cli_login' }, github: { ghInstalled: true, authenticated: true, source: 'gh', account: 'octo' } };
const modes = { empty: { agents: ['lead'], workflows: [] }, starter: { agents: ['lead', 'engineer'], workflows: ['quick', 'bugfix'] }, full: { agents: ['lead', 'engineer', 'reviewer'], workflows: ['quick', 'bugfix', 'feature'] } };
const library = { agents: [], workflows: [], errors: [] };
const mime = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.woff2': 'font/woff2', '.woff': 'font/woff', '.svg': 'image/svg+xml', '.png': 'image/png' };

const tmp = mkdtempSync(join(tmpdir(), 'settings-layout-'));
let server, proc, ws;
const cleanup = () => { try { ws?.close(); } catch {} proc?.kill(); server?.close(); try { rmSync(tmp, { recursive: true, force: true }); } catch {} };
process.on('exit', cleanup);

let base = opt('--url');
if (!base) {
  const dist = join(tmp, 'dist');
  execFileSync(join(root, 'node_modules/.bin/vite'), ['build', '--outDir', dist, '--emptyOutDir'], { cwd: root, stdio: verbose ? 'inherit' : 'ignore' });
  let settingsState = { ...settings };
  server = createServer((req, res) => {
    const url = new URL(req.url, 'http://x');
    const json = (o, delay = 0) => setTimeout(() => { res.setHeader('content-type', 'application/json'); res.end(JSON.stringify(o)); }, delay);
    if (url.pathname.startsWith('/api/')) {
      const r = url.pathname.slice(4);
      if (r === '/settings' && req.method === 'PUT') {
        let b = ''; req.on('data', (c) => (b += c)); req.on('end', () => { settingsState = { ...settingsState, ...JSON.parse(b || '{}') }; json(settingsState); });
        return;
      }
      if (r === '/settings') return json(settingsState);
      if (r === '/settings/modes') return json(modes);
      if (r === '/library') return json(library);
      if (r === '/connections') return json(connections, 700); // slow on purpose: exercises loading vs loaded
      return json(['/projects', '/runs'].includes(r) ? [] : {});
    }
    let f = join(dist, url.pathname === '/' || !extname(url.pathname) ? 'index.html' : url.pathname);
    if (!existsSync(f)) f = join(dist, 'index.html');
    res.setHeader('content-type', mime[extname(f)] ?? 'application/octet-stream');
    res.end(readFileSync(f));
  });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  base = `http://127.0.0.1:${server.address().port}`;
}

const profile = join(tmp, 'profile');
proc = spawn(chrome, ['--headless=new', '--no-sandbox', '--disable-gpu', '--hide-scrollbars=false', '--remote-debugging-port=0', `--user-data-dir=${profile}`, 'about:blank'], { stdio: 'ignore' });
let wsUrl;
for (let i = 0; i < 100 && !wsUrl; i++) {
  await new Promise((r) => setTimeout(r, 100));
  try {
    const port = readFileSync(join(profile, 'DevToolsActivePort'), 'utf8').split('\n')[0];
    const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
    wsUrl = list.find((t) => t.type === 'page')?.webSocketDebuggerUrl;
  } catch {}
}
if (!wsUrl) { console.error('Could not attach to Chrome.'); process.exit(1); }
ws = new WebSocket(wsUrl);
await new Promise((r) => (ws.onopen = r));
let id = 0; const pending = new Map();
ws.onmessage = (m) => { const d = JSON.parse(m.data); pending.get(d.id)?.(d); pending.delete(d.id); };
const cdp = (method, params = {}) => new Promise((res, rej) => { const n = ++id; pending.set(n, (d) => (d.error ? rej(new Error(d.error.message)) : res(d.result))); ws.send(JSON.stringify({ id: n, method, params })); });
const ev = async (expr) => { const r = await cdp('Runtime.evaluate', { expression: expr, returnByValue: true, awaitPromise: true }); if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? 'eval failed'); return r.result.value; };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const MEASURE = `(() => {
  const r = (s) => { const e = document.querySelector(s); if (!e) return null; const b = e.getBoundingClientRect(); return [b.x, b.y, b.width, b.height].map((n) => Math.round(n * 100) / 100); };
  const d = document.documentElement;
  return { nav: r('.settings-nav'), body: r('.settings-body'), doc: [d.scrollWidth, d.scrollHeight], winScroll: [window.scrollX, window.scrollY] };
})()`;
const clickGroup = (label) => ev(`[...document.querySelectorAll('.settings-tab')].find((a) => a.textContent.trim() === ${JSON.stringify(label)}).click()`);
const setAppearance = (density, fontSize) => ev(`document.documentElement.setAttribute('data-density', ${JSON.stringify(density)}), document.documentElement.setAttribute('data-font-size', ${JSON.stringify(fontSize)}), 0`);

const failures = [];
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
let baseline;
function check(tag, m) {
  log(tag.padEnd(56), 'nav', JSON.stringify(m.nav), 'body', JSON.stringify(m.body), 'doc', JSON.stringify(m.doc));
  if (!m.nav || !m.body) return failures.push(`${tag}: .settings-nav/.settings-body missing`);
  if (!baseline) { baseline = m; return; }
  for (const k of ['nav', 'body', 'doc']) if (!same(m[k], baseline[k])) failures.push(`${tag}: ${k} ${JSON.stringify(m[k])} != baseline ${JSON.stringify(baseline[k])}`);
  if (m.winScroll.some((n) => n !== 0)) failures.push(`${tag}: page itself scrolled ${JSON.stringify(m.winScroll)}`);
}

const viewports = [{ name: 'desktop', width: 1280, height: 800 }, { name: 'narrow', width: 390, height: 844 }];
if (shots) mkdirSync(shots, { recursive: true });
await cdp('Page.enable');
for (const vp of viewports) {
  baseline = undefined;
  await cdp('Emulation.setDeviceMetricsOverride', { width: vp.width, height: vp.height, deviceScaleFactor: 1, mobile: false });
  await cdp('Page.navigate', { url: `${base}/settings/general` });
  await sleep(300);
  for (let i = 0; i < 100 && !(await ev(`!!document.querySelector('.settings-nav') && !!document.querySelector('.settings-body .settings-section')`)); i++) await sleep(100);
  const labels = await ev(`[...document.querySelectorAll('.settings-tab')].map((a) => a.textContent.trim())`);
  if (labels.length < 3) failures.push(`${vp.name}: expected >=3 groups, found ${labels.length}`);
  await ev(`window.__nav = document.querySelector('.settings-nav'), 0`);
  const css = await ev(`(() => { const b = getComputedStyle(document.querySelector('.settings-body')); return [b.overflowY, b.scrollbarGutter] })()`);
  if (css[0] !== 'auto' || !css[1].includes('stable')) failures.push(`${vp.name}: .settings-body must be overflow-y:auto + scrollbar-gutter:stable, got ${css}`);
  let current = 'General';
  for (const density of ['comfortable', 'compact', 'comfortable']) {
    for (const fs of ['small', 'medium', 'large']) {
      await setAppearance(density, fs);
      for (const label of labels) {
        await ev(`(document.querySelector('.settings-body').scrollTop = 40, 0)`);
        const changed = label !== current; current = label;
        await clickGroup(label);
        const t = `${vp.name} ${label} ${density} ${fs}`;
        check(`${t} (immediate)`, await ev(MEASURE)); // connections: still loading
        if (label === 'Connections') { for (let i = 0; i < 60 && !(await ev(`!!document.querySelector('.conn-card')`)); i++) await sleep(50); }
        else await sleep(30);
        check(`${t} (settled)`, await ev(MEASURE));
        if (changed && (await ev(`document.querySelector('.settings-body').scrollTop`)) !== 0) failures.push(`${t}: panel scrollTop not reset on group change`);
        if (!(await ev(`window.__nav === document.querySelector('.settings-nav')`))) failures.push(`${t}: .settings-nav was remounted`);
        if (shots && fs === 'medium') {
          writeFileSync(join(shots, `${vp.name}-${label.toLowerCase()}-${density === 'compact' ? 'compact' : 'normal'}.png`), Buffer.from((await cdp('Page.captureScreenshot')).data, 'base64'));
        }
      }
    }
  }
  console.log(`${vp.name} ${vp.width}x${vp.height}: nav ${JSON.stringify(baseline?.nav)} body ${JSON.stringify(baseline?.body)} doc ${JSON.stringify(baseline?.doc)}`);
}
if (failures.length) { console.error(`Settings layout FAILED (${failures.length}):\n` + [...new Set(failures)].slice(0, 20).join('\n')); process.exit(1); }
console.log('Settings layout OK: boxes identical across all groups, densities and font sizes.');
process.exit(0);
