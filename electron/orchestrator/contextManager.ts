import { ContextHealth, MemoryState, Room, RoomMessage } from '../../shared/types';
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
