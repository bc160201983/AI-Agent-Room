import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, expect, it, vi } from 'vitest';
import { Attachment, maxFileBytes, maxFiles, maxText } from '../shared/attachments';
import { AttachmentStore, loadAttachment, validateAttachments } from '../electron/services/attachments';
import { runClaudeApi, runGeminiApi, runOllamaApi, runOpenAiCompatibleApi } from '../electron/providers/apiAdapters';
import { buildCliArgs, buildCliPrompt } from '../electron/providers/cliAdapters';
import type { CompletionRequest } from '../electron/providers/types';
import type { Room } from '../shared/types';

let temp: string | undefined;
function fixture() {
  temp = fs.mkdtempSync(path.join(os.tmpdir(),'room-attachments-'));
  return temp;
}
afterEach(() => {
  vi.unstubAllGlobals();
  if (temp) fs.rmSync(temp, {recursive:true,force:true});
  temp = undefined;
});

const data = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=';
const image: Attachment = {kind:'image',name:'photo.png',size:Buffer.byteLength(data,'base64'),mime:'image/png',data};
const file: Attachment = {kind:'text',name:'x.ts',size:4,data:'test',truncated:false};

it('reads the selected bytes outside the project without sending the absolute path', async () => {
  const base = fixture();
  const root = path.join(base,'project');
  fs.mkdirSync(root);
  const external = path.join(base,'notes.txt');
  fs.writeFileSync(external,'café');
  const result = await loadAttachment(external,root);
  fs.writeFileSync(external,'changed');
  expect(result.name).toBe('notes.txt');
  expect(new TextDecoder().decode(result.bytes)).toBe('café');
  expect((await loadAttachment('../notes.txt',root,true)).error).toMatch(/escapes/);
  expect((await loadAttachment('notes.txt',null,true)).error).toMatch(/Open the project/);
  fs.mkdirSync(path.join(root,'src'));
  const local = path.join(root,'src','notes.txt');
  fs.writeFileSync(local,'local');
  expect(await loadAttachment(local,root)).toEqual(await loadAttachment('src/notes.txt',root,true));
  expect((await loadAttachment(local,root)).name).toBe('src/notes.txt');
});

it('reports missing, private, empty and oversized files without reading their contents', async () => {
  const root = fixture();
  const target = path.join(root,'sample.txt');
  expect((await loadAttachment(target)).error).toBeTruthy();
  fs.writeFileSync(target,'');
  expect((await loadAttachment(target)).error).toMatch(/empty/);
  fs.truncateSync(target,maxFileBytes+1);
  expect((await loadAttachment(target)).error).toMatch(/16 MB/);
  fs.writeFileSync(path.join(root,'.env'),'unavailable');
  expect((await loadAttachment(path.join(root,'.env'))).error).toMatch(/Private/);
  expect((await loadAttachment(root)).error).toMatch(/regular file/);
});

it('rechecks the message limits, names and encoded image data at send time', () => {
  expect(()=>validateAttachments([file,image])).not.toThrow();
  expect(()=>validateAttachments(Array(maxFiles+1).fill(file))).toThrow(/up to/);
  expect(()=>validateAttachments([{...file,name:'.ssh/config'}])).toThrow(/Private/);
  expect(()=>validateAttachments([{...file,data:'a'.repeat(maxText+1)}])).toThrow(/excerpt/);
  expect(()=>validateAttachments([{...image,mime:'image/jpeg'}])).toThrow(/Invalid image/);
  expect(()=>validateAttachments([{...image,size:1}])).toThrow(/Invalid image/);
});

it('keeps sent images scoped to their own turn for a retry after reopening a room', () => {
  const base = fixture();
  const store = new AttachmentStore(base);
  expect(store.saveImages([file])).toBeUndefined();
  const imageSet = store.saveImages([file,image,image]);
  const room = {messages:[
    {role:'user',id:'first',imageSet}, {role:'assistant',id:'answer'}, {role:'user',id:'next'},
  ]} as Room;
  const reopened = new AttachmentStore(base);
  expect(reopened.imagesFor(room)).toBeUndefined();
  const files = reopened.imagesFor(room,'answer')!;
  expect(files.map(f=>path.basename(f.path))).toEqual(['image-1.png','image-2.png']);
  expect(fs.readFileSync(files[0].path,'base64')).toBe(data);
  expect(reopened.imagesFor(room,'unknown')).toBeUndefined();
});

function request(providerId: CompletionRequest['providerId']): CompletionRequest {
  const picture = path.join(fixture(),'picture.png');
  fs.writeFileSync(picture,data,'base64');
  return {providerId,model:'default',mode:'api',apiKey:'test',systemPrompt:'test',
    images:[{path:picture,mime:'image/png'}],
    messages:[{role:'user',content:'old'},{role:'assistant',content:'response'},
      {role:'user',content:'current'}, {role:'tool',content:'result'}]};
}

it.each(['claude','gemini','chatgpt','openrouter','ollama'] as const)(
  'places image bytes once on the latest user message for %s', async provider => {
    const req = request(provider);
    let encoded = '';
    vi.stubGlobal('fetch',async (_url:string, init:RequestInit)=>{
      encoded = String(init.body);
      return new Response('{}');
    });
    if (provider === 'claude') await runClaudeApi(req);
    else if (provider === 'gemini') await runGeminiApi(req);
    else if (provider === 'ollama') await runOllamaApi(req);
    else await runOpenAiCompatibleApi(req,provider,'https://example.invalid');
    expect(encoded.split(data)).toHaveLength(2);
    expect(encoded).not.toContain('picture.png');
    const body = JSON.parse(encoded);
    const turn = (body.messages || body.contents).at(-2);
    expect(JSON.stringify(turn)).toContain('current');
    if (provider === 'claude') expect(turn.content[0].source).toEqual({type:'base64',media_type:'image/png',data});
    else if (provider === 'gemini') expect(turn.parts[1].inlineData).toEqual({mimeType:'image/png',data});
    else if (provider === 'ollama') expect(turn.images).toEqual([data]);
    else expect(turn.content[1].image_url.url).toBe('data:image/png;base64,'+data);
  });

it('uses image arguments for Codex and scopes native file readers to the message folder', () => {
  const req = request('chatgpt');
  req.mode = 'cli';
  const picture = req.images![0].path;
  expect(buildCliArgs(req).slice(-3)).toEqual(['--image',picture,'-']);
  expect(buildCliPrompt(req)).not.toContain(picture);
  for (const [providerId, binary, option] of [
    ['claude','claude','--add-dir'],['gemini','agy','--add-dir'],['gemini','gemini','--include-directories'],
  ] as const) {
    const cli = {...req,providerId};
    const args = buildCliArgs(cli,binary);
    expect(args).toContain(option);
    expect(args[args.indexOf(option)+1]).toBe(path.dirname(picture));
    expect(buildCliPrompt(cli)).toContain(picture);
    expect(buildCliArgs({...cli,images:undefined},binary)).not.toContain(option);
  }
});
