import { contextBridge, ipcRenderer } from 'electron';
import type { QueuedMessage, RawAttachment, SendOptions } from '../shared/attachments';
import {
  AppSettings,
  CliStatus,
  CommandRequest,
  ContextHealth,
  CostSummary,
  FileTreeNode,
  MemoryState,
  ProviderId,
  ProviderTestResult,
  Room,
  RoomPatch,
  RoomRecovery,
  ProviderConfig,
  SearchResult,
  SecretStatus,
  StreamEvent,
  TerminalResult,
  WorkstreamSetup,
  AppNotification,
  GitInfo,
} from '../shared/types';
import type { CliUpdate } from '../shared/agentCli';
import type { AppUpdate } from '../shared/appUpdates';
import type { AgentAccount, AgentModels } from '../shared/agents';
import type { SessionSummary } from './services/sessionImport';
import type { FullRoom, PhoneStatus } from '../shared/phone';
import type { LinkedPc, PcEvent } from '../shared/pcs';

export interface AgentRoomApi {
  rooms: {
    list: () => Promise<Room[]>;
    create: (
      name: string,
      workspacePath?: string | null,
      readOnlyWorkspace?: boolean
    ) => Promise<Room>;
    createWorkstream: (setup: WorkstreamSetup) => Promise<Room>;
    // Keeps the room's conversation, changes and memory.
    toWorkstream: (id: string, setup: WorkstreamSetup) => Promise<Room>;
    freshSprint: (sourceRoomId: string, title?: string) => Promise<Room>;
    update: (id: string, patch: RoomPatch) => Promise<Room>;
    checkpoint: (id: string) => Promise<string>;
    archived: () => Promise<Pick<Room,'id'|'name'|'updatedAt'>[]>;
    restore: (id: string) => Promise<Room>;
    recover: () => Promise<RoomRecovery>;
    // Rooms left out of the last list because their files could not be read.
    damaged: (archive?: boolean) => Promise<number>;
    delete: (roomId: string) => Promise<Room[]>;
    fork: (roomId: string, messageId: string) => Promise<Room>;
    purge: (roomId: string) => Promise<Pick<Room,'id'|'name'|'updatedAt'>[]>;
  };
  agents: {
    account: (providerId: ProviderId, withUsage?: boolean, config?: ProviderConfig) => Promise<AgentAccount>;
    models: (providerId: ProviderId, config?: ProviderConfig) => Promise<AgentModels>;
    sessions: (source: 'claude' | 'codex') => Promise<SessionSummary[]>;
    import: (source: 'claude' | 'codex', file: string) => Promise<Room>;
  };
  agentClis: {
    list: () => Promise<CliUpdate[]>;
    check: () => Promise<CliUpdate[]>;
    update: (providerId: ProviderId) => Promise<CliUpdate>;
    cancel: (providerId: ProviderId) => Promise<boolean>;
  };
  notifications: {
    list: () => Promise<AppNotification[]>;
    read: () => Promise<AppNotification[]>;
    clear: (id?: string) => Promise<AppNotification[]>;
    visible: (roomId?: string) => Promise<void>;
  };
  // Reads a folder's Git state for a new workstream's branch choice. Changes nothing.
  git: {
    info: (folder: string) => Promise<GitInfo>;
  };
  // Lets the phone app reach this PC through Tailscale.
  phone: {
    status: () => Promise<PhoneStatus>;
    enable: (on: boolean) => Promise<PhoneStatus>;
    pair: () => Promise<PhoneStatus>;
    cancelPair: () => Promise<PhoneStatus>;
    remove: (id: string) => Promise<PhoneStatus>;
  };
  // The user's other PCs: their rooms, and what the user does in them.
  pcs: {
    list: () => Promise<LinkedPc[]>;
    add: (address: string, code: string) => Promise<LinkedPc[]>;
    remove: (id: string) => Promise<LinkedPc[]>;
    room: (pcId: string, roomId: string) => Promise<FullRoom>;
    send: (pcId: string, roomId: string, text: string, now: boolean) => Promise<void>;
    stop: (pcId: string, roomId: string) => Promise<void>;
    carryOn: (pcId: string, roomId: string) => Promise<void>;
    answer: (pcId: string, requestId: string, approved: boolean) => Promise<void>;
    onEvent: (callback: (event: PcEvent) => void) => () => void;
  };
  // The app's own updates from GitHub. Nothing downloads or installs until you choose to.
  appUpdates: {
    get: () => Promise<AppUpdate>;
    check: () => Promise<AppUpdate>;
    download: () => Promise<AppUpdate>;
    openRelease: () => Promise<void>;
    install: () => Promise<boolean>;
  };
  editors: {
    list: () => Promise<{ id: string; name: string }[]>;
    open: (roomId: string, relativePath?: string, line?: number) => Promise<string>;
    reveal: (roomId: string, relativePath?: string) => Promise<void>;
  };
  settings: {
    get: () => Promise<AppSettings>;
    save: (settings: AppSettings) => Promise<AppSettings>;
  };
  secrets: {
    status: () => Promise<Record<ProviderId, SecretStatus>>;
    setKey: (providerId: ProviderId, key: string) => Promise<Record<ProviderId, SecretStatus>>;
  };
  providers: {
    detectClis: () => Promise<Record<ProviderId, CliStatus>>;
    test: (providerId: ProviderId, config?: ProviderConfig, key?: string) => Promise<ProviderTestResult>;
    listOllamaModels: () => Promise<string[]>;
    listModels: (providerId: ProviderId, config?: ProviderConfig, key?: string) => Promise<string[]>;
  };
  orchestrator: {
    send: (
      roomId: string,
      prompt: string,
      options?: SendOptions
    ) => Promise<Room>;
    abort: (roomId: string) => Promise<boolean>;
    // Passes a message to the agent working in a room, which reads it at its next step.
    note: (roomId: string, note: { id: string; text: string }) => Promise<boolean>;
    askSide: (roomId: string, question: string) => Promise<Room>;
    stopSide: (roomId: string) => Promise<boolean>;
    commandRequests: () => Promise<CommandRequest[]>;
    answerCommand: (requestId: string, approved: boolean) => Promise<boolean>;
    contextHealth: (roomId: string) => Promise<ContextHealth>;
    compact: (roomId: string) => Promise<{ room: Room; health: ContextHealth }>;
    warRoom: (roomId: string, messageId?: string, note?: string) => Promise<Room>;
    secondOpinion: (roomId: string, messageId: string, targetProvider: ProviderId) => Promise<Room>;
    handOff: (roomId: string, targetProvider: ProviderId, note?: string) => Promise<Room>;
    synthesizeCouncil: (
      roomId: string,
      messageId: string,
      judgeOverride?: ProviderId
    ) => Promise<Room>;
    retryCouncilEntry: (
      roomId: string,
      messageId: string,
      providerId: ProviderId
    ) => Promise<Room>;
  };
  workspace: {
    pickFiles: (roomId: string) => Promise<RawAttachment[]>;
    attach: (roomId: string, relative: string) => Promise<RawAttachment>;
    pickFolder: () => Promise<string | null>;
    tree: (workspacePath: string) => Promise<FileTreeNode[]>;
    listDir: (workspacePath: string, relativeDir: string) => Promise<FileTreeNode[]>;
    search: (workspacePath: string, query: string, directory?: string, cursor?: string, offset?: number) => Promise<SearchResult>;
    find: (workspacePath: string, query: string) => Promise<string[]>;
    readFile: (
      workspacePath: string,
      relativePath: string
    ) => Promise<{ content: string; truncated: boolean; totalLines: number }>;
    verifyDiff: (roomId: string, proposalId: string) => Promise<Room>;
    refreshDiff: (roomId: string, proposalId: string) => Promise<Room>;
    applyDiff: (roomId: string, proposalId: string) => Promise<Room>;
    rejectDiff: (roomId: string, proposalId: string) => Promise<Room>;
    revertDiff: (roomId: string, proposalId: string) => Promise<Room>;
    exportMemory: (
      roomId: string,
      workspacePath: string,
      memory: MemoryState
    ) => Promise<string>;
  };
  terminal: {
    run: (roomId: string, command: string, runId?: string) => Promise<TerminalResult>;
    kill: (runId: string) => Promise<boolean>;
  };
  costs: {
    get: () => Promise<CostSummary>;
    reset: () => Promise<CostSummary>;
  };
  queues: {
    get: () => Promise<Record<string, QueuedMessage[]>>;
    save: (queues: Record<string, QueuedMessage[]>) => Promise<Record<string, QueuedMessage[]>>;
  };
  onEvent: (callback: (event: StreamEvent) => void) => () => void;
}

const api: AgentRoomApi = {
  rooms: {
    list: () => ipcRenderer.invoke('rooms:list'),
    create: (name, workspacePath, readOnlyWorkspace) =>
      ipcRenderer.invoke('rooms:create', name, workspacePath, readOnlyWorkspace),
    createWorkstream: setup => ipcRenderer.invoke('rooms:createWorkstream', setup),
    toWorkstream: (id, setup) => ipcRenderer.invoke('rooms:toWorkstream', id, setup),
    freshSprint: (sourceRoomId, title) =>
      ipcRenderer.invoke('rooms:freshSprint', sourceRoomId, title),
    update: (id, patch) => ipcRenderer.invoke('rooms:update', id, patch),
    checkpoint: id => ipcRenderer.invoke('rooms:checkpoint', id),
    archived: () => ipcRenderer.invoke('rooms:archived'),
    restore: id => ipcRenderer.invoke('rooms:restore', id),
    recover: () => ipcRenderer.invoke('rooms:recover'),
    damaged: archive => ipcRenderer.invoke('rooms:damaged', archive),
    delete: (roomId) => ipcRenderer.invoke('rooms:delete', roomId),
    fork: (roomId, messageId) => ipcRenderer.invoke('rooms:fork', roomId, messageId),
    purge: roomId => ipcRenderer.invoke('rooms:purge', roomId),
  },
  agents: {
    account: (id, withUsage, config) => ipcRenderer.invoke('agents:account', id, withUsage, config),
    models: (id, config) => ipcRenderer.invoke('agents:models', id, config),
    sessions: source => ipcRenderer.invoke('agents:sessions', source),
    import: (source, file) => ipcRenderer.invoke('agents:import', source, file),
  },
  agentClis: {
    list: () => ipcRenderer.invoke('agentClis:list'),
    check: () => ipcRenderer.invoke('agentClis:check'),
    update: id => ipcRenderer.invoke('agentClis:update', id),
    cancel: id => ipcRenderer.invoke('agentClis:cancel', id),
  },
  notifications: {
    list: () => ipcRenderer.invoke('notifications:list'),
    read: () => ipcRenderer.invoke('notifications:read'),
    clear: id => ipcRenderer.invoke('notifications:clear', id),
    visible: roomId => ipcRenderer.invoke('notifications:visible', roomId),
  },
  git: {
    info: folder => ipcRenderer.invoke('git:info', folder),
  },
  phone: {
    status: () => ipcRenderer.invoke('phone:status'),
    enable: on => ipcRenderer.invoke('phone:enable', on),
    pair: () => ipcRenderer.invoke('phone:pair'),
    cancelPair: () => ipcRenderer.invoke('phone:cancelPair'),
    remove: id => ipcRenderer.invoke('phone:remove', id),
  },
  pcs: {
    list: () => ipcRenderer.invoke('pcs:list'),
    add: (address, code) => ipcRenderer.invoke('pcs:add', address, code),
    remove: id => ipcRenderer.invoke('pcs:remove', id),
    room: (pcId, roomId) => ipcRenderer.invoke('pcs:room', pcId, roomId),
    send: (pcId, roomId, text, now) => ipcRenderer.invoke('pcs:send', pcId, roomId, text, now),
    stop: (pcId, roomId) => ipcRenderer.invoke('pcs:stop', pcId, roomId),
    carryOn: (pcId, roomId) => ipcRenderer.invoke('pcs:continue', pcId, roomId),
    answer: (pcId, requestId, approved) => ipcRenderer.invoke('pcs:answer', pcId, requestId, approved),
    onEvent: callback => {
      const listener = (_event: Electron.IpcRendererEvent, data: PcEvent) => callback(data);
      ipcRenderer.on('pcs:event', listener);
      return () => { ipcRenderer.removeListener('pcs:event', listener); };
    },
  },
  appUpdates: {
    get: () => ipcRenderer.invoke('appUpdates:get'),
    check: () => ipcRenderer.invoke('appUpdates:check'),
    download: () => ipcRenderer.invoke('appUpdates:download'),
    openRelease: () => ipcRenderer.invoke('appUpdates:openRelease'),
    install: () => ipcRenderer.invoke('appUpdates:install'),
  },
  editors: {
    list: () => ipcRenderer.invoke('editors:list'),
    open: (roomId, relativePath, line) => ipcRenderer.invoke('editors:open', roomId, relativePath, line),
    reveal: (roomId, relativePath) => ipcRenderer.invoke('editors:reveal', roomId, relativePath),
  },
  settings: {
    get: () => ipcRenderer.invoke('settings:get'),
    save: (settings) => ipcRenderer.invoke('settings:save', settings),
  },
  secrets: {
    status: () => ipcRenderer.invoke('secrets:status'),
    setKey: (providerId, key) => ipcRenderer.invoke('secrets:setKey', providerId, key),
  },
  providers: {
    detectClis: () => ipcRenderer.invoke('providers:detectClis'),
    test: (id, config, key) => ipcRenderer.invoke('providers:test', id, config, key),
    listOllamaModels: () => ipcRenderer.invoke('providers:listOllamaModels'),
    listModels: (id, config, key) => ipcRenderer.invoke('providers:listModels', id, config, key),
  },
  orchestrator: {
    send: (roomId, prompt, options) =>
      ipcRenderer.invoke('orchestrator:send', roomId, prompt, options),
    abort: (roomId) => ipcRenderer.invoke('orchestrator:abort', roomId),
    note: (roomId, note) => ipcRenderer.invoke('orchestrator:note', roomId, note),
    askSide: (roomId, question) => ipcRenderer.invoke('orchestrator:askSide', roomId, question),
    stopSide: (roomId) => ipcRenderer.invoke('orchestrator:stopSide', roomId),
    commandRequests: () => ipcRenderer.invoke('orchestrator:commandRequests'),
    answerCommand: (requestId, approved) =>
      ipcRenderer.invoke('orchestrator:answerCommand', requestId, approved),
    contextHealth: (roomId) => ipcRenderer.invoke('orchestrator:contextHealth', roomId),
    compact: (roomId) => ipcRenderer.invoke('orchestrator:compact', roomId),
    warRoom: (roomId, messageId, note) =>
      ipcRenderer.invoke('orchestrator:warRoom', roomId, messageId, note),
    secondOpinion: (roomId, messageId, targetProvider) =>
      ipcRenderer.invoke('orchestrator:secondOpinion', roomId, messageId, targetProvider),
    handOff: (roomId, targetProvider, note) =>
      ipcRenderer.invoke('orchestrator:handOff', roomId, targetProvider, note),
    synthesizeCouncil: (roomId, messageId, judgeOverride) =>
      ipcRenderer.invoke('orchestrator:synthesizeCouncil', roomId, messageId, judgeOverride),
    retryCouncilEntry: (roomId, messageId, providerId) =>
      ipcRenderer.invoke('orchestrator:retryCouncilEntry', roomId, messageId, providerId),
  },
  workspace: {
    pickFiles: roomId => ipcRenderer.invoke('workspace:pickFiles', roomId),
    attach: (roomId, relative) => ipcRenderer.invoke('workspace:attach', roomId, relative),
    pickFolder: () => ipcRenderer.invoke('workspace:pickFolder'),
    tree: (workspacePath) => ipcRenderer.invoke('workspace:tree', workspacePath),
    listDir: (workspacePath, relativeDir) =>
      ipcRenderer.invoke('workspace:listDir', workspacePath, relativeDir),
    search: (workspacePath, query, directory, cursor, offset) =>
      ipcRenderer.invoke('workspace:search', workspacePath, query, directory, cursor, offset),
    find: (workspacePath, query) => ipcRenderer.invoke('workspace:find', workspacePath, query),
    readFile: (workspacePath, relativePath) =>
      ipcRenderer.invoke('workspace:readFile', workspacePath, relativePath),
    verifyDiff: (id, proposalId) => ipcRenderer.invoke('workspace:verifyDiff', id, proposalId),
    refreshDiff: (id, proposalId) => ipcRenderer.invoke('workspace:refreshDiff', id, proposalId),
    applyDiff: (roomId, proposalId) => ipcRenderer.invoke('workspace:applyDiff', roomId, proposalId),
    rejectDiff: (roomId, proposalId) => ipcRenderer.invoke('workspace:rejectDiff', roomId, proposalId),
    revertDiff: (roomId, proposalId) => ipcRenderer.invoke('workspace:revertDiff', roomId, proposalId),
    exportMemory: (roomId, workspacePath, memory) =>
      ipcRenderer.invoke('workspace:exportMemory', roomId, workspacePath, memory),
  },
  terminal: {
    run: (roomId, command, runId) => ipcRenderer.invoke('terminal:run', roomId, command, runId),
    kill: (runId) => ipcRenderer.invoke('terminal:kill', runId),
  },
  costs: {
    get: () => ipcRenderer.invoke('costs:get'),
    reset: () => ipcRenderer.invoke('costs:reset'),
  },
  queues: {
    get: () => ipcRenderer.invoke('queues:get'),
    save: (queues) => ipcRenderer.invoke('queues:save', queues),
  },
  onEvent: (callback) => {
    const listener = (_event: Electron.IpcRendererEvent, data: StreamEvent) => callback(data);
    ipcRenderer.on('agent-room:event', listener);
    return () => {
      ipcRenderer.removeListener('agent-room:event', listener);
    };
  },
};

contextBridge.exposeInMainWorld('agentRoom', api);
