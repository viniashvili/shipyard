#!/bin/sh
# Run by `tauri build` before bundling: builds the UI and the `shipyard` CLI that ships inside the app.
set -e
cd "$(dirname "$0")/.."
npm run build
cargo build --release -p shipyard-cli
TRIPLE=$(rustc -vV | sed -n 's/^host: //p')
cp target/release/shipyard "src-tauri/binaries/shipyard-$TRIPLE"
