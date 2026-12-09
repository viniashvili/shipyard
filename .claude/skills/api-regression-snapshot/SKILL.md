---
name: api-regression-snapshot
description: "Compare HTTP API responses before and after a backend refactor using the scratch server."
---
<!-- Kept by Shipyard from real runs; edit freely. -->

1. Build the baseline from the unchanged code: `git archive HEAD | tar -x -C <scratch>/base`, then `cargo build -p shipyard-cli` there (own CARGO_TARGET_DIR).
2. Run `scripts/api-snapshot.sh <base-binary> <scratch>/snap-base`. The script uses ORCH_HOME=$(mktemp -d) and port 4399 (check `lsof -i :4399` first; never 4317).
3. After changes: build the current tree, find the binary with `cargo metadata` (target dir is redirected), run the script into snap-new.
4. `diff -r snap-base snap-new`. Built-in agent `path` fields differ by binary location; anything else is a regression.
5. Also run `cargo test -p crew`, `cargo clippy -p crew -p shipyard-cli -p shipyard-ui --all-targets -- -D warnings`, `cargo fmt --check`.
Output is normalised (ids, timestamps, temp paths) and includes status codes for 22 error cases.
