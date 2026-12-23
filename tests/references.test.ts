import { expect, it } from 'vitest';
import { citedLines, fileReference } from '../src/references';

it('preserves the filename and line range in Windows project references', () => {
  expect(fileReference('file:///F:/project/test%20run/log.md#L73-L101')).toEqual({
    path:'F:/project/test run/log.md',lines:{start:73,end:101},
  });
  expect(fileReference('/C:/code/main.ts#L4')).toEqual({path:'C:/code/main.ts',lines:{start:4,end:4}});
  expect(fileReference('C:%5Ccode%5Cindex.ts#L4-6')).toEqual({path:'C:/code/index.ts',lines:{start:4,end:6}});
  expect(fileReference('src/file%23one.ts')).toEqual({path:'src/file#one.ts'});
  expect(fileReference('file:///home/user/log.md#L4-2')).toEqual({path:'/home/user/log.md'});
});

it('ignores remote and malformed file references', () => {
  for (const url of ['file://server/share/book', '//server/file', 'file:////remote/a', 'file:///C:/bad%00name',
    'invalid%ZZ','%5C%5Cserver%5Cfile','data:text/plain,test','javascript:alert(1)','#section']) {
    expect(fileReference(url)).toBeUndefined();
  }
});

it('keeps line excerpts bounded, numbered and highlighted even in long files', () => {
  const text = 'test data\r\n'.repeat(8951)+'target\r\nsecond\r\ncontext';
  const rows = citedLines(text,{start:8952,end:8953});
  expect(rows).toHaveLength(6);
  expect(rows.filter(r=>r.selected)).toEqual([
    {n:8952,text:'target',selected:true},{n:8953,text:'second',selected:true},
  ]);
  expect(citedLines(text,{start:1,end:100000})).toHaveLength(250);
  expect(citedLines('short',{start:99999999,end:99999999})).toEqual([]);
});
