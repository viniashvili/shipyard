# Handoff: Shipyard session (2026-12-09, later)

Read this first. The sections after this one describe the state before 2026-12-09 and are partly outdated
(workflows, stages, criteria, library modes and the welcome screen are gone).

## What changed on `simplify` on 2026-12-09 (all committed and pushed; installed app rebuilt)

- **No workflows.** A run is one orchestrator: a `claude -p` session (prompt `crates/crew/prompts/orchestrator.md`)
  with the project's agents passed as subagents (`--agents <run>/agents.json`). Engine (`crates/crew/src/engine.rs`):
  worktree → orchestrator session (structured output: status done|question, summary, optional playbook) → commit →
  test command; failing tests go back to the orchestrator up to 2 rounds. Follow-ups resume the same session
  (`--resume`). Subagent calls are recorded from `task_started/task_notification` events (`claude::subagent_events`;
  only `task_type: local_agent`).
- Agents must be called with `run_in_background: false` (background calls + structured output let the orchestrator end
  its turn and kill them). Safety net: if a session ends with agents running, the engine resumes it once to finish.
- The orchestrator's tool list is the union of its agents' tools (Claude Code caps subagents by the session's list), so
  it can still edit files itself (seen with Haiku). Open item: enforce "orchestrator doesn't edit" (maybe a hook).
- **Agent groups:** `group:` frontmatter; built-ins in 6 groups (Engineering, Product & design, Quality, Leadership,
  C-level, Marketing & growth), 20 agents in `library/agents/`. New projects start with the first three. Library, Team tab
  and Add-from-library show groups; Team tab has "Add a group". Library modes and the welcome screen were removed.
- **Agent skills:** `skills: {name: source}` frontmatter; Team tab offers to install missing ones (`/projects/{id}/agent-skills`).
- **Project playbook:** the orchestrator returns lessons; engine writes `.claude/skills/project-playbook/SKILL.md` on the
  run branch (max 40 rules) and injects it into every agent's and the orchestrator's prompt. Run page shows "Learned".
- **Crew page** (`/crew`, `web/src/pages/Crew.tsx`): orchestrator in the middle, agents on a ring, live.
- Dialogs render through a portal into `.window`; server sends `Cache-Control: no-cache` for HTML and 404s missing assets
  (a stale cached index.html once left the desktop window blank).
- Running calls record `activityAt`; the run page shows "no new step for Xm".

- Crew page shows only the agents a run called. The orchestrator prompt asks for parallel work (independent parts with
  their own files, several Agent calls in one message).
- Not done: a separate git worktree per parallel builder (Claude Code subagent isolation) with merge-back. Untested
  whether it works headless; needs merge and conflict handling. Today all a run's agents share one worktree.

## How to work (unchanged, plus)

- Always finish a change with: check no runs are working, `npm run install:mac`, commit, `git push origin simplify`.
  Never merge into `main`.
- Tests: `cargo test -p crew` (166), `npm run typecheck`, `npx vitest run` (71), `npm run build`.
- E2E: scratch home + project, `ORCH_HOME=<dir> PORT=44xx ./target/debug/shipyard serve`, runs with `"modelOverride":"haiku"`.

# Handoff: Shipyard session (2026-12-08)

Read this first after compacting. It says where the work is, what was built, how to work on it, and what the user wants.

## The project

**Shipyard** (`~/Desktop/agents-orchestrator`, GitHub `viniashvili/shipyard`): a Tauri desktop app with a Rust server
(`crates/crew`, port 4317, data in `~/.agents-orchestrator`). It runs teams of Claude Code agents on a git project:
workflows (YAML) say which agents (Markdown) do which step. Every task ("run") gets its own branch and worktree, and
the user accepts and merges at the end. UI: React in `web/src`. CLI: `crates/shipyard-cli`.

Original goal, in the user's words: *define agents, and let Shipyard orchestrate them for any task.*

## Branches (nothing merged into `main`)

- `main`: untouched.
- `follow-ups-skills-include` (pushed): follow-up routing, include, skills, and so on (see below).
- `simplify` (pushed up to the Library card grid; later commits are local): built on the branch above, with UI
  simplification. **Current branch.** The installed app is built from it.

## What was built, by area

**Runs and follow-ups** (`crates/crew/src/engine.rs`)
- A follow-up on a stopped run goes through a router (`prompts/router.md`, system agent `router()`). Unfinished stages
  resume with the message as a note, or are skipped on request. New work is *small* (spec, build, verify) or *full*
  (the run's whole workflow again, stage ids `follow-up-N-<id>`). The size is picked automatically, and the UI picker
  was removed.
- Skip button for a stopped stage (`POST /runs/{id}/skip`). Leftover edits from a stopped agent are saved to
  `artifacts/leftovers/*.patch`.
- Creating a run with uncommitted project changes asks first (code `DIRTY`, then `uncommitted: commit|ignore`).
- When no verify stage ran, the project's `testCommand` runs at the end and a failure blocks completion. A test command
  is auto-detected when none is configured (npm typecheck/test, cargo test, pytest; see `checks::detect_test_command`).
- Each run's worktree gets the project's `node_modules` symlinked in, kept out of git via info/exclude.

**Workflows** (`crates/crew/src/library.rs`)
- `include` composes workflows: `- include: feature`, nesting, `as: prefix`, `partial: true` blocks, plus top-level
  `remove` / `change` / `add` edits. It replaced `extends`. The AI generator (`generate.rs`) knows it and validates
  against the library.
- The built-in `feature` workflow pauses once, at architecture.

**Agents**
- New agents, agents without a tools list and AI-generated agents get all 10 tools. `Skill` is in the list.
- Every agent can be deleted. Built-ins are hidden by a `hidden: true` file in the global library
  (`POST /library/agents/{name}/hide`).

**Skills** (`crates/crew/src/skills.rs`, `skill_setup.rs`)
- Skills section: list, add from a repo, link, git URL or folder (git clone, never executed), preview, install and
  commit only the skill's paths, remove (also cleans up `npx skills` links and `skills-lock.json`).
- "Set up" is a 3-step dialog: an agent reads the project in a scratch worktree and returns questions with suggested
  answers, the user answers, the agent writes the files, the user reviews and saves (commit "Set up skill <name>").
  Routes: `/projects/{id}/skills/{name}/setup`, `/skill-setups/{sid}/write|save`.
- This repo has the `impeccable` skill, a project `feature` workflow that uses it on UI changes
  (`.orchestrator/workflows/feature.yaml`), and agents with the Skill tool.

**UI** (`web/src`)
- Plain words: Working / Needs you / Ready to merge / Merged; "Accept & merge".
- Project tabs: Chat, Board, Team (agents; workflows and skills under "Advanced"), Settings. Chat proposals don't ask
  for a workflow.
- **Run page** (`pages/Run.tsx`, `Timeline` + `Call`): one centered column at chat width. It shows the full-width
  prompt, the artifact chips, then every agent call (open by default, click to fold; left edge yellow while running,
  green when done, red when failed), acceptance criteria as one folded line, a status card (Needs you, Ready to merge
  with changed files, or Stopped), and the follow-up box. The pipeline view and left column were removed; the old
  components are still in the file, unused.
- **Library** (`pages/Library.tsx`): a grid of cards (`.def-grid` / `.def-card`). Clicking a card opens the
  **EditDialog** (`pages/EditDialog.tsx`): Manual / With AI switch, `className="soft"` (96% opaque, fixed height, the
  prompt textarea fills the space, Save/Cancel always visible, Tools folded behind an arrow, one Delete at the top).
- Project agent/workflow detail (`ProjectDefs.tsx`): icon toolbar, `StageTrack` (centered stepper), `ClampedText`
  description, YAML dialog.
- In-app notices when a run turns Needs you / Ready / Stopped; the window title counts waiting runs.
- Approve asks first when the feedback box has text, so typed answers aren't lost.

`docs/simplify-plan.md` has the remaining plan: one thread per task, a self-sizing default team, an agent-centered Team
page, system notifications, cost caps, a sandbox, and a scoreboard.

## How to work here

- **Tests:** `cargo test -p crew` (239), `npm run typecheck`, `npx vitest run` (78), `npm run build`.
- **Rebuild the installed app:** `npm run install:mac`. It quits the app, so first check that nothing is running:
  `curl -s http://127.0.0.1:4317/api/runs` and look for status running or queued.
- **Visual checks:** run `npx vite --port 5179` (it proxies to 4317), start headless Chrome with
  `--remote-debugging-port=9333`, then use `SHIPYARD_CDP_PORT=9333 /Applications/Shipyard.app/Contents/MacOS/shipyard browser open|eval|shot`.
- **Isolated end-to-end tests:** `ORCH_HOME=<scratch> PORT=4411 ./target/debug/shipyard serve`. Port 4399 is taken by
  an old leftover test server (pid 88130).
- **Commits:** end messages with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. Work on `simplify`; don't
  merge into `main`. Push only when asked.
- **Blocked actions:** running third-party `npx` installers, and deleting runs the user didn't explicitly name.

## About the user

- Wants plain explanations and a **minimal, clean UI**. Has said several times that Shipyard feels clumsy and is easy to
  get lost in; dislikes jargon and extra controls.
- Works visually: sends screenshots and asks for small, concrete UI tweaks. Prefers that it be done, not discussed at
  length.
- Gets frustrated when changes are cosmetic instead of real. Remove and simplify rather than add.
- Other projects in the app: `compared` (`~/Desktop/compared`, a Postgres/ClickHouse comparison app). Its Impeccable
  files there are uncommitted.

## Open items and ideas

- Remove the dead code of the old run view (Pipeline, StageBlock, Workers, SideColumn in `Run.tsx`) and the unused
  `toolDraft` / `addCustomTool` in `Library.tsx`.
- There's no UI to restore a deleted built-in agent (delete its `hidden` file in `~/.agents-orchestrator/library/agents/`).
- The latest `simplify` commits (Library grid and later) aren't pushed.
- The biggest remaining simplification is one conversation thread per task (see `docs/simplify-plan.md`).
