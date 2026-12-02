import { expect, test } from 'bun:test';
import { spawnPty } from './pty';

const delay = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));

test.skipIf(process.platform === 'win32')('shell accepts input after interrupting a foreground process', async () => {
  const pty = spawnPty({
    cwd: process.cwd(),
    cols: 100,
    rows: 30,
    shell: '/bin/sh',
  });
  expect(pty).not.toBeNull();
  if (!pty) return;

  let output = '';
  pty.onData(text => { output += text; });

  try {
    await delay(300);
    pty.write('sleep 10\r');
    await delay(300);
    pty.write('\x03');
    await delay(300);
    pty.write('test -r /dev/tty && echo $((12345 + 67890))\r');

    const deadline = Date.now() + 2_000;
    while (!output.includes('80235') && Date.now() < deadline) await delay(20);
    expect(output).toContain('80235');
  } finally {
    pty.kill();
  }
}, 5_000);

test.skipIf(process.platform === 'win32')('resize reaches the shell: new size and SIGWINCH', async () => {
  const pty = spawnPty({
    cwd: process.cwd(),
    cols: 80,
    rows: 24,
    shell: '/bin/sh',
  });
  expect(pty).not.toBeNull();
  if (!pty) return;

  let output = '';
  pty.onData(text => { output += text; });
  const waitFor = async (needle: string | RegExp, ms = 3_000) => {
    const deadline = Date.now() + ms;
    const hit = () => (typeof needle === 'string' ? output.includes(needle) : needle.test(output));
    while (!hit() && Date.now() < deadline) await delay(20);
    return hit();
  };

  try {
    await delay(300);
    pty.write(`stty size | sed 's/^/SIZE_/'\r`);
    expect(await waitFor('SIZE_24 80')).toBe(true);

    // A foreground program (not the job-control shell itself) gets the signal.
    pty.write(`sh -c 'trap "echo WINCH_\\$((40 + 2))" WINCH; sleep 1; stty size | sed s/^/SIZE_/'\r`);
    await delay(300);
    pty.resize(133, 41);
    expect(await waitFor('SIZE_41 133')).toBe(true);
    expect(await waitFor('WINCH_42')).toBe(true);
  } finally {
    pty.kill();
  }
}, 8_000);
