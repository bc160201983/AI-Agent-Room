import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import {
  analyzeContextHealth,
  buildEscalationPacket,
} from '../electron/orchestrator/contextManager';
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
