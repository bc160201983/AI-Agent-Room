// Turns a room with a conversation into a workstream in the real window, and checks the work then runs as a workstream.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

module.exports = async function convert({win, db, root, evaluate, click, until, wait, snap, respond}) {
  const project = path.join(root, 'notes-app');
  fs.mkdirSync(path.join(project, 'src'), {recursive: true});
  fs.writeFileSync(path.join(project, 'src', 'save.js'), 'module.exports = (draft, old) => old;\n');
  const room = await evaluate('window.agentRoom.rooms.create("Notes",' + JSON.stringify(project) + ')');
  // This room runs commands without asking, so the workstream starts with Full access.
  await evaluate(`window.agentRoom.rooms.update(${JSON.stringify(room.id)}, {autoCommands: true})`);

  const has = text => `document.body.innerText.includes(${JSON.stringify(text)})`;
  const text = selector => evaluate(`document.querySelector(${JSON.stringify(selector)}).innerText`);
  const button = label => evaluate(`(() => {
    const found = [...document.querySelectorAll('button')].find(b => b.innerText.trim() === ${JSON.stringify(label)});
    if (!found) throw new Error('No button named ' + ${JSON.stringify(label)});
    found.click();
  })()`).then(() => wait(100));
  const fill = (selector, value) => evaluate(`(() => {
    const input = document.querySelector(${JSON.stringify(selector)});
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(input), 'value').set.call(input, ${JSON.stringify(value)});
    input.dispatchEvent(new Event(input.tagName === 'SELECT' ? 'change' : 'input', {bubbles: true}));
  })()`).then(() => wait(60));
  const actions = async () => {
    await click('[aria-label="Room actions"]');
    await until("!!document.querySelector('.popup.actions')");
    return evaluate("[...document.querySelectorAll('.popup.actions button')].map(b => b.innerText.trim())");
  };

  let id = 0;
  const call = (name, args = {}) => ({id: 'c' + ++id, name, arguments: args});
  const result = (text, ...toolCalls) => ({text, toolCalls, inputTokens: 500, outputTokens: 60, costUsd: .01});
  let planned;
  let rounds = 0;
  respond(async (_provider, request) => {
    if (request.systemPrompt.includes('You are the ORCHESTRATOR')) {
      rounds++;
      if (rounds === 1) {
        planned = request;
        return result('The chat above found the cause.', call('add_tasks', {tasks: 'Save the new draft | save() returns the old value. Return the draft.'}));
      }
      if (rounds === 2) return result('', call('run_task', {task: 1, instructions: 'In src/save.js, return the draft instead of the old value.'}));
      return result('Saving now keeps the last edit.');
    }
    if (request.messages[0].content.startsWith('You are working on one task')) {
      if (request.messages.some(m => m.role === 'tool')) return result('save() now returns the draft.');
      return result('', call('edit_file', {path: 'src/save.js', old_text: '=> old;', new_text: '=> draft;', explanation: 'Return the draft.'}));
    }
    return result('`save()` in `src/save.js` returns the old value, so your last edit is dropped.');
  });

  win.setContentSize(1440, 900);
  const loaded = new Promise(resolve => win.webContents.once('did-finish-load', resolve));
  win.reload();
  await loaded;
  await until("document.querySelector('.room-header strong')?.textContent==='Notes' && !!document.querySelector('.agent-row .ready')");

  // An ordinary conversation first.
  await evaluate(`(() => {
    const input = document.querySelector('.prompt-box textarea');
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(input, 'Why does saving lose my last edit?');
    input.dispatchEvent(new Event('input', {bubbles: true}));
  })()`);
  await until("!!document.querySelector('.send:not(:disabled):not(.stop)')");
  await click('.send');
  await until("!document.querySelector('.activity') && " + has('returns the old value, so your last edit is dropped'));
  assert.ok(await evaluate("!!document.querySelector('.auto-commands')"));

  // Room actions offer the change. The setup starts from the room.
  assert.ok((await actions()).includes('Turn into workstream'));
  await button('Turn into workstream');
  await until("document.querySelector('#stream-title')?.innerText === 'Turn into workstream'");
  assert.match(await text('.stream-intro'), /This room’s conversation stays, and the orchestrator reads it as background\./);
  await button('Continue');
  assert.equal(await evaluate("document.querySelector('[aria-label=\"Workstream name\"]').value"), 'Notes');
  assert.match(await text('.folder-field'), /notes-app/);
  assert.match(await text('.stream-dialog .autonomy-button'), /Full access/);
  await fill('.stream-dialog textarea', 'Make saving keep the last edit.');
  await snap('Convert-Setup');
  await evaluate("document.querySelector('.stream-dialog .primary').click()");

  // The same room is now a workstream. The chat above stays, and the orchestrator reads it.
  await until("!document.querySelector('.stream-dialog') && !document.querySelector('.activity') && " + has('Saving now keeps the last edit.'));
  const saved = db.getRoom(room.id);
  assert.equal(saved.workstream.autonomy, 'full');
  assert.equal(saved.autoCommands, undefined);
  assert.ok(saved.workstream.since);
  assert.equal(saved.messages[0].content, 'Why does saving lose my last edit?');
  assert.deepEqual(saved.workstream.tasks.map(t => t.status), ['done']);
  assert.match(fs.readFileSync(path.join(project, 'src', 'save.js'), 'utf8'), /=> draft;/);
  assert.match(planned.systemPrompt, /This workstream started from a room\./);
  assert.match(planned.messages.map(m => m.content).join('\n'), /Why does saving lose my last edit\?[\s\S]*returns the old value[\s\S]*Make saving keep the last edit\./);
  assert.equal(db.listRooms().filter(r => r.name === 'Notes').length, 1, 'No second room is made');

  // The sidebar lists it under Workstreams, and the chat marks where it changed.
  assert.ok(await evaluate("[...document.querySelectorAll('.rooms.streams .room-link')].some(r => r.innerText.includes('Notes'))"));
  assert.ok(await evaluate("![...document.querySelectorAll('.rooms:not(.streams) .room-link')].some(r => r.innerText.includes('Notes'))"));
  assert.ok(await evaluate(`(() => {
    const marker = document.querySelector('[aria-label="Became a workstream"]');
    const before = [...document.querySelectorAll('.thread-content *')].find(e => e.children.length === 0 && e.textContent.includes('Why does saving lose'));
    const goal = [...document.querySelectorAll('.thread-content *')].find(e => e.children.length === 0 && e.textContent === 'Make saving keep the last edit.');
    return marker && before && goal
      && (before.compareDocumentPosition(marker) & Node.DOCUMENT_POSITION_FOLLOWING)
      && (marker.compareDocumentPosition(goal) & Node.DOCUMENT_POSITION_FOLLOWING);
  })()`), 'The marker sits between the earlier chat and the goal');
  assert.ok(await evaluate("!document.querySelector('.auto-commands') && !!document.querySelector('.goal-bar')"));
  await evaluate("document.querySelector('[aria-label=\"Became a workstream\"]').scrollIntoView({block: 'center'})");
  await wait(200);
  await snap('Convert-Done');

  // Room actions now offer the workstream's settings instead.
  const now = await actions();
  assert.ok(!now.includes('Turn into workstream') && now.includes('Workstream settings'));
  await click('[aria-label="Room actions"]');
  respond(undefined);
  console.log('A room with a conversation turns into a workstream, keeps its chat and runs as a workstream.');
};
