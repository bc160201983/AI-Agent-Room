const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const {pathToFileURL} = require('node:url');

module.exports = async function checkMarkdown({room, db, win, evaluate, click, until, wait, snap, emitEvent}) {
  const root = room.workspacePath;
  const log = path.join(root,'evidence','checkout','baseline','test run.log');
  fs.mkdirSync(path.dirname(log),{recursive:true});
  fs.writeFileSync(log,'line of test output for the checkout baseline\r\n'.repeat(8951) +
    'Calculated total = 35\r\nAll checks passed\r\nFinished\r\n');
  const image = path.join(path.dirname(log),'screenshot.png');
  fs.writeFileSync(image,(await win.webContents.capturePage({x:10,y:10,width:200,height:50})).toPNG());
  const ref = file => pathToFileURL(file).href;
  const table = [
    '#### Conflicts resolved by project evidence',
    '',
    '| Topic | Proposal A | Proposal B | Verified verdict & evidence |',
    '|---|---|---|---|',
    '| **Cart total** | Count the items in the cart. | Add the prices of all items. | **Proposal B confirmed.** The checkout expects a currency amount. See [cart.ts](' + ref(path.join(root,'src','cart.ts')) + '#L1-L3) and [checkout.ts](src/checkout.ts). |',
    '| **Empty cart** | Hide the amount. | Show a zero balance. | **Keep the total visible.** Starting the sum at `0` covers an empty cart. Compare [Checkout preview](' + ref(image) + '). |',
    '| **Test coverage** | Check the item count. | Check the final price. | **Check both values.** Two items at $10 and $25 should show **$35**. The [test log](' + ref(log) + '#L8952-L8953) records the expected total. |',
  ].join('\n');
  const reply = [
    '## Checkout review',
    '',
    'The cart shows the number of items where customers expect a price. Change the calculation and keep the item count separate.',
    '',
    table,
    '',
    '#### Recommended change',
    '',
    '1. Add each item’s price to the running total.',
    '2. Test an empty cart and a cart containing two different prices.',
  ].join('\n');
  const group = room.messages.at(-1).council;
  group.synthesis = {providerId:'claude',content:reply};
  group.entries[0].content = table;
  group.entries[1].content = [
    '##### Notes',
    '> Read the **test results**.',
    '',
    '- Keep `a | b` intact.',
    '  - Nested list',
    '',
    '```ts',
    'const result = a | b;',
    '#### inside code',
    '```',
    '[Outside](../external/outside.txt) [![Docs](src/cart.ts)](https://example.org/guide)',
    '![Image](https://example.org/pixel.png) [Invalid](javascript:alert(1))',
    '<script>window.__unexpected = true</script>',
  ].join('\n');
  group.entries[2].content = '###### Alignment\n\n| Key | Metric |\n|:---|---:|\n| Red \\| blue | 20<br>30 |';
  win.setContentSize(1440,980);
  emitEvent({type:'room_updated',room:db.saveRoom(room)});
  await until("!!document.querySelector('.combined-answer .md-table')");
  assert.equal(await evaluate("document.querySelector('.combined-answer .markdown h4').textContent"),'Conflicts resolved by project evidence');
  assert.equal(await evaluate("document.querySelectorAll('.combined-answer th[scope=col]').length"),4);
  assert.equal(await evaluate("document.querySelectorAll('.combined-answer tbody tr').length"),3);
  assert.equal(await evaluate("document.querySelectorAll('.combined-answer ol li').length"),2);
  assert.doesNotMatch(await evaluate("document.querySelector('.combined-answer').innerText"), /file:\/\/|####|\|---|\*\*/);
  assert.equal(await evaluate("document.querySelectorAll('.combined-answer .md-file').length"),4);
  assert.equal(await evaluate("document.querySelectorAll('[data-agent=claude] table').length"),1);
  assert.ok(await evaluate("!!document.querySelector('[data-agent=claude] .read-full')"));
  const web = '[data-agent=chatgpt] .markdown';
  assert.equal(await evaluate("document.querySelector('"+web+" pre code').textContent"),'const result = a | b;\n#### inside code');
  assert.ok(await evaluate("!!document.querySelector('"+web+" ul ul li') && !!document.querySelector('"+web+" blockquote strong')"));
  assert.ok(await evaluate("!window.__unexpected && !document.querySelector('"+web+" :is(img,script,a[href^=javascript])')"));
  assert.equal(await evaluate("document.querySelector('"+web+" a').target"),'_blank');
  assert.equal(await evaluate("document.querySelector('[data-agent=gemini] tbody td').innerText"),'Red | blue');
  assert.ok(await evaluate("!!document.querySelector('[data-agent=gemini] td br')"));
  assert.ok(await evaluate("!document.querySelector('"+web+" a button')"));
  const fits = () => evaluate("['.timeline','.combined-answer','.combined-answer .md-table'].every(q=>{const e=document.querySelector(q);return e.scrollWidth<=e.clientWidth+1;})");
  const position = () => evaluate(`(() => {
    const list = document.querySelector('.timeline');
    const answer = document.querySelector('.combined-answer');
    list.scrollTop += answer.getBoundingClientRect().top - list.getBoundingClientRect().top - 12;
  })()`);
  await position();
  assert.ok(await fits());
  assert.equal(await evaluate("getComputedStyle(document.querySelector('.combined-answer td')).display"),'table-cell');
  await snap('Council-Table');
  await click('.combined-answer tbody tr:last-child .md-file');
  await until("!!document.querySelector('.source-lines .cited')");
  assert.equal(await evaluate("document.querySelector('.source-lines .cited').textContent"),'Calculated total = 35');
  assert.equal(await evaluate("document.querySelectorAll('.source-lines .cited').length"),2);
  await snap('Source-Preview');
  await click('[aria-label="Close preview"]');
  await click('.combined-answer tbody tr:nth-child(2) .md-file');
  await until("!!document.querySelector('.attachment-preview img')");
  await click('[aria-label="Close preview"]');
  await click(web+' .md-file');
  await until("document.querySelector('.toast')?.textContent.includes('outside the open project')");
  assert.ok(await evaluate("!document.querySelector('.attachment-preview')"));
  await click('.toast');
  win.setContentSize(880,1200);
  await wait(200);
  await until("getComputedStyle(document.querySelector('.combined-answer td')).display==='grid'");
  assert.ok(await fits());
  assert.equal(await evaluate("document.querySelector('.combined-answer td:last-child').dataset.column"),'Verified verdict & evidence');
  assert.equal(await evaluate("document.querySelector('.room-header').getBoundingClientRect().top"),0);
  await evaluate("document.querySelector('.timeline').scrollTop=0");
  await until("!!document.querySelector('.jump-latest')");
  assert.ok(await evaluate("document.querySelector('.jump-latest').getBoundingClientRect().top >= document.querySelector('.timeline').getBoundingClientRect().bottom"));
  await position();
  await snap('Council-Table-Narrow');
  assert.equal(db.getRoom(room.id).messages.at(-1).council.synthesis.content,reply);
  console.log('Markdown checked in wide and narrow Council views with real project links, deep line ranges, images and code.');
};
