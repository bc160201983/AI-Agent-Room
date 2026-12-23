// Agent commands must wait for an answer in the real window, through the real preload, IPC and terminal.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

module.exports = async function approval({win, db, root, evaluate, click, until, wait, snap, respond}) {
  const project = path.join(root, 'approval-project');
  fs.mkdirSync(project);
  const room = await evaluate('window.agentRoom.rooms.create("Approval",' + JSON.stringify(project) + ')');
  let command = '';
  let told = '';
  respond((_id, request) => {
    const last = request.messages.at(-1);
    const result = (text, toolCalls = []) => ({text, toolCalls, inputTokens: 1, outputTokens: 1});
    if (last.role !== 'tool') return result('', [{id: 'cmd', name: 'run_command', arguments: {command}}]);
    told = last.content;
    return result('Finished with ' + command.slice(0, 12));
  });
  async function reload() {
    const loaded = new Promise(resolve => win.webContents.once('did-finish-load', resolve));
    win.reload();
    await loaded;
    await until("document.querySelector('.room-header strong')?.textContent==='Approval' && !!document.querySelector('.agent-row .ready')");
  }
  async function ask(text, approval = true) {
    command = text;
    told = '';
    await evaluate(`(() => {
      const input = document.querySelector('.prompt-box textarea');
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(input, 'Run it');
      input.dispatchEvent(new Event('input', {bubbles: true}));
    })()`);
    await until("!!document.querySelector('.send:not(:disabled):not(.stop)')");
    await click('.send');
    if (approval) await until("!!document.querySelector('.command-approval')");
  }
  const done = "!document.querySelector('.command-approval') && !document.querySelector('.activity')";
  const steps = () => db.getRoom(room.id).messages.at(-1).steps;
  const made = name => fs.existsSync(path.join(project, name));

  win.setContentSize(1440, 900);
  await reload();
  await ask('echo approved > approved.txt');
  assert.ok(await evaluate("document.querySelector('.command-approval').innerText.includes('Claude wants to run a command')"));
  assert.equal(await evaluate("document.querySelector('.command-approval pre').textContent"), command);
  assert.ok(await evaluate("document.querySelector('.command-approval').innerText.includes('approval-project')"));
  assert.ok(await evaluate("document.querySelector('.working').innerText.includes('Waiting for your approval')"));
  assert.ok(await evaluate("!document.querySelector('.command-approval').contains(document.activeElement)"));
  assert.match(await evaluate("document.querySelector('.work-events').innerText"), /Wants to run/);
  // The sidebar says which agent is waiting, under the room.
  assert.match(await evaluate("document.querySelector('.room-link:first-of-type + .agent-work')?.innerText ?? ''"), /Claude\s*Waiting for your approval/);
  // Under the latest message: what is happening now, and a timer that counts up from when Claude asked.
  assert.equal(await evaluate("document.querySelector('.live-line .live-text').textContent"), 'Waiting for your approval');
  const seconds = async () => {
    const text = await evaluate("document.querySelector('.live-line .live-time').textContent");
    assert.match(text, /^(<1s|\d+s)$/);
    return text === '<1s' ? 0 : parseInt(text, 10);
  };
  const first = await seconds();
  // A hidden test window runs timers slowly, so wait for the count rather than a fixed time.
  await until("(t => t !== '<1s' && parseInt(t, 10) >= "+(first + 2)+")(document.querySelector('.live-line .live-time').textContent)");
  await click('.live-line .live-head');
  await until("!!document.querySelector('.live-details')");
  assert.match(await evaluate("document.querySelector('.live-details').innerText"), /Claude\s*Waiting for your approval[\s\S]*Working for \d+s/);
  assert.equal(await evaluate("document.querySelector('.live-head').getAttribute('aria-expanded')"), 'true');
  // The status says the same as Claude's line, so it is not repeated.
  assert.equal(await evaluate("document.querySelector('.live-total span').textContent"), '');
  await snap('Live-Line');
  await click('.live-line .live-head');
  await until("!document.querySelector('.live-details')");
  await until("!document.querySelector('.command-approval .approve').disabled");
  await snap('Command-Approval');
  // Other rooms stay usable and the waiting room is marked.
  await click('.room-link:nth-of-type(2) button');
  assert.ok(await evaluate("!document.querySelector('.command-approval') && !!document.querySelector('.room-link:first-of-type .needs-answer')"));
  await click('.room-link:first-of-type button');
  // Reloading the window must not lose the request or run the command.
  await reload();
  await until("!!document.querySelector('.command-approval .approve:enabled')");
  assert.equal(made('approved.txt'), false);
  await click('.command-approval .approve');
  await until(done + " && document.body.innerText.includes('Finished with echo approve')");
  assert.ok(made('approved.txt'));
  assert.match(told, /Exit code: 0/);
  assert.equal(steps()[0].detail, 'Exit 0');

  await ask('echo declined > declined.txt');
  assert.ok(await evaluate("document.querySelector('.command-approval .approve').disabled"), 'A new request needs a moment before it can be approved');
  await click('.command-approval .decline');
  await until(done);
  assert.equal(made('declined.txt'), false);
  assert.match(told, /declined this command/);
  assert.equal(steps()[0].detail, 'Declined');
  assert.match(await evaluate("[...document.querySelectorAll('.work-events')].at(-1).innerText"), /Did not run/);

  // Run all without asking runs this command, and the room stops asking until Ask again.
  await ask('echo always > always.txt');
  await until("!!document.querySelector('.command-approval .always:enabled')");
  assert.match(await evaluate("document.querySelector('.command-approval .always').title"), /Turn it off below the message box/);
  await click('.command-approval .always');
  await until(done + " && document.body.innerText.includes('Finished with echo always')");
  assert.ok(made('always.txt'));
  assert.equal(db.getRoom(room.id).autoCommands, true);
  await until("!!document.querySelector('.auto-commands')");
  assert.match(await evaluate("document.querySelector('.auto-commands').innerText"), /Commands run without asking · Ask again/);
  await ask('echo again > again.txt', false);
  await until(done + " && document.body.innerText.includes('Finished with echo again')");
  assert.ok(made('again.txt'));
  assert.equal(steps()[0].detail, 'Exit 0');
  assert.ok(await evaluate("!document.querySelector('.agent-work')"), 'Nothing shows once the agent is done');
  // While a command runs, the sidebar names it, even with another room open.
  await ask('node -e "setTimeout(() => {}, 2500)"', false);
  await until("document.querySelector('.agent-work')?.innerText.includes('Running node')");
  await click('.room-link:nth-of-type(2) button');
  assert.match(await evaluate("[...document.querySelectorAll('.agent-work')].map(e => e.innerText).join()"), /Claude\s*Running node/);
  await snap('Sidebar-Running');
  await click('.room-link:first-of-type button');
  await until(done + " && document.body.innerText.includes('Finished with node -e \"set') && !document.querySelector('.agent-work')");
  await snap('Commands-Without-Asking');
  await click('.auto-commands');
  await until("!document.querySelector('.auto-commands')");
  assert.ok(!db.getRoom(room.id).autoCommands);

  // A long command stays readable in the smallest window, and its hidden characters are visible.
  win.setContentSize(850, 620);
  await ask('echo ok\u202E' + '\n'.repeat(40) + 'echo hidden > hidden.txt');
  await wait(200);
  assert.ok(await evaluate("document.querySelector('.command-approval pre').textContent.includes('\\\\u{202E}')"));
  assert.ok(await evaluate("document.querySelector('.command-size').innerText.startsWith('41 lines')"));
  assert.ok(await evaluate(`(() => {
    const button = document.querySelector('.command-approval .approve').getBoundingClientRect();
    const stage = document.querySelector('.stage');
    return button.bottom < innerHeight && button.right < innerWidth && stage.scrollWidth <= stage.clientWidth;
  })()`), 'The answer buttons must stay on screen');
  await snap('Command-Approval-Compact');
  await click('.stop');
  await until(done);
  await wait(300);
  assert.equal(made('hidden.txt'), false);
  assert.equal(steps()[0].state, 'stopped');
  respond(undefined);
  console.log('Agent commands wait for approval, survive a reload, and never run after Decline or Stop.');
};
