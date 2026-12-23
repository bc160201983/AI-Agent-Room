import {
  CliStatus,
  ProviderConfig,
  ProviderId,
  ProviderTestResult,
} from '../../shared/types';
import type { ModelRate } from '../../shared/pricing';
import { SecretAndDataStore } from '../services/secretStore';
import {
  listOllamaModels,
  listRemoteApiModels,
  openRouterRates,
  runClaudeApi,
  runGeminiApi,
  runOllamaApi,
  runOpenAiCompatibleApi,
} from './apiAdapters';
import { detectInstalledClis, listAgyModels, runCliProvider } from './cliAdapters';
import { CompletionRequest, CompletionResponse, ProviderError } from './types';
import { useCli } from './cliGate';
import { PROVIDER_META } from '../../shared/pricing';

export interface ProviderRunner {
  available?(id: ProviderId): boolean;
  // The current price of a model, when the provider publishes one.
  price?(config: ProviderConfig): Promise<ModelRate | undefined> | undefined;
  complete(
    providerId: ProviderId,
    input: Omit<
      CompletionRequest,
      'providerId' | 'mode' | 'model' | 'reasoningEffort' | 'apiKey' | 'baseUrl' | 'cliPath'
    >,
    config?: ProviderConfig
  ): Promise<CompletionResponse>;
  detectClis(): Promise<Record<ProviderId, CliStatus>>;
  testConnection(providerId: ProviderId): Promise<ProviderTestResult>;
  listOllamaModels(): Promise<string[]>;
  listProviderModels(providerId: ProviderId): Promise<string[]>;
}

export class ProviderRegistry implements ProviderRunner {
  private clis?: Record<ProviderId, CliStatus>;

  constructor(private readonly store: SecretAndDataStore) {}

  available(id: ProviderId) {
    const cfg = this.getProviderConfig(id);
    return cfg.mode === 'cli' ? Boolean(this.clis?.[id]?.available) : id === 'ollama' || Boolean(this.store.getApiKey(id));
  }

  price(config: ProviderConfig) {
    if (config.id !== 'openrouter' || config.mode !== 'api') return undefined;
    return openRouterRates(config.baseUrl).then(rates => rates.get(config.model.trim().toLowerCase()));
  }

  getProviderConfig(providerId: ProviderId): ProviderConfig {
    const settings = this.store.getSettings();
    return settings.providers[providerId];
  }

  async complete(
    providerId: ProviderId,
    input: Omit<
      CompletionRequest,
      'providerId' | 'mode' | 'model' | 'reasoningEffort' | 'apiKey' | 'baseUrl' | 'cliPath'
    >,
    draft?: ProviderConfig,
    previewKey?: string
  ): Promise<CompletionResponse> {
    const config = draft ?? this.getProviderConfig(providerId);
    const apiKey = previewKey ?? this.store.getApiKey(providerId);

    const fullReq: CompletionRequest = {
      ...input,
      providerId,
      mode: config.mode,
      model: config.model,
      reasoningEffort: config.reasoningEffort,
      apiKey,
      baseUrl: config.baseUrl,
      cliPath: config.cliPath,
    };

    if (config.mode === 'cli') {
      // Waits while this CLI is being updated, and keeps an update waiting while it runs.
      return useCli(providerId, () => runCliProvider(fullReq), input.signal,
        () => input.onProgress?.('Waiting for the ' + PROVIDER_META[providerId].shortLabel + ' CLI update to finish…'));
    }

    switch (providerId) {
      case 'claude':
        return runClaudeApi(fullReq);
      case 'chatgpt':
        return runOpenAiCompatibleApi(fullReq, 'ChatGPT API', 'https://api.openai.com/v1');
      case 'gemini':
        return runGeminiApi(fullReq);
      case 'ollama':
        return runOllamaApi(fullReq);
      case 'openrouter':
        return runOpenAiCompatibleApi(fullReq, 'OpenRouter API', 'https://openrouter.ai/api/v1');
      default:
        throw new ProviderError(`Unsupported provider: ${providerId}`, { retryable: false });
    }
  }

  async detectClis(): Promise<Record<ProviderId, CliStatus>> {
    const settings = this.store.getSettings();
    const customPaths: Partial<Record<ProviderId, string>> = {};
    for (const [id, cfg] of Object.entries(settings.providers)) {
      if (cfg.cliPath) {
        customPaths[id as ProviderId] = cfg.cliPath;
      }
    }
    this.clis = await detectInstalledClis(customPaths);
    return this.clis;
  }

  async listOllamaModels(): Promise<string[]> {
    const cfg = this.getProviderConfig('ollama');
    return listOllamaModels(cfg.baseUrl || 'http://127.0.0.1:11434');
  }

  async listProviderModels(providerId: ProviderId, draft?: ProviderConfig, key?: string): Promise<string[]> {
    const cfg = draft ?? this.getProviderConfig(providerId);
    if (providerId === 'ollama') return listOllamaModels(cfg.baseUrl);
    if (providerId === 'gemini' && cfg.mode === 'cli') return listAgyModels(cfg.cliPath);
    return listRemoteApiModels(providerId, key ?? this.store.getApiKey(providerId), cfg.baseUrl);
  }

  async testConnection(providerId: ProviderId, draft?: ProviderConfig, key?: string): Promise<ProviderTestResult> {
    const start = Date.now();
    try {
      const cfg = draft ?? this.getProviderConfig(providerId);
      if (cfg.mode === 'cli') {
        const clis = await detectInstalledClis({ [providerId]: cfg.cliPath });
        const status = clis[providerId];
        if (!status.available) {
          return {
            ok: false,
            latencyMs: Date.now() - start,
            message: `CLI not found. Install with: ${status.installHint}`,
          };
        }
      }

      const res = await this.complete(providerId, {
        readOnly: true, signal: AbortSignal.timeout(45000),
        systemPrompt: 'You are performing a quick connectivity check.',
        messages: [{ role: 'user', content: 'Reply with exactly: OK' }],
      }, cfg, key);
      if (!res.text.trim()) throw new Error('The provider returned an empty response.');
      return {
        ok: true,
        latencyMs: Date.now() - start,
        message: `Connected (${res.rawModel}) — "${res.text.slice(0, 60)}"`,
        model: res.rawModel,
      };
    } catch (err) {
      return {
        ok: false,
        latencyMs: Date.now() - start,
        message: err instanceof Error ? err.message : String(err),
      };
    }
  }
}
