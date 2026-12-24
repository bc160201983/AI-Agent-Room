import type { ProviderImage } from '../services/attachments';
import { ConnectionMode, ProviderId, ReasoningEffort, WorkKind } from '../../shared/types';
import type { PlanUpdate } from '../../shared/plans';

export const fileTools = new Set(['list_files', 'read_file', 'search_in_files', 'read_project']);

export interface ToolDefinition {
  name: string;
  description: string;
  parameters: {
    type: 'object';
    properties: Record<string, { type: string; description: string; enum?: string[] }>;
    required?: string[];
  };
}

export interface ChatTurnMessage {
  role: 'user' | 'assistant' | 'tool';
  content: string;
  toolCallId?: string;
  toolName?: string;
  toolCalls?: ParsedToolCall[];
  replay?: ProviderReplay;
  // The picture a tool result shows.
  image?: ProviderImage;
  // A message the user sent while the agent worked. Attached images stay on the request itself.
  note?: boolean;
  // Set on the message that holds the summary of shortened steps: its text before that, and the summary's lines.
  shortened?: { before: string; steps: number; lines: { text: string; note: boolean }[]; content: string };
}

// The provider's own content for an assistant turn, sent back unchanged so it keeps its reasoning.
export interface ProviderReplay {
  // Identifies the instructions, tools and messages that came before this turn.
  prefix: string;
  content: Array<Record<string, unknown> & { type: string }>;
}

export interface ParsedToolCall {
  id: string;
  name: string;
  arguments: Record<string, unknown>;
  // What Gemini needs back with its own calls: the ID it gave, and the signature that carries its reasoning.
  gemini?: { id?: string; signature?: string };
  // Set when the input arrived incomplete or unreadable. Return this to the model instead of running the tool.
  error?: string;
}

export const CUT_OFF_CALL = 'Not run. The reply reached its output limit before this tool call was complete. Try again with a shorter input, or explain the change in your answer.';
export const UNREADABLE_CALL = 'Not run. The input for this tool call was not valid JSON. Send the call again.';

export interface CompletionRequest {
  providerId: ProviderId;
  mode: ConnectionMode;
  model: string;
  reasoningEffort?: ReasoningEffort;
  apiKey?: string;
  baseUrl?: string;
  cliPath?: string;
  cwd?: string;
  readOnly?: boolean;
  maxOutputTokens?: number;
  onProgress?: (note: string) => void;
  // Called for each piece of the reply, including tool input that onProgress doesn't show.
  onWriting?: () => void;
  onWork?: (kind: WorkKind, target: string) => (detail: string, state: 'done' | 'failed' | 'stopped') => void;
  // The agent's own plan or to-do list changed. Only CLI agents with a plan tool report this.
  onPlan?: (plan: PlanUpdate) => void;
  systemPrompt: string;
  messages: ChatTurnMessage[];
  images?: ProviderImage[];
  tools?: ToolDefinition[];
  // Tools used earlier in this exchange that can no longer be called.
  closedTools?: ToolDefinition[];
  signal?: AbortSignal;
}

export interface CompletionResponse {
  text: string;
  toolCalls: ParsedToolCall[];
  inputTokens: number;
  outputTokens: number;
  rawModel: string;
  // What the provider says it charged, in USD. Only OpenRouter reports this.
  costUsd?: number;
  // The reply stopped at an output limit, so it is incomplete.
  truncated?: boolean;
  replay?: ProviderReplay;
}

export class ProviderError extends Error {
  readonly retryable: boolean;
  readonly statusCode?: number;
  // A plan or rate limit, which resets on its own.
  readonly isRateLimit: boolean;
  // The service or the connection is down for now.
  readonly isOutage: boolean;

  constructor(
    message: string,
    options: { retryable?: boolean; statusCode?: number; isRateLimit?: boolean; isOutage?: boolean } = {}
  ) {
    super(message);
    this.name = 'ProviderError';
    this.retryable = Boolean(options.retryable);
    this.statusCode = options.statusCode;
    this.isRateLimit = Boolean(options.isRateLimit);
    this.isOutage = Boolean(options.isOutage);
  }
}

export function isRetryableHttpStatus(status: number): boolean {
  return status === 408 || status === 429 || status === 500 || status === 502 || status === 503 || status === 504 || status === 529;
}
