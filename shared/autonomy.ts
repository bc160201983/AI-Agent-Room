import type { Autonomy } from './types';

export const autonomyLevels: { id: Autonomy; title: string; desc: string }[] = [
  { id: 'low', title: 'Low autonomy', desc: 'Edits files. Asks before every command and before deleting a file.' },
  { id: 'medium', title: 'Medium autonomy', desc: 'Also deletes files and runs your tests and builds. Asks before any other command.' },
  { id: 'high', title: 'High autonomy', desc: 'Also runs most other commands. Asks before ones that look like they delete, publish or reach outside the project.' },
  { id: 'full', title: 'Full access', desc: 'Runs every command without asking, even ones that delete, publish or reach outside the project. Use it only for a project you can restore.' },
];

export const isAutonomy = (value: unknown): value is Autonomy => autonomyLevels.some(level => level.id === value);

// Common project tasks. Anything not matched exactly is treated as unknown, so it isn't routine.
const routine = [
  /^(npm|pnpm|yarn|bun) (run )?(test|test:unit|build|lint|typecheck|type-check|check|coverage|format:check)( .*)?$/,
  /^cargo (test|build|check|clippy)( .*)?$/,
  /^cargo fmt --check$/,
  /^go (test|build|vet)( .*)?$/,
  /^dotnet (test|build)( .*)?$/,
  /^(pytest|python3? -m (pytest|unittest))( .*)?$/,
  /^(mvn|gradle) (test|compile|build|check)$/,
  /^make (test|build|check|lint)$/,
  /^git status( (-s|-sb|--short))?$/,
  /^git (diff|log|show)( (--stat|--oneline|--name-only|--name-status|--cached|--staged|-\d+|-n \d+|HEAD(~\d+)?))*$/,
  /^(node|npm|pnpm|yarn|python3?|git|cargo|go|dotnet|java|tsc) --version$/,
];

// Programs that delete, overwrite, publish, install for the whole computer, or hide what they really do.
const riskyPrograms = new Set([
  'rm', 'rmdir', 'rd', 'del', 'erase', 'unlink', 'shred', 'trash', 'truncate', 'remove-item', 'ri', 'clear-content', 'rimraf',
  'mv', 'move', 'move-item', 'ren', 'rename', 'cp', 'copy', 'copy-item', 'xcopy', 'robocopy', 'tee', 'dd', 'ln', 'mklink', 'set-content', 'out-file',
  'format', 'diskpart', 'mkfs', 'fdisk', 'mount', 'umount', 'shutdown', 'reboot', 'logoff', 'reg', 'regedit', 'sc', 'net', 'netsh', 'schtasks', 'wmic', 'bcdedit',
  'taskkill', 'kill', 'pkill', 'killall', 'stop-process', 'chmod', 'chown', 'icacls', 'takeown', 'attrib', 'sudo', 'su', 'doas', 'runas', 'setx', 'crontab', 'at', 'systemctl', 'service', 'launchctl',
  'curl', 'wget', 'invoke-webrequest', 'invoke-restmethod', 'iwr', 'irm', 'ssh', 'scp', 'sftp', 'rsync', 'ftp', 'nc', 'ncat', 'telnet', 'certutil', 'bitsadmin',
  'winget', 'choco', 'scoop', 'brew', 'apt', 'apt-get', 'yum', 'dnf', 'pacman', 'snap', 'msiexec',
  'docker', 'podman', 'kubectl', 'helm', 'terraform', 'aws', 'gcloud', 'az', 'gh', 'glab', 'heroku', 'vercel', 'netlify', 'fly', 'flyctl', 'firebase', 'wrangler', 'supabase', 'railway', 'twine',
  'svn', 'hg', 'psql', 'mysql', 'mongo', 'mongosh', 'redis-cli', 'sqlite3', 'dropdb', 'createdb',
  'bash', 'sh', 'zsh', 'cmd', 'powershell', 'pwsh', 'wsl', 'eval', 'exec', 'source', 'iex', 'invoke-expression', 'start', 'start-process', 'xargs', 'env', 'nohup', 'osascript', 'cscript', 'wscript', 'mshta', 'rundll32', 'regsvr32', 'forfiles', 'for', 'if', 'while', 'call', 'time', 'timeout', 'command', 'nice', 'busybox', 'watch',
]);
// PowerShell names say what they do. These change files, settings, programs or other computers, and so do their short names.
const riskyVerb = /^(remove|move|rename|clear|set|stop|restart|invoke|start|add|copy|export|install|uninstall|update|register|unregister|enable|disable|enter|send|publish|save|mount|dismount|reset|new|tee)-[a-z]+$/;
const harmlessCmdlets = new Set(['new-item', 'new-guid', 'new-timespan', 'set-location', 'start-sleep']);
const riskyAliases = new Set(['mi', 'mp', 'rni', 'rnp', 'rp', 'sp', 'si', 'clc', 'cli', 'clp', 'ac', 'cpi', 'cpp', 'epcsv', 'spps', 'saps', 'sajb', 'sasv', 'spsv', 'icm', 'ii', 'nsn', 'etsn']);
const searchPrograms = new Set(['rg', 'grep', 'findstr', 'select-string', 'sls', 'ag', 'ack']);
// Git can rewrite or discard work in many ways, so only commands that read or stage are fine.
const safeGit = new Set(['status', 'diff', 'log', 'show', 'add', 'blame', 'grep', 'ls-files', 'rev-parse', 'describe', 'shortlog']);
// Ways to pass code on the command line, such as node -e or python -c. The code can follow without a space.
const inlineCode: Record<string, RegExp> = {
  node: /^(-[a-z]*[epr]|--(eval|print|require|import|loader)(=|$))/, bun: /^(-e|-p|--eval|--print)/, deno: /^eval$/,
  python: /^-[a-z]*c/i, ruby: /^-[a-z]*e/, perl: /^-[a-z0-9]*[ei]/i, php: /^-[a-z]*r/, sed: /^(-[a-z]*i|--in-place)/i,
};
// Tests that empty the folder they are given, or start another program.
const riskyTestOption = /^(--basetemp|--?(tool)?exec)(=|$)/;
const riskyScripts = /(^|[:_-])(publish|unpublish|push|upload|config|deploy|release|ship|migrate|migration|seed|reset|drop|clean|purge|flush|wipe|rollback|destroy|delete|remove|login|logout|adduser|owner|token|deprecate|link|version)($|[:_-])/;

function programOf(token: string) {
  return token.split(/[\\/]/).at(-1)!.replace(/\.(exe|cmd|bat|ps1|sh)$/i, '').toLowerCase();
}

const languageOf = (program: string) => /^(tsx|ts-node|vite-node|jiti)$/.test(program) ? 'node'
  : program.replace(/^(python|ruby|perl|php|node)[\d.]*$|^py$/, (_, name) => name ?? 'python');

// Windows also accepts forms like del/f and del,file, so look at every part of the name.
const namesRiskyProgram = (token: string) => token.toLowerCase().split(/[^\w-]+/).some(name => riskyPrograms.has(name));

// What a package runner starts: npx tool, pnpm dlx tool, bun x tool.
function launched(program: string, rest: string[]) {
  const direct = ['npx', 'bunx', 'uvx', 'pipx', 'corepack'].includes(program);
  const at = direct ? 0 : ['npm', 'pnpm', 'yarn', 'bun', 'uv', 'poetry', 'pipenv'].includes(program)
    ? rest.findIndex(t => ['exec', 'x', 'dlx', 'run'].includes(t)) + 1 : -1;
  return at < 0 || (!direct && at === 0) ? [] : rest.slice(at);
}

// Paths that leave the project folder, or could once a variable is filled in.
function reachesOutside(token: string) {
  const value = token.replace(/^-{1,2}[\w-]+=/, '');
  // Besides C: there are PowerShell's own drives, such as HKCU: for the registry and Env: for secrets.
  return /(^|[\\/])\.\.([\\/]|$)/.test(value) || /^([a-z]|hk[a-z]+|env|cert|wsman|alias|function|variable|temp|file):/i.test(value) || /::/.test(value)
    || /^(~|\\|\/(?!dev\/null$))/.test(value);
}

function isRoutine(command: string) {
  if (!/^[\w@.,:=/\\ +~-]+$/.test(command)) return false;
  return !command.split(' ').some(t => reachesOutside(t) || riskyTestOption.test(t)) && routine.some(rule => rule.test(command));
}

// A best effort. It can't know what a project's own scripts do, so say so wherever this choice is offered.
function looksRisky(command: string) {
  // Substitution, variables, escapes, quoting tricks and hidden characters can disguise a command.
  if (/[`$%^\n\r]|[^\x20-\x7e]/.test(command)) return true;
  const plain = command.replace(/\d?>&\d|\d?>\s*(\/dev\/null|nul)\b/gi, ' ');
  if (/[<>]/.test(plain)) return true;
  return plain.split(/&&|\|\||[;&|()]/).map(part => part.trim()).filter(Boolean).some(part => {
    const tokens = part.replace(/["']/g, '').split(/\s+/);
    const program = programOf(tokens[0]);
    const rest = tokens.slice(1);
    // What a search looks for can start with a backslash, as in \bword.
    const wanted = searchPrograms.has(program) ? rest.find(t => !t.startsWith('-')) : undefined;
    if (/^\w+=/.test(tokens[0]) || namesRiskyProgram(tokens[0]) || tokens.some(t => reachesOutside(t) && !(t === wanted && /^\\[a-z.(]/i.test(t)))) return true;
    if ((riskyVerb.test(program) && !harmlessCmdlets.has(program)) || riskyAliases.has(program)) return true;
    // A PowerShell block or expression, whose first word isn't a program.
    if (/^\[/.test(tokens[0]) || tokens.some(t => t.startsWith('{'))) return true;
    const inner = launched(program, rest);
    if (inner.some(t => namesRiskyProgram(t) || /^(-c|--call|--shell-mode)/.test(t) || /(^|[-/@])(del|rm|rimraf|trash|delete|remove)([-@]|$)/i.test(t)) && !/^(npm|pnpm|yarn|bun) run (start|format)$/.test(part)) return true;
    const language = languageOf(program);
    if (Object.hasOwn(inlineCode, language) && rest.some(t => t === '-' || inlineCode[language].test(t))) return true;
    const at = inner.findIndex(t => !t.startsWith('-'));
    const innerLanguage = at < 0 ? '' : languageOf(programOf(inner[at]));
    if (Object.hasOwn(inlineCode, innerLanguage) && inner.slice(at + 1).some(t => t === '-' || inlineCode[innerLanguage].test(t))) return true;
    if (program === 'git') return !safeGit.has(rest.find(t => !t.startsWith('-')) ?? '') || rest.some(t => /^(-c|-C|--exec-path|--git-dir|--work-tree|--output|--ext-diff)/.test(t));
    // These install for the whole user account, not just the project.
    if ((/^(pip[\d.]*|gem|cargo|go)$/.test(program) || (language === 'python' && rest.some(t => /^pip/.test(t)))) && rest.some(t => /^(un)?install$/.test(t))) return true;
    if (program === 'find' || program === 'fd') return rest.some(t => /^(-delete|-exec|-execdir|-ok|-fprint.*|-x|-X)$/.test(t));
    if (rest.some(t => /^(-g|--global|--system|--location(=global)?)$/.test(t) || riskyTestOption.test(t)) || (/^(npm|pnpm|yarn|bun)$/.test(program) && rest.includes('global'))) return true;
    return rest.some(t => riskyScripts.test(t) && !/[\\/.]/.test(t));
  });
}

export function runsWithoutAsking(level: Autonomy | undefined, command: string) {
  const text = command.trim();
  if (!text || !level || level === 'low') return false;
  // The user chose to approve everything.
  if (level === 'full') return true;
  if (isRoutine(text)) return true;
  return level === 'high' && !looksRisky(text);
}
