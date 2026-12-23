// Pairs with another PC in Settings → General, shows its rooms in the sidebar, opens one with its plan, live line and
// approval, passes on Run command, a message and Stop, says when that PC can't be reached, and removes it.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

module.exports = async function pcs({win, evaluate, click, until, wait, snap, PhoneRemote}) {
  const has = text => `document.body.innerText.includes(${JSON.stringify(text)})`;
  const button = label => evaluate(`(() => {
    const found = [...document.querySelectorAll('button')].find(b => b.innerText.trim() === ${JSON.stringify(label)} || b.getAttribute('aria-label') === ${JSON.stringify(label)});
    if (!found) throw new Error('No button named ' + ${JSON.stringify(label)});
    found.click();
  })()`).then(() => wait(150));
  const key = async (keyCode, modifiers = []) => {
    win.webContents.sendInputEvent({type: 'keyDown', keyCode, modifiers});
    win.webContents.sendInputEvent({type: 'keyUp', keyCode, modifiers});
    await wait(80);
  };
  const fill = (label, value) => evaluate(`(() => {
    const field = document.querySelector(${JSON.stringify('[aria-label=' + JSON.stringify(label) + ']')});
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field), 'value').set.call(field, ${JSON.stringify(value)});
    field.dispatchEvent(new Event('input', {bubbles: true}));
  })()`);

  // The other PC: its own rooms and approvals, served the way the app serves phones and PCs.
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'office-pc-'));
  const port = 41000 + Math.floor(Math.random() * 9000);
  fs.writeFileSync(path.join(dir, 'phone.json'), JSON.stringify({enabled: true, port, phones: []}));
  const started = Date.now() - 65_000;
  const room = {
    id: 'office-a', name: 'Office checkout', workspacePath: null, readOnlyWorkspace: false, mode: 'lead', leadProvider: 'claude', judgeProvider: 'claude',
    messages: [{id: 'u1', role: 'user', content: 'Fix the checkout total', timestamp: started - 1000}], compactedBeforeMessageId: null,
    memory: {goal: '', decisions: [], openQuestions: [], updatedAt: 0}, diffProposals: [], testCommand: '', createdAt: 1, updatedAt: started,
  };
  const busy = new Set();
  const commands = [];
  const calls = [];
  const host = {
    rooms: async () => [room], room: id => id === room.id ? room : undefined, busy: id => busy.has(id), commands: () => commands,
    send: async (roomId, text) => { calls.push('send ' + roomId + ': ' + text); },
    note: (roomId, note) => { calls.push('note ' + roomId + ': ' + note.text); return true; },
    stop: roomId => { calls.push('stop ' + roomId); },
    answer: (id, approved) => { calls.push('answer ' + id + ' ' + approved); commands.splice(0); },
  };
  let office = new PhoneRemote(dir, host, () => '127.0.0.1');
  office.start();
  await wait(100);

  try {
    await click('.rail-foot button');
    await button('General');
    await until(has('Other PCs') + ' && !!document.querySelector(\'[aria-label="Other PC\\\'s address"]\')');
    assert.equal(await evaluate(`[...document.querySelectorAll('button')].find(b => b.innerText.trim() === 'Add PC').disabled`), true);
    await fill("Other PC's address", '127.0.0.1:' + port);
    await fill('Pairing code from the other PC', 'WRONGCOD');
    await button('Add PC');
    await until(`!!document.querySelector('[role="alert"]') && document.querySelector('[role="alert"]').innerText.includes('No pairing code is showing')`);

    await fill('Pairing code from the other PC', office.pairCode().code.value);
    await button('Add PC');
    await until(has('Connected · 1 room'));
    assert.equal(await evaluate(`!!document.querySelector('[role="alert"]')`), false);
    assert.deepEqual(office.status().phones.map(p => p.kind), ['pc']);
    await snap('Pcs-Settings');
    await evaluate(`[...document.querySelectorAll('button')].find(b => b.className.includes('p-1.5 rounded-lg') && b.closest('.fixed')).click()`);
    await wait(200);

    // The sidebar lists the PC and its rooms.
    await until(`!!document.querySelector('.pc-group') && document.querySelector('.pc-group').innerText.includes('Office checkout')`);
    assert.equal(await evaluate(`document.querySelectorAll('.pc-name i.ready').length`), 1);

    // Work starts there: the sidebar shows what the agent does, and the room shows its plan, live line and approval.
    busy.add(room.id);
    office.observe({type: 'run_start', roomId: room.id, runId: 'r1', startedAt: started, leadProvider: 'claude'});
    room.messages.push({id: 'reply', role: 'assistant', providerId: 'claude', content: '', timestamp: started + 10,
      steps: [{id: 's1', providerId: 'claude', kind: 'read', target: 'src/checkout.ts', state: 'done', startedAt: started + 20, endedAt: started + 40}],
      plans: [{providerId: 'claude', source: 'claude', updatedAt: started, steps: [
        {text: 'Read the checkout code', status: 'completed'}, {text: 'Fix the total', status: 'in_progress', activeText: 'Fixing the total'}, {text: 'Run the tests', status: 'pending'}]}]});
    // The engine reports an empty reply as soon as an agent starts on it.
    office.observe({type: 'progress', roomId: room.id, providerId: 'claude', messageId: 'reply', phase: 'answer', text: '', at: started});
    await until(`!!document.querySelector('.pc-group .agent-work') && document.querySelector('.pc-group .agent-work').innerText.includes('Fixing the total')`);
    await evaluate(`[...document.querySelectorAll('.pc-group .room-link button')].find(b => b.innerText.includes('Office checkout')).click()`);
    await until(`!!document.querySelector('.remote-pc') && !!document.querySelector('.live-dock .plan-card') && !!document.querySelector('.live-line')`);
    assert.equal(await evaluate(`document.querySelector('.room-header strong').innerText`), 'Office checkout');
    assert.equal(await evaluate(`document.querySelector('.remote-state').innerText`), 'Connected');
    assert.equal(await evaluate(`document.querySelector('.pc-group .room-link.current') !== null`), true);
    assert.equal(await evaluate(`[...document.querySelectorAll('.room-link.current')].filter(row => !row.closest('.pc-group')).length`), 0);
    assert.match(await evaluate(`document.querySelector('.live-text').innerText`), /Fixing the total/);
    // The timer counts from when the work there started.
    assert.match(await evaluate(`document.querySelector('.live-time').innerText`), /^1m \d+s$/);
    // The reply arrives as it is written.
    office.observe({type: 'progress', roomId: room.id, providerId: 'claude', messageId: 'reply', phase: 'answer', text: 'The total skips the discount when a coupon is used', at: started});
    await until(has('when a coupon is used'));

    commands.push({id: 'c1', roomId: room.id, providerId: 'claude', command: 'npm test', cwd: '/office/shop', requestedAt: Date.now()});
    office.observe({type: 'command_requested', roomId: room.id, request: commands[0]});
    await until(`!!document.querySelector('.approve') && !document.querySelector('.approve').disabled`);
    assert.equal(await evaluate(`!!document.querySelector('.decline.always')`), false);
    await until(`!!document.querySelector('.pc-group [aria-label="Waiting for your approval"]')`);
    await snap('Pcs-Room');
    await evaluate(`document.querySelector('.pc-group').scrollIntoView({block: 'end'})`);
    await snap('Pcs-Sidebar');
    await click('.approve');
    await until(`!document.querySelector('.approve')`);
    assert.ok(calls.includes('answer c1 true'));

    // A message while the agent works goes to it at its next step; Stop stops the work there.
    await evaluate(`document.querySelector('.dock textarea').focus()`);
    await win.webContents.insertText('Use the coupon test too');
    await wait(80);
    await button('Send now');
    await until(`document.querySelector('.dock textarea').value === ''`);
    assert.ok(calls.includes('note office-a: Use the coupon test too'));
    await button('Stop run');
    await wait(200);
    assert.ok(calls.includes('stop office-a'));
    // Esc in the message box stops the work there too.
    const stops = () => calls.filter(call => call === 'stop office-a').length;
    await evaluate(`document.querySelector('.dock textarea').focus()`);
    await key('Escape');
    for (let i = 0; i < 40 && stops() < 2; i++) await wait(50);
    assert.equal(stops(), 2);
    // Picking a room here by its shortcut closes the other PC's room; the sidebar opens it again.
    await key('1', ['control']);
    await until(`!document.querySelector('.remote-pc') && !document.querySelector('.pc-group .room-link.current')`);
    await evaluate(`[...document.querySelectorAll('.pc-group .room-link button')].find(b => b.innerText.includes('Office checkout')).click()`);
    await until(`!!document.querySelector('.remote-pc') && !!document.querySelector('.live-line')`);

    // The other PC goes away: the room and the sidebar say so.
    office.stopAll();
    await until(`document.querySelector('.remote-state').innerText === 'Not connected'`);
    await until(`!!document.querySelector('.pc-note.offline')`);
    assert.match(await evaluate(`document.querySelector('.notice[role="alert"]').innerText`), /Can't reach .*Trying again/);
    assert.equal(await evaluate(`document.querySelector('.dock textarea').disabled`), true);
    await snap('Pcs-Offline');

    // It comes back with the same pairing.
    office = new PhoneRemote(dir, host, () => '127.0.0.1');
    office.start();
    // It tries again after 2 s, then 5 s, so this can take a few seconds.
    for (let i = 0; i < 3; i++) {
      try { await until(`!!document.querySelector('.remote-state') && document.querySelector('.remote-state').innerText === 'Connected'`); break; }
      catch (err) { if (i === 2) throw err; }
    }

    // Removing it unpairs this PC there, and takes it out of the sidebar.
    await click('.rail-foot button');
    await button('General');
    await until(has('Connected · 1 room'));
    await evaluate(`[...document.querySelectorAll('[aria-label="Your other PCs"] button')].find(b => b.innerText === 'Remove').click()`);
    await until(`!document.querySelector('[aria-label="Your other PCs"]')`);
    assert.deepEqual(office.status().phones, []);
    await evaluate(`[...document.querySelectorAll('button')].find(b => b.className.includes('p-1.5 rounded-lg') && b.closest('.fixed')).click()`);
    await until(`!document.querySelector('.pc-group') && !document.querySelector('.remote-pc') && !!document.querySelector('.room-header')`);
  } finally {
    office.stopAll();
    fs.rmSync(dir, {recursive: true, force: true});
  }
};
