# AGENTS.md

## Seeing your changes

The bridge server (`packages/core`) is an HTTP/WebSocket API with no web UI; its clients are the native macOS app (`packages/native`) and the React Native app (`packages/mobile`). When installed as a service it runs from its own copy of the bundled `server.js` in `~/.codiby/`, so edits under `packages/core` are **not live until you redeploy** (or rebuild the native app, which embeds it as a sidecar).

Do **not** run `./scripts/install.sh` unless the user explicitly asks for it.

If the user asks to redeploy the launchd service, run:

```sh
./scripts/install.sh
```

`install.sh` bundles `server.js`, copies it with a pinned `bun` into `~/.codiby/`, and restarts the service. On macOS that is the LaunchAgent; on Linux and WSL it is the systemd user unit `codiby-code.service` (WSL needs `systemd=true` in `/etc/wsl.conf`). There is no Docker image: the bridge must run on the host, as the user, to reach their CLIs, credentials and files.

To remove the service entirely: `./scripts/uninstall.sh`.

## Bridge HTTP API

Every HTTP route and WebSocket upgrade of the bridge lives in a Hono router of
its own entity, one file each under `packages/core/api/routes/` (sessions,
files, git, prs, boards, settings…; the agent's routes in `agent/**/routes.ts`).
`index.ts` only assembles them. Access rules are the gates in `api/access.ts`
(`ownerOnly`, `loopbackOnly`, `localUiOnly`), never checks inside `fetch`.

Routes use GET and POST only: GET to read, `POST /things` to create, and
`POST /things/:id/<action>` for any change (`update`, `delete`, `rename`…).
Renamed routes keep their previous path through `alias()` (`api/router.ts`),
marked deprecated in the spec, until the clients and remote bridges have moved.

The OpenAPI spec at `/docs/openapi.json` (Swagger UI at `/docs`) is generated
from those routes. A new route needs an entry in its domain file under
`packages/core/api/docs/` (agent routes take `summary` and schemas on the
`AgentRoute` instead); `api/route-docs.test.ts` fails until it has one. Give it
zod `query`/`body`/`response` schemas: they generate the spec and
`api/validate.ts` checks requests against them (mismatches are logged; set
`validate: 'enforce'` to answer 400 instead).

## Rebuilding the macOS app (Rust)

`main` is the Rust desktop app (`packages/native`, GPUI). It ships the Bun
bridge (`server.js`) as an embedded sidecar. Electron lives on the `electron`
branch and is no longer built from `main` for macOS.

When the user asks to see a change in the app, build and swap it into
`/Applications/Codiby Code.app` with one command:

```sh
bun run native:build:replace
```

It builds the frontend, the sidecar and the release binary into
`native-out/mac-arm64/Codiby Code.app` (no DMG), then runs
`scripts/native-replace-app.sh` **detached**. That script quits the running
app, which ends the agent session hosted in it, so never run it in the
foreground. Its progress goes to `/tmp/codiby-native-replace.log`, ending with
`native-replace-app.sh done`. Tell the user before you start it: the current
chat ends and they continue in a new tab.

Other commands:

- `bun run native:build:mac`: full build with signed `.app` and `.dmg` (CI uses
  this). Use `SKIP_DMG=1` for only the `.app`, and `SKIP_RESOURCES=1` to reuse
  the last sidecar build.
- `cd packages/native && cargo check` / `cargo test`: fast loop while editing.

### Which bridge the app talks to

At launch, `shell.rs` reuses a healthy bridge on `CODIBY_PORT`,
`~/.codiby/server.port`, `~/.codiby/app-server.port` or `:3111`, and spawns
its own sidecar only when none answers. If another bridge (the Electron app,
the launchd service) is up, changes to `packages/core` are not live in the app
until that bridge is stopped or redeployed.

### Worktrees

A worktree has no `node_modules`. `native:build:replace` links the main
checkout's copy instead of installing a second one. Do not run `bun install`
inside a worktree.

## Bumping the app version

The version lives in `package.json`. Use the bump script instead of editing it by hand:

```sh
bun run version:bump patch    # 0.0.1 -> 0.0.2
bun run version:bump minor    # 0.0.1 -> 0.1.0
bun run version:bump major    # 0.1.2 -> 1.0.0
bun run version:bump 1.2.3    # explicit x.y.z
```

## React Native app

The iOS and Android client lives in `packages/mobile`, alongside `packages/native`
and `packages/core`. Use Bun 1.4.4 or newer and the root `bun.lock`.
Run `bun install --frozen-lockfile` from the repository root; mobile is a
self-contained workspace, so its React Native dependencies stay local to it.
Keep `install.linker = "hoisted"` and mobile's `installConfig.hoistingLimits`.

Root commands: `bun run mobile:start`, `mobile:ios`, `mobile:android`,
`mobile:test --runInBand`, `mobile:pods`, and `mobile:testflight`.
Mobile tests use Jest; root `bun test` excludes them. Run `bundle install` inside
`packages/mobile` before the CocoaPods or Fastlane commands.

The TestFlight workflow is `.github/workflows/testflight.yml`; its signing secrets
belong to `codiby/code`. See `docs/testflight.md`. The macOS app's release packaging
is in `.github/workflows/release.yml`.
