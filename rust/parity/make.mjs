import { build } from 'esbuild';
import { fileURLToPath, pathToFileURL } from 'node:url';
import fs from 'node:fs';

for (const name of process.argv[2] ? [process.argv[2]] : ['make', 'agents', 'engine']) {
  const out = fileURLToPath(new URL(`./${name}.built.mjs`, import.meta.url));
  await build({ entryPoints: [fileURLToPath(new URL(`./${name}.ts`, import.meta.url))], outfile: out, bundle: true, platform: 'node', format: 'esm',
    // The app looks for its background workers here. Without them it does their work itself.
    define: { __dirname: '"no-workers"' } });
  try { await import(pathToFileURL(out).href); } finally { fs.rmSync(out); }
}
