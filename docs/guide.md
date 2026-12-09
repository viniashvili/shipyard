# Shipyard guide

The full reference: how runs work, chat, follow-ups, customisation, the API and where data lives.
For install and a quick start, see the [README](../README.md). The requirements are in [SPEC.md](../SPEC.md).

## How a run works

A run is one **orchestrator**: a Claude Code session that gets your request and the project's agents as its
subagents. It reads the code, decides which agents to call and in what order, gives each a complete brief, checks what
they report and sends work back when it isn't right. A typo may take one agent; a feature may take a product manager,
an architect, two engineers, a reviewer and a tester. There are no workflows to write: the team is the project's
agents, and the orchestrator picks from them for each task. With no agents of its own it uses a general-purpose one.

```
request → orchestrator ─┬─ product-manager  (spec.md)
                        ├─ engineer         (code)       agents it calls, each shown on the run page
                        ├─ reviewer         (review.md)
                        └─ tester           (checks)
        → Shipyard commits the work → runs the project's test command → Ready to merge
```

It sizes each task and staffs it to match: **small** (one agent), **normal** (an engineer builds, a reviewer or tester
checks, fixes go back) or **big** (spec, plan, build in parallel parts, then review and test).

The orchestrator only coordinates; its agents do the work. Its tool list is the union of its agents' tools
(Claude Code applies the session's list to its subagents too), so it is kept from editing files by its instructions,
not by permissions. Agents can run in parallel; they share the run's one worktree, and the orchestrator is told never to
let two of them edit the same files at once.

Everything happens on branch `shipyard/<run-id>/main`. Your working copy is never touched until
you press **Accept & merge** (refused if you have uncommitted changes or are on another branch).
A run starts from your last commit, so if the project folder has uncommitted changes Shipyard asks first:
**commit them** so the run includes them, or **start without them**.
(`shipyard run` asks the same; `--uncommitted commit|ignore` answers up front.)

**When it's done**, Shipyard commits the work and runs the project's `testCommand` (or one it detects: npm
typecheck/test, cargo test, pytest). If the tests fail, Shipyard hands the failure back to the orchestrator to fix,
up to 2 rounds; only then does the run fail with the end of their output.

**What the team learns.** At the end of each run the orchestrator looks at what went wrong or had to be found out
(a failing test, a fix, your correction in a follow-up, or an agent's `Lesson:` line) and keeps short rules, e.g.
"Run `npm run build` before `npm test` (tests load dist/)". Each rule is for one agent (the tester, the engineer…) or,
when several need it, for the whole team; each agent gets the team's rules and its own. The orchestrator sends changes
(add, remove), merges overlapping rules and drops ones that proved wrong; lists stay short (15 per agent, 30 for the
team, oldest out first). They're saved in Shipyard's data (`~/.agents-orchestrator/lessons/<project>.json`) right
away, so every later run gets them, merged or not, even runs already working side by side. Merging a run also writes
them into the project as skills (`.claude/skills/project-playbook/` for the team, `.claude/skills/lessons-<agent>/` per
agent) in a commit of their own; a project seen for the first time starts from those. The run page lists what a run
learned; the Team tab shows everything learned, a count on each agent's card, and removes any rule. **When it has a question** it can't answer by assumption, the run stops as **Needs you** with the question;
your answer (the message box) continues it.

**Tailored to the project.** Before a project's first run (and for agents added later), Shipyard reads the project
once and writes each agent a short brief: what it owns here, the exact commands that check its work, the rules it must
keep (e.g. "never run `prisma migrate reset`"). Each agent gets its brief in every run. The Team tab shows them, and
**Re-read the project** rewrites them after the project has changed. They're kept in
`~/.agents-orchestrator/briefs/<project>.json`.

**How-to guides.** When a run does a kind of change that will come up again (adding an endpoint, a migration), the
orchestrator writes down how it's done here: conventions, steps, how to check, common mistakes. A guide is a project
skill (`.claude/skills/<name>/SKILL.md`), so any agent doing that kind of change loads it; lessons about one kind of
change move into its guide. Guides are kept in Shipyard's data (`~/.agents-orchestrator/guides/<project>/`), placed in
each run's copy of the project while it works (never in its commits, so parallel runs can't clash on them) and
written into the project on merge. The Team tab lists them and removes any.

**Skills.** Any skill in the project's `.claude/skills/` is open to every agent there (by its description). The Team
tab's **Skills** section lists them (the ones Shipyard keeps itself are shown in their own sections), adds one from a
source (`owner/repo`, a git URL, a folder) or one you write, removes one, and sets which agents **start with** each:
the ones from an agent's own `skills:` line, plus any you give it for this project only (`agentSkills` in
`.orchestrator/config.yaml`; the agent's file is left alone). Added and removed skills are committed, since runs only
see committed files. When a general skill's advice conflicts with the project's own rules (an agent's brief, the
lessons, `CLAUDE.md`), agents are told the project's rules win.

**Stop** stops the orchestrator and its agents; **Resume** continues a failed, stopped or interrupted run in the same
orchestrator session. An agent stopped mid-step leaves half-done edits; before the run continues they are saved as a
patch in the run's `artifacts/leftovers/` and the branch goes back to its last commit.

## Chat with the assistant

Opening a project lands on its **Chat** tab (tabs: Chat | Board | Team | Settings).
The chat list is on the left (new chat, rename, delete); the newest chat is first and is titled from
its first message. Type a message and press **⌘↵** to send; **Stop** appears while the reply streams
and kills the process (partial text is kept, the chat stays usable). Tool activity such as
`Read: src/auth.ts` is shown collapsed inline. Cost is shown per message and per chat.

The built-in assistant runs as a Claude Code session in the project root with read-only tools (Read, Glob, Grep).
It is part of the app: it is not in your library, you cannot edit or disable it, and it works even when your
library is empty.
Each chat keeps its Claude session id and resumes it on every message, so the assistant remembers earlier
messages, also after restarting the app. Chats are stored in `<project>/.orchestrator/chats/<id>/`
(`meta.json`, `messages.jsonl`) and git-excluded like runs.

- **Questions** are answered from the code; nothing is started.
- **Changes** become a **proposal** card: editable prompt, an **Economy** checkbox
  (all agents on Haiku), and **Start** / **Dismiss**. Nothing starts and nothing costs money until you
  press Start. For a change to an existing run the assistant proposes a **follow-up** instead.
  To skip the confirmation, set `chatAutoStart: true` in `<project>/.orchestrator/config.yaml`
  (default `false`; also a toggle in Settings).
- A started proposal becomes a live **run card**: title, branch, agents working now with their latest action, and
  status colour. Clicking the card opens the run page; the run also appears on the Board.

The assistant reaches Shipyard through a minimal MCP endpoint, `POST /mcp` on `127.0.0.1` (local requests only,
403 otherwise), with exactly four tools: `list_runs`, `get_run`, `propose_run`, `propose_follow_up`.

### Chat model

Chat, the run orchestrator and Generate / Edit with AI share one model, resolved in this order: the project's `models.lead` in `config.yaml` > **Settings → Workspace defaults →
Chat model** (`chatModel` in `settings.json`: `opus`, `sonnet` or `haiku`) > `models.lead` in settings >
the default model > `sonnet`. A run's `modelOverride` (Economy) applies to its orchestrator and all its agents. Settings shows
which model chat will use.

## Follow-ups

Any run that has stopped (finished, failed, stopped, or waiting for an answer) can be continued with a message, on the
same branch and worktree: from the assistant in chat, or from the message box at the bottom of the run page. The
message goes to the same orchestrator session, so it remembers the whole run and decides itself what the message needs.
If that session is gone (Claude Code cleans up old sessions), a new one starts with the request and every message so far.
`merged` resets to false when the follow-up adds commits, so press **Accept & merge** again.

## Crew

The **Crew** item in the sidebar (its count is the agents working now) shows each working run in its own box: the
prompt, project, elapsed time and how many agents are working on the outside; inside, the orchestrator in the middle
and the agents it called around it, the working ones lit with what they are doing. With nothing working it shows the
latest run; the picker shows any run, and a run page's **Crew** button opens its crew.

## Customising agents

Definitions resolve in three layers. A later layer overrides an earlier one by name:

| Layer | Location | Scope |
|---|---|---|
| built-in | `library/` in this repo | defaults |
| global | `~/.agents-orchestrator/library/agents/` | all your projects |
| project | `<project>/.orchestrator/agents/` | that project only |

Edit them in the UI (**Library**, or a project's **Team** tab) or as files.

**Agent** = Markdown with frontmatter (the same shape as Claude Code subagents):

```markdown
---
name: data-engineer
description: Builds ETL jobs and SQL migrations.   # the orchestrator uses this to pick agents
group: Engineering                                  # optional: the group it is shown and listed under
model: sonnet                                       # opus | sonnet | haiku | full model id
tools: [Read, Glob, Grep, Write, Edit, Bash, Skill]
skills:                                             # optional: skills it uses, and where to get them
  dbt-helper: someone/dbt-skills                    # owner/repo, git URL or folder; no source = a personal skill
---
You are a data engineer. …
```

When a project has an agent whose skills it doesn't have yet, the **Team** tab says so and **Install** fetches and
commits them (the built-in designer uses `impeccable`).

Every agent added to a project is one the orchestrator can call.

**Groups.** Agents belong to groups, and the Library and a project's **Team** tab show them by group:

| Group | Built-in agents |
|---|---|
| Engineering | architect, engineer, frontend-engineer, backend-engineer, devops-engineer |
| Product & design | product-manager, designer, ux-writer |
| Quality | reviewer, tester, security-reviewer |
| Leadership | tech-lead, engineering-manager |
| C-level | ceo, cto, cfo, cmo |
| Marketing & growth | copywriter, seo-specialist, growth-marketer |

A new project starts with Engineering, Product & design and Quality. **Add a group** on the Team tab adds the rest of
a group in one click; **Add from library** picks single agents (or **Select group**). Leadership and C-level agents
advise: the orchestrator asks them when a task needs a decision on approach, scope, cost or direction, and they don't
change code. Your own agents join a group with `group:` in their file (or the Group field in the editor); without one
they show under **Other**.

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
sees, test command, per-agent model overrides (`lead` is the orchestrator and the chat), and which Claude Code
settings agents load.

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
| POST | `/projects/{id}/chats/{chatId}/proposals/{pid}/start` | start a proposal `{prompt?, modelOverride?, uncommitted?}` (409 if not pending; `DIRTY` if the project has uncommitted changes and `uncommitted` isn't `commit` or `ignore`) |
| POST | `/projects/{id}/chats/{chatId}/proposals/{pid}/dismiss` | dismiss a proposal |
| POST | `/runs/{id}/follow-up` | `{message}`: continue the run's orchestrator session; 409 while the run is working |
| GET / PATCH | `/projects/{id}/config` | raw config and `chatAutoStart` |
| POST | `/mcp?chat=<chatId>` | MCP JSON-RPC for chat sessions (local only) |

The WebSocket additionally carries `{type:"chat", chatId, projectId, event}` (events: `start`, `text`,
`tool`, `message`, `chat`, `done`).

## Verifying cheaply

Use Haiku to keep cost low: set **Settings → Workspace defaults → Chat model** to Haiku (or set `models: {lead: haiku}` in `<project>/.orchestrator/config.yaml`; that key is the
project's chat and orchestrator model), and tick **Economy** on proposals (or `shipyard run … --economy`) for runs.

1. **Question:** ask the assistant about the code; it answers with file references and no run appears.
2. **Change:** ask for a change; a proposal card appears; Start; the run page shows each agent the orchestrator
   calls, then its report; the run completes.
3. **Follow-up on a completed run:** send a message on its run page; the orchestrator continues in the same
   session, commits land on the same branch, `merged` resets.
4. **Follow-up on a failed run:** send a hint; it continues on the same branch and can complete.
5. **Persistence:** quit and reopen the app; chats and messages are there and the assistant remembers earlier ones.
6. **Parallel agents:** ask for a task with two independent parts; the Agents panel shows the agents the
   orchestrator runs side by side.
7. **Stop:** press Stop while a reply streams; the process dies and the next message works.
8. **Regression:** board, run page, stop/resume, merge, library and CLI behave as before.

Report which of these you actually ran, and say plainly which were not verified.

## Where things are stored

```
~/.agents-orchestrator/projects.json             registered projects
~/.agents-orchestrator/library/                  your global agents
~/.agents-orchestrator/worktrees/<project>/<run>/ the run's checkout (freed after merge)
<project>/.orchestrator/config.yaml              project settings (commit it if you like)
<project>/.orchestrator/runs/<run>/              run.json, events.jsonl, agents.json, artifacts/, logs/ (git-excluded)
<project>/.orchestrator/chats/<chat>/            meta.json, messages.jsonl (git-excluded)
```

## Safety notes

- The server binds to `127.0.0.1` only and has no auth. Don't expose it.
- Agents run with `--permission-mode acceptEdits`, limited to the tools in their definition,
  inside the run's worktree. Agents with `Bash` can run any shell command as you.
  For untrusted code, run the whole thing inside a container or VM.
- By default agents load only the project's Claude Code settings (`settingSources: project`),
  so your personal plugins and hooks don't run inside the run's agents.

## Development

```bash
cargo run -p shipyard-cli -- serve   # API + UI on :4317
npm run dev:web               # Vite on :5173 with hot reload, proxies /api and /ws
cargo clippy --workspace && npm run typecheck
```

`ORCH_HOME` relocates all data (useful for testing). `PORT` changes the port.
The most runs working at once is a Settings option (Workspace → Runs, 1–16, default 6). `ORCH_MAX_AGENTS`, when set, overrides it.

## Code map

| Path | What |
|---|---|
| `crates/crew/src/engine.rs` | runs: worktree, the orchestrator session, commit, test command, follow-ups, stop/resume, merge |
| `crates/crew/prompts/orchestrator.md` | the orchestrator's instructions |
| `crates/crew/src/claude.rs` | runs one `claude -p --output-format stream-json` session, with its subagents' events |
| `crates/crew/src/library.rs` | layered agent loading |
| `crates/crew/src/git.rs` | worktrees, commits, merges |
| `crates/crew/src/chat.rs`, `mcp.rs` | project chat sessions, proposals, and the MCP endpoint for the assistant |
| `crates/crew/src/api.rs` | REST API + WebSocket live feed + static UI (axum) |
| `crates/crew/src/types.rs` | data model; `web/src/types.ts` mirrors it for the UI |
| `crates/shipyard-cli/` | CLI (`shipyard`), including `shipyard serve` |
| `src-tauri/` | desktop app (Tauri) embedding the server |
| `web/src/pages/` | UI: board, project, run view, library editor |
| `library/` | built-in agents |
