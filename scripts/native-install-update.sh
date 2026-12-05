#!/bin/bash
# Privileged auto-update installer for the native macOS Codiby Code.app.
set -u

DMG="${1:?usage: native-install-update.sh <dmg-path>}"
APP="/Applications/Codiby Code.app"
LOG=/tmp/codiby-native-update.log

PROC_PATTERN="Codiby Code.app/Contents/MacOS/codiby"
ELECTRON_PATTERN="Codiby Code.app/Contents/MacOS/Codiby Code"
SIDECAR_PATTERN="Codiby Code.app/Contents/Resources/server.js"

CONSOLE_USER="$(stat -f%Su /dev/console 2>/dev/null)"
CONSOLE_UID="$(id -u "$CONSOLE_USER" 2>/dev/null)"

asuser() {
  if [ -n "${CONSOLE_UID:-}" ]; then
    launchctl asuser "$CONSOLE_UID" "$@"
  else
    "$@"
  fi
}

{
  echo "============================================================"
  echo "[$(date '+%Y-%m-%d %H:%M:%S')] native-install-update.sh starting (pid=$$)"
  if [ ! -f "$DMG" ]; then
    echo "[FAIL] dmg not found: $DMG"
    exit 1
  fi

  asuser osascript -e 'tell application "Codiby Code" to quit' 2>/dev/null || true
  for i in $(seq 1 24); do
    if ! pgrep -f "$PROC_PATTERN" >/dev/null && ! pgrep -f "$ELECTRON_PATTERN" >/dev/null; then
      break
    fi
    sleep 0.5
  done
  pkill -TERM -f "$PROC_PATTERN" 2>/dev/null || true
  pkill -TERM -f "$ELECTRON_PATTERN" 2>/dev/null || true
  sleep 1
  pkill -KILL -f "$PROC_PATTERN" 2>/dev/null || true
  pkill -KILL -f "$ELECTRON_PATTERN" 2>/dev/null || true
  pkill -KILL -f "$SIDECAR_PATTERN" 2>/dev/null || true

  MOUNT_OUT="$(hdiutil attach "$DMG" -nobrowse -noautoopen 2>/dev/null)"
  MNT="$(echo "$MOUNT_OUT" | grep -o '/Volumes/.*' | head -n 1)"
  if [ -z "$MNT" ] || [ ! -d "$MNT" ]; then
    echo "[FAIL] could not mount dmg"
    exit 1
  fi
  SRC="$(ls -d "$MNT"/*.app 2>/dev/null | head -n 1)"
  if [ -z "$SRC" ]; then
    hdiutil detach "$MNT" -quiet 2>/dev/null || true
    exit 1
  fi

  rm -rf "$APP"
  cp -R "$SRC" "$APP"
  xattr -cr "$APP" 2>/dev/null || true
  if [ -n "${CONSOLE_USER:-}" ]; then
    chown -R "$CONSOLE_USER" "$APP" 2>/dev/null || true
  fi
  hdiutil detach "$MNT" -quiet 2>/dev/null || true
  rm -f "$DMG" 2>/dev/null || true

  asuser open "$APP"
  echo "[$(date '+%Y-%m-%d %H:%M:%S')] native-install-update.sh done"
} >>"$LOG" 2>&1
