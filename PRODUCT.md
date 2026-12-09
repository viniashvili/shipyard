# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Design Stance
Code-first: the UI is a native GPUI app written in Rust, with no image-generation or mockup build path.

## Users
Solo developers and small teams who already use the Claude Code CLI and want to delegate whole changes to a crew of AI agents on their own machine. They work in a git repository, describe a change in plain language, then review the result and press Accept & merge. Solo developers on their own projects and small teams sharing a repository are both first-class; the UI stays single-user and local.

## Product Purpose
Shipyard turns a request into checked code. One orchestrator per run staffs the task with the project's agents (spec, build, review, test, advisers when a decision is needed), in parallel where it can, in the run's own git branch and worktree. Shipyard then commits the work and runs the project's tests, sending failures back. The team gets better at each project over time: agents are tailored to it, and lessons and how-to guides from real runs are kept and reused. Success is a change the user can trust without re-reading every line.

## Positioning
A team with an orchestrator, not a single prompt or a chat agent, and no pipelines to define. Every run is isolated on its own branch and worktree, the working copy is untouched until Accept & merge, the tests are run by Shipyard itself, and it runs locally on the user's existing Claude Code login.

## Operating Context
- Native desktop app (GPUI; macOS 11+, experimental Linux) plus a CLI (`shipyard`) sharing data in `~/.agents-orchestrator`; the app runs the local server in-process, the CLI's server listens on port 4317. The UI is in `crates/shipyard-ui`.
- Open source under the MIT licence for now, with no commercial or hosted plan; positioning and copy never imply one.
- Server binds to 127.0.0.1 with no auth; single user.
- Main surfaces: project Chat (assistant proposes runs), Board (runs by state), Run page (the orchestrator's sessions and agent calls, report, diff, what was learned, follow-ups), Crew (working runs; the orchestrator and its agents as a live star), Library (agents by group), the project's Team tab (its agents, briefs, how-to guides, lessons), Settings, command palette.
- Long-running, streaming, cost-bearing work: users watch runs for minutes to hours and need live status, cost and clear "needs you" states.
- Agents are Markdown in the Claude Code subagent format, in groups; layered built-in, global, project.

## Capabilities and Constraints
- Terminology: run, orchestrator, agent, group, crew, follow-up, Needs you, Ready to merge, Accept & merge, lessons, brief, how-to guide, Economy (all agents on Haiku).
- Cost is shown per message, chat and run; nothing starts or costs money until the user presses Start.
- UI is GPUI with design tokens in `crates/shipyard-ui/src/theme.rs`, Inter and JetBrains Mono, lucide icons; there is a dark appearance and an appearance setting.

## Brand Commitments
The nautical/shipbuilding theme lives in the name "Shipyard", the logo and "crew"; the UI otherwise uses plain words (Working, Needs you, Ready to merge, Accept & merge). The pixel-art ship logo/favicon (`crates/shipyard-ui/src/components/logo.rs`, `crates/shipyard-ui/packaging/`) in light greys with green and cyan accents is binding. Status colour (green/cyan) carries meaning on run cards.

Atmosphere: modern and minimalist, kept exactly as it is. No change may move the look away from that.

## Evidence on Hand
Real screenshots in `docs/screenshots/` (board, run, crew, team). No testimonials, customers or benchmarks exist; do not invent any.

## Product Principles
1. Proof over promise: "done" means the tests passed and the work was checked.
2. The user stays in control: nothing starts, merges or spends without an explicit press.
3. Status first: what is running, what needs me, what it cost, readable at a glance.
4. Dense and calm: a long-session work tool, not a marketing surface.
5. Local and transparent: show the real agents, calls, files and branches.

## Accessibility & Inclusion
Target WCAG 2.x AA, using the contrast figures documented in `crates/shipyard-ui/src/theme.rs`, plus full keyboard use of every feature (⌘↵ send, command palette, visible focus ring). Status must not rely on colour alone.
