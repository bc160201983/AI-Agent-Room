// Looks for a newer AI Agent Room on GitHub and installs it only when you choose to.
import type { AppSettings, StreamEvent } from '../../shared/types';
import { AppUpdate, isNewer, RELEASES_URL } from '../../shared/appUpdates';

export const FIRST_CHECK_MS = 30_000;
export const CHECK_EVERY_MS = 6 * 60 * 60_000;

// The parts of electron-updater the app uses.
export interface Installer {
  autoDownload: boolean;
  autoInstallOnAppQuit: boolean;
  on(event: 'download-progress', listener: (progress: { percent: number }) => void): unknown;
  on(event: 'error', listener: (error: Error) => void): unknown;
  checkForUpdates(): Promise<{ isUpdateAvailable?: boolean; updateInfo: { version: string } } | null>;
  downloadUpdate(): Promise<unknown>;
  quitAndInstall(isSilent?: boolean, isForceRunAfter?: boolean): void;
}

export interface AppUpdateDeps {
  version: string;
  // Only an installed copy updates itself.
  packaged: boolean;
  // electron-updater, where the app can install an update itself: Windows, and the Linux AppImage and .deb.
  // A Mac app has to be signed with an Apple Developer ID to replace itself, so on a Mac Update opens the release page.
  installer?: () => Installer | undefined;
  // The newest published release, for copies that can't install updates themselves.
  latestRelease: () => Promise<{ version: string; url: string } | undefined>;
  settings: () => AppSettings;
  emit: (event: StreamEvent) => void;
  notify: (title: string, body: string) => void;
  openExternal: (url: string) => void;
  // Windows installs silently and the app opens again on its own.
  silentInstall?: boolean;
}

const firstLine = (error: unknown) => {
  const text = (error instanceof Error ? error.message : String(error)).split('\n')[0].trim();
  return text.length > 200 ? text.slice(0, 199) + '…' : text || 'Unknown error';
};

export class AppUpdates {
  private state: AppUpdate;
  private readonly installer?: Installer;
  private checking?: Promise<AppUpdate>;
  // The version already announced, so each one shows a single notice.
  private announced?: string;
  private timers: ReturnType<typeof setTimeout>[] = [];
  private repeat?: ReturnType<typeof setInterval>;

  constructor(private deps: AppUpdateDeps) {
    this.installer = deps.packaged ? deps.installer?.() : undefined;
    if (this.installer) {
      // Nothing downloads or installs until you choose to.
      this.installer.autoDownload = false;
      this.installer.autoInstallOnAppQuit = false;
      this.installer.on('download-progress', progress => {
        if (this.state.status === 'downloading') this.set({ percent: Math.floor(progress.percent) });
      });
      this.installer.on('error', () => undefined);
    }
    this.state = { current: deps.version, status: deps.packaged ? 'idle' : 'off', installs: !!this.installer };
  }

  get(): AppUpdate {
    return { ...this.state };
  }

  private set(fields: Partial<AppUpdate>) {
    this.state = { ...this.state, ...fields };
    this.deps.emit({ type: 'app_update', update: this.get() });
  }

  // Automatic checks only read the newest version number.
  start() {
    if (!this.deps.packaged) return;
    const automatic = () => { if (this.deps.settings().appUpdateChecks !== false) void this.check(); };
    this.timers.push(setTimeout(automatic, FIRST_CHECK_MS));
    this.repeat = setInterval(automatic, CHECK_EVERY_MS);
  }

  stop() {
    this.timers.forEach(clearTimeout);
    this.timers = [];
    if (this.repeat) clearInterval(this.repeat);
  }

  check(): Promise<AppUpdate> {
    const { status } = this.state;
    if (status === 'off' || status === 'downloading' || status === 'ready') return Promise.resolve(this.get());
    this.checking ??= this.find().finally(() => { this.checking = undefined; });
    return this.checking;
  }

  private async find() {
    this.set({ status: 'checking', error: undefined });
    try {
      let latest: string | undefined;
      let url: string | undefined;
      if (this.installer) {
        const result = await this.installer.checkForUpdates();
        latest = result?.updateInfo?.version;
        url = latest ? RELEASES_URL + '/tag/v' + latest : undefined;
      } else {
        const release = await this.deps.latestRelease();
        latest = release?.version;
        url = release?.url;
      }
      if (latest && isNewer(latest, this.state.current)) {
        this.set({ status: 'available', latest, url, percent: undefined, checkedAt: Date.now() });
        if (this.announced !== latest) {
          this.announced = latest;
          this.deps.notify('AI Agent Room ' + latest + ' is available',
            'You have ' + this.state.current + '. Open Settings → General to update. Nothing changes until you choose Update.');
        }
      } else {
        this.set({ status: 'current', latest: undefined, url: undefined, checkedAt: Date.now() });
      }
    } catch (error) {
      this.set({ status: 'failed', error: 'Could not check for updates: ' + firstLine(error), checkedAt: Date.now() });
    }
    return this.get();
  }

  // Downloads the update in the background, or opens its release page where the app can't install it.
  async download(): Promise<AppUpdate> {
    const { status, latest, url } = this.state;
    if (!latest || (status !== 'available' && status !== 'failed')) return this.get();
    if (!this.installer) {
      this.deps.openExternal(url ?? RELEASES_URL);
      return this.get();
    }
    this.set({ status: 'downloading', percent: 0, error: undefined });
    try {
      await this.installer.downloadUpdate();
      this.set({ status: 'ready', percent: 100 });
      this.deps.notify('AI Agent Room ' + latest + ' is ready to install',
        'Save your work, then choose Restart to update in Settings → General.');
    } catch (error) {
      this.set({ status: 'failed', percent: undefined,
        error: 'The update could not be downloaded: ' + firstLine(error) + ' You can download it from the release page instead.' });
    }
    return this.get();
  }

  openReleasePage() {
    this.deps.openExternal(this.state.url ?? RELEASES_URL);
  }

  // Closes the app, installs the update and opens the new version.
  install() {
    if (this.state.status !== 'ready' || !this.installer) return false;
    this.installer.quitAndInstall(this.deps.silentInstall ?? false, true);
    return true;
  }
}

const LATEST_RELEASE_API = 'https://api.github.com/repos/bc160201983/AI-Agent-Room/releases/latest';

/** The newest published release on GitHub, or undefined when there is none yet. */
export async function fetchLatestRelease(version: string): Promise<{ version: string; url: string } | undefined> {
  const response = await fetch(LATEST_RELEASE_API, {
    headers: { Accept: 'application/vnd.github+json', 'User-Agent': 'AI-Agent-Room/' + version },
    signal: AbortSignal.timeout(15_000),
  });
  if (response.status === 404) return undefined;
  if (!response.ok) throw new Error('GitHub answered ' + response.status + '.');
  const release = await response.json() as { tag_name?: string; html_url?: string };
  return release.tag_name ? { version: release.tag_name.replace(/^v/i, ''), url: release.html_url ?? RELEASES_URL } : undefined;
}
