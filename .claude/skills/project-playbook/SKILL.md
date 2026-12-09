---
name: project-playbook
description: Lessons learned in this project from earlier work: commands, conventions and pitfalls. Read before changing this project.
---
# Project playbook

Kept by Shipyard's orchestrator from real runs: each rule came from something that went wrong or had to be found out. Edit freely.

- Check the throwaway-server port is free before `serve` (`lsof -i :4399`); if it's taken, use another port, or curl silently hits the other process's data
- Never use window.prompt/confirm/alert in web/src: they silently do nothing in the Tauri webview; use Modal (create/rename/confirm flows)
- Call the designer (spec first, short) before any new user-facing UI, then the frontend-engineer builds from it
- The Library tab URL is `/library?tab=skills`; `/library/skills` is not a route (it falls back to Agents)
- Global skills are stored at `$ORCH_HOME/library/skills/<name>/`; files placed in a run worktree can't be hidden via `.git/info/exclude` (shared by all worktrees), so the engine tracks and removes them before commit (`placed` / `take_guides_out`)
