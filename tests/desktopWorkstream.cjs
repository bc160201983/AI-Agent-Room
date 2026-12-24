// Runs a whole workstream in the real window: setup, tasks, autonomy, stopping, the side chat and every task view.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

module.exports = async function workstream({win, db, root, evaluate, click, pick, until, wait, snap, respond}) {
  const project = path.join(root, 'shop');
  fs.mkdirSync(path.join(project, 'src'), {recursive: true});
  const file = name => path.join(project, 'src', name);
  fs.writeFileSync(file('cart.ts'), 'export function total(items) {\n  return items.length;\n}\n');
  fs.writeFileSync(file('legacy.ts'), 'export const old = true;\n');
  fs.writeFileSync(file('format.ts'), 'export const money = value => "$" + value;\n');
  await evaluate('window.agentRoom.rooms.create("Shop",' + JSON.stringify(project) + ')');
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
  const fits = () => evaluate(`(() => {
    const stage = document.querySelector('.stage');
    return stage.scrollWidth <= stage.clientWidth && document.documentElement.scrollWidth <= innerWidth;
  })()`);

  let id = 0;
  const call = (name, args = {}) => ({id: 'w' + ++id, name, arguments: args});
  const result = (text, ...toolCalls) => ({text, toolCalls, inputTokens: 900, outputTokens: 120, costUsd: .02});
  const rounds = {};
  const seen = [];
  let hold, holdSide, holdNote, continued = false, noteSeen = false, agentGotNote = false;
  const note = 'Keep a copy of the old file in backup/.';
  respond(async (provider, request) => {
    const part = request.systemPrompt.includes('in a side chat') ? 'side' : request.systemPrompt.includes('You are the ORCHESTRATOR') ? 'plan' : 'work';
    seen.push(part + ' ' + provider);
    const round = rounds[part] = (rounds[part] ?? 0) + 1;
    const stopped = new Promise((_, reject) => request.signal.addEventListener('abort', () => reject(request.signal.reason), {once: true}));
    stopped.catch(() => {});
    if (part === 'side') {
      if (round === 2) await Promise.race([new Promise(resolve => { holdSide = resolve; }), stopped]);
      return result('**One task is finished.** The cart now adds prices. I have not checked the formatting yet.');
    }
    if (part === 'plan') {
      if (continued) {
        const again = rounds.again = (rounds.again ?? 0) + 1;
        if (again === 1) {
          // Waits while the test sends a message with Send now.
          await Promise.race([new Promise(resolve => { holdNote = resolve; }), stopped]);
          return result('', call('run_task', {task: 2, instructions: 'Delete src/legacy.ts. Nothing imports it.'}));
        }
        if (again === 2) {
          noteSeen = request.messages.at(-1).content.includes(note);
          return result('', call('run_task', {task: 3, instructions: 'Check how amounts are formatted.'}));
        }
        if (again === 3) return result('', call('update_task', {task: 3, status: 'blocked', note: 'I need to know which currency the shop uses.'}));
        return result('The cart total is fixed and the unused file is ready to delete. Which currency should prices use?');
      }
      if (round === 1) return result('I will read the cart code first.', call('read_file', {path: 'src/cart.ts'}), call('search_in_files', {query: 'legacy'}));
      if (round === 2) return result('', call('add_tasks', {tasks: 'Add up prices in the cart | total() returns the number of items. It must add their prices and return 0 for an empty cart.\nRemove the unused legacy file | Nothing imports src/legacy.ts.\nShow prices in the right currency | Check the format used at checkout.'}));
      if (round === 3) return result('', call('run_task', {task: 1, instructions: 'Change total() in src/cart.ts to add item prices.'}));
      if (round === 4) return result('The change is right. Next I will check that the project still runs.', call('run_command', {command: 'echo checked'}));
      return result('', call('run_task', {task: 2, instructions: 'Delete src/legacy.ts.'}));
    }
    if (continued) {
      if (request.messages.some(m => m.content.includes(note))) agentGotNote = true;
      const again = rounds.workAgain = (rounds.workAgain ?? 0) + 1;
      if (again === 1) return result('', call('delete_file', {path: 'src/legacy.ts', explanation: 'Nothing imports it.'}));
      return result(again === 2 ? 'I asked to delete `src/legacy.ts`.' : 'I could not find which currency to use.');
    }
    if (round === 1) return result('', call('edit_file', {path: 'src/cart.ts', old_text: '  return items.length;', new_text: '  return items.reduce((sum, item) => sum + item.price, 0);', explanation: 'Add up item prices.'}));
    if (round === 2) return result('`total()` in `src/cart.ts` now adds the price of each item and returns 0 for an empty cart.');
    await Promise.race([new Promise(resolve => { hold = resolve; }), stopped]);
    return result('Finished.');
  });

  win.setContentSize(1440, 900);
  const loaded = new Promise(resolve => win.webContents.once('did-finish-load', resolve));
  win.reload();
  await loaded;
  await until("document.querySelector('.room-header strong')?.textContent==='Shop' && document.querySelectorAll('.agent-row .ready').length===3");
  assert.ok(await evaluate("!!document.querySelector('.stream-offer')"));
  await snap('Workstream-Welcome');

  // Setup: choose a kind, go back without losing the goal, and start.
  await click('[aria-label="New workstream"]');
  await until("!!document.querySelector('.stream-dialog[open] .template :checked')");
  await snap('Workstream-Templates');
  await evaluate("document.querySelectorAll('.template input')[1].click()");
  await button('Continue');
  assert.match(await evaluate("document.querySelector('.stream-dialog textarea').value"), /bugs, security risks/);
  await button('Back');
  await evaluate("document.querySelectorAll('.template input')[2].click()");
  await button('Continue');
  assert.equal(await evaluate("document.querySelector('.stream-dialog textarea').value"), '');
  assert.ok(await evaluate("document.activeElement === document.querySelector('.stream-dialog textarea')"));
  await button('Start workstream');
  assert.match(await text('.stream-error'), /Describe the goal/);
  await fill('.stream-dialog textarea', 'Fix the cart total, remove code nobody uses and show prices in the right currency. Every change must keep checkout working.');
  await fill('.stream-dialog .stream-name input', 'Checkout cleanup');
  await click('.check-field input');
  await until("document.querySelectorAll('.stream-dialog select').length === 5");
  // This folder is not a Git repository, so agents work one at a time on the folder itself.
  await until("document.querySelector('.branch-picks small')?.innerText.includes('isn’t a Git repository')");
  assert.ok(await evaluate("document.querySelector('[aria-label=\"Agents at once\"]').disabled"));
  assert.equal(await evaluate("[...document.querySelectorAll('.branch-picks input[type=radio]')].filter(r => r.disabled).length"), 2);
  await fill('[aria-label="Agent model"]', await evaluate("[...document.querySelectorAll('[aria-label=\"Agent model\"] option')].find(o => o.value.startsWith('chatgpt/')).value"));
  await fill('[aria-label="Orchestrator effort"]', 'high');
  await click('.stream-dialog .autonomy-button');
  await until("!!document.querySelector('#stream-autonomy:popover-open')");
  await snap('Workstream-Autonomy');
  await evaluate("[...document.querySelectorAll('#stream-autonomy [role^=menuitem]')][0].click()");
  await snap('Workstream-Setup');
  await button('Start workstream');

  // It opens running, asks before the command at Low autonomy and applies the edit by itself.
  await until("document.querySelector('.room-header strong')?.textContent==='Checkout cleanup' && !!document.querySelector('.goal-bar')");
  await until("!!document.querySelector('.command-approval')");
  assert.match(fs.readFileSync(file('cart.ts'), 'utf8'), /item\.price/);
  assert.match(await text('.goal-tasks'), /1 of 3 done/);
  assert.ok(await evaluate("!!document.querySelector('.tasks-panel')"), 'The task list opens with the workstream');
  await until("!document.querySelector('.command-approval .approve').disabled");
  await snap('Workstream-Running');
  // More autonomy applies straight away, and the rows already on screen stay there.
  const rows = await evaluate("document.querySelectorAll('.work-event').length");
  await pick('.autonomy-button', 'Medium');
  await until("document.querySelector('.autonomy-button').innerText.includes('Medium')");
  assert.ok(await evaluate("document.querySelectorAll('.work-event').length") >= rows, 'Activity must not disappear');
  await click('.command-approval .approve');
  await until("!!document.querySelector('.task-state.doing')");
  while (!hold) await wait(20);
  // The sidebar shows which agent is on which task.
  await until("document.querySelector('.agent-work')?.innerText.includes('TASK-2 · Remove the unused legacy file')");
  assert.match(await text('.agent-work'), /ChatGPT/);
  await evaluate("[...document.querySelectorAll('.work-target')].find(b => b.innerText.includes('echo checked')).click()");
  await until("document.querySelector('.work-output')?.innerText.includes('checked')");
  assert.match(await evaluate("document.querySelector('.work-output').innerText"), /\$ echo checked\s+checked/);

  // The context meter says that a full chat takes care of itself.
  await click('.context-button');
  await until("!!document.querySelector('#context-menu:popover-open')");
  assert.match(await text('#context-menu'), /older messages are summarized automatically\. Agents keep working\./);
  await snap('Workstream-Context');
  await evaluate("document.querySelector('#context-menu').hidePopover()");

  // The side chat answers while the agent keeps working.
  await click('.goal-side');
  await until("!!document.querySelector('.side-chat')");
  await snap('Workstream-Side-Empty');
  await button('What has changed so far?');
  await until("!!document.querySelector('.side-answer') && !document.querySelector('.side-waiting')");
  assert.ok(await evaluate("!!document.querySelector('.send.stop') && !!document.querySelector('.activity')"), 'The work continues');
  await fill('.side-box textarea', 'And the currency?');
  await click('.side-box .send');
  await until("!!document.querySelector('.side-waiting')");
  while (!holdSide) await wait(20);
  await snap('Workstream-Side');
  await click('.side-box .stop');
  await until(has('Stopped before an answer arrived.') + " && !document.querySelector('.side-waiting')");
  assert.ok(await evaluate("!!document.querySelector('.activity')"));
  assert.equal(db.listRooms()[0].messages.filter(m => m.role === 'user').length, 1, 'Side questions stay out of the main chat');

  // Stopping puts the task back, and Continue finishes the rest.
  await evaluate("document.querySelector('.prompt-tools .send.stop').click()");
  await until("!document.querySelector('.activity') && !!document.querySelector('.goal-continue')");
  assert.ok(await evaluate("!document.querySelector('.agent-work')"), 'Nothing is shown as being worked on once stopped');
  assert.deepEqual(db.listRooms()[0].workstream.tasks.map(t => t.status), ['done', 'todo', 'todo']);
  await click('.goal-tasks');
  await until("!!document.querySelector('.task-list')");
  await snap('Workstream-Stopped');
  continued = true;
  await click('.goal-continue');
  // A message sent with Send now while the orchestrator works reaches it before its next turn.
  for (let tries = 0; !holdNote; tries++) { assert.ok(tries < 200, 'The orchestrator started again'); await wait(50); }
  await evaluate("document.querySelector('.prompt-box textarea').focus()");
  await win.webContents.insertText(note);
  await wait(60);
  for (const type of ['keyDown', 'char', 'keyUp']) win.webContents.sendInputEvent({type, keyCode: 'Enter'});
  await until("document.querySelector('.queue li > span')?.innerText === " + JSON.stringify(note));
  await click('.queue li:first-child [aria-label="Send to the agent now"]');
  await until("document.querySelector('.queue li:first-child .queue-next')?.innerText === 'Agent reads this at its next step'");
  await snap('Workstream-SendNow');
  holdNote();
  await until("!document.querySelector('.activity') && " + has('Which currency should prices use?'));
  assert.ok(noteSeen, 'The orchestrator reads a message sent while it worked');
  assert.ok(!agentGotNote, 'An agent that starts later does not get it again');
  assert.equal(await evaluate("document.querySelectorAll('.queue li').length"), 0, 'A message that was read leaves the queue');
  assert.equal(await evaluate("document.body.innerText.split(" + JSON.stringify(note) + ").length"), 2, 'It shows once in the chat');
  assert.deepEqual(db.listRooms()[0].workstream.tasks.map(t => t.status), ['done', 'done', 'blocked']);
  assert.equal(fs.existsSync(file('legacy.ts')), false, 'Medium autonomy deletes after the change is recorded');
  await evaluate("[...document.querySelectorAll('.task-row')].find(b => b.innerText.includes('TASK-3')).click()");
  await until("document.querySelector('.task-detail')?.innerText.includes('which currency')");
  assert.equal(await evaluate("document.body.innerText.match(/Stopped before a response arrived/g)?.length"), 1, 'Only the stopped turn says so');
  assert.ok(await evaluate("document.body.innerText.includes('Proposed delete')"));
  await snap('Workstream-Tasks');

  // Reverting from the chat brings the deleted file back.
  await evaluate("[...document.querySelectorAll('.inline-change')].find(c => c.innerText.includes('legacy.ts')).querySelector('button[title^=\"Put this\"]').click()");
  await until(has('Change reverted'));
  assert.ok(fs.existsSync(file('legacy.ts')));

  // Search, filter, board and insights.
  await fill('.task-tools input', 'currency');
  assert.equal(await evaluate("document.querySelectorAll('.task-row').length"), 1);
  await click('[aria-label="Clear search"]');
  await pick('.task-filter', 'Done');
  assert.equal(await evaluate("document.querySelectorAll('.task-row').length"), 2);
  await pick('.task-filter', 'All tasks');
  await button('Board');
  await until("document.querySelectorAll('.task-card').length === 3");
  await wait(250);
  assert.ok(await fits());
  await snap('Workstream-Board');
  await button('Insights');
  await until("!!document.querySelector('.insight-tiles')");
  assert.match(await text('.insight-tiles'), /Tasks done\s+2 of 3/);
  await snap('Workstream-Insights');

  // The settings change the goal for the next message.
  await click('.stream-button');
  await until("!!document.querySelector('.stream-dialog[open]')");
  await snap('Workstream-Settings');
  await fill('.stream-dialog textarea', 'Show prices in euros.');
  await button('Save changes');
  await until("!document.querySelector('.stream-dialog') && document.querySelector('.goal-text').innerText.includes('euros')");
  assert.equal(db.listRooms()[0].memory.goal, 'Show prices in euros.');

  // Everything fits in the smallest window.
  await click('[aria-label="Toggle inspector"]');
  win.setContentSize(850, 620);
  await wait(300);
  assert.ok(await fits());
  await snap('Workstream-Compact');
  await click('[aria-label="New workstream"]');
  await button('Continue');
  await wait(200);
  assert.ok(await evaluate("document.querySelector('.stream-dialog .primary').getBoundingClientRect().bottom < innerHeight"), 'The start button must stay on screen');
  await snap('Workstream-Setup-Compact');
  await evaluate("document.querySelector('.stream-dialog [aria-label=Close]').click()");
  // Ordinary rooms look as before.
  await evaluate("[...document.querySelectorAll('.room-link button')].find(b => b.innerText.trim() === 'Shop').click()");
  await until("!document.querySelector('.goal-bar') && !!document.querySelector('.mode-button')");
  assert.ok(seen.includes('work chatgpt') && seen.includes('plan claude'));
  respond(undefined);
  console.log('A workstream plans, works, asks, stops, continues and reports in the real window.');
};
