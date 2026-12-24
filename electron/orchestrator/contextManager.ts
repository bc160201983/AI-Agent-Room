import { ContextHealth, MemoryState, ProviderId, Room, RoomMessage } from '../../shared/types';
import { PROVIDER_META } from '../../shared/pricing';
import { ChatTurnMessage } from '../providers/types';

export function estimateTokens(text: string): number {
  if (!text) return 0;
  return Math.ceil(text.length / 4);
}

export function getActiveMessagesWindow(room: Room): {
  activeMessages: RoomMessage[];
  compactedMessages: RoomMessage[];
} {
  const nonMarkerMessages = room.messages.filter((m) => !m.compactionMarker);
  if (!room.compactedBeforeMessageId) {
    return { activeMessages: nonMarkerMessages, compactedMessages: [] };
  }
  const idx = nonMarkerMessages.findIndex((m) => m.id === room.compactedBeforeMessageId);
  if (idx < 0) {
    return { activeMessages: nonMarkerMessages, compactedMessages: [] };
  }
  return {
    compactedMessages: nonMarkerMessages.slice(0, idx),
    activeMessages: nonMarkerMessages.slice(idx),
  };
}

export function formatMemoryForPrompt(memory: MemoryState): string {
  const parts: string[] = [];
  parts.push(`Goal: ${memory.goal || '(not set yet)'}`);
  if (memory.invariants.length > 0) {
    parts.push(
      `PINNED INVARIANTS (NEVER VIOLATE):\n${memory.invariants.map((i) => `  - ${i}`).join('\n')}`
    );
  }
  if (memory.deadEnds.length > 0) {
    parts.push(
      `DEAD-ENDS ALREADY TRIED (DO NOT REPEAT THESE):\n${memory.deadEnds.map((d) => `  - ${d}`).join('\n')}`
    );
  }
  if (memory.decisions.length > 0) {
    parts.push(`Decisions: ${memory.decisions.slice(-8).join(' | ')}`);
  }
  if (memory.filesChanged.length > 0) {
    parts.push(`Files changed: ${memory.filesChanged.slice(-15).join(', ')}`);
  }
  if (memory.blockers.length > 0) {
    parts.push(`Active blockers: ${memory.blockers.join(' | ')}`);
  }
  if (memory.rollingBrief) {
    parts.push(`DISTILLED BRIEF OF EARLIER CONVERSATION:\n${memory.rollingBrief}`);
  }
  if (memory.notes) {
    parts.push(`Notes: ${memory.notes.slice(0, 1200)}`);
  }
  return parts.join('\n');
}

export function analyzeContextHealth(room: Room, budgetTokens: number): ContextHealth {
  const safeBudget = Math.max(4000, budgetTokens);
  const { activeMessages, compactedMessages } = getActiveMessagesWindow(room);

  let chars = formatMemoryForPrompt(room.memory).length;
  for (const m of activeMessages) {
    chars += Math.min(m.content.length, 6000);
    if (m.consultations?.length) {
      for (const c of m.consultations) {
        chars += Math.min(c.answer.length, 1500);
      }
    }
    if (m.warRoom?.synthesis?.content) {
      chars += Math.min(m.warRoom.synthesis.content.length, 2000);
    }
  }

  const usedTokens = Math.ceil(chars / 4);
  const ratio = Number(Math.min(1.5, usedTokens / safeBudget).toFixed(3));
  const status: ContextHealth['status'] =
    ratio >= 0.72 ? 'crowded' : ratio >= 0.45 ? 'warm' : 'fresh';

  return {
    usedTokens,
    budgetTokens: safeBudget,
    ratio,
    status,
    activeMessageCount: activeMessages.length,
    compactedMessageCount: compactedMessages.length,
    hasBrief: Boolean(room.memory.rollingBrief.trim()),
  };
}

export function buildCleanHistory(
  room: Room,
  budgetTokens: number,
  attachedFilesContent: string
): ChatTurnMessage[] {
  const { activeMessages } = getActiveMessagesWindow(room);
  // Reserve ~45% of budget for system prompt, memory, tools, and new reasoning
  const maxHistoryChars = Math.max(6000, Math.floor(budgetTokens * 4 * 0.55));
  const selected: ChatTurnMessage[] = [];
  let usedChars = 0;

  // Walk newest -> oldest so latest signal is always preserved cleanly
  for (let i = activeMessages.length - 1; i >= 0; i--) {
    const m = activeMessages[i];
    let content = m.content;

    if (m.warRoom?.synthesis?.content) {
      content = `[War Room Synthesis]: ${m.warRoom.synthesis.content}`;
    } else if (m.council?.synthesis?.content) {
      content = `[Council Synthesis]: ${m.council.synthesis.content}`;
    }

    // Condense oversized historical turns (keep latest message fuller)
    const perMsgLimit = i === activeMessages.length - 1 ? 8000 : 2200;
    if (content.length > perMsgLimit) {
      content = `${content.slice(0, perMsgLimit)}\n...[condensed older turn to prevent context confusion]`;
    }

    if (usedChars + content.length > maxHistoryChars && selected.length >= 2) {
      break;
    }

    if (m.role === 'user') {
      selected.unshift({ role: 'user', content });
    } else if (m.role === 'assistant') {
      const speaker = m.providerId ? PROVIDER_META[m.providerId].shortLabel : 'Assistant';
      selected.unshift({ role: 'assistant', content: `[${speaker}]: ${content}` });
      // Messages the user sent while this reply was written came before the rest of it.
      if (m.notes?.length) {
        const notes = m.notes.map(n => n.text).join('\n\n');
        usedChars += notes.length;
        selected.unshift({ role: 'user', content: `[Sent while ${speaker} worked]: ${notes}` });
      }
    } else if (m.role === 'system') {
      selected.unshift({ role: 'user', content: `[SYSTEM NOTE]: ${content}` });
    }

    usedChars += content.length;
  }

  if (attachedFilesContent && selected.length > 0) {
    const last = selected[selected.length - 1];
    if (last.role === 'user') {
      last.content = `${last.content}\n\n${attachedFilesContent}`;
    } else {
      selected.push({ role: 'user', content: attachedFilesContent });
    }
  }

  if (!selected.length && attachedFilesContent) selected.push({ role: 'user', content: attachedFilesContent });
  return selected;
}

export function buildDeterministicBrief(
  existingBrief: string,
  messagesToCompact: RoomMessage[],
  memory: MemoryState
): string {
  const lines: string[] = [];
  if (existingBrief.trim()) {
    lines.push('Prior brief:', existingBrief.trim().slice(0, 1200));
  }
  lines.push('Compacted turns:');
  for (const m of messagesToCompact.slice(-16)) {
    const who =
      m.role === 'user'
        ? 'User'
        : m.providerId
          ? PROVIDER_META[m.providerId].shortLabel
          : 'System';
    const compactText = m.content.replace(/\s+/g, ' ').trim().slice(0, 240);
    if (compactText) {
      lines.push(`- ${who}: ${compactText}`);
    }
  }
  if (memory.deadEnds.length > 0) {
    lines.push(`Dead-ends recorded: ${memory.deadEnds.slice(-6).join('; ')}`);
  }
  return lines.join('\n').slice(0, 3200);
}

export function buildEscalationPacket(params: {
  problemStatement: string;
  triggerReason: string;
  leadProviderName: string;
  memory: MemoryState;
  attemptedSteps: string[];
  evidenceSnippet: string;
  readOnlyWorkspace: boolean;
}): string {
  const {
    problemStatement,
    triggerReason,
    leadProviderName,
    memory,
    attemptedSteps,
    evidenceSnippet,
    readOnlyWorkspace,
  } = params;

  return [
    `=== FAST ESCALATION PACKET (CLEAN CONTEXT) ===`,
    `Trigger: ${leadProviderName} did not resolve this quickly (${triggerReason}).`,
    `Goal / Problem:\n${problemStatement.slice(0, 1500)}`,
    memory.invariants.length
      ? `Pinned Invariants (MUST HOLD):\n${memory.invariants.map((i) => `- ${i}`).join('\n')}`
      : '',
    memory.deadEnds.length
      ? `Dead-Ends Already Tried (DO NOT REPEAT):\n${memory.deadEnds.map((d) => `- ${d}`).join('\n')}`
      : '',
    attemptedSteps.length
      ? `What ${leadProviderName} Already Checked This Turn:\n${attemptedSteps.map((s) => `- ${s}`).join('\n')}`
      : '',
    evidenceSnippet
      ? `Exact Error / Code Evidence:\n${evidenceSnippet.slice(-3000)}`
      : '',
    readOnlyWorkspace
      ? 'NOTE: Workspace is READ-ONLY. Output exact file/line diagnosis and recommended patch snippet without modifying files.'
      : 'INSTRUCTIONS: Do NOT repeat failed paths above. Identify a distinct root cause and give the exact minimal code fix and verification step.',
  ]
    .filter(Boolean)
    .join('\n\n');
}

// Everything read during a run is sent again with each step, so a run's conversation is kept under this size.
export const contextLimit = (provider: ProviderId) => provider === 'ollama' ? 60_000 : 400_000;
export function contentSize(messages: ChatTurnMessage[]) {
  return messages.reduce((sum, m) => sum + m.content.length + (m.toolCalls ? JSON.stringify(m.toolCalls.map(c => c.arguments)).length : 0), 0);
}

const brief = (text: string, max: number) => {
  const flat = text.replace(/\s+/g, ' ').trim();
  return flat.length > max ? flat.slice(0, max) + '…' : flat;
};

// One line for a step whose result is no longer kept in full: what it asked for and how it went.
function stepLine(name: string, args: Record<string, unknown>, result: string) {
  const text = (key: string) => typeof args[key] === 'string' || typeof args[key] === 'number' ? String(args[key]).trim() : '';
  const lines = text('start_line') || text('end_line') ? ' lines ' + (text('start_line') || '1') + '–' + (text('end_line') || 'end') : '';
  const target = [text('task'), text('path') && text('path') + lines, text('new_path') && '→ ' + text('new_path'), text('directory'),
    text('query') && '"' + text('query') + '"', text('command')].filter(Boolean).join(' ');
  // A task's report says what the orchestrator gave out and how it went, so more of it stays.
  return '- ' + name + (target ? ' ' + brief(target, 240) : '') + ': ' + brief(result, name === 'run_task' ? 1200 : 300);
}

// What the room shows when a run's conversation was shortened.
export const shortenedNote = (steps: number) => 'Shortened ' + steps + (steps > 1 ? ' earlier steps' : ' earlier step') + ' to make room';

// When a run's conversation outgrows what a model takes, its older steps become one line each and the work carries on.
// The first `head` messages (the instructions) and the latest steps stay whole, and so does everything the user wrote.
// Returns how many steps were shortened, and where the instructions now end.
export function compactConversation(messages: ChatTurnMessage[], head: number, limit: number, extra = ''): { steps: number; head: number } {
  head = Math.min(head, messages.length);
  // A step is an assistant turn and the results that follow it.
  const starts = messages.flatMap((m, i) => i >= head && m.role === 'assistant' ? [i] : []);
  if (starts.length < 2) return { steps: 0, head };
  // Half the limit stays free, so this happens rarely. The latest step always stays whole.
  const room = Math.floor(limit / 2) - contentSize(messages.slice(0, head));
  let cut = starts[starts.length - 1];
  for (let k = starts.length - 2; k > 0 && contentSize(messages.slice(starts[k])) <= room; k--) cut = starts[k];

  const dropped = messages.slice(head, cut);
  const calls = new Map(dropped.flatMap(m => m.toolCalls ?? []).map(c => [c.id, c]));
  // The summary joins the instructions. A later shortening adds its lines to the earlier ones, in one summary.
  const joined = messages[head - 1]?.role === 'user' ? messages[head - 1] : undefined;
  const past = joined?.shortened?.content === joined?.content ? joined?.shortened : undefined;
  let lines = [...past?.lines ?? []];
  const add = (text: string, note = false) => lines.push({ text, note });
  for (const m of dropped) {
    if (m.role === 'tool') {
      const call = m.toolCallId ? calls.get(m.toolCallId) : undefined;
      add(stepLine(m.toolName || call?.name || 'tool', call?.arguments ?? {}, m.content));
    } else if (m.role === 'user') add(m.note ? m.content.trim() : brief(m.content, 800), m.note);
    else if (m.content.trim()) add('You wrote: ' + brief(m.content, 800));
  }
  // A run can go on for days, so the oldest lines make way. What the user wrote always stays.
  let spare = Math.floor(limit / 8);
  const kept = new Set([...lines].reverse().filter(l => l.note || (spare -= l.text.length + 1) >= 0));
  lines = lines.filter(l => kept.has(l));

  const steps = starts.filter(i => i < cut).length;
  const total = steps + (past?.steps ?? 0);
  const summary = '[This conversation grew too long for one request, so ' + total + ' earlier ' + (total > 1 ? 'steps were' : 'step was') + ' shortened to one line each.' +
    ' Keep working on the task: changes stay as they are, and the tools work as before. What those steps did' + (kept.size && spare < 0 ? ', without the oldest ones' : '') + ':]\n' +
    lines.map(l => l.text).join('\n') + (extra ? '\n\n' + extra : '') +
    '\n[What those steps read or printed is no longer in this conversation. Read it again if you still need it.]';

  const start = past ? past.before : joined?.content ?? '';
  const content = start ? start + '\n\n' + summary : summary;
  const shortened = { before: start, steps: total, lines, content };
  if (joined) {
    messages.splice(head - 1, cut - head + 1, { ...joined, content, shortened });
    return { steps, head };
  }
  messages.splice(head, cut - head, { role: 'user', content, shortened });
  return { steps, head: head + 1 };
}
