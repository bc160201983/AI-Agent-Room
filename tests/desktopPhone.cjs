// Turns on phone access in Settings → General, pairs a phone with the code shown, and removes it again.
const assert = require('node:assert/strict');

module.exports = async function phone({evaluate, click, until, wait, snap, port}) {
  const has = text => `document.body.innerText.includes(${JSON.stringify(text)})`;
  const button = label => evaluate(`(() => {
    const found = [...document.querySelectorAll('button')].find(b => b.innerText.trim() === ${JSON.stringify(label)});
    if (!found) throw new Error('No button named ' + ${JSON.stringify(label)});
    found.click();
  })()`).then(() => wait(150));
  const base = 'http://127.0.0.1:' + port + '/api';

  await click('.rail-foot button');
  await button('General');
  await until(has('Let phones and other PCs connect'));
  assert.equal(await evaluate(has("This PC's address")), false);
  await snap('Phone-Off');

  // Each change takes effect at once, without Save.
  await evaluate(`[...document.querySelectorAll('label')].find(l => l.innerText.includes('Let phones and other PCs connect')).querySelector('input').click()`);
  await until(has('127.0.0.1:' + port));
  assert.deepEqual(await (await fetch(base + '/hello')).json(), {app: 'AI Agent Room', paired: false});

  await button('Pair a phone or PC');
  await until(`!!document.querySelector('[aria-label="Pairing code"]')`);
  const shown = await evaluate(`document.querySelector('[aria-label="Pairing code"]').innerText`);
  assert.match(shown, /^[A-Z2-9]{4}-[A-Z2-9]{4}$/);
  assert.ok(await evaluate(has('5 tries left')));
  await snap('Phone-Pairing');

  const res = await fetch(base + '/pair', {method: 'POST', headers: {'Content-Type': 'application/json'}, body: JSON.stringify({code: shown, device: 'Pixel test'})});
  assert.equal(res.status, 200);
  const {key} = await res.json();
  const rooms = await fetch(base + '/rooms', {headers: {Authorization: 'Bearer ' + key}});
  assert.equal(rooms.status, 200);
  assert.ok(Array.isArray(await rooms.json()));
  await until(has('Pixel test') + " && !document.querySelector('[aria-label=\"Pairing code\"]')");
  await snap('Phone-Paired');

  await button('Remove');
  await until('!' + has('Pixel test'));
  assert.equal((await fetch(base + '/rooms', {headers: {Authorization: 'Bearer ' + key}})).status, 401);

  await evaluate(`[...document.querySelectorAll('label')].find(l => l.innerText.includes('Let phones and other PCs connect')).querySelector('input').click()`);
  await until('!' + has('127.0.0.1:' + port));
  await assert.rejects(fetch(base + '/hello'));
};
