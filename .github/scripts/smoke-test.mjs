// Starts the packaged app from release/ and waits until its window shows the sidebar.
// Fails if the app exits, logs a startup error, or doesn't show its window in time.
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const release = path.resolve('release');
const app = {
  win32: path.join(release, 'win-unpacked', 'AI Agent Room.exe'),
  darwin: path.join(release, process.arch === 'arm64' ? 'mac-arm64' : 'mac', 'AI Agent Room.app', 'Contents', 'MacOS', 'AI Agent Room'),
  linux: path.join(release, 'linux-unpacked', 'ai-agent-room'),
}[process.platform];
if (!app || !fs.existsSync(app)) throw new Error('No packaged app at ' + app);

const port = 9333;
// The unpacked Linux build has no setuid sandbox helper, which only the .deb installs.
const args = [`--remote-debugging-port=${port}`, ...(process.platform === 'linux' ? ['--no-sandbox'] : [])];
const child = spawn(app, args, { env: { ...process.env, ELECTRON_ENABLE_LOGGING: '1' } });
let log = '';
let exited = null;
child.stdout.on('data', chunk => { log += chunk; });
child.stderr.on('data', chunk => { log += chunk; });
child.on('exit', code => { exited = code ?? 'signal'; });

const problems = /Error occurred in handler|Cannot find module|App threw an error|Unable to load preload|Uncaught /;
const wait = ms => new Promise(resolve => setTimeout(resolve, ms));

async function evaluate(target, expression, awaitPromise = false) {
  const socket = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => { socket.onopen = resolve; socket.onerror = reject; });
  const answer = new Promise(resolve => { socket.onmessage = event => resolve(JSON.parse(event.data)); });
  socket.send(JSON.stringify({ id: 1, method: 'Runtime.evaluate', params: { expression, returnByValue: true, awaitPromise } }));
  const reply = await Promise.race([answer, wait(30_000).then(() => ({ result: { result: { value: 'timed out' } } }))]);
  socket.close();
  return reply.result?.result?.value;
}

let shown = false;
let updateCheck = 'not run';
try {
  for (let i = 0; i < 90 && !shown && exited === null && !problems.test(log); i++) {
    await wait(1000);
    const targets = await fetch(`http://127.0.0.1:${port}/json/list`).then(r => r.json()).catch(() => []);
    const page = targets.find(t => t.type === 'page' && /index\.html/.test(t.url));
    if (page) shown = await evaluate(page, "document.title + ' | ' + document.body.innerText")
      .then(text => typeof text === 'string' && text.includes('New room')).catch(() => false);
    // A real update check against GitHub, for the log only: before the first release there is nothing to find.
    if (shown) updateCheck = await evaluate(page, "window.agentRoom.appUpdates.check().then(u => JSON.stringify(u))", true).catch(error => String(error));
  }
} finally {
  if (process.platform === 'win32') {
    try { execFileSync('taskkill', ['/PID', String(child.pid), '/T', '/F'], { stdio: 'ignore' }); } catch { /* already gone */ }
  } else {
    child.kill('SIGKILL');
  }
}

const found = log.match(problems);
if (found || !shown || exited !== null) {
  console.log(log.split('\n').slice(-80).join('\n'));
  throw new Error(found ? 'Startup error: ' + found[0] : exited !== null ? 'The app exited early (' + exited + ')' : 'The window never showed the sidebar');
}
console.log('The packaged app started and showed its window: ' + app);
console.log('Update check: ' + updateCheck);
// Helper processes can hold the output pipes open for a moment after the app is stopped.
process.exit(0);
