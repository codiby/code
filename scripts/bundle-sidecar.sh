#!/usr/bin/env bash
# Bundle the bridge sidecar the Rust app ships in Contents/Resources: the bun
# runtime, server.js, rg, swagger-ui-dist and the Codex runtime, into
# `native-out/sidecar/` (scripts/native-build-mac.sh copies them from there).
# Idempotent — re-run any time the bundled bun version or server source changes.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PROJECT_DIR="$(dirname "$SCRIPT_DIR")"
OUT_DIR="$PROJECT_DIR/native-out/sidecar"

mkdir -p "$OUT_DIR"

BUN_PATH=$(which bun 2>/dev/null || echo "$HOME/.bun/bin/bun")
if [ ! -x "$BUN_PATH" ]; then
  echo "Error: bun not found at $BUN_PATH" >&2
  echo "Install with: curl -fsSL https://bun.sh/install | bash" >&2
  exit 1
fi

# Inside `bun run`, `which bun` can resolve to a shim instead of the runtime
# (on Windows it is an 8 KB .bunx launcher that cannot run outside the project's
# node_modules). Ask the runtime for its own path so the real binary is copied.
BUN_PATH=$("$BUN_PATH" -e "process.stdout.write(process.execPath)")
if command -v cygpath >/dev/null 2>&1; then BUN_PATH=$(cygpath -u "$BUN_PATH"); fi

case "$(uname -s)" in
  Darwin*|Linux*) BUN_OUT="$OUT_DIR/bun" ;;
  MINGW*|MSYS*|CYGWIN*) BUN_OUT="$OUT_DIR/bun.exe" ;;
  *) BUN_OUT="$OUT_DIR/bun" ;;
esac

echo "-- Copying bun ($BUN_PATH) -> $BUN_OUT"
cp "$BUN_PATH" "$BUN_OUT"
chmod +x "$BUN_OUT"
BUN_SIZE=$(wc -c < "$BUN_OUT" | tr -d " ")
if [ "$BUN_SIZE" -lt 10000000 ]; then
  echo "Error: $BUN_OUT is only $BUN_SIZE bytes, which is a launcher shim, not the bun runtime." >&2
  exit 1
fi

SERVER_OUT="$OUT_DIR/server.js"
echo "-- Bundling server -> $SERVER_OUT"
cd "$PROJECT_DIR"
"$BUN_PATH" build ./packages/core/main.ts \
  --outfile "$SERVER_OUT" \
  --target bun \
  --minify >/dev/null

# `codiby --setup` (scripts/setup.ts) and remote hub CLI (scripts/cli.ts) for
# the installed app: ~/.local/bin/codiby has no repo next to it, so it runs these.
"$BUN_PATH" build ./scripts/setup.ts \
  --outfile "$OUT_DIR/setup.js" \
  --target bun \
  --minify >/dev/null
"$BUN_PATH" build ./scripts/cli.ts \
  --outfile "$OUT_DIR/cli.js" \
  --target bun \
  --minify >/dev/null

# Direct WebRTC channels (packages/core/link/p2p.ts) load node-datachannel's
# prebuilt binary at runtime from node_modules next to server.js.
rm -rf "$OUT_DIR/node_modules/@node-datachannel"
if [ -d "$PROJECT_DIR/node_modules/@node-datachannel" ]; then
  mkdir -p "$OUT_DIR/node_modules"
  cp -R "$PROJECT_DIR/node_modules/@node-datachannel" "$OUT_DIR/node_modules/"
fi

"$BUN_PATH" run scripts/bundle-codex.ts "$OUT_DIR"

# Copy the per-platform ripgrep binary from @vscode/ripgrep so the packaged
# app ships its own `rg` (the bridge resolves it via CODIBY_RG_PATH).
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) RG_PKG="ripgrep-darwin-arm64"; RG_BIN="rg" ;;
  Darwin-x86_64) RG_PKG="ripgrep-darwin-x64"; RG_BIN="rg" ;;
  Linux-x86_64) RG_PKG="ripgrep-linux-x64"; RG_BIN="rg" ;;
  Linux-aarch64) RG_PKG="ripgrep-linux-arm64"; RG_BIN="rg" ;;
  MINGW*|MSYS*|CYGWIN*) RG_PKG="ripgrep-win32-x64"; RG_BIN="rg.exe" ;;
  *) RG_PKG=""; RG_BIN="" ;;
esac
# `@vscode/ripgrep` is a dependency of packages/core, so under bun workspaces
# the hoisted copy lives there and not at the project root. Ask bun where the
# per-platform package actually resolved instead of guessing a path: guessing
# is what made this step skip silently after the move to workspaces, shipping
# a stale `rg` in every build since.
RG_SRC=""
if [ -n "$RG_PKG" ]; then
  for candidate in \
    "$PROJECT_DIR/node_modules/@vscode/$RG_PKG/bin/$RG_BIN" \
    "$PROJECT_DIR/packages/core/node_modules/@vscode/$RG_PKG/bin/$RG_BIN" \
    "$PROJECT_DIR/node_modules/.bun/@vscode+$RG_PKG@"*"/node_modules/@vscode/$RG_PKG/bin/$RG_BIN"; do
    if [ -x "$candidate" ]; then RG_SRC="$candidate"; break; fi
  done
fi
if [ -n "$RG_SRC" ]; then
  case "$(uname -s)" in
    MINGW*|MSYS*|CYGWIN*) RG_OUT="$OUT_DIR/rg.exe" ;;
    *) RG_OUT="$OUT_DIR/rg" ;;
  esac
  echo "-- Copying rg ($RG_SRC) -> $RG_OUT"
  cp "$RG_SRC" "$RG_OUT"
  chmod +x "$RG_OUT"
else
  # Hard failure: without `rg` the packaged app boots with a search handler that
  # silently falls back to whatever is on PATH, or to nothing at all.
  echo "Error: no @vscode/ripgrep binary found for $(uname -s)-$(uname -m)." >&2
  echo "Run 'bun install' and check that @vscode/$RG_PKG resolved." >&2
  exit 1
fi

# Swagger UI static assets — the bundled `server.js` ships no node_modules, so
# copy swagger-ui-dist into resources. The bridge resolves it via
# CODIBY_SWAGGER_DIST (set by electron/bridge_server.ts), the same pattern as rg.
SWAGGER_SRC="$PROJECT_DIR/node_modules/swagger-ui-dist"
SWAGGER_OUT="$OUT_DIR/swagger-ui-dist"
if [ -f "$SWAGGER_SRC/swagger-ui-bundle.js" ]; then
  echo "-- Copying swagger-ui-dist -> $SWAGGER_OUT"
  rm -rf "$SWAGGER_OUT"
  mkdir -p "$SWAGGER_OUT"
  # Only the runtime assets the docs server serves — skip source maps / TS defs.
  for f in swagger-ui-bundle.js swagger-ui-standalone-preset.js swagger-ui.css \
           favicon-16x16.png favicon-32x32.png oauth2-redirect.html; do
    [ -f "$SWAGGER_SRC/$f" ] && cp "$SWAGGER_SRC/$f" "$SWAGGER_OUT/"
  done
else
  echo "-- Skipping swagger-ui-dist copy (not installed)" >&2
fi

echo "-- Done"
ls -lh "$BUN_OUT" "$SERVER_OUT" "$OUT_DIR/rg" 2>/dev/null || true
