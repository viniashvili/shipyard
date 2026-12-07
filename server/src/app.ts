import fs from 'node:fs';
import path from 'node:path';
import http from 'node:http';
import express from 'express';
import { WebSocketServer, type WebSocket } from 'ws';
import { APP_ROOT, ORCH_HOME, ensureDir } from './paths.ts';
import { api } from './api.ts';
import { store } from './engine/store.ts';

export const HOST = '127.0.0.1';

/**
 * Start the HTTP + WebSocket server. Resolves once the port is bound and run state is loaded;
 * rejects (with `code`, e.g. EADDRINUSE) without touching run state if it can't bind.
 */
export function startServer(port: number): Promise<http.Server> {
  ensureDir(ORCH_HOME);
  const app = express();
  app.use('/api', api());
  const dist = path.join(APP_ROOT, 'web', 'dist');
  if (fs.existsSync(dist)) {
    app.use(express.static(dist));
    app.get(/^(?!\/api|\/ws).*/, (_req, res) => res.sendFile(path.join(dist, 'index.html')));
  } else {
    app.get('/', (_req, res) => res.type('text/plain').send('UI not built. Run `npm run build`, or `npm run dev:web` for development.'));
  }

  const server = http.createServer(app);
  const wss = new WebSocketServer({ server, path: '/ws' });
  wss.on('error', () => {}); // listen errors surface on `server`
  const clients = new Set<WebSocket>();
  wss.on('connection', (ws) => {
    clients.add(ws);
    ws.on('close', () => clients.delete(ws));
  });
  const broadcast = (msg: unknown) => {
    const data = JSON.stringify(msg);
    for (const c of clients) if (c.readyState === c.OPEN) c.send(data);
  };

  return new Promise((resolve, reject) => {
    server.once('error', reject);
    // Bind first: a second instance must fail before it touches run state.
    server.listen(port, HOST, () => {
      server.off('error', reject);
      store.load();
      store.on('run', (run) => broadcast({ type: 'run', run }));
      store.on('log', (runId, event) => broadcast({ type: 'log', runId, event }));
      resolve(server);
    });
  });
}
