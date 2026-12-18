#!/bin/bash
# Install or update the Codiby Code bridge server as a per-user system service.
#
#   macOS          launchd LaunchAgent   (~/Library/LaunchAgents/com.codiby.code.server.plist)
#   Linux / WSL    systemd user unit     (~/.config/systemd/user/codiby-code.service)
#
# All runtime data lives under $HOME/.codiby/: bundled server.js, pinned bun
# binary, Codex runtime, logs, and the port-discovery file
# consumed by the desktop app. Interactive PTYs use Bun.Terminal (Bun >= 1.3.5)
# directly — no Node helper, no node-pty.
#
# The service runs as the current user, on the host, so agents see the same
# home, CLIs (claude, codex, git, gh, ssh) and credentials as your shell.
#
# Safe to re-run: an existing install is updated in place and restarted.
#
# Before building, it runs the setup (scripts/setup.ts: role, agents, hub
# link) on a first install or when given setup flags; afterwards it checks
# the bridge's health and hub link. Any setup flag is passed through, e.g.
#
#   ./scripts/install.sh --yes --role host --providers claude,codex \
#       --hub https://hub.example.com --code ABCD-EFGH
#
#   --skip-setup     never run the setup (an update of an existing install)
#
# Environment:
#   CLAUDE_UI_PORT   port to listen on (default 3111)
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PROJECT_DIR="$(dirname "$SCRIPT_DIR")"

SERVICE_DIR="$HOME/.codiby"
LOG_DIR="$SERVICE_DIR/logs"
PORT_FILE="$SERVICE_DIR/server.port"
PORT="${CLAUDE_UI_PORT:-3111}"

case "$(uname -s)" in
    Darwin) PLATFORM=macos ;;
    Linux)  PLATFORM=linux ;;
    *)
        echo "Error: unsupported platform $(uname -s). Supported: macOS, Linux, WSL." >&2
        exit 1
        ;;
esac

is_wsl() { grep -qi microsoft /proc/version 2>/dev/null; }

BUN_PATH="$(command -v bun || echo "$HOME/.bun/bin/bun")"
if [ ! -x "$BUN_PATH" ]; then
    echo "Error: bun not found. Install with:" >&2
    echo "  curl -fsSL https://bun.sh/install | bash" >&2
    exit 1
fi

# Check the service manager before spending time on the build.
if [ "$PLATFORM" = linux ]; then
    if ! command -v systemctl >/dev/null 2>&1 || ! systemctl --user show-environment >/dev/null 2>&1; then
        echo "Error: the systemd user manager is not available (systemctl --user)." >&2
        if is_wsl; then
            echo "  On WSL, enable systemd: add to /etc/wsl.conf" >&2
            echo "    [boot]" >&2
            echo "    systemd=true" >&2
            echo "  then run 'wsl --shutdown' from Windows and reopen the distro." >&2
        fi
        exit 1
    fi
fi

# ---------------------------------------------------------------------------
# Setup (role, agents, hub link): first install, or when given setup flags
# ---------------------------------------------------------------------------

SKIP_SETUP=0
SETUP_ARGS=()
for arg in "$@"; do
    if [ "$arg" = "--skip-setup" ]; then SKIP_SETUP=1; else SETUP_ARGS+=("$arg"); fi
done
if [ "$SKIP_SETUP" -eq 0 ] && { [ ! -f "$SERVICE_DIR/config.json" ] || [ "${#SETUP_ARGS[@]}" -gt 0 ]; }; then
    "$BUN_PATH" "$PROJECT_DIR/scripts/setup.ts" --from-install ${SETUP_ARGS[@]+"${SETUP_ARGS[@]}"}
fi

# Directory of the node binary in use, if any: some agent CLIs are node scripts.
NODE_BIN_DIR=""
if command -v node >/dev/null 2>&1; then
    NODE_BIN_DIR="$(dirname "$(command -v node)")"
fi

# ---------------------------------------------------------------------------
# Build + copy (same on every platform)
# ---------------------------------------------------------------------------

mkdir -p "$SERVICE_DIR" "$LOG_DIR"

echo "=== Building Codiby Code ($PLATFORM) ==="

echo "-- Bundling server.js"
"$BUN_PATH" build "$PROJECT_DIR/packages/core/main.ts" \
    --outfile "$SERVICE_DIR/server.js" \
    --target bun --minify >/dev/null

# Direct WebRTC channels load node-datachannel's prebuilt binary from here.
rm -rf "$SERVICE_DIR/node_modules/@node-datachannel"
if [ -d "$PROJECT_DIR/node_modules/@node-datachannel" ]; then
    mkdir -p "$SERVICE_DIR/node_modules"
    cp -R "$PROJECT_DIR/node_modules/@node-datachannel" "$SERVICE_DIR/node_modules/"
fi

"$BUN_PATH" run "$PROJECT_DIR/scripts/bundle-codex.ts" "$SERVICE_DIR"

echo "-- Pinning bun binary"
# Copy through a temp file: overwriting the binary of a running service in
# place fails with "Text file busy" on Linux.
cp "$BUN_PATH" "$SERVICE_DIR/bun.tmp"
chmod +x "$SERVICE_DIR/bun.tmp"
mv -f "$SERVICE_DIR/bun.tmp" "$SERVICE_DIR/bun"

echo "-- Cleaning legacy PTY helper"
rm -f "$SERVICE_DIR/pty-helper.mjs"
rm -rf "$SERVICE_DIR/node_modules/node-pty"

# The bridge no longer serves a web UI; drop the copy older installs left.
rm -rf "$SERVICE_DIR/dist"

# A stale port file (left by a crash) would make the wait below report the
# old port; the server writes a fresh one when it starts listening.
rm -f "$PORT_FILE"

# ---------------------------------------------------------------------------
# macOS: launchd LaunchAgent
# ---------------------------------------------------------------------------

install_launchd() {
    local label="com.codiby.code.server"
    local plist="$HOME/Library/LaunchAgents/$label.plist"
    local domain="gui/$(id -u)"
    local target="$domain/$label"
    local path="/usr/local/bin:/usr/bin:/bin:/opt/homebrew/bin:$HOME/.local/bin:$HOME/.bun/bin"
    [ -n "$NODE_BIN_DIR" ] && path="$path:$NODE_BIN_DIR"

    local installed=0
    launchctl print "$target" >/dev/null 2>&1 && installed=1

    echo "-- Writing LaunchAgent plist"
    mkdir -p "$(dirname "$plist")"
    cat > "$plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>$label</string>
    <key>ProgramArguments</key>
    <array>
        <string>$SERVICE_DIR/bun</string>
        <string>run</string>
        <string>$SERVICE_DIR/server.js</string>
        <string>--spawned-by=service</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <true/>
    <key>EnvironmentVariables</key>
    <dict>
        <key>CLAUDE_UI_PORT</key>
        <string>$PORT</string>
        <key>CODIBY_CODE_PORT_FILE</key>
        <string>$PORT_FILE</string>
        <key>HOME</key>
        <string>$HOME</string>
        <key>PATH</key>
        <string>$path</string>
    </dict>
    <key>StandardOutPath</key>
    <string>$LOG_DIR/stdout.log</string>
    <key>StandardErrorPath</key>
    <string>$LOG_DIR/stderr.log</string>
    <key>WorkingDirectory</key>
    <string>$HOME</string>
</dict>
</plist>
EOF

    # `kickstart -k` alone doesn't re-read the plist — it only restarts the
    # process — so an update needs bootout first.
    if [ "$installed" -eq 1 ]; then
        echo "-- Reloading service"
        launchctl bootout "$target" 2>/dev/null || true
    fi
    echo "-- Bootstrapping service"
    # bootout is async w.r.t. the domain; bootstrap can race with it and
    # return error 5 "Input/output error". Retry briefly before giving up.
    for attempt in 1 2 3 4 5; do
        if launchctl bootstrap "$domain" "$plist" 2>/dev/null; then
            break
        fi
        if [ "$attempt" -eq 5 ]; then
            echo "Error: launchctl bootstrap failed after $attempt attempts" >&2
            launchctl bootstrap "$domain" "$plist"   # run once more to surface the error
            exit 1
        fi
        sleep 0.5
    done

    SERVICE_NAME="$label"
    SERVICE_HINT="launchctl print $target"
}

# ---------------------------------------------------------------------------
# Linux / WSL: systemd user unit
# ---------------------------------------------------------------------------

install_systemd() {
    local unit_name="codiby-code.service"
    local unit_dir="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
    local unit="$unit_dir/$unit_name"
    # Common user bin dirs first, then the PATH this script runs with, so the
    # service finds the same CLIs as the shell that installed it.
    local path="$HOME/.local/bin:$HOME/.bun/bin"
    [ -n "$NODE_BIN_DIR" ] && path="$path:$NODE_BIN_DIR"
    path="$path:$PATH:/usr/local/bin:/usr/bin:/bin"

    echo "-- Writing systemd unit $unit"
    mkdir -p "$unit_dir"
    cat > "$unit" <<EOF
[Unit]
Description=Codiby Code bridge server
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
WorkingDirectory=$HOME
ExecStart=$SERVICE_DIR/bun run $SERVICE_DIR/server.js --spawned-by=service
Restart=always
RestartSec=2
Environment="CLAUDE_UI_PORT=$PORT"
Environment="CODIBY_CODE_PORT_FILE=$PORT_FILE"
Environment="HOME=$HOME"
Environment="SHELL=${SHELL:-/bin/bash}"
Environment="PATH=$path"
StandardOutput=append:$LOG_DIR/stdout.log
StandardError=append:$LOG_DIR/stderr.log

[Install]
WantedBy=default.target
EOF

    echo "-- Enabling service"
    systemctl --user daemon-reload
    systemctl --user enable "$unit_name" >/dev/null 2>&1
    systemctl --user restart "$unit_name"

    # Without lingering, the user manager (and the bridge) stops when the
    # last login session ends, and doesn't start at boot.
    if [ "$(loginctl show-user "$(id -un)" -p Linger --value 2>/dev/null || echo no)" != "yes" ]; then
        echo "-- Enabling lingering (start at boot, survive logout)"
        if ! loginctl enable-linger "$(id -un)" 2>/dev/null; then
            echo "   Could not enable lingering. Run once: sudo loginctl enable-linger $(id -un)"
        fi
    fi

    SERVICE_NAME="$unit_name"
    SERVICE_HINT="systemctl --user status $unit_name"
}

case "$PLATFORM" in
    macos) install_launchd ;;
    linux) install_systemd ;;
esac

# Wait for the port file so we can report the real port (it may differ from
# $PORT if something else was holding it when Bun.serve fell back).
for _ in $(seq 1 50); do
    [ -f "$PORT_FILE" ] && break
    sleep 0.2
done

RUN_PORT="$(cat "$PORT_FILE" 2>/dev/null || echo "$PORT")"

echo
echo "=== done ==="
echo "  Service:    $SERVICE_NAME"
echo "  Status:     $SERVICE_HINT"
echo "  Data dir:   $SERVICE_DIR"
echo "  Port file:  $PORT_FILE"
echo "  Logs:       $LOG_DIR"
echo "  Listening:  http://localhost:$RUN_PORT"
echo "  Health:     curl -fsS http://localhost:$RUN_PORT/health && echo"
if [ ! -f "$PORT_FILE" ]; then
    echo
    echo "  Warning: the server has not written $PORT_FILE yet. Check $LOG_DIR/stderr.log" >&2
fi

echo
"$BUN_PATH" "$PROJECT_DIR/scripts/setup.ts" --check || echo "  Check failed: see $LOG_DIR/stderr.log, or run codiby --setup" >&2
