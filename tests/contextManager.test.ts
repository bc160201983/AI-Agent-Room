import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import {
  analyzeContextHealth,
  buildEscalationPacket,
  compactConversation,
  contentSize,
  shortenedNote,
} from '../electron/orchestrator/contextManager';
import type { ChatTurnMessage } from '../electron/providers/types';
import { SecretAndDataStore } from '../electron/services/secretStore';
import { createEmptyMemory } from '../shared/pricing';

const tempDirs: string[] = [];

function makeTempDir(): string {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'ai-room-ctx-'));
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  for (const d of tempDirs.splice(0)) {
    fs.rmSync(d, { recursive: true, force: true });
  }
});

describe('Context Hygiene & Fresh Sprints', () => {
  it('detects fresh vs crowded context health and builds clean escalation packets', () => {
    const store = new SecretAndDataStore(makeTempDir());
    const room = store.createRoom('PS5 Gcore', 'F:\\smallgame', true);
    room.memory.invariants = ['Never block command thread on GPU fence'];
    room.memory.deadEnds = ['Mutex around command queue caused 40% FPS drop'];

    const fresh = analyzeContextHealth(room, 4000);
    expect(fresh.status).toBe('fresh');

    // Fill room with large turns
    for (let i = 0; i < 8; i++) {
      room.messages.push({
        id: `m-${i}`,
        role: i % 2 === 0 ? 'user' : 'assistant',
        content: 'X'.repeat(3000),
        timestamp: Date.now(),
      });
    }
    const crowded = analyzeContextHealth(room, 4000);
    expect(crowded.status).toBe('crowded');

    const packet = buildEscalationPacket({
      problemStatement: 'Command ring buffer stalls under heavy draw submission',
      triggerReason: 'Time-box reached (45s)',
      leadProviderName: 'Claude',
      memory: room.memory,
      attemptedSteps: ['Searched submit_cmd', 'Read ring.rs:1-80'],
      evidenceSnippet: 'assertion failed: head != tail',
      readOnlyWorkspace: true,
    });
    expect(packet).toContain('Never block command thread on GPU fence');
    expect(packet).toContain('Mutex around command queue caused 40% FPS drop');
    expect(packet).toContain('READ-ONLY');
  });

  it('creates a Fresh Problem Sprint carrying pinned invariants & read-only lock without chat clutter', () => {
    const store = new SecretAndDataStore(makeTempDir());
    const room = store.createRoom('Gcore Main', 'F:\\smallgame', true);
    room.memory = {
      ...createEmptyMemory(),
      goal: 'Old solved bug',
      invariants: ['Lock-free SPSC ring per queue'],
      decisions: ['Use acquire/release atomics'],
      deadEnds: ['Spin-wait without yield'],
    };
    room.messages.push({
      id: 'old-1',
      role: 'user',
      content: 'Long old conversation...',
      timestamp: Date.now(),
    });
    store.saveRoom(room);

    const sprint = store.createFreshSprintFromRoom(room.id, 'Gcore · Shader Sync Bug');
    expect(sprint.messages).toHaveLength(0);
    expect(sprint.workspacePath).toBe('F:\\smallgame');
    expect(sprint.readOnlyWorkspace).toBe(true);
    expect(sprint.memory.invariants).toEqual(['Lock-free SPSC ring per queue']);
    expect(sprint.memory.deadEnds).toEqual([]);
  });
});

describe('Shortening a conversation that grew too long', () => {
  const big = (n: number) => 'x'.repeat(n);
  const said = 'While you were working, the user sent this message. Keep the old total for refunds.' + ' Refunds use the price paid.'.repeat(40);
  // A task, then five steps that each read a file, with a message from the user in between.
  const conversation = (): ChatTurnMessage[] => [
    { role: 'user', content: 'Fix the cart total.' },
    ...[1, 2, 3, 4, 5].flatMap((n): ChatTurnMessage[] => [
      { role: 'assistant', content: n === 2 ? 'The total is computed in cart.ts.' : '', toolCalls: [
        { id: 'r' + n, name: 'read_file', arguments: { path: 'f' + n + '.ts', start_line: 10, end_line: 20 } },
        ...(n === 4 ? [{ id: 'c4', name: 'run_command', arguments: { command: 'npm test' } }] : [])] },
      { role: 'tool', toolCallId: 'r' + n, toolName: 'read_file', content: 'text of f' + n + ' ' + big(100_000) },
      ...(n === 4 ? [{ role: 'tool' as const, toolCallId: 'c4', toolName: 'run_command', content: 'Exit code 1\n' + big(5000) }] : []),
      ...(n === 3 ? [{ role: 'user' as const, content: said, note: true }] : []),
    ]),
  ];

  it('keeps the task, the latest steps and the user’s words, and shortens the rest to one line each', () => {
    const messages = conversation();
    const latest = messages.slice(-2);
    expect(contentSize(messages)).toBeGreaterThan(400_000);
    expect(compactConversation(messages, 1, 400_000)).toEqual({ steps: 4, head: 1 });
    expect(contentSize(messages)).toBeLessThan(200_000);
    // The latest step stays whole, with its call and its result.
    expect(messages.slice(1)).toEqual(latest);
    const first = messages[0].content;
    expect(first.startsWith('Fix the cart total.\n\n[This conversation grew too long for one request, so 4 earlier steps were shortened')).toBe(true);
    expect(first).toContain('- read_file f1.ts lines 10–20: text of f1 xxx');
    expect(first).toContain('You wrote: The total is computed in cart.ts.');
    expect(first).toContain('- run_command npm test: Exit code 1 xxx');
    // Everything the user wrote stays word for word.
    expect(first).toContain(said);
    expect(first).toContain('Read it again if you still need it.');
    expect(first.length).toBeLessThan(3000 + said.length);
  });

  it('keeps as many recent steps as fit in half the limit', () => {
    const messages = conversation();
    expect(compactConversation(messages, 1, 1_000_000)).toEqual({ steps: 1, head: 1 });
    expect(messages.filter(m => m.role === 'assistant')).toHaveLength(4);
    expect(messages[0].content).toContain('1 earlier step was shortened');
    expect([1, 2].map(shortenedNote)).toEqual(['Shortened 1 earlier step to make room', 'Shortened 2 earlier steps to make room']);
  });

  it('adds to the earlier summary when it shortens again', () => {
    const messages = conversation();
    compactConversation(messages, 1, 400_000);
    messages.push(...conversation().slice(1, 7));
    expect(compactConversation(messages, 1, 400_000).steps).toBe(3);
    expect(messages[0].content).toContain('Keep the old total for refunds.');
    expect(messages[0].content.startsWith('Fix the cart total.\n\n[This conversation grew too long for one request, so 7 earlier steps were shortened')).toBe(true);
    expect(messages[0].content.match(/This conversation grew too long/g)).toHaveLength(1);
    expect(messages[0].content.match(/- read_file f1\.ts/g)).toHaveLength(2);
  });

  it('stays small however often it shortens, and keeps the user’s words and only the latest task list', () => {
    const messages = conversation();
    const said = messages.find(m => m.note)!.content;
    for (let i = 0; i < 300; i++) {
      compactConversation(messages, 1, 400_000, 'The tasks now: list ' + i);
      messages.push(...conversation().slice(1).filter(m => !m.note));
    }
    compactConversation(messages, 1, 400_000, 'The tasks now: the last list');
    const first = messages[0].content;
    expect(first.length).toBeLessThan(52_000 + said.length);
    expect(first.startsWith('Fix the cart total.')).toBe(true);
    expect(first).toContain(said);
    expect(first).toContain('without the oldest ones');
    expect(first.match(/The tasks now:/g)).toHaveLength(1);
    expect(first).toContain('The tasks now: the last list');
    expect(contentSize(messages)).toBeLessThan(200_000);
  });

  it('adds the summary after a history that ends with an answer, and counts it as part of the history after', () => {
    const messages: ChatTurnMessage[] = [{ role: 'user', content: 'Hi' }, { role: 'assistant', content: 'Hello' }, ...conversation().slice(1)];
    expect(compactConversation(messages, 2, 400_000)).toEqual({ steps: 4, head: 3 });
    expect(messages.slice(0, 2).map(m => m.content)).toEqual(['Hi', 'Hello']);
    expect(messages[2]).toMatchObject({ role: 'user' });
    expect(messages[2].content).toContain('4 earlier steps were shortened');
    expect(messages[3]).toMatchObject({ role: 'assistant' });
  });

  it('changes nothing when only the latest step is left', () => {
    const messages = conversation().slice(0, 3);
    const copy = structuredClone(messages);
    expect(compactConversation(messages, 1, 1000)).toEqual({ steps: 0, head: 1 });
    expect(messages).toEqual(copy);
  });
});
