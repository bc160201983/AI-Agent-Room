import { Worker } from 'node:worker_threads';
import { workerScript } from './packagedApp';
import { AttachmentStore } from './attachments';
import { cleanQueues, type QueuedMessage } from '../../shared/attachments';
import { RoomRepository, swapIn } from './roomRepository';
import { recoverGeminiMessage } from './geminiHistory';
import { RoomPatch, Workstream, WorkstreamBranch, WorkstreamSetup } from '../../shared/types';
import { setupProblem, streamAgents } from '../../shared/workstream';
import { isAutonomy } from '../../shared/autonomy';
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import {
  AppSettings,
  CostSummary,
  MemoryState,
  ProviderId,
  Room,
  RoomMessage,
  SecretStatus,
} from '../../shared/types';
import {
  createDefaultSettings,
  createEmptyCostSummary,
  createEmptyMemory,
  PROVIDER_IDS,
  RETIRED_MODELS,
} from '../../shared/pricing';

interface SafeStorageLike {
  isEncryptionAvailable(): boolean;
  encryptString(plainText: string): Buffer;
  decryptString(encrypted: Buffer): string;
}

interface StoredSecretEntry {
  encrypted: boolean;
  value: string;
}

function normalizeMemory(mem?: Partial<MemoryState>): MemoryState {
  const empty = createEmptyMemory();
  return {
    ...empty,
    ...(mem || {}),
    invariants: Array.isArray(mem?.invariants) ? mem.invariants : [],
    decisions: Array.isArray(mem?.decisions) ? mem.decisions : [],
    deadEnds: Array.isArray(mem?.deadEnds) ? mem.deadEnds : [],
    filesChanged: Array.isArray(mem?.filesChanged) ? mem.filesChanged : [],
    blockers: Array.isArray(mem?.blockers) ? mem.blockers : [],
    rollingBrief: typeof mem?.rollingBrief === 'string' ? mem.rollingBrief : '',
  };
}

function normalizeRoom(raw: Partial<Room>, settings: AppSettings): Room {
  const now = Date.now();
  const { autoCommands: _autoCommands, workstream: _workstream, side: _side, forkedFrom: _forkedFrom, importedFrom: _importedFrom, ...rest } = raw;
  return {
    // The newer app keeps more about a room, such as a workstream that was put away. This one saves all of it back.
    ...rest,
    id: raw.id || crypto.randomUUID(),
    revision: raw.revision ?? 0,
    name: raw.name || 'Default Room',
    workspacePath: raw.workspacePath ?? null,
    readOnlyWorkspace: Boolean(raw.readOnlyWorkspace),
    mode: raw.mode || 'lead',
    leadProvider: raw.leadProvider || settings.defaultLead,
    judgeProvider: raw.judgeProvider || settings.defaultJudge,
    messages: Array.isArray(raw.messages) ? raw.messages.map(m => recoverGeminiMessage(m, raw.workspacePath)) : [],
    compactedBeforeMessageId: raw.compactedBeforeMessageId ?? null,
    memory: normalizeMemory(raw.memory),
    diffProposals: Array.isArray(raw.diffProposals) ? raw.diffProposals : [],
    testCommand: typeof raw.testCommand === 'string' ? raw.testCommand : 'npm test',
    ...(raw.autoCommands === true && { autoCommands: true }),
    ...(raw.workstream && { workstream: raw.workstream }),
    ...(Array.isArray(raw.side) && { side: raw.side }),
    ...(raw.forkedFrom && { forkedFrom: raw.forkedFrom }),
    ...(raw.importedFrom && { importedFrom: raw.importedFrom }),
    createdAt: raw.createdAt || now,
    updatedAt: raw.updatedAt || now,
  };
}

export class SecretAndDataStore {
  readonly attachments: AttachmentStore;
  private readonly rooms: RoomRepository;
  private readonly dataDir: string;
  private readonly safeStorageProvider?: () => SafeStorageLike | undefined;

  constructor(dataDir: string, safeStorageProvider?: () => SafeStorageLike | undefined) {
    this.rooms = new RoomRepository(dataDir);
    this.attachments = new AttachmentStore(dataDir);
    this.dataDir = dataDir;
    this.safeStorageProvider = safeStorageProvider;
    fs.mkdirSync(this.dataDir, { recursive: true });
  }

  private filePath(name: string): string {
    return path.join(this.dataDir, name);
  }

  private readJson<T>(name: string, fallback: T): T {
    const target = this.filePath(name);
    if (!fs.existsSync(target)) {
      return fallback;
    }
    try {
      const raw = fs.readFileSync(target, 'utf8');
      return JSON.parse(raw) as T;
    } catch {
      return fallback;
    }
  }

  private writeJson(name: string, data: unknown): void {
    const target = this.filePath(name);
    const tmp = `${target}.tmp`;
    fs.writeFileSync(tmp, JSON.stringify(data, null, 2), 'utf8');
    swapIn(tmp, target);
  }

  getSettings(): AppSettings {
    const defaults = createDefaultSettings();
    const stored = this.readJson<Partial<AppSettings>>('settings.json', {});
    const mergedProviders = { ...defaults.providers };
    if (stored.providers) {
      for (const id of PROVIDER_IDS) {
        if (stored.providers[id]) {
          mergedProviders[id] = { ...defaults.providers[id], ...stored.providers[id] };
        }
      }
    }
    // Migrate legacy invalid Codex/Gemini CLI default slugs to exact verified slugs
    if (mergedProviders.chatgpt.mode === 'cli' && mergedProviders.chatgpt.model === 'astra-6.3') {
      mergedProviders.chatgpt.model = 'gpt-6.3-astra';
    }
    if (mergedProviders.gemini.mode === 'cli' && mergedProviders.gemini.model === 'gemini-4-neon') {
      mergedProviders.gemini.model = 'gemini-4-neon-high';
    }
    for (const id of ['claude', 'openrouter'] as const) {
      const replacement = RETIRED_MODELS[mergedProviders[id].model];
      if (replacement) mergedProviders[id] = { ...mergedProviders[id], model: replacement };
    }
    const settings: AppSettings = {
      ...defaults,
      ...stored,
      providers: mergedProviders,
      notifications: { ...defaults.notifications, ...stored.notifications,
        kinds: { ...defaults.notifications.kinds, ...stored.notifications?.kinds } },
    };
    // The first limits stopped agents too early for real coding work. Replace the ones still at their old
    // default, once. After this the number is whatever the user chooses.
    if ((stored.limitsVersion ?? 1) < 2) {
      for (const [key, old] of [['maxToolSteps', 6], ['maxLeadStepsBeforeCollaborate', 2], ['maxLeadSecondsBeforeCollaborate', 45]] as const) {
        if (settings[key] === old) settings[key] = defaults[key];
      }
      settings.limitsVersion = defaults.limitsVersion;
    }
    return settings;
  }

  saveSettings(settings: AppSettings): AppSettings {
    this.writeJson('settings.json', settings);
    const costs = this.getCosts();
    costs.sessionBudgetUsd = settings.sessionBudgetUsd;
    costs.taskBudgetUsd = settings.taskBudgetUsd;
    this.saveCosts(costs);
    return settings;
  }

  private readSecretsMap(): Partial<Record<ProviderId, StoredSecretEntry>> {
    return this.readJson<Partial<Record<ProviderId, StoredSecretEntry>>>('secrets.enc.json', {});
  }

  private writeSecretsMap(map: Partial<Record<ProviderId, StoredSecretEntry>>): void {
    this.writeJson('secrets.enc.json', map);
  }

  setApiKey(providerId: ProviderId, rawKey: string): void {
    const secrets = this.readSecretsMap();
    // Saving now would erase the keys that are in there.
    const file = this.filePath('secrets.enc.json');
    if (!Object.keys(secrets).length && fs.existsSync(file) && !/^\s*(\{\s*\})?\s*$/.test(fs.readFileSync(file, 'utf8')))
      throw new Error('The saved API keys could not be read, so nothing was changed. The file is secrets.enc.json.');
    const trimmed = rawKey.trim();
    if (!trimmed) {
      delete secrets[providerId];
      this.writeSecretsMap(secrets);
      return;
    }

    const storage = this.safeStorageProvider?.();
    if (storage && storage.isEncryptionAvailable()) {
      const encryptedBuf = storage.encryptString(trimmed);
      secrets[providerId] = {
        encrypted: true,
        value: encryptedBuf.toString('base64'),
      };
    } else {
      secrets[providerId] = {
        encrypted: false,
        value: Buffer.from(trimmed, 'utf8').toString('base64'),
      };
    }
    this.writeSecretsMap(secrets);
  }

  getApiKey(providerId: ProviderId): string {
    const secrets = this.readSecretsMap();
    const entry = secrets[providerId];
    if (!entry) return '';

    try {
      if (entry.encrypted) {
        const storage = this.safeStorageProvider?.();
        if (!storage || !storage.isEncryptionAvailable()) {
          return '';
        }
        return storage.decryptString(Buffer.from(entry.value, 'base64'));
      }
      return Buffer.from(entry.value, 'base64').toString('utf8');
    } catch {
      return '';
    }
  }

  getSecretStatus(): Record<ProviderId, SecretStatus> {
    const result = {} as Record<ProviderId, SecretStatus>;
    for (const id of PROVIDER_IDS) {
      const key = this.getApiKey(id);
      result[id] = {
        hasApiKey: key.length > 0,
        maskedKey: maskSecret(key),
      };
    }
    return result;
  }

  private pendingLoads = new Map<boolean, Promise<unknown>>();
  private damagedLoads = new Map<boolean, number>();

  loadHistory(archive = false) {
    const pending = this.pendingLoads.get(archive);
    if (pending) return pending;
    const operation = new Promise<{ rooms: unknown; damaged: number }>((resolve, reject) => {
      const worker = new Worker(workerScript(__dirname, 'history.cjs'), {
        workerData: { dir: this.dataDir, archive },
      });
      worker.once('message', resolve);
      worker.once('error', reject);
      worker.once('exit', () => reject(new Error('History loading stopped early.')));
    }).then(({ rooms, damaged }) => {
      this.damagedLoads.set(archive, damaged);
      return rooms;
    }).finally(() => this.pendingLoads.delete(archive));
    this.pendingLoads.set(archive, operation);
    return operation;
  }

  // How many rooms the last load had to leave out because their files could not be read.
  damagedRooms(archive = false) {
    return this.damagedLoads.get(archive) ?? this.rooms.damaged(archive);
  }

  listRooms(): Room[] {
    const settings = this.getSettings();
    const rawRooms = this.rooms.list();
    if (rawRooms.length === 0) {
      const initial = this.createRoom('Default Room');
      return [initial];
    }
    return rawRooms.map((r) => normalizeRoom(r, settings));
  }

  getRoom(roomId: string): Room | undefined {
    const raw = this.rooms.get(roomId);
    return raw ? normalizeRoom(raw, this.getSettings()) : undefined;
  }

  createRoom(
    name: string,
    workspacePath: string | null = null,
    readOnlyWorkspace = false
  ): Room {
    const settings = this.getSettings();
    const now = Date.now();
    const room: Room = {
      id: crypto.randomUUID(),
      name: name.trim() || `Room ${this.rooms.list().length + 1}`,
      workspacePath,
      readOnlyWorkspace,
      mode: 'lead',
      leadProvider: settings.defaultLead,
      judgeProvider: settings.defaultJudge,
      messages: [],
      compactedBeforeMessageId: null,
      memory: createEmptyMemory(),
      diffProposals: [],
      testCommand: 'npm test',
      createdAt: now,
      updatedAt: now,
    };
    return this.rooms.create(room);
  }

  createWorkstream(setup: WorkstreamSetup): Room {
    const workstream = streamFrom(setup);
    const room = this.createRoom(setup.name.trim() || workstream.goal.split('\n')[0].slice(0, 60), setup.workspacePath);
    return this.saveRoom({
      ...room, leadProvider: setup.orchestrator.providerId,
      memory: { ...room.memory, goal: workstream.goal.slice(0, 2000) }, workstream,
    });
  }

  // Turns a room into a workstream. Its conversation, changes and memory stay, and the orchestrator reads them as background.
  toWorkstream(roomId: string, setup: WorkstreamSetup): Room {
    const room = this.getRoom(roomId);
    if (!room) throw new Error('Room no longer exists');
    if (room.workstream) throw new Error('This is already a workstream.');
    const workstream = { ...streamFrom(setup), ...(room.messages.length && { since: Date.now() }) };
    // A workstream's autonomy decides about commands from now on.
    const { autoCommands: _autoCommands, ...rest } = room;
    return this.saveRoom({
      ...rest, name: setup.name.trim() || room.name, workspacePath: setup.workspacePath,
      leadProvider: setup.orchestrator.providerId, memory: { ...room.memory, goal: workstream.goal.slice(0, 2000) }, workstream,
    });
  }

  createFreshSprintFromRoom(sourceRoomId: string, sprintTitle?: string): Room {
    const settings = this.getSettings();
    const source = this.getRoom(sourceRoomId);
    const rooms = this.listRooms();
    const now = Date.now();

    const carriedMemory = createEmptyMemory();
    if (source) {
      carriedMemory.invariants = [...source.memory.invariants];
      carriedMemory.decisions = [...source.memory.decisions.slice(-6)];
      carriedMemory.notes = source.memory.notes;
    }

    const baseName = source ? source.name.replace(/\s*·\s*Sprint\s+\d+$/i, '') : 'Project';
    const sprintNum =
      rooms.filter((r) => r.name.startsWith(baseName)).length + 1;

    const freshRoom: Room = {
      id: crypto.randomUUID(),
      name: sprintTitle?.trim() || `${baseName} · Sprint ${sprintNum}`,
      workspacePath: source?.workspacePath ?? null,
      readOnlyWorkspace: source?.readOnlyWorkspace ?? false,
      mode: source?.mode ?? 'lead',
      leadProvider: source?.leadProvider ?? settings.defaultLead,
      judgeProvider: source?.judgeProvider ?? settings.defaultJudge,
      messages: [],
      compactedBeforeMessageId: null,
      memory: carriedMemory,
      diffProposals: [],
      testCommand: source?.testCommand ?? 'npm test',
      createdAt: now,
      updatedAt: now,
    };

    return this.rooms.create(freshRoom);
  }

  saveRoom(updated: Room): Room {
    return this.rooms.save(normalizeRoom({ ...updated, updatedAt: Date.now() }, this.getSettings()));
  }

  patchRoom(id: string, patch: RoomPatch): Room {
    const room = this.getRoom(id);
    if (!room) throw new Error('Room no longer exists');
    const { memory: changes, workstream, ...rest } = patch;
    // Agents read the goal from shared memory too, so both must say the same thing.
    const memory = workstream?.goal && room.workstream ? { goal: workstream.goal.slice(0, 2000), ...changes } : changes;
    const allowed = ['name', 'mode', 'leadProvider', 'judgeProvider', 'readOnlyWorkspace', 'testCommand', 'workspacePath', 'autoCommands'];
    const fields = Object.fromEntries(Object.entries(rest).filter(([key]) => allowed.includes(key)));
    if ('autoCommands' in fields) fields.autoCommands = fields.autoCommands === true;
    return this.saveRoom({
      ...room, ...fields,
      memory: memory ? { ...room.memory, ...memory, updatedAt: Date.now() } : room.memory,
      ...(workstream && room.workstream && { workstream: patchStream(room.workstream, workstream) }),
    });
  }

  deleteRoom(roomId: string): Room[] {
    this.rooms.remove(roomId);
    return this.listRooms();
  }

  // Copies a room up to one reply, so it can go another way. Both rooms keep using the same folder.
  forkRoom(id: string, messageId: string): Room {
    const source = this.getRoom(id);
    if (!source) throw new Error('Room no longer exists');
    if (source.workstream) throw new Error('Workstreams can’t be forked. Start a new workstream instead.');
    const at = source.messages.findIndex(m => m.id === messageId);
    if (at < 0) throw new Error('That message is no longer in the room.');
    const messages = structuredClone(source.messages.slice(0, at + 1));
    const base = source.forkedFrom?.name ?? source.name;
    const taken = new Set(this.listRooms().map(r => r.name));
    let name = 'Fork of ' + base;
    for (let n = 2; taken.has(name); n++) name = 'Fork ' + n + ' of ' + base;
    const room = this.createRoom(name, source.workspacePath, source.readOnlyWorkspace);
    return this.saveRoom({
      ...room, mode: source.mode, leadProvider: source.leadProvider, judgeProvider: source.judgeProvider,
      testCommand: source.testCommand, memory: structuredClone(source.memory), messages,
      compactedBeforeMessageId: messages.some(m => m.id === source.compactedBeforeMessageId) ? source.compactedBeforeMessageId : null,
      forkedFrom: { roomId: source.id, name: base, messageId, messageCount: messages.length },
    });
  }

  // A new room holding a past Claude Code or Codex session. Its project, when still there, opens locked.
  importSession(source: 'claude' | 'codex', session: { title: string; folder?: string; messages: RoomMessage[]; skipped: number }): Room {
    const folder = session.folder && fs.existsSync(session.folder) && fs.statSync(session.folder).isDirectory() ? session.folder : null;
    const room = this.createRoom('Imported: ' + session.title.slice(0, 60), folder, true);
    return this.saveRoom({
      ...room, messages: session.messages,
      importedFrom: { source, title: session.title, folder: session.folder, messageCount: session.messages.length, skipped: session.skipped },
    });
  }

  // Removes an archived room for good. Rooms in use are never removed this way.
  // Attached images stay, because forks and checkpoints can share them.
  purgeArchived(id: string) {
    this.rooms.purge(id);
  }

  createCheckpoint(id: string) {
    const room = this.getRoom(id);
    if (!room) throw new Error('Room no longer exists');
    return this.rooms.checkpoint(room);
  }

  archivedRooms() {
    return this.rooms.list(true).map(({ id, name, updatedAt }) => ({ id, name, updatedAt }));
  }

  restoreRoom(id: string) {
    return normalizeRoom(this.rooms.restore(id), this.getSettings());
  }

  recoverRooms() {
    this.damagedLoads.clear();
    return this.rooms.recover();
  }

  // Messages waiting for a busy room. They live apart from the room, so an agent's own saves
  // never overwrite them, and checkpoints, forks and exports don't carry them.
  getQueues(): Record<string, QueuedMessage[]> {
    return cleanQueues(this.readJson('queues.json', {}), this.roomIds());
  }

  saveQueues(queues: unknown): Record<string, QueuedMessage[]> {
    const clean = cleanQueues(queues, this.roomIds());
    this.writeJson('queues.json', clean);
    return clean;
  }

  // Where a workstream keeps each task's separate copy while it works.
  copiesDir(roomId: string) {
    return path.join(this.dataDir, 'copies', roomId.replace(/[^\w-]/g, ''));
  }

  // Rooms in use, or undefined when the history or one of its rooms can't be read, so nothing is dropped by mistake.
  private roomIds() {
    try {
      const ids = new Set(this.listRooms().map(r => r.id));
      return this.rooms.damaged() ? undefined : ids;
    } catch { return undefined; }
  }

  getCosts(): CostSummary {
    const settings = this.getSettings();
    const fallback = createEmptyCostSummary(settings.sessionBudgetUsd, settings.taskBudgetUsd);
    const stored = this.readJson<Partial<CostSummary>>('costs.json', {});
    return {
      ...fallback,
      ...stored,
      sessionBudgetUsd: settings.sessionBudgetUsd,
      taskBudgetUsd: settings.taskBudgetUsd,
      byProvider: {
        ...fallback.byProvider,
        ...(stored.byProvider || {}),
      },
    };
  }

  saveCosts(costs: CostSummary): CostSummary {
    this.writeJson('costs.json', costs);
    return costs;
  }

  resetCosts(): CostSummary {
    const settings = this.getSettings();
    const fresh = createEmptyCostSummary(settings.sessionBudgetUsd, settings.taskBudgetUsd);
    this.writeJson('costs.json', fresh);
    return fresh;
  }
}

export function maskSecret(value: string): string {
  if (!value) return '';
  if (value.length <= 8) return '••••••••';
  return `${value.slice(0, 4)}••••${value.slice(-4)}`;
}

// The agents a workstream may use, how many work at once and its check, cleaned up the same way when made or changed.
function teamFields(fields: Pick<Workstream, 'agent' | 'agents' | 'parallel' | 'check'>) {
  const agents = streamAgents({ agent: fields.agent, agents: Array.isArray(fields.agents) ? fields.agents : undefined });
  const check = typeof fields.check === 'string' ? fields.check.trim() : '';
  return { agent: agents[0], agents, parallel: Number.isInteger(fields.parallel) ? fields.parallel! : 1, ...(check && { check }) };
}

function patchStream(stream: Workstream, patch: NonNullable<RoomPatch['workstream']>): Workstream {
  const next = { ...stream };
  if (typeof patch.goal === 'string') next.goal = patch.goal;
  if (patch.orchestrator) next.orchestrator = patch.orchestrator;
  if (isAutonomy(patch.autonomy)) next.autonomy = patch.autonomy;
  if (patch.agent || patch.agents || patch.parallel !== undefined || patch.check !== undefined) {
    // A single agent chosen the older way replaces the list.
    const team = teamFields({ agent: patch.agent ?? stream.agent, agents: patch.agents ?? (patch.agent ? [patch.agent] : stream.agents),
      parallel: patch.parallel ?? stream.parallel, check: patch.check ?? stream.check });
    const problem = setupProblem(team);
    if (problem) throw new Error(problem);
    Object.assign(next, team);
    if (!team.check) delete next.check;
  }
  return next;
}

// A new workstream from what the user chose, checked the same way whether it starts fresh or from a room.
function streamFrom(setup: WorkstreamSetup): Workstream {
  const goal = setup.goal.trim();
  if (!goal) throw new Error('Describe the goal first.');
  if (!setup.workspacePath) throw new Error('Choose the folder to work in first.');
  const team = teamFields({ agent: setup.agent, agents: setup.agents, parallel: setup.parallel, check: setup.check });
  const branch = setup.branch && setup.branch.mode !== 'current'
    ? { mode: setup.branch.mode, name: setup.branch.name!.trim() } as WorkstreamBranch : undefined;
  const problem = setupProblem({ ...team, branch });
  if (problem) throw new Error(problem);
  return { template: setup.template, goal, orchestrator: setup.orchestrator, ...team,
    ...(branch && { branch }), autonomy: isAutonomy(setup.autonomy) ? setup.autonomy : 'low', tasks: [], side: [] };
}
