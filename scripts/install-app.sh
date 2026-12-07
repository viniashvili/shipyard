#!/bin/sh
# Rebuild Shipyard.app from source and install it into /Applications (then relaunch it).
set -e
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"

npx tauri build --bundles app
APP=target/release/bundle/macos/Shipyard.app

# Quit the running app first; its in-progress runs become "interrupted" and can be resumed.
if pgrep -f "Shipyard.app/Contents/MacOS/shipyard-desktop" >/dev/null; then
  osascript -e 'quit app "Shipyard"' || true
  sleep 2
fi
rm -rf /Applications/Shipyard.app
ditto "$APP" /Applications/Shipyard.app
open /Applications/Shipyard.app
echo "Installed and relaunched /Applications/Shipyard.app"
