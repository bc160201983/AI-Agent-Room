const {dialog} = require('electron');
const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');
const {zipSync,strToU8} = require('fflate');

function textPdf() {
  const line = 'BT /F1 12 Tf 40 700 Td (PDF_SPEC_MARKER) Tj ET';
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>',
    '<< /Length ' + line.length + ' >>\nstream\n' + line + '\nendstream',
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
  ];
  let doc='%PDF-1.4\n';
  const offsets = [];
  objects.forEach((obj,i)=>{offsets.push(doc.length);doc+=(i+1)+' 0 obj\n'+obj+'\nendobj\n';});
  const start = doc.length;
  doc += 'xref\n0 6\n0000000000 65535 f \n' + offsets.map(n=>String(n).padStart(10,'0')+' 00000 n \n').join('');
  return doc + 'trailer\n<< /Root 1 0 R /Size 6 >>\nstartxref\n' + start + '\n%%EOF\n';
}

// Exercise Chromium's file-backed drop path in the temporary offscreen window.
// A JS-created File alone doesn't cover disk access or directory detection.
async function dropFromDisk({win, evaluate, until}, paths) {
  const point = await evaluate(`(() => {
    const box = document.querySelector('.prompt-box textarea').getBoundingClientRect();
    return {x:box.x + box.width / 2, y:box.y + box.height / 2};
  })()`);
  const data = {items:[], files:paths, dragOperationsMask:1};
  const driver = win.webContents.debugger;
  driver.attach();
  try {
    const dispatch = type => driver.sendCommand('Input.dispatchDragEvent', {type,...point,data});
    await dispatch('dragEnter');
    await dispatch('dragOver');
    await until("!!document.querySelector('.file-drop')");
    await dispatch('drop');
    await until("!document.querySelector('.file-drop') && !document.querySelector('.attachments [role=status]')");
  } finally {driver.detach();}
}

module.exports = async function attachments({win,db,dir,evaluate,click,pick,chooseMode,until,snap,requests,emitEvent,wait}) {
  const room = db.createRoom('Cart review',null);
  win.setContentSize(1440,940);
  const load = new Promise(resolve=>win.webContents.once('did-finish-load',resolve));
  win.reload();
  await load;
  await until("document.querySelector('.room-header strong')?.textContent==='Cart review' && !!document.querySelector('.agent-row .ready')");
  const files = ['requirements.md','spec.pdf','review.docx'].map(name=>path.join(dir,name));
  fs.writeFileSync(files[0],'REQUIREMENTS_MARKER');
  fs.writeFileSync(files[1],textPdf());
  fs.writeFileSync(files[2],zipSync({'word/document.xml':strToU8('<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>WORD_REVIEW_MARKER</w:t></w:r></w:p></w:body></w:document>')}));
  const open = dialog.showOpenDialog;
  let chosen = [];
  let pickerOptions;
  dialog.showOpenDialog = async (_owner, options)=>{
    pickerOptions = options;
    return {filePaths:chosen, canceled: !chosen.length};
  };
  const count = () => evaluate("document.querySelectorAll('.attachment').length");
  const attach = () => pick('.add-button','Add files');
  try {
    await attach();
    assert.deepEqual(pickerOptions.properties,['openFile','multiSelections']);
    assert.equal(await count(),0);
    chosen = files;
    await attach();
    await until("!document.querySelector('.attachments [role=status]')");
    assert.equal(await count(),3,await evaluate("document.querySelector('.toast')?.innerText"));
    assert.equal(db.getRoom(room.id).workspacePath,null);
  } finally {dialog.showOpenDialog = open;}

  await click('[aria-label="Preview attachment spec.pdf"]');
  assert.match(await evaluate("document.querySelector('.attachment-preview pre').innerText"),/PDF_SPEC_MARKER/);
  await click('[aria-label="Close preview"]');
  const dispatch = async (target, type, files) => evaluate('(() => {'+
    'const transfer = new DataTransfer();'+files+
    'const event = new DragEvent('+JSON.stringify(type)+',{dataTransfer:transfer,bubbles:true,cancelable:true});'+
    'document.querySelector('+JSON.stringify(target)+').dispatchEvent(event);return event.defaultPrevented;})()');
  const drop = "transfer.items.add(new File(['CART_SOURCE_MARKER'],'cart.ts'));transfer.items.add(new File(['TEST_SOURCE_MARKER'],'cart.test.ts'));";
  assert.ok(await dispatch('.stage','dragenter',drop));
  await until("!!document.querySelector('.file-drop')");
  await dispatch('.stage','dragleave',drop);
  await until("!document.querySelector('.file-drop')");
  assert.ok(await dispatch('.stage','dragenter',drop));
  await until("!!document.querySelector('.file-drop')");
  await snap('Drop-Files');
  assert.ok(await dispatch('.prompt-box textarea','dragover',drop));
  assert.ok(await dispatch('.prompt-box textarea','drop',drop));
  await until("!document.querySelector('.file-drop') && document.querySelectorAll('.attachment').length===5");
  await dispatch('.stage','drop',drop);
  await wait(100);
  assert.equal(await count(),5);
  await dropFromDisk({win,evaluate,until},[dir]);
  await until("document.querySelector('.toast')?.innerText.includes('Drop individual files')");
  await click('.toast');
  assert.equal(await count(),5);
  await click('[aria-label="Remove cart.test.ts"]');
  assert.equal(await count(),4);
  const shot = (await win.webContents.capturePage({x:10,y:10,width:200,height:50})).toPNG().toString('base64');
  assert.ok(shot);
  const paste = async data => evaluate("(()=>{const d=new DataTransfer();d.items.add(new File([Uint8Array.from(atob("+JSON.stringify(data)+"),c=>c.charCodeAt(0))],'header.png',{type:'image/png'}));document.querySelector('textarea').dispatchEvent(new ClipboardEvent('paste',{clipboardData:d,bubbles:true,cancelable:true}));})()");
  await paste(shot);
  await until("!!document.querySelector('.attachment img')");
  const second = (await win.webContents.capturePage({x:5,y:5,width:420,height:160})).toPNG().toString('base64');
  await paste(second);
  await until("document.querySelectorAll('.attachment img').length===2");
  await click('[aria-label="Preview attachment header (2).png"]');
  assert.equal(await evaluate("document.querySelector('.attachment-preview img').src"),'data:image/png;base64,'+second);
  await click('[aria-label="Close preview"]');
  await click('[aria-label="Remove header (2).png"]');
  assert.equal(await count(),5);
  await click('.room-link:last-of-type button');
  assert.equal(await count(),0);
  await click('.room-link:first-of-type button');
  assert.equal(await count(),5);
  await snap('File-Attachments');
  await dispatch('.stage','drop',"transfer.items.add(new File(['ignored'],'.env'));");
  await until("document.querySelector('.toast')?.innerText.includes('Private files')");
  await click('.toast');
  assert.equal(await count(),5);
  const diskText = path.join(dir,'Review notes café.md');
  const diskImage = path.join(dir,'Sample image.jpg');
  const jpeg = (await win.webContents.capturePage({x:15,y:15,width:240,height:80})).toJPEG(90);
  fs.writeFileSync(diskText,'NOTES_FROM_DISK');
  fs.writeFileSync(diskImage,jpeg);
  await dropFromDisk({win,evaluate,until},[diskText,diskImage]);
  assert.equal(await count(),7,await evaluate("document.querySelector('.toast')?.innerText"));
  await click('[aria-label="Preview attachment Review notes café.md"]');
  assert.equal(await evaluate("document.querySelector('.attachment-preview pre').innerText"),'NOTES_FROM_DISK');
  await click('[aria-label="Close preview"]');
  await click('[aria-label="Preview attachment Sample image.jpg"]');
  assert.ok(await evaluate("document.querySelector('.attachment-preview img').src") === 'data:image/jpeg;base64,'+jpeg.toString('base64'));
  await click('[aria-label="Close preview"]');
  // Changes on disk after the preview must not change the message or retry.
  fs.writeFileSync(diskText,'NEWER_DISK_CONTENT');
  fs.writeFileSync(diskImage,'changed');
  await chooseMode('Council');
  await click('.send');
  await until("!!document.querySelector('.combined-answer') && !document.querySelector('.activity')");
  assert.equal(requests.length,4);
  function assertCouncilFiles(request) {
    const prompt = request.messages[0].content;
    for(const marker of ['REQUIREMENTS_MARKER','CART_SOURCE_MARKER','PDF_SPEC_MARKER','WORD_REVIEW_MARKER','NOTES_FROM_DISK']) assert.ok(prompt.includes(marker),marker);
    assert.doesNotMatch(prompt,/TEST_SOURCE_MARKER|ignored|NEWER_DISK_CONTENT/);
    assert.deepEqual(request.images.map(image=>image.mime),['image/png','image/jpeg']);
    assert.equal(fs.readFileSync(request.images[0].path).toString('base64'),shot);
    assert.ok(fs.readFileSync(request.images[1].path).equals(jpeg));
  }
  requests.forEach(assertCouncilFiles);
  assert.equal(await count(),0);
  assert.ok(await evaluate("document.body.innerText.includes('requirements.md')"));
  await click('[aria-label="Retry Gemini"]');
  await until("!!document.querySelector('.synthesize') && !document.querySelector('.activity')");
  assert.equal(requests.length,5);
  assertCouncilFiles(requests[4]);
  assert.deepEqual(requests[4].images,requests[0].images);
  const root = path.join(dir,'attachment-project');
  fs.mkdirSync(root);
  fs.writeFileSync(path.join(root,'example.ts'),'PROJECT_ATTACHMENT');
  const updated = db.patchRoom(room.id,{workspacePath:root});
  emitEvent({type:'room_updated',room:updated});
  const selector = '[title="Preview example.ts"]';
  await until("!!document.querySelector('[title=\"Preview example.ts\"]')");
  await evaluate("(() => {const d = new DataTransfer();document.querySelector('[title=\"Preview example.ts\"]').dispatchEvent(new DragEvent('dragstart',{bubbles:true,dataTransfer:d}));document.querySelector('.timeline').dispatchEvent(new DragEvent('drop',{bubbles:true,dataTransfer:d,cancelable:true}));})()");
  await until("!!document.querySelector('.attachment')");
  await click('[aria-label="Remove example.ts"]');
  await click(selector);
  await until("!!document.querySelector('.attachment-preview[open]')");
  await click('.attachment-preview [aria-label="Attach to prompt"]');
  await until("!!document.querySelector('.attachment')");
  await click('[aria-label="Remove example.ts"]');
  await click('.files .group button:last-child');
  await until("!!document.querySelector('.attachment')");
  await click('.send');
  await until("document.querySelectorAll('.combined-answer').length===1 && !document.querySelector('.activity')");
  assert.ok(requests.at(-1).messages[0].content.includes('PROJECT_ATTACHMENT'));
  assert.equal(requests.at(-1).images,undefined);
  await dispatch('.stage','drop',"transfer.items.add(new File([new Uint8Array([0,0,1])],'binary.bin'));");
  await until("document.querySelector('.toast')?.innerText.includes('Unsupported file')");
  await click('.toast');
  assert.equal(await count(),0);
  for(const [mode, calls] of [['Lead',1],['Pipeline',3]]) {
    const start = requests.length;
    await chooseMode(mode);
    await dispatch('.stage','drop',"transfer.items.add(new File([new Uint8Array([255,254,65,0,66,0,67,0])],'unicode.txt'));"+
      "transfer.items.add(new File(['文'.repeat(12001)],'large.txt'));");
    await until("document.querySelectorAll('.attachment').length===2 && !!document.querySelector('.attachment em')");
    await click('[aria-label="Preview attachment large.txt"]');
    assert.equal(await evaluate("document.querySelector('.attachment-preview pre').textContent.length"),12000);
    await click('[aria-label="Close preview"]');
    await paste(shot);
    await until("!!document.querySelector('.attachment img')");
    await click('.send');
    await until("!document.querySelector('.attachment') && !document.querySelector('.activity')");
    assert.equal(requests.length,start+calls);
    for(const request of requests.slice(start)) {
      assert.equal(request.images.length,1);
      const prompt = request.messages.filter(m=>m.role==='user').at(-1).content;
      assert.ok(prompt.includes('ABC'));
      assert.ok(prompt.includes('文'.repeat(12000)));
      assert.ok(!prompt.includes('文'.repeat(12001)));
    }
  }
  console.log('Attachments checked with picker, disk files, folder rejection, drop, paste, previews, excerpts, PDF, DOCX, images, project tree, draft isolation, Lead, Pipeline, Council and retry.');
};
