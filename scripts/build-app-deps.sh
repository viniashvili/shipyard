#!/bin/sh
# Run by `tauri build` before bundling: builds the UI and the `shipyard` CLI that ships inside the app.
set -e
cd "$(dirname "$0")/.."
npm run build
cargo build --release -p shipyard-cli
TRIPLE=${TAURI_ENV_TARGET_TRIPLE:-${CARGO_BUILD_TARGET:-$(rustc -vV | sed -n 's/^host: //p')}}
mkdir -p src-tauri/binaries
cp target/release/shipyard "src-tauri/binaries/shipyard-$TRIPLE"
