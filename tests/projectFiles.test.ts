import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, expect, it, vi } from 'vitest';
import { projectPage, projectSearch } from '../electron/services/projectFiles';
import { WorkspaceService } from '../electron/services/workspaceService';

const dirs: string[] = [];
function fixture() {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'room-project-'));
  dirs.push(root);
  const put = (file: string, contents: string) => {
    const absolute = path.join(root, file);
    fs.mkdirSync(path.dirname(absolute), {recursive:true});
    fs.writeFileSync(absolute, contents);
  };
  return {root,put};
}

afterEach(() => {
  for (const root of dirs.splice(0)) fs.rmSync(root, {recursive:true,force:true});
});

it('searches beyond 900 files, six levels and 350 KiB, including matches across chunk boundaries', () => {
  const {root,put} = fixture();
  for (let i = 0; i < 905; i++) put('a'+i+'.ts','other');
  const file = 'src/core/components/account/services/data/alpha/beta/checkout.ts';
  put(file, 'z'.repeat(65534)+'BOUNDARY_MATCH\n'+('x'.repeat(200)+'\n').repeat(2000)+'late_marker');
  expect(projectSearch(root,'boundary_match').matches).toMatchObject([{filePath:file,line:1,preview:expect.stringContaining('BOUNDARY_MATCH')}]);
  expect(new WorkspaceService().readFile(root,file,{maxChars:12000}).totalLines).toBe(2002);
  const hits = projectSearch(root, 'LATE_MARKER');
  expect(hits).toMatchObject({truncated:false, matches:[{filePath:file,line:2002}]});
  expect(new WorkspaceService().readFile(root,file,{startLine:2002}).content).toContain('late_marker');
  const first = projectPage(root, {recursive:true});
  expect(first.nextOffset).toBeGreaterThan(0);
  let page = first;
  const paths = [...page.paths];
  while (page.nextOffset) {
    page = projectPage(root, {recursive:true,offset:page.nextOffset});
    paths.push(...page.paths);
  }
  expect(paths).toContain(file);
  expect(new Set(paths).size).toBe(paths.length);
  expect(projectPage(root, {recursive:true,filter:'checkout'}).paths).toEqual([file]);
}, 20000);

it('paginates both bulk reads and results without cutting off remaining files', () => {
  const {root,put} = fixture();
  put('src/a.ts', 'match\nmatch\n'+'A'.repeat(10000));
  put('src/b.ts', 'match\n'+'B'.repeat(9000));
  const first = projectPage(root, {recursive:true},true);
  expect(first.files).toMatchObject([{path:'src/a.ts',truncated:false}]);
  expect(first.nextOffset).toBe(1);
  const last = projectPage(root, {recursive:true,offset:first.nextOffset},true);
  expect(last.files).toMatchObject([{path:'src/b.ts',truncated:false}]);
  expect(last.nextOffset).toBeUndefined();
  const search = projectSearch(root, 'match', {maxMatches:2});
  expect(search.nextOffset).toBe(2);
  expect(projectSearch(root, 'match', {offset:search.nextOffset})).toMatchObject({
    matches:[{filePath:'src/b.ts',line:1}], truncated:false,
  });
});

it('resumes slow searches across UTF-8 block boundaries, long lines and deferred logs', async () => {
  const {root,put} = fixture();
  put('a.log','café marker from a log');
  put('docs/README.md','first\n'+'x'.repeat(65526)+'café marker\nsecond\nCAFÉ MARKER');
  put('src/main.ts','café marker'+'y'.repeat(140000)+'café marker\ncafé marker\n');
  const service = new WorkspaceService();
  const expected = projectSearch(root,'café marker').matches;
  expect(expected.map(hit=>[hit.filePath,hit.line])).toEqual([
    ['docs/README.md',2],['docs/README.md',4],['src/main.ts',1],['src/main.ts',2],['a.log',1],
  ]);
  const collected = [];
  let cursor: string | undefined;
  let pages = 0;
  do {
    // A zero time budget yields one block per slice, independent of disk speed.
    const result = await service.search(root,'café marker',{timeLimitMs:0,cursor,maxMatches:1});
    if (!pages) {
      expect(result.truncated).toBe(true);
      expect(result.matches).toEqual([]);
    }
    collected.push(...result.matches);
    cursor = result.nextCursor;
    expect(++pages).toBeLessThan(15);
  } while (cursor);
  expect(pages).toBeGreaterThan(4);
  expect(collected).toEqual(expected);
  await expect(service.search(root,'example',{cursor:'../../invalid'})).rejects.toThrow(/cursor/);
});

it('reports ongoing file counts and returns useful hits before finishing a slow scan', () => {
  const {root,put} = fixture();
  put('README.md','the target');
  put('src/a.ts','something else');
  put('src/b.ts','the target');
  const progress = vi.fn();
  let clock = 0;
  const now = vi.spyOn(Date, 'now').mockImplementation(() => (clock += 600));
  try {
    const first = projectSearch(root,'target',{timeLimitMs:1500},progress);
    expect(first.matches.map(m=>m.filePath)).toEqual(['README.md']);
    expect(first.truncated).toBe(true);
    expect(first.nextCursor).toBeTruthy();
    expect(progress).toHaveBeenCalledWith({files:2,matches:1});
    const next = projectSearch(root,'target',{cursor:first.nextCursor});
    expect(next.matches.map(m=>m.filePath)).toEqual(['src/b.ts']);
  } finally { now.mockRestore(); }
});

it('keeps common private files and generated folders out of project pages and search', () => {
  const {root,put} = fixture();
  put('src/main.ts', 'public');
  put('.env.example', 'example');
  put('config.env.ts', 'source');
  for (const file of ['.env','.env.local','prod.env','db.env.local','credentials.json','tls.key','.ssh/id_rsa','.git/config','node_modules/lib/a.js','dist/b.js'])
    put(file,'excluded');
  expect(projectPage(root,{recursive:true},true).paths.sort()).toEqual(['.env.example','config.env.ts','src/main.ts']);
  expect(projectSearch(root,'excluded').matches).toHaveLength(0);
  const workspace = new WorkspaceService();
  expect(() => workspace.readFile(root,'.env')).toThrow(/Private/);
  expect(() => projectPage(root,{directory:'../'})).toThrow(/escapes/);
});
