# The Codiby hub (docs/hub.md): the bridge with CODIBY_ROLE=hub, for Dokploy.
# Build from the repository root:
#
#   docker build -f docker/hub/Dockerfile -t codiby-hub .
#
# Hosts keep running natively (launchd/systemd); only the hub is a container.

FROM oven/bun:1.4.4 AS build
WORKDIR /src
COPY . .
# Only the root and core workspaces: the hub needs none of the apps' packages.
RUN bun install --frozen-lockfile --filter codiby-code --filter @codiby/core
RUN bun build packages/core/main.ts --outfile /out/server.js --target bun --minify \
 && bun build scripts/setup.ts --outfile /out/setup.js --target bun --minify \
 && mkdir -p /out/swagger-ui-dist \
 && cd node_modules/swagger-ui-dist \
 && cp swagger-ui-bundle.js swagger-ui-standalone-preset.js swagger-ui.css favicon-16x16.png favicon-32x32.png /out/swagger-ui-dist/

FROM oven/bun:1.4.4-slim
ARG INSTALL_CLAUDE=1
# 1 adds Codex, OpenCode and Antigravity next to Claude Code, for sessions of
# any agent on the hub. Their logins live in the volumes below.
ARG INSTALL_AGENTS=1
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl git unzip procps \
 && rm -rf /var/lib/apt/lists/*
# Claude Code for the Codiby Agent (phase 3); its login lives in /root/.claude.
RUN if [ "$INSTALL_CLAUDE" = 1 ]; then curl -fsSL https://claude.ai/install.sh | bash; fi
RUN if [ "$INSTALL_AGENTS" = 1 ]; then \
      bun install -g @openai/codex \
   && curl -fsSL https://opencode.ai/install | bash \
   && curl -fsSL https://antigravity.google/cli/install.sh | bash; \
    fi
ENV PATH="/root/.local/bin:/root/.bun/bin:/root/.opencode/bin:${PATH}"

WORKDIR /app
COPY --from=build /out/ /app/
COPY scripts/codiby /usr/local/bin/codiby
COPY docker/hub/start.sh /app/start.sh
RUN chmod +x /usr/local/bin/codiby /app/start.sh

ENV CODIBY_ROLE=hub \
    CODIBY_DATA_DIR=/data \
    CLAUDE_UI_HOST=0.0.0.0 \
    CLAUDE_UI_PORT=3111 \
    CODIBY_SWAGGER_DIST=/app/swagger-ui-dist \
    CODIBY_SETUP_SCRIPT=/app/setup.js
VOLUME ["/data", "/root/.claude", "/root/.codex", "/root/.local/share/opencode", "/root/.antigravity", "/root/.gemini"]
EXPOSE 3111

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD bun -e "fetch('http://127.0.0.1:3111/health').then(r => process.exit(r.ok ? 0 : 1), () => process.exit(1))"

CMD ["/app/start.sh"]
