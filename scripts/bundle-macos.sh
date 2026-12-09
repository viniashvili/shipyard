#!/bin/sh
# Build target/release/bundle/Shipyard.app from this checkout (cargo build --release -p shipyard-ui -p shipyard-cli).
# Extra cargo flags go through CARGO_FLAGS, e.g. CARGO_FLAGS="--no-default-features" on a machine with the Xcode
# Metal toolchain (the default feature compiles shaders at runtime instead).
set -e
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"

# shellcheck disable=SC2086
cargo build --release -p shipyard-ui -p shipyard-cli $CARGO_FLAGS
TARGET=$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
APP="$TARGET/release/bundle/Shipyard.app"

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$TARGET/release/shipyard-app" "$APP/Contents/MacOS/shipyard-app"
cp "$TARGET/release/shipyard" "$APP/Contents/MacOS/shipyard"
cp -R library "$APP/Contents/Resources/library"
cp crates/shipyard-ui/packaging/icon.icns "$APP/Contents/Resources/icon.icns"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Shipyard</string>
  <key>CFBundleDisplayName</key><string>Shipyard</string>
  <key>CFBundleIdentifier</key><string>com.shipyard.app</string>
  <key>CFBundleExecutable</key><string>shipyard-app</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
# Ad-hoc signature: Apple Silicon refuses to run unsigned code.
codesign --force --deep --sign - "$APP" >/dev/null
echo "$APP"
