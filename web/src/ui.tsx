import { createContext, useContext } from 'react';
import type { ProjectRow, Run } from './api.ts';

export interface Ui {
  projects: ProjectRow[];
  runs: Run[];
  reloadProjects: () => void;
  newTask: (projectId?: string) => void;
  addProject: () => void;
  openPalette: () => void;
  toggleNav: () => void;
}

export const UiContext = createContext<Ui>(null as unknown as Ui);
export const useUi = () => useContext(UiContext);
