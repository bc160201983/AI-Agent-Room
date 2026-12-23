import { ChildProcess, spawn } from 'node:child_process';
import crypto from 'node:crypto';
import { TerminalResult } from '../../shared/types';

export interface RunCommandOptions {
  cwd: string;
  command: string;
  signal?: AbortSignal;
  runId?: string;
  timeoutMs?: number;
  onChunk?: (stream: 'stdout' | 'stderr', text: string) => void;
}

export class TerminalService {
  private readonly stopped = new Set<string>();
  private readonly activeProcesses = new Map<string, ChildProcess>();

  runCommand(options: RunCommandOptions): Promise<TerminalResult> {
    options.signal?.throwIfAborted();
    const runId = options.runId || crypto.randomUUID();
    const start = Date.now();

    return new Promise((resolve) => {
      const isWin = process.platform === 'win32';
      const shellBin = isWin ? 'powershell.exe' : '/bin/sh';
      const shellArgs = isWin
        ? ['-NoProfile', '-NonInteractive', '-Command', options.command]
        : ['-c', options.command];

      const child = spawn(shellBin, shellArgs, {
        cwd: options.cwd,
        env: process.env,
        windowsHide: true,
        detached: !isWin,
      });

      this.activeProcesses.set(runId, child);

      let stdout = '';
      let stderr = '';
      let settled = false;
      let killed = false;
      const onAbort = () => {
        killed = true;
        this.killProcess(runId);
      };
      options.signal?.addEventListener('abort', onAbort, { once: true });
      child.once('close', () => options.signal?.removeEventListener('abort', onAbort));

      const timer =
        options.timeoutMs && options.timeoutMs > 0
          ? setTimeout(() => {
              killed = true;
              this.killProcess(runId);
            }, options.timeoutMs)
          : undefined;

      child.stdout?.on('data', (chunk: Buffer) => {
        const text = chunk.toString('utf8');
        stdout = (stdout + text).slice(-100_000);
        options.onChunk?.('stdout', text);
      });

      child.stderr?.on('data', (chunk: Buffer) => {
        const text = chunk.toString('utf8');
        stderr = (stderr + text).slice(-100_000);
        options.onChunk?.('stderr', text);
      });

      child.on('error', (err) => {
        if (settled) return;
        settled = true;
        if (timer) clearTimeout(timer);
        this.activeProcesses.delete(runId);
        stderr += `\n${err.message}`;
        resolve({
          runId,
          command: options.command,
          exitCode: 1,
          stdout,
          stderr,
          durationMs: Date.now() - start,
          killed: this.stopped.delete(runId) || killed,
        });
      });

      child.on('close', (code) => {
        if (settled) return;
        settled = true;
        if (timer) clearTimeout(timer);
        this.activeProcesses.delete(runId);
        resolve({
          runId,
          command: options.command,
          exitCode: code,
          stdout,
          stderr,
          durationMs: Date.now() - start,
          killed: this.stopped.delete(runId) || killed,
        });
      });
    });
  }

  killProcess(runId: string): boolean {
    const child = this.activeProcesses.get(runId);
    if (!child || !child.pid) return false;
    this.stopped.add(runId);
    this.killPidTree(child.pid);
    this.activeProcesses.delete(runId);
    return true;
  }

  killAll(): void {
    for (const [id, child] of this.activeProcesses.entries()) {
      if (child.pid) {
        this.killPidTree(child.pid);
      }
      this.activeProcesses.delete(id);
    }
  }

  private killPidTree(pid: number): void {
    if (process.platform === 'win32') {
      spawn('taskkill', ['/pid', String(pid), '/T', '/F'], { windowsHide: true });
    } else {
      try {
        process.kill(-pid, 'SIGKILL');
      } catch {
        try {
          process.kill(pid, 'SIGKILL');
        } catch {
          // ignore
        }
      }
    }
  }
}
