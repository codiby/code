#!/usr/bin/env bun
/**
 * `codiby --setup`: the interactive installer (docs/hub.md, "Installer").
 *
 *   1. Role: hub or host.
 *   2. Agents to enable: detect, offer to install, log in, test; saved to
 *      ~/.codiby/config.json (`providers`). The bridge only offers those.
 *   3. Hub: its public URL and the bootstrap code (with a QR) for the first device.
 *   4. Host: hub URL, host code and the permissions the hub gets; links.
 *   5. A health and link check (`--check` runs only this).
 *
 * Every answer has a flag; with `--yes`, or without a TTY, it never prompts
 * and fails with the missing flags instead:
 *
 *   codiby --setup --yes --role host --providers claude,codex \
 *     --hub https://hub.example.com --code ABCD-EFGH --permissions read,write,control
 */

import * as p from '@clack/prompts';
import { spawnSync } from 'child_process';
import { existsSync, readFileSync } from 'fs';
import { homedir, hostname } from 'os';
import { join } from 'path';
import { CODIBY_DIR } from '../packages/core/config/config';
import { PROVIDER_IDS, loadNodeConfig, saveNodeConfig, type NodeRole, type ProviderId } from '../packages/core/config/node';
import type { HostPermissions } from '../packages/core/api/scope';

// ---------------------------------------------------------------------------
// Flags
// ---------------------------------------------------------------------------

export interface SetupFlags {
  yes: boolean;
  check: boolean;
  fromInstall: boolean;
  role?: NodeRole;
  providers?: ProviderId[];
  hub?: string;
  code?: string;
  name?: string;
  permissions?: HostPermissions;
  publicUrl?: string;
  install: boolean;
  login: boolean;
  test: boolean;
}

export class FlagError extends Error {}

const GRANTABLE = ['read', 'write', 'control', 'exec'] as const;

export function parseFlags(argv: string[]): SetupFlags {
  const flags: SetupFlags = { yes: false, check: false, fromInstall: false, install: true, login: true, test: true };
  const value = (i: number, name: string) => {
    const v = argv[i + 1];
    if (v === undefined || v.startsWith('--')) throw new FlagError(`${name} needs a value`);
    return v;
  };
  for (let i = 0; i < argv.length; i++) {
    const [arg, inline] = argv[i]!.split(/=(.*)/s, 2) as [string, string | undefined];
    const take = () => inline ?? value(i++, arg);
    switch (arg) {
      case '--yes': case '-y': flags.yes = true; break;
      case '--check': flags.check = true; break;
      case '--from-install': flags.fromInstall = true; break;
      case '--no-install': flags.install = false; break;
      case '--skip-login': flags.login = false; break;
      case '--skip-test': flags.test = false; break;
      case '--role': {
        const role = take();
        if (role !== 'host' && role !== 'hub') throw new FlagError('--role must be host or hub');
        flags.role = role;
        break;
      }
      case '--providers': {
        const list = take().split(',').map((s) => s.trim()).filter((s) => s && s !== 'none');
        const unknown = list.filter((s) => !(PROVIDER_IDS as readonly string[]).includes(s));
        if (unknown.length) throw new FlagError(`Unknown provider(s): ${unknown.join(', ')}. Known: ${PROVIDER_IDS.join(', ')}`);
        flags.providers = list as ProviderId[];
        break;
      }
      case '--hub': flags.hub = take().replace(/\/+$/, ''); break;
      case '--code': flags.code = take(); break;
      case '--name': flags.name = take(); break;
      case '--public-url': flags.publicUrl = take().replace(/\/+$/, ''); break;
      case '--permissions': {
        const list = take().split(',').map((s) => s.trim()).filter(Boolean);
        const bad = list.filter((s) => !(GRANTABLE as readonly string[]).includes(s));
        if (bad.length) throw new FlagError(`--permissions takes ${GRANTABLE.join(', ')}`);
        flags.permissions = { read: list.includes('read'), write: list.includes('write'), control: list.includes('control'), exec: list.includes('exec') };
        break;
      }
      default:
        throw new FlagError(`Unknown option ${arg}`);
    }
  }
  return flags;
}

/** What an unattended run still lacks, as the flags that would supply it. */
export function missingFlags(flags: SetupFlags, role: NodeRole): string[] {
  const missing: string[] = [];
  if (!flags.role) missing.push('--role host|hub');
  if (role === 'host' && (flags.hub || flags.code) && !(flags.hub && flags.code)) missing.push(flags.hub ? '--code' : '--hub');
  return missing;
}

// ---------------------------------------------------------------------------
// Agents
// ---------------------------------------------------------------------------

interface Agent {
  id: ProviderId;
  label: string;
  bin: string;
  extraPaths: string[];
  install: string;
  /** Command that logs in on a headless machine; null when the CLI has none. */
  login: string[] | null;
  loginHint: string;
  /** Command that proves the CLI is installed and logged in. */
  test: string[];
  testOk(out: string): boolean;
}

const local = (...parts: string[]) => join(homedir(), ...parts);

export const AGENTS: Agent[] = [
  {
    id: 'claude', label: 'Claude Code', bin: 'claude', extraPaths: [local('.local', 'bin', 'claude'), local('.claude', 'local', 'claude')],
    install: 'curl -fsSL https://claude.ai/install.sh | bash',
    login: ['claude'], loginHint: 'Claude Code opens: type /login, follow the link, then /exit.',
    test: ['claude', '-p', 'Reply with the single word OK', '--max-turns', '1'], testOk: (out) => /\bOK\b/i.test(out),
  },
  {
    id: 'codex', label: 'Codex', bin: 'codex', extraPaths: [],
    install: 'npm install -g @openai/codex',
    login: ['codex', 'login', '--device-auth'], loginHint: 'Codex prints a code to enter on another device.',
    test: ['codex', 'login', 'status'], testOk: () => true,
  },
  {
    id: 'opencode', label: 'OpenCode', bin: 'opencode', extraPaths: [local('.opencode', 'bin', 'opencode')],
    install: 'curl -fsSL https://opencode.ai/install | bash',
    login: ['opencode', 'auth', 'login'], loginHint: 'Pick a provider and paste its API key.',
    test: ['opencode', 'auth', 'list'], testOk: () => true,
  },
  {
    id: 'antigravity', label: 'Antigravity', bin: 'agy', extraPaths: [local('.local', 'bin', 'agy'), '/opt/homebrew/bin/agy'],
    install: 'curl -fsSL https://antigravity.google/cli/install.sh | bash',
    login: null, loginHint: 'Run agy once and sign in from its prompt.',
    test: ['agy', '--version'], testOk: () => true,
  },
];

export function findBin(agent: Pick<Agent, 'bin' | 'extraPaths'>): string | null {
  return Bun.which(agent.bin) ?? agent.extraPaths.find((path) => existsSync(path)) ?? null;
}

function run(cmd: string[], bin: string, opts: { interactive?: boolean; timeoutMs?: number } = {}) {
  const res = spawnSync(bin, cmd.slice(1), {
    stdio: opts.interactive ? 'inherit' : 'pipe',
    timeout: opts.timeoutMs ?? 90_000,
    encoding: 'utf8',
  });
  return { ok: res.status === 0, out: `${res.stdout ?? ''}${res.stderr ?? ''}` };
}

// ---------------------------------------------------------------------------
// The local bridge
// ---------------------------------------------------------------------------

async function localBridge(): Promise<{ base: string; role: string } | null> {
  const candidates = [process.env.CLAUDE_UI_PORT, ...['server.port', 'app-server.port'].map((f) => {
    try { return readFileSync(join(CODIBY_DIR, f), 'utf8').trim(); } catch { return undefined; }
  }), '3111'].filter(Boolean) as string[];
  for (const port of [...new Set(candidates)]) {
    const base = `http://127.0.0.1:${port}`;
    try {
      const res = await fetch(`${base}/health`, { signal: AbortSignal.timeout(1500) });
      if (res.ok) return { base, role: ((await res.json()) as { role?: string }).role ?? 'host' };
    } catch {}
  }
  return null;
}

function bridgeToken(): string | null {
  try { return readFileSync(join(CODIBY_DIR, 'ui-mobile-token'), 'utf8').trim() || null; } catch { return null; }
}

// ---------------------------------------------------------------------------
// Steps
// ---------------------------------------------------------------------------

type Ui = { interactive: boolean };

function bail(value: unknown): void {
  if (p.isCancel(value)) {
    p.cancel('Setup cancelled; nothing else was changed.');
    process.exit(1);
  }
}

async function chooseRole(flags: SetupFlags, ui: Ui): Promise<NodeRole> {
  if (flags.role) return flags.role;
  const current = process.env.CODIBY_ROLE === 'hub' ? 'hub' : loadNodeConfig().role;
  if (!ui.interactive) return current;
  const role = await p.select({
    message: 'What is this machine?',
    initialValue: current,
    options: [
      { value: 'host', label: 'Host', hint: 'runs agent sessions on this machine' },
      { value: 'hub', label: 'Hub', hint: 'the always-on server every host links to' },
    ],
  });
  bail(role);
  return role as NodeRole;
}

async function setUpAgents(flags: SetupFlags, ui: Ui, role: NodeRole): Promise<ProviderId[]> {
  const found = new Map(AGENTS.map((a) => [a.id, findBin(a)]));
  let chosen: ProviderId[];
  if (flags.providers) chosen = flags.providers;
  else if (!ui.interactive) chosen = (loadNodeConfig().providers as ProviderId[] | undefined) ?? AGENTS.filter((a) => found.get(a.id)).map((a) => a.id);
  else {
    const picked = await p.multiselect({
      message: role === 'hub' ? 'Agents for the Codiby Agent on this hub' : 'Agents to enable on this host',
      initialValues: (loadNodeConfig().providers as ProviderId[] | undefined) ?? AGENTS.filter((a) => found.get(a.id)).map((a) => a.id),
      required: false,
      options: AGENTS.map((a) => ({ value: a.id, label: a.label, hint: found.get(a.id) ? 'installed' : 'not installed' })),
    });
    bail(picked);
    chosen = picked as ProviderId[];
  }

  const enabled: ProviderId[] = [];
  for (const id of chosen) {
    const agent = AGENTS.find((a) => a.id === id)!;
    let bin = found.get(id) ?? null;
    if (!bin) {
      if (!flags.install) { p.log.warn(`${agent.label} is not installed; skipped (--no-install).`); continue; }
      let install = true;
      if (ui.interactive) {
        const ok = await p.confirm({ message: `${agent.label} is not installed. Install it now? (${agent.install})` });
        bail(ok);
        install = ok as boolean;
      }
      if (!install) continue;
      p.log.step(`Installing ${agent.label}…`);
      spawnSync('sh', ['-c', agent.install], { stdio: 'inherit' });
      bin = findBin(agent);
      if (!bin) { p.log.error(`${agent.label} did not install; skipped.`); continue; }
    }

    if (flags.test) {
      const s = p.spinner();
      s.start(`Testing ${agent.label}`);
      let test = run(agent.test, bin);
      let works = test.ok && agent.testOk(test.out);
      s.stop(works ? `${agent.label} works` : `${agent.label} is not logged in or failed its test`);
      if (!works && flags.login && ui.interactive) {
        if (agent.login) {
          const go = await p.confirm({ message: `Log in to ${agent.label} now? ${agent.loginHint}` });
          bail(go);
          if (go) {
            run(agent.login, bin, { interactive: true, timeoutMs: 15 * 60_000 });
            test = run(agent.test, bin);
            works = test.ok && agent.testOk(test.out);
            (works ? p.log.success : p.log.warn)(works ? `${agent.label} works` : `${agent.label} still fails its test; enabled anyway`);
          }
        } else p.log.info(agent.loginHint);
      } else if (!works) p.log.warn(`${agent.label}: enabled, but check its login (${agent.loginHint})`);
    }
    enabled.push(id);
  }
  saveNodeConfig({ providers: enabled });
  p.log.success(`Enabled agents: ${enabled.length ? enabled.join(', ') : 'none'}`);
  return enabled;
}

async function setUpHub(flags: SetupFlags, ui: Ui): Promise<void> {
  let publicUrl = flags.publicUrl ?? process.env.CODIBY_HUB_URL ?? loadNodeConfig().publicUrl;
  if (ui.interactive && !flags.publicUrl) {
    const answer = await p.text({
      message: 'Public URL of this hub (what phones and hosts reach)',
      placeholder: 'https://hub.example.com',
      initialValue: publicUrl ?? '',
      validate: (v) => (/^https?:\/\/[^/\s]+/.test(v ?? '') ? undefined : 'An http(s) URL'),
    });
    bail(answer);
    publicUrl = (answer as string).replace(/\/+$/, '');
  }
  saveNodeConfig({ role: 'hub', ...(publicUrl ? { publicUrl } : {}) });

  const bridge = await localBridge();
  if (bridge?.role !== 'hub') {
    p.note('The hub is not running here yet. Start it (in Dokploy: deploy the app);\nwith no device enrolled it prints a bootstrap code and QR in its log.', 'Bootstrap code');
    return;
  }
  const res = await fetch(`${bridge.base}/hub/bootstrap`, { method: 'POST' });
  if (!res.ok) { p.log.error(`The hub refused to issue a code (${res.status}).`); return; }
  const { text } = await res.json() as { text: string };
  console.log(text);
}

async function setUpHost(flags: SetupFlags, ui: Ui): Promise<void> {
  const config = loadNodeConfig();
  let hubUrl = flags.hub;
  let code = flags.code;
  if (!hubUrl && ui.interactive) {
    const link = await p.confirm({
      message: config.hub ? `Linked to ${config.hub.url}. Link to a hub again?` : 'Link this host to a Codiby hub?',
      initialValue: !config.hub,
    });
    bail(link);
    if (!link) return;
    const url = await p.text({
      message: 'Hub URL', placeholder: 'https://hub.example.com', initialValue: config.hub?.url ?? '',
      validate: (v) => (/^https?:\/\/[^/\s]+/.test(v ?? '') ? undefined : 'An http(s) URL'),
    });
    bail(url);
    hubUrl = (url as string).replace(/\/+$/, '');
  }
  if (!hubUrl) return;
  if (!code) {
    if (!ui.interactive) throw new FlagError('--code is required with --hub');
    const answer = await p.text({
      message: 'Host code (in the Codiby app: Hosts → Add host)',
      placeholder: 'ABCD-EFGH',
      validate: (v) => ((v ?? '').replace(/[^a-z0-9]/gi, '').length === 8 ? undefined : '8 letters and digits'),
    });
    bail(answer);
    code = answer as string;
  }
  let permissions = flags.permissions ?? config.permissions;
  if (ui.interactive && !flags.permissions) {
    const picked = await p.multiselect({
      message: 'What may the hub do on this host?',
      initialValues: GRANTABLE.filter((k) => permissions[k]),
      required: false,
      options: [
        { value: 'read', label: 'Read', hint: 'sessions, messages, status' },
        { value: 'write', label: 'Write', hint: 'create sessions, send messages, answer permission requests' },
        { value: 'control', label: 'Control', hint: 'update and restart the bridge' },
        { value: 'exec', label: 'Exec', hint: 'run commands, only with an approval signed on your phone' },
      ],
    });
    bail(picked);
    const set = new Set(picked as string[]);
    permissions = { read: set.has('read'), write: set.has('write'), control: set.has('control'), exec: set.has('exec') };
  }
  const name = flags.name ?? hostname();

  const s = p.spinner();
  s.start(`Enrolling with ${hubUrl}`);
  const bridge = await localBridge();
  const token = bridgeToken();
  try {
    if (bridge && bridge.role !== 'hub' && token) {
      // The running bridge enrolls and links at once.
      const res = await fetch(`${bridge.base}/hub/link`, {
        method: 'POST',
        headers: { authorization: `Bearer ${token}`, 'content-type': 'application/json' },
        body: JSON.stringify({ hubUrl, code, name, permissions }),
      });
      if (res.status === 404) {
        // A bridge from before the hub (the app's sidecar until it updates):
        // enroll from here; the new bridge links when it starts.
        const { linkToHub } = await import('../packages/core/link/manager');
        const state = await linkToHub({ hubUrl, code, name, permissions });
        s.stop(`Enrolled as ${state.hostId}. This bridge predates the hub: update or restart Codiby Code and it links on start`);
        return;
      }
      const body = await res.json() as { error?: string; hostId?: string };
      if (!res.ok) throw new Error(body.error ?? `The bridge answered ${res.status}`);
      s.stop(`Enrolled as ${body.hostId}`);
    } else {
      // No bridge running: enroll now; the bridge links when it starts.
      const { linkToHub } = await import('../packages/core/link/manager');
      const state = await linkToHub({ hubUrl, code, name, permissions });
      s.stop(`Enrolled as ${state.hostId}; the bridge links when it starts`);
    }
  } catch (err) {
    s.stop('Enrollment failed');
    throw new Error(err instanceof Error ? err.message : String(err));
  }
}

/** Health, and for a linked host that the link is up. Returns whether all passed. */
export async function check(timeoutMs = 30_000): Promise<boolean> {
  const s = p.spinner();
  s.start('Checking the bridge');
  const until = Date.now() + timeoutMs;
  let bridge = await localBridge();
  while (!bridge && Date.now() < until) { await Bun.sleep(500); bridge = await localBridge(); }
  if (!bridge) { s.stop('The bridge is not answering on /health'); return false; }
  if (bridge.role === 'hub' || !loadNodeConfig().hub) { s.stop(`${bridge.role === 'hub' ? 'Hub' : 'Bridge'} healthy at ${bridge.base}`); return true; }
  s.message('Waiting for the hub link');
  for (;;) {
    const res = await fetch(`${bridge.base}/hub`).catch(() => null);
    if (res?.status === 404) { s.stop('This bridge predates the hub: update or restart Codiby Code to link'); return false; }
    const state = res ? await (res.json() as Promise<{ connected: boolean; lastError: string | null; hubUrl: string }>).catch(() => null) : null;
    if (state?.connected) { s.stop(`Linked to ${state.hubUrl}`); return true; }
    if (Date.now() > until) { s.stop(`Not linked${state?.lastError ? `: ${state.lastError}` : ''}`); return false; }
    await Bun.sleep(500);
  }
}

// ---------------------------------------------------------------------------
// Main
// ---------------------------------------------------------------------------

export async function main(argv: string[]): Promise<number> {
  let flags: SetupFlags;
  try { flags = parseFlags(argv); } catch (err) {
    console.error(`codiby --setup: ${(err as Error).message}`);
    return 2;
  }
  if (flags.check) return (await check()) ? 0 : 1;

  const ui: Ui = { interactive: !flags.yes && !!process.stdin.isTTY && !!process.stdout.isTTY };
  if (!ui.interactive) {
    const missing = missingFlags(flags, flags.role ?? 'host');
    if (missing.length && !flags.fromInstall) {
      console.error(`codiby --setup: running unattended; missing ${missing.join(', ')}`);
      return 2;
    }
  }

  p.intro('Codiby setup');
  try {
    const role = await chooseRole(flags, ui);
    saveNodeConfig({ role });
    await setUpAgents(flags, ui, role);
    if (role === 'hub') await setUpHub(flags, ui);
    else await setUpHost(flags, ui);
  } catch (err) {
    p.log.error(err instanceof Error ? err.message : String(err));
    p.outro('Setup stopped.');
    return 1;
  }
  // install.sh (re)starts the service next and runs `--check` itself.
  if (!flags.fromInstall && (await localBridge())) await check();
  p.outro(`Saved to ${join(CODIBY_DIR, 'config.json')}. Run codiby --setup again any time.`);
  return 0;
}

if (import.meta.main) process.exit(await main(process.argv.slice(2)));
