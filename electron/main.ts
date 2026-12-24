import { app, BrowserWindow, Notification, safeStorage, shell } from 'electron';
import { autoUpdater } from 'electron-updater';
import fs from 'node:fs';
import path from 'node:path';
import { StreamEvent } from '../shared/types';
import { registerIpcHandlers } from './registerIpc';
import { SecretAndDataStore } from './services/secretStore';
import { WorkspaceService } from './services/workspaceService';
import { TerminalService } from './services/terminalService';
import { ProviderRegistry } from './providers/providerRegistry';
import { OrchestratorEngine } from './orchestrator/orchestratorEngine';
import { AgentCliUpdater } from './services/agentCliUpdates';
import { NotificationCenter } from './services/notificationCenter';
import { AgentAccounts } from './services/agentAccounts';
import { SessionImporter } from './services/sessionImport';
import { useShellPath } from './services/packagedApp';
import { PhoneRemote } from './services/phoneRemote';
import { PcLinks } from './services/pcLinks';
import { onlyInstalledPrograms } from './services/shell';
import type { Room } from '../shared/types';
import { AppUpdates, fetchLatestRelease } from './services/appUpdates';

onlyInstalledPrograms();

let mainWindow: BrowserWindow | null = null;
let store: SecretAndDataStore;
let workspaceService: WorkspaceService;
let terminalService: TerminalService;
let providerRegistry: ProviderRegistry;
let orchestrator: OrchestratorEngine;
let updater: AgentCliUpdater;
let notifications: NotificationCenter;
let accounts: AgentAccounts;
let phone: PhoneRemote | undefined;
let pcs: PcLinks | undefined;
let appUpdates: AppUpdates;
function send(event: StreamEvent): void {
  if (mainWindow && !mainWindow.isDestroyed()) {
    mainWindow.webContents.send('agent-room:event', event);
  }
}
function emitEvent(event: StreamEvent): void {
  send(event);
  notifications?.observe(event);
  phone?.observe(event);
}
const away = () => !mainWindow || mainWindow.isDestroyed() || !mainWindow.isVisible() || mainWindow.isMinimized() || !mainWindow.isFocused();

function showWindow(roomId?: string) {
  if (!mainWindow || mainWindow.isDestroyed()) return;
  if (mainWindow.isMinimized()) mainWindow.restore();
  mainWindow.show();
  mainWindow.focus();
  if (roomId) send({ type: 'open_room', roomId });
}

function initServices(): void {
  const userDataDir = app.getPath('userData');
  store = new SecretAndDataStore(userDataDir, () => safeStorage);
  workspaceService = new WorkspaceService();
  terminalService = new TerminalService();
  providerRegistry = new ProviderRegistry(store);
  notifications = new NotificationCenter({
    dataDir: userDataDir, settings: () => store.getSettings(), room: id => store.getRoom(id), away, emit: send,
    toast(item, sound) {
      if (!Notification.isSupported()) return;
      const toast = new Notification({ title: item.title, body: item.body, silent: !sound });
      toast.on('click', () => showWindow(item.roomId));
      toast.show();
    },
    attention: () => { if (mainWindow && !mainWindow.isDestroyed()) mainWindow.flashFrame(true); },
  });
  updater = new AgentCliUpdater(() => store.getSettings(), send, {
    available: cli => notifications.add({ kind: 'update', providerId: cli.providerId, title: cli.name + ' ' + cli.latest + ' is available',
      body: 'You have ' + cli.installed + '. Open Settings → Agent CLIs to update. Nothing changes until you choose Update.' }),
    finished: cli => notifications.add({ kind: 'update', providerId: cli.providerId,
      title: cli.state === 'updated' ? cli.name + ' updated' : cli.name + ' was not updated', body: cli.result ?? '' }),
  });
  appUpdates = new AppUpdates({
    version: app.getVersion(),
    packaged: app.isPackaged,
    installer: () => {
      // A Mac app replaces itself only when it is signed with an Apple Developer ID.
      if (process.platform === 'darwin') return undefined;
      // On Linux the AppImage and the .deb update themselves. Any other copy gets the release page.
      if (process.platform === 'linux' && !process.env.APPIMAGE && !fs.existsSync(path.join(process.resourcesPath, 'package-type'))) return undefined;
      return autoUpdater;
    },
    latestRelease: () => fetchLatestRelease(app.getVersion()),
    settings: () => store.getSettings(),
    emit: send,
    notify: (title, body) => { notifications.add({ kind: 'update', title, body }); },
    openExternal: url => { void shell.openExternal(url).catch(() => console.warn('Could not open the web link.')); },
    silentInstall: process.platform === 'win32',
  });
  orchestrator = new OrchestratorEngine(
    store,
    providerRegistry,
    workspaceService,
    terminalService,
    emitEvent
  );
  phone = new PhoneRemote(userDataDir, {
    rooms: async () => await store.loadHistory() as Room[],
    room: id => store.getRoom(id),
    busy: id => orchestrator.isRunning(id),
    commands: () => orchestrator.commandRequests(),
    send: (roomId, text) => orchestrator.sendUserMessage(roomId, text),
    note: (roomId, note) => orchestrator.addNote(roomId, note),
    stop: roomId => orchestrator.abortRoom(roomId),
    answer: (id, approved) => orchestrator.answerCommand(id, approved),
  });
  // The user's other PCs, shown in the sidebar.
  pcs = new PcLinks(userDataDir, () => safeStorage, event => {
    if (mainWindow && !mainWindow.isDestroyed()) mainWindow.webContents.send('pcs:event', event);
  });
}

function createWindow(): void {
  mainWindow = new BrowserWindow({
    width: 1480,
    height: 940,
    minWidth: 850,
    minHeight: 620,
    autoHideMenuBar: true,
    backgroundColor: '#141416',
    title: 'AI Agent Room',
    webPreferences: {
      preload: path.join(__dirname, 'preload.cjs'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
    },
  });

  mainWindow.webContents.setWindowOpenHandler(({url}) => {
    if (/^https?:\/\//i.test(url)) {
      void shell.openExternal(url).catch(() => console.warn('Could not open the web link.'));
    }
    return { action:'deny' };
  });

  const devUrl = process.env.VITE_DEV_SERVER_URL;
  if (devUrl) {
    mainWindow.loadURL(devUrl);
  } else {
    mainWindow.loadFile(path.join(__dirname, '../dist/index.html'));
  }

  mainWindow.on('focus', () => mainWindow?.flashFrame(false));
  mainWindow.on('closed', () => {
    mainWindow = null;
  });
}

// Windows shows desktop alerts under this name. The installer's shortcut carries the app ID, and the two must match.
if (process.platform === 'win32') app.setAppUserModelId(app.isPackaged ? 'com.aiagentroom.app' : 'AI Agent Room');

// One copy per data folder. A second copy would load the same rooms, carry on the same work at the same time,
// and each would save over what the other saved. Opening it again brings the open window forward instead.
if (!app.requestSingleInstanceLock()) app.quit();
else start();

function start() {
  let started = false;
  app.on('second-instance', () => {
    // While the first copy is still starting, its window is about to open.
    if (!started) return;
    if (mainWindow && !mainWindow.isDestroyed()) showWindow();
    else createWindow();
  });

  // A copy run from source already has the terminal's PATH.
  const shellPath = app.isPackaged ? useShellPath() : Promise.resolve();

  app.whenReady().then(async () => {
    await shellPath;
    initServices();
    accounts = new AgentAccounts(() => store.getSettings(), {
      apiModels: (id, config) => providerRegistry.listProviderModels(id, config),
      hasKey: id => store.getSecretStatus()[id]?.hasApiKey ?? false,
    });
    registerIpcHandlers({store, workspaceService, terminalService, providerRegistry, orchestrator, emitEvent, updater, notifications,
      accounts, importer: new SessionImporter(), appUpdates, phone, pcs});
    phone?.start();
    pcs?.start();
    createWindow();
    started = true;
    updater.start();
    appUpdates.start();

    app.on('activate', () => {
      if (BrowserWindow.getAllWindows().length === 0) {
        createWindow();
      }
    });
  });

  const stopWork = () => {
    orchestrator?.abortAll();
    terminalService?.killAll();
  };
  app.on('window-all-closed', () => {
    stopWork();
    // On a Mac the app stays open without a window, and so do its links to phones and other PCs.
    if (process.platform !== 'darwin') {
      app.quit();
    }
  });
  // Quitting from the menu or for an update closes the windows without the event above.
  app.on('will-quit', () => {
    stopWork();
    updater?.stop();
    appUpdates?.stop();
    phone?.stopAll();
    pcs?.stopAll();
  });
}
