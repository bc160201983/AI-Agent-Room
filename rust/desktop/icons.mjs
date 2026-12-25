// Writes the icons the window uses from lucide, the set the Electron app uses (ISC licence).
// Run from the project folder: node rust/desktop/icons.mjs
import fs from 'node:fs';
import { createRequire } from 'node:module';
import path from 'node:path';

const names = [
  'archive', 'archive-restore', 'arrow-down', 'arrow-left', 'arrow-right-left', 'arrow-up', 'arrow-up-right', 'at-sign', 'bell', 'blocks', 'bookmark-plus', 'bot', 'box', 'brain', 'bug',
  'check', 'chevron-down', 'chevron-right', 'chevron-up', 'circle', 'circle-alert', 'circle-arrow-up', 'circle-check', 'circle-dot', 'circle-help', 'circle-slash', 'circle-stop',
  'circle-x', 'code-xml', 'coins', 'columns-3', 'command', 'copy', 'crown', 'download', 'ellipsis', 'external-link', 'file', 'file-archive', 'file-code-2', 'file-diff', 'file-pen-line', 'file-plus-2', 'file-text', 'file-x-2', 'flame',
  'folder', 'folder-input', 'folder-open', 'folder-plus', 'folder-search', 'gauge', 'git-branch', 'git-fork', 'git-merge', 'git-pull-request', 'git-pull-request-closed', 'github', 'image', 'import', 'keyboard', 'layers', 'list-plus', 'list-todo', 'lock-keyhole',
  'lock-keyhole-open', 'maximize-2', 'message-circle-question', 'message-square', 'message-square-share', 'message-square-text', 'messages-square', 'minimize-2',
  'minus', 'monitor', 'moon', 'notebook-text', 'panel-left', 'panel-right', 'paperclip', 'pause', 'pencil', 'play', 'plus', 'quote', 'refresh-cw', 'rotate-ccw', 'rotate-cw', 'save', 'scale',
  'scan-search', 'search', 'send', 'settings-2', 'shield', 'shield-alert', 'shield-check', 'shield-half', 'shield-off', 'slash',
  'sliders-horizontal', 'smartphone', 'sparkles', 'square', 'square-pen', 'square-terminal', 'sun', 'tag', 'telescope', 'terminal', 'trash-2', 'triangle-alert', 'user-cog', 'users', 'waypoints', 'workflow', 'x', 'zap',
];
const root = process.argv[2] ?? '.';
const lucide = path.join(path.dirname(createRequire(path.resolve(root, 'package.json')).resolve('lucide-react/package.json')), 'dist/esm/icons');
const rows = names.map(name => {
  const nodes = new Function('return ' + /createLucideIcon\("[^"]+", (\[[\s\S]*\])\);/.exec(fs.readFileSync(path.join(lucide, name + '.js'), 'utf8'))[1])();
  const body = nodes.map(([tag, { key: _key, ...attributes }]) => '<' + tag + Object.entries(attributes).map(([k, v]) => ` ${k}="${v}"`).join('') + '/>').join('');
  return `pub const ${name.toUpperCase().replaceAll('-', '_')}: Glyph = Glyph { path: "glyph/${name}.svg", body: r#"${body}"# };`;
});
fs.writeFileSync(new URL('./src/glyphs.rs', import.meta.url), '//! Made by icons.mjs from lucide (ISC licence). Don\'t edit.\n\nuse crate::icons::Glyph;\n\n' + rows.join('\n')
  + `\n\n/// Every icon above, for the window to load by its path.\npub const ALL: [Glyph; ${names.length}] = [${names.map(name => name.toUpperCase().replaceAll('-', '_')).join(', ')}];\n`);
