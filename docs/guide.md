# Shipyard guide

The full reference: how runs work, chat, follow-ups, customisation, the API and where data lives.
For install and a quick start, see the [README](../README.md). The requirements are in [SPEC.md](../SPEC.md).

## How a run works

```
request → triage (picks workflow, skips optional stages)
        → product-manager → spec.md + AC-1…AC-n          ⏸ your approval
        → designer (optional)
        → architect → architecture.md + task plan        ⏸ your approval
              every criterion must be covered by a task, or the plan is rejected
        → build: tasks run in parallel, each in its own git worktree,
                 merged into the run branch as they finish (conflicts → integrator)
        → integrator: build + full test suite on the merged result
        → reviewer (optional) → review.md
        → tester: pass / fail / needs-review + evidence for every criterion
              (checks UIs too: headless Chrome screenshots and clicks)
              failures → engineer fixes → re-verify (up to N rounds)
        → ⏸ your review if anything is left: confirm or waive each open criterion,
              or send it back with feedback for more fix rounds
        → completed when every criterion is passed, confirmed or waived
```

Everything happens on branch `orch/<run-id>/main`. Your working copy is never touched until
you press **Launch** (refused if you have uncommitted changes or are on another branch).
A run starts from your last commit, so if the project folder has uncommitted changes Shipyard asks first:
**commit them** so the run includes them, or **start without them**.
(`shipyard run` asks the same; `--uncommitted commit|ignore` answers up front.)

**At approval gates** you can approve, or send the stage back with feedback and it reruns.
**When verification needs you** (criteria the tester couldn't check or thinks are wrong, or failures left after the
fix rounds), the run pauses instead of failing. For each open criterion: **Confirm** it if you checked it yourself, or
**Waive** it if it's wrong or not needed, with an optional note. Your decisions stick: later rounds and follow-ups don't
re-check or reset them, and **Undo** reopens one. Then **Complete verification**, or **Send back for fixes**.
**With nothing set up** (no agents or workflows enabled), a run is one step by a built-in generalist: plain Claude
Code on the run's branch, told to check its own work and report each command it ran. **Whenever no verify step ran**
(the generalist, or a workflow without one) and the project has a `testCommand`, Shipyard runs it once on the finished
work; if it fails, the run fails with the end of its output, so it can't be launched until fixed (send a follow-up, or
resume after fixing it).

**Cancel** stops all agents; **Resume** continues a failed, cancelled or interrupted run from the
first unfinished stage or task. **Skip** (next to Resume) marks that stage skipped and continues from the
next one. It refuses when a later stage needs the skipped stage's output, e.g. skipping spec while verify
still needs its criteria. An agent stopped mid-step leaves half-done edits; before the run continues they are
saved as a patch in the run's `artifacts/leftovers/` and the branch goes back to its last commit, so they
never end up in another stage's commit. The stage that runs again is told its previous attempt was stopped.

## Chat with the assistant

Opening a project lands on its **Chat** tab (tabs: Chat | Board | Agents | Workflows | Settings).
The chat list is on the left (new chat, rename, delete); the newest chat is first and is titled from
its first message. Type a message and press **⌘↵** to send; **Stop** appears while the reply streams
and kills the process (partial text is kept, the chat stays usable). Tool activity such as
`Read: src/auth.ts` is shown collapsed inline. Cost is shown per message and per chat.

The built-in assistant runs as a Claude Code session in the project root with read-only tools (Read, Glob, Grep).
It is part of the app: it is not in your library, you cannot edit or disable it, and it works even when your
library is empty (it then asks you to create an agent or workflow first, e.g. with Generate with AI).
Each chat keeps its Claude session id and resumes it on every message, so the assistant remembers earlier
messages, also after restarting the app. Chats are stored in `<project>/.orchestrator/chats/<id>/`
(`meta.json`, `messages.jsonl`) and git-excluded like runs.

- **Questions** are answered from the code; nothing is started.
- **Changes** become a **proposal** card: editable prompt, workflow dropdown, an **Economy** checkbox
  (all agents on Haiku), and **Start** / **Dismiss**. Nothing starts and nothing costs money until you
  press Start. For a change to an existing run the assistant proposes a **follow-up** instead.
  To skip the confirmation, set `chatAutoStart: true` in `<project>/.orchestrator/config.yaml`
  (default `false`; also a toggle in Settings).
- A started proposal becomes a live **run card**: title, workflow, current stage, agents working now
  with their latest action, criteria passed/total, cost and status colour. At an approval gate the card
  has **Approve** and **Send back** (with feedback). Clicking the card opens the run page; the run also
  appears on the Board.

The assistant reaches Shipyard through a minimal MCP endpoint, `POST /mcp` on `127.0.0.1` (local requests only,
403 otherwise), with exactly four tools: `list_runs`, `get_run`, `propose_run`, `propose_follow_up`.
Triage (workflow `auto`) does not use MCP.

### Chat model

Chat, automatic triage and Generate / Edit with AI share one model, resolved in this order: the project's `models.lead` in `config.yaml` > **Settings → Workspace defaults →
Chat model** (`chatModel` in `settings.json`: `opus`, `sonnet` or `haiku`) > `models.lead` in settings >
the default model > `sonnet`. A run's `modelOverride` (Economy) also applies to its triage. Settings shows
which model chat will use.

## Follow-ups

A completed, failed or cancelled run can be continued with a new message, on the same branch and
worktree: from the assistant in chat, or from the message box at the bottom of the run page (⌘↵).
It is rejected while the run is executing.

**On a stopped run** (cancelled or failed with stages still unfinished), the message is read first:
- by default the unfinished stages **resume**, starting with the one that stopped, and your message is passed to
  them as a note ("I gave the brainstorm agent write access, continue");
- stages you ask to skip are **skipped** ("skip the brainstorm", "go straight to build");
- only if the message asks for something beyond the original request does it also run the follow-up stages
  below, after the original workflow finishes.

**Size of the new work.** Next to the message box, **Auto / Small / Full workflow** (default Auto):
- **Full workflow** runs the run's whole workflow again for the message, on the same branch: e.g. brainstorm →
  design → spec → plan → parallel build → integrate → verify → review, with its approval gates. The spec step adds
  new criteria for the follow-up instead of replacing the run's; optional stages triage skipped for the original
  request stay skipped; each step must write its output files again (the earlier versions don't count).
- **Small** is the short path below.
- **Auto** lets the router decide from the message: small for fixes and contained tweaks, full for new features,
  new screens, design changes or open-ended requests. When unsure it picks full. Follow-ups proposed from chat use Auto.

The run page says, under the follow-up's bubble, what was resumed or skipped, which size ran and why.

A small follow-up appends these stages to the run:

```
follow-up-N-spec    product-manager: new criteria appended to the list (numbering continues)
follow-up-N-plan    architect, only if the PM marks the change as large
follow-up-N-build   the agent that built most of the run's tasks, else engineer (or parallel fan-out when large)
follow-up-N-verify  tester re-verifies ALL criteria, old and new; failures go through the fix loop
```

The run is `completed` again only if every criterion passes. `merged` resets to false when the follow-up
adds commits, so press **Launch** again. For a failed run the message works as a hint. The run page shows
each follow-up as a user bubble followed by its stages. Cancel, resume and the budget cap work as usual.
Runs without follow-ups are unchanged.

## Agents panel

The **Agents** item in the sidebar lists every running agent invocation across all projects: role,
model, project, run title, task/stage, latest action and elapsed time, live over the WebSocket. Click
a row to expand its live log. The project's **Agents** tab shows the same for that project. During a
fan-out stage you see the parallel agents side by side.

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
| `optional` | automatic triage may skip it; mandatory stages can never be skipped |
| `instructions` | extra text for this step |

**Reusing workflows: `include`.** A stage list can include another workflow's stages, so you never copy one to add
or tweak a step. Then `remove` (stage ids), `change` (fields to override, by stage id; everything else is kept) and
`add` (new stages, each `before` or `after` a stage) edit the combined list, in that order.

Build on a whole workflow:

```yaml
name: design-first
stages:
  - include: feature
add:
  - before: spec
    stage: { id: brainstorm, type: agent, agent: design-brainstormer, produces: [brainstorm.md] }
change:
  design: { optional: false, approval: true }
remove: [review]
```

Or compose reusable blocks with your own stages:

```yaml
# design-phase.yaml: a block, not a workflow you'd run alone
name: design-phase
partial: true
stages:
  - { id: brainstorm, type: agent, agent: design-brainstormer, produces: [brainstorm.md] }
  - { id: design, type: agent, agent: designer, produces: [design.md], approval: true }

# landing-page.yaml
name: landing-page
stages:
  - include: design-phase
  - { id: spec, type: agent, agent: product-manager, output: criteria }
  - { id: build, type: agent, agent: frontend-engineer }
  - include: checks
```

- Included workflows are read when a run starts, so improving `feature` or `design-phase` improves everything that
  includes it. A run sees one flat list of stages: approvals, skipping, resume and follow-ups work as usual.
- Includes can nest (up to 6 levels); a loop (`a` includes `b` includes `a`) is an error.
- Including a workflow of a different name uses its top definition (a project's own `feature` wins over the built-in).
  Including the workflow's **own** name uses the definition in the layer below: a project `feature.yaml` with
  `- include: feature` tweaks the built-in one.
- Stage ids must stay unique. To use the same block twice, give it a prefix: `- { include: checks, as: api }` makes
  `api-review`, `api-verify`.
- `partial: true` marks a building block: it's never offered for a run, and the whole-workflow checks (verify needs a
  criteria stage before it, a fan-out needs a tasks stage) apply to the workflow that includes it instead.
- Mistakes (an unknown workflow or stage, a duplicate id, a loop) are shown in the Library and the workflow isn't
  offered until fixed. The editor's stage preview shows the combined stages.

**Skills.** Claude Code skills in a project's `.claude/skills/` are available to every agent that has the `Skill`
tool (the built-in frontend-engineer, designer and tester do; add it to others in the agent editor). A project's
**Skills** tab lists them and installs new ones:
- **Add skill** takes `owner/repo`, a GitHub link (also to a folder or a `SKILL.md` inside a repo), a git URL, or a
  local folder, plus one-click picks from your personal `~/.claude/skills`. Shipyard clones it with git (nothing in it
  runs), shows every skill it found with its `SKILL.md`, file list and any scripts, and copies only the ones you pick
  into `.claude/skills/<name>`. Repositories that ship a copy per tool are shown once, preferring the Claude Code copy.
- It commits just the skill's files by default (your other uncommitted work isn't touched), because runs start from
  your last commit: an uncommitted skill never reaches the agents. Runs already in progress keep the skills they started with.
- **Remove** deletes the skill; for skills installed by `npx skills` it also removes the folder the link points to and
  the skill's `skills-lock.json` entry, and commits that.
- The tab lists agents without the `Skill` tool, with a button to allow each (a library agent gets a project copy).
- **Set up** (on every skill; highlighted when its SKILL.md names a setup step or context files, and offered right
  after installing such a skill) opens a dialog with three steps. An agent reads the skill and the project in a scratch
  checkout (read-only, about a minute) and returns the files the skill needs, e.g. Impeccable's PRODUCT.md and
  DESIGN.md, plus the few questions only you can answer, each prefilled with a suggestion from your project. You change
  only what's wrong; the agent writes the files; you review the changes and **Save**, which copies them into the project
  and commits just them ("Set up skill <name>"). Set-up skills are tagged in the list. Nothing touches the project
  before Save, and closing the dialog stops the agent.

API: `GET /projects/{id}/skills`, `POST /projects/{id}/skills/preview {source}`,
`POST /projects/{id}/skills/install {previewId, names, replace?, commit?}`, `DELETE /projects/{id}/skills/{name}?commit=true`,
`POST /projects/{id}/skills/{name}/setup {commitSkill?}` (the plan and questions; `NOT_COMMITTED` if the skill isn't
committed and `commitSkill` isn't set), `POST /skill-setups/{sid}/write {answers}`, `POST /skill-setups/{sid}/save {overwrite?}`,
`DELETE /skill-setups/{sid}`, `POST /projects/{id}/agents/{name}/allow-skills`.

**Per-project settings** live in `<project>/.orchestrator/config.yaml`: project notes every agent
sees, test command, default workflow, per-agent model overrides, run budget (USD), max parallel
agents, and which Claude Code settings agents load.

**Use the same agents interactively:** `shipyard export-claude` (or Settings → Export agents)
writes them to `<project>/.claude/agents/` as Claude Code subagents.

## API additions

All under `/api`; errors are `{error, code}`.

| Method | Path | Purpose |
|---|---|---|
| GET / POST | `/projects/{id}/chats` | list (newest first) / create a chat |
| GET / PATCH / DELETE | `/projects/{id}/chats/{chatId}` | read with messages / rename / delete |
| POST | `/projects/{id}/chats/{chatId}/messages` | send `{text}`; the reply streams over WS (409 if already streaming) |
| POST | `/projects/{id}/chats/{chatId}/stop` | stop the streaming reply |
| POST | `/projects/{id}/chats/{chatId}/proposals/{pid}/start` | start a proposal `{prompt?, workflow?, modelOverride?, uncommitted?}` (409 if not pending; `DIRTY` if the project has uncommitted changes and `uncommitted` isn't `commit` or `ignore`) |
| POST | `/projects/{id}/chats/{chatId}/proposals/{pid}/dismiss` | dismiss a proposal |
| POST | `/runs/{id}/follow-up` | `{message, size?}` (`small` or `full`; absent = the router decides); 409 unless completed/failed/cancelled |
| POST | `/runs/{id}/skip` | `{stageId}`: skip an unfinished stage of a stopped run and resume; 409 if a later stage needs its output |
| GET / PATCH | `/projects/{id}/config` | raw config and `chatAutoStart` |
| POST | `/mcp?chat=<chatId>` | MCP JSON-RPC for chat sessions (local only) |

The WebSocket additionally carries `{type:"chat", chatId, projectId, event}` (events: `start`, `text`,
`tool`, `message`, `chat`, `done`).

## Verifying cheaply

Use Haiku to keep cost low: set **Settings → Workspace defaults → Chat model** to Haiku (or set `models: {lead: haiku}` in `<project>/.orchestrator/config.yaml`; that key is the
project's chat and triage model), and tick **Economy** on proposals (or `shipyard run … --economy`) for runs.

1. **Question:** ask the assistant about the code; it answers with file references and no run appears.
2. **Change:** ask for a change; a proposal card appears; Start; watch the run card, approve gates from
   the chat; the run completes.
3. **Follow-up on a completed run:** send a message on its run page; new criteria are appended, all are
   re-verified, commits land on the same branch, `merged` resets.
4. **Follow-up on a failed run:** send a hint; it continues on the same branch and can complete.
5. **Persistence:** quit and reopen the app; chats and messages are there and the assistant remembers earlier ones.
6. **Parallel agents:** run `feature` on a task with two independent parts; the Agents panel shows two
   rows with live actions during fan-out.
7. **Stop:** press Stop while a reply streams; the process dies and the next message works.
8. **Regression:** board, run page, approvals, cancel/resume, merge, library and CLI behave as before.

Report which of these you actually ran, and say plainly which were not verified.

## Where things are stored

```
~/.agents-orchestrator/projects.json             registered projects
~/.agents-orchestrator/library/                  your global agents/workflows
~/.agents-orchestrator/worktrees/<project>/<run>/ agent checkouts (cleaned up per task)
<project>/.orchestrator/config.yaml              project settings (commit it if you like)
<project>/.orchestrator/runs/<run>/              run.json, events.jsonl, artifacts/, logs/ (git-excluded)
<project>/.orchestrator/chats/<chat>/            meta.json, messages.jsonl (git-excluded)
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
The most agents running at once across all runs is a Settings option (Workspace → Performance, 1–16, default 6). `ORCH_MAX_AGENTS`, when set, overrides it.

## Code map

| Path | What |
|---|---|
| `crates/crew/src/engine.rs` | pipeline execution: triage, stages, fan-out, verify loop, approvals, cancel/resume, budget |
| `crates/crew/src/claude.rs` | runs one agent via `claude -p --output-format stream-json` |
| `crates/crew/src/schemas.rs` | structured-output schemas that make handoffs checkable |
| `crates/crew/src/library.rs` | layered agent/workflow loading and validation |
| `crates/crew/src/git.rs` | worktrees, commits, merges |
| `crates/crew/src/chat.rs`, `mcp.rs` | project chat sessions, proposals, and the MCP endpoint for the assistant |
| `crates/crew/src/api.rs` | REST API + WebSocket live feed + static UI (axum) |
| `crates/crew/src/types.rs` | data model; `web/src/types.ts` mirrors it for the UI |
| `crates/shipyard-cli/` | CLI (`shipyard`), including `shipyard serve` |
| `src-tauri/` | desktop app (Tauri) embedding the server |
| `web/src/pages/` | UI: board, project, run view, library editor |
| `library/` | built-in agents and workflows |
