import { describe, expect, it } from 'vitest';
import { damagedSummary, errorText, matchCommands, matchFiles, pastPrompts, recoverySummary, tokenAt } from '../src/composer';
import type { RoomMessage } from '../shared/types';

describe('Message box', () => {
  it('finds a command only at the start of a message', () => {
    expect(tokenAt('/', 1)).toEqual({ kind: 'command', query: '', start: 0, end: 1 });
    expect(tokenAt('/Cou', 4)).toMatchObject({ kind: 'command', query: 'cou' });
    expect(tokenAt('/cou review this', 4)).toMatchObject({ kind: 'command', query: 'cou', end: 4 });
    for (const text of ['/usr/bin', 'see /cou', '/cou ', '1/2', 'https://example.org/a'])
      expect(tokenAt(text, text.length)).toBeUndefined();
  });

  it('finds the mention at the caret and leaves email addresses alone', () => {
    expect(tokenAt('@', 1)).toEqual({ kind: 'mention', query: '', start: 0, end: 1 });
    expect(tokenAt('Check @src\\cart', 'Check @src\\cart'.length)).toMatchObject({ kind: 'mention', query: 'src/cart', start: 6 });
    expect(tokenAt('Check @cart now', 11)).toMatchObject({ kind: 'mention', query: 'cart', start: 6, end: 11 });
    expect(tokenAt('Check @cart now', 9)).toBeUndefined();
    expect(tokenAt('me@example.org', 14)).toBeUndefined();
  });

  it('puts the closest command first and hides the rest', () => {
    const commands = [{ id: 'lead', title: 'One agent leads' }, { id: 'costs', title: 'Check spending' },
      { id: 'compact', title: 'Summarize older messages' }, { id: 'fast-bug-war-room', title: 'Playbook' }, { id: 'warroom', title: 'Ask every agent' }];
    expect(matchCommands(commands, '').map(c => c.id)).toEqual(commands.map(c => c.id));
    expect(matchCommands(commands, 'co').map(c => c.id)).toEqual(['costs', 'compact']);
    expect(matchCommands(commands, 'war').map(c => c.id)).toEqual(['warroom', 'fast-bug-war-room']);
    expect(matchCommands(commands, 'spend').map(c => c.id)).toEqual(['costs']);
    expect(matchCommands(commands, 'tmp')).toEqual([]);
  });

  it('ranks files by name before folder', () => {
    const paths = ['cart/', 'cart/readme.md', 'src/my-cart.ts', 'src/deep/cart.ts', 'src/cart-view.ts', 'docs/other.md'];
    expect(matchFiles(paths, 'Cart')).toEqual(['cart/', 'src/deep/cart.ts', 'src/cart-view.ts', 'src/my-cart.ts', 'cart/readme.md']);
    expect(matchFiles(paths, 'src/deep')).toEqual(['src/deep/cart.ts']);
    expect(matchFiles(paths, '', 2)).toEqual(['cart/', 'cart/readme.md']);
  });

  it('lists earlier messages newest first without repeats', () => {
    const message = (role: RoomMessage['role'], content: string) => ({ id: content, role, content, timestamp: 0 });
    expect(pastPrompts([message('user', 'First'), message('assistant', 'Reply'), message('user', 'Second'), message('user', ' '), message('user', 'First')]))
      .toEqual(['First', 'Second']);
  });

  it('shows the message from the main process without its prefix', () => {
    expect(errorText(new Error("Error invoking remote method 'rooms:list': Error: Could not read it."))).toBe('Could not read it.');
    expect(errorText(new Error("Error invoking remote method 'rooms:get': TypeError: Bad room"))).toBe('Bad room');
    expect(errorText('Plain text')).toBe('Plain text');
  });

  it('explains what happened to damaged rooms', () => {
    expect(damagedSummary(2)).toBe('2 rooms could not be read. Everything else is available.');
    const result = recoverySummary({ restored: 1, setAside: 2, failed: 0, folder: 'C:\\Data' });
    expect(result).toContain('Restored 1 room from backup');
    expect(result).toContain('Could not recover 2 rooms');
    expect(result).toContain('kept in C:\\Data.');
    expect(recoverySummary({ restored: 0, setAside: 0, failed: 1, folder: '' })).toMatch(/try again/);
    expect(recoverySummary({ restored: 0, setAside: 0, failed: 0, folder: '' })).toBe('No damaged rooms were found.');
  });
});
