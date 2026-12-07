import { createContext, useContext } from 'react';
import type { ProjectRow, Run, Settings } from './api.ts';

export interface Ui {
  projects: ProjectRow[];
  runs: Run[];
  reloadProjects: () => void;
  newTask: (projectId?: string) => void;
  addProject: () => void;
  openPalette: () => void;
  toggleNav: () => void;
  /** null until loaded (or if loading failed). */
  settings: Settings | null;
  setSettings: (s: Settings) => void;
}

export const UiContext = createContext<Ui>(null as unknown as Ui);
export const useUi = () => useContext(UiContext);
