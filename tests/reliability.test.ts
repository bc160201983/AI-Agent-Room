import { afterEach, describe, expect, it } from 'vitest';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { SecretAndDataStore } from '../electron/services/secretStore';
import { WorkspaceService } from '../electron/services/workspaceService';
import { BudgetExceededError, CostTracker } from '../electron/orchestrator/costTracker';
import { proposalFolderIssue } from '../shared/changes';
import { VerificationService } from '../electron/orchestrator/verification';
import { readStream } from '../electron/providers/stream';
import { createDefaultSettings } from '../shared/pricing';
import { pipelineTeam, resolveLead } from '../shared/team';

const cleanup = new Set<string>();
function temp() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'room-reliability-'));
  cleanup.add(dir);
  return dir;
}
afterEach(() => {
  for (const dir of cleanup) fs.rmSync(dir, {recursive: true, force: true});
  cleanup.clear();
});

describe('Room recovery', () => {
  it('migrates history once and preserves both the original file and later changes', () => {
    const dir = temp();
    const legacy = path.join(dir, 'rooms.json');
    const original = JSON.stringify([{id: 'abc', name: 'Old project', messages: []}]);
    fs.writeFileSync(legacy, original);
    const db = new SecretAndDataStore(dir);
    expect(db.listRooms()[0].name).toBe('Old project');
    db.patchRoom('abc', {name: 'Updated'});
    expect(new SecretAndDataStore(dir).getRoom('abc')?.name).toBe('Updated');
    expect(fs.readFileSync(legacy, 'utf8')).toBe(original);
  });

  it('restores a previous revision and preserves the damaged file', () => {
    const dir = temp();
    const db = new SecretAndDataStore(dir);
    const original = db.createRoom('Previous');
    db.patchRoom(original.id, {name: 'Latest'});
    const rooms = path.join(dir, 'rooms-v2');
    const file = fs.readdirSync(rooms).find(f => f.endsWith('.json'))!;
    fs.writeFileSync(path.join(rooms, file), '{bad');
    expect(() => db.listRooms()).toThrow(/backup/);
    expect(db.recoverRooms()).toEqual({ restored: 1, setAside: 0, failed: 0, folder: dir });
    expect(db.getRoom(original.id)?.name).toBe('Previous');
    const saved = fs.readdirSync(rooms).find(f => f.endsWith('.damaged'))!;
    expect(fs.readFileSync(path.join(rooms, saved), 'utf8')).toBe('{bad');
  });

  it('keeps what the newer app noted about a room', () => {
    const folder = temp();
    const db = new SecretAndDataStore(folder);
    const room = db.createRoom('Later');
    const more = { putAway: { goal: 'Finish it', tasks: [] }, commandRules: { ask: ['git push'], run: [] }, somethingNew: 1 };
    db.saveRoom({ ...room, ...more });
    const again = new SecretAndDataStore(folder);
    again.patchRoom(room.id, { name: 'Renamed' });
    again.saveRoom(again.getRoom(room.id)!);
    expect(again.getRoom(room.id)).toMatchObject({ name: 'Renamed', ...more });
  });

  it('keeps the messages that wait for a room that can’t be read', () => {
    const folder = temp();
    const db = new SecretAndDataStore(folder);
    const [good, bad] = ['Good', 'Damaged'].map(name => db.createRoom(name));
    const waiting = { [bad.id]: [{ id: 'a', text: 'Check the tests', files: [] }] };
    db.saveQueues({ ...waiting, gone: [{ id: 'b', text: 'Nobody reads this', files: [] }] });
    expect(db.getQueues()).toMatchObject(waiting);
    const rooms = path.join(folder, 'rooms-v2');
    const file = fs.readdirSync(rooms).find(f => f.endsWith('.json') && fs.readFileSync(path.join(rooms, f), 'utf8').includes(bad.id))!;
    fs.writeFileSync(path.join(rooms, file), '{broken');
    const reopened = new SecretAndDataStore(folder);
    expect(reopened.getRoom(good.id)?.name).toBe('Good');
    expect(reopened.getQueues()).toMatchObject(waiting);
    expect(reopened.saveQueues(reopened.getQueues())).toMatchObject(waiting);
  });

  it('keeps the other rooms available when one is damaged, and sets it aside if its backup is damaged too', () => {
    const dir = temp();
    const db = new SecretAndDataStore(dir);
    const names = ['Good', 'Has backup', 'Both damaged'];
    const [good, backed, lost] = names.map(name => db.createRoom(name));
    db.patchRoom(backed.id, {name: 'Latest'});
    const folder = path.join(dir, 'rooms-v2');
    const file = (id: string) => path.join(folder, createHash('sha256').update(id).digest('hex') + '.json');
    for (const target of [file(backed.id), file(lost.id), file(lost.id) + '.bak']) fs.writeFileSync(target, '{bad');
    expect(db.listRooms().map(r => r.id)).toEqual([good.id]);
    expect(db.damagedRooms()).toBe(2);
    // Loading must not change any damaged file. Only an explicit restore does.
    expect(fs.readFileSync(file(lost.id), 'utf8')).toBe('{bad');
    expect(db.recoverRooms()).toEqual({ restored: 1, setAside: 1, failed: 0, folder: dir });
    expect(db.listRooms().map(r => r.name).sort()).toEqual(['Good', 'Has backup']);
    expect(db.damagedRooms()).toBe(0);
    expect(fs.readdirSync(folder).filter(f => f.endsWith('.damaged'))).toHaveLength(3);
    expect(db.recoverRooms()).toMatchObject({ restored: 0, setAside: 0, failed: 0 });
  });

  it('starts again when no room can be recovered, and keeps a damaged archive from blocking rooms', () => {
    const dir = temp();
    const db = new SecretAndDataStore(dir);
    db.createCheckpoint(db.createRoom('Only room').id);
    for (const folder of ['rooms-v2', 'room-archive']) for (const name of fs.readdirSync(path.join(dir, folder)))
      fs.writeFileSync(path.join(dir, folder, name), '');
    expect(() => db.listRooms()).toThrow(/backup/);
    expect(() => db.archivedRooms()).toThrow(/backup/);
    expect(db.recoverRooms()).toMatchObject({ restored: 0, setAside: 2, failed: 0 });
    expect(db.archivedRooms()).toEqual([]);
    expect(db.listRooms()[0].name).toBe('Default Room');
  });

  it('rejects stale revisions and preserves the latest changes through archive and restore', () => {
    const db = new SecretAndDataStore(temp());
    const old = db.createRoom('Project');
    db.patchRoom(old.id, {memory: {goal: 'Latest goal'}});
    expect(() => db.saveRoom(old)).toThrow(/changed/);
    db.deleteRoom(old.id);
    expect(() => db.saveRoom(old)).toThrow(/no longer exists/);
    expect(db.restoreRoom(old.id).memory.goal).toBe('Latest goal');
    expect(db.archivedRooms()).toHaveLength(0);
  });

  it('restores a checkpoint as a separate room without changing files', () => {
    const db = new SecretAndDataStore(temp());
    const root = temp();
    const room = db.createRoom('Project', root);
    const ws = new WorkspaceService();
    room.diffProposals.push(ws.createDiffProposal(root, 'sample', 'a', 'claude', room.id, 'Create'));
    room.memory.goal = 'Before';
    db.saveRoom(room);
    const id = db.createCheckpoint(room.id);
    db.patchRoom(room.id, {memory: {goal: 'After'}});
    const copy = db.restoreRoom(id);
    expect(copy.id).not.toBe(room.id);
    expect(copy.diffProposals[0].roomId).toBe(copy.id);
    expect(copy.memory.goal).toBe('Before');
    expect(db.getRoom(room.id)?.memory.goal).toBe('After');
    expect(fs.readdirSync(root)).toEqual([]);
  });
});

describe('Workspace and routing', () => {
  it('rejects a proposal for an identically named file in another folder', () => {
    const a = temp(), b = temp();
    const ws = new WorkspaceService();
    const p = ws.createDiffProposal(a, 'sample', 'a', 'claude', 'id', 'Edit');
    expect(proposalFolderIssue(a, p)).toBeNull();
    expect(proposalFolderIssue(b, p)).toContain(a);
    expect(() => ws.applyProposal(b, p)).toThrow(/another workspace/);
    expect(() => ws.refreshProposal(b, p)).toThrow(/another workspace/);
    expect(fs.readdirSync(b)).toEqual([]);
  });

  it('keeps changes pending after refreshing the comparison and enforces status transitions', () => {
    const root = temp(), ws = new WorkspaceService();
    const original = ws.createDiffProposal(root, 'sample', 'final', 'claude', 'id', 'Edit');
    fs.writeFileSync(path.join(root, 'sample'), 'manual');
    const fresh = ws.refreshProposal(root, original);
    expect(fresh.originalContent).toBe('manual');
    expect(fresh.status).toBe('pending');
    expect(() => ws.applyProposal(root, fresh, true)).toThrow(/locked/);
    const applied = ws.applyProposal(root, fresh);
    expect(() => ws.applyProposal(root, applied)).toThrow(/pending/);
    expect(() => ws.revertProposal(root, applied, true)).toThrow(/locked/);
    expect(ws.matchesAppliedVersion(root, applied)).toBe(true);
    ws.revertProposal(root, applied);
    expect(fs.readFileSync(path.join(root, 'sample'), 'utf8')).toBe('manual');
  });

  it('plans all stages from available agents even if the preferred lead is disabled', () => {
    const settings = createDefaultSettings();
    for (const cfg of Object.values(settings.providers)) cfg.enabled = cfg.id === 'chatgpt';
    expect(resolveLead(settings, 'claude')).toBe('chatgpt');
    expect(pipelineTeam(settings).map(cfg => cfg.id)).toEqual(['chatgpt','chatgpt','chatgpt']);
  });

  it('reserves paid requests across rooms and releases unused budget', () => {
    const db = new SecretAndDataStore(temp());
    const settings = db.getSettings();
    db.saveSettings({...settings, sessionBudgetUsd: 0.05, taskBudgetUsd: 0});
    const cfg = {...settings.providers.chatgpt, model: 'gpt-4.1', mode: 'api' as const};
    const costs = new CostTracker(db);
    const first = costs.reserve('one', cfg, {});
    expect(first.maxOutputTokens).toBe(4096);
    expect(() => costs.reserve('two', cfg, {})).toThrow(BudgetExceededError);
    first.release();
    costs.recordUsage('one', cfg.id, cfg.model, cfg.mode, 100, 100);
    expect(db.getCosts().totalCostUsd).toBeCloseTo(0.001);
    costs.reserve('two', cfg, {}).release();
  });

  it('does not stop a long conversation that the budget can pay', () => {
    const db = new SecretAndDataStore(temp());
    const settings = db.getSettings();
    db.saveSettings({...settings, sessionBudgetUsd: 10, taskBudgetUsd: 2});
    for (const [id, model] of [['claude', 'claude-fable-5-2'], ['chatgpt', 'gpt-6.3-astra']] as const) {
      const cfg = {...settings.providers[id], model, mode: 'api' as const};
      const long = { systemPrompt: 'x'.repeat(20_000), messages: [{ role: 'user' as const, content: 'x'.repeat(280_000) }] };
      const held = new CostTracker(db).reserve('room', cfg, long);
      expect(held.maxOutputTokens, model).toBeGreaterThan(4096);
    }
  });

  it('charges what the provider reports and prices a more specific model name by the one requested', () => {
    const db = new SecretAndDataStore(temp());
    const costs = new CostTracker(db);
    const usage = (...args: [string, object?]) => costs.recordUsage('room', 'openrouter', args[0], 'api', 1_000_000, 0, args[1]).costUsd;
    expect(usage('vendor/new-model', { charged: 0.25 })).toBe(0.25);
    expect(usage('vendor/free-model', { charged: 0 })).toBe(0);
    expect(usage('vendor/new-model', { rate: { input: 1, output: 2 } })).toBe(1);
    expect(usage('gpt-6.2-sol-internal', { requested: 'openai/gpt-6.2-sol' })).toBe(4);
    expect(db.getCosts().byProvider.openrouter.costUsd).toBeCloseTo(5.25);
  });

  it('reserves with a current price and allows free models under a cap', () => {
    const db = new SecretAndDataStore(temp());
    const settings = db.getSettings();
    db.saveSettings({...settings, sessionBudgetUsd: 0.05, taskBudgetUsd: 0});
    const cfg = {...settings.providers.openrouter, model: 'vendor/new-model', reasoningEffort: 'default' as const};
    const costs = new CostTracker(db);
    expect(() => costs.reserve('room', cfg, {})).toThrow(BudgetExceededError);
    costs.reserve('room', cfg, {}, { input: 0.1, output: 0.4 }).release();
    expect(costs.reserve('room', cfg, {}, { input: 0, output: 0 }).maxOutputTokens).toBe(48_384);
  });
});

describe('Applied changes', () => {
  it.each(['passed', 'failed', 'untested'])('records %s only for the tested version', async expected => {
    const db = new SecretAndDataStore(temp());
    const root = temp(), ws = new WorkspaceService();
    const room = db.createRoom('Project', root);
    const proposal = ws.createDiffProposal(root, 'file.txt', 'new', 'claude', room.id, 'Add file');
    const applied = ws.applyProposal(root, proposal);
    const saved = db.saveRoom({...room, diffProposals: [applied]});
    const checker = new VerificationService(db, ws, () => {}, async (_, command) => {
      if (expected === 'untested') fs.writeFileSync(path.join(root, 'file.txt'), 'manual');
      db.patchRoom(room.id, {memory: {goal: 'Keep latest goal'}});
      return {command, runId:'fixture', exitCode: expected === 'failed' ? 1 : 0, stdout:'log', stderr:'', durationMs:1};
    });
    const result = await checker.check(saved, [applied], new AbortController().signal, true);
    expect(result.room.diffProposals[0].verification?.status).toBe(expected);
    expect(result.room.memory.goal).toBe('Keep latest goal');
    if (expected === 'untested') expect(result.report).not.toContain('log');
  });
});

describe('Streaming responses', () => {
  function stream(...events: unknown[]) {
    const wire = events.map(e => 'data: ' + JSON.stringify(e) + '\r\n\r\n').join('');
    // Split inside JSON strings, CRLFs and multibyte characters.
    return new ReadableStream<Uint8Array>({start(controller) {
      for (const byte of new TextEncoder().encode(wire)) controller.enqueue(Uint8Array.of(byte));
      controller.close();
    }});
  }
  it('reassembles streamed tool arguments, unicode text and usage', async () => {
    const updates: string[] = [];
    const response = await readStream(stream(
      {choices: [{delta: {content: '🟢 ', tool_calls: [{index: 0, id: 'a', function: {name: 'read_file', arguments: '{"pa'}}]}}]},
      {choices: [{delta: {content: 'ok', tool_calls: [{index: 0, function: {arguments: 'th":"x"}'}}]}, finish_reason: 'tool_calls'}]},
      {choices: [], usage: {completion_tokens: 5}}
    ), text => updates.push(text));
    expect(updates).toEqual(['🟢 ', '🟢 ok']);
    expect(response.choices[0].message.tool_calls[0].function.arguments).toBe('{"path":"x"}');
    expect(response.usage.completion_tokens).toBe(5);
  });

  it('does not treat a disconnected review stream as an approval', async () => {
    const incomplete = stream({choices: [{delta: {content: 'VERDICT: APPROVED'}}]});
    await expect(readStream(incomplete, () => {})).rejects.toThrow(/ended early/);
  });

  it('merges input and output usage from separate Claude events', async () => {
    const res = await readStream(stream(
      {type: 'message_start', message: {usage: {input_tokens: 32}}},
      {type: 'content_block_start', index: 0, content_block: {type: 'text', text: ''}},
      {type: 'content_block_delta', index: 0, delta: {text: 'done'}},
      {type: 'message_delta', usage: {output_tokens: 12}}, {type: 'message_stop'}
    ), () => {});
    expect(res.content[0].text).toBe('done');
    expect(res.usage).toMatchObject({input_tokens: 32, output_tokens: 12});
  });

  it('keeps public Gemini text and Ollama output separate from internal progress', async () => {
    const result = await readStream(stream({candidates:[{finishReason:'STOP', content: {
      parts: [{thought: true, text: 'omit'}, {text: 'result'}]
    }}]}), () => {});
    expect(result.candidates[0].content.parts).toEqual([{text:'result'}]);
    const ndjson = new Response('{"message":{"content":"A"}}\n{"message":{"content":"B"},"done":true}').body!;
    expect((await readStream(ndjson, () => {})).message.content).toBe('AB');
  });
});
