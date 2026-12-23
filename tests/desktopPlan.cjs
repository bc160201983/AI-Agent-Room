// The live Plan card in the real window: steps change in place while the agent works, survive a reload and Stop,
// and each Council agent keeps its own plan. Plans come from the fixture runner, never a real CLI.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

module.exports = async function plan({win, db, root, evaluate, click, chooseMode, until, wait, snap, respond}) {
  const project = path.join(root, 'plan-project');
  fs.mkdirSync(path.join(project, 'src'), {recursive: true});
  fs.writeFileSync(path.join(project, 'src', 'cart.ts'), 'export const total = items => items.length;\n');
  const room = await evaluate('window.agentRoom.rooms.create("Plans",' + JSON.stringify(project) + ')');
  const steps = statuses => statuses.map((status, i) =>
    ({text: ['Read the cart code', 'Sum the item prices', 'Check an empty cart'][i], status,
      activeText: ['Reading the cart code', 'Summing the item prices', 'Checking an empty cart'][i]}));
  let release = [];
  const next = () => new Promise(resolve => release.push(resolve));
  let script;
  respond(async (id, request) => script(id, request));
  const result = text => ({text, toolCalls: [], inputTokens: 3, outputTokens: 2});
  const text = selector => evaluate(`document.querySelector(${JSON.stringify(selector)})?.innerText ?? ''`);
  const rows = (card = '.plan-card') => evaluate(`[...document.querySelectorAll(${JSON.stringify(card + ' .plan-step')})].map(li =>
    [li.className.replace('plan-step ', ''), li.querySelector('.plan-text').textContent, li.querySelector('small, .sr-only').textContent])`);
  const header = card => evaluate(`(() => {
    const el = document.querySelector(${JSON.stringify(card)});
    return [el.querySelector('.work-count').textContent, el.querySelector('.plan-agent')?.textContent ?? '', el.querySelector('.work-summary').textContent];
  })()`);
  const idle = "!document.querySelector('.activity') && !!document.querySelector('.send:not(.stop)')";
  async function ask(prompt) {
    await evaluate(`(() => {
      const input = document.querySelector('.prompt-box textarea');
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(input, ${JSON.stringify(prompt)});
      input.dispatchEvent(new Event('input', {bubbles: true}));
    })()`);
    await until("!!document.querySelector('.send:not(:disabled):not(.stop)')");
    await click('.send');
  }
  async function reload() {
    const loaded = new Promise(resolve => win.webContents.once('did-finish-load', resolve));
    win.reload();
    await loaded;
    await until("document.querySelector('.room-header strong')?.textContent==='Plans' && !!document.querySelector('.agent-row .ready')");
  }
  await reload();

  // One agent: the card updates in place as the plan changes, above the activity log.
  script = async (id, request) => {
    if (!request.messages.some(m => m.role === 'tool')) {
      request.onPlan({source: 'claude', steps: steps(['in_progress', 'pending', 'pending'])});
      await next();
      return {...result(''), toolCalls: [{id: 'read', name: 'read_file', arguments: {path: 'src/cart.ts'}}]};
    }
    request.onPlan({source: 'claude', steps: steps(['completed', 'in_progress', 'pending'])});
    await next();
    request.onPlan({source: 'claude', steps: steps(['completed', 'completed', 'completed'])});
    return result('**The total now adds prices.** An empty cart returns zero.');
  };
  await ask('Fix the cart total');
  await until("!!document.querySelector('.plan-card .plan-step.working')");
  assert.equal(await text('.plan-card .work-count'), '0/3');
  assert.equal(await text('.plan-card .work-summary'), 'Reading the cart code');
  assert.deepEqual(await rows(), [['status-in_progress working', 'Read the cart code', 'In progress'],
    ['status-pending', 'Sum the item prices', 'To do'], ['status-pending', 'Check an empty cart', 'To do']]);
  assert.ok(await evaluate("!!document.querySelector('.plan-card .working svg.animate-spin')"));
  assert.equal(await evaluate("document.querySelector('.plan-card .plan-agent')"), null, 'The reply’s own agent is not named again');
  // While Claude works, its plan sits just above the live line, like a task list, and not in the reply too.
  await until("!!document.querySelector('.live-dock > .plan-card + .live-line')");
  assert.equal(await evaluate("document.querySelectorAll('.plan-card').length"), 1);
  assert.equal(await evaluate("!!document.querySelector('.single-turn .plan-card')"), false);
  await snap('Plan-Live');
  release.shift()();
  await until("document.querySelector('.plan-card .work-count')?.innerText==='1/3' && document.querySelector('.work-events')?.innerText.includes('src/cart.ts')");
  assert.equal(await text('.plan-card .work-summary'), 'Summing the item prices');
  assert.deepEqual((await rows())[0], ['status-completed', 'Read the cart code', 'Done']);
  assert.equal(await evaluate("document.querySelectorAll('.plan-card').length"), 1, 'An update replaces the card, it does not add one');
  release.shift()();
  await until(idle + " && document.querySelector('.plan-card .work-count')?.innerText==='3/3'");
  assert.equal(await text('.plan-card .work-summary'), 'All steps done');
  assert.equal(await evaluate("document.querySelectorAll('.plan-card .working, .plan-card .animate-spin').length"), 0);
  // When the run ends, the plan goes back into the reply.
  assert.equal(await evaluate("!!document.querySelector('.live-dock')"), false);
  const placed = await evaluate(`(() => {
    const card = document.querySelector('.plan-card');
    const turn = card.closest('.single-turn');
    const before = el => !!el && !!(card.compareDocumentPosition(el) & Node.DOCUMENT_POSITION_FOLLOWING);
    return [before(turn.querySelector('.work-history:not(.plan-card)')), before(turn.querySelector('.markdown'))];
  })()`);
  assert.deepEqual(placed, [true, true], 'The plan sits above the activity log and the answer');
  await snap('Plan-Done');
  await click('.plan-card .work-toggle');
  assert.equal(await evaluate("document.querySelectorAll('.plan-card .plan-step').length"), 0);
  assert.equal(await text('.plan-card .work-count'), '3/3');
  await click('.plan-card .work-toggle');
  assert.equal(await evaluate("document.querySelectorAll('.plan-card .plan-step').length"), 3);
  const saved = db.getRoom(room.id).messages.at(-1);
  assert.deepEqual(saved.plans.map(p => [p.providerId, p.steps.map(s => s.status).join()]), [['claude', 'completed,completed,completed']]);
  await reload();
  assert.equal(await text('.plan-card .work-count'), '3/3');

  // Stop: the last reported step stays unfinished, with no spinner.
  script = async (id, request) => {
    request.onPlan({source: 'claude', steps: steps(['completed', 'in_progress', 'pending'])});
    return new Promise((_, reject) => request.signal.addEventListener('abort', () => reject(request.signal.reason), {once: true}));
  };
  await ask('Try again more slowly');
  await until("document.querySelectorAll('.plan-card').length===2 && !![...document.querySelectorAll('.plan-card')].at(-1).querySelector('.working')");
  await click('.stop');
  await until(idle);
  const stopped = await evaluate(`[...document.querySelectorAll('.plan-card')].at(-1).innerText`);
  assert.match(stopped, /Not finished/);
  assert.equal(await evaluate("[...document.querySelectorAll('.plan-card')].at(-1).querySelectorAll('.animate-spin').length"), 0);
  assert.deepEqual(db.getRoom(room.id).messages.filter(m => m.plans).at(-1).plans[0].steps.map(s => s.status), ['completed', 'in_progress', 'pending']);
  await snap('Plan-Stopped');

  // Council: one card per agent, named, and Codex's steps say only whether they are done.
  script = async (id, request) => {
    if (request.systemPrompt.includes('Blind Council Judge')) return result('Use the price sum.');
    if (id === 'chatgpt') request.onPlan({source: 'codex', doneOnly: true, steps: [
      {text: 'Inspect cart.ts', status: 'completed'}, {text: 'Propose the fix', status: 'pending'}]});
    if (id === 'claude') request.onPlan({source: 'claude', steps: steps(['completed', 'completed', 'cancelled'])});
    return result('Answer from ' + id);
  };
  await chooseMode('Council');
  await ask('Compare fixes for the total');
  await until(idle + " && !!document.querySelector('.combined-answer')");
  assert.equal(await evaluate("document.querySelectorAll('.council .plan-card').length"), 2);
  assert.deepEqual(await header('.council [aria-label="ChatGPT plan"]'), ['1/2', 'ChatGPT', '1 of 2 done']);
  assert.deepEqual(await header('.council [aria-label="Claude plan"]'), ['2/2', 'Claude', 'All steps done']);
  assert.deepEqual(await rows('.council [aria-label="ChatGPT plan"]'), [['status-completed', 'Inspect cart.ts', 'Done'],
    ['status-pending', 'Propose the fix', 'Not done']]);
  assert.equal(await evaluate("document.querySelector('.council [aria-label=\"ChatGPT plan\"] .plan-steps').title"), 'ChatGPT reports only which steps are done.');
  assert.match(await evaluate("document.querySelector('.council [aria-label=\"Claude plan\"] .status-cancelled').innerText"), /Cancelled/);
  await snap('Plan-Council');

  // Narrow windows keep the card inside the chat.
  win.setContentSize(880, 650);
  await wait(300);
  assert.ok(await evaluate(`(() => {
    const timeline = document.querySelector('.timeline');
    const card = document.querySelector('.plan-card').getBoundingClientRect();
    return timeline.scrollWidth <= timeline.clientWidth && card.right <= timeline.getBoundingClientRect().right;
  })()`));
  await snap('Plan-Narrow');
  win.setContentSize(1440, 940);
  respond(undefined);
  console.log('Plan cards update live, keep their state after reload and Stop, and stay separate for each Council agent.');
};
