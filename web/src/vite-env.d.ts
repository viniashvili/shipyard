/// <reference types="vite/client" />

interface Window {
  /** Present only inside the desktop app (see electron/preload.cjs). */
  orch?: { desktop: true; pickFolder: () => Promise<string | null> };
}
