import { spawn, type ChildProcess } from 'node:child_process';

// Programs often start others that do the work, such as npm's launchers. On macOS and Linux each one we start
// leads its own group, so the whole group can be ended.
export const ownGroup = process.platform !== 'win32';

// Ends a program and everything it started.
export function stopTree(child: Pick<ChildProcess, 'pid'>) {
  const { pid } = child;
  if (!pid) return;
  if (process.platform === 'win32') {
    spawn('taskkill', ['/pid', String(pid), '/T', '/F'], { windowsHide: true }).on('error', () => { try { process.kill(pid); } catch { /* It already ended. */ } });
    return;
  }
  try { process.kill(-pid, 'SIGKILL'); } catch {
    try { process.kill(pid, 'SIGKILL'); } catch { /* It already ended. */ }
  }
}
