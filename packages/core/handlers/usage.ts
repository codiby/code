/**
 * Plan-usage snapshot for the sidebar's Usage popover.
 *
 * Two providers, two very different sources:
 *
 *   Claude — the same OAuth endpoint the CLI's `/usage` reads. The bearer
 *     token lives in the macOS keychain (item "Claude Code-credentials");
 *     other platforms keep it in `~/.claude/.credentials.json`. We never
 *     refresh the token ourselves: a 401 is reported as "logged out" so the
 *     user re-runs `claude login` rather than us racing the CLI's refresh.
 *
 *   Codex — the app-server's `account/read` + `account/rateLimits/read`
 *     methods. Spawning app-server costs ~1s, which is why the whole
 *     snapshot is TTL-cached.
 *
 * Both are best-effort and independent: one provider failing still returns
 * the other. The UI renders whatever windows come back, so a new limit kind
 * appearing server-side shows up without a client change.
 */

import { readFileSync } from 'fs';
import { homedir } from 'os';
import { join } from 'path';
import { findAgy } from '../provider/antigravity-runtime';
import { CodexAppServer } from '../provider/codex-app-server';

export type UsageSeverity = 'normal' | 'warning' | 'critical';

export type UsageWindow = {
  /** Stable key for React lists; unique within a provider. */
  id: string;
  /** 'session' = short rolling window, 'weekly' = the long one. */
  kind: 'session' | 'weekly' | 'other';
  /** Human label when `kind` is 'other' (an unknown limit from the API). */
  label?: string;
  /** Model or surface the limit applies to, when it isn't account-wide. */
  scope?: string | null;
  percent: number;
  severity: UsageSeverity;
  /** ISO timestamp, or null when the provider reports no reset. */
  resetsAt?: string | null;
  /** The window currently throttling the account. */
  isActive?: boolean;
  /** Window length in minutes, when the provider reports it. */
  windowMinutes?: number;
};

export type UsageCredits = {
  enabled: boolean;
  label: string;
  /** Minor units (cents) so the UI does the formatting. */
  usedMinor?: number | null;
  limitMinor?: number | null;
  currency?: string;
};

export type ProviderUsage = {
  provider: 'claude' | 'codex' | 'antigravity';
  status: 'ok' | 'logged_out' | 'error';
  account?: { email?: string | null; plan?: string | null };
  windows: UsageWindow[];
  credits?: UsageCredits | null;
  /** Claude only: share of the weekly window per surface. */
  breakdown?: { key: string; label: string; percent: number }[] | null;
  error?: string;
};

export type UsageSnapshot = { fetchedAt: string; providers: ProviderUsage[] };

const CACHE_TTL_OK = 60_000;
const CACHE_TTL_FAIL = 10_000;

let cached: { snapshot: UsageSnapshot; expires: number } | null = null;
let inflight: Promise<UsageSnapshot> | null = null;

export async function getUsageSnapshot(force = false): Promise<UsageSnapshot> {
  if (!force && cached && cached.expires > Date.now()) return cached.snapshot;
  if (inflight) return inflight;
  inflight = (async () => {
    const [claude, codex, antigravity] = await Promise.all([
      readClaudeUsage(),
      readCodexUsage(),
      readAntigravityUsage(),
    ]);
    return { fetchedAt: new Date().toISOString(), providers: [claude, codex, antigravity] };
  })();
  const snapshot = await inflight;
  const healthy = snapshot.providers.some(p => p.status === 'ok');
  cached = { snapshot, expires: Date.now() + (healthy ? CACHE_TTL_OK : CACHE_TTL_FAIL) };
  inflight = null;
  return snapshot;
}

/* ------------------------------------------------------------------ Claude */

type ClaudeCredentials = { accessToken: string; subscriptionType?: string | null; rateLimitTier?: string | null; expiresAt?: number };

/**
 * Upper bound on the keychain lookup. `spawnSync` blocks the bridge's event
 * loop while it runs, and `security` can hang (a locked keychain waiting on
 * a prompt nobody sees), so it's killed after this long.
 */
export const KEYCHAIN_TIMEOUT_MS = 5000;

type KeychainSpawnResult = {
  exitCode: number | null;
  exitedDueToTimeout?: boolean;
  signalCode?: string | null;
  stdout: { toString(): string };
};
type KeychainSpawn = (cmd: string[], opts: { timeout: number; stdout: 'pipe'; stderr: 'pipe' }) => KeychainSpawnResult;

/**
 * `missing` — no usable item (not found, access denied, unparseable).
 * `unavailable` — the lookup timed out or couldn't run, so it says nothing
 * about whether the user is logged in.
 */
export type KeychainRead =
  | { status: 'ok'; raw: unknown }
  | { status: 'missing' }
  | { status: 'unavailable'; reason: string };

export type ClaudeCredentialDeps = {
  spawn?: KeychainSpawn;
  env?: Record<string, string | undefined>;
  platform?: NodeJS.Platform;
  credentialsFile?: string;
};

export function readClaudeKeychain(spawn: KeychainSpawn = Bun.spawnSync as unknown as KeychainSpawn): KeychainRead {
  let out: KeychainSpawnResult;
  try {
    out = spawn(['security', 'find-generic-password', '-s', 'Claude Code-credentials', '-w'], {
      timeout: KEYCHAIN_TIMEOUT_MS,
      stdout: 'pipe',
      stderr: 'pipe',
    });
  } catch (err) {
    return { status: 'unavailable', reason: `could not run security: ${err instanceof Error ? err.message : err}` };
  }
  // Checked before the exit code: a killed process has none.
  if (out.exitedDueToTimeout) return { status: 'unavailable', reason: `the keychain did not answer within ${KEYCHAIN_TIMEOUT_MS / 1000}s` };
  if (out.exitCode == null) return { status: 'unavailable', reason: `security was killed by ${out.signalCode || 'a signal'}` };
  if (out.exitCode !== 0) return { status: 'missing' };
  try {
    return { status: 'ok', raw: JSON.parse(out.stdout.toString()) };
  } catch {
    return { status: 'missing' };
  }
}

/**
 * The CLI writes its OAuth blob to the login keychain on macOS and to a
 * dotfile everywhere else. Read both, newest wins — a machine that once ran
 * an older CLI can still have a stale (empty-token) dotfile lying around.
 * `keychain` reports how the keychain lookup went, so a hung keychain isn't
 * mistaken for a logged-out user.
 */
export function loadClaudeCredentials(deps: ClaudeCredentialDeps = {}): { credentials: ClaudeCredentials | null; keychain: KeychainRead | null } {
  const env = deps.env ?? process.env;
  const fromEnv = env.CLAUDE_CODE_OAUTH_TOKEN?.trim();
  if (fromEnv) return { credentials: { accessToken: fromEnv }, keychain: null };

  const candidates: unknown[] = [];
  let keychain: KeychainRead | null = null;
  if ((deps.platform ?? process.platform) === 'darwin') {
    keychain = readClaudeKeychain(deps.spawn);
    if (keychain.status === 'ok') candidates.push(keychain.raw);
  }
  try {
    candidates.push(JSON.parse(readFileSync(deps.credentialsFile ?? join(homedir(), '.claude', '.credentials.json'), 'utf-8')));
  } catch {}

  for (const raw of candidates) {
    const oauth = (raw as any)?.claudeAiOauth;
    if (oauth && typeof oauth.accessToken === 'string' && oauth.accessToken.length > 0) {
      return {
        credentials: {
          accessToken: oauth.accessToken,
          subscriptionType: oauth.subscriptionType ?? null,
          rateLimitTier: oauth.rateLimitTier ?? null,
          expiresAt: oauth.expiresAt,
        },
        keychain,
      };
    }
  }
  return { credentials: null, keychain };
}

export function readClaudeCredentials(deps: ClaudeCredentialDeps = {}): ClaudeCredentials | null {
  return loadClaudeCredentials(deps).credentials;
}

/** Exported for tests; `deps` only affects how credentials are read. */
export async function readClaudeUsage(deps: ClaudeCredentialDeps = {}): Promise<ProviderUsage> {
  const { credentials: creds, keychain } = loadClaudeCredentials(deps);
  if (!creds && keychain?.status === 'unavailable') {
    // Not "logged out": the popover hides logged-out providers, and the
    // login may well be there behind a keychain that didn't answer.
    return { provider: 'claude', status: 'error', windows: [], error: `Claude login unavailable: ${keychain.reason}` };
  }
  if (!creds) return { provider: 'claude', status: 'logged_out', windows: [] };
  try {
    const resp = await fetch('https://api.anthropic.com/api/oauth/usage', {
      headers: {
        authorization: `Bearer ${creds.accessToken}`,
        'anthropic-beta': 'oauth-2025-04-20',
        'user-agent': 'codiby-code (usage-panel)',
      },
      signal: AbortSignal.timeout(10_000),
    });
    if (resp.status === 401 || resp.status === 403) {
      return { provider: 'claude', status: 'logged_out', windows: [], error: 'Your Claude session expired' };
    }
    if (!resp.ok) throw new Error(`HTTP ${resp.status}`);
    return normalizeClaudeUsage(await resp.json(), creds.subscriptionType ?? null, creds.rateLimitTier ?? null);
  } catch (error) {
    return { provider: 'claude', status: 'error', windows: [], error: error instanceof Error ? error.message : String(error) };
  }
}

/** Turn the `/oauth/usage` payload into provider-neutral windows. Exported for tests. */
export function normalizeClaudeUsage(payload: any, subscriptionType: string | null, rateLimitTier: string | null = null): ProviderUsage {
  const windows: UsageWindow[] = [];
  const limits = Array.isArray(payload?.limits) ? payload.limits : [];

  for (const limit of limits) {
    const percent = clampPercent(limit?.percent);
    if (percent === null) continue;
    const scope = limit?.scope?.model?.display_name || limit?.scope?.surface?.display_name || null;
    const kind: UsageWindow['kind'] = limit?.group === 'session' ? 'session' : limit?.group === 'weekly' ? 'weekly' : 'other';
    windows.push({
      id: scope ? `${limit.kind}:${scope}` : String(limit.kind ?? `limit-${windows.length}`),
      kind,
      label: kind === 'other' ? humanize(String(limit?.kind ?? 'limit')) : undefined,
      scope,
      percent,
      severity: normalizeSeverity(limit?.severity, percent),
      resetsAt: limit?.resets_at ?? null,
      isActive: Boolean(limit?.is_active),
    });
  }

  // Older payloads (and any response where `limits` is missing) still carry
  // the two flat windows, so fall back rather than showing an empty panel.
  if (windows.length === 0) {
    for (const [key, kind] of [['five_hour', 'session'], ['seven_day', 'weekly']] as const) {
      const percent = clampPercent(payload?.[key]?.utilization);
      if (percent === null) continue;
      windows.push({ id: key, kind, percent, severity: normalizeSeverity(null, percent), resetsAt: payload[key]?.resets_at ?? null });
    }
  }

  const spend = payload?.spend;
  const credits: UsageCredits | null = spend
    ? {
        enabled: Boolean(spend.enabled),
        label: spend.enabled ? 'Extra credits' : 'Extra credits disabled',
        usedMinor: spend.used?.amount_minor ?? null,
        limitMinor: spend.limit?.amount_minor ?? null,
        currency: spend.used?.currency || 'USD',
      }
    : null;

  const rows = payload?.seven_day_breakdown?.rows;
  const breakdown = Array.isArray(rows)
    ? rows
        .map((r: any) => ({ key: String(r?.key ?? ''), label: String(r?.display_name ?? r?.key ?? ''), percent: clampPercent(r?.percent) ?? 0 }))
        .filter((r: { key: string }) => r.key.length > 0)
    : null;

  return {
    provider: 'claude',
    status: 'ok',
    account: { plan: formatClaudePlan(subscriptionType, rateLimitTier) },
    windows: sortWindows(windows),
    credits,
    breakdown,
  };
}

/**
 * `subscriptionType` is only ever "max"/"pro"; the multiplier that people
 * actually think of their plan as lives in `rateLimitTier`, e.g.
 * "default_claude_max_20x" → "Max 20×".
 */
export function formatClaudePlan(subscriptionType: string | null, rateLimitTier: string | null): string | null {
  const base = subscriptionType === 'max' ? 'Max' : subscriptionType === 'pro' ? 'Pro' : subscriptionType ? humanize(subscriptionType) : null;
  const multiplier = rateLimitTier?.match(/_(\d+)x$/)?.[1];
  if (base && multiplier) return `${base} ${multiplier}×`;
  return base;
}

/* ------------------------------------------------------------------- Codex */

async function readCodexUsage(): Promise<ProviderUsage> {
  let rpc: CodexAppServer | null = null;
  try {
    rpc = new CodexAppServer({ notification() {}, async request(method) { throw new Error(`Unexpected usage request: ${method}`); }, exit() {} });
    const [account, limits] = await Promise.all([
      rpc.request<any>('account/read', {}),
      rpc.request<any>('account/rateLimits/read', {}),
    ]);
    if (!account?.account) return { provider: 'codex', status: 'logged_out', windows: [] };
    return normalizeCodexUsage(account, limits);
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    // A codex that isn't installed is not an error worth a red panel — the
    // UI hides the provider entirely when it reports logged out.
    if (/runtime is missing|ENOENT|not found/i.test(message)) return { provider: 'codex', status: 'logged_out', windows: [] };
    return { provider: 'codex', status: 'error', windows: [], error: message };
  } finally {
    await rpc?.close().catch(() => {});
  }
}

/** Turn `account/read` + `account/rateLimits/read` into provider-neutral windows. Exported for tests. */
export function normalizeCodexUsage(account: any, limits: any): ProviderUsage {
  const rate = limits?.rateLimits;
  const windows: UsageWindow[] = [];
  for (const [key, raw] of [['primary', rate?.primary], ['secondary', rate?.secondary]] as const) {
    const percent = clampPercent(raw?.usedPercent);
    if (percent === null) continue;
    const minutes = typeof raw?.windowDurationMins === 'number' ? raw.windowDurationMins : undefined;
    windows.push({
      id: key,
      kind: minutes != null && minutes >= 1440 ? 'weekly' : 'session',
      scope: null,
      percent,
      severity: normalizeSeverity(null, percent),
      resetsAt: typeof raw?.resetsAt === 'number' ? new Date(raw.resetsAt * 1000).toISOString() : null,
      windowMinutes: minutes,
    });
  }

  // A plan with no credit balance and no unlimited flag has nothing to say —
  // an "$0.00" row is noise next to the bar that actually matters.
  const c = rate?.credits;
  const credits: UsageCredits | null = c && (c.hasCredits || c.unlimited)
    ? {
        enabled: Boolean(c.hasCredits) || Boolean(c.unlimited),
        label: c.unlimited ? 'Unlimited credits' : c.hasCredits ? 'Credits' : 'No credits',
        // `balance` is a decimal string of currency units; the UI works in minor units.
        usedMinor: null,
        limitMinor: c.unlimited ? null : toMinorUnits(c.balance),
        currency: 'USD',
      }
    : null;

  return {
    provider: 'codex',
    status: 'ok',
    account: { email: account?.account?.email ?? null, plan: formatCodexPlan(account?.account?.planType ?? rate?.planType ?? null) },
    windows: sortWindows(windows),
    credits,
  };
}

/** Codex plan ids are lowercase and unspaced ("prolite", "plus"). */
export function formatCodexPlan(planType: unknown): string | null {
  const id = typeof planType === 'string' ? planType.toLowerCase() : '';
  const known: Record<string, string> = { free: 'Free', plus: 'Plus', pro: 'Pro', prolite: 'Pro Lite', business: 'Business', team: 'Team', enterprise: 'Enterprise', edu: 'Edu' };
  return known[id] ?? (humanize(id) || null);
}

function toMinorUnits(balance: unknown): number | null {
  const value = typeof balance === 'string' ? Number(balance) : typeof balance === 'number' ? balance : NaN;
  return Number.isFinite(value) ? Math.round(value * 100) : null;
}

/* ------------------------------------------------------------- Antigravity */

export const AGY_USAGE_TIMEOUT_MS = 15_000;

export type AgyUsageRun = (bin: string) => Promise<{ exitCode: number | null; stdout: string; stderr: string; timedOut?: boolean }>;

async function runAgyUsage(bin: string): Promise<{ exitCode: number | null; stdout: string; stderr: string; timedOut?: boolean }> {
  const proc = Bun.spawn([bin, 'usage', '--json'], { stdout: 'pipe', stderr: 'pipe' });
  let timedOut = false;
  const timer = setTimeout(() => {
    timedOut = true;
    try { proc.kill(); } catch {}
  }, AGY_USAGE_TIMEOUT_MS);
  try {
    const [stdout, stderr, exitCode] = await Promise.all([
      new Response(proc.stdout).text(),
      new Response(proc.stderr).text(),
      proc.exited,
    ]);
    return { exitCode, stdout, stderr, timedOut };
  } finally {
    clearTimeout(timer);
  }
}

export async function readAntigravityUsage(deps: { findBin?: () => string | null; run?: AgyUsageRun } = {}): Promise<ProviderUsage> {
  const bin = (deps.findBin ?? findAgy)();
  if (!bin) return { provider: 'antigravity', status: 'logged_out', windows: [] };
  try {
    const { exitCode, stdout, stderr, timedOut } = await (deps.run ?? runAgyUsage)(bin);
    if (timedOut) {
      return { provider: 'antigravity', status: 'error', windows: [], error: `agy usage timed out after ${AGY_USAGE_TIMEOUT_MS / 1000}s` };
    }
    const combined = `${stdout}\n${stderr}`;
    if (exitCode !== 0) {
      if (/not (logged|signed) in|unauthenticated|run.*agy login|please login|no credentials/i.test(combined)) {
        return { provider: 'antigravity', status: 'logged_out', windows: [] };
      }
      const msg = stderr.trim().split('\n').filter(Boolean).pop() || stdout.trim() || `agy usage exited with ${exitCode}`;
      return { provider: 'antigravity', status: 'error', windows: [], error: msg };
    }
    const jsonLine = stdout
      .split('\n')
      .map(l => l.trim())
      .find(l => l.startsWith('{'));
    if (!jsonLine) {
      return { provider: 'antigravity', status: 'error', windows: [], error: 'Unexpected empty response from agy usage' };
    }
    return normalizeAntigravityUsage(JSON.parse(jsonLine));
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    if (/ENOENT|not found/i.test(message)) return { provider: 'antigravity', status: 'logged_out', windows: [] };
    return { provider: 'antigravity', status: 'error', windows: [], error: message };
  }
}

/** Turn `agy usage --json` output into provider-neutral windows. Exported for tests. */
export function normalizeAntigravityUsage(payload: any): ProviderUsage {
  const groups = Array.isArray(payload?.command?.data?.groups) ? payload.command.data.groups : [];
  const windows: UsageWindow[] = [];

  for (const group of groups) {
    const scope = typeof group?.name === 'string' && group.name.trim() ? group.name.trim() : null;
    const buckets = Array.isArray(group?.buckets) ? group.buckets : [];
    for (const bucket of buckets) {
      const rem = typeof bucket?.remaining_fraction === 'number'
        ? bucket.remaining_fraction
        : typeof bucket?.remaining_fraction === 'string'
        ? Number(bucket.remaining_fraction)
        : NaN;
      if (!Number.isFinite(rem)) continue;
      const clampedRem = Math.max(0, Math.min(1, rem));
      const percent = clampPercent((1 - clampedRem) * 100);
      if (percent === null) continue;
      const win = typeof bucket?.window === 'string' ? bucket.window.toLowerCase() : '';
      const kind: UsageWindow['kind'] = win === '5h' || win === 'session' ? 'session' : win === 'weekly' ? 'weekly' : 'other';
      const windowMinutes = win === '5h' ? 300 : win === 'weekly' ? 10080 : undefined;
      windows.push({
        id: typeof bucket?.id === 'string' && bucket.id ? bucket.id : `${scope ?? 'agy'}-${windows.length}`,
        kind,
        label: kind === 'other' ? (typeof bucket?.name === 'string' && bucket.name ? bucket.name : 'Limit') : undefined,
        scope,
        percent,
        severity: normalizeSeverity(null, percent),
        resetsAt: typeof bucket?.reset_time === 'string' && bucket.reset_time ? bucket.reset_time : null,
        windowMinutes,
      });
    }
  }

  return {
    provider: 'antigravity',
    status: 'ok',
    windows: sortWindows(windows),
    credits: null,
  };
}

/* ------------------------------------------------------------------ shared */

function clampPercent(value: unknown): number | null {
  const n = typeof value === 'number' ? value : typeof value === 'string' ? Number(value) : NaN;
  if (!Number.isFinite(n)) return null;
  return Math.max(0, Math.min(100, Math.round(n)));
}

function normalizeSeverity(reported: unknown, percent: number): UsageSeverity {
  if (reported === 'critical' || reported === 'warning' || reported === 'normal') return reported;
  if (percent >= 90) return 'critical';
  if (percent >= 75) return 'warning';
  return 'normal';
}

/** Short windows first, then the long ones, then whatever we didn't recognise. */
function sortWindows(windows: UsageWindow[]): UsageWindow[] {
  const rank: Record<UsageWindow['kind'], number> = { session: 0, weekly: 1, other: 2 };
  // Account-wide limits read first; per-model ones are the detail underneath.
  return windows.slice().sort((a, b) => rank[a.kind] - rank[b.kind] || Number(Boolean(a.scope)) - Number(Boolean(b.scope)) || a.percent - b.percent);
}

function humanize(value: string): string {
  if (!value) return '';
  const spaced = value.replace(/[_-]+/g, ' ').replace(/([a-z])([A-Z])/g, '$1 $2').trim();
  return spaced.charAt(0).toUpperCase() + spaced.slice(1);
}
