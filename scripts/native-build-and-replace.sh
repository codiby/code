#!/bin/bash
# One shot for the Rust app: build the .app (frontend, bridge sidecar, release
# binary — no DMG) and swap it into /Applications, then relaunch it.
#
#   bun run native:build:replace
#
# The swap runs detached (scripts/native-replace-app.sh, orphaned to PID 1):
# it quits the running app, and with it any agent session hosted there, so it
# must not depend on the shell that started it. Progress of the swap:
# /tmp/codiby-native-replace.log.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$REPO_ROOT"

# A worktree has no node_modules of its own: borrow the main checkout's (same
# lockfile) instead of installing a second copy.
if [ ! -e node_modules ]; then
  COMMON="$(cd "$(git rev-parse --git-common-dir)/.." && pwd)"
  if [ "$COMMON" != "$REPO_ROOT" ] && [ -d "$COMMON/node_modules" ]; then
    echo "[native] linking node_modules from $COMMON"
    ln -s "$COMMON/node_modules" node_modules
  else
    echo "[native] no node_modules — run: bun install --frozen-lockfile" >&2
    exit 1
  fi
fi

SKIP_DMG=1 bash "$SCRIPT_DIR/native-build-mac.sh"

echo "[native] replacing /Applications/Codiby Code.app (detached; log: /tmp/codiby-native-replace.log)"
nohup bash "$SCRIPT_DIR/native-replace-app.sh" </dev/null >/tmp/codiby-native-replace-bootstrap.log 2>&1 &
disown
