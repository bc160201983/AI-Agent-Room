import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { SessionImporter } from '../electron/services/sessionImport';
import { SecretAndDataStore } from '../electron/services/secretStore';

// Synthetic sessions in temporary folders. The real ~/.claude and ~/.codex folders are never read.
const temps: string[] = [];
const temp = () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'room-import-'));
  temps.push(dir);
  return dir;
};
afterEach(() => {
  for (const dir of temps.splice(0)) fs.rmSync(dir, { recursive: true, force: true });
});
const jsonl = (file: string, entries: object[], when?: number) => {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, entries.map(e => JSON.stringify(e)).join('\n') + '\n');
  if (when) fs.utimesSync(file, when / 1000, when / 1000);
};

function claudeSession(home: string, project: string) {
  const at = (n: number) => '2026-12-20T10:0' + n + ':00Z';
  jsonl(path.join(home, '.claude', 'projects', 'C--work-shop', 'a1.jsonl'), [
    { type: 'summary', summary: 'Fix the cart total', leafUuid: 'x' },
    { type: 'user', isMeta: true, cwd: project, message: { role: 'user', content: '<local-command-caveat>Caveat</local-command-caveat>' }, timestamp: at(0) },
    { type: 'user', cwd: project, message: { role: 'user', content: '<command-name>/clear</command-name>' }, timestamp: at(0) },
    { type: 'user', cwd: project, message: { role: 'user', content: 'Why is the cart total wrong?<system-reminder>internal</system-reminder>' }, timestamp: at(1) },
    { type: 'assistant', message: { role: 'assistant', content: [{ type: 'thinking', thinking: 'hmm' }, { type: 'text', text: 'Let me look at cart.ts.' }] }, timestamp: at(2) },
    { type: 'assistant', message: { role: 'assistant', content: [{ type: 'tool_use', id: 't1', name: 'Read', input: { file_path: 'cart.ts' } }] }, timestamp: at(2) },
    { type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: 't1', content: 'export const total = items => items.length' }] }, timestamp: at(3) },
    { type: 'assistant', isSidechain: true, message: { role: 'assistant', content: [{ type: 'text', text: 'Subagent notes' }] }, timestamp: at(3) },
    { type: 'assistant', message: { role: 'assistant', content: [{ type: 'text', text: 'It counts items instead of adding prices.' }] }, timestamp: at(4) },
    { type: 'user', message: { role: 'user', content: [{ type: 'text', text: 'Fix it please' }] }, timestamp: at(5) },
    { type: 'assistant', message: { role: 'assistant', content: [{ type: 'text', text: 'Done. It now sums prices.' }] }, timestamp: at(6) },
  ], Date.parse('2026-12-20T10:06:00Z'));
  // Folders and files that are not sessions are left alone.
  jsonl(path.join(home, '.claude', 'projects', 'C--work-shop', 'only-tools.jsonl'), [
    { type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: 't', content: 'x' }] } },
  ]);
  fs.writeFileSync(path.join(home, '.claude', 'projects', 'notes.jsonl'), '{}');
}

function codexSession(home: string, project: string) {
  jsonl(path.join(home, '.codex', 'sessions', '2026', '12', '21', 'rollout-2026-12-21T09-00-00-abc.jsonl'), [
    { timestamp: '2026-12-21T09:00:00Z', type: 'session_meta', payload: { id: 'abc', cwd: project, cli_version: '0.177.1' } },
    { timestamp: '2026-12-21T09:00:01Z', type: 'response_item', payload: { type: 'message', role: 'user', content: [{ type: 'input_text', text: '# AGENTS.md instructions for ' + project + '\n\nBe careful.' }] } },
    { timestamp: '2026-12-21T09:00:01Z', type: 'response_item', payload: { type: 'message', role: 'user', content: [{ type: 'input_text', text: '<environment_context>\n  <cwd>' + project + '</cwd>\n</environment_context>' }] } },
    { timestamp: '2026-12-21T09:00:02Z', type: 'response_item', payload: { type: 'message', role: 'developer', content: [{ type: 'input_text', text: 'Sandbox rules' }] } },
    { timestamp: '2026-12-21T09:00:03Z', type: 'response_item', payload: { type: 'message', role: 'user', content: [{ type: 'input_text', text: 'Add a test for the cart total' }] } },
    { timestamp: '2026-12-21T09:00:04Z', type: 'response_item', payload: { type: 'reasoning', summary: [{ type: 'summary_text', text: 'Thinking' }] } },
    { timestamp: '2026-12-21T09:00:05Z', type: 'response_item', payload: { type: 'function_call', name: 'shell', arguments: '{"command":["ls"]}', call_id: 'c1' } },
    { timestamp: '2026-12-21T09:00:06Z', type: 'response_item', payload: { type: 'function_call_output', call_id: 'c1', output: 'cart.ts' } },
    { timestamp: '2026-12-21T09:00:07Z', type: 'event_msg', payload: { type: 'agent_message', message: 'Adding the test.' } },
    { timestamp: '2026-12-21T09:00:08Z', type: 'response_item', payload: { type: 'message', role: 'assistant', content: [{ type: 'output_text', text: 'I added cart.test.ts with two cases.' }] } },
  ], Date.parse('2026-12-21T09:00:08Z'));
  jsonl(path.join(home, '.codex', 'sessions', '2026', '12', '20', 'rollout-2026-12-20T08-00-00-old.jsonl'), [
    { timestamp: '2026-12-20T08:00:00Z', type: 'response_item', payload: { type: 'message', role: 'user', content: [{ type: 'input_text', text: 'Older question' }] } },
  ], Date.parse('2026-12-20T08:00:00Z'));
  jsonl(path.join(home, '.codex', 'sessions', '2026', '12', '21', 'history.jsonl'), [{ text: 'not a rollout' }]);
}

describe('Session import', () => {
  it('lists Claude Code sessions with their title and project', () => {
    const home = temp(), project = temp();
    claudeSession(home, project);
    const importer = new SessionImporter({ home, env: {} });
    expect(importer.list('claude')).toEqual([expect.objectContaining({
      source: 'claude', file: path.join('C--work-shop', 'a1.jsonl'), title: 'Fix the cart total', folder: project })]);
  });

  it('imports only what the person and Claude said', () => {
    const home = temp(), project = temp();
    claudeSession(home, project);
    const session = new SessionImporter({ home, env: {} }).read('claude', path.join('C--work-shop', 'a1.jsonl'));
    expect(session.messages.map(m => [m.role, m.content])).toEqual([
      ['user', 'Why is the cart total wrong?'],
      ['assistant', 'Let me look at cart.ts.\n\nIt counts items instead of adding prices.'],
      ['user', 'Fix it please'],
      ['assistant', 'Done. It now sums prices.'],
    ]);
    expect(session.messages.filter(m => m.role === 'assistant').every(m => m.providerId === 'claude')).toBe(true);
    expect(session.messages[0].timestamp).toBe(Date.parse('2026-12-20T10:01:00Z'));
    expect(session.skipped).toBe(5);
    expect(session.folder).toBe(project);
  });

  it('lists and imports Codex sessions, newest first, without its setup messages', () => {
    const home = temp(), project = temp();
    codexSession(home, project);
    const importer = new SessionImporter({ home, env: {} });
    const list = importer.list('codex');
    expect(list.map(s => s.title)).toEqual(['Add a test for the cart total', 'Older question']);
    const session = importer.read('codex', list[0].file);
    expect(session.messages.map(m => [m.role, m.content])).toEqual([
      ['user', 'Add a test for the cart total'], ['assistant', 'I added cart.test.ts with two cases.']]);
    expect(session.messages[1].providerId).toBe('chatgpt');
    expect(session.folder).toBe(project);
    expect(session.skipped).toBeGreaterThanOrEqual(5);
  });

  it('uses the agents’ own folder settings', () => {
    const home = temp(), project = temp();
    const config = path.join(home, 'custom');
    claudeSession(home, project);
    fs.renameSync(path.join(home, '.claude'), config);
    const importer = new SessionImporter({ home, env: { CLAUDE_CONFIG_DIR: config, CODEX_HOME: path.join(home, 'cx') } });
    expect(importer.root('claude')).toBe(path.join(config, 'projects'));
    expect(importer.root('codex')).toBe(path.join(home, 'cx', 'sessions'));
    expect(importer.list('claude')).toHaveLength(1);
    expect(importer.list('codex')).toEqual([]);
  });

  it('refuses files outside the agent’s session folder', () => {
    const home = temp(), project = temp();
    claudeSession(home, project);
    fs.writeFileSync(path.join(home, 'secret.jsonl'), JSON.stringify({ type: 'user', message: { role: 'user', content: 'private' } }));
    const importer = new SessionImporter({ home, env: {} });
    for (const file of ['../../secret.jsonl', path.join(home, 'secret.jsonl'), '', path.join('C--work-shop', 'a1.json')]) {
      expect(() => importer.read('claude', file)).toThrow('not in the agent’s session folder');
    }
    expect(() => importer.read('claude', path.join('C--work-shop', 'gone.jsonl'))).toThrow('no longer exists');
    expect(() => importer.read('claude', path.join('C--work-shop', 'only-tools.jsonl'))).toThrow('no messages');
  });

  it('creates a locked room in the session’s project', () => {
    const home = temp(), project = temp(), data = temp();
    claudeSession(home, project);
    const store = new SecretAndDataStore(data);
    const session = new SessionImporter({ home, env: {} }).read('claude', path.join('C--work-shop', 'a1.jsonl'));
    const room = store.importSession('claude', session);
    expect(room).toMatchObject({ name: 'Imported: Fix the cart total', workspacePath: project, readOnlyWorkspace: true,
      importedFrom: { source: 'claude', title: 'Fix the cart total', folder: project, messageCount: 4, skipped: 5 } });
    expect(store.getRoom(room.id)!.messages).toHaveLength(4);
    expect(store.getRoom(room.id)!.importedFrom).toEqual(room.importedFrom);
    // A project that is gone is not opened.
    const moved = store.importSession('codex', { ...session, folder: path.join(project, 'missing') });
    expect(moved.workspacePath).toBeNull();
  });
});
