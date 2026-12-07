// Bundle the Electron main process (with the server inlined) into one ESM file.
import { build } from 'esbuild';
import fs from 'node:fs';

fs.mkdirSync('dist-electron', { recursive: true });
await build({
  entryPoints: ['electron/main.ts'],
  outfile: 'dist-electron/main.mjs',
  bundle: true,
  platform: 'node',
  format: 'esm',
  target: 'node22',
  external: ['electron', 'bufferutil', 'utf-8-validate'],
  // Bundled CommonJS deps (express, ws) call require() for Node built-ins.
  banner: { js: "import { createRequire as __cr } from 'node:module'; const require = __cr(import.meta.url);" },
  logLevel: 'warning',
});
fs.copyFileSync('electron/preload.cjs', 'dist-electron/preload.cjs');
console.log('built dist-electron/');
