# Agent Crew

A local web platform for running a team of role-based AI agents (lead, product manager,
designer, architect, backend/frontend engineers, integrator, tester, reviewer) on **any
project on your machine**. You give it a request; it routes the request through a fixed
pipeline, runs independent work in parallel, verifies every acceptance criterion with
evidence, and leaves the result on a git branch for you to merge.

Agents are powered by Claude Code in headless mode, so they use your existing Claude login.
The full requirements are in [SPEC.md](SPEC.md).

## Setup (once)

```bash
cd ~/Desktop/agents-orchestrator
npm install
npm link              # puts the `aorch` command on your PATH
aorch start           # builds the UI on first start, serves http://127.0.0.1:4317
```

Requires Node 20+, git, and the `claude` CLI logged in.

## Desktop app (macOS)

```bash
npm run dist:mac      # → release/Agent Crew-<version>-arm64.dmg
npm run app:dev       # run the desktop shell from source
```

Open the `.dmg` and drag **Agent Crew** to Applications. The app runs the same server inside itself
and shares data with the CLI (`~/.agents-orchestrator`). If `aorch start` is already running it attaches
to that server instead of starting a second one. Closing the window keeps runs going; quitting stops the
agents, and their runs can be resumed later.

The build is ad-hoc signed, not notarized, so the first time you open it, **right-click → Open**
(or allow it in System Settings → Privacy & Security). Distributing it to others requires an Apple
Developer ID plus notarization (`mac.identity` / `notarize` in the `build` section of `package.json`).

## Use it in any project

```bash
cd ~/code/my-app
aorch init                                   # register (offers git init if needed)
aorch run "Add password reset by email"      # or use the UI
aorch run "Fix: totals off by one" -w bugfix
aorch run "Rename the settings page" -w quick --economy   # all agents on Haiku
aorch status
aorch open                                   # open the UI
```

Or add the folder from the UI's **Overview → Add a project**.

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

Edit them in the UI (**Global library**, or a project's **Agents / Workflows** tabs) or as files.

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

**Use the same agents interactively:** `aorch export-claude` (or Settings → Export agents)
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
npm run dev:server   # API on :4317 with reload
npm run dev:web      # Vite on :5173, proxies /api and /ws
npm run typecheck
```

`ORCH_HOME` relocates all data (useful for testing). `PORT` changes the port.
`ORCH_MAX_AGENTS` (default 6) caps concurrent agents across all runs.

## Code map

| Path | What |
|---|---|
| `server/src/engine/engine.ts` | pipeline execution: triage, stages, fan-out, verify loop, approvals, cancel/resume, budget |
| `server/src/claude.ts` | runs one agent via `claude -p --output-format stream-json` |
| `server/src/schemas.ts` | structured-output schemas that make handoffs checkable |
| `server/src/library.ts` | layered agent/workflow loading and validation |
| `server/src/git.ts` | worktrees, commits, merges |
| `server/src/api.ts` | REST API; `index.ts` adds the WebSocket live feed |
| `web/src/pages/` | UI: overview, project, run view, library editor |
| `bin/aorch.js` | CLI |
| `library/` | built-in agents and workflows |
