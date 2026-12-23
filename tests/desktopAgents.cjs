// Manage agents, with made-up accounts, limits, models, updates and sessions. No real CLI, account or session is used:
// the app's own account reader and session importer run against fixed CLI output and files in a temporary folder.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const EMAIL = 'dev@example.test';
const CLI = {
  claude: { path: 'C:/fake/claude.exe', version: '2.1.296' },
  chatgpt: { path: 'C:/fake/codex.cmd', version: '0.177.1' },
  gemini: { path: 'C:/fake/agy.exe', version: '1.6.1' },
};
const soon = minutes => Math.round((Date.now() + minutes * 60_000) / 1000);
const OUTPUT = {
  'claude auth status --json': JSON.stringify({ loggedIn: true, authMethod: 'claude.ai', apiProvider: 'firstParty', email: EMAIL, subscriptionType: 'max' }),
  'claude -p /usage --output-format text --no-session-persistence': [
    'You are currently using your subscription to power your Claude Code usage', '',
    'Current session: 12% used · resets 3:40pm (Asia/Karachi)',
    'Current week (all models): 41% used · resets Dec 28, 9am (Asia/Karachi)',
    'Current week (Sonnet only): 7% used · resets Dec 28, 9am (Asia/Karachi)',
    'Current week (Opus): 86% used · resets Dec 28, 9am (Asia/Karachi)',
  ].join('\n'),
  'codex debug models': JSON.stringify({ models: [
    { slug: 'gpt-6.3-astra', display_name: 'GPT-6.3 Astra', description: 'Latest frontier coding model.', visibility: 'list', context_window: 400000,
      supported_reasoning_levels: ['low', 'medium', 'high', 'xhigh'].map(effort => ({ effort })) },
    { slug: 'gpt-6', display_name: 'GPT-6', visibility: 'list', supported_reasoning_levels: ['low', 'medium', 'high'].map(effort => ({ effort })) },
    { slug: 'gpt-5.3-codex', display_name: 'GPT-5.3 Codex', visibility: 'list' },
    { slug: 'gpt-5.3-codex-spark', display_name: 'GPT-5.3 Codex Spark', description: 'Fast, for small edits.', visibility: 'list' },
    { slug: 'codex-auto-review', display_name: 'Auto review', visibility: 'hide' },
  ] }),
  'agy login --status': 'Signed in as ' + EMAIL + ' (Google OAuth).',
  'agy usage --json': JSON.stringify({ models: [
    { display_name: 'Gemini 4 Neon', quota_info: { remaining_fraction: 0.4, reset_time: new Date(soon(190) * 1000).toISOString() } },
    { display_name: 'Gemini 3.8 Flash', quota_info: { remaining_fraction: 0.92 } },
    { display_name: 'Claude Opus 5.5', quota_info: { remaining_fraction: 0.03, reset_time: new Date(soon(50) * 1000).toISOString() } },
  ] }),
  'agy models': 'Fetching available models...\ngemini-4-neon-high\tGemini 4 Neon (High)\ngemini-3.8-flash\tGemini 3.8 Flash\nclaude-opus-5-5\tClaude Opus 5.5\n',
};
const CODEX = [
  { result: { account: { type: 'chatgpt', email: EMAIL, planType: 'pro', workspaceName: null }, userId: 'u', requiresOpenaiAuth: true } },
  { result: { rateLimits: null, rateLimitsByLimitId: {
    codex: { limitId: 'codex', limitName: 'Codex', primary: { usedPercent: 23, windowDurationMins: 300, resetsAt: soon(125) },
      secondary: { usedPercent: 61, windowDurationMins: 10080, resetsAt: soon(4 * 1440) } },
    codex_spark: { limitId: 'codex_spark', limitName: 'GPT-5.3 Codex Spark', primary: { usedPercent: 4, windowDurationMins: 300, resetsAt: null }, secondary: null },
  } } },
];

function services({ AgentAccounts, SessionImporter, AppUpdates, db, dir, emitEvent }) {
  const runs = [];
  const accounts = new AgentAccounts(() => db.getSettings(), {
    resolve: async id => CLI[id]?.path,
    run: async (program, args) => {
      const name = path.basename(program).replace(/\.(exe|cmd)$/, '');
      const line = name + ' ' + args.join(' ');
      runs.push(line);
      if (!(line in OUTPUT)) throw new Error('Unexpected command in the desktop test: ' + line);
      return { exitCode: 0, output: OUTPUT[line], timedOut: false };
    },
    appServer: async (binary, calls) => {
      runs.push('codex app-server ' + calls.map(c => c.method).join(' '));
      return CODEX.slice(0, calls.length);
    },
    apiModels: async () => [],
    hasKey: () => false,
  });
  // Synthetic sessions in a temporary home folder.
  const home = path.join(dir, 'home');
  const shop = path.join(dir, 'shop');
  fs.mkdirSync(shop, { recursive: true });
  const write = (file, entries) => {
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, entries.map(e => JSON.stringify(e)).join('\n') + '\n');
  };
  write(path.join(home, '.claude', 'projects', 'C--shop', 's1.jsonl'), [
    { type: 'summary', summary: 'Fix the cart total' },
    { type: 'user', cwd: shop, message: { role: 'user', content: 'Why does the cart show 2 when two items cost 3 and 7?' }, timestamp: '2026-12-20T10:01:00Z' },
    { type: 'assistant', message: { role: 'assistant', content: [{ type: 'tool_use', id: 't', name: 'Read', input: {} }] }, timestamp: '2026-12-20T10:02:00Z' },
    { type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: 't', content: 'items.length' }] }, timestamp: '2026-12-20T10:02:00Z' },
    { type: 'assistant', message: { role: 'assistant', content: [{ type: 'text', text: '`total` in `cart.ts` returns the item count. It should add the prices.' }] }, timestamp: '2026-12-20T10:03:00Z' },
  ]);
  write(path.join(home, '.codex', 'sessions', '2026', '12', '21', 'rollout-2026-12-21T09-00-00-a.jsonl'), [
    { timestamp: '2026-12-21T09:00:00Z', type: 'session_meta', payload: { cwd: shop } },
    { timestamp: '2026-12-21T09:00:01Z', type: 'response_item', payload: { type: 'message', role: 'user', content: [{ type: 'input_text', text: 'Add a test for the cart total' }] } },
    { timestamp: '2026-12-21T09:00:02Z', type: 'response_item', payload: { type: 'message', role: 'assistant', content: [{ type: 'output_text', text: 'Added two cases.' }] } },
  ]);
  const updates = [
    { providerId: 'claude', name: 'Claude Code', found: true, path: CLI.claude.path, installed: '2.1.296', latest: '2.1.296', source: 'self', command: 'claude update', state: 'idle', checkedAt: Date.now() },
    { providerId: 'chatgpt', name: 'Codex CLI', found: true, path: CLI.chatgpt.path, installed: '0.177.1', latest: '0.179.0', source: 'npm',
      command: 'npm install -g @openai/codex@latest --prefix C:/fake', state: 'idle', checkedAt: Date.now() },
    { providerId: 'gemini', name: 'Antigravity CLI', found: true, path: CLI.gemini.path, installed: '1.6.1', source: 'self', command: 'agy update', state: 'idle',
      checkNote: 'Antigravity CLI checks for its own updates.', checkedAt: Date.now() },
  ];
  // Like the real updater, every CLI is listed before the first check.
  let listed = updates.map(cli => ({ ...cli, latest: undefined, checkNote: undefined, checkedAt: undefined }));
  const updater = {
    updated: [],
    list: () => listed,
    check: async () => (listed = updates),
    update: async id => { updater.updated.push(id); throw new Error('Updates are not run in tests.'); },
    cancel: () => false,
  };
  // Records when a session folder is read, which should happen only after you ask.
  const importer = new SessionImporter({ home, env: {} });
  const reads = [];
  const list = importer.list.bind(importer);
  importer.list = (source, limit) => { reads.push(source); return list(source, limit); };
  // The app's own updates, with a made-up newer release. Nothing is downloaded or installed.
  const installer = {
    autoDownload: true, autoInstallOnAppQuit: true, installs: [], progress: undefined, finish: undefined,
    on(event, listener) { if (event === 'download-progress') installer.progress = listener; return installer; },
    checkForUpdates: async () => ({ isUpdateAvailable: true, updateInfo: { version: '1.1.0' } }),
    downloadUpdate: () => new Promise(resolve => { installer.progress({ percent: 40 }); installer.finish = resolve; }),
    quitAndInstall: (silent, runAfter) => installer.installs.push([silent, runAfter]),
  };
  const appNotices = [];
  const appUpdates = new AppUpdates({ version: '1.0.0', packaged: true, installer: () => installer, latestRelease: async () => undefined,
    settings: () => db.getSettings(), emit: event => emitEvent(event), notify: title => appNotices.push(title), openExternal: () => undefined });
  return { accounts, importer, updater, runs, reads, shop, installer, appNotices, appUpdates };
}

async function run({ db, evaluate, click, until, wait, snap, providerRegistry, agents }) {
  const saved = db.getSettings();
  const detect = providerRegistry.detectClis;
  providerRegistry.detectClis = async () => Object.fromEntries(Object.entries(CLI).map(([id, cli]) => [id, { providerId: id, supported: true, available: true, installHint: '', ...cli }]));
  const text = () => evaluate('document.body.innerText');
  const press = async (label, within = 'body') => {
    await evaluate(`[...document.querySelector(${JSON.stringify(within)}).querySelectorAll('button')].find(b => b.innerText.trim() === ${JSON.stringify(label)}).click()`);
    await wait(100);
  };
  const agent = async name => {
    await evaluate(`[...document.querySelectorAll('nav[aria-label=Agents] button')].find(b => b.innerText.startsWith(${JSON.stringify(name)})).click()`);
    await wait(100);
  };
  const openManager = async () => {
    await click('.rail-foot button');
    await press('Detect Local CLIs');
    await evaluate("[...document.querySelectorAll('button')].find(b => b.innerText.startsWith('Manage agents')).click()");
    await until("!!document.querySelector('[aria-label=\"Manage agents\"]')");
  };

  await openManager();
  // Claude: sign-in, plan and each limit window with what it covers.
  await until("document.body.innerText.includes('12% used') && document.body.innerText.includes('" + EMAIL + "')");
  assert.equal(await evaluate("document.querySelectorAll('[aria-label=\"Usage limits\"] [role=meter]').length"), 4);
  const limits = await evaluate("document.querySelector('[aria-label=\"Usage limits\"]').innerText");
  for (const part of ['Current session (5 hours)', 'Weekly · all models', 'Weekly · Sonnet only', 'Weekly · Opus', '86% used', 'Resets 3:40pm (Asia/Karachi)', 'From Claude Code /usage'])
    assert.ok(limits.includes(part), 'Missing ' + part + ' in ' + limits);
  assert.match(await evaluate("document.querySelector('[aria-label=Account]').innerText"), /Claude account[\s\S]*Max/);
  // The other CLI agents report who is signed in, but limits are read only for the agent you open.
  await until("document.querySelector('nav[aria-label=Agents]').innerText.split('" + EMAIL + "').length === 4");
  assert.deepEqual(agents.runs.filter(r => r.includes('usage')), ['claude -p /usage --output-format text --no-session-persistence']);
  await snap('Agents-Claude');

  // Codex: limits from its app server, and an update that waits for confirmation.
  await press('Check for updates');
  await until("!!document.querySelector('nav[aria-label=Agents] [aria-label=\"Update available\"]')");
  await agent('ChatGPT');
  await until("document.body.innerText.includes('23% used')");
  const codex = await evaluate("document.querySelector('[aria-label=\"Usage limits\"]').innerText");
  for (const part of ['5-hour window · Codex', 'Weekly · Codex', '61% used', '5-hour window · GPT-5.3 Codex Spark', 'No reset time reported', 'From Codex app server'])
    assert.ok(codex.includes(part), 'Missing ' + part + ' in ' + codex);
  assert.ok(/in 2 h \d+ min/.test(codex));
  assert.ok((await text()).includes('Update available · 0.179.0'));
  await press('Update…');
  await until("!!document.querySelector('[aria-label=\"Confirm update\"]')");
  assert.ok((await evaluate("document.querySelector('[aria-label=\"Confirm update\"]').innerText")).includes('npm install -g @openai/codex@latest'));
  await snap('Agents-Codex');
  await press('Not now');
  assert.deepEqual(agents.updater.updated, []);

  // Models: Codex lists its own. Tick what the pickers offer and choose the default.
  await press('Models', '[role=tablist]');
  await until("document.body.innerText.includes('GPT-5.3 Codex Spark')");
  const models = await evaluate("document.querySelector('[aria-label=Models]').innerText");
  assert.ok(models.includes('From codex debug models') && models.includes('Hidden by Codex') && models.includes('Not listed by Codex'));
  const tick = label => evaluate(`document.querySelector('[aria-label=${JSON.stringify('Show ' + label + ' in pickers')}]').click()`);
  assert.equal(await evaluate("document.querySelector('[aria-label=\"Show GPT-5.3 Codex Spark in pickers\"]').checked"), false);
  await tick('GPT-5.3 Codex Spark');
  await tick('gpt-4o');
  await evaluate("[...document.querySelectorAll('[aria-label=Models] button')].find(b => b.innerText === 'Make default' && b.parentElement.innerText.includes('GPT-6.3 Astra')).click()");
  await until("document.querySelector('[aria-label=Models]').innerText.includes('You chose this list')");
  await snap('Agents-Models');

  // Health, and a test message only when asked.
  await press('Health', '[role=tablist]');
  await until("document.querySelector('[aria-label=Health]')?.innerText.includes('Version 0.179.0 is available')");
  const health = await evaluate("document.querySelector('[aria-label=Health]').innerText");
  for (const part of ['Signed in as ' + EMAIL, '5 listed by codex debug models', 'Every reported limit is under 80% used']) assert.ok(health.includes(part), 'Missing ' + part + ' in ' + health);
  await press('Test connection');
  await until("document.querySelector('[aria-label=Health]').innerText.includes('Fixture connected')");
  await snap('Agents-Health');
  await press('Save Settings');
  const after = db.getSettings();
  assert.equal(after.providers.chatgpt.model, 'gpt-6.3-astra');
  assert.ok(after.pickerModels.chatgpt.includes('gpt-5.3-codex-spark'));
  assert.ok(!after.pickerModels.chatgpt.includes('gpt-4o'));
  assert.equal(after.pickerModels.claude, undefined);

  // The workstream setup offers the chosen models.
  await click('[aria-label="New workstream"]');
  await until("!!document.querySelector('.stream-dialog[open] .template :checked')");
  await press('Continue', '.stream-dialog');
  await until("!!document.querySelector('[aria-label=\"Orchestrator model\"]')");
  const offered = await evaluate("[...document.querySelectorAll('[aria-label=\"Orchestrator model\"] option')].filter(o => o.value.startsWith('chatgpt/')).map(o => o.value.slice(8))");
  assert.ok(offered.includes('gpt-5.3-codex-spark') && !offered.includes('gpt-4o'), offered.join(', '));
  assert.equal(offered[0], 'gpt-6.3-astra');
  await evaluate("document.querySelector('.stream-dialog [aria-label=Close], .stream-dialog .close')?.click() ?? document.querySelector('.stream-dialog').close()");
  await until("!document.querySelector('.stream-dialog[open]')");

  // Antigravity: quota as the share left per model, and when it comes back.
  await openManager();
  await agent('Gemini');
  await until("document.body.innerText.includes('40% left')");
  const quota = await evaluate("document.querySelector('[aria-label=\"Usage limits\"]').innerText");
  for (const part of ['Gemini 4 Neon', '92% left', 'Claude Opus 5.5', '3% left', 'From agy usage']) assert.ok(quota.includes(part), 'Missing ' + part + ' in ' + quota);
  await press('Health', '[role=tablist]');
  await until("document.querySelector('[aria-label=Health]')?.innerText.includes('Claude Opus 5.5 is 97% used')");
  await snap('Agents-Antigravity');
  await press('Abilities & import', '[role=tablist]');
  assert.ok((await text()).includes('sessions are not in a format the app reads'));

  // Import a Claude Code session into a new room.
  await agent('Claude');
  await press('Abilities & import', '[role=tablist]');
  const abilities = await evaluate("document.querySelector('[aria-label=Abilities]').innerText");
  for (const part of ['Choose the model', 'Lists its models', 'Claude Code has no command that lists models.', 'CLI mode (current)']) assert.ok(abilities.includes(part), 'Missing ' + part);
  assert.deepEqual(agents.reads, []);
  await press('Find sessions');
  await until("document.querySelector('[aria-label=\"Import sessions\"]').innerText.includes('Fix the cart total')");
  assert.deepEqual(agents.reads, ['claude']);
  await snap('Agents-Import');
  await press('Import', '[aria-label="Import sessions"]');
  await until("document.querySelector('.room-header strong')?.textContent === 'Imported: Fix the cart total'");
  await until("document.body.innerText.includes('Imported from Claude Code')");
  const imported = db.listRooms().find(r => r.name === 'Imported: Fix the cart total');
  const room = db.getRoom(imported.id);
  assert.equal(room.messages.length, 2);
  assert.equal(room.workspacePath, agents.shop);
  assert.equal(room.readOnlyWorkspace, true);
  assert.ok((await text()).includes('returns the item count'));
  await snap('Agents-Imported');

  // The sidebar marks the agent with an update. Its mark opens that agent.
  await until("document.querySelectorAll('.agent-row .update-mark').length === 1");
  assert.match(await evaluate("document.querySelector('.agent-row .update-mark').closest('.agent-row').innerText"), /ChatGPT/);
  await click('.agent-row:has(.update-mark)');
  await until("document.querySelector('[aria-label=\"Manage agents\"] section')?.getAttribute('aria-label').startsWith('ChatGPT')");
  assert.ok((await text()).includes('Update available · 0.179.0'));
  await press('Cancel');

  // Settings → General shows the app's version and its own updates, which wait for you at every step.
  const about = () => evaluate("document.querySelector('[data-app-version]').closest('div.rounded-xl').innerText");
  await click('.rail-foot button');
  await press('General');
  await until("document.querySelector('[data-app-version]')?.innerText === 'Version 1.0.0'");
  assert.match(await about(), /Not checked yet\.[\s\S]*Check every 6 hours/);
  await press('Check for updates');
  await until("document.querySelector('[data-app-version]').closest('div.rounded-xl').innerText.includes('Version 1.1.0 is available. Nothing changes until you choose Update.')");
  assert.deepEqual(agents.appNotices, ['AI Agent Room 1.1.0 is available']);
  assert.equal(agents.installer.installs.length, 0);
  await snap('Settings-Update-Available');
  await press('Update');
  await until("document.querySelector('[data-app-version]').closest('div.rounded-xl').innerText.includes('Downloading version 1.1.0… 40%')");
  agents.installer.finish();
  await until("[...document.querySelectorAll('button')].some(b => b.innerText.trim() === 'Restart to update')");
  assert.match(await about(), /Version 1\.1\.0 is ready\. Save your work, then restart to install it\./);
  assert.equal(agents.installer.installs.length, 0, 'Nothing installs until you choose Restart to update');
  await snap('Settings-Update-Ready');
  await press('Restart to update');
  for (let i = 0; i < 40 && !agents.installer.installs.length; i++) await wait(50);
  assert.deepEqual(agents.installer.installs, [[false, true]]);
  await press('Cancel');

  providerRegistry.detectClis = detect;
  db.saveSettings(saved);
  console.log('Desktop checks passed for agent accounts, usage limits, models, pickers, health, updates, abilities and session import.');
}

module.exports = { services, run };
