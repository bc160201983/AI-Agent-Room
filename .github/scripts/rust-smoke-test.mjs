// Starts the Rust app on an empty data folder and waits until it has made its first room, then checks that it keeps running.
//   node .github/scripts/rust-smoke-test.mjs <program>
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const program = process.argv[2];
if (!program || !fs.existsSync(program)) throw new Error('No program at ' + program);
const data = fs.mkdtempSync(path.join(os.tmpdir(), 'agent-room-start-'));
const child = spawn(program, ['--data', data], { env: { ...process.env, RUST_BACKTRACE: '1' } });
let log = '';
let exited = null;
child.stdout.on('data', chunk => { log += chunk; });
child.stderr.on('data', chunk => { log += chunk; });
child.on('error', error => { exited = String(error); });
child.on('exit', (code, signal) => { exited ??= code ?? signal; });

const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
const rooms = () => { try { return fs.readdirSync(path.join(data, 'rooms-v2')).filter(name => name.endsWith('.json')).length; } catch { return 0; } };
// A Mac can take a while to answer about its keychain.
for (let i = 0; i < 600 && !rooms() && exited === null; i++) await wait(500);
const made = rooms();
if (made) await wait(8000);
const ended = exited;
child.kill('SIGKILL');
await wait(500);
fs.rmSync(data, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });

if (ended !== null || !made) {
  console.log(log.split('\n').slice(-80).join('\n'));
  throw new Error(ended !== null ? 'The app ended early (' + ended + ')' : 'The app did not make its first room');
}
console.log('The app started, made its first room and kept running: ' + program);
process.exit(0);
