# Shipyard — Build Spec

This is the prompt/spec the platform was built from. It is the source of truth for
what the system must do; every requirement has an ID so nothing is silently dropped.

## Goal

A local web platform where you define role-based AI agents (product manager, designer,
architect, backend/frontend engineers, tester, …) then hand it a
request in plain language. An orchestrator agent decides which of your agents to call and
in what order, checks their work, and leaves the code on a git branch for you to review,
after the project's tests pass. It must work for **any** project on disk, not one hard-wired repo.

## Non-goals (v1)

- Hosting for multiple users / auth. It is a local tool bound to `127.0.0.1`.
- Running agents in remote cloud sandboxes. Isolation is one git worktree per run.
- Defined pipelines (workflows). The orchestrator plans each task itself.

## Build on, don't rebuild

| Need | Choice | Why |
|---|---|---|
| Agent runtime (LLM + file/bash tools loop) | Claude Code headless (`claude -p --output-format stream-json`) | Full coding agent, uses the user's existing login, structured output via `--json-schema` |
| Orchestration | Claude Code subagents (`--agents`) | One session calls the project's agents as subagents; Claude Code runs them, in parallel when asked |
| Isolation per run | `git worktree` | Each run edits its own checkout/branch; merges are explicit |
| Server, engine, CLI | Rust: tokio + axum, clap | Single native binary, low idle footprint |
| Desktop app + UI | GPUI (`crates/shipyard-ui`) | Native Rust UI, no WebView; embeds the server in-process |
| Markdown / YAML | `marked`, `serde_yaml` | Rendering artifacts, parsing agent files and config |

## Requirements

### R1 Reusable across projects
- R1.1 Agents resolve in three layers, later overriding earlier by name:
  **built-in** (shipped in `library/`) → **global** (`~/.agents-orchestrator/library/`) →
  **project** (`<project>/.orchestrator/agents/`).
- R1.2 Any directory can be registered as a project (`shipyard init` or "Add project" in UI).
  Non-git directories are offered `git init`.
- R1.3 Per-project config `<project>/.orchestrator/config.yaml`: context notes, test
  command, model overrides (`lead` = orchestrator and chat), enabled library agents.
- R1.4 UI can copy any agent into the global or project layer and edit it there.
- R1.5 `shipyard export-claude` writes the resolved agents to `<project>/.claude/agents/`
  so the same roles work interactively in Claude Code.

### R2 Agent definitions
- R2.1 An agent is a Markdown file with YAML frontmatter: `name`, `description`,
  `model`, `effort`, `tools` (list), optional `group` and `skills` (`{name: source}`). The body is its role prompt.
  (Same shape as Claude Code subagents.)
- R2.2 Built-ins: 20 agents in six groups (Engineering, Product & design, Quality, Leadership, C-level,
  Marketing & growth). New projects start with Engineering, Product & design and Quality; the Team tab adds a
  whole group in one click. Leadership and C-level agents are advisers.
- R2.3 Agents can be created, edited and deleted from the UI.
- R2.4 An agent's `skills` are offered for install when it is in a project (installed and committed into
  `.claude/skills/`), and preloaded when the agent starts.

### R3 The orchestrator
- R3.1 A run is one orchestrator: a `claude -p` session (prompt `crates/crew/prompts/orchestrator.md`) given the
  project's enabled agents as subagents (`--agents <run>/agents.json`, each with its role prompt, tools and resolved
  model). It decides which agents to call, in what order and in parallel, briefs them, checks their reports and sends
  work back. With no agents of its own it uses Claude Code's general-purpose agent.
- R3.2 The session's tool list is the orchestrator's read tools plus every agent's tools (Claude Code applies it to
  subagents too). A PreToolUse hook blocks the orchestrator's own file edits and file-writing shell commands
  (its agents' calls carry an `agent_id` and pass), so the work always goes to an agent.
- R3.3 It returns structured output: `status` `done` (with a summary) or `question` (the run waits for the user).
- R3.4 Each subagent call is recorded as its own invocation (agent, model, label, live activity, result) from the
  session's `task_started` / `task_progress` / `task_notification` events and subagent messages.
- R3.5 When it finishes, Shipyard commits the worktree and runs the project's `testCommand` (or a detected one).
  The run completes only if it passes; otherwise it fails with the end of the output.

### R5 Parallel work
- R5.1 The orchestrator may run agents in parallel; they share the run's worktree and must not edit the same files.
- R5.2 Global cap on concurrently running runs (`maxParallelRuns`, `ORCH_MAX_AGENTS`).

### R6 Runs, control and visibility
- R6.1 Start a run from UI or CLI (`shipyard run "…"`). Optional "economy" model override.
- R6.2 Live streaming of agent activity (text + tool calls) to the UI over WebSocket.
- R6.3 A run waits in `awaiting_approval` ("Needs you") only when the orchestrator asks a question; the user's
  answer is a follow-up.
- R6.4 Cancel a run (kills the session and its agents). Resume a failed/cancelled/interrupted run continues the
  same orchestrator session.
- R6.6 Artifacts viewer (rendered Markdown/JSON), diff vs base, raw agent logs.
- R6.7 Nothing is merged into your base branch automatically. A "Merge" action does it
  on request (fast-forward or merge commit), and refuses if the base has local changes.
- R6.8 Run state persists to disk; a server restart marks in-flight runs `interrupted`.

### R7 Safety
- R7.1 Server listens on `127.0.0.1` only.
- R7.2 Agents run with `--permission-mode acceptEdits` and only the tools listed in
  their definition; working directory is the run's worktree; artifacts dir added via `--add-dir`.
- R7.3 Agents run with `--setting-sources project` by default so personal plugins/hooks
  don't leak into the run's agents (configurable).

### C1 Chat sessions
- C1.1 Each project has chats (newest first) with a title (from the first message) and timestamps,
  stored in `<project>/.orchestrator/chats/<id>/` (`meta.json`, `messages.jsonl`), git-excluded like runs.
  Chats can be created, renamed and deleted.
- C1.2 A message runs the built-in assistant (an internal system agent, not a library agent) as a Claude Code session in the project root with read-only tools
  (Read, Glob, Grep). Memory is kept by `--session-id` on the first message and `--resume` afterwards;
  never `--no-session-persistence`.
- C1.3 The reply streams to the UI (`--include-partial-messages`) via WebSocket `{type:"chat", chatId, event}`;
  tool activity is shown inline, collapsed.
- C1.4 A reply can be stopped (kills the process). Errors appear inline and the chat stays usable.
  A second send while streaming is rejected (409).
- C1.5 Cost is tracked per message and per chat, like runs.

### C2 Assistant tools (MCP) and proposals
- C2.1 The server exposes `POST /mcp` (HTTP JSON-RPC, local requests only) that chat sessions get via
  `--mcp-config`. Exactly four tools: `list_runs`, `get_run`, `propose_run`, `propose_follow_up`.
- C2.2 Proposals appear in the chat as cards (editable prompt, Economy, Start / Dismiss). Nothing starts
  and nothing costs money until Start. Config flag `chatAutoStart` (default false) starts them immediately.
- C2.3 The chat assistant (`harbormaster`) and the orchestrator are embedded in the app (`crates/crew/prompts/`).
  They are not library files: never listed, edited, disabled or overridden by a same-named user agent.
  Chat: answer questions from the code; propose a run or follow-up for any code change, with a one-sentence reason.
- C2.5 Chat model: chat, the orchestrator and Generate / Edit with AI use one resolved model: per-chat choice (chat only)
  > project `models.lead` > Settings `chatModel` (`opus|sonnet|haiku`) > Settings `models.lead` > `defaultModel`
  > `sonnet`. The per-chat choice is stored in the chat's `meta.json` (`model`), set with
  `PATCH /api/projects/{id}/chats/{chat} {model}` (null clears), and returned with `effectiveModel`.

### C3 Runs inside the chat
- C3.1 A started proposal becomes a live run card: title, branch, agents working with latest action,
  board status colour.
- C3.3 Clicking the card opens the run page; chat-started runs also appear on the board.

### F1 Follow-ups
- F1.1 `POST /api/runs/{id}/follow-up {message}` is allowed when the run has stopped (completed, failed, cancelled,
  interrupted or waiting for an answer), and rejected (409) while it is working.
- F1.2 A follow-up resumes the run's orchestrator session (`--resume <sessionId>`) with the message, on the same
  branch and worktree. If the session is gone, a new one starts with the request and every message so far.
- F1.3 `merged` resets to false when a follow-up adds commits.
- F1.4 The run page shows each follow-up as a user bubble before the orchestrator session it started, plus a message box.
- F1.8 Before a stopped run continues, uncommitted changes in its worktree (a stopped agent's half-done edits)
  are saved to `artifacts/leftovers/run-<time>.patch` and the worktree is reset to its last commit.
- F1.9 `POST /api/runs` and proposal start refuse with `DIRTY` when the project has uncommitted changes, unless
  `uncommitted` is `commit` (commit them first) or `ignore` (start from the last commit without them).

### L1 The team learns
- L1.1 Lessons: after each run the orchestrator returns changes (`{for, add, remove}`) to short rules for the whole
  team or one agent, from evidence (failures, fixes, user corrections, agents' `Lesson:` lines). Each agent gets the
  team's and its own; caps 30 / 15. Saved after every run, merged or not.
- L1.2 Briefs: before a project's first run (and for agents added later) one read-only pass writes each agent a
  short brief for the project (what it owns, check commands, hard rules), given to it in every run. The Team tab
  shows them and can re-read the project.
- L1.3 How-to guides: the orchestrator writes and updates a procedure skill per kind of change (e.g.
  `add-api-endpoint`). They are placed in each run's worktree while it works but never committed on run branches.
- L1.4 Merging a run writes the lessons (`project-playbook`, `lessons-<agent>`) and guides into the project's
  `.claude/skills/` in a commit of their own; a project seen for the first time starts from them. Shipyard never
  replaces a skill it didn't write.

### A1 Crew
- A1.1 Sidebar item "Crew" (with the count of working agents) shows each working run as a card (prompt, status,
  project, time, calls, agents working); a card opens its crew: the orchestrator in the middle and the agents it
  called around it, live via WebSocket. A run page's Crew button opens its crew.

## Data layout

```
~/.agents-orchestrator/
  projects.json                 registry
  library/agents/               global layer
  worktrees/<project>/<run>/main/
  lessons/<project>.json        what the team learned
  briefs/<project>.json         each agent's brief for the project
  guides/<project>/<name>/SKILL.md   how-to guides
<project>/.orchestrator/
  config.yaml
  agents/                       project layer
  runs/<run>/run.json events.jsonl agents.json artifacts/ logs/   (git-excluded)
  chats/<id>/meta.json messages.jsonl                 (git-excluded)
```

`run.json` has `sessionId` (the orchestrator's session), `summary` (its last report or question),
`invocations` (the orchestrator's sessions and every agent call) and `followUps` (`{n, message, createdAt,
startCommit, delivered}`). Older runs' workflow fields are ignored when loaded.

``````

## Acceptance checks for the platform itself
- A1 `cargo build --release -p shipyard-ui -p shipyard-cli` succeeds; `shipyard start` serves the API on 127.0.0.1 and `shipyard app` opens the window.
- A2 Registering a fresh directory and running a task on it in economy mode produces a branch with the change,
  agent calls shown on the run page, tests passing, status `completed`.
- A4 Editing an agent in the project layer changes behaviour only in that project.
- A5 Chat: a question about the code is answered from the code and starts nothing; a change request
  yields a proposal card, and Start creates a run whose card shows live progress.
- A6 A follow-up on a completed run continues the same orchestrator session, commits on the same branch and
  resets `merged`; a follow-up with a hint on a failed run continues on the same branch.
- A7 Chats, messages and session memory persist across restarts; Stop kills a streaming reply and the
  chat stays usable.
- A8 The Crew view shows ≥2 agents working at once when the orchestrator runs them side by side.
- A9 `cargo clippy -p crew -p shipyard-cli -p shipyard-ui` and `cargo test -p crew -p shipyard-ui` are clean.
