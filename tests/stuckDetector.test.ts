import { describe, expect, it } from 'vitest';
import {
  hasExplicitStuckSignal,
  normalizeErrorSignature,
  StuckDetector,
} from '../electron/orchestrator/stuckDetector';

describe('StuckDetector', () => {
  it('normalizes timestamps and line numbers to detect repeated error signatures', () => {
    const a = normalizeErrorSignature('2026-12-13T10:00:01Z Error in app.ts:12:4 failed in 120ms');
    const b = normalizeErrorSignature('2026-12-13T10:05:22Z Error in app.ts:88:19 failed in 450ms');
    expect(a).toBe(b);
  });

  it('triggers isStuck after consecutive failures reach threshold and resets on success', () => {
    const detector = new StuckDetector();
    const first = detector.recordOutcome('room1:npm test', false, 'TypeError: boom', 2);
    expect(first.isStuck).toBe(false);
    expect(first.consecutiveFailures).toBe(1);

    const second = detector.recordOutcome('room1:npm test', false, 'TypeError: boom', 2);
    expect(second.isStuck).toBe(true);
    expect(second.consecutiveFailures).toBe(2);

    const ok = detector.recordOutcome('room1:npm test', true, '', 2);
    expect(ok.isStuck).toBe(false);
    expect(ok.consecutiveFailures).toBe(0);
  });

  it('detects explicit stuck phrases in model responses', () => {
    expect(hasExplicitStuckSignal('I am stuck on this circular dependency.')).toBe(true);
    expect(hasExplicitStuckSignal('Everything compiled cleanly.')).toBe(false);
  });
});
