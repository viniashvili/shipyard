// Minimal bridge for native features the web UI can use when running inside the desktop app.
const { contextBridge, ipcRenderer } = require('electron');

contextBridge.exposeInMainWorld('orch', {
  desktop: true,
  pickFolder: () => ipcRenderer.invoke('pick-folder'),
});
