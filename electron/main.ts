// Desktop shell: runs the orchestrator server in-process and shows the UI in a native, translucent window.
import { app, BrowserWindow, dialog, ipcMain, nativeTheme, shell } from 'electron';
import { execFileSync } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const PORT = Number(process.env.PORT ?? 4317);
const URL = `http://127.0.0.1:${PORT}`;
const here = path.dirname(fileURLToPath(import.meta.url));

/** Apps launched from Finder get a minimal PATH; agents need the user's (claude, git, node, brew…). */
function adoptLoginShellPath() {
  try {
    const shellBin = process.env.SHELL || '/bin/zsh';
    const out = execFileSync(shellBin, ['-ilc', 'printf "__PATH__%s" "$PATH"'], { encoding: 'utf8', timeout: 5000 });
    const p = out.split('__PATH__').pop()?.trim();
    if (p) process.env.PATH = p;
  } catch {
    process.env.PATH = ['/opt/homebrew/bin', '/usr/local/bin', process.env.PATH].filter(Boolean).join(':');
  }
}

async function isOurServer() {
  try {
    const res = await fetch(`${URL}/api/projects`, { signal: AbortSignal.timeout(1500) });
    return res.ok;
  } catch {
    return false;
  }
}

let killAllAgents: () => void = () => {};

async function ensureServer() {
  // Bundled resources (library/, web/dist) live next to the app in Contents/Resources.
  if (app.isPackaged) process.env.ORCH_APP_ROOT = process.resourcesPath;
  else process.env.ORCH_APP_ROOT ??= path.resolve(here, '..');
  const { startServer } = await import('../server/src/app.ts');
  ({ killAllAgents } = await import('../server/src/claude.ts'));
  try {
    await startServer(PORT);
  } catch (e) {
    // The CLI (`aorch start`) may already be serving the same data: just use it.
    if ((e as NodeJS.ErrnoException).code === 'EADDRINUSE' && (await isOurServer())) return;
    throw e;
  }
}

function createWindow() {
  const win = new BrowserWindow({
    width: 1440,
    height: 920,
    minWidth: 900,
    minHeight: 600,
    title: 'Agent Crew',
    titleBarStyle: 'hiddenInset',
    trafficLightPosition: { x: 18, y: 20 },
    vibrancy: 'under-window',
    visualEffectState: 'active',
    backgroundColor: '#00000000',
    show: false,
    webPreferences: { preload: path.join(here, 'preload.cjs'), contextIsolation: true, sandbox: true },
  });
  win.once('ready-to-show', () => win.show());
  // Links meant for a browser (raw logs, docs) open outside the app.
  win.webContents.setWindowOpenHandler(({ url }) => {
    void shell.openExternal(url);
    return { action: 'deny' };
  });
  win.webContents.on('will-navigate', (e, url) => {
    if (!url.startsWith(URL)) {
      e.preventDefault();
      void shell.openExternal(url);
    }
  });
  void win.loadURL(URL);
  return win;
}

if (!app.requestSingleInstanceLock()) {
  app.quit();
} else {
  app.on('second-instance', () => {
    const w = BrowserWindow.getAllWindows()[0];
    if (w) {
      if (w.isMinimized()) w.restore();
      w.focus();
    }
  });

  ipcMain.handle('pick-folder', async (e) => {
    const win = BrowserWindow.fromWebContents(e.sender);
    const r = await dialog.showOpenDialog(win!, { properties: ['openDirectory', 'createDirectory'], buttonLabel: 'Add project' });
    return r.canceled ? null : r.filePaths[0];
  });

  app.whenReady().then(async () => {
    nativeTheme.themeSource = 'dark';
    adoptLoginShellPath();
    try {
      await ensureServer();
    } catch (e) {
      dialog.showErrorBox('Agent Crew could not start', `${(e as Error).message}\n\nIs something else using port ${PORT}?`);
      app.quit();
      return;
    }
    createWindow();
    app.on('activate', () => BrowserWindow.getAllWindows().length === 0 && createWindow());
  });

  // Closing the window keeps runs going on macOS; quitting stops the agents (runs become resumable).
  app.on('window-all-closed', () => {
    if (process.platform !== 'darwin') app.quit();
  });
  app.on('before-quit', () => killAllAgents());
}
