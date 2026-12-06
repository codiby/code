#!/bin/bash
# Detached self-replace for the native macOS Codiby Code.app:
#   1. quits the running /Applications/Codiby Code.app,
#   2. swaps in native-out/mac-<arch>/Codiby Code.app,
#   3. clears quarantine and relaunches.
set -u
LOG=/tmp/codiby-native-replace.log

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
INSTALLED_APP="/Applications/Codiby Code.app"
PROC_PATTERN="Codiby Code.app/Contents/MacOS/codiby"
SIDECAR_PATTERN="Codiby Code.app/Contents/Resources/server.js"

ARCH="$(uname -m)"
if [ "$ARCH" = "arm64" ]; then
  NEW_APP="$REPO_ROOT/native-out/mac-arm64/Codiby Code.app"
else
  NEW_APP="$REPO_ROOT/native-out/mac-x64/Codiby Code.app"
fi

{
  echo "============================================================"
  echo "[$(date '+%Y-%m-%d %H:%M:%S')] native-replace-app.sh starting (pid=$$)"
  if [ ! -d "$NEW_APP" ]; then
    echo "[FAIL] bundle not found: $NEW_APP — run scripts/native-build-mac.sh first"
    exit 1
  fi
  sleep 2
  osascript -e 'tell application "Codiby Code" to quit' 2>/dev/null || true
  for i in $(seq 1 24); do
    if ! pgrep -f "$PROC_PATTERN" >/dev/null; then break; fi
    sleep 0.5
  done
  pgrep -f "$PROC_PATTERN" >/dev/null && pkill -TERM -f "$PROC_PATTERN" && sleep 2 || true
  pgrep -f "$PROC_PATTERN" >/dev/null && pkill -KILL -f "$PROC_PATTERN" && sleep 1 || true
  pkill -KILL -f "$SIDECAR_PATTERN" 2>/dev/null || true

  rm -rf "$INSTALLED_APP"
  cp -R "$NEW_APP" "$INSTALLED_APP"
  xattr -cr "$INSTALLED_APP" 2>/dev/null || true
  open "$INSTALLED_APP"
  echo "[$(date '+%Y-%m-%d %H:%M:%S')] native-replace-app.sh done"
} >>"$LOG" 2>&1
