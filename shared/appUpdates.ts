// The app's own updates, which come from its GitHub releases.
export const RELEASES_URL = 'https://github.com/bc160201983/AI-Agent-Room/releases';

export type AppUpdateStatus =
  // A copy run from source, which doesn't update itself.
  | 'off'
  | 'idle'
  | 'checking'
  | 'current'
  | 'available'
  | 'downloading'
  | 'ready'
  | 'failed';

export interface AppUpdate {
  current: string;
  status: AppUpdateStatus;
  // The newer version, once one is found.
  latest?: string;
  // The app downloads and installs the update itself. Otherwise Update opens the release page.
  installs: boolean;
  percent?: number;
  checkedAt?: number;
  error?: string;
  // The newer version's release page.
  url?: string;
}

function parts(version: string) {
  const [main, pre] = version.trim().replace(/^v/i, '').split('-', 2);
  return { numbers: main.split('.').map(n => Number.parseInt(n, 10) || 0), pre: pre ?? '' };
}

/** True when version a is newer than version b, as in 1.2.0 and 1.10.0. A pre-release comes before its release. */
export function isNewer(a: string, b: string): boolean {
  const x = parts(a);
  const y = parts(b);
  for (let i = 0; i < Math.max(x.numbers.length, y.numbers.length, 3); i++) {
    const diff = (x.numbers[i] ?? 0) - (y.numbers[i] ?? 0);
    if (diff) return diff > 0;
  }
  if (x.pre === y.pre) return false;
  if (!x.pre) return true;
  if (!y.pre) return false;
  return x.pre.localeCompare(y.pre, undefined, { numeric: true }) > 0;
}
