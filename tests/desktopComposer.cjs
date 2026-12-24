// Drives the message box with real key events: commands, mentions, menus, waiting messages, history and recovery.
const assert = require('node:assert/strict');
const {createHash} = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');

module.exports = async function composer({win, db, root, evaluate, click, pick, until, wait, snap, respond}) {
  const project = path.join(root, 'composer-project');
  fs.mkdirSync(path.join(project, 'src', 'cart'), {recursive: true});
  fs.writeFileSync(path.join(project, 'src', 'cart', 'total.ts'), 'TOTAL_SOURCE');
  fs.writeFileSync(path.join(project, 'src', 'totals.md'), 'TOTALS_NOTES');
  const room = await evaluate('window.agentRoom.rooms.create("Composer",' + JSON.stringify(project) + ')');
  const asked = [];
  let open = [];
  // When set, an agent's first step uses a tool, so it comes back for a second step.
  let toolFirst = false;
  respond((id, request) => new Promise((resolve, reject) => {
    asked.push({id, text: request.messages.filter(m => m.role === 'user').at(-1).content});
    const step = toolFirst && !request.messages.some(m => m.role === 'tool');
    open.push(() => resolve(step ? {text: 'Looking first', toolCalls: [{id: 'c1', name: 'read_file', arguments: {}, error: 'No path given'}], inputTokens: 1, outputTokens: 1}
      : {text: 'Reply ' + asked.length, toolCalls: [], inputTokens: 1, outputTokens: 1}));
    request.signal.addEventListener('abort', () => reject(request.signal.reason), {once: true});
  }));
  const box = '.prompt-box textarea';
  const value = () => evaluate(`document.querySelector('${box}').value`);
  const texts = selector => evaluate(`[...document.querySelectorAll('${selector}')].map(e=>e.innerText.trim())`);
  const last = () => asked.at(-1).text;
  async function key(keyCode, modifiers = []) {
    win.webContents.sendInputEvent({type: 'keyDown', keyCode, modifiers});
    // Chromium adds the line break and activates buttons from the char event.
    if (keyCode === 'Enter') win.webContents.sendInputEvent({type: 'char', keyCode, modifiers});
    win.webContents.sendInputEvent({type: 'keyUp', keyCode, modifiers});
    await wait(60);
  }
  async function type(text) {
    await evaluate(`document.querySelector('${box}').focus()`);
    await win.webContents.insertText(text);
    await wait(60);
  }
  async function reload() {
    const loaded = new Promise(resolve => win.webContents.once('did-finish-load', resolve));
    win.reload();
    await loaded;
    await until("document.querySelector('.room-header strong')?.textContent==='Composer' && !!document.querySelector('.agent-row .ready')");
  }
  const working = "!!document.querySelector('.activity') && !!document.querySelector('.send.stop')";
  const idle = "!document.querySelector('.activity')";
  const suggestions = '#suggestions:popover-open [role=option]';
  async function finish() {
    const count = asked.length;
    open.shift()();
    return count;
  }
  // The window shows a run as working before its request reaches the agent. Slower machines need the wait.
  async function reached(count) {
    for (let i = 0; i < 100 && asked.length < count; i++) await wait(50);
    assert.equal(asked.length, count);
  }
  async function lastIs(pattern) {
    for (let i = 0; i < 100 && !(asked.length && pattern.test(last())); i++) await wait(50);
    assert.match(last(), pattern);
  }

  win.setContentSize(1440, 900);
  // A hidden window has no focus, so the page would miss focus, blur and cursor events.
  win.webContents.debugger.attach();
  await win.webContents.debugger.sendCommand('Emulation.setFocusEmulationEnabled', {enabled: true});
  await reload();
  assert.equal(await evaluate('document.hasFocus()'), true);
  assert.equal(await evaluate(`document.activeElement === document.querySelector('${box}')`), true, 'A room opens ready to type');

  // Commands filter as you type, run from the keyboard and never reach the agents.
  await type('/');
  await until(`document.querySelectorAll('${suggestions}').length > 15`);
  await snap('Composer-Commands');
  await type('cou');
  await until(`document.querySelector('${suggestions}')?.innerText.startsWith('/council')`);
  await key('Enter');
  await until("document.querySelector('.mode-button').innerText.trim()==='Council'");
  assert.equal(await value(), '');
  await type('/lea');
  await key('Tab');
  await until("document.querySelector('.mode-button').innerText.trim()==='Lead'");
  await type('/comp');
  assert.ok(await evaluate(`document.querySelector('${suggestions}').getAttribute('aria-disabled')==='true'`));
  await key('Enter');
  assert.equal(await value(), '/comp', 'An unavailable command stays in the box');
  await key('Escape');
  assert.equal((await texts(suggestions)).length, 0);
  await evaluate(`document.querySelector('${box}').select()`);
  await key('Backspace');
  await type('/architecture');
  await key('Enter');
  await until("document.querySelector('.mode-button').innerText.trim()==='Council'");
  assert.match(await value(), /^Compare architectures/);
  await evaluate(`document.querySelector('${box}').select()`);
  await key('Backspace');
  assert.equal(asked.length, 0);

  // Menus open from the mouse or keyboard, move with the arrow keys and return to the box.
  await click('.mode-button');
  await until("document.activeElement.getAttribute('aria-checked')==='true' && document.activeElement.innerText.startsWith('Council')");
  await snap('Composer-Mode');
  await key('Down');
  assert.match(await evaluate('document.activeElement.innerText'), /^Pipeline/);
  await key('Home');
  await key('Enter');
  await until("document.querySelector('.mode-button').innerText.trim()==='Lead' && !document.querySelector('.menu[role=menu]:popover-open')");
  assert.ok(await evaluate(`document.activeElement === document.querySelector('${box}')`));
  await click('.agent-button');
  await until("!!document.querySelector('#agent-menu:popover-open .efforts')");
  await snap('Composer-Agent');
  await key('Escape');
  await until("!document.querySelector('.menu[role=menu]:popover-open')");
  await pick('.agent-button', 'ChatGPT');
  await until("document.querySelector('.agent-button').innerText.includes('ChatGPT')");
  await pick('.agent-button', 'High');
  await until("document.querySelector('.agent-button').innerText.includes('High')");
  assert.equal(db.getSettings().providers.chatgpt.reasoningEffort, 'high');
  await pick('.agent-button', 'Auto');
  await pick('.agent-button', 'Claude');
  await until("document.querySelector('.agent-button').innerText.trim()==='Claude'");
  // Only the effort levels an agent can use are offered. Ollama has none, so a saved level shows a note instead.
  await click('.agent-button');
  await until("!!document.querySelector('#agent-menu:popover-open .efforts')");
  assert.deepEqual(await texts('#agent-menu:popover-open .efforts [role^=menuitem]'), ['Auto', 'Low', 'Med', 'High', 'XHigh', 'Max']);
  await key('Escape');
  await until("!document.querySelector('.menu[role=menu]:popover-open')");
  const before = db.getSettings();
  db.saveSettings({...before, providers: {...before.providers, ollama: {...before.providers.ollama, enabled: true, reasoningEffort: 'high'}}});
  await reload();
  await pick('.agent-button', 'Ollama');
  await until("document.querySelector('.agent-button').innerText.trim()==='Ollama'");
  await click('.agent-button');
  await until("document.querySelector('#agent-menu:popover-open')?.innerText.includes('Ollama has no effort setting here.')");
  assert.ok(!await evaluate("!!document.querySelector('#agent-menu .efforts')"));
  await snap('Composer-NoEffort');
  await key('Escape');
  assert.equal(db.getSettings().providers.ollama.reasoningEffort, 'high');
  await pick('.agent-button', 'Claude');
  await until("document.querySelector('.agent-button').innerText.trim()==='Claude'");
  db.saveSettings(before);
  await reload();

  // Choosing a name that is already complete moves the cursor past it.
  await type('@claude hi');
  for (let i = 0; i < 3; i++) await key('Left');
  await until(`document.querySelector('${suggestions}')?.innerText.startsWith('@claude')`);
  await key('Enter');
  await type('X');
  await type('Y');
  assert.equal(await value(), '@claude XYhi');
  await evaluate(`document.querySelector('${box}').select()`);
  await key('Backspace');

  // Mentions pick an agent at the start of a message, and attach files anywhere.
  await type('@gem');
  await until(`document.querySelector('${suggestions}')?.innerText.startsWith('@gemini')`);
  await key('Enter');
  assert.equal(await value(), '@gemini ');
  await type('Check @total');
  await until(`document.querySelectorAll('${suggestions}').length === 2`);
  assert.deepEqual(await texts(suggestions + ' b'), ['total.ts', 'totals.md']);
  await snap('Composer-Files');
  await key('Down');
  await key('Up');
  await key('Enter');
  await until("!!document.querySelector('.attachment')");
  assert.equal(await value(), '@gemini Check src/cart/total.ts ');
  // Shift + Enter adds a line and a fast Enter after @ never sends a half-typed name.
  await key('Enter', ['shift']);
  assert.ok((await value()).endsWith('\n'), 'Shift + Enter adds a line');
  await type('thanks @cart');
  await key('Enter');
  assert.equal(asked.length, 0);
  await until(`document.querySelectorAll('${suggestions}').length > 0`);
  await key('Escape');
  await key('Enter');
  await until(working);
  await reached(1);
  assert.equal(asked[0].id, 'gemini');
  await lastIs(/TOTAL_SOURCE/);
  assert.equal(await value(), '');

  // Messages written during a run wait their turn, in order.
  for (const text of ['Second message', 'Third message', 'Fourth message']) { await type(text); await key('Enter'); }
  assert.deepEqual(await texts('.queue li > span'), ['Second message', 'Third message', 'Fourth message']);
  assert.equal(asked.length, 1);
  await snap('Composer-Waiting');
  await click('.queue li:nth-child(2) [aria-label="Remove waiting message"]');
  await key('Up');
  assert.equal(await value(), 'Fourth message', 'Up edits the last waiting message');
  await type(' edited');
  await key('Enter', ['control']);
  assert.deepEqual(await texts('.queue li > span'), ['Second message', 'Fourth message edited']);
  await finish();
  await until("document.querySelectorAll('.queue li').length===1 && " + working);
  await reached(2);
  await lastIs(/Second message/);

  // Escape stops the run and keeps what was waiting until you resume.
  await key('Escape');
  await until(idle + " && document.querySelector('.queue header')?.innerText.includes('Paused')");
  await wait(250);
  assert.equal(asked.length, 2);
  await snap('Composer-Paused');
  await click('.queue header button');
  await until(working + " && !document.querySelector('.queue')");
  await lastIs(/Fourth message edited/);
  open = [open.at(-1)];
  await finish();
  await until(idle);

  // Another room can work through its messages while you look elsewhere.
  await type('Background one');
  await key('Enter');
  await until(working);
  await type('Background two');
  await key('Enter');
  await click('.room-link:nth-of-type(2) button');
  assert.equal(await evaluate("!!document.querySelector('.queue')"), false);
  await finish();
  await reached(5);
  await lastIs(/Background two/);
  await finish();
  await click('.room-link:first-of-type button');
  await until(idle);

  // Up and Down walk through earlier messages.
  await evaluate(`document.querySelector('${box}').focus()`);
  await key('Up');
  assert.equal(await value(), 'Background two');
  await key('Up');
  assert.equal(await value(), 'Background one');
  await key('Down');
  await key('Down');
  assert.equal(await value(), '');
  await reached(5);

  // Escape also stops the run when nothing has the keyboard.
  await type('Stop from anywhere');
  await key('Enter');
  await until(working);
  // A window in front of the room keeps the keyboard: typing stays out of the box and Escape only closes the window.
  await type('Half a thought');
  const inFront = "!!document.querySelector('.overlay, .settings-overlay')";
  for (const shortcut of [',', '/', 'k']) {
    await key(shortcut, ['control']);
    await until(inFront + " && !!document.activeElement.closest('[role=dialog]')");
    await win.webContents.insertText('zz');
    await key('Tab');
    assert.ok(await evaluate("!document.activeElement.closest('.rail, .stage, .inspector')"), 'Tab stays out of the room behind the window');
    await key('Escape');
    await until('!(' + inFront + ')');
    assert.equal(await value(), 'Half a thought');
    assert.ok(await evaluate(`document.activeElement === document.querySelector('${box}')`), 'Closing the window goes back to the box');
  }
  assert.ok(await evaluate(working), 'Escape in a window leaves the agents working');
  await evaluate(`document.querySelector('${box}').select()`);
  await key('Backspace');
  await evaluate('document.activeElement.blur()');
  await key('Escape');
  await until(idle);
  await reached(6);

  // Send now passes a waiting message to the working agent. It reads it before its next step.
  toolFirst = true;
  open = [];
  await type('Rename the parser');
  await key('Enter');
  await until(working);
  // The sidebar shows the agent at work under the room.
  await until("/Thinking|Writing an answer/.test(document.querySelector('.agent-work')?.innerText ?? '')");
  for (const text of ['Call it reader', 'Then add tests']) { await type(text); await key('Enter'); }
  assert.deepEqual(await texts('.queue li > span'), ['Call it reader', 'Then add tests']);
  await click('.queue li:first-child [aria-label="Send to the agent now"]');
  await until("document.querySelector('.queue li:first-child .queue-next')?.innerText==='Agent reads this at its next step'");
  assert.equal(await evaluate("document.querySelectorAll('.queue li:first-child button').length"), 0, 'A sent message can no longer be edited');
  await snap('Composer-SendNow');
  await reached(7);
  await finish();
  // Its first step used a tool, so it asks again with the message added, and the run goes on.
  await until("document.querySelectorAll('.queue li').length===1 && " + working);
  await reached(8);
  await lastIs(/While you were working, the user sent this message[\s\S]*Call it reader/);
  await until("[...document.querySelectorAll('[aria-label=\"Messages you sent while it worked\"]')].some(e=>e.innerText.includes('Call it reader'))");
  await snap('Composer-SentWhileWorking');
  toolFirst = false;
  await finish();
  // The other one waited, and sends when the agent finishes.
  await until("!document.querySelector('.queue') && " + working);
  await lastIs(/Then add tests/);
  await finish();
  await until(idle);

  // A message the agent didn't reach sends when it finishes instead.
  await type('Short task');
  await key('Enter');
  await until(working);
  await type('Unread note');
  await key('Enter');
  await click('.queue li:first-child [aria-label="Send to the agent now"]');
  await until("!!document.querySelector('.queue li:first-child .queue-next')");
  await finish();
  await until("!document.querySelector('.queue') && " + working);
  await lastIs(/^Unread note$/);
  await finish();
  await until(idle);
  await reached(11);

  // Waiting messages are saved. After the app reopens they wait until you resume.
  await type('Before closing');
  await key('Enter');
  await until(working);
  await type('Saved for later');
  await key('Enter');
  const saved = () => (db.getQueues()[room.id] ?? []).map(q => q.text);
  const saving = async count => { for (let i = 0; i < 100 && saved().length !== count; i++) await wait(50); };
  await saving(1);
  assert.deepEqual(saved(), ['Saved for later']);
  assert.equal(JSON.stringify(db.getRoom(room.id)).includes('Saved for later'), false, 'The queue is kept apart from the room');
  await reload();
  await until("document.querySelector('.queue header')?.innerText.includes('Paused')");
  assert.deepEqual(await texts('.queue li > span'), ['Saved for later']);
  await snap('Composer-Restored');
  await finish();
  await wait(300);
  assert.equal(asked.length, 12, 'A restored queue does not send on its own');
  await click('.queue header button');
  await until("!document.querySelector('.queue') && " + working);
  await lastIs(/Saved for later/);
  await saving(0);
  assert.deepEqual(saved(), []);
  await finish();
  await until(idle);
  await reached(13);

  // Every menu stays on screen in the smallest window.
  win.setContentSize(850, 620);
  await wait(200);
  const fits = selector => evaluate(`(() => {
    const box = document.querySelector('${selector}:popover-open').getBoundingClientRect();
    return box.top >= 0 && box.left >= 0 && box.bottom <= innerHeight && box.right <= innerWidth && box.height > 60;
  })()`);
  for (const name of ['add', 'mode', 'agent', 'context']) {
    await click('.' + name + '-button');
    await until(`!!document.querySelector('#${name}-menu:popover-open [role^=menuitem]')`);
    assert.ok(await fits('#' + name + '-menu'), name + ' menu must fit');
    if (name === 'add') await snap('Composer-Add-Compact');
    await key('Escape');
  }
  await type('/');
  await until(`document.querySelectorAll('${suggestions}').length > 15`);
  assert.ok(await fits('#suggestions'));
  await key('Backspace');
  await type(Array.from({length: 60}, (_, i) => 'Line ' + i).join('\n'));
  assert.ok(await evaluate("document.querySelector('.send').getBoundingClientRect().bottom < innerHeight && document.querySelector('.stage').scrollWidth <= document.querySelector('.stage').clientWidth"));
  await wait(200);
  assert.equal(await evaluate("!!document.querySelector('.jump-latest')"), false, 'The latest message stays in view as the box grows');
  await snap('Composer-Long');
  await evaluate(`document.querySelector('${box}').select()`);
  await key('Backspace');

  // Small wheel steps can leave the latest message.
  const area = await evaluate("(() => { const b = document.querySelector('.timeline').getBoundingClientRect(); return {x: Math.round(b.x + b.width / 2), y: Math.round(b.y + b.height / 2)}; })()");
  for (let i = 0; i < 8; i++) {
    win.webContents.sendInputEvent({type: 'mouseWheel', ...area, deltaX: 0, deltaY: 20, canScroll: true});
    await wait(120);
  }
  const gap = await evaluate("(() => { const t = document.querySelector('.timeline'); return t.scrollHeight - t.scrollTop - t.clientHeight; })()");
  assert.ok(gap > 60, 'Slow scrolling must move away from the end, moved ' + gap);
  await until("!!document.querySelector('.jump-latest')");
  await click('.jump-latest');

  // Settings say what budget caps assume for an API model.
  await click('.rail-foot button');
  await until(`!!document.querySelector('[aria-label="Claude model"]')`);
  await evaluate("[...document.querySelectorAll('button')].find(b => b.innerText.trim() === 'API Key').click()");
  await until("document.body.innerText.includes('out per 1M tokens')");
  await evaluate(`document.querySelector('[aria-label="Claude model"]').select()`);
  await win.webContents.insertText('claude-unknown-9');
  await wait(60);
  await snap('Settings-Price');
  await key('Escape');

  // A room with two damaged copies no longer locks the others out.
  win.setContentSize(1440, 900);
  const lost = db.createRoom('Damaged');
  const file = path.join(root, 'rooms-v2', createHash('sha256').update(lost.id).digest('hex') + '.json');
  fs.writeFileSync(file, '{bad');
  fs.writeFileSync(file + '.bak', '{bad');
  await reload();
  await until("document.querySelector('.notice')?.innerText.includes('1 room could not be read')");
  await wait(200);
  assert.equal(await evaluate("!!document.querySelector('.jump-latest')"), false);
  await snap('Damaged-Room');
  await click('.notice button');
  await until("document.querySelector('.notice')?.innerText.includes('damaged files are kept')");
  assert.equal(fs.existsSync(file), false);
  assert.equal(fs.readdirSync(path.join(root, 'rooms-v2')).filter(name => name.endsWith('.damaged')).length, 2);
  await click('.notice [aria-label=Dismiss]');
  await reload();
  assert.equal(await evaluate("!!document.querySelector('.notice')"), false);
  assert.ok(db.getRoom(room.id));

  // The archive offers the same repair.
  const old = db.createRoom('Old room');
  db.deleteRoom(old.id);
  const stored = path.join(root, 'room-archive', createHash('sha256').update(old.id).digest('hex') + '.json');
  if (!fs.existsSync(stored + '.bak')) fs.copyFileSync(stored, stored + '.bak');
  fs.writeFileSync(stored, '{bad');
  await click('[aria-label="Archived rooms"]');
  await until("!!document.querySelector('.archive-issue')");
  await snap('Damaged-Archive');
  await click('.archive-issue button');
  await until("!document.querySelector('.archive-issue') && document.querySelector('.archive-dialog').innerText.includes('Old room')");
  await key('Escape');

  // With every room unreadable, the start screen restores the backups.
  const folder = path.join(root, 'rooms-v2');
  for (const name of fs.readdirSync(folder).filter(name => name.endsWith('.json'))) fs.writeFileSync(path.join(folder, name), '{bad');
  const loaded = new Promise(resolve => win.webContents.once('did-finish-load', resolve));
  win.reload();
  await loaded;
  await until("document.querySelector('.startup')?.innerText.includes('Restore backup')");
  assert.ok(!(await evaluate("document.querySelector('.startup').innerText")).includes('remote method'));
  await snap('Damaged-Start');
  await evaluate("[...document.querySelectorAll('.startup button')].find(b => b.innerText === 'Restore backup').click()");
  await until("document.querySelector('.notice')?.innerText.includes('from backup') && document.querySelectorAll('.room-link').length > 1");
  await click('.notice [aria-label=Dismiss]');
  respond(undefined);
  win.webContents.debugger.detach();
  console.log('Message box checked with commands, mentions, menus, waiting messages, stop, resume, history, small windows and damaged rooms.');
};
