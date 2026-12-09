---
name: project-playbook
description: Lessons learned in this project from earlier work: commands, conventions and pitfalls. Read before changing this project.
---
# Project playbook

Kept by Shipyard's orchestrator from real runs: each rule came from something that went wrong or had to be found out. Edit freely.

- Check the throwaway-server port is free before `serve` (`lsof -i :4399`); if it's taken, use another port, or curl silently hits the other process's data
- The UI is GPUI (`crates/shipyard-ui`), no web/npm/Tauri: it has no native prompt/confirm, use `Modal`/`confirm_dialog` from `components/modal.rs`; the gate is `cargo test -p crew -p shipyard-ui`
- Call the designer (spec first, short) before any new user-facing UI, then the frontend-engineer builds from it
- The Library skills tab is `Route::Library { tab: Some("skills") }` (`/library?tab=skills`); `/library/skills` is not a route
- Global skills are stored at `$ORCH_HOME/library/skills/<name>/`; files placed in a run worktree can't be hidden via `.git/info/exclude` (shared by all worktrees), so the engine tracks and removes them before commit (`placed` / `take_guides_out`)
- rustfmt needs `--edition 2024` (let-chains); if missing run `rustup component add rustfmt`, then `cargo fmt` works workspace-wide (rustfmt not installed by default)
- Cargo target dir is `~/.agents-orchestrator/cache/<project>/cargo-target`, not ./target; find the binary with `cargo metadata`
- Refactor API check: `scripts/api-snapshot.sh <binary> <outdir>` then `diff -r` against a baseline built from `git archive HEAD` in a scratch dir (built-in agent `path` values differ by binary location; ignore them)
- macOS BSD sed -i rejects multi-expression edits; use python for scripted edits
- Rust tests must not read the real ~/.agents-orchestrator: `load_agents(None)` and other library loaders merge the machine's global library, so tests of builtin content should read `builtin_library()` files directly or set ORCH_HOME to a temp dir (otherwise they fail on machines with a customised global library)
