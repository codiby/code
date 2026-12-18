#!/bin/bash
# Uninstall the Codiby Code bridge server service installed by install.sh.
#
#   macOS          stops the LaunchAgent and removes its plist
#   Linux / WSL    stops and disables the systemd user unit and removes it
#
# Runtime data under $HOME/.codiby/ is left in place so reinstalling preserves
# the bundled bun, server.js, and logs — wipe the directory by hand if you
# want a clean slate. Lingering (loginctl) is left on, since other user
# services may rely on it.
set -euo pipefail

uninstall_launchd() {
    local domain="gui/$(id -u)"
    # The previous product name was "taskr"; older installs registered the
    # service under com.codiby.taskr.server. Without removing it too, the
    # legacy LaunchAgent re-bootstraps on every login.
    local label plist target
    for label in com.codiby.code.server com.codiby.taskr.server; do
        plist="$HOME/Library/LaunchAgents/$label.plist"
        target="$domain/$label"
        if launchctl print "$target" >/dev/null 2>&1; then
            echo "-- Stopping $label"
            launchctl bootout "$target" 2>/dev/null || true
        fi
        if [ -f "$plist" ]; then
            echo "-- Removing $plist"
            rm -f "$plist"
        fi
    done
}

uninstall_systemd() {
    local unit_name="codiby-code.service"
    local unit="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/$unit_name"
    if command -v systemctl >/dev/null 2>&1 && systemctl --user show-environment >/dev/null 2>&1; then
        echo "-- Stopping and disabling $unit_name"
        systemctl --user disable --now "$unit_name" 2>/dev/null || true
    fi
    if [ -f "$unit" ]; then
        echo "-- Removing $unit"
        rm -f "$unit"
        systemctl --user daemon-reload 2>/dev/null || true
    fi
}

echo "=== Uninstalling Codiby Code service ==="

case "$(uname -s)" in
    Darwin) uninstall_launchd ;;
    Linux)  uninstall_systemd ;;
    *)
        echo "Error: unsupported platform $(uname -s)." >&2
        exit 1
        ;;
esac

rm -f "$HOME/.codiby/server.port"

echo
echo "=== Service uninstalled ==="
