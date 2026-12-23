import path from 'node:path';
import { describe, expect, it } from 'vitest';
import { mergePaths, readShellPath, workerScript } from '../electron/services/packagedApp';

describe('workerScript', () => {
  const resources = path.join(path.sep, 'Apps', 'AI Agent Room', 'resources');

  it('points into the unpacked folder inside an installed app', () => {
    expect(workerScript(path.join(resources, 'app.asar', 'dist-electron'), 'search.cjs'))
      .toBe(path.join(resources, 'app.asar.unpacked', 'dist-electron', 'search.cjs'));
  });

  it('leaves a copy run from source alone', () => {
    for (const dir of [path.join(path.sep, 'src', 'ai-agent-room', 'dist-electron'), path.join(resources, 'app.asarchive', 'dist-electron')]) {
      expect(workerScript(dir, 'history.cjs')).toBe(path.join(dir, 'history.cjs'));
    }
  });
});

describe('mergePaths', () => {
  it('puts the shell entries first and drops repeats and empty entries', () => {
    expect(mergePaths('/opt/homebrew/bin:/usr/bin::/bin', '/usr/bin:/bin:/usr/sbin', ':'))
      .toBe('/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin');
    expect(mergePaths('/home/me/.local/bin', undefined, ':')).toBe('/home/me/.local/bin');
  });
});

describe.skipIf(process.platform === 'win32')('readShellPath', () => {
  it('reads PATH from a login shell', async () => {
    expect(await readShellPath('/bin/sh')).toContain('/');
  });

  it('gives up quietly when the shell is missing', async () => {
    expect(await readShellPath('/no/such/shell')).toBeUndefined();
  });
});
