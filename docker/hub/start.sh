#!/bin/bash
# The hub container's processes (docs/hub.md):
#   - the hub itself, on :3111 (public through Traefik)
#   - with CODIBY_HUB_AGENT=1, the Codiby Agent's own bridge on 127.0.0.1:3112.
#     It enrolls with the hub on first start (as a device for its host tools,
#     and as a host so the phone can chat with it) and keeps its data in
#     /data/agent. Claude Code logs in with `claude` (/login) in this
#     container's terminal, or CLAUDE_CODE_OAUTH_TOKEN from `claude setup-token`.
# If either process exits, the container exits and Docker restarts it.
set -u

bun run /app/server.js &

if [ "${CODIBY_HUB_AGENT:-0}" = 1 ]; then
  mkdir -p /data/agent
  CODIBY_ROLE=host \
  CODIBY_DATA_DIR=/data/agent \
  CLAUDE_UI_PORT=3112 \
  CLAUDE_UI_HOST=127.0.0.1 \
  CODIBY_CODE_PORT_FILE=/data/agent/server.port \
  CODIBY_HUB_LOCAL_URL=http://127.0.0.1:3111 \
  CLAUDE_CWD=/data/agent/workspace \
    bash -c 'mkdir -p "$CLAUDE_CWD" && cd "$CLAUDE_CWD" && exec bun run /app/server.js --spawned-by=service' &
fi

wait -n
exit 1
