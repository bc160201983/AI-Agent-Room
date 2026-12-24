import { ConnectionMode, CostSummary, ProviderId, ProviderConfig } from '../../shared/types';
import { estimateCostUsd, modelOutputLimit, ModelRate, modelRate } from '../../shared/pricing';
import type { CompletionRequest } from '../providers/types';
import { SecretAndDataStore } from '../services/secretStore';

export class BudgetExceededError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'BudgetExceededError';
  }
}

// Room for a long answer or a whole file, plus hidden reasoning at each effort level.
const VISIBLE_TOKENS = 32_000;
const REASONING_TOKENS = { default: 16_384, low: 4096, medium: 8192, high: 16_384, xhigh: 32_768, max: 49_152 };
// Smallest useful limit when little of the budget is left.
const MIN_TOKENS = 4096;
const MIN_REASONING = { default: 0, low: 2048, medium: 8192, high: 16_384, xhigh: 32_768, max: 49_152 };

type Sized = Partial<Pick<CompletionRequest, 'systemPrompt' | 'messages' | 'tools' | 'closedTools' | 'images'>>;

// About how many tokens a request is. Code runs at three to four characters for each, so this counts a little
// too many. Counting every character as a token stopped runs long before their budget was used.
function requestTokens({ systemPrompt = '', messages = [], tools = [], closedTools = [], images = [] }: Sized) {
  let size = systemPrompt.length;
  for (const m of messages) {
    size += m.content.length + 40;
    for (const call of m.toolCalls ?? []) size += call.name.length + JSON.stringify(call.arguments).length;
    // A replayed turn repeats its text and tool calls, so only its reasoning adds to the request.
    for (const block of m.replay?.content ?? []) if (/thinking/.test(block.type)) size += JSON.stringify(block).length;
  }
  for (const tool of [...tools, ...closedTools]) size += tool.name.length + tool.description.length + JSON.stringify(tool.parameters).length;
  return Math.ceil(size / 3) + 256 + (images.length + messages.filter(m => m.image).length) * 2048;
}

export class CostTracker {
  private readonly taskSpend = new Map<string, number>();

  private readonly reservations = new Map<symbol, { roomId: string; amount: number }>();

  reserve(roomId: string, cfg: ProviderConfig, request: Sized, rate?: ModelRate) {
    const free = cfg.mode === 'cli' || cfg.id === 'ollama';
    if (free) return { maxOutputTokens: undefined, release: () => {} };
    this.assertWithinBudget(roomId, cfg.id, cfg.mode);
    const costs = this.store.getCosts();
    // Reserve before yielding to concurrent providers.
    const input = requestTokens(request);
    const price = (output: number) => estimateCostUsd(cfg.id, cfg.model, cfg.mode, input, output, rate);
    let session = costs.totalCostUsd, task = this.getTaskCost(roomId);
    for (const item of this.reservations.values()) {
      session += item.amount;
      if (item.roomId === roomId) task += item.amount;
    }
    const left = Math.min(costs.sessionBudgetUsd > 0 ? costs.sessionBudgetUsd - session : Infinity,
      costs.taskBudgetUsd > 0 ? costs.taskBudgetUsd - task : Infinity);
    // Agents can reply at the same time, so one long reply can't reserve the whole budget.
    const paid = Object.values(this.store.getSettings().providers)
      .filter(p => p.enabled && p.mode === 'api' && p.id !== 'ollama').length;
    const perToken = (price(1_000_000) - price(0)) / 1_000_000;
    const affordable = perToken > 0 ? Math.floor((left / Math.max(2, paid) - price(0)) / perToken) : Infinity;
    const full = VISIBLE_TOKENS + (REASONING_TOKENS[cfg.reasoningEffort] ?? REASONING_TOKENS.default);
    const minimum = MIN_TOKENS + (['claude','gemini'].includes(cfg.id) ? MIN_REASONING[cfg.reasoningEffort] ?? 0 : 0);
    const maxOutputTokens = Math.min(modelOutputLimit(cfg.id, cfg.model), Math.max(minimum, Math.min(full, affordable)));
    const amount = price(maxOutputTokens);
    if ((costs.sessionBudgetUsd > 0 && session + amount > costs.sessionBudgetUsd) ||
        (costs.taskBudgetUsd > 0 && task + amount > costs.taskBudgetUsd)) {
      throw new BudgetExceededError('Estimated request exceeds the remaining budget cap. Check the Costs tab.');
    }
    const key = Symbol(roomId);
    this.reservations.set(key, { roomId, amount });
    return { maxOutputTokens, release: () => { this.reservations.delete(key); } };
  }

  constructor(private readonly store: SecretAndDataStore) {}

  getTaskCost(roomId: string): number {
    return this.taskSpend.get(roomId) || 0;
  }

  resetTaskCost(roomId: string): void {
    this.taskSpend.set(roomId, 0);
  }

  assertWithinBudget(roomId: string, providerId: ProviderId, mode: ConnectionMode): void {
    if (mode === 'cli' || providerId === 'ollama') {
      return;
    }
    const costs = this.store.getCosts();
    const taskCost = this.getTaskCost(roomId);
    if (costs.sessionBudgetUsd > 0 && costs.totalCostUsd >= costs.sessionBudgetUsd) {
      throw new BudgetExceededError(
        `Session budget cap ($${costs.sessionBudgetUsd.toFixed(2)}) reached. Increase cap or reset costs in the Costs tab.`
      );
    }
    if (costs.taskBudgetUsd > 0 && taskCost >= costs.taskBudgetUsd) {
      throw new BudgetExceededError(
        `Task budget cap ($${costs.taskBudgetUsd.toFixed(2)}) reached for this room turn.`
      );
    }
  }

  recordUsage(
    roomId: string,
    providerId: ProviderId,
    model: string,
    mode: ConnectionMode,
    inputTokens: number,
    outputTokens: number,
    // The charge the provider reported, the model that was asked for, and its current rate if one was looked up.
    known: { charged?: number; requested?: string; rate?: ModelRate } = {}
  ): { costUsd: number; summary: CostSummary; taskCostUsd: number } {
    // Providers can answer with a more specific name that has no listed price.
    const priced = known.requested && !modelRate(providerId, model).listed ? known.requested : model;
    const costUsd = known.charged ?? estimateCostUsd(providerId, priced, mode, inputTokens, outputTokens, known.rate);
    const summary = this.store.getCosts();
    const entry = summary.byProvider[providerId];

    entry.inputTokens += inputTokens;
    entry.outputTokens += outputTokens;
    entry.costUsd = Number((entry.costUsd + costUsd).toFixed(6));
    entry.requests += 1;

    summary.totalCostUsd = Number((summary.totalCostUsd + costUsd).toFixed(6));
    this.store.saveCosts(summary);

    const nextTask = Number((this.getTaskCost(roomId) + costUsd).toFixed(6));
    this.taskSpend.set(roomId, nextTask);

    return { costUsd, summary, taskCostUsd: nextTask };
  }
}
