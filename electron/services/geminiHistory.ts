import type { RoomMessage, WorkStep } from '../../shared/types';
import { emptyGeminiReply, parseAgyStreamJson } from '../providers/cliEvents';

// Older builds saved an entire Antigravity stream when the final answer was empty.
// Only repair a recognizable CLI transcript. Keep regular JSON answers and user inputs intact.
function isTranscript(value: string) {
  if (typeof value !== 'string' || !value.startsWith('{') || !value.includes('"step_update"')) return false;
  const newline = value.indexOf('\n');
  if (newline < 0) return false;
  try {
    const header = JSON.parse(value.slice(0, newline));
    return header?.event === 'init' && typeof header.conversation_id === 'string'
      && typeof header.init?.model === 'string' && typeof header.init?.cwd === 'string';
  } catch {
    return false;
  }
}

export function recoverGeminiMessage(message: RoomMessage, root?: string | null): RoomMessage {
  if (message?.role !== 'assistant') return message;
  const actions: WorkStep[] = [];
  const recover = (content: string) => {
    if (!isTranscript(content)) return;
    return parseAgyStreamJson(content, {
      cwd: message.council?.workspacePath || root || undefined,
      onWork(kind, target) {
        const step: WorkStep = {
          id: message.id + '-agy-' + actions.length, providerId: 'gemini', kind,
          target: target.replace(/\s+/g, ' ').slice(0, 240), state: 'running', startedAt: message.timestamp,
        };
        actions.push(step);
        return (detail, state) => Object.assign(step, {detail, state});
      },
    });
  };
  if (message.providerId === 'gemini' && message.mode !== 'api') {
    const reply = recover(message.content);
    if (reply) message.content = reply.error || reply.text || emptyGeminiReply;
  }
  for (const group of [message.council, message.warRoom]) {
    if (!group) continue;
    for (const entry of group.entries || []) {
      if (entry.providerId !== 'gemini' || entry.mode !== 'cli') continue;
      const reply = recover(entry.content);
      if (!reply) continue;
      entry.content = reply.error ? '' : reply.text;
      entry.error = reply.error || (!entry.content ? emptyGeminiReply : undefined);
      entry.status = entry.error ? 'error' : 'done';
      if (reply.model) entry.model = reply.model + ' (CLI)';
      entry.tokens = {
        input: reply.inputTokens ?? entry.tokens?.input ?? 0,
        output: reply.outputTokens ?? entry.tokens?.output ?? 0,
      };
    }
    if (group.synthesis?.providerId === 'gemini') {
      const reply = recover(group.synthesis.content);
      if (reply) {
        if (reply.error || !reply.text) group.synthesis = undefined;
        else group.synthesis.content = reply.text;
        if (group === message.warRoom) message.content = group.synthesis?.content || '';
      }
    }
  }
  for (const consultation of message.consultations || []) {
    if (consultation.toProvider !== 'gemini') continue;
    const reply = recover(consultation.answer);
    if (reply) consultation.answer = reply.error || reply.text || emptyGeminiReply;
  }
  if (actions.length) message.steps = [...(message.steps || []), ...actions].slice(-100);
  return message;
}
