import type { RoomMessage, RoomRecovery } from '../shared/types';

export type Token = { kind: 'command' | 'mention'; query: string; start: number; end: number };

// The /command or @mention being typed at the caret. Commands only count at the start of the message.
export function tokenAt(text: string, caret: number): Token | undefined {
  if (/\S/.test(text[caret] ?? ' ')) return undefined;
  const before = text.slice(0, caret);
  const command = /^\/([\w-]*)$/.exec(before);
  if (command) return { kind: 'command', query: command[1].toLowerCase(), start: 0, end: caret };
  const mention = /(?:^|\s)@([^\s@]*)$/.exec(before);
  if (!mention) return undefined;
  return { kind: 'mention', query: mention[1].replace(/\\/g, '/'), start: caret - mention[1].length - 1, end: caret };
}

function best<T>(items: T[], score: (item: T) => number) {
  return items.map(item => ({ item, rank: score(item) })).filter(entry => entry.rank >= 0)
    .sort((a, b) => a.rank - b.rank).map(entry => entry.item);
}

export function matchCommands<T extends { id: string; title: string }>(commands: T[], query: string): T[] {
  const words = (text: string) => text.toLowerCase().split(/[^a-z0-9]+/);
  return best(commands, ({ id, title }) => !query || id === query ? 0 : id.startsWith(query) ? 1
    : [...words(id), ...words(title)].some(word => word.startsWith(query)) ? 2 : -1);
}

export function matchFiles(paths: string[], query: string, limit = 8): string[] {
  const wanted = query.toLowerCase();
  return best(paths, path => {
    const full = path.toLowerCase();
    const name = full.replace(/\/$/, '').split('/').at(-1)!;
    if (!wanted) return 0;
    // A shorter path is the better guess between equally good matches.
    const depth = Math.min(full.length, 999) / 1000;
    return name === wanted || name.replace(/\.[^.]+$/, '') === wanted ? depth : name.startsWith(wanted) ? 1 + depth : name.includes(wanted) ? 2 + depth
      : full.includes(wanted) ? 3 + depth : -1;
  }).slice(0, limit);
}

// Electron puts its own prefix in front of errors from the main process.
export function errorText(error: unknown) {
  return (error instanceof Error ? error.message : String(error)).replace(/^(?:Error: )?Error invoking remote method '[^']*': (?:\w*Error: )?/, '');
}

// Earlier messages from this room, newest first and without repeats.
export function pastPrompts(messages: RoomMessage[]): string[] {
  return [...new Set(messages.filter(m => m.role === 'user' && m.content.trim()).map(m => m.content).reverse())];
}

const rooms = (count: number) => count + (count === 1 ? ' room' : ' rooms');

export function recoverySummary({ restored, setAside, failed, folder }: RoomRecovery): string {
  return [
    restored && 'Restored ' + rooms(restored) + ' from backup. The most recent changes may be missing.',
    setAside && 'Could not recover ' + rooms(setAside) + ' because the backup was damaged too. The damaged files are kept in ' + folder + '.',
    failed && 'Could not open the files of ' + rooms(failed) + '. Close other programs that may be using them, then try again.',
  ].filter(Boolean).join(' ') || 'No damaged rooms were found.';
}

export function damagedSummary(count: number) {
  return rooms(count) + ' could not be read. Everything else is available.';
}
