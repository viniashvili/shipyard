import { ORCH_HOME } from './paths.ts';
import { HOST, startServer } from './app.ts';
import { killAllAgents } from './claude.ts';

const PORT = Number(process.env.PORT ?? 4317);

// Stop agent processes with the server; the runs become "interrupted" and can be resumed.
for (const sig of ['SIGINT', 'SIGTERM'] as const) {
  process.on(sig, () => {
    killAllAgents();
    setTimeout(() => process.exit(0), 300);
  });
}

startServer(PORT).then(
  () => console.log(`Agent Crew → http://${HOST}:${PORT}  (data: ${ORCH_HOME})`),
  (err: NodeJS.ErrnoException) => {
    console.error(err.code === 'EADDRINUSE' ? `Port ${PORT} is already in use — is Agent Crew already running?` : err);
    process.exit(1);
  },
);
