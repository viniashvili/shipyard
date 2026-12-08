# Product

<!-- impeccable:product-schema 1 -->

## Open questions

Drafted without access to the owner; every fact below is inferred from README.md, SPEC.md, docs/guide.md and the code. Answer by number (see setup.md), then delete this section.

1. Who is the primary user: solo developers on their own projects, small teams, or both? (Drafted: solo developers/tech leads.)
2. Is Shipyard open-source only, or is there a commercial/hosted plan that affects positioning? (Drafted: MIT open source, local-only.)
3. Brand voice and name commitments (the "shipyard" nautical metaphor: slipway, launch, pixel-art ship logo). Binding, or only incidental?
4. Any accessibility standard required (e.g. WCAG AA), or keyboard-first as a goal?
5. Anything the UI must never do or look like (anti-references)?
6. Image generation build path (`buildPath`) was not recorded: no one could be asked, and the UI is an app (code-first anyway).

## Platform

web

## Users
Developers who already use the Claude Code CLI and want to delegate whole changes to a crew of AI agents on their own machine. They work in a git repository, hand over a plain-language request, then review the result: approve specs and plans at gates, confirm or waive acceptance criteria, and press Launch to merge. (Inferred; see open question 1.)

## Product Purpose
Shipyard turns a request into verified code: triage, spec with acceptance criteria, design, architecture, parallel builds in git worktrees, integration, review and tester verification, ending on a git branch the user launches. Success is a change the user can trust without re-reading every line, because each criterion has evidence.

## Positioning
A role-based pipeline with explicit acceptance criteria and proof, not a single prompt or a chat agent. Every run is isolated on its own branch and worktrees, the working copy is untouched until Launch, and it runs locally on the user's existing Claude Code login.

## Operating Context
- Native desktop app (Tauri; macOS 11+, experimental Linux) plus a CLI (`shipyard`) sharing one local server on port 4317 and data in `~/.agents-orchestrator`. The React UI in `web/` is rendered in the Tauri WebView or a browser.
- Server binds to 127.0.0.1 with no auth; single user.
- Main surfaces: project Chat (assistant proposes runs), Board (runs by state), Run page (pipeline, agent calls, criteria, diffs, approval gates), Agents, Workflows/Library, Skills, Settings, command palette.
- Long-running, streaming, cost-bearing work: users watch runs for minutes to hours and need live status, cost and clear "needs you" states.
- Agents are Markdown, workflows are YAML, in the Claude Code subagent format; layered built-in, global, project.

## Capabilities and Constraints
- Terminology: run, stage, task, workflow, agent, acceptance criterion (AC-n), gate, Launch, follow-up, Board, slipway (running), Economy (all agents on Haiku).
- Criteria states: passed, failed, needs-review, confirmed, waived.
- Cost is shown per message, chat and run; nothing starts or costs money until the user presses Start.
- UI is React 19 + Vite + plain CSS (`web/src/styles.css`), Inter and JetBrains Mono, lucide icons; there is a dark appearance and an appearance setting.

## Brand Commitments
Name "Shipyard" with a nautical/shipbuilding vocabulary (slipway, launch). Pixel-art ship logo/favicon (`web/src/Logo.tsx`, `web/index.html`) in light greys with green and cyan accents. Status colour (green/cyan) carries meaning on run cards. Whether these are binding is open question 3.

## Evidence on Hand
Real screenshots in `docs/screenshots/` (board, run, library). No testimonials, customers or benchmarks exist; do not invent any.

## Product Principles
1. Proof over promise: every claim of "done" shows its evidence.
2. The user stays in control: nothing starts, merges or spends without an explicit press.
3. Status first: what is running, what needs me, what it cost, readable at a glance.
4. Dense and calm: a long-session work tool, not a marketing surface.
5. Local and transparent: show the real agents, calls, files and branches.

## Accessibility & Inclusion
No explicit standard recorded (open question 4). Keyboard use is already a priority (⌘↵ send, command palette); status must not rely on colour alone.
