// Edits, new files, renames and deletes in an ordinary room, and carrying on after the step limit.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

module.exports = async function changes({win, db, root, evaluate, click, until, wait, snap, respond}) {
  const project = path.join(root, 'changes-project');
  fs.mkdirSync(project);
  const file = name => path.join(project, name);
  const original = Array.from({length: 40}, (_, i) => 'line ' + (i + 1)).join('\r\n') + '\r\n';
  fs.writeFileSync(file('notes.txt'), original);
  fs.writeFileSync(file('old.txt'), 'nobody reads this\n');
  fs.writeFileSync(file('utils.js'), 'export const one = 1;\n');
  const room = await evaluate('window.agentRoom.rooms.create("Changes",' + JSON.stringify(project) + ')');
  const call = (id, name, args) => ({id, name, arguments: args});
  const result = (text, toolCalls = []) => ({text, toolCalls, inputTokens: 1, outputTokens: 1});
  const saved = db.getSettings();
  db.saveSettings({...saved, maxToolSteps: 6, autoReviewEdits: false});
  const asked = [];
  let looping = false;
  respond(async (_id, request) => {
    const last = request.messages.at(-1);
    if (last.role === 'user') asked.push(last.content);
    if (looping) return request.tools ? result('', [call('l' + request.messages.length, 'list_files', {offset: request.messages.length})]) : result('I read half of the files. The rest is still to do.');
    if (last.role === 'tool') return result('Three things changed and one file can go.');
    return result('', [
      call('a', 'edit_file', {path: 'notes.txt', old_text: 'line 20', new_text: 'line twenty', explanation: 'Spell it out.'}),
      call('b', 'propose_file_edit', {path: 'new.txt', new_content: 'hello\nthere\n', explanation: 'Add a note.'}),
      call('c', 'rename_file', {path: 'utils.js', new_path: 'lib/numbers.js', explanation: 'Clearer name.'}),
      call('d', 'delete_file', {path: 'old.txt', explanation: 'Nothing reads it.'}),
    ]);
  });
  const send = async text => {
    await evaluate(`(() => {
      const input = document.querySelector('.prompt-box textarea');
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(input, ${JSON.stringify(text)});
      input.dispatchEvent(new Event('input', {bubbles: true}));
    })()`);
    await until("!!document.querySelector('.send:not(:disabled):not(.stop)')");
    await click('.send');
  };
  const idle = "!document.querySelector('.activity')";

  win.setContentSize(1440, 900);
  const loaded = new Promise(resolve => win.webContents.once('did-finish-load', resolve));
  win.reload();
  await loaded;
  await until("document.querySelector('.room-header strong')?.textContent==='Changes' && !!document.querySelector('.agent-row .ready')");
  await send('Tidy up');
  await until("document.querySelectorAll('.inline-change').length === 4 && " + idle);
  const cards = await evaluate("[...document.querySelectorAll('.inline-change')].map(c => c.innerText.replace(/\\s+/g, ' '))");
  const card = name => cards.find(c => c.includes(name));
  assert.match(card('notes.txt'), /\+1 −1/);
  assert.match(card('new.txt'), /New file .*\+2/);
  assert.match(card('utils.js'), /Rename utils\.js → lib\/numbers\.js/);
  assert.match(card('old.txt'), /Delete .*Approve & Delete/);
  assert.ok(fs.existsSync(file('old.txt')) && !fs.existsSync(file('new.txt')), 'Nothing changes before approval');
  await evaluate("document.querySelector('.apply-all').scrollIntoView({block: 'start'})");
  await snap('Changes-Waiting');
  await click('.apply-all button');
  await until("document.body.innerText.includes('Applied 4 changes')");
  assert.equal(fs.readFileSync(file('notes.txt'), 'utf8'), original.replace('line 20', 'line twenty'), 'Windows line endings stay');
  assert.equal(fs.readFileSync(file('lib/numbers.js'), 'utf8'), 'export const one = 1;\n');
  assert.deepEqual([fs.existsSync(file('old.txt')), fs.existsSync(file('utils.js')), fs.existsSync(file('new.txt'))], [false, false, true]);
  await snap('Changes-Applied');
  for (const name of ['old.txt', 'utils.js']) {
    await evaluate(`[...document.querySelectorAll('.inline-change')].find(c => c.innerText.includes(${JSON.stringify(name)})).querySelector('button[title^="Put this"]').click()`);
    await until(`[...document.querySelectorAll('.inline-change')].find(c => c.innerText.includes(${JSON.stringify(name)})).innerText.toLowerCase().includes('reverted')`);
  }
  assert.deepEqual([fs.readFileSync(file('old.txt'), 'utf8'), fs.existsSync(file('utils.js')), fs.existsSync(file('lib/numbers.js'))], ['nobody reads this\n', true, false]);

  // At the limit the agent says where it got to, and Continue gives it more steps.
  looping = true;
  await send('Read every file');
  await until("!!document.querySelector('.step-limit button') && " + idle);
  assert.match(await evaluate("document.querySelector('.step-limit').innerText"), /limit of 6 steps for one message/);
  // The chat may still be scrolling on a slower machine.
  const inView = "document.querySelector('.step-limit').getBoundingClientRect().bottom < document.querySelector('.timeline').getBoundingClientRect().bottom";
  await until(inView).catch(() => {});
  assert.ok(await evaluate(inView), 'Sending scrolls to the new message');
  await snap('Step-Limit');
  looping = false;
  await click('.step-limit button');
  await until("document.querySelectorAll('.step-limit').length === 1 && !document.querySelector('.step-limit button') && " + idle);
  assert.match(asked.at(-1), /Continue from where you stopped/);

  // The limit can be changed in Settings.
  await click('.rail-foot button');
  await evaluate("[...document.querySelectorAll('button')].find(b => /collaboration/i.test(b.innerText)).click()");
  await until("document.querySelector('#max-tool-steps')?.value === '6'");
  await snap('Settings-Steps');
  await evaluate("[...document.querySelectorAll('button')].find(b => b.innerText === 'Cancel').click()");
  await wait(100);
  // Continuing asked for all four again. Two no longer fit the files, so only the reverted ones came back.
  assert.deepEqual(db.getRoom(room.id).diffProposals.slice(0, 2).map(p => [p.filePath, p.status]).sort(), [['old.txt', 'pending'], ['utils.js', 'pending']]);
  assert.equal(db.getRoom(room.id).diffProposals.length, 6);
  db.saveSettings(saved);
  respond(undefined);
  console.log('Edits, new files, renames and deletes wait, apply together and revert. The step limit offers Continue.');
};
