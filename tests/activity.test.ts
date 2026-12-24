import { describe, it, expect, vi, afterEach } from 'vitest';
import { CliEvents } from '../electron/providers/cliEvents';
import { buildCliArgs, buildCliPrompt, parseCliToolCalls } from '../electron/providers/cliAdapters';
import { OrchestratorEngine } from '../electron/orchestrator/orchestratorEngine';
import { SecretAndDataStore } from '../electron/services/secretStore';
import { WorkspaceService } from '../electron/services/workspaceService';
import { TerminalService } from '../electron/services/terminalService';
import type { CompletionRequest, ParsedToolCall } from '../electron/providers/types';
import type { ProviderRunner } from '../electron/providers/providerRegistry';
import type { AgentPlan, ProviderId, StreamEvent, WorkStep } from '../shared/types';
import { WorkLog } from '../electron/orchestrator/workLog';
import { mergeStep, visibleSteps } from '../shared/workSteps';
import { nextProgress, LiveRun, roomWork } from '../src/activity';
import { currentPlans, liveWork } from '../shared/liveWork';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

function cli(providerId: ProviderId) {
  const controller = new AbortController();
  const rows = new Map<string, WorkStep>();
  const progress: string[] = [];
  const log = new WorkLog('room', {id:'msg', content:'', role:'assistant', timestamp:0}, controller.signal, event => {
    if (event.type === 'work_step') rows.set(event.step.id, event.step);
  });
  const request: CompletionRequest = {
    providerId, mode:'cli', model:'default', readOnly:true, messages:[], systemPrompt:'test',
    onWork: (kind,target) => log.start(providerId, kind, target),
    onProgress: text => progress.push(text), signal:controller.signal,
  };
  const parser = new CliEvents(request);
  function send(...items: unknown[]) {
    const lines = items.map(i => JSON.stringify(i)).join('\r\n') + '\r\n';
    for (let i = 0; i < lines.length; i += 13) parser.write(lines.slice(i, i + 13));
  }
  return {controller, parser, send, progress, steps: () => [...rows.values()], args: buildCliArgs(request)};
}

describe('CLI activity', () => {
  it('pairs Claude reads with tool results and only streams visible text', () => {
    const c = cli('claude');
    expect(c.args).toEqual(expect.arrayContaining(['stream-json','--verbose','--include-partial-messages']));
    c.send({type:'assistant',message:{model:'fixture', content:[
      {type:'thinking',thinking:'internal'}, {type:'tool_use', id:'1', name:'Read', input:{file_path:'main.ts', offset:8, limit:4}}
    ]}});
    expect(c.steps()[0]).toMatchObject({kind:'read', state:'running', target:'main.ts · lines 8–11'});
    c.send({type:'user',message:{content:[{type:'tool_result',tool_use_id:'1',content:'private source'}]}},
      {type:'stream_event',event:{delta:{type:'thinking_delta',thinking:'internal'}}},
      {type:'stream_event',event:{delta:{type:'text_delta',text:'Visible reply'}}},
      {type:'result', subtype:'success', result:'Complete', usage:{input_tokens:10,output_tokens:5}});
    expect(c.steps()).toHaveLength(1);
    expect(c.steps()[0].state).toBe('done');
    expect(c.progress).toEqual(['Visible reply']);
    expect(c.parser.end()).toMatchObject({text:'Complete',model:'fixture',error:'',inputTokens:10});
  });

  it('reports Claude tool requests as writing even though the preview hides them', () => {
    let writes = 0;
    const progress: string[] = [];
    const parser = new CliEvents({providerId:'claude', onProgress:text => progress.push(text), onWriting:() => { writes++; }});
    for (const delta of [{type:'thinking_delta',thinking:'internal'}, {type:'text_delta',text:'<<<TOOL_CALL>>>{"name":'},
      {type:'text_delta',text:'"propose_file_edit"'}]) {
      parser.write(JSON.stringify({type:'stream_event',event:{delta}}) + '\n');
    }
    expect(writes).toBe(2);
    expect(progress).toEqual([]);
  });

  it('shows a Codex file search without command output or unrelated arguments', () => {
    const c = cli('chatgpt');
    expect(c.args).toContain('--json');
    const item = {type:'command_execution', id:'c', command:'bash -lc "rg -n total src/"'};
    c.send({type:'item.started',item}, {type:'item.completed',item:{...item,exit_code:0,aggregated_output:'internal'}},
      {type:'item.completed',item:{type:'reasoning',text:'internal'}},
      {type:'item.completed',item:{type:'agent_message',text:'Answer'}},
      {type:'turn.completed',usage:{input_tokens:16,output_tokens:4}});
    expect(c.steps()).toHaveLength(1);
    expect(c.steps()[0]).toMatchObject({kind:'search', target:'“total”',state:'done'});
    expect(c.progress).toEqual(['Answer']);
    expect(c.parser.end()).toMatchObject({text:'Answer',error:''});
  });

  it('keeps room requests ChatGPT wrote before its last message', () => {
    const c = cli('chatgpt');
    const ask = (name: string, args: Record<string, unknown>, space = '') =>
      '<<<TOOL_CALL>>>\n' + JSON.stringify({ name, arguments: args }, null, space) + '\n<<<END_TOOL_CALL>>>';
    const message = (text: string) => ({ type: 'item.completed', item: { type: 'agent_message', text } });
    // As in a real run: it asked, kept working while it waited, asked again for one of them, and wrote its answer.
    c.send(message('I will read both files.\n' + ask('read_file', { path: 'a.ts' }) + '\n' + ask('search_files', { query: 'total' })),
      { type: 'item.completed', item: { type: 'command_execution', id: 'c', command: 'Get-Content SKILL.md', exit_code: 0 } },
      message('Those requests are pending. Asking again.\n' + ask('read_file', { path: 'a.ts' }, '  ')),
      message('The workspace connector was offline, so here is what I could check.'),
      { type: 'turn.completed', usage: { input_tokens: 9, output_tokens: 3 } });
    const { text, error } = c.parser.end();
    expect(error).toBe('');
    const { cleanText, toolCalls } = parseCliToolCalls(text);
    expect(cleanText).toBe('The workspace connector was offline, so here is what I could check.');
    expect(toolCalls.map(call => [call.name, call.arguments])).toEqual([['read_file', { path: 'a.ts' }], ['search_files', { query: 'total' }]]);
    expect(c.progress.every(line => !line.includes('<<<'))).toBe(true);
  });

  it('runs a request once when the last message asks for it again', () => {
    const c = cli('chatgpt');
    const ask = '<<<TOOL_CALL>>>\n{"name":"read_file","arguments":{"path":"a.ts"}}\n<<<END_TOOL_CALL>>>';
    c.send({ type: 'item.completed', item: { type: 'agent_message', text: 'Reading.\n' + ask } },
      { type: 'item.completed', item: { type: 'agent_message', text: 'Still need it.\n' + ask.replace('{"name"', '{ "name"') } },
      { type: 'turn.completed', usage: {} });
    expect(parseCliToolCalls(c.parser.end().text).toolCalls).toHaveLength(1);
    const other = cli('claude');
    other.send({ type: 'result', subtype: 'success', result: 'Done.' });
    expect(other.parser.end().text).toBe('Done.');
  });

  it('keeps room requests Claude and Gemini wrote before their last message', () => {
    const ask = '<<<TOOL_CALL>>>\n{"name":"propose_file_edit","arguments":{"path":"a.ts"}}\n<<<END_TOOL_CALL>>>';
    const say = (text: string) => ({ type: 'stream_event', event: { delta: { type: 'text_delta', text } } });
    const next = { type: 'stream_event', event: { type: 'message_start' } };
    const claude = cli('claude');
    claude.send(next, say('Editing.\n' + ask), next, say('I made the edit.'), { type: 'result', subtype: 'success', result: 'I made the edit.' });
    const gemini = cli('gemini');
    gemini.send({ type: 'message', role: 'assistant', content: 'Editing.\n' + ask, delta: true }, { type: 'tool_use', tool_id: 'r', tool_name: 'read_file', parameters: {} },
      { type: 'message', role: 'assistant', content: 'I made the edit.', delta: true }, { type: 'result', status: 'success' });
    const agy = cli('gemini');
    const step = (index: number, text: string) => ({ event: 'step_update', step_update: { step_type: 'agent_response', step_index: index, text_delta: text } });
    agy.send(step(1, 'Editing.\n' + ask), step(2, 'I made the edit.'), { event: 'result', result: { status: 'SUCCESS', response: 'I made the edit.' } });
    for (const agent of [claude, gemini, agy]) {
      const { text, error } = agent.parser.end();
      expect([error, parseCliToolCalls(text)]).toMatchObject(['', { cleanText: 'I made the edit.', toolCalls: [{ name: 'propose_file_edit', arguments: { path: 'a.ts' } }] }]);
    }
  });

  it('shows ChatGPT using its own connectors by name only', () => {
    const c = cli('chatgpt');
    const item = { type: 'mcp_tool_call', id: 'm', server: 'chat_on_steroids', tool: 'read_file', arguments: { path: 'secret.txt' }, status: 'in_progress' };
    const unnamed = { type: 'mcp_tool_call', id: 'n', status: 'in_progress' };
    c.send({ type: 'item.started', item }, { type: 'item.updated', item }, { type: 'item.started', item: unnamed },
      { type: 'item.completed', item: { ...item, status: 'failed', error: { message: 'connector offline' } } },
      { type: 'item.completed', item: { ...unnamed, status: 'completed', result: { content: 'internal' } } });
    expect(c.steps().map(s => [s.kind, s.target, s.state])).toEqual([
      ['command', 'chat_on_steroids · read_file (connector)', 'failed'], ['command', 'Tool (connector)', 'done']]);
    expect(JSON.stringify(c.steps())).not.toMatch(/secret\.txt|internal|offline/);
  });

  it('tells CLI agents to end their reply after asking, and to use only the room tools', () => {
    const prompt = buildCliPrompt({ providerId: 'chatgpt', mode: 'cli', model: 'default', systemPrompt: 'test', messages: [],
      tools: [{ name: 'read_file', description: 'Read a file', parameters: { type: 'object', properties: { path: { type: 'string', description: 'File' } }, required: ['path'] } }] });
    expect(prompt).toContain('then end your reply. The room runs them and gives you the results at your next turn.');
    expect(prompt).toContain('never your own connectors, apps or plugins');
    expect(prompt).not.toContain('Wait for the results');
  });

  it('distinguishes project listings and quoted Windows paths from search terms', () => {
    const c = cli('chatgpt');
    const commands = ["rg --files src", "Get-Content -Raw -Path 'src\\cart total.ts'", "rg -n 'total\\(' src"];
    commands.forEach((command, id) => c.send({type:'item.completed',item:{
      type:'command_execution',id:String(id),command,exit_code:0,
    }}));
    expect(c.steps().map(s => [s.kind, s.target])).toEqual([
      ['list', 'Project files'], ['read', 'src\\cart total.ts'], ['search', '“total\\(”'],
    ]);
  });

  it('distinguishes a failed Gemini tool from a successful final answer', () => {
    const c = cli('gemini');
    expect(c.args).toContain('stream-json');
    c.send({type:'tool_use',tool_id:'g', tool_name:'list_directory',parameters:{dir_path:'lib'}},
      {type:'tool_result',tool_id:'g',status:'error'},
      {type:'message',role:'assistant',delta:true,content:'Try '},
      {type:'message',role:'assistant',delta:true,content:'src.'},
      {type:'result',status:'success'});
    expect(c.steps()[0]).toMatchObject({kind:'list',state:'failed',target:'lib'});
    expect(c.parser.end().text).toBe('Try src.');
  });

  it('closes interrupted actions once and rejects unfinished output', () => {
    const c = cli('chatgpt');
    c.send({type:'item.started',item:{type:'command_execution',id:'test',command:'npm test'}});
    c.controller.abort();
    c.send({type:'turn.completed'});
    expect(c.parser.end().error).toMatch(/ended early/);
    expect(c.steps()).toHaveLength(1);
    expect(c.steps()[0].state).toBe('stopped');
  });
});

const dirs: string[] = [];
afterEach(() => {
  for (const dir of dirs.splice(0)) fs.rmSync(dir,{recursive:true,force:true});
  vi.restoreAllMocks();
});

function example(complete:ProviderRunner['complete'], locked=false) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(),'room-activity-'));
  dirs.push(dir);
  const store = new SecretAndDataStore(path.join(dir,'data'));
  const root = path.join(dir,'project');
  fs.mkdirSync(root);
  fs.writeFileSync(path.join(root,'source.ts'),'first\nsecond\nthird');
  const unused = async (): Promise<never> => { throw new Error('Not expected'); };
  const provider:ProviderRunner = {complete,detectClis:unused,listOllamaModels:unused,listProviderModels:unused,testConnection:unused};
  const settings = store.getSettings();
  settings.maxLeadStepsBeforeCollaborate = 6;
  settings.autoApplyEdits = true;
  store.saveSettings(settings);
  const room = store.createRoom('Activity',root,locked);
  const terminal = new TerminalService();
  const events:StreamEvent[] = [];
  const engine = new OrchestratorEngine(store,provider,new WorkspaceService(),terminal,e=>events.push(e));
  return {room, store, engine, root, events, terminal};
}

const read = {id:'read',name:'read_file',arguments:{path:'source.ts',start_line:2,end_line:3}};
const edit = {id:'edit',name:'propose_file_edit',arguments:{path:'source.ts',new_content:'revised',explanation:'Fix'}};
function answer(text: string, ...toolCalls: ParsedToolCall[]) {
  return {text, toolCalls,rawModel:'demo',inputTokens:2,outputTokens:3};
}

describe('File work in chat', () => {
  it('keeps an active search visible when a teammate reads more than 100 files', () => {
    const controller = new AbortController();
    const message = {id:'msg', content:'', role:'assistant' as const, timestamp:0, steps:[] as WorkStep[]};
    let ui: WorkStep[] = [];
    const log = new WorkLog('room',message,controller.signal,event => {
      if (event.type === 'work_step') ui = mergeStep(ui,event.step);
    });
    const finish = log.start('chatgpt','search','example');
    for (let i=0; i<140; i++) log.start('gemini','read',i+'.ts')('Completed');
    expect(ui).toHaveLength(100);
    expect(ui).toEqual(message.steps);
    expect(visibleSteps(ui,true)[0]).toMatchObject({providerId:'chatgpt',state:'running'});
    finish.progress!('162 files · 2 matches');
    expect(visibleSteps(ui,true)[0].detail).toContain('162 files');
    finish('2 matches');
    finish.progress!('Late progress');
    expect(ui).toEqual(message.steps);
    expect(ui.filter(step=>step.kind==='search')).toMatchObject([{state:'done',detail:'2 matches'}]);
  });

  it('isolates live response streams by agent, message and judge phase', () => {
    let run: LiveRun = {id:'r',start:0,status:'',agent:'claude',text:'',streams:{}};
    for (const providerId of ['claude','chatgpt'] as const) {
      run = nextProgress(run,{type:'progress', roomId:'room',messageId:'a',phase:'answer',providerId,text:providerId});
    }
    expect(run.streams).toEqual({claude:'claude',chatgpt:'chatgpt'});
    const judge = nextProgress(run,{type:'progress',roomId:'room',messageId:'a',phase:'judge',providerId:'gemini',text:'summary'});
    expect(judge.streams).toEqual({gemini:'summary'});
    expect(nextProgress(run,{type:'progress',roomId:'room',messageId:'b',phase:'answer',providerId:'claude',text:''}).streams).toEqual({claude:''});
  });

  it('starts a separate timer for the judge and keeps it across progress updates', () => {
    const start: LiveRun = {id:'r',start:5,status:'',agent:'gemini',text:'',streams:{}};
    const progress = {type:'progress',roomId:'room',messageId:'a',providerId:'gemini',text:''} as const;
    const answer = nextProgress(start,{...progress,phase:'answer',at:10});
    const judging = nextProgress(answer,{...progress,phase:'judge',at:5000});
    const next = nextProgress(judging,{...progress,phase:'judge',text:'Comparing',at:5100});
    expect(answer.phaseStartedAt).toBe(10);
    expect(next.phaseStartedAt).toBe(5000);
    expect(next.start).toBe(5);
  });

  it('persists the correct actor, line range and pending change without auto-applying Council edits', async () => {
    let evidence = '';
    const {engine,room,store,root,events} = example(async (id,req) => {
      if (req.systemPrompt.includes('Council Judge')) {evidence=req.messages[0].content;return answer('Combined');}
      if (id !== 'claude') return answer('Another idea');
      if (req.messages.length === 1) return answer('',read,edit);
      expect(req.messages.at(-2)?.content).toContain('second');
      return answer('Suggestion');
    });
    await engine.sendUserMessage(room.id,'Propose an edit',{modeOverride:'council'});
    const saved = store.getRoom(room.id)!;
    const msg = saved.messages.at(-1)!;
    expect(msg.steps).toMatchObject([{providerId:'claude',kind:'read',state:'done',detail:'Lines 2–3'},
      {providerId:'claude',kind:'edit',state:'done',proposalId:saved.diffProposals[0].id}]);
    expect(saved.diffProposals[0].status).toBe('pending');
    expect(evidence).toContain('+revised');
    expect(fs.readFileSync(path.join(root,'source.ts'),'utf8')).toContain('first');
    expect(events.filter(e=>e.type==='work_step').map(e=>e.step.state)).toEqual(['running','done','running','done']);
  });

  it('allows inspection but blocks write and command requests in a locked Council', async () => {
    const {engine,room,terminal} = example(async (id,req) => {
      if (req.messages.length > 1 || id !== 'claude') return answer('Finished');
      return answer('',read,edit,{id:'cmd',name:'run_command',arguments:{command:'echo fixture'}});
    }, true);
    const command = vi.spyOn(terminal,'runCommand');
    const saved = await engine.sendUserMessage(room.id,'Inspect this',{modeOverride:'council'});
    expect(saved.diffProposals).toEqual([]);
    expect(command).not.toHaveBeenCalled();
    expect(saved.messages.at(-1)?.steps?.map(s=>s.state)).toEqual(['done','skipped']);
  });

  it('retains partial activity and latest memory after stopping before the final answer', async () => {
    let ready!: () => void;
    const started = new Promise<void>(resolve => { ready = resolve; });
    const {engine,room,store} = example(async (_id, req) => {
      req.onWork!('read','source.ts')('Completed','done');
      req.onWork!('search','next item');
      ready();
      return new Promise<never>((_,reject) => req.signal!.addEventListener('abort', () => reject(req.signal!.reason)));
    });
    const beforeStop = engine.sendUserMessage(room.id,'Check the files');
    await started;
    store.patchRoom(room.id, {memory:{goal:'Updated during the search'}});
    engine.abortRoom(room.id);
    await beforeStop;
    const saved = store.getRoom(room.id)!;
    expect(saved.messages.at(-1)?.steps?.map(s => s.state)).toEqual(['done','stopped']);
    expect(saved.memory.goal).toBe('Updated during the search');
  });

  it('shows review, real edit status and test result in the lead message', async () => {
    const {engine,room,terminal} = example(async (id,req) => {
      if (id !== 'claude') return answer('VERDICT: APPROVED');
      if (req.messages.length === 1) return answer('',edit,{id:'cmd',name:'run_command',arguments:{command:'npm test -- private-arg'}});
      return answer('Done');
    });
    vi.spyOn(terminal,'runCommand').mockResolvedValue({runId:'a',command:'npm test',exitCode:0,durationMs:1,stdout:'result',stderr:''});
    const task = engine.sendUserMessage(room.id,'Edit the file');
    await vi.waitUntil(() => engine.commandRequests().length);
    const request = engine.commandRequests()[0];
    expect(request.command).toBe('npm test -- private-arg');
    engine.answerCommand(request.id,true);
    const saved = await task;
    const steps = saved.messages.at(-1)?.steps;
    expect(steps).toMatchObject([{kind:'edit',detail:'Applied'}, {kind:'review',detail:'Approved'},
      {kind:'command',target:'npm test',detail:'Exit 0'}]);
    expect(JSON.stringify(steps)).not.toContain('private-arg');
  });
});

describe('Project-wide access', () => {
  const project = {id: 'all', name: 'read_project', arguments: {directory:'src'}};

  it('lets each Council member and the judge independently read unselected files in a locked project', async () => {
    const checked = new Set<string>();
    const {engine,room,root} = example(async (id, req) => {
      const role = req.systemPrompt.includes('Council Judge') ? 'judge' : id;
      if (!req.messages.some(m => m.role === 'tool')) {
        expect(req.systemPrompt).toContain('src/domain/cart.ts');
        expect(req.systemPrompt).not.toContain('.env.local');
        expect(req.tools?.map(t => t.name)).toEqual(expect.arrayContaining(['read_project','read_file','list_files','search_in_files']));
        expect(req.tools?.some(t => t.name === 'run_command' || t.name === 'propose_file_edit')).toBe(false);
        return answer('',project);
      }
      const context = req.messages.at(-1)!.content;
      expect(context).toContain('domain_price');
      expect(context).toContain('storefront_test');
      expect(context).not.toContain('excluded');
      checked.add(role);
      return answer('Reviewed');
    },true);
    fs.mkdirSync(path.join(root,'src','domain'), {recursive:true});
    fs.writeFileSync(path.join(root,'src','domain','cart.ts'),'domain_price');
    fs.writeFileSync(path.join(root,'src','cart.test.ts'),'storefront_test');
    fs.writeFileSync(path.join(root,'src','.env.local'),'excluded');
    const saved = await engine.sendUserMessage(room.id,'Review everything',{modeOverride:'council'});
    expect([...checked].sort()).toEqual(['chatgpt','claude','gemini','judge']);
    expect(saved.messages.at(-1)?.steps?.filter(s=>s.kind==='read')).toHaveLength(8);
    expect(saved.diffProposals).toHaveLength(0);
  });

  it('makes project evidence available to all Pipeline stages without changing file permissions', async () => {
    const roles = new Set<string>();
    const {engine,room,root} = example(async (_id,req) => {
      const prompt = req.messages[0].content;
      const stage = prompt.startsWith('Stage 1') ? 'plan' : prompt.startsWith('Stage 3') ? 'review' : 'build';
      if (!req.messages.some(m => m.role === 'tool')) {
        expect(req.tools?.map(t=>t.name)).toContain('read_project');
        if (stage !== 'build') expect(req.tools?.map(t=>t.name)).not.toContain('propose_file_edit');
        return answer('',project);
      }
      expect(req.messages.at(-1)?.content).toContain('pipeline_evidence');
      roles.add(stage);
      return answer('Checked project');
    });
    fs.mkdirSync(path.join(root,'src'));
    fs.writeFileSync(path.join(root,'src','setup.ts'),'pipeline_evidence');
    const saved = await engine.sendUserMessage(room.id,'Review sources',{modeOverride:'pipeline'});
    expect([...roles].sort()).toEqual(['build','plan','review']);
    expect(saved.messages.filter(m=>m.steps?.some(s=>s.kind==='read'))).toHaveLength(3);
  });
});

describe('Sidebar status for rooms', () => {
  const run = (fields: Partial<LiveRun> = {}): LiveRun => ({ id: 'r', start: 100, status: 'Claude (Builder) · step 1/30', agent: 'claude', text: '', streams: {}, ...fields });
  const step = (providerId: ProviderId, kind: WorkStep['kind'], target: string, startedAt: number, state: WorkStep['state'] = 'running'): WorkStep =>
    ({ id: kind + startedAt, providerId, kind, target, state, startedAt });
  const room = (messages: Record<string, unknown>[]) => ({ id: 'x', messages } as never);

  it('says nothing when the room is not working', () => {
    expect(roomWork(room([]), undefined)).toEqual([]);
  });

  it('shows the step each agent is on, newest first, and who waits for approval', () => {
    const message = { id: 'm', role: 'assistant', content: '', timestamp: 120, steps: [
      step('claude', 'read', 'src/cart.ts', 130), step('claude', 'search', 'total(', 140), step('claude', 'list', 'src', 150, 'done'),
      step('chatgpt', 'command', 'npm', 135)] };
    expect(roomWork(room([message]), run({ messageId: 'm' }))).toEqual([
      { agent: 'claude', text: 'Searching for total(' }, { agent: 'chatgpt', text: 'Running npm' }]);
    expect(roomWork(room([message]), run({ messageId: 'm' }), ['chatgpt'])).toEqual([
      { agent: 'chatgpt', text: 'Waiting for your approval' }, { agent: 'claude', text: 'Searching for total(' }]);
  });

  it('shows each Council member still answering', () => {
    const entry = (providerId: ProviderId, status: string) => ({ providerId, model: '', mode: 'cli', content: '', status });
    const message = { id: 'm', role: 'assistant', content: '', timestamp: 120,
      council: { entries: [entry('claude', 'pending'), entry('chatgpt', 'pending'), entry('gemini', 'done')] } };
    expect(roomWork(room([message]), run({ messageId: 'm', streams: { claude: 'The draft' } }))).toEqual([
      { agent: 'claude', text: 'Writing an answer' }, { agent: 'chatgpt', text: 'Thinking' }]);
    const judged = { ...message, council: { entries: [entry('claude', 'done'), entry('chatgpt', 'done')] } };
    expect(roomWork(room([judged]), run({ messageId: 'm', phase: 'judge', agent: 'gemini' }))).toEqual([{ agent: 'gemini', text: 'Combining the answers' }]);
  });

  it('ignores replies from earlier runs, and falls back to what the lead is doing', () => {
    const old = { id: 'old', role: 'assistant', content: '', timestamp: 50, steps: [step('claude', 'read', 'stale.ts', 60)],
      council: { entries: [{ providerId: 'gemini', status: 'pending' }] } };
    expect(roomWork(room([old]), run())).toEqual([{ agent: 'claude', text: 'Thinking' }]);
    expect(roomWork(room([old]), run({ text: 'So far' }))).toEqual([{ agent: 'claude', text: 'Writing an answer' }]);
    expect(roomWork(room([old]), run({ status: 'Compacting 12 older messages via Claude…' }))).toEqual([{ agent: 'claude', text: 'Compacting history' }]);
  });

  it('says since when each agent has been on its step, for the live line', () => {
    const message = { id: 'm', role: 'assistant', content: '', timestamp: 120, steps: [
      step('claude', 'read', 'src/cart.ts', 130, 'done'), step('claude', 'command', 'npm test', 160), step('chatgpt', 'list', 'src', 150, 'done')] };
    message.steps[0].finishedAt = 140;
    expect(liveWork(room([message]), run({ messageId: 'm' }), [{ providerId: 'gemini', requestedAt: 170 }])).toEqual([
      { agent: 'gemini', text: 'Waiting for your approval', since: 170 }, { agent: 'claude', text: 'Running npm test', since: 160 }]);
    // Between steps the agent thinks, from when its last step ended or its status last changed.
    const done = { ...message, steps: [message.steps[0]] };
    expect(liveWork(room([done]), run({ messageId: 'm' }))).toEqual([{ agent: 'claude', text: 'Thinking', since: 140 }]);
    expect(liveWork(room([done]), run({ messageId: 'm', statusAt: 155 }))).toEqual([{ agent: 'claude', text: 'Thinking', since: 155 }]);
    expect(liveWork(room([]), run())).toEqual([{ agent: 'claude', text: 'Thinking', since: 100 }]);
    expect(liveWork(room([]), undefined)).toEqual([]);
  });

  it('between steps, says which step of its plan the agent is on', () => {
    const plan = (providerId: ProviderId, statuses: string[], updatedAt = 1) => ({ providerId, source: 'claude', updatedAt,
      steps: statuses.map((status, i) => ({ text: 'Step ' + i, status, ...(i === 1 ? { activeText: 'Summing the prices' } : {}) })) });
    const message = { id: 'm', role: 'assistant', content: '', timestamp: 120, steps: [], plans: [plan('claude', ['completed', 'in_progress', 'pending'])] };
    expect(liveWork(room([message]), run({ messageId: 'm' }))).toEqual([{ agent: 'claude', text: 'Summing the prices', since: 100 }]);
    const unnamed = { ...message, plans: [plan('claude', ['in_progress', 'pending'])] };
    expect(liveWork(room([unnamed]), run({ messageId: 'm' }))[0].text).toBe('Step 0');
    // A running step still says what it is doing.
    const reading = { ...message, steps: [step('claude', 'read', 'src/cart.ts', 130)] };
    expect(liveWork(room([reading]), run({ messageId: 'm' }))[0].text).toBe('Reading src/cart.ts');
    // Each agent's newest plan counts; Council plans stay in their columns.
    const later = { ...message, id: 'n', timestamp: 130, plans: [plan('claude', ['completed', 'completed', 'in_progress'], 2)] };
    expect(currentPlans([message, later] as never).map((p: AgentPlan) => p.steps.map(s => s.status))).toEqual([['completed', 'completed', 'in_progress']]);
    expect(currentPlans([{ ...message, council: { entries: [] } } as never])).toEqual([]);
  });

  it('notes when the status changes', () => {
    const next = nextProgress(run(), { type: 'status', roomId: 'x', text: 'Claude (Builder) · step 2/30' }, 500);
    expect(next).toMatchObject({ status: 'Claude (Builder) · step 2/30', statusAt: 500 });
  });
});
