// Opt in explicitly. This check uses the installed Antigravity account and quota.
// The normal test suite only uses simulated providers.
import { randomBytes } from 'node:crypto';
import { mkdtempSync, rmdirSync, unlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { runCliProvider } from '../electron/providers/cliAdapters';

if (!process.argv.includes('--sample-only')) throw new Error('Pass --sample-only to run a live Gemini check.');
const folder = mkdtempSync(join(tmpdir(), 'agent-room-sample-'));
const file = join(folder, 'sample.txt');
const code = randomBytes(10).toString('hex');
writeFileSync(file, 'Sample verification code = ' + code + '\n', {flag:'wx'});
const controller = new AbortController();
const timeout = setTimeout(() => controller.abort(), 120000);
try {
  const result = await runCliProvider({
    providerId:'gemini', mode:'cli', model:'gemini-4-neon-high',
    readOnly:true, cwd:folder, signal:controller.signal,
    systemPrompt:'This is a read-only file test. Only inspect sample.txt in the current directory. Do not use a shell, other files, or external tools.',
    messages:[{role:'user',content:'Use your built-in file reader to open sample.txt. What is the verification code? Return just the exact code.'}],
    onWork(kind,target) {
      const item = target === 'sample.txt' ? 'sample.txt' : 'other';
      return (_detail,state) => console.log('Activity',kind,item,state);
    },
  });
  if (!result.text.includes(code)) throw new Error('The reply did not contain the code from the file.');
  console.log('Verified the random code from sample.txt with',result.rawModel);
} finally {
  clearTimeout(timeout);
  unlinkSync(file);
  rmdirSync(folder);
}
