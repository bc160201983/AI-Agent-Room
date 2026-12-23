// Differences between the installed app and a copy run from source.
import { execFile } from 'node:child_process';
import os from 'node:os';
import path from 'node:path';

/** The installer keeps worker scripts outside the app archive, where a worker thread can load them. */
export function workerScript(dir: string, name: string): string {
  return path.join(dir, name).replace(/([\\/])app\.asar(?=[\\/])/, '$1app.asar.unpacked');
}

/** Entries from the shell come first. Later duplicates and empty entries are dropped. */
export function mergePaths(shellPath: string, current: string | undefined, separator = path.delimiter): string {
  const seen = new Set<string>();
  return [...shellPath.split(separator), ...(current ?? '').split(separator)]
    .filter(entry => entry && !seen.has(entry) && seen.add(entry)).join(separator);
}

const marker = '__AGENT_ROOM_PATH__';

/** Reads the PATH a terminal would have from the user's login shell, or undefined if it can't. */
export function readShellPath(shell = process.env.SHELL || os.userInfo().shell || '/bin/sh'): Promise<string | undefined> {
  return new Promise(resolve => {
    execFile(shell, ['-ilc', `printf '%s' "${marker}$PATH${marker}"`],
      { encoding: 'utf8', timeout: 5000, env: { ...process.env, DISABLE_AUTO_UPDATE: 'true' } },
      (_error, stdout) => resolve(new RegExp(marker + '(.*?)' + marker, 's').exec(stdout ?? '')?.[1]?.trim() || undefined));
  });
}

/**
 * An app opened from the Dock or a desktop launcher on macOS or Linux starts with a short PATH,
 * so agent CLIs installed with Homebrew, npm or their own installers would not be found.
 */
export async function useShellPath(): Promise<void> {
  if (process.platform === 'win32') return;
  const shellPath = await readShellPath().catch(() => undefined);
  if (shellPath) process.env.PATH = mergePaths(shellPath, process.env.PATH);
}
