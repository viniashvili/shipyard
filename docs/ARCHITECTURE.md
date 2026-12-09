# Architecture

Cargo workspace: `crates/crew` (core lib), `crates/shipyard-cli` (CLI binary), `crates/shipyard-ui` (GPUI desktop app: lib `shipyard_ui`, bin `shipyard-app`; it runs the crew server in-process on a free port and talks to it over HTTP/WS; design tokens in `src/theme.rs`).
Gate: `cargo fmt --check`, `cargo clippy -p crew -p shipyard-cli -p shipyard-ui --all-targets -- -D warnings`, `cargo test -p crew -p shipyard-ui`.

## crates/crew/src
- `error.rs`: one `Error` (NotFound/Conflict/Forbidden/Invalid/Coded/Other) with the HTTP mapping; `coded()` for machine codes.
- `fsutil.rs` (atomic write, json/text, copy, `asyncfs`), `proc.rs` (subprocess + git helpers), `frontmatter.rs` (SKILL/agent frontmatter, config YAML), `paths.rs`.
- `claude.rs`: the only place that spawns `claude` (`claude_command`; guarded by a test). `git.rs`: worktree git ops.
- `engine/`: run loop (`runs`), worktrees and merge (`worktree`), checks and tool guards (`guards`), prompts, events.
- `chat/`: `ChatManager`, turns, streaming parse, compaction, proposals, storage.
- `skills/`: shared source/preview/copy core (`mod`), `project` (.claude/skills), `global` ($ORCH_HOME/library/skills), `setup` (guided setup).
- `generate.rs` (AI-drafted agents/skills), `guides.rs` (orchestrator-kept how-to guides).
- `library/`: agents (`agents`), config and enable toggles (`config`), `catalog`.
- `api/`: `router()` and shared helpers in `mod.rs`, one file per resource (projects, agents, skills, library, runs, chats, settings, connections, system).
- `server.rs` (API server only; `start_on_free_port` for the app), `mcp.rs`, `store.rs` (run records), `projects.rs`, `settings.rs`, `groups.rs`, `lessons.rs`, `briefs.rs`, `checks.rs`, `connections.rs`, `export.rs`, `models.rs`, `system_agents.rs`, `types.rs`, `platform.rs`.

## Rules
- Handlers return `Result<_, Error>`; blocking fs/git goes through `blocking`/`asyncfs`.
- Every `claude` spawn goes through `claude::claude_command`; git through `proc`/`git`.
- On-disk formats and HTTP JSON shapes are stable; engine drives git worktrees, never the user's checkout.
