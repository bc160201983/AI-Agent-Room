import crypto from 'node:crypto';

export function normalizeErrorSignature(rawOutput: string): string {
  const cleaned = rawOutput
    .replace(/\x1b\[[0-9;]*m/g, '') // strip ANSI
    .replace(/\d{4}-\d{2}-\d{2}[T\s]\d{2}:\d{2}:\d{2}(\.\d+)?Z?/g, '<TS>')
    .replace(/\b\d+ms\b/gi, '<MS>')
    .replace(/:(\d+):(\d+)/g, ':<LINE>:<COL>')
    .replace(/\s+/g, ' ')
    .trim()
    .slice(0, 600);

  return crypto.createHash('sha1').update(cleaned).digest('hex');
}

export function hasExplicitStuckSignal(text: string): boolean {
  return /\b(i am stuck|i'm stuck|unable to resolve|cannot figure out|need a second opinion|need help from another model)\b/i.test(
    text
  );
}

interface FailureRecord {
  lastSignature: string;
  consecutiveCount: number;
  recentErrors: string[];
}

export class StuckDetector {
  private readonly records = new Map<string, FailureRecord>();

  recordOutcome(
    key: string,
    succeeded: boolean,
    errorOutput: string,
    threshold: number
  ): { isStuck: boolean; consecutiveFailures: number; recentErrors: string[] } {
    if (succeeded) {
      this.records.delete(key);
      return { isStuck: false, consecutiveFailures: 0, recentErrors: [] };
    }

    const sig = normalizeErrorSignature(errorOutput);
    const prev = this.records.get(key);
    const snippet = errorOutput.trim().slice(-1500);

    let next: FailureRecord;
    if (prev && prev.lastSignature === sig) {
      next = {
        lastSignature: sig,
        consecutiveCount: prev.consecutiveCount + 1,
        recentErrors: [...prev.recentErrors.slice(-2), snippet],
      };
    } else if (prev) {
      // Different error, still track consecutive overall failures for this key
      next = {
        lastSignature: sig,
        consecutiveCount: prev.consecutiveCount + 1,
        recentErrors: [...prev.recentErrors.slice(-2), snippet],
      };
    } else {
      next = {
        lastSignature: sig,
        consecutiveCount: 1,
        recentErrors: [snippet],
      };
    }

    this.records.set(key, next);
    const effectiveThreshold = Math.max(1, threshold);
    return {
      isStuck: next.consecutiveCount >= effectiveThreshold,
      consecutiveFailures: next.consecutiveCount,
      recentErrors: next.recentErrors,
    };
  }

  reset(key: string): void {
    this.records.delete(key);
  }
}
