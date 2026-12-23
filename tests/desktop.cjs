// Integration test for the production renderer and preload. No CLI, model or user's data is used.
const {app, BrowserWindow} = require('electron');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const assert = require('node:assert/strict');
const dir = fs.mkdtempSync(path.join(os.tmpdir(),'room-desktop-'));
app.setPath('userData', dir);
app.disableHardwareAcceleration();
const fixture = path.join(dir, 'fixture.cjs');
require('esbuild').buildSync({
  stdin: {resolveDir: process.cwd(), loader: 'ts', contents: [
    'export * from "./electron/services/secretStore"',
    'export * from "./electron/services/workspaceService"',
    'export * from "./electron/services/terminalService"',
    'export * from "./electron/registerIpc"',
    'export * from "./electron/orchestrator/orchestratorEngine"',
    'export * from "./electron/services/agentAccounts"',
    'export * from "./electron/services/sessionImport"',
    'export * from "./electron/services/phoneRemote"',
    'export * from "./electron/services/pcLinks"',
    'export * from "./electron/services/appUpdates"',
  ].join('\n')},
  bundle: true, platform: 'node', external: ['electron'], outfile: fixture,
});
for (const script of ['history.cjs','search.cjs']) {
  fs.copyFileSync(path.resolve('dist-electron', script), path.join(dir, script));
}
const {SecretAndDataStore, WorkspaceService, TerminalService, OrchestratorEngine, registerIpcHandlers, AgentAccounts, SessionImporter, AppUpdates, PhoneRemote, PcLinks} = require(fixture);
const db = new SecretAndDataStore(dir);
const clients = ['claude','chatgpt','gemini'];
const events = [];
const wait = n => new Promise(resolve=>setTimeout(resolve,n));
const folder = process.env.ROOM_SNAPSHOTS;
// Runs everything by default. Name parts to run only those, as in: electron tests/desktop.cjs composer approval
const allParts = ['core','approval','composer','changes','workstream','team','convert','attachments','agents','plan','phone','pcs'];
const chosen = process.argv.filter(name=>allParts.includes(name));
const runs = name => !chosen.length || chosen.includes(name);
let win;
const evaluate = code => win.webContents.executeJavaScript(code);
const click = async selector => {
  await evaluate(`document.querySelector(${JSON.stringify(selector)}).click()`);
  await wait(100);
};
async function byName(label) {
  await evaluate(`[...document.querySelectorAll('button')].find(b=>b.innerText.trim()===${JSON.stringify(label)}).click()`);
  await wait(100);
}
// Chooses from a menu in the message box.
async function pick(button, label) {
  await click(button);
  const items = '#' + await evaluate(`document.querySelector(${JSON.stringify(button)}).getAttribute('popovertarget')`) + ':popover-open [role^=menuitem]';
  await until(`!!document.querySelector(${JSON.stringify(items)})`);
  await evaluate(`[...document.querySelectorAll(${JSON.stringify(items)})].find(b=>b.innerText.trim().startsWith(${JSON.stringify(label)})).click()`);
  await wait(100);
}
async function chooseMode(label) {
  await pick('.mode-button', label);
  await until("document.querySelector('.mode-button').innerText.trim()==="+JSON.stringify(label));
}
async function until(expression) {
  for(let i=0;i<100;i++) {
    if (await evaluate(expression)) return;
    await wait(50);
  }
  throw new Error('Timed out waiting for '+expression+'\n'+await evaluate("document.body.innerText.slice(-1200)"));
}
async function snap(name){
  if(!folder)return;
  await wait(300);
  const image = await new Promise(resolve=>{
    win.webContents.once('paint',(_,rect,img)=>resolve(img));
    win.webContents.invalidate();
  });
  fs.writeFileSync(path.join(folder,name+'.png'), image.toPNG());
}
async function test(){
  const workspaceService = new WorkspaceService();
  const terminalService = new TerminalService();
  const emitEvent = event => win.webContents.send('agent-room:event',event);
  let waiting = true;
  let projectMode = false;
  let retryGemini = false;
  let attachmentRequests;
  let scripted;
  let finishReply;
  let holdJudge = true, finishJudge;
  const fixtureCode = 'export function total(items) {\n  return items.length;\n}\n';
  const revisedCode = 'export function total(items) {\n  return items.reduce((sum, item) => sum + item.price, 0);\n}\n';
  const providerRegistry = {
    detectClis: async()=>Object.fromEntries(clients.map(id=>[id,{available:true}])),
    testConnection: async()=>({ok:true,message:'Fixture connected',latencyMs:2}),
    listProviderModels: async()=>['preview-model'],
    complete: async (id, request) => {
      events.push(id);
      if (scripted) return scripted(id, request);
      if (attachmentRequests) {
        attachmentRequests.push(request);
        return {text:'Received files',toolCalls:[],inputTokens:1,outputTokens:1};
      }
      if (projectMode) {
        assert.ok(request.systemPrompt.includes('src/checkout.ts'));
        const result = (text, toolCalls=[]) => ({text, toolCalls, inputTokens:114, outputTokens:38});
        const call = (name, args) => ({id:name, name, arguments:args});
        if (request.systemPrompt.includes('Blind Council Judge')) {
          assert.doesNotMatch(request.messages[0].content,/conversation_id|step_update|tool_info/);
          assert.ok(request.messages[0].content.includes('sum + item.price'));
          if (holdJudge) {
            holdJudge = false;
            await new Promise(resolve=>{finishJudge=resolve;});
          }
          return result('The cart counts items instead of adding prices. Review the proposed change in `cart.ts`, then test the empty and multi-item cases.');
        }
        if (!request.messages.some(m => m.role==='tool')) {
          if (id==='claude') return result('', [call('search_in_files',{query:'total('})]);
          if (id==='chatgpt') return result('', [call('read_file',{path:'src/cart.ts',start_line:1,end_line:3})]);
          return result('', [call(retryGemini ? 'read_project' : 'list_files',{directory:'src'})]);
        }
        if (id==='chatgpt' && !request.messages.some(m=>m.toolName==='propose_file_edit')) {
          return result('', [call('propose_file_edit',{path:'src/cart.ts', new_content:revisedCode, explanation:'Sum item prices.'})]);
        }
        if (id==='claude') {
          request.onProgress('I found the **total function** in `src/cart.ts` and its call site in `checkout.ts`.');
          await new Promise(resolve => {finishReply = resolve;});
          return result('The function in `cart.ts` returns the item count. The checkout view needs a price total.');
        }
        if (id==='chatgpt') return result('I proposed summing each item’s `price` with a starting value of zero.');
        if (retryGemini) {
          const contents = request.messages.at(-1).content;
          assert.ok(contents.includes('items.length') && contents.includes('const due = total(items);'));
          return result('**The cart counts items.** In `src/cart.ts`, `total` returns `items.length`. The checkout in `src/checkout.ts` uses that number as the amount due.\n\nSum each item’s price, starting at zero. Check that an empty cart totals zero and two items priced at 3 and 7 total 10.');
        }
        return result('Check two cases after applying the change. An empty cart should total zero, and two items priced at 3 and 7 should total 10.');
      }
      request.onProgress?.('Checking the test failure…');
      if (id==='chatgpt' && waiting) {
        waiting = false;
        await new Promise((_,reject)=>request.signal.addEventListener('abort',()=>{
          events.push('stop');
          reject(request.signal.reason);
        }, {once:true}));
      }
      const answers = {
        claude:'Check that the selected room has its own draft.',
        chatgpt:'Switch rooms twice and confirm the original text is still there.',
        gemini:'A regression test can exercise this with two rooms.',
      };
      const text = request.systemPrompt.includes('Blind Council Judge')
        ? 'Keep drafts by room ID. Verify by switching between rooms and checking both drafts.'
        : answers[id];
      return {text, toolCalls:[], inputTokens:12, outputTokens:15};
    }
  };
  const orchestrator = new OrchestratorEngine(db,providerRegistry,workspaceService,terminalService,emitEvent);
  const agents = require('./desktopAgents.cjs').services({AgentAccounts, SessionImporter, AppUpdates, db, dir, emitEvent});
  // Phone access listens on this computer only, on a free port, in place of the Tailscale address.
  const phonePort = 41000 + Math.floor(Math.random() * 9000);
  fs.writeFileSync(path.join(dir, 'phone.json'), JSON.stringify({enabled: false, port: phonePort, phones: []}));
  const phone = new PhoneRemote(dir, {
    rooms: async () => await db.loadHistory(), room: id => db.getRoom(id), busy: id => orchestrator.isRunning(id),
    commands: () => orchestrator.commandRequests(), send: (roomId, text) => orchestrator.sendUserMessage(roomId, text),
    note: (roomId, note) => orchestrator.addNote(roomId, note), stop: roomId => orchestrator.abortRoom(roomId),
    answer: (id, approved) => orchestrator.answerCommand(id, approved),
  }, () => '127.0.0.1');
  // This PC's links to the user's other PCs.
  const pcs = new PcLinks(dir, () => undefined, event => { if (!win.isDestroyed()) win.webContents.send('pcs:event', event); }, 'Desk');
  registerIpcHandlers({store:db,workspaceService,terminalService,providerRegistry,orchestrator,emitEvent,
    accounts:agents.accounts,importer:agents.importer,updater:agents.updater,appUpdates:agents.appUpdates,phone,pcs});
  win=new BrowserWindow({show:false,width:1440,height:900,useContentSize:true,frame:false,
    webPreferences:{offscreen:true,preload:path.resolve('dist-electron/preload.cjs'),sandbox:true,contextIsolation:true,backgroundThrottling:false}});
  const errors=[];
  win.webContents.on('preload-error',(_,file,e)=>errors.push(file+' '+e.message));
  win.webContents.on('console-message',({level,message})=>{if(level==='error')errors.push(message);});
  await win.loadFile(path.resolve('dist/index.html'));
  await until("!!document.querySelector('.starters') && document.querySelectorAll('.agent-row .ready').length===3");
  await snap('Agent-Room');
  assert.deepEqual(errors,[]);
  const shared = {win,db,evaluate,click,pick,chooseMode,until,wait,snap,emitEvent};
  const respond = fn => {scripted = fn;};
  if (runs('core')) await core();
  if (runs('approval')) await require('./desktopApproval.cjs')({...shared,root:dir,respond});
  if (runs('composer')) await require('./desktopComposer.cjs')({...shared,root:dir,respond});
  if (runs('changes')) await require('./desktopChanges.cjs')({...shared,root:dir,respond});
  if (runs('workstream')) await require('./desktopWorkstream.cjs')({...shared,root:dir,respond});
  if (runs('team')) await require('./desktopTeam.cjs')({...shared,root:dir,respond});
  if (runs('convert')) await require('./desktopConvert.cjs')({...shared,root:dir,respond});
  if (runs('attachments')) {
    attachmentRequests = [];
    await require('./desktopAttachments.cjs')({...shared,dir,requests:attachmentRequests});
  }
  if (runs('agents')) await require('./desktopAgents.cjs').run({...shared,providerRegistry,agents});
  if (runs('plan')) await require('./desktopPlan.cjs')({...shared,root:dir,respond});
  if (runs('phone')) await require('./desktopPhone.cjs')({...shared,phone,port:phonePort});
  if (runs('pcs')) await require('./desktopPcs.cjs')({...shared,PhoneRemote});
  phone.stopAll();
  pcs.stopAll();
  assert.deepEqual(errors,[]);

  async function core() {
  assert.equal(await evaluate("document.querySelectorAll('.agent-row').length"),3);
  await click('.starters button');
  const text = await evaluate('document.querySelector("textarea").value');
  assert.match(text,/Diagnose/);
  await click('.new-room');
  await until("document.querySelector('.room-header strong')?.textContent === 'Room 2'");
  assert.equal(await evaluate('document.querySelector("textarea").value'),'');
  await click('.room-link:last-of-type button');
  assert.equal(await evaluate('document.querySelector("textarea").value'), text);
  await click('.rail-foot button');
  await snap('Agent-Settings');
  await click('input[type=checkbox]');
  await byName('Fetch Live');
  await evaluate(`[...document.querySelectorAll('button')].find(b=>b.innerText==='Test').click()`);
  await wait(100);
  await evaluate(`[...document.querySelectorAll('button')].find(b=>b.innerText==='Cancel').click()`);
  await wait(100);
  assert.ok(db.getSettings().providers.claude.enabled);
  await chooseMode('Council');
  await click('.send');
  await until("!!document.querySelector('.activity')");
  await click('.stop');
  await until("document.body.innerText.includes('Retry ChatGPT')");
  assert.ok(await evaluate("!!document.querySelector('[data-agent=chatgpt].stopped')"));
  waiting = true;
  await byName('Retry ChatGPT');
  await until("!!document.querySelector('[data-agent=chatgpt].responding')");
  await click('.stop');
  await until("!!document.querySelector('[data-agent=chatgpt].stopped .retry-agent:enabled')");
  assert.ok(await evaluate("!document.querySelector('.toast') && !document.querySelector('.activity')"));
  await byName('Retry ChatGPT');
  await until("!!document.querySelector('[data-agent=chatgpt].ready-answer') && !document.querySelector('.activity')");
  assert.deepEqual(events,['claude','chatgpt','gemini','stop','chatgpt','stop','chatgpt']);
  await byName('Synthesize with Judge');
  await until("document.body.innerText.includes('Keep drafts by room ID')");
  assert.equal(events.at(-1),'gemini');
  waiting = true;
  await click('[aria-label="Retry ChatGPT"]');
  await until("!!document.querySelector('[data-agent=chatgpt].responding') && !document.querySelector('.combined-answer')");
  await click('.stop');
  await until("!!document.querySelector('[data-agent=chatgpt].ready-answer') && !!document.querySelector('.combined-answer')");
  assert.match(await evaluate("document.querySelector('[data-agent=chatgpt]').innerText"), /Switch rooms twice/);
  assert.match(await evaluate("document.querySelector('.combined-answer').innerText"), /Keep drafts by room ID/);
  assert.ok(await evaluate("!document.querySelector('.toast') && !document.querySelector('.activity')"));
  console.log('Stopped Council retries are retryable and preserve previous answers without an error.');
  await click('.inspector-toggle');
  await snap('Agent-Review');
  await click('.inspector-title button');
  await click('.room-link:first-of-type button');
  win.setContentSize(880,650);
  await wait(250);
  assert.equal(await evaluate("document.querySelectorAll('.room-header').length"),1);
  assert.equal(await evaluate("document.querySelector('.mode-button').innerText"),'Lead');
  await snap('Agent-Compact');
  assert.ok(await evaluate("document.querySelector('.stage').scrollWidth <= document.querySelector('.stage').clientWidth"));
  await click('button[aria-label="Room actions"]');
  await byName('Save checkpoint');
  assert.equal(db.archivedRooms().length,1);
  await click('button[aria-label="Archived rooms"]');
  // Each archived room is a row: Restore, and a separate button that deletes it for good.
  await until("!!document.querySelector('.archive-row>button:first-child')");
  await click('.archive-row>button:first-child');
  assert.equal(db.archivedRooms().length,0);
  assert.equal(db.listRooms().length,3);
  await click('button[aria-label="Quick guide"]');
  await click('button[aria-label="Close guide"]');
  // Use the real IPC handlers with a disposable project.
  const root = path.join(dir,'sample-project');
  fs.mkdirSync(root);
  const copy = db.listRooms().find(r=>r.name.startsWith('Checkpoint'));
  const proposal = workspaceService.createDiffProposal(root,'check.txt','ok','claude',copy.id,'Create');
  db.saveRoom({...copy,workspacePath:root,diffProposals:[proposal],testCommand:'echo verification-fixture'});
  const id = JSON.stringify(copy.id);
  const api = 'window.agentRoom.';
  const other = path.join(dir,'other-project');
  fs.mkdirSync(other);
  const switched = await evaluate(api+'rooms.update('+id+',{workspacePath:'+JSON.stringify(other)+'})');
  emitEvent({type:'room_updated', room:switched});
  await until("!!document.querySelector('.inspector-toggle b')");
  await click('.inspector-toggle');
  await until("document.body.innerText.includes('Reopen the original folder')");
  assert.ok(await evaluate("[...document.querySelectorAll('.inspector button')].find(b=>b.innerText.trim()==='Apply').disabled"));
  const locked = await evaluate(api+'rooms.update('+id+',{workspacePath:'+JSON.stringify(root)+',readOnlyWorkspace:true})');
  emitEvent({type:'room_updated',room:locked});
  console.log('Expect two read-only rejections from Electron for Terminal and Apply.');
  await assert.rejects(evaluate(api+'terminal.run('+id+',"echo fixture")'), /writable/);
  await assert.rejects(evaluate(api+'workspace.applyDiff('+id+',"'+proposal.id+'")'), /locked/);
  const unlocked = await evaluate(api+'rooms.update('+id+',{readOnlyWorkspace:false})');
  emitEvent({type:'room_updated',room:unlocked});
  await until("[...document.querySelectorAll('.inspector button')].some(b=>b.innerText.trim()==='Apply'&&!b.disabled)");
  await byName('Apply');
  await until("document.body.innerText.includes('Verify · echo verification-fixture')");
  await byName('Verify · echo verification-fixture');
  await until("document.body.innerText.includes('Verification · passed')");
  assert.equal(db.getRoom(copy.id).diffProposals[0].verification.status, 'passed');
  const results = await evaluate(api+'workspace.search('+JSON.stringify(root)+',"ok")');
  assert.equal(results.matches[0].filePath, 'check.txt');
  fs.writeFileSync(path.join(root,'many.txt'),'search-fixture\n'.repeat(42));
  await until("!!document.querySelector('.file-search input')");
  await evaluate(`(() => {
    const field = document.querySelector('.file-search input');
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(field,'search-fixture');
    field.dispatchEvent(new Event('input', {bubbles:true}));
  })()`);
  await evaluate("document.querySelector('.file-search').requestSubmit()");
  await until("!!document.querySelector('.continue-search') && document.querySelectorAll('.match').length===40");
  await click('.continue-search');
  await until("!document.querySelector('.continue-search') && document.querySelectorAll('.match').length===42");
  await click('[aria-label="Clear search"]');
  await byName('Revert Change');
  assert.equal(fs.existsSync(path.join(root,'check.txt')),false);
  projectMode = true;
  const demo = path.join(dir, 'storefront');
  fs.mkdirSync(path.join(demo,'src'), {recursive:true});
  // Run the real directory-link test here because sandboxed Vitest cannot create Windows junctions.
  const external = path.join(dir, 'external');
  fs.mkdirSync(external);
  fs.writeFileSync(path.join(external,'outside.txt'),'external fixture');
  fs.symlinkSync(external,path.join(demo,'linked'),process.platform === 'win32' ? 'junction' : 'dir');
  assert.throws(()=>workspaceService.readFile(demo,'linked/outside.txt'), /links/);
  assert.equal((await workspaceService.search(demo,'external fixture')).matches.length,0);
  assert.equal((await workspaceService.page(demo,{recursive:true},true)).files.length,0);
  fs.writeFileSync(path.join(demo,'src','cart.ts'),fixtureCode);
  fs.writeFileSync(path.join(demo,'src','checkout.ts'),'const due = total(items);');
  const demoRoom = await evaluate(api+'rooms.create("Checkout",'+JSON.stringify(demo)+')');
  const demoId = JSON.stringify(demoRoom.id);
  await evaluate(api+'rooms.update('+demoId+',{mode:"council"})');
  win.setContentSize(1440,940);
  const loaded = new Promise(resolve=>win.webContents.once('did-finish-load', resolve));
  win.reload();
  await loaded;
  await until("!!document.querySelector('.agent-row .ready') && !!document.querySelector('.starters')");
  await until("document.querySelector('.room-header strong').textContent==='Checkout'");
  await evaluate(`(() => {
    const input = document.querySelector('.prompt-box textarea');
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(input,'Why is my cart total showing the number of items? Propose a fix.');
    input.dispatchEvent(new Event('input', {bubbles:true}));
  })()`);
  await until("!!document.querySelector('.send:not(:disabled)')");
  await click('.send');
  await until("document.querySelector('.work-events')?.innerText.includes('2 matches') && document.querySelector('.council-count')?.innerText==='2 of 3 ready'");
  assert.ok(await evaluate("document.querySelector('[data-agent=claude]').innerText.includes('I found the total function')"));
  assert.ok(await evaluate("document.querySelector('.work-events').innerText.includes('Lines 1–3')"));
  assert.ok(await evaluate("document.querySelector('.work-events').innerText.includes('Pending approval')"));
  assert.equal(fs.readFileSync(path.join(demo,'src','cart.ts'),'utf8'),fixtureCode);
  assert.equal(await evaluate("document.querySelector('[data-agent=claude] .stream-text .markdown strong')?.textContent"), 'total function');
  assert.match(await evaluate("document.querySelector('[data-agent=claude] .agent-last')?.innerText"), /Searched for/);
  await snap('Council-Live');
  await click('.work-target[aria-expanded=false]');
  await until("document.body.innerText.includes('src/checkout.ts:1')");
  await click('.work-target[aria-expanded=true]');
  // A busy teammate must not hide the search behind a static stream preview.
  const stepEvent = {type:'work_step',roomId:demoRoom.id,messageId:db.getRoom(demoRoom.id).messages.at(-1).id};
  const startedAt = Date.now();
  const search = {providerId:'claude',id:'live-search',kind:'search',state:'running',target:'“total”',startedAt};
  emitEvent({...stepEvent,step:search});
  for (let i=0;i<105;i++) emitEvent({...stepEvent,step:{
    providerId:'gemini',id:'read-'+i,kind:'read',state:'done',target:'src/example-'+i+'.ts',startedAt,finishedAt:startedAt,
  }});
  emitEvent({...stepEvent,step:{...search,detail:'543 files · 2 matches'}});
  await until("document.querySelector('.agent-doing')?.innerText.includes('543 files')");
  assert.match(await evaluate("document.querySelector('.work-events .state-running').innerText"), /Searching for/);
  assert.equal(await evaluate("document.querySelector('.work-count').innerText"),'100');
  assert.ok(await evaluate("!!document.querySelector('[data-agent=claude] .agent-doing time')"));
  await snap('Council-Search');
  finishReply();
  await until("document.querySelector('.judge-progress')?.innerText.includes('is comparing 3 responses')");
  assert.equal(await evaluate("document.querySelectorAll('.combined-answer .agent-last').length"),0);
  const judge = db.getRoom(demoRoom.id).judgeProvider;
  const judgeRead = {providerId:judge,id:'judge-read',kind:'read',state:'done',target:'src/cart.ts',
    startedAt:Date.now(),finishedAt:Date.now(),detail:'Lines 1–3'};
  emitEvent({...stepEvent,step:judgeRead});
  await until("document.querySelector('.combined-answer .agent-last')?.innerText.includes('src/cart.ts')");
  await click('.judge-progress');
  await snap('Council-Judge');
  finishJudge();
  await until("!!document.querySelector('.combined-answer') && !document.querySelector('.activity')");
  await byName('Focus');
  assert.equal(await evaluate("document.querySelectorAll('.agent-answer').length"),1);
  await click('.agent-tabs button:nth-child(2)');
  assert.equal(await evaluate("document.querySelector('.agent-answer').dataset.agent"),'chatgpt');
  await byName('Compare');
  await click('.work-toggle');
  assert.equal(await evaluate("document.querySelectorAll('.work-row').length"),0);
  await click('.work-toggle');
  win.setContentSize(1440,1040);
  await snap('Council');
  assert.equal(db.getRoom(demoRoom.id).messages.at(-1).steps.length,4);
  await click('.room-link:last-of-type button');
  assert.equal(await evaluate("document.querySelectorAll('.work-row').length"),0);
  await click('.room-link:first-of-type button');
  const reloaded = new Promise(resolve=>win.webContents.once('did-finish-load',resolve));
  win.reload();
  await reloaded;
  await until("!!document.querySelector('.work-toggle')");
  assert.equal(await evaluate("document.querySelectorAll('.work-row').length"),4);
  const history = db.getRoom(demoRoom.id);
  const gemini = history.messages.at(-1).council.entries.find(e=>e.providerId==='gemini');
  const read = {step_type:'tool',step_index:2,tool_name:'read_file',
    tool_info:{parameters:{Path:path.join(demo,'src','cart.ts'),StartLine:1,EndLine:3}}};
  gemini.content = [
    {event:'init',conversation_id:'fixture',init:{model:'gemini-4-neon-xhigh',cwd:demo,tools:['read_file']}},
    {event:'step_update',step_update:{...read,state:'ACTIVE'}},
    {event:'step_update',step_update:{...read,state:'DONE'}},
    {event:'result',result:{status:'SUCCESS',response:'',denied_actions:[{action:'read_file'}]}},
  ].map(line=>JSON.stringify(line)).join('\n');
  const hash = require('node:crypto').createHash('sha256').update(history.id).digest('hex');
  fs.writeFileSync(path.join(dir,'rooms-v2',hash+'.json'), JSON.stringify(history));
  const restored = new Promise(resolve => win.webContents.once('did-finish-load',resolve));
  win.reload();
  await restored;
  await until("!!document.querySelector('[data-agent=gemini] .retry-agent')");
  await click('[aria-label="Focus on Gemini"]');
  assert.doesNotMatch(await evaluate("document.body.innerText"), /step_update|conversation_id|tool_info/);
  assert.match(await evaluate("document.querySelector('[data-agent=gemini]').innerText"), /returned no answer/);
  assert.ok(await evaluate("document.querySelector('.work-events').innerText.includes('Gemini')"));
  assert.match(await evaluate("document.querySelector('[data-agent=gemini] .retry-hint').innerText"),/completed read/);
  await snap('Gemini-Retry');
  await click('[aria-label="Combine again"]');
  await until("!!document.querySelector('.combined-answer') && !document.querySelector('.activity')");
  assert.equal(db.getRoom(demoRoom.id).messages.at(-1).council.synthesis.blindKey.length,2);
  retryGemini = true;
  await click('[data-agent=gemini] .retry-agent');
  await until("document.querySelector('[data-agent=gemini].ready-answer')?.innerText.includes('The cart counts items.')");
  assert.ok(await evaluate("document.querySelector('.work-events').innerText.includes('src/checkout.ts')"));
  assert.ok(await evaluate("!!document.querySelector('.project-scope')"));
  await snap('Gemini-Project');
  await byName('Compare');
  const updatedRoom = db.getRoom(demoRoom.id);
  updatedRoom.messages.at(-1).council.entries[0].content = 'A longer reply. '.repeat(350);
  emitEvent({type:'room_updated',room:db.saveRoom(updatedRoom)});
  await until("!!document.querySelector('[data-agent=claude] .read-full')");
  await click('[data-agent=claude] .read-full');
  assert.ok(await evaluate("document.querySelector('.answer-text').clientHeight > 200"));
  const offset = await evaluate("document.querySelector('.council-heading').getBoundingClientRect().top-document.querySelector('.timeline').getBoundingClientRect().top");
  assert.ok(offset >= 0 && offset < 40, 'Focus should start at the Council heading');
  await evaluate("document.querySelector('.timeline').scrollTop=0");
  await until("!!document.querySelector('.jump-latest')");
  await click('.jump-latest');
  await until("!document.querySelector('.jump-latest')");
  await byName('Compare');
  win.setContentSize(880,650);
  await wait(300);
  assert.ok(await evaluate("document.querySelector('.timeline').scrollWidth<=document.querySelector('.timeline').clientWidth"));
  await require('./desktopMarkdown.cjs')({...shared,room:db.getRoom(demoRoom.id)});
  console.log('Desktop checks passed for launch, drafts, settings, routing, stop, retry, synthesis, inspector, layouts, checkpoints, help, read-only mode, search, apply, verify, revert, Council activity, proposal review, Focus, scrolling, history, Gemini transcript recovery and project-wide reading.');
  }
}
app.whenReady().then(test).then(()=>app.exit(0)).catch(err=>{console.error(err);app.exit(1);});
