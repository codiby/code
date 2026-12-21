#!/usr/bin/env bun
/**
 * `codiby` hub CLI: remote shell/exec, file copy (`cp`/`scp`), and incremental
 * directory sync (`sync`/`rsync`) over the hub without `sshd`.
 *
 * Usage:
 *   codiby hosts
 *   codiby ssh [-t] [-C <cwd>] <host> [cmd...]     (aliases: shell, exec)
 *   codiby cp [-r] <src> <dst>                     (alias: scp)
 *   codiby sync [--delete] [--exclude <glob>] [-n] <src> <dst>  (alias: rsync)
 */

import { loadNodeConfig, saveNodeConfig } from '../packages/core/config/node';
import {
  listHubHosts,
  loadHubAccess,
  remoteCopy,
  remoteSync,
  resolveHost,
  runInteractiveShell,
  runRemoteExec,
} from '../packages/core/network/remote-cli';

function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  if (n < 1024 * 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(1)} MB`;
  return `${(n / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

function usage(): void {
  console.log(`codiby — remote hub CLI

Usage:
  codiby [dir]                              Open a Codiby Code session in dir
  codiby --setup [...]                      Configure role, agents and hub link
  codiby hosts                              List hosts linked to your hub
  codiby trust [refresh]                    Show or refresh trusted device keys for P2P/exec
  codiby ssh [-t] [-C <dir>] <host> [cmd]   Interactive shell or run command (aliases: shell, exec)
  codiby cp [-r] <src> <dst>                Copy files/dirs to or from <host>:<path> (alias: scp)
  codiby sync [opts] <src> <dst>            Incremental SHA-256 sync (alias: rsync)
      --delete                              Remove extraneous files at destination
      --exclude <pattern>                   Exclude matching files/dirs (repeatable)
      -n, --dry-run                         Show what would change without writing
      --relay                               Force hub relay instead of direct P2P
`);
}

async function main() {
  const args = process.argv.slice(2);
  const sub = args[0];
  if (!sub || sub === '-h' || sub === '--help' || sub === 'help') {
    usage();
    return;
  }

  if (sub === 'trust') {
    const action = args[1];
    if (action === 'refresh') {
      const hub = loadNodeConfig().hub;
      if (!hub) {
        console.error('codiby: this machine is not linked to a hub');
        process.exit(1);
      }
      const res = await fetch(`${hub.url}/hub/device-keys`, { signal: AbortSignal.timeout(15_000) });
      if (!res.ok) {
        console.error(`codiby: hub returned HTTP ${res.status} reading device keys`);
        process.exit(1);
      }
      const { devices } = (await res.json()) as { devices: { id: string; name: string; publicKey: string }[] };
      saveNodeConfig({ trustedDevices: devices });
      console.log(`Trusted ${devices.length} device key${devices.length === 1 ? '' : 's'} from ${hub.url}:`);
      for (const d of devices) console.log(`  • ${d.name} (${d.id})`);
      return;
    }
    const devices = loadNodeConfig().trustedDevices;
    if (devices.length === 0) {
      console.log('No trusted devices on this host. Run `codiby trust refresh` to sync from the hub.');
      return;
    }
    for (const d of devices) console.log(`  • ${d.name} (${d.id})`);
    return;
  }

  const access = loadHubAccess();

  if (sub === 'hosts') {
    const hosts = await listHubHosts(access);
    if (hosts.length === 0) {
      console.log('No hosts linked to this hub.');
      return;
    }
    for (const h of hosts) {
      const dot = h.status === 'online' ? '●' : '○';
      console.log(`${dot} ${h.name.padEnd(20)} ${h.status.padEnd(10)} ${h.id}`);
    }
    return;
  }

  if (sub === 'ssh' || sub === 'shell' || sub === 'exec') {
    let cwd: string | undefined;
    let forceTty = false;
    let preferP2P = true;
    const rest: string[] = [];
    let afterHost = false;
    for (let i = 1; i < args.length; i++) {
      const a = args[i]!;
      if (!afterHost && (a === '-t' || a === '--tty')) {
        forceTty = true;
      } else if (!afterHost && a === '--relay') {
        preferP2P = false;
      } else if (!afterHost && (a === '-C' || a === '--cwd') && args[i + 1]) {
        cwd = args[++i];
      } else if (!afterHost && a === '--') {
        afterHost = true;
      } else {
        rest.push(a);
        afterHost = true;
      }
    }
    const hostQuery = rest[0];
    if (!hostQuery) {
      console.error('Usage: codiby ssh [-t] [-C <dir>] [--relay] <host> [cmd...]');
      process.exit(2);
    }
    const host = await resolveHost(access, hostQuery);
    if (host.status !== 'online') {
      console.error(`codiby: host "${host.name}" is ${host.status}`);
      process.exit(1);
    }
    const cmd = rest.slice(1).join(' ');
    if (!cmd || forceTty) {
      const code = await runInteractiveShell(access, host.id, {
        cwd,
        hostPublicKey: host.publicKey,
        preferP2P,
        ...(cmd ? { cmd } : {}),
      });
      process.exit(code);
    }
    const res = await runRemoteExec(access, host.id, cmd, {
      cwd,
      hostPublicKey: host.publicKey,
      preferP2P,
      pipeStdin: true,
      onStdout: (chunk) => process.stdout.write(chunk),
      onStderr: (chunk) => process.stderr.write(chunk),
    });
    process.exit(res.exitCode);
  }

  if (sub === 'cp' || sub === 'scp') {
    let recursive = false;
    let preferP2P = true;
    const positional: string[] = [];
    for (let i = 1; i < args.length; i++) {
      const a = args[i]!;
      if (a === '-r' || a === '-R' || a === '--recursive') recursive = true;
      else if (a === '--relay') preferP2P = false;
      else positional.push(a);
    }
    if (positional.length !== 2) {
      console.error('Usage: codiby cp [-r] [--relay] <src> <dst>');
      process.exit(2);
    }
    const stats = await remoteCopy(access, positional[0]!, positional[1]!, {
      recursive,
      preferP2P,
      onFile: (msg) => console.log(msg),
    });
    const via = stats.via === 'p2p' ? ' via direct P2P' : stats.via === 'hub' ? ' via hub' : '';
    console.log(`Copied ${stats.files} file${stats.files === 1 ? '' : 's'} (${formatBytes(stats.bytes)}${via}).`);
    return;
  }

  if (sub === 'sync' || sub === 'rsync') {
    let deleteExtra = false;
    let dryRun = false;
    let preferP2P = true;
    const excludes: string[] = [];
    const positional: string[] = [];
    for (let i = 1; i < args.length; i++) {
      const a = args[i]!;
      if (a === '--delete') deleteExtra = true;
      else if (a === '-n' || a === '--dry-run') dryRun = true;
      else if (a === '--relay') preferP2P = false;
      else if ((a === '--exclude' || a === '-x') && args[i + 1]) excludes.push(args[++i]!);
      else if (a.startsWith('--exclude=')) excludes.push(a.slice('--exclude='.length));
      else positional.push(a);
    }
    if (positional.length !== 2) {
      console.error('Usage: codiby sync [--delete] [--exclude <pattern>] [-n] [--relay] <src> <dst>');
      process.exit(2);
    }
    const stats = await remoteSync(access, positional[0]!, positional[1]!, {
      excludes,
      deleteExtra,
      dryRun,
      preferP2P,
      onAction: (op, rel) => console.log(`${dryRun ? '[dry-run] ' : ''}${op} ${rel}`),
    });
    const prefix = dryRun ? 'Would sync' : 'Synced';
    const via = stats.via === 'p2p' ? ' via direct P2P' : stats.via === 'hub' ? ' via hub' : '';
    console.log(
      `${prefix}: +${stats.created} created, ~${stats.updated} updated, -${stats.deleted} deleted, =${stats.unchanged} unchanged (${formatBytes(stats.bytes)}${via}).`,
    );
    return;
  }

  console.error(`codiby: unknown command "${sub}". Run \`codiby --help\`.`);
  process.exit(2);
}

main().catch((err) => {
  console.error(`codiby: ${err instanceof Error ? err.message : String(err)}`);
  process.exit(1);
});
