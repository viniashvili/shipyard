# Shipyard

A local web platform for running a team of role-based AI agents (lead, product manager,
designer, architect, backend/frontend engineers, integrator, tester, reviewer) on **any
project on your machine**. You give it a request; it routes the request through a fixed
pipeline, runs independent work in parallel, verifies every acceptance criterion with
evidence, and leaves the result on a git branch for you to merge.

Agents are powered by Claude Code in headless mode, so they use your existing Claude login.
The backend (engine, API, CLI, desktop shell) is Rust; the UI is React.
The full requirements are in [SPEC.md](SPEC.md).

## Install

1. Open `Shipyard_<version>_aarch64.dmg` and drag **Shipyard** to Applications.
2. First launch: **right-click → Open** (the app is ad-hoc signed, not notarized).
3. Optional, for the terminal: **Shipyard menu → Install Command Line Tool…** puts `shipyard`
   in `/usr/local/bin` (asks for your password once).

Nothing else to install — the app contains the server, the UI and the CLI. You only need git and
the `claude` CLI logged in, since agents run on Claude Code.

The app and `shipyard` share data (`~/.agents-orchestrator`) and the same server on port 4317: whichever
starts first serves, the other attaches. Quitting the app stops its agents; their runs can be resumed.

## Build from source

Requires Rust (`rustup`) and Node 20+ (Node is only used to build the UI).

```bash
npm install
npm run dist:mac      # → target/release/bundle/dmg/Shipyard_<version>_aarch64.dmg
npm run app:dev       # run the desktop app from source
cargo install --path crates/shipyard-cli   # CLI only, without the app
```

Distributing to other Macs without the "unidentified developer" prompt requires an Apple Developer ID
and notarization (`bundle.macOS.signingIdentity` in `src-tauri/tauri.conf.json`).

## Use it in any project

```bash
cd ~/code/my-app
shipyard init                                   # register (offers git init if needed)
shipyard run "Add password reset by email"      # or use the UI
shipyard run "Fix: totals off by one" -w bugfix
shipyard run "Rename the settings page" -w quick --economy   # all agents on Haiku
shipyard status
shipyard open                                   # open the UI
```

Or add the folder in the UI: **Projects → +** (the desktop app has a native folder picker).

## How a run works

```
request → lead (picks workflow, skips optional stages)
        → product-manager → spec.md + AC-1…AC-n          ⏸ your approval
        → designer (optional)
        → architect → architecture.md + task plan        ⏸ your approval
              every criterion must be covered by a task, or the plan is rejected
        → build: tasks run in parallel, each in its own git worktree,
                 merged into the run branch as they finish (conflicts → integrator)
        → integrator: build + full test suite on the merged result
        → reviewer (optional) → review.md
        → tester: pass/fail + evidence for every criterion
              failures → engineer fixes → re-verify (up to N rounds)
        → completed only if every criterion passes
```

Everything happens on branch `orch/<run-id>/main`. Your working copy is never touched until
you press **Merge** (refused if you have uncommitted changes or are on another branch).

**At approval gates** you can approve, or send the stage back with feedback and it reruns.
**Cancel** stops all agents; **Resume** continues a failed, cancelled or interrupted run from the
first unfinished stage or task.

## Customising agents and workflows

Definitions resolve in three layers. A later layer overrides an earlier one by name:

| Layer | Location | Scope |
|---|---|---|
| built-in | `library/` in this repo | defaults |
| global | `~/.agents-orchestrator/library/{agents,workflows}/` | all your projects |
| project | `<project>/.orchestrator/{agents,workflows}/` | that project only |

Edit them in the UI (**Library**, or a project's **Agents / Workflows** tabs) or as files.

**Agent** = Markdown with frontmatter (the same shape as Claude Code subagents):

```markdown
---
name: data-engineer
description: Builds ETL jobs and SQL migrations.   # the architect uses this to assign tasks
model: sonnet                                       # opus | sonnet | haiku | full model id
tools: [Read, Glob, Grep, Write, Edit, Bash]
maxBudgetUsd: 3                                     # optional cap per invocation
---
You are a data engineer. …
```

New agents are automatically available to the architect for task assignment.

**Workflow** = YAML list of stages:

```yaml
name: api-change
description: Backend-only change with review.
stages:
  - { id: spec,   type: agent,  agent: product-manager, produces: [spec.md], output: criteria, approval: true }
  - { id: plan,   type: agent,  agent: architect, produces: [architecture.md], output: tasks }
  - { id: build,  type: fanout, maxParallel: 3 }
  - { id: review, type: agent,  agent: reviewer, produces: [review.md] }
  - { id: verify, type: verify, agent: tester, fixAgent: backend-engineer, maxIterations: 3 }
```

| Key | Meaning |
|---|---|
| `type` | `agent` (one agent), `fanout` (parallel tasks from the plan), `verify` (check → fix loop) |
| `produces` | files that must exist in the artifacts dir afterwards, or the stage retries/fails |
| `output` | structured output: `criteria` (acceptance criteria), `tasks` (task plan), `verdict` |
| `approval` | pause for your approval after this stage |
| `optional` | the lead may skip it; mandatory stages can never be skipped |
| `instructions` | extra text for this step |

**Per-project settings** live in `<project>/.orchestrator/config.yaml`: project notes every agent
sees, test command, default workflow, per-agent model overrides, run budget (USD), max parallel
agents, and which Claude Code settings agents load.

**Use the same agents interactively:** `shipyard export-claude` (or Settings → Export agents)
writes them to `<project>/.claude/agents/` as Claude Code subagents.

## Where things are stored

```
~/.agents-orchestrator/projects.json             registered projects
~/.agents-orchestrator/library/                  your global agents/workflows
~/.agents-orchestrator/worktrees/<project>/<run>/ agent checkouts (cleaned up per task)
<project>/.orchestrator/config.yaml              project settings (commit it if you like)
<project>/.orchestrator/runs/<run>/              run.json, events.jsonl, artifacts/, logs/ (git-excluded)
```

## Safety notes

- The server binds to `127.0.0.1` only and has no auth. Don't expose it.
- Agents run with `--permission-mode acceptEdits`, limited to the tools in their definition,
  inside their own worktree. Agents with `Bash` can run any shell command as you.
  For untrusted code, run the whole thing inside a container or VM.
- By default agents load only the project's Claude Code settings (`settingSources: project`),
  so your personal plugins and hooks don't run inside pipeline agents.

## Development

```bash
cargo run -p shipyard-cli -- serve   # API + UI on :4317
npm run dev:web               # Vite on :5173 with hot reload, proxies /api and /ws
cargo clippy --workspace && npm run typecheck
```

`ORCH_HOME` relocates all data (useful for testing). `PORT` changes the port.
`ORCH_MAX_AGENTS` (default 6) caps concurrent agents across all runs.

## Code map

| Path | What |
|---|---|
| `crates/crew/src/engine.rs` | pipeline execution: triage, stages, fan-out, verify loop, approvals, cancel/resume, budget |
| `crates/crew/src/claude.rs` | runs one agent via `claude -p --output-format stream-json` |
| `crates/crew/src/schemas.rs` | structured-output schemas that make handoffs checkable |
| `crates/crew/src/library.rs` | layered agent/workflow loading and validation |
| `crates/crew/src/git.rs` | worktrees, commits, merges |
| `crates/crew/src/api.rs` | REST API + WebSocket live feed + static UI (axum) |
| `crates/crew/src/types.rs` | data model; `web/src/types.ts` mirrors it for the UI |
| `crates/shipyard-cli/` | CLI (`shipyard`), including `shipyard serve` |
| `src-tauri/` | desktop app (Tauri) embedding the server |
| `web/src/pages/` | UI: board, project, run view, library editor |
| `library/` | built-in agents and workflows |
