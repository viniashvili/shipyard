---
name: lessons-frontend-engineer
description: What the frontend-engineer agent learned about this project in earlier work: commands, conventions and pitfalls. Read before working on this project as the frontend-engineer.
---
# Lessons for the frontend-engineer

Kept by Shipyard's orchestrator from real runs: each rule came from something that went wrong or had to be found out. Edit freely.

- The UI is GPUI in `crates/shipyard-ui` (no React, npm or webview); check with `cargo test -p crew -p shipyard-ui` and `cargo clippy -p shipyard-ui --all-targets -- -D warnings`
- Colours, spacing and fonts come from `Theme::get(cx)` (`src/theme.rs`); status colours are the `st_*` fields and `status_color`, reuse them instead of literals
- Navigate in-app with `route::navigate(path, cx)`; use `external_href` (`native.rs`) for links that open the browser
- Confirmations go through `Action::confirm` or `confirm_dialog` (in-app dialogs), never a native prompt
- Adding an icon: put the lucide SVG in `assets/icons` and rerun `assets/gen_embedded.py` (a test checks it)
