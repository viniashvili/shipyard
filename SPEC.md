# Shipyard — Build Spec

This is the prompt/spec the platform was built from. It is the source of truth for
what the system must do; every requirement has an ID so nothing is silently dropped.

## Goal

A local web platform where you define role-based AI agents (product manager, designer,
architect, backend/frontend engineers, tester, …) then hand it a
request in plain language. The platform routes that request through a fixed,
inspectable pipeline of agents, runs independent work in parallel, verifies the result
against explicit acceptance criteria, and leaves the code on a git branch for you to
review. It must work for **any** project on disk, not one hard-wired repo.

## Non-goals (v1)

- Hosting for multiple users / auth. It is a local tool bound to `127.0.0.1`.
- Running agents in remote cloud sandboxes. Isolation is per-agent git worktrees.
- A drag-and-drop workflow canvas. Workflows are YAML with a rendered preview.

## Build on, don't rebuild

| Need | Choice | Why |
|---|---|---|
| Agent runtime (LLM + file/bash tools loop) | Claude Code headless (`claude -p --output-format stream-json`) | Full coding agent, uses the user's existing login, structured output via `--json-schema` |
| Isolation for parallel agents | `git worktree` | Each agent edits its own checkout/branch; merges are explicit |
| Server, engine, CLI | Rust: tokio + axum, clap | Single native binary, low idle footprint |
| Desktop app | Tauri | Native window using the system WebView; ~6 MB download |
| UI | React + Vite | Standard; rendered in the browser or the Tauri WebView |
| Markdown / YAML | `marked`, `serde_yaml` | Rendering artifacts, parsing agent/workflow files |

## Requirements

### R1 Reusable across projects
- R1.1 Agents and workflows resolve in three layers, later overriding earlier by name:
  **built-in** (shipped in `library/`) → **global** (`~/.agents-orchestrator/library/`) →
  **project** (`<project>/.orchestrator/{agents,workflows}/`).
- R1.2 Any directory can be registered as a project (`shipyard init` or "Add project" in UI).
  Non-git directories are offered `git init`.
- R1.3 Per-project config `<project>/.orchestrator/config.yaml`: context notes, test
  command, default workflow, model overrides, budget cap, max parallel agents.
- R1.4 UI can copy any agent/workflow into the global or project layer and edit it there.
- R1.5 `shipyard export-claude` writes the resolved agents to `<project>/.claude/agents/`
  so the same roles work interactively in Claude Code.

### R2 Agent definitions
- R2.1 An agent is a Markdown file with YAML frontmatter: `name`, `description`,
  `model`, `tools` (list), optional `maxBudgetUsd`. The body is its role prompt.
  (Same shape as Claude Code subagents.)
- R2.2 Built-ins: product-manager, designer, architect, backend-engineer,
  frontend-engineer, engineer (generalist), integrator, tester, reviewer.
- R2.3 Agents can be created, edited and deleted from the UI.

### R3 Workflows (deterministic pipelines)
- R3.1 A workflow is YAML: ordered `stages`. Stage types:
  - `agent` — one agent runs on the run branch.
  - `fanout` — run tasks from the architect's task list in parallel worktrees,
    respecting `dependsOn`, capped by `maxParallel`.
  - `verify` — checker agent grades every acceptance criterion; on failure a fix agent
    runs and verification repeats, up to `maxIterations`.
- R3.2 Stage options: `produces` (artifact files that must exist afterwards),
  `output` (structured output kind: `criteria`, `tasks`, `verdict`), `approval`
  (pause for human approval), `optional` (automatic triage may skip it).
- R3.3 Built-in workflows: `feature` (full pipeline), `bugfix`, `quick`.
- R3.4 Workflow `auto`: automatic triage picks the workflow and which optional stages
  to skip. Triage can **never** skip a non-optional stage.

### R4 Nothing gets missed (traceability)
- R4.1 The spec stage must emit numbered acceptance criteria (`AC-1…`) as structured output.
- R4.2 Every architect task lists the criteria it `covers`. The engine rejects a task
  plan that leaves any criterion uncovered and re-prompts the architect (≤2 retries).
- R4.3 The verifier must return a verdict for **every** criterion with evidence.
  A missing verdict counts as a failure.
- R4.4 A run is `completed` only when all criteria pass. Otherwise it ends
  `failed` with the unmet criteria listed.
- R4.5 Every stage's `produces` artifacts are checked; missing → stage fails.
- R4.6 The UI shows a traceability matrix: criterion → covering tasks → verdict + evidence.

### R5 Parallel work
- R5.1 Each fan-out task runs in its own worktree on branch `orch/<run>/t-<task>`
  branched from the current run branch.
- R5.2 A finished task is merged into the run branch immediately (serialized), so
  dependent tasks start from code that includes their dependencies.
- R5.3 Merge conflicts are handed to the integrator agent; unresolved conflicts fail the task.
- R5.4 Global cap on concurrently running agents.

### R6 Runs, control and visibility
- R6.1 Start a run from UI or CLI (`shipyard run "…"`). Optional "economy" model override.
- R6.2 Live streaming of agent activity (text + tool calls) to the UI over WebSocket.
- R6.3 Approval gates: run pauses in `awaiting_approval`; Approve continues, Reject
  re-runs that stage with your feedback.
- R6.4 Cancel a run (kills agent processes). Resume a failed/interrupted run from
  the first unfinished stage/task.
- R6.5 Cost per agent invocation, per run; run budget cap aborts the run.
- R6.6 Artifacts viewer (rendered Markdown/JSON), diff vs base, raw agent logs.
- R6.7 Nothing is merged into your base branch automatically. A "Merge" action does it
  on request (fast-forward or merge commit), and refuses if the base has local changes.
- R6.8 Run state persists to disk; a server restart marks in-flight runs `interrupted`.

### R7 Safety
- R7.1 Server listens on `127.0.0.1` only.
- R7.2 Agents run with `--permission-mode acceptEdits` and only the tools listed in
  their definition; working directory is their worktree; artifacts dir added via `--add-dir`.
- R7.3 Agents run with `--setting-sources project` by default so personal plugins/hooks
  don't leak into pipeline agents (configurable).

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
- C2.2 Proposals appear in the chat as cards (editable prompt, workflow, Start / Dismiss). Nothing starts
  and nothing costs money until Start. Config flag `chatAutoStart` (default false) starts them immediately.
- C2.3 Two system agents are embedded in the app (`crates/crew/prompts/`, internal names `harbormaster` for
  chat and `pilot` for triage). They are not library files: never listed, previewed, counted, edited, disabled,
  filtered by library mode or overridden by a same-named user agent (which is just an ordinary agent).
  Chat: answer questions from the code; propose a run or follow-up for any code change; one-sentence workflow
  reason. Triage (structured output, no MCP): pick the workflow and the optional stages to skip.
- C2.4 With no enabled agents and no workflows the assistant asks the user to create an agent or workflow first
  (suggesting Generate with AI) and `propose_run` / `propose_follow_up` return an error and add no proposal.
  A named workflow that is unknown or can't run is rejected the same way, with the list of runnable ones.
- C2.5 Chat model: chat, triage and Generate / Edit with AI use one resolved model: per-chat choice (chat only)
  > project `models.lead` > Settings `chatModel` (`opus|sonnet|haiku`) > Settings `models.lead` > `defaultModel`
  > `sonnet`. The per-chat choice is stored in the chat's `meta.json` (`model`), set with
  `PATCH /api/projects/{id}/chats/{chat} {model}` (null clears), and returned with `effectiveModel`.

### C3 Runs inside the chat
- C3.1 A started proposal becomes a live run card: title, workflow, current stage, agents working with
  latest action, criteria passed/total, cost, board status colour.
- C3.2 Approval gates are actionable from the card (Approve / Send back with feedback).
- C3.3 Clicking the card opens the run page; chat-started runs also appear on the board.

### F1 Follow-ups
- F1.1 `POST /api/runs/{id}/follow-up {message}` is allowed when the run is completed, failed or cancelled,
  and rejected (409) while it is executing.
- F1.2 A follow-up appends stages to the same run, branch and worktree: `follow-up-N-spec`
  (new criteria appended, numbering continues) → `follow-up-N-plan` + fan-out only if the PM marks it large →
  `follow-up-N-build` → `follow-up-N-verify` (re-verifies ALL criteria; normal fix loop).
- F1.3 The run is `completed` only if every criterion, old and new, passes. `merged` resets to false
  when a follow-up adds commits.
- F1.4 The run page shows each follow-up as a user bubble followed by its stages, plus a message box.
- F1.5 Runs without follow-ups load and display unchanged.
- F1.6 A follow-up on a run with unfinished stages is first read by the router (the pilot): unfinished stages
  resume by default with the message as a note to them, stages the user asks to skip are skipped (unless a later
  stage needs their output), and the follow-up's own stages run only when it asks for new work. The decision is
  stored on the follow-up (`route`) and shown under its bubble.
- F1.7 `POST /api/runs/{id}/skip {stageId}` skips one unfinished stage of a stopped run and resumes.
- F1.10 Follow-ups have a size: `small` (spec → plan if large → build by the run's main builder → verify) or `full`
  (the run's workflow again with `follow-up-N-` stage ids; criteria are appended; stages triage skipped stay skipped;
  required artifacts must be rewritten). `POST /api/runs/{id}/follow-up {message, size?}`; without `size` the router
  decides (full when unsure). Stages are added when the follow-up is routed; follow-ups from before routing keep theirs.
- F1.8 Before a stopped run continues, uncommitted changes in its worktree (a stopped agent's half-done edits)
  are saved to `artifacts/leftovers/<stage>-<time>.patch` and the worktree is reset to its last commit.
- F1.9 `POST /api/runs` and proposal start refuse with `DIRTY` when the project has uncommitted changes, unless
  `uncommitted` is `commit` (commit them first) or `ignore` (start from the last commit without them).

### A1 Live agents panel
- A1.1 Sidebar item "Agents" lists every running agent invocation across projects: role icon, model,
  project, run title, task/stage, latest action, elapsed time; live via WebSocket.
- A1.2 Clicking an agent expands its live log; empty state when nothing is running.

## Data layout

```
~/.agents-orchestrator/
  projects.json                 registry
  library/{agents,workflows}/   global layer
  worktrees/<project>/<run>/{main,t-<task>}/
<project>/.orchestrator/
  config.yaml
  agents/ workflows/            project layer
  runs/<run>/run.json events.jsonl artifacts/ logs/   (git-excluded)
  chats/<id>/meta.json messages.jsonl                 (git-excluded)
```

`run.json` gains optional fields: `followUps` (list of `{n, message, createdAt, large?}`) and, on tasks,
`followUp` (the follow-up number that created them). Absent = original run. `config.yaml` gains
`chatAutoStart` (default false).

``````

## Acceptance checks for the platform itself
- A1 `npm run build` succeeds; `shipyard start` serves the UI on 127.0.0.1.
- A2 Registering a fresh directory and running `quick` on it in economy mode
  produces a branch with the change, all criteria verified, status `completed`.
- A3 The `feature` workflow fans out ≥2 tasks in parallel worktrees and merges them.
- A4 Editing an agent in the project layer changes behaviour only in that project.
- A5 Chat: a question about the code is answered from the code and starts nothing; a change request
  yields a proposal card, and Start creates a run whose card shows live progress and approvals.
- A6 A follow-up on a completed run appends criteria, re-verifies all, commits on the same branch and
  resets `merged`; a follow-up with a hint on a failed run continues on the same branch.
- A7 Chats, messages and session memory persist across restarts; Stop kills a streaming reply and the
  chat stays usable.
- A8 The Agents panel shows ≥2 agents working in parallel during a fan-out stage, with live actions.
- A9 `cargo clippy --workspace`, `npm run typecheck` and `cargo test --workspace` are clean.

### R8 Human review of verification
- R8.1 The verifier returns `pass`, `fail` or `needs_review` per criterion; `needs_review` means it can't be verified
  automatically or the criterion itself is wrong, with evidence saying what to check or why.
- R8.2 Only `fail` goes to the fix loop. When failures remain after the last round, or any criterion needs review,
  the run pauses (`awaiting_approval` on the verify stage) instead of failing.
- R8.3 The user confirms (passes) or waives each open criterion, with an optional note, or sends the stage back with
  feedback for a fresh set of fix rounds. Decisions persist across rounds and follow-ups, and can be undone.
- R8.4 Verification can only be completed when every criterion is passed, confirmed or waived; a run completes on the
  same condition.

