// Two agents work on one workstream at once in the real window: the setup choices, the sidebar while they work,
// the check before their work goes in, and the branch the work goes onto. Git runs for real on a local repository.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { execFileSync } = require('node:child_process');

module.exports = async function team({win, db, root, evaluate, click, until, wait, snap, respond}) {
  const project = path.join(root, 'team-shop');
  fs.mkdirSync(path.join(project, 'src'), {recursive: true});
  const git = (...args) => execFileSync('git', args, {cwd: project, encoding: 'utf8', env: {...process.env, GIT_TERMINAL_PROMPT: '0'}}).trim();
  git('init', '-q', '-b', 'main');
  git('config', 'user.email', 'test@example.com');
  git('config', 'user.name', 'Test');
  git('config', 'core.autocrlf', 'false');
  fs.writeFileSync(path.join(project, 'src', 'cart.js'), 'module.exports = items => items.length;\n');
  // The check passes only when both new files load.
  fs.writeFileSync(path.join(project, 'check.js'), "for (const f of ['total', 'price']) if (require('fs').existsSync('src/' + f + '.js')) require('./src/' + f + '.js');\n");
  git('add', '-A');
  git('commit', '-q', '-m', 'Start');
  await evaluate('window.agentRoom.rooms.create("Team shop",' + JSON.stringify(project) + ')');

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

  let id = 0;
  const call = (name, args = {}) => ({id: 't' + ++id, name, arguments: args});
  const result = (text, ...toolCalls) => ({text, toolCalls, inputTokens: 700, outputTokens: 90, costUsd: .01});
  let helper = '';
  const waiting = [];
  let release;
  const released = new Promise(resolve => { release = resolve; });
  const folders = {};
  let rounds = 0;
  respond(async (provider, request) => {
    if (request.systemPrompt.includes('You are the ORCHESTRATOR')) {
      rounds++;
      if (rounds === 1) return result('Two separate files, so they can be written at the same time.',
        call('add_tasks', {tasks: 'Add the cart total | Write src/total.js\nAdd the price format | Write src/price.js'}));
      if (rounds === 2) return result('', call('run_task', {task: 1, instructions: 'Write src/total.js.'}),
        call('run_task', {task: 2, instructions: 'Write src/price.js.', agent: helper}));
      return result('Both files are in and the check passed for each.');
    }
    const task = /Your task \(TASK-(\d)\)/.exec(request.messages[0].content)[1];
    if (request.messages.some(m => m.role === 'tool')) return result('Wrote the file for TASK-' + task + '.');
    folders[task] = request.cwd;
    waiting.push(provider);
    await released;
    const name = task === '1' ? 'total' : 'price';
    return result('', call('propose_file_edit', {path: 'src/' + name + '.js', new_content: 'module.exports = ' + (task === '1'
      ? 'items => items.reduce((sum, item) => sum + item.price, 0)' : 'value => "$" + value.toFixed(2)') + ';\n', explanation: 'Add ' + name}));
  });

  win.setContentSize(1440, 900);
  const loaded = new Promise(resolve => win.webContents.once('did-finish-load', resolve));
  win.reload();
  await loaded;
  await until("document.querySelector('.room-header strong')?.textContent==='Team shop' && document.querySelectorAll('.agent-row .ready').length===3");

  // Setup: allow a second agent, two at once, a check and a new local branch.
  await click('[aria-label="New workstream"]');
  await until("!!document.querySelector('.stream-dialog[open] .template :checked')");
  await button('Continue');
  await fill('.stream-dialog textarea', 'Add a cart total and a price format.');
  await fill('.stream-dialog .stream-name input', 'Prices');
  await until("document.querySelectorAll('.branch-picks input[type=radio]:not(:disabled)').length === 2");
  assert.match(await text('.branch-picks'), /Current branch \(main\)/);
  const main = await evaluate("document.querySelector('.agent-picks input:disabled').getAttribute('aria-label').replace('Allow ', '')");
  assert.equal(await evaluate("document.querySelectorAll('.agent-picks input').length"), 3);
  const other = main === 'ChatGPT' ? 'Claude' : 'ChatGPT';
  helper = other === 'ChatGPT' ? 'chatgpt' : 'claude';
  await click(`[aria-label="Allow ${other}"]`);
  await fill('[aria-label="Agents at once"]', '2');
  await fill('[aria-label="Check command"]', 'node check.js');
  await evaluate("document.querySelectorAll('.branch-picks input[type=radio]')[1].click()");
  await wait(100);
  assert.equal(await evaluate("document.querySelector('[aria-label=\"Branch name\"]').value"), 'workstream/prices');
  assert.match(await text('.branch-picks small'), /Makes the branch from main and works there/);
  await fill('[aria-label="Branch name"]', 'bad name');
  await button('Start workstream');
  assert.match(await text('.stream-error'), /Branch names can’t have spaces/);
  await fill('[aria-label="Branch name"]', 'workstream/prices');
  await evaluate("document.querySelector('.stream-fields').scrollTop = 1e4");
  await snap('Team-Setup');
  await button('Start workstream');

  // Both agents work at once, each in its own copy, and the sidebar says who is on what.
  await until("document.querySelectorAll('.agent-work li').length === 2");
  while (waiting.length < 2) await wait(20);
  assert.equal(git('symbolic-ref', '--short', 'HEAD'), 'workstream/prices');
  assert.notEqual(folders['1'], folders['2']);
  for (const task of ['1', '2']) assert.ok(!folders[task].startsWith(project), 'Each task works outside the folder, in its own copy');
  const rows = await text('.agent-work');
  assert.match(rows, new RegExp(main + '\\s*TASK-1 · Add the cart total'));
  assert.match(rows, new RegExp(other + '\\s*TASK-2 · Add the price format'));
  assert.ok(await evaluate("document.querySelectorAll('.task-state.doing').length === 2"));
  // Both replies show as working, not only the newest.
  assert.equal(await evaluate("[...document.querySelectorAll('.awaiting')].filter(p => p.innerText.startsWith('Waiting for response')).length"), 2);
  assert.ok(await evaluate("!document.body.innerText.includes('Stopped before a response arrived.')"));
  await snap('Team-Working');

  release();
  await until("!document.querySelector('.activity') && " + has('Both files are in and the check passed for each.'));
  assert.deepEqual(db.listRooms().find(r => r.name === 'Prices').workstream.tasks.map(t => [t.status, t.gate.check, t.gate.outcome]),
    [['done', 'passed', 'in'], ['done', 'passed', 'in']]);
  assert.ok(fs.existsSync(path.join(project, 'src', 'total.js')) && fs.existsSync(path.join(project, 'src', 'price.js')));
  assert.match(git('log', '--oneline', 'workstream/prices'), /Merge TASK-1: Add the cart total/);
  assert.match(git('log', '--oneline', 'workstream/prices'), /Merge TASK-2: Add the price format/);
  assert.equal(git('ls-tree', '--name-only', 'main', 'src/'), 'src/cart.js', 'main stays as it was');
  assert.equal(git('status', '--porcelain'), '');
  assert.equal(git('worktree', 'list').split('\n').length, 1);
  assert.ok(await evaluate("!document.querySelector('.agent-work')"));
  assert.match(await text('.route-line'), new RegExp('plans and checks · ' + main + ', ' + other + ' do the tasks, 2 at once'));

  // Each task says who did it and that its work passed the check and went in.
  await evaluate("[...document.querySelectorAll('.task-row')].find(b => b.innerText.includes('TASK-2')).click()");
  await until("!!document.querySelector('.task-gate')");
  assert.match(await text('.task-gate'), new RegExp(other + '\\s*Check passed · in'));
  // The agent's reply shows the check and the merge.
  assert.ok(await evaluate("[...document.querySelectorAll('.work-target')].some(b => b.innerText.includes('git merge TASK-2'))"));
  await snap('Team-Done');
  // Merged changes can be reverted in the folder.
  assert.equal(await evaluate("[...document.querySelectorAll('.inline-change')].filter(c => c.querySelector('button[title^=\"Put this\"]:enabled')).length"), 2);
  await evaluate("[...document.querySelectorAll('.inline-change')].find(c => c.innerText.includes('src/price.js')).querySelector('button[title^=\"Put this\"]').click()");
  await until(has('Change reverted'));
  assert.equal(fs.existsSync(path.join(project, 'src', 'price.js')), false);
  respond(undefined);
  console.log('Two agents work at once in their own copies, pass a check, and their work goes onto a new branch.');
};
