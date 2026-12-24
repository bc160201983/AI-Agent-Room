import { afterEach, expect, it, vi } from 'vitest';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import type { Room } from '../shared/types';
import { AttachmentStore } from '../electron/services/attachments';
import { findFile } from '../electron/services/namedFiles';
import { projectPage } from '../electron/services/projectFiles';
import { WorkspaceService } from '../electron/services/workspaceService';
import { inspectWorkspace } from '../electron/orchestrator/workspaceTools';
import { runClaudeApi, runGeminiApi, runOllamaApi, runOpenAiCompatibleApi } from '../electron/providers/apiAdapters';
import { buildCliArgs, buildCliPrompt } from '../electron/providers/cliAdapters';
import type { ChatTurnMessage, CompletionRequest } from '../electron/providers/types';

const png = Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), Buffer.alloc(40, 7)]);
const dirs: string[] = [];
function setup() {
  const base = fs.realpathSync.native(fs.mkdtempSync(path.join(os.tmpdir(), 'opened pictures ')));
  dirs.push(base);
  const root = path.join(base, 'project');
  fs.mkdirSync(path.join(root, 'shots'), { recursive: true });
  fs.writeFileSync(path.join(root, 'shots', 'a.png'), png);
  fs.writeFileSync(path.join(root, 'notes.txt'), 'inside');
  fs.writeFileSync(path.join(base, 'HAND OFF.md'), 'outside words');
  const store = new AttachmentStore(path.join(base, 'data'));
  const workspace = new WorkspaceService();
  workspace.keepPicture = (...picture) => store.keepOpened(...picture);
  const room = (text: string, extra: Partial<Room> = {}) => ({ id: 'r', workspacePath: root, messages: [{ id: 'm', role: 'user', content: text, timestamp: 1 }], ...extra }) as Room;
  const read = async (file: string, words = 'Look', provider: 'claude' | 'ollama' = 'claude', extra?: Partial<Room>) => {
    const shown: Pick<ChatTurnMessage, 'image'> = {};
    const text = await inspectWorkspace(workspace, room(words, extra), provider, { id: 'c', name: 'read_file', arguments: { path: file } }, undefined, new AbortController().signal, false, [], shown);
    return { text, image: shown.image };
  };
  return { base, root, store, room, read };
}
afterEach(() => { vi.unstubAllGlobals(); for (const dir of dirs.splice(0)) fs.rmSync(dir, { recursive: true, force: true }); });

it('gives the agent the picture instead of its bytes as text', async () => {
  const { read, root, base } = setup();
  const { text, image } = await read('shots/a.png');
  expect(text).toBe('The picture shots/a.png is attached to this result. Look at the picture itself before you say what it shows.');
  expect(image?.mime).toBe('image/png');
  expect(fs.readFileSync(image!.path)).toEqual(png);
  // The copy's folder holds only this room's opened pictures.
  expect(fs.readdirSync(path.dirname(image!.path))).toHaveLength(1);
  expect(image!.path.startsWith(path.join(base, 'data', 'attachments', 'opened'))).toBe(true);
  expect((await read('shots/a.png', 'Look', 'ollama')).text).toContain('can’t be shown pictures here');
  expect((await read('notes.txt')).text).toBe('inside');
  fs.writeFileSync(path.join(root, 'tool.dat'), Buffer.from([1, 0, 2]));
  expect((await read('tool.dat')).text).toContain('isn’t text');
  fs.writeFileSync(path.join(root, 'big.png'), Buffer.concat([png, Buffer.alloc(5 * 1024 * 1024)]));
  expect((await read('big.png')).text).toContain('larger than 5 MB');
  expect(projectPage(root, { recursive: true }).paths).not.toContain('shots/a.png');
  expect(projectPage(root, { recursive: true, filter: '.png' }).paths).toContain('shots/a.png');
});

it('removes copies after a week', () => {
  const { store } = setup();
  const old = store.keepOpened('other', png, 'image/png').path;
  const before = new Date(Date.now() - 8 * 24 * 60 * 60_000);
  fs.utimesSync(old, before, before);
  const fresh = store.keepOpened('r', Buffer.concat([png, png]), 'image/png').path;
  expect([fs.existsSync(old), fs.existsSync(fresh)]).toEqual([false, true]);
});

it('opens a file elsewhere only when the user wrote its full path', async () => {
  const { base, root, room, read } = setup();
  const file = path.join(base, 'HAND OFF.md');
  expect((await read(file, 'Read `' + file + '` first.')).text).toBe('outside words');
  expect((await read('../HAND OFF.md', 'Read ' + file)).text).toBe('outside words');
  for (const words of ['Look', 'Read HAND OFF.md', file + '.bak', 'x' + file, base, file + 'x']) expect((await read(file, words)).text).toContain('outside the project folder');
  // An agent's own words don't open anything. A workstream's goal does.
  const said = room('Look');
  said.messages.push({ id: 'a', role: 'assistant', content: file, timestamp: 2 });
  expect(() => findFile(said, root, file)).toThrow('outside the project folder');
  expect(findFile(room('Look', { workstream: { goal: 'Follow ' + file.replaceAll('\\', '/') + '.', side: [] } } as unknown as Partial<Room>), root, file).outside).toBe(true);
  expect(findFile(room('Look', { side: [{ id: 's', role: 'user', content: file, timestamp: 1 }] }), root, file).outside).toBe(true);
  // Private files stay closed, also when they are named.
  for (const name of ['.env', 'id_rsa']) {
    const secret = path.join(base, name);
    fs.writeFileSync(secret, 'KEY=1');
    expect((await read(secret, secret)).text).toContain('Private project files are excluded.');
  }
  fs.symlinkSync(path.join(base, 'project'), path.join(base, 'link'), 'junction');
  const linked = path.join(base, 'link', 'notes.txt');
  expect((await read(linked, linked)).text).toContain('links are excluded');
  if (process.platform === 'win32') {
    for (const odd of ['\\\\host\\share\\a.txt', file + ':hidden', '\\\\.\\C:\\a.txt']) expect(() => findFile(room(odd), root, odd)).toThrow('outside the project folder');
  }
  expect((await read(path.join(base, 'gone.md'), path.join(base, 'gone.md'))).text).toContain('File not found');
});

function request(providerId: CompletionRequest['providerId'], count = 1) {
  const { store, base } = setup();
  const messages: ChatTurnMessage[] = [{ role: 'user', content: 'Look' }];
  for (let i = 0; i < count; i++) {
    messages.push({ role: 'assistant', content: '', toolCalls: [{ id: 'c' + i, name: 'read_file', arguments: { path: i + '.png' } }] },
      { role: 'tool', toolCallId: 'c' + i, toolName: 'read_file', content: 'Picture ' + i, image: store.keepOpened('r', Buffer.concat([png, Buffer.from([i])]), 'image/png') });
  }
  const own = path.join(base, 'attached', 'image-1.png');
  fs.mkdirSync(path.dirname(own));
  fs.writeFileSync(own, png);
  return { providerId, mode: 'api', model: 'default', apiKey: 'k', systemPrompt: 's', messages, images: [{ path: own, mime: 'image/png' }] } as CompletionRequest;
}

it.each([
  ['claude', runClaudeApi, (b: any) => b.messages[2].content[0].content[1].source.data],
  ['gemini', runGeminiApi, (b: any) => b.contents[2].parts[1].inlineData.data],
  ['chatgpt', (r: CompletionRequest) => runOpenAiCompatibleApi(r, 'https://x.test', 'ChatGPT'), (b: any) => b.messages[4].content[1].image_url.url.split(',')[1]],
] as const)('sends %s the opened picture with its tool result', async (id, run, find) => {
  let body: any;
  vi.stubGlobal('fetch', vi.fn(async (_url: string, init: RequestInit) => { body = JSON.parse(String(init.body)); return new Response('{}', { status: 400 }); }));
  await run(request(id)).catch(() => undefined);
  expect(find(body)).toBe(Buffer.concat([png, Buffer.from([0])]).toString('base64'));
});

it('sends only the newest pictures, and none to models that may not see them', async () => {
  const many = request('claude', 11);
  const prompt = buildCliPrompt({ ...many, mode: 'cli' });
  expect(prompt.match(/Open this copy with your own native file reader/g)).toHaveLength(8);
  expect(prompt.match(/no longer attached/g)).toHaveLength(3);
  expect(prompt.indexOf('no longer attached')).toBeLessThan(prompt.indexOf('Open this copy'));
  let body: any;
  vi.stubGlobal('fetch', vi.fn(async (_url: string, init: RequestInit) => { body = JSON.parse(String(init.body)); return new Response('{}', { status: 400 }); }));
  const local = request('ollama');
  await runOllamaApi({ ...local, images: undefined }).catch(() => undefined);
  expect(JSON.stringify(body)).not.toContain(png.toString('base64').slice(0, 12));
});

it('gives command-line agents each picture and no other folder', () => {
  for (const id of ['claude', 'gemini'] as const) {
    const req = { ...request(id, 2), mode: 'cli' as const, readOnly: true };
    const args = buildCliArgs(req, id === 'gemini' ? 'agy.exe' : 'claude.exe');
    const folders = args.flatMap((arg, i) => arg === '--add-dir' ? [args[i + 1]] : []);
    expect(folders).toHaveLength(2);
    expect(folders).toEqual([path.dirname(req.images![0].path), path.dirname(req.messages[2].image!.path)]);
  }
  const codex = { ...request('chatgpt', 2), mode: 'cli' as const, readOnly: true };
  const args = buildCliArgs(codex, 'codex.exe');
  const pictures = args.flatMap((arg, i) => arg === '--image' ? [args[i + 1]] : []);
  expect(pictures).toHaveLength(3);
  // The number in the text is the picture's place on the command line.
  const prompt = buildCliPrompt(codex);
  for (const [n, message] of [[1, codex.messages[2]], [2, codex.messages[4]]] as const) {
    const place = Number(new RegExp(message.content + '\\n\\[It is attached image (\\d)').exec(prompt)![1]);
    expect(pictures[place - 1], String(n)).toBe(message.image!.path);
  }
});
