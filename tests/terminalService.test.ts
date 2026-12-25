import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { forCommandPrompt } from '../electron/services/shell';
import { TerminalService } from '../electron/services/terminalService';

const windows = process.platform === 'win32';
const dirs: string[] = [];
afterEach(() => { for (const dir of dirs.splice(0)) fs.rmSync(dir, { recursive: true, force: true, maxRetries: 5 }); });
const folder = () => { const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'room-terminal-')); dirs.push(dir); return dir; };
const run = (command: string, options: { timeoutMs?: number; signal?: AbortSignal; cwd?: string } = {}) => new TerminalService().runCommand({ cwd: folder(), ...options, command });

describe('Commands', () => {
  it('run one after another with &&, and say how they ended', async () => {
    const both = await run('node -e "console.log(1)" && node -e "process.exit(3)"');
    expect([both.stdout.trim(), both.exitCode, both.killed]).toEqual(['1', 3, false]);
    expect((await run('node -e "process.exit(2)" && node -e "console.log(1)"')).stdout.trim()).toBe('');
  }, 30_000);

  it('end with the number that the program gave', async () => {
    const ends = async (command: string) => (await run(command)).exitCode;
    expect(await Promise.all([ends('node -e "process.exit(3)"'), ends('node -e "process.exit(0)"'), ends('node -e "process.exit(4)" # why')])).toEqual([3, 0, 4]);
    if (windows) expect(await Promise.all([ends('Get-Item nothing-here'), ends('Write-Output ok'), ends('node -e "process.exit(5)"; Write-Output ok')])).toEqual([1, 0, 0]);
  }, 30_000);

  it('keep text in other languages', async () => {
    const text = 'é ✓ اردو';
    expect((await run(windows ? `Write-Output '${text}'` : `echo '${text}'`)).stdout.trim()).toBe(text);
  }, 30_000);

  it('finish when they leave something running in the background, and when they are stopped', async () => {
    const cwd = folder();
    const stop = path.join(cwd, 'stop');
    fs.writeFileSync(path.join(cwd, 'wait.js'), "setInterval(() => { if (require('fs').existsSync('stop')) process.exit(); }, 50); setTimeout(() => process.exit(), 20000);");
    const start = Date.now();
    const left = await run(windows ? 'Start-Process -NoNewWindow node wait.js; Write-Output started' : 'node wait.js & echo started', { cwd });
    expect([left.stdout.trim(), left.exitCode, left.killed]).toEqual(['started', 0, false]);
    expect(Date.now() - start).toBeLessThan(15_000);
    fs.writeFileSync(stop, '');
    const slow = await run(windows ? 'Start-Sleep 30' : 'sleep 30', { timeoutMs: 700 });
    expect([slow.exitCode, slow.killed]).toEqual([null, true]);
  }, 40_000);

  it('go to the Command Prompt only when it reads them the same way', () => {
    for (const command of ['npm run lint && npm test', 'a || b', 'node -e "a" && dir']) expect(forCommandPrompt(command), command).toBe(true);
    for (const command of ['npm test', 'echo "a && b"', 'Get-ChildItem && npm test', "echo 'a' && b", 'npm test && Write-Host ok', 'cd $x && npm test', 'a && b; c'])
      expect(forCommandPrompt(command), command).toBe(false);
  });
});
