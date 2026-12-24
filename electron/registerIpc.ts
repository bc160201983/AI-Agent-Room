import { app, BrowserWindow, dialog, ipcMain, shell } from 'electron';
import { AgentCliUpdater } from './services/agentCliUpdates';
import { NotificationCenter } from './services/notificationCenter';
import { AgentAccounts } from './services/agentAccounts';
import { SessionImporter, SessionSource } from './services/sessionImport';
import { findEditors, insideProject, openInEditor } from './services/editors';
import { loadAttachment } from './services/attachments';
import { maxFiles, RawAttachment, SendOptions } from '../shared/attachments';
import { changeLabel, currentPath, filesAfter } from '../shared/changes';
import {
  AppSettings,
  MemoryState,
  ProviderId,
  RoomPatch,
  ProviderConfig,
  StreamEvent,
  WorkstreamSetup,
} from '../shared/types';
import { SecretAndDataStore } from './services/secretStore';
import { WorkspaceService } from './services/workspaceService';
import { TerminalService } from './services/terminalService';
import { ProviderRegistry } from './providers/providerRegistry';
import { OrchestratorEngine } from './orchestrator/orchestratorEngine';
import { GitService } from './services/gitService';
import { PhoneRemote } from './services/phoneRemote';
import { PcLinks } from './services/pcLinks';
import { AppUpdates } from './services/appUpdates';
import type { AppUpdate } from '../shared/appUpdates';

interface Services {
  store: SecretAndDataStore;
  workspaceService: WorkspaceService;
  terminalService: TerminalService;
  providerRegistry: ProviderRegistry;
  orchestrator: OrchestratorEngine;
  emitEvent: (event: StreamEvent) => void;
  updater?: AgentCliUpdater;
  notifications?: NotificationCenter;
  accounts?: AgentAccounts;
  importer?: SessionImporter;
  phone?: PhoneRemote;
  pcs?: PcLinks;
  appUpdates?: AppUpdates;
}

export function registerIpcHandlers(services: Services) {
  const { store, workspaceService, terminalService, providerRegistry, orchestrator, emitEvent, updater, notifications, accounts, importer, phone, pcs, appUpdates } = services;
  const terminals = new Map<string, string>();
  function stopRoom(id: string) {
    orchestrator.abortRoom(id);
    orchestrator.stopSide(id);
    const runId = terminals.get(id);
    if (runId) terminalService.killProcess(runId);
  }

  // Phones and other PCs list the rooms too, and no event says that one was made, renamed or put away.
  const listed = <T extends { id: string }>(room: T) => {
    phone?.roomsChanged(room.id);
    return room;
  };

  // Rooms
  ipcMain.handle('rooms:list', () => store.loadHistory());
  ipcMain.handle(
    'rooms:create',
    (_e, name: string, workspacePath?: string | null, readOnlyWorkspace?: boolean) =>
      listed(store.createRoom(name, workspacePath ?? null, Boolean(readOnlyWorkspace)))
  );
  ipcMain.handle('rooms:createWorkstream', (_e, setup: WorkstreamSetup) => listed(store.createWorkstream(setup)));
  ipcMain.handle('rooms:toWorkstream', (_e, id: string, setup: WorkstreamSetup) => {
    if (orchestrator.isRunning(id)) throw new Error('Wait for the agents to finish, then turn the room into a workstream.');
    return listed(store.toWorkstream(id, setup));
  });
  ipcMain.handle('rooms:freshSprint', (_e, sourceRoomId: string, title?: string) =>
    listed(store.createFreshSprintFromRoom(sourceRoomId, title))
  );
  ipcMain.handle('rooms:update', (_e, id: string, patch: RoomPatch) => {
    if (patch.workspacePath !== undefined || patch.readOnlyWorkspace === true) stopRoom(id);
    return listed(store.patchRoom(id, patch));
  });
  ipcMain.handle('rooms:archived', () => store.loadHistory(true));
  ipcMain.handle('rooms:fork', (_e, id: string, messageId: string) => {
    if (orchestrator.isRunning(id)) throw new Error('Wait for the agents to finish, then fork.');
    return listed(store.forkRoom(id, messageId));
  });
  ipcMain.handle('rooms:purge', (_e, id: string) => {
    store.purgeArchived(id);
    return store.loadHistory(true);
  });
  ipcMain.handle('rooms:checkpoint', (_e, id: string) => store.createCheckpoint(id));
  ipcMain.handle('rooms:restore', (_e, id: string) => listed(store.restoreRoom(id)));
  ipcMain.handle('rooms:recover', () => store.recoverRooms());
  ipcMain.handle('rooms:damaged', (_e, archive?: boolean) => store.damagedRooms(Boolean(archive)));
  ipcMain.handle('rooms:delete', (_e, id: string) => {
    stopRoom(id);
    const rest = store.deleteRoom(id);
    phone?.roomsChanged(id);
    return rest;
  });

  // Settings & Secrets
  ipcMain.handle('settings:get', () => store.getSettings());
  // Phone access. Each change takes effect at once, not with Save.
  ipcMain.handle('phone:status', () => phone?.status());
  ipcMain.handle('phone:enable', (_e, on: boolean) => phone?.setEnabled(Boolean(on)));
  ipcMain.handle('phone:pair', () => phone?.pairCode());
  ipcMain.handle('phone:cancelPair', () => phone?.cancelCode());
  ipcMain.handle('phone:remove', (_e, id: string) => phone?.removePhone(String(id)));
  ipcMain.handle('pcs:list', () => pcs?.list() ?? []);
  ipcMain.handle('pcs:add', (_e, address: string, code: string) => pcs?.add(String(address), String(code)));
  ipcMain.handle('pcs:remove', (_e, id: string) => pcs?.remove(String(id)));
  ipcMain.handle('pcs:room', (_e, pcId: string, roomId: string) => pcs?.room(String(pcId), String(roomId)));
  ipcMain.handle('pcs:send', (_e, pcId: string, roomId: string, text: string, now: boolean) => pcs?.send(String(pcId), String(roomId), String(text), Boolean(now)));
  ipcMain.handle('pcs:stop', (_e, pcId: string, roomId: string) => pcs?.stop(String(pcId), String(roomId)));
  ipcMain.handle('pcs:continue', (_e, pcId: string, roomId: string) => pcs?.carryOn(String(pcId), String(roomId)));
  ipcMain.handle('pcs:answer', (_e, pcId: string, requestId: string, approved: boolean) => pcs?.answer(String(pcId), String(requestId), Boolean(approved)));
  ipcMain.handle('settings:save', (_e, settings: AppSettings) => store.saveSettings(settings));
  ipcMain.handle('secrets:status', () => store.getSecretStatus());
  ipcMain.handle('secrets:setKey', (_e, providerId: ProviderId, key: string) => {
    store.setApiKey(providerId, key);
    return store.getSecretStatus();
  });

  // Agent CLIs. Checking reads version numbers. Updating runs only from the user's click.
  ipcMain.handle('agentClis:list', () => updater?.list() ?? []);
  ipcMain.handle('agentClis:check', () => updater?.check() ?? []);
  ipcMain.handle('agentClis:update', async (_e, id: ProviderId) => {
    if (!updater) throw new Error('Updates are not available.');
    return updater.update(id);
  });
  ipcMain.handle('agentClis:cancel', (_e, id: ProviderId) => updater?.cancel(id) ?? false);

  // Agents: account, usage limits and models as each agent reports them, and past sessions to import.
  const sources: SessionSource[] = ['claude', 'codex'];
  const source = (value: string) => {
    if (!sources.includes(value as SessionSource)) throw new Error('Sessions can be imported from Claude Code and Codex.');
    return value as SessionSource;
  };
  ipcMain.handle('agents:account', (_e, id: ProviderId, withUsage?: boolean, config?: ProviderConfig) => {
    if (!accounts) throw new Error('Account details are not available.');
    return accounts.account(id, withUsage !== false, config);
  });
  ipcMain.handle('agents:models', (_e, id: ProviderId, config?: ProviderConfig) => {
    if (!accounts) throw new Error('Model lists are not available.');
    return accounts.models(id, config);
  });
  ipcMain.handle('agents:sessions', (_e, from: string) => importer?.list(source(from)) ?? []);
  ipcMain.handle('agents:import', (_e, from: string, file: string) => {
    if (!importer) throw new Error('Importing is not available.');
    const kind = source(from);
    return listed(store.importSession(kind, importer.read(kind, String(file))));
  });

  // Notifications
  ipcMain.handle('notifications:list', () => notifications?.list() ?? []);
  ipcMain.handle('notifications:read', () => notifications?.markRead() ?? []);
  ipcMain.handle('notifications:clear', (_e, id?: string) => notifications?.clear(id) ?? []);
  ipcMain.handle('notifications:visible', (_e, roomId?: string) => notifications?.setVisible(roomId));

  // Editors open the room's own project, never a path chosen elsewhere.
  function projectPath(roomId: string, relative?: string) {
    const root = store.getRoom(roomId)?.workspacePath;
    if (!root) throw new Error('Open a project folder first.');
    return insideProject(root, relative);
  }
  // The app's own updates. Without the service, as when run from source, the app doesn't update itself.
  const noUpdates = (): AppUpdate => ({ current: app.getVersion(), status: 'off', installs: false });
  ipcMain.handle('appUpdates:get', () => appUpdates?.get() ?? noUpdates());
  ipcMain.handle('appUpdates:check', () => appUpdates?.check() ?? noUpdates());
  ipcMain.handle('appUpdates:download', () => appUpdates?.download() ?? noUpdates());
  ipcMain.handle('appUpdates:openRelease', () => appUpdates?.openReleasePage());
  ipcMain.handle('appUpdates:install', () => appUpdates?.install() ?? false);
  ipcMain.handle('editors:list', () => findEditors(true).then(list => list.map(({ id, name }) => ({ id, name }))));
  const git = new GitService();
  ipcMain.handle('git:info', (_e, folder: unknown) => typeof folder === 'string' && folder ? git.info(folder) : { repo: false });
  ipcMain.handle('editors:open', async (_e, roomId: string, relative?: string, line?: number) => {
    const target = projectPath(roomId, relative);
    const name = await openInEditor(store.getSettings().editor, target, line);
    if (name) return name;
    const failed = await shell.openPath(target);
    if (failed) throw new Error(failed);
    return '';
  });
  ipcMain.handle('editors:reveal', (_e, roomId: string, relative?: string) => {
    const target = projectPath(roomId, relative);
    if (relative) shell.showItemInFolder(target);
    else return shell.openPath(target).then(failed => { if (failed) throw new Error(failed); });
  });

  // Providers
  ipcMain.handle('providers:detectClis', () => providerRegistry.detectClis());
  ipcMain.handle('providers:test', (_e, id: ProviderId, config?: ProviderConfig, key?: string) =>
    providerRegistry.testConnection(id, config, key)
  );
  ipcMain.handle('providers:listOllamaModels', () => providerRegistry.listOllamaModels());
  ipcMain.handle('providers:listModels', (_e, id: ProviderId, config?: ProviderConfig, key?: string) =>
    providerRegistry.listProviderModels(id, config, key)
  );

  // Orchestrator
  ipcMain.handle(
    'orchestrator:send',
    (
      _e,
      roomId: string,
      prompt: string,
      options?: SendOptions
    ) => orchestrator.sendUserMessage(roomId, prompt, options)
  );
  ipcMain.handle('orchestrator:abort', (_e, roomId: string) => orchestrator.abortRoom(roomId));
  ipcMain.handle('orchestrator:note', (_e, roomId: string, note: { id: string; text: string }) => orchestrator.addNote(roomId, note));
  ipcMain.handle('orchestrator:askSide', (_e, roomId: string, question: string) => orchestrator.askSide(roomId, question));
  ipcMain.handle('orchestrator:stopSide', (_e, roomId: string) => orchestrator.stopSide(roomId));
  ipcMain.handle('orchestrator:commandRequests', () => orchestrator.commandRequests());
  ipcMain.handle('orchestrator:answerCommand', (_e, requestId: string, approved: boolean) =>
    orchestrator.answerCommand(requestId, approved)
  );
  ipcMain.handle('orchestrator:contextHealth', (_e, roomId: string) =>
    orchestrator.getContextHealth(roomId)
  );
  ipcMain.handle('orchestrator:compact', (_e, roomId: string) =>
    orchestrator.compactRoomContext(roomId)
  );
  ipcMain.handle(
    'orchestrator:warRoom',
    (_e, roomId: string, messageId?: string, note?: string) =>
      orchestrator.escalateToWarRoom(roomId, messageId, note)
  );
  ipcMain.handle(
    'orchestrator:secondOpinion',
    (_e, roomId: string, messageId: string, targetProvider: ProviderId) =>
      orchestrator.getSecondOpinion(roomId, messageId, targetProvider)
  );
  ipcMain.handle(
    'orchestrator:handOff',
    (_e, roomId: string, targetProvider: ProviderId, note?: string) =>
      orchestrator.handOffTask(roomId, targetProvider, note)
  );
  ipcMain.handle(
    'orchestrator:synthesizeCouncil',
    (_e, roomId: string, messageId: string, judgeOverride?: ProviderId) =>
      orchestrator.synthesizeCouncilMessage(roomId, messageId, judgeOverride)
  );
  ipcMain.handle(
    'orchestrator:retryCouncilEntry',
    (_e, roomId: string, messageId: string, providerId: ProviderId) =>
      orchestrator.retryCouncilEntry(roomId, messageId, providerId)
  );

  // Workspace & Diffs
  ipcMain.handle('workspace:pickFiles', async (event, roomId: string) => {
    const root = store.getRoom(roomId)?.workspacePath;
    const {canceled, filePaths} = await dialog.showOpenDialog(BrowserWindow.fromWebContents(event.sender) ?? undefined!, {
      title: 'Attach files', buttonLabel: 'Attach', defaultPath: root || undefined,
      properties: ['openFile', 'multiSelections'],
    });
    if (canceled) return [];
    if (filePaths.length > maxFiles) return [{name:'Selection', error:'Choose up to ' + maxFiles + ' files.'}];
    const files: RawAttachment[] = [];
    for (const file of filePaths) files.push(await loadAttachment(file, root));
    return files;
  });
  ipcMain.handle('workspace:attach', (_e, roomId: string, relative: string) =>
    loadAttachment(relative, store.getRoom(roomId)?.workspacePath, true)
  );
  ipcMain.handle('workspace:pickFolder', async () => {
    const win = BrowserWindow.getFocusedWindow();
    const res = await dialog.showOpenDialog(win ?? undefined!, {
      properties: ['openDirectory'],
      title: 'Select Project Workspace Folder',
    });
    if (res.canceled || res.filePaths.length === 0) return null;
    return res.filePaths[0];
  });

  ipcMain.handle('workspace:tree', (_e, workspacePath: string) =>
    workspaceService.listTree(workspacePath, 0)
  );

  ipcMain.handle('workspace:listDir', (_e, workspacePath: string, relativeDir: string) =>
    workspaceService.listDirectory(workspacePath, relativeDir)
  );

  ipcMain.handle(
    'workspace:search',
    (_e, workspacePath: string, query: string, directory?: string, cursor?: string, offset?: number) =>
      workspaceService.search(workspacePath, query, { directory, cursor, offset, maxMatches: 40 })
  );

  // Only the latest lookup matters while someone is still typing a file name.
  let lookup: AbortController | undefined;
  ipcMain.handle('workspace:find', async (_e, workspacePath: string, query: string) => {
    lookup?.abort(new DOMException('Replaced by a newer lookup.', 'AbortError'));
    const current = lookup = new AbortController();
    try {
      return (await workspaceService.page(workspacePath, { recursive: true, filter: query }, false, current.signal)).paths;
    } catch (err) {
      if (current.signal.aborted) return [];
      throw err;
    }
  });

  ipcMain.handle('workspace:readFile', (_e, workspacePath: string, relativePath: string) =>
    workspaceService.readFile(workspacePath, relativePath)
  );

  ipcMain.handle('workspace:verifyDiff', (_e, id: string, proposalId: string) => {
    if (terminals.has(id)) throw new Error('Wait for the active terminal job to finish.');
    return orchestrator.verifyApplied(id, proposalId);
  });

  ipcMain.handle('workspace:refreshDiff', (_e, id: string, proposalId: string) => {
    const room = store.getRoom(id);
    const original = room?.diffProposals.find(p => p.id === proposalId);
    if (!room?.workspacePath || !original) throw new Error('Select the original workspace.');
    const proposal = workspaceService.refreshProposal(room.workspacePath, original);
    const saved = store.saveRoom({ ...room, diffProposals: room.diffProposals.map(p => p.id === proposalId ? proposal : p) });
    emitEvent({ type: 'diff_updated', roomId: id, proposal });
    return saved;
  });

  ipcMain.handle('workspace:applyDiff', (_e, roomId: string, proposalId: string) => {
    const room = store.getRoom(roomId);
    if (!room || !room.workspacePath) throw new Error('Room or workspace not found.');
    const proposal = room.diffProposals.find((p) => p.id === proposalId);
    if (!proposal) throw new Error('Diff proposal not found.');

    const applied = workspaceService.applyProposal(
      room.workspacePath,
      proposal,
      room.readOnlyWorkspace
    );
    const updatedProposals = room.diffProposals.map((p) => (p.id === proposalId ? applied : p));
    const filesChanged = filesAfter(room.memory.filesChanged, applied);

    const updatedRoom = store.saveRoom({
      ...room,
      diffProposals: updatedProposals,
      memory: { ...room.memory, filesChanged, updatedAt: Date.now() },
    });
    emitEvent({ type: 'diff_updated', roomId, proposal: applied });
    emitEvent({ type: 'memory_updated', roomId, memory: updatedRoom.memory });
    return updatedRoom;
  });

  ipcMain.handle('workspace:rejectDiff', (_e, roomId: string, proposalId: string) => {
    const room = store.getRoom(roomId);
    if (!room) throw new Error('Room not found.');
    const proposal = room.diffProposals.find((p) => p.id === proposalId);
    if (!proposal) throw new Error('Diff proposal not found.');
    if (proposal.status !== 'pending') throw new Error('Only pending changes can be rejected.');
    const rejected = { ...proposal, status: 'rejected' as const };
    const deadEndNote = `Rejected diff on ${changeLabel(proposal)}: ${proposal.explanation}`;
    const deadEnds = room.memory.deadEnds.includes(deadEndNote)
      ? room.memory.deadEnds
      : [...room.memory.deadEnds.slice(-11), deadEndNote];

    const updatedRoom = store.saveRoom({
      ...room,
      diffProposals: room.diffProposals.map((p) => (p.id === proposalId ? rejected : p)),
      memory: { ...room.memory, deadEnds, updatedAt: Date.now() },
    });
    emitEvent({ type: 'diff_updated', roomId, proposal: rejected });
    emitEvent({ type: 'memory_updated', roomId, memory: updatedRoom.memory });
    return updatedRoom;
  });

  ipcMain.handle('workspace:revertDiff', (_e, roomId: string, proposalId: string) => {
    const room = store.getRoom(roomId);
    if (!room || !room.workspacePath) throw new Error('Room or workspace not found.');
    const proposal = room.diffProposals.find((p) => p.id === proposalId);
    if (!proposal) throw new Error('Diff proposal not found.');

    const reverted = workspaceService.revertProposal(
      room.workspacePath,
      proposal,
      room.readOnlyWorkspace
    );
    const stillApplied = room.diffProposals.some(p => p.id !== proposalId && currentPath(p) === currentPath(proposal) && p.status === 'applied');
    const updatedRoom = store.saveRoom({
      ...room,
      memory: { ...room.memory, filesChanged: room.memory.filesChanged.filter(f => stillApplied || f !== currentPath(proposal)) },
      diffProposals: room.diffProposals.map((p) => (p.id === proposalId ? reverted : p)),
    });
    emitEvent({ type: 'diff_updated', roomId, proposal: reverted });
    return updatedRoom;
  });

  ipcMain.handle(
    'workspace:exportMemory',
    (_e, roomId: string, workspacePath: string, memory: MemoryState) => {
      const room = store.getRoom(roomId);
      if (!room?.workspacePath || workspacePath !== room.workspacePath) throw new Error('Select a workspace first.');
      return workspaceService.exportMemoryToWorkspace(
        workspacePath,
        memory,
        Boolean(room?.readOnlyWorkspace)
      );
    }
  );

  // Terminal
  ipcMain.handle('terminal:run', async (_e, roomId: string, command: string, runId?: string) => {
    const room = store.getRoom(roomId);
    if (!room?.workspacePath || room.readOnlyWorkspace) throw new Error('A writable workspace is required.');
    if (terminals.has(roomId)) throw new Error('There is already a job running in this room.');
    const cwd = room.workspacePath;
    const effectiveRunId = runId || `manual-${Date.now()}`;
    terminals.set(roomId, effectiveRunId);
    const res = await terminalService.runCommand({
      cwd,
      command,
      runId: effectiveRunId,
      timeoutMs: 900_000,
      onChunk: (stream, text) => {
        emitEvent({ type: 'terminal_chunk', roomId, runId: effectiveRunId, stream, text });
      },
    }).finally(() => terminals.delete(roomId));
    emitEvent({ type: 'terminal_done', roomId, result: res });

    if (res.exitCode === 0) {
      orchestrator.recordTerminalSuccess(roomId, command);
    } else if (!res.killed) {
      const combined = `${res.stdout}\n${res.stderr}`.trim();
      void orchestrator.handleTerminalFailure(roomId, command, combined).catch(err => {
        if (err.name !== 'AbortError') emitEvent({ type: 'run_error', roomId, error: String(err) });
      });
    }
    return res;
  });

  ipcMain.handle('terminal:kill', (_e, runId: string) => terminalService.killProcess(runId));

  // Costs
  ipcMain.handle('costs:get', () => store.getCosts());
  ipcMain.handle('queues:get', () => store.getQueues());
  ipcMain.handle('queues:save', (_e, queues: unknown) => store.saveQueues(queues));
  ipcMain.handle('costs:reset', () => store.resetCosts());
}
