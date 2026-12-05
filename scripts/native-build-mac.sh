#!/bin/bash
# Builds the native macOS Codiby Code.app bundle and .dmg with embedded Bun
# bridge sidecar, hardened runtime code signing, and optional notarization.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$REPO_ROOT"

VERSION="$(node -p "require('./package.json').version")"
ARCH="$(uname -m)"
if [ "$ARCH" = "arm64" ]; then
  ARCH_TAG="arm64"
else
  ARCH_TAG="x64"
fi

OUT_DIR="$REPO_ROOT/native-out/mac-$ARCH_TAG"
APP_DIR="$OUT_DIR/Codiby Code.app"
DMG_PATH="$REPO_ROOT/native-out/Codiby-Code-${VERSION}-${ARCH_TAG}.dmg"
ENTITLEMENTS="$REPO_ROOT/packages/native/build/entitlements.mac.plist"

echo "[native-build] version=$VERSION arch=$ARCH_TAG"

# 1. Build server + sidecar resources if not skipped
if [ "${SKIP_RESOURCES:-0}" != "1" ]; then
  bun run build-server
  bash "$REPO_ROOT/scripts/electron-bundle-resources.sh"
fi

# 2. Build Rust release binary
echo "[native-build] compiling packages/native (--release)"
(cd "$REPO_ROOT/packages/native" && cargo build --release)

# 3. Assemble .app bundle
echo "[native-build] assembling $APP_DIR"
rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources/scripts"

cp "$REPO_ROOT/packages/native/target/release/codiby" "$APP_DIR/Contents/MacOS/codiby"
chmod +x "$APP_DIR/Contents/MacOS/codiby"

sed "s/__VERSION__/$VERSION/g" "$REPO_ROOT/packages/native/build/Info.plist.template" > "$APP_DIR/Contents/Info.plist"
if [ -f "$REPO_ROOT/packages/desktop/build/icon.icns" ]; then
  cp "$REPO_ROOT/packages/desktop/build/icon.icns" "$APP_DIR/Contents/Resources/icon.icns"
fi

# Copy bundled sidecar resources (bun, server.js, rg, dist, swagger-ui-dist, codex-runtime)
if [ -d "$REPO_ROOT/electron-resources" ]; then
  cp -R "$REPO_ROOT/electron-resources/"* "$APP_DIR/Contents/Resources/"
fi
for helper in codiby native-install-update.sh; do
  if [ -f "$REPO_ROOT/scripts/$helper" ]; then
    cp "$REPO_ROOT/scripts/$helper" "$APP_DIR/Contents/Resources/scripts/$helper"
    chmod +x "$APP_DIR/Contents/Resources/scripts/$helper"
  fi
done

# 4. Sign bundle (Developer ID when CODESIGN_IDENTITY is set, ad-hoc otherwise)
SIGN_ID="${CODESIGN_IDENTITY:--}"
echo "[native-build] signing with identity: $SIGN_ID"
codesign --deep --force --options runtime --entitlements "$ENTITLEMENTS" --sign "$SIGN_ID" "$APP_DIR"

# 5. Create compressed DMG
echo "[native-build] creating $DMG_PATH"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
cp -R "$APP_DIR" "$STAGE/Codiby Code.app"
ln -s /Applications "$STAGE/Applications"
rm -f "$DMG_PATH"
hdiutil create -volname "Codiby Code" -srcfolder "$STAGE" -ov -format UDZO "$DMG_PATH"

# 6. Notarize + staple when Apple credentials are configured
if [ -n "${APPLE_ID:-}" ] && [ -n "${APPLE_APP_SPECIFIC_PASSWORD:-}" ] && [ -n "${APPLE_TEAM_ID:-}" ]; then
  echo "[native-build] submitting DMG for notarization"
  xcrun notarytool submit "$DMG_PATH" \
    --apple-id "$APPLE_ID" \
    --password "$APPLE_APP_SPECIFIC_PASSWORD" \
    --team-id "$APPLE_TEAM_ID" \
    --wait
  xcrun stapler staple "$DMG_PATH"
fi

echo "[native-build] done: $APP_DIR"
echo "[native-build] dmg:  $DMG_PATH"
