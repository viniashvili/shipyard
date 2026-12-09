#!/bin/sh
# Build Shipyard from this checkout and install it: makepkg on Arch/Omarchy, ~/.local elsewhere.
set -e
if [ "$(uname -s)" != "Linux" ]; then
  echo "install-app-linux.sh only runs on Linux (use scripts/install-app.sh on macOS)." >&2
  exit 1
fi
cd "$(dirname "$0")/.."

ID=""; ID_LIKE=""
[ -r /etc/os-release ] && . /etc/os-release
FAMILY=" $ID $ID_LIKE "

case "$FAMILY" in
  *" arch "*|*" omarchy "*|*" endeavouros "*|*" manjaro "*)
    cd packaging/arch
    makepkg -si
    ;;
  *)
    # Needs the GPUI build packages (see README): a C toolchain, pkg-config, libxkbcommon, wayland, xcb, vulkan, fontconfig, openssl.
    export PATH="$HOME/.cargo/bin:$PATH"
    cargo build --release -p shipyard-ui -p shipyard-cli
    TARGET=$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
    PREFIX="$HOME/.local"
    install -Dm755 "$TARGET/release/shipyard-app" "$PREFIX/lib/Shipyard/shipyard-app"
    install -Dm755 "$TARGET/release/shipyard" "$PREFIX/lib/Shipyard/shipyard"
    rm -rf "$PREFIX/lib/Shipyard/library"
    cp -r library "$PREFIX/lib/Shipyard/library"
    mkdir -p "$PREFIX/bin"
    ln -sf "$PREFIX/lib/Shipyard/shipyard-app" "$PREFIX/bin/shipyard-app"
    ln -sf "$PREFIX/lib/Shipyard/shipyard" "$PREFIX/bin/shipyard"
    for s in 32 128 256 512; do
      install -Dm644 "crates/shipyard-ui/packaging/${s}x${s}.png" "$PREFIX/share/icons/hicolor/${s}x${s}/apps/shipyard-app.png"
    done
    install -Dm644 packaging/arch/shipyard.desktop "$PREFIX/share/applications/shipyard.desktop"
    echo "Installed to $PREFIX (make sure $PREFIX/bin is on PATH)"
    ;;
esac
