#!/bin/sh
# Build Shipyard from this checkout and install it: .deb on Debian/Ubuntu, makepkg on Arch/Omarchy, AppImage elsewhere.
set -e
if [ "$(uname -s)" != "Linux" ]; then
  echo "install-app-linux.sh only runs on Linux (use scripts/install-app.sh on macOS)." >&2
  exit 1
fi
cd "$(dirname "$0")/.."

ID=""; ID_LIKE=""
[ -r /etc/os-release ] && . /etc/os-release
FAMILY=" $ID $ID_LIKE "

[ -d node_modules ] || npm ci

case "$FAMILY" in
  *" debian "*|*" ubuntu "*)
    npx tauri build --bundles deb
    sudo apt install -y ./target/release/bundle/deb/*.deb
    ;;
  *" arch "*|*" omarchy "*|*" endeavouros "*|*" manjaro "*)
    cd packaging/arch
    makepkg -si
    ;;
  *)
    npx tauri build --bundles appimage
    mkdir -p "$HOME/.local/bin"
    cp target/release/bundle/appimage/*.AppImage "$HOME/.local/bin/Shipyard.AppImage"
    chmod +x "$HOME/.local/bin/Shipyard.AppImage"
    echo "Installed ~/.local/bin/Shipyard.AppImage"
    ;;
esac
