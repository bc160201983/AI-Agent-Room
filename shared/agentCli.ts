import type { ProviderId } from './types';

// How an agent CLI was installed decides how it can be updated.
export type CliSource = 'npm' | 'bun' | 'homebrew' | 'self';

export interface CliUpdate {
  providerId: ProviderId;
  // The CLI's own name, such as Codex CLI.
  name: string;
  found: boolean;
  path?: string;
  installed?: string;
  latest?: string;
  source?: CliSource;
  // What Update or Install runs, as you would type it.
  command?: string;
  // Why the app can't update it, and what to do instead.
  manual?: string;
  // Why the newest version is unknown.
  checkNote?: string;
  checkedAt?: number;
  state: 'idle' | 'checking' | 'waiting' | 'updating' | 'updated' | 'failed';
  // Agents still using the CLI. The update starts when they finish.
  waitingFor?: string;
  log?: string;
  result?: string;
}

const VERSION = /\d+\.\d+(?:\.\d+)?(?:-[0-9A-Za-z.-]+)?/;
// A version the app is willing to put in a command.
export const EXACT_VERSION = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.]+)?$/;

export function parseVersion(text?: string) {
  return text?.match(VERSION)?.[0];
}

function split(version: string) {
  const dash = version.indexOf('-');
  return {
    main: (dash < 0 ? version : version.slice(0, dash)).split('.').map(part => Number(part) || 0),
    pre: dash < 0 ? '' : version.slice(dash + 1),
  };
}

// Negative when a is older than b. A pre-release comes before its release.
export function compareVersions(a: string, b: string) {
  const x = split(a), y = split(b);
  for (let i = 0; i < Math.max(x.main.length, y.main.length); i++) {
    const difference = (x.main[i] ?? 0) - (y.main[i] ?? 0);
    if (difference) return Math.sign(difference);
  }
  if (x.pre === y.pre) return 0;
  if (!x.pre) return 1;
  if (!y.pre) return -1;
  const p = x.pre.split('.'), q = y.pre.split('.');
  for (let i = 0; i < Math.max(p.length, q.length); i++) {
    if (p[i] === undefined) return -1;
    if (q[i] === undefined) return 1;
    const numbers = /^\d+$/.test(p[i]) && /^\d+$/.test(q[i]);
    const difference = numbers ? Number(p[i]) - Number(q[i]) : p[i].localeCompare(q[i]);
    if (difference) return Math.sign(difference);
  }
  return 0;
}

export function updateReady(cli?: CliUpdate) {
  return Boolean(cli?.found && cli.installed && cli.latest && compareVersions(cli.latest, cli.installed) > 0);
}

export function sourceName(cli: CliUpdate) {
  if (!cli.found) return 'Not installed';
  return { npm: 'Installed with npm', bun: 'Installed with Bun', homebrew: 'Installed with Homebrew', self: 'Updates itself' }[cli.source!]
    ?? 'Installed another way';
}
