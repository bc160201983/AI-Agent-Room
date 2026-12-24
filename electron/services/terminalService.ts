import { ChildProcess, spawn } from 'node:child_process';
import crypto from 'node:crypto';
import { StringDecoder } from 'node:string_decoder';
import { TerminalResult } from '../../shared/types';
import { commandEnv, isCommandPrompt, shellFor } from './shell';
import { ownGroup, stopTree } from './stopProcess';

// How long a command that has ended may keep its output open. A server it started in the background holds on to it.
const DRAIN_MS = 2000;
// How long to wait for a command to go after it was stopped.
const GIVE_UP_MS = 10_000;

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
  // Lets a stopped command finish even if something it started still holds its output.
  private readonly endings = new Map<string, () => void>();

  runCommand(options: RunCommandOptions): Promise<TerminalResult> {
    options.signal?.throwIfAborted();
    const runId = options.runId || crypto.randomUUID();
    const start = Date.now();

    return new Promise((resolve) => {
      const shell = shellFor(options.command);
      const child = spawn(shell.program, shell.args(options.command), {
        cwd: options.cwd,
        env: commandEnv(),
        windowsHide: true,
        windowsVerbatimArguments: isCommandPrompt(shell),
        detached: ownGroup,
      });

      this.activeProcesses.set(runId, child);

      let stdout = '';
      let stderr = '';
      let settled = false;
      let killed = false;
      let waiting: ReturnType<typeof setTimeout> | undefined;
      const onAbort = () => {
        killed = true;
        this.killProcess(runId);
      };
      const finish = (exitCode: number | null) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        clearTimeout(waiting);
        options.signal?.removeEventListener('abort', onAbort);
        this.activeProcesses.delete(runId);
        this.endings.delete(runId);
        const stopped = this.stopped.delete(runId) || killed;
        resolve({ runId, command: options.command, exitCode: stopped ? null : exitCode, stdout, stderr, durationMs: Date.now() - start, killed: stopped });
      };
      const finishWithin = (ms: number, exitCode: number | null) => {
        clearTimeout(waiting);
        waiting = setTimeout(() => finish(exitCode), ms);
      };
      this.endings.set(runId, () => finishWithin(GIVE_UP_MS, null));
      options.signal?.addEventListener('abort', onAbort, { once: true });

      const timer =
        options.timeoutMs && options.timeoutMs > 0
          ? setTimeout(() => {
              killed = true;
              this.killProcess(runId);
            }, options.timeoutMs)
          : undefined;

      // After the end these keep reading, so a background program that still writes isn't blocked. Nothing is kept.
      const [outText, errText] = [new StringDecoder('utf8'), new StringDecoder('utf8')];
      child.stdout?.on('data', (chunk: Buffer) => {
        const text = outText.write(chunk);
        if (settled || !text) return;
        stdout = (stdout + text).slice(-100_000);
        options.onChunk?.('stdout', text);
      });

      child.stderr?.on('data', (chunk: Buffer) => {
        const text = errText.write(chunk);
        if (settled || !text) return;
        stderr = (stderr + text).slice(-100_000);
        options.onChunk?.('stderr', text);
      });

      child.on('error', (err) => {
        stderr += `\n${err.message}`;
        finish(1);
      });
      child.on('exit', (code) => finishWithin(DRAIN_MS, code));
      child.on('close', (code) => finish(code));
    });
  }

  killProcess(runId: string): boolean {
    const child = this.activeProcesses.get(runId);
    if (!child || !child.pid) return false;
    this.stopped.add(runId);
    stopTree(child);
    this.activeProcesses.delete(runId);
    this.endings.get(runId)?.();
    return true;
  }

  killAll(): void {
    for (const [id, child] of this.activeProcesses.entries()) {
      stopTree(child);
      this.activeProcesses.delete(id);
    }
  }
}
