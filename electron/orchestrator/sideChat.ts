import crypto from 'node:crypto';
import type { AppSettings, ProviderId, Room, SideMessage } from '../../shared/types';
import { PROVIDER_META } from '../../shared/pricing';
import { changeLabel } from '../../shared/changes';
import { orderedTeam } from '../../shared/team';
import type { SecretAndDataStore } from '../services/secretStore';
import { formatMemoryForPrompt } from './contextManager';
import type { ProviderRouter } from './providerRouter';
import type { EventEmitter } from './runManager';

const HISTORY = 40;

// The agent the side chat asks in an ordinary room: the room's lead, or the first connected agent.
export function sideAgent(room: Room, settings: AppSettings): ProviderId | undefined {
  return settings.providers[room.leadProvider]?.enabled ? room.leadProvider : orderedTeam(settings)[0]?.id;
}

// Questions beside an ordinary room's chat. Workstreams have their own, which asks the orchestrator.
export class SideChats {
  private runs = new Map<string, AbortController>();

  constructor(private store: SecretAndDataStore, private router: ProviderRouter, private emit: EventEmitter) {}

  stop(roomId: string) {
    const run = this.runs.get(roomId);
    run?.abort();
    return Boolean(run);
  }

  private add(roomId: string, role: SideMessage['role'], content: string) {
    const room = this.store.getRoom(roomId);
    if (!room) return;
    const side = [...(room.side ?? []), { id: crypto.randomUUID(), role, content, timestamp: Date.now() }].slice(-HISTORY);
    this.emit({ type: 'room_updated', room: this.store.saveRoom({ ...room, side }) });
  }

  async ask(roomId: string, question: string, settings: AppSettings): Promise<Room> {
    const text = question.trim();
    if (!text) throw new Error('Write a question first.');
    if (this.runs.has(roomId)) throw new Error('Wait for the current answer first.');
    const start = this.store.getRoom(roomId);
    if (!start) throw new Error('Room no longer exists');
    const agent = sideAgent(start, settings);
    if (!agent) throw new Error('Connect an agent in Settings first.');
    const owner = new AbortController();
    const { signal } = owner;
    this.runs.set(roomId, owner);
    try {
      const earlier = (start.side ?? []).slice(-12).map(m => ({ role: m.role, content: m.content.slice(0, 4000) }));
      this.add(roomId, 'user', text);
      const room = this.store.getRoom(roomId)!;
      const latest = room.messages.filter(m => m.content && m.role !== 'system').slice(-8)
        .map(m => (m.role === 'user' ? 'User' : m.providerId ? PROVIDER_META[m.providerId].shortLabel : 'Assistant') + ': ' + m.content.slice(0, 1200)).join('\n\n');
      const changes = room.diffProposals.slice(0, 30).map(p => '- ' + changeLabel(p) + ' (' + p.status + ')').join('\n');
      const work = this.router.inspect(room, agent, settings, signal, () => ({
        systemPrompt: [
          'You are ' + PROVIDER_META[agent].shortLabel + ' in AI Agent Room. The user is asking you something in a side chat while the main chat continues.',
          'Answer from the notes below and the project files. You cannot change files or instructions here. If the user wants the work itself to change, tell them to write it in the main chat.',
          'Be brief and plain.',
          '=== SHARED MEMORY ===', formatMemoryForPrompt(room.memory),
          '=== FILE CHANGES ===', changes || '(none yet)',
          '=== LATEST FROM THE MAIN CHAT ===', latest || '(nothing yet)',
        ].join('\n'),
        messages: [...earlier, { role: 'user', content: text }],
      }), { quiet: true });
      // Settle right away on Stop, even if the provider is slow to notice.
      const result = await Promise.race([work, new Promise<never>((_, reject) => {
        signal.addEventListener('abort', () => reject(signal.reason), { once: true });
      })]);
      this.add(roomId, 'assistant', result.response.text.trim() || 'No answer came back. Try asking again.');
    } catch (error) {
      if (!signal.aborted) throw error;
      this.add(roomId, 'assistant', 'Stopped before an answer arrived.');
    } finally {
      if (this.runs.get(roomId) === owner) this.runs.delete(roomId);
    }
    return this.store.getRoom(roomId)!;
  }
}
