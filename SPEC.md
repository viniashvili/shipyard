# Shipyard — Build Spec

This is the prompt/spec the platform was built from. It is the source of truth for
what the system must do; every requirement has an ID so nothing is silently dropped.

## Goal

A local web platform where you define role-based AI agents (product manager, designer,
architect, backend/frontend engineers, tester, …) and a lead agent, then hand it a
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
- R2.2 Built-ins: lead, product-manager, designer, architect, backend-engineer,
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
  (pause for human approval), `optional` (lead may skip it).
- R3.3 Built-in workflows: `feature` (full pipeline), `bugfix`, `quick`.
- R3.4 Workflow `auto`: the lead agent picks the workflow and which optional stages
  to skip. The lead can **never** skip a non-optional stage.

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
```

## Acceptance checks for the platform itself
- A1 `npm run build` succeeds; `shipyard start` serves the UI on 127.0.0.1.
- A2 Registering a fresh directory and running `quick` on it in economy mode
  produces a branch with the change, all criteria verified, status `completed`.
- A3 The `feature` workflow fans out ≥2 tasks in parallel worktrees and merges them.
- A4 Editing an agent in the project layer changes behaviour only in that project.
