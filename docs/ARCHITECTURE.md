# Architecture

Cargo workspace: `crates/crew` (core lib), `crates/shipyard-cli` (CLI binary), `src-tauri` (desktop shell), `web/` (React UI).
Gate: `cargo test -p crew && npm run typecheck`; `cargo clippy -p crew -p shipyard-cli --all-targets` is warning-free.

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
- `server.rs` (serve + static UI), `mcp.rs`, `store.rs` (run records), `projects.rs`, `settings.rs`, `groups.rs`, `lessons.rs`, `briefs.rs`, `checks.rs`, `connections.rs`, `export.rs`, `models.rs`, `system_agents.rs`, `types.rs`, `platform.rs`.

## Rules
- Handlers return `Result<_, Error>`; blocking fs/git goes through `blocking`/`asyncfs`.
- Every `claude` spawn goes through `claude::claude_command`; git through `proc`/`git`.
- On-disk formats and HTTP JSON shapes are stable; engine drives git worktrees, never the user's checkout.
