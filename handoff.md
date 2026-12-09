# Handoff: Shipyard (2026-12-09)

Read this first after compacting. It says what Shipyard is now, how it works, how to work on it, and what's open.

## The project

**Shipyard** (`~/Desktop/agents-orchestrator`, GitHub `viniashvili/shipyard`): a native GPUI desktop app with a Rust server
(`crates/crew`, port 4317, data in `~/.agents-orchestrator`). You define agents (Markdown, same format as Claude Code
subagents); you give a project a task; an orchestrator agent runs your agents on the task in the run's own git branch and
worktree; Shipyard runs your tests; you accept and merge. UI: GPUI in `crates/shipyard-ui` (tokens in `src/theme.rs`). CLI: `crates/shipyard-cli`.

Branch: **`simplify`** (everything below is committed and pushed there; the installed app is built from it).
`main` is untouched. Never merge into `main`.

## How a run works now (no workflows)

- **One orchestrator per run** (`crates/crew/src/engine.rs`, prompt `crates/crew/prompts/orchestrator.md`): a `claude -p`
  session with the project's enabled agents passed as Claude Code subagents (`--agents <run dir>/agents.json`, each with
  its role prompt + where-you-work context + the team's lessons + its own lessons, tools, resolved model). It sizes the task (small / normal /
  big), calls agents, checks their reports, and returns structured output: `status` done|question, `summary`, optional
  `lessons` (changes: `[{for: "project"|<agent>, add, remove}]`).
- Agents are called with `run_in_background: false` (background calls + structured output made it end its turn and kill
  them). Several Agent calls in one message run in parallel. Safety net: if a session ends with agents still running,
  the engine resumes it once with "finish the stopped work".
- After the session: Shipyard applies the lessons (if returned), commits everything (`[shipyard] <title>`), runs the
  project's `testCommand` (or a detected one). Failing tests go back to the orchestrator, up to 2 rounds
  (`FIX_ROUNDS`), then the run fails. `question` → status `awaiting_approval` ("Needs you"); the user's reply is a follow-up.
- **Follow-ups** resume the same session (`--resume <sessionId>`); if the session is gone, a new one starts with the
  request and all follow-ups. **Resume** continues a stopped run in the same session. **Stop** kills the session.
- Subagent calls are recorded as invocations from stream-json `task_started` (only `task_type: local_agent`) /
  `task_notification` events and subagent messages (`claude::subagent_events`). Each running call has `activity` and
  `activityAt`; the run page says "no new step for Xm" after a minute.
- The orchestrator's tool list is the union of its agents' tools (Claude Code caps subagents by the session's list), so
  a PreToolUse hook keeps it from changing files (`write_guard` → `<run dir>/guard.sh` + `guard.json`, passed with
  `--settings`): agents' tool calls carry `agent_id`, the orchestrator's don't; Edit/Write/MultiEdit/NotebookEdit and
  plainly file-writing Bash (redirects, `sed -i`, `tee`; `/dev/null` and `/tmp` allowed) are blocked with exit 2.

## Agents, groups, skills, lessons

- **Groups:** `group:` in agent frontmatter. Built-ins (`library/agents/`, 20 agents) are in 6 groups: Engineering,
  Product & design, Quality, Leadership, C-level, Marketing & growth (`library::GROUPS`, `crates/shipyard-ui/src/groups.rs`). New
  projects start with Engineering + Product & design + Quality (`library::default_agents`). Library, the project's Team
  tab and Add-from-library show agents by group; the Team tab has "Add a group". The orchestrator sees agents by group;
  Leadership/C-level are advisers (prompt only; they have Write).
- **Skills:** an agent can list `skills: {name: source}` (source = owner/repo, git URL or folder). The Team tab shows
  missing ones and installs + commits them (`GET/POST /projects/{id}/agent-skills[/install]`). Built-in designer uses
  `impeccable: pbakaus/impeccable`. Skills are project-based (`.claude/skills/`); personal skills aren't used in runs.
- **Lessons** (`crates/crew/src/lessons.rs`): rules for the whole team and per agent, kept by the orchestrator from
  evidence (failures, fixes, user corrections, agents' `Lesson:` lines) as add/remove changes, so parallel runs don't
  overwrite each other. Stored in `~/.agents-orchestrator/lessons/<project-id>.json` after every run (merged or not);
  caps 30 team / 15 per agent. Each agent's prompt gets the team's + its own; the orchestrator sees all. A merge writes
  them into the project (`.claude/skills/project-playbook/`, `.claude/skills/lessons-<agent>/`) and commits them
  separately; a project's first load imports from those. API `GET /projects/{id}/lessons`, `POST …/lessons/remove`.
  Run page: "Learned for next runs"; Team tab: "What the team learned" with remove, "N learned" on cards.
- **Briefs** (`briefs.rs`): per-agent project brief (owns / checks / hard rules), generated read-only by one
  `claude -p` call (chat model) for enabled agents without one at run start (`tailor_missing`), or all via
  `POST /projects/{id}/briefs/regenerate` ("Re-read the project"). Stored `~/.agents-orchestrator/briefs/<id>.json`;
  injected as "# Your part in this project" before the agent's lessons.
- **Guides** (`guides.rs`): procedure skills per kind of change, returned by the orchestrator as `guides`
  (`{name, description, body, remove}`; whole-guide replace). Stored `~/.agents-orchestrator/guides/<id>/<name>/SKILL.md`
  (body starts with a `Kept by Shipyard` marker; other skills are never replaced). Placed in the worktree before each
  session (`put_guides_in`) and restored before each commit (`take_guides_out`), so run branches never contain them;
  merge writes them to the repo with the lessons. `GET /projects/{id}/guides`, `POST …/guides/remove`.
- **Skill preload:** an agent's `skills:` plus the project's `agentSkills[agent]` (config) that exist in the worktree go
  into its `--agents` definition as `"skills": [...]` (verified: preloaded content is in the subagent's context).
  Team tab "Skills": list, add from a source or write one (`POST /projects/{id}/skills/new`, committed), remove,
  and give/take a skill per agent for this project (`POST /projects/{id}/agent-skills/set`). Every agent is told the
  project's rules (brief, lessons, CLAUDE.md) win over a general skill.

## UI (crates/shipyard-ui/src)

- Sidebar: Board, **Crew** (`views/crew.rs`, count of working agents: one box per working run with its metadata, and
  inside it the orchestrator in the middle with the agents it called around it; latest run when idle; run picker; the
  run page's Crew button opens `/crew?run=<id>`), Library, projects, Settings. The old Agents page is gone.
- Run page (`views/run.rs`): prompt, artifact chips, each orchestrator session as its agents' calls then its own report
  box, follow-up bubbles, status card, learned rules, follow-up box.
- Project tabs: Chat, Board, Team (`views/project_defs.rs`), Settings.
- Dialogs render through the `Overlay` (`components/modal.rs`) above the whole window.
- Removed: workflows, stages, criteria review, approvals, skip, library modes (Starter/Full/None), the welcome screen,
  `shipyard browser`, the integrator agent.

## How to work

- **Finish every change with:** check no runs are working (`curl -s http://127.0.0.1:4317/api/runs`, status
  running/queued — reinstalling restarts the app and interrupts them), `sh scripts/install-app.sh`, commit (end message with
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`), `git push origin main`. Don't ask first. Work is on `main` (`simplify` was merged and deleted).
- **Tests:** `cargo fmt --check`, `cargo clippy -p crew -p shipyard-cli -p shipyard-ui --all-targets -- -D warnings`,
  `cargo test -p crew -p shipyard-ui`.
- **E2E:** scratch home + git project, `ORCH_HOME=<dir> PORT=44xx ./target/debug/shipyard serve` (API only), register with
  `POST /api/projects {"path":…}`, start runs with `"modelOverride":"haiku","uncommitted":"ignore"`. Don't use port 4317.
- **Seeing the app:** run `ORCH_HOME=<scratch> PORT=44xx ./target/release/shipyard-app`, find its window id with a
  CoreGraphics `CGWindowListCopyWindowInfo` script (largest window of the pid; give it ~7 s to appear), then
  `screencapture -x -o -l <id>`. Drive it with System Events keystrokes (⌘K, typing, Enter) and CGEvent clicks in
  window points (screen = window origin + pixel/2). Window resizing via System Events doesn't work on GPUI windows.
- **GPUI gotchas fixed once:** `gpui_platform` needs the `font-kit` feature or macOS draws no text; the app takes PATH
  from the login shell at startup or runs can't find `claude`; it serves on 4317 when free (else a random port).
- README screenshots come from made-up demo projects (acme-store, billing-api, field-notes), never the user's data.
- The web UI and Tauri shell are gone (the React app is in git history before the GPUI migration); the server is API-only.

## About the user

- Wants Shipyard as simple as possible, plain words, minimal UI; prefers it done, not discussed at length; will ask for
  explanations when wanted ("explain, don't build yet" — respect that).
- Wants things as automatic as possible (no approval clicks); dislikes features that are only visual.
- Takes ideas from https://github.com/alirezarezvani/claude-skills (domains = install bundles of skills; personas).

## Open items

1. **Prove it on real work:** 5–10 real tasks with Sonnet on real projects (small, normal, big); watch time, whether
   it delegates, whether lessons are sensible.
2. **Native UI polish:** the GPUI app is new; expect small bugs (seen so far: icons, Enter in fields, Crew centring,
   board width; all fixed). Check each page in the real window after UI changes.
3. **More parallel builders:** give each parallel builder its own git worktree and merge back with conflict handling.
   Today all a run's agents share one worktree.
4. Possible: read-only tools for advisers; require a Quality agent to have checked the work; with many groups, show
   the orchestrator only counts of each agent's lessons.
