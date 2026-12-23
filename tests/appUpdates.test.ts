import { describe, expect, it } from 'vitest';
import { AppUpdates, type AppUpdateDeps } from '../electron/services/appUpdates';
import { isNewer, RELEASES_URL } from '../shared/appUpdates';
import { createDefaultSettings } from '../shared/pricing';
import type { StreamEvent } from '../shared/types';

function fakeInstaller(latest: string, fail?: { check?: string; download?: string }) {
  const listeners: Record<string, (value: never) => void> = {};
  const installer = {
    autoDownload: true,
    autoInstallOnAppQuit: true,
    checks: 0,
    downloads: 0,
    installs: [] as Array<[boolean | undefined, boolean | undefined]>,
    on(event: string, listener: (value: never) => void) { listeners[event] = listener; return installer; },
    async checkForUpdates() {
      installer.checks++;
      if (fail?.check) throw new Error(fail.check + '\n    at stack line');
      return { isUpdateAvailable: isNewer(latest, '1.0.0'), updateInfo: { version: latest } };
    },
    async downloadUpdate() {
      installer.downloads++;
      (listeners['download-progress'] as (p: { percent: number }) => void)({ percent: 42.7 });
      if (fail?.download) throw new Error(fail.download);
      return [];
    },
    quitAndInstall(isSilent?: boolean, isForceRunAfter?: boolean) { installer.installs.push([isSilent, isForceRunAfter]); },
  };
  return installer;
}

function setup(fields: Partial<AppUpdateDeps> = {}) {
  const events: StreamEvent[] = [];
  const notices: string[] = [];
  const opened: string[] = [];
  const settings = createDefaultSettings();
  const updates = new AppUpdates({
    version: '1.0.0', packaged: true,
    latestRelease: async () => undefined,
    settings: () => settings,
    emit: event => events.push(event),
    notify: (title, body) => notices.push(title + ' | ' + body),
    openExternal: url => opened.push(url),
    ...fields,
  });
  return { updates, events, notices, opened, settings };
}

describe('isNewer', () => {
  it('compares versions by number, not by text', () => {
    expect(isNewer('1.10.0', '1.9.3')).toBe(true);
    expect(isNewer('v1.0.1', '1.0.0')).toBe(true);
    expect(isNewer('1.0.0', '1.0.0')).toBe(false);
    expect(isNewer('0.9.9', '1.0.0')).toBe(false);
    expect(isNewer('2.0', '1.9.9')).toBe(true);
  });

  it('puts a pre-release before its release', () => {
    expect(isNewer('1.1.0-beta.2', '1.0.0')).toBe(true);
    expect(isNewer('1.1.0-beta.2', '1.1.0')).toBe(false);
    expect(isNewer('1.1.0', '1.1.0-beta.2')).toBe(true);
    expect(isNewer('1.1.0-beta.10', '1.1.0-beta.2')).toBe(true);
  });
});

describe('AppUpdates', () => {
  it('stays off in a copy run from source', async () => {
    const installer = fakeInstaller('1.1.0');
    const { updates } = setup({ packaged: false, installer: () => installer });
    expect(updates.get()).toEqual({ current: '1.0.0', status: 'off', installs: false });
    expect(await updates.check()).toMatchObject({ status: 'off' });
    expect(installer.checks).toBe(0);
  });

  it('only downloads and installs when you choose to', async () => {
    const installer = fakeInstaller('1.1.0');
    const { updates, notices, events } = setup({ installer: () => installer, silentInstall: true });
    expect([installer.autoDownload, installer.autoInstallOnAppQuit]).toEqual([false, false]);

    expect(await updates.check()).toMatchObject({ status: 'available', latest: '1.1.0', installs: true, url: RELEASES_URL + '/tag/v1.1.0' });
    expect(notices).toEqual(['AI Agent Room 1.1.0 is available | You have 1.0.0. Open Settings → General to update. Nothing changes until you choose Update.']);
    expect(installer.downloads).toBe(0);

    // Checking again doesn't announce the same version twice.
    await updates.check();
    expect(notices).toHaveLength(1);

    expect(await updates.download()).toMatchObject({ status: 'ready', percent: 100 });
    expect(events.some(e => e.type === 'app_update' && e.update.status === 'downloading' && e.update.percent === 42)).toBe(true);
    expect(notices[1]).toBe('AI Agent Room 1.1.0 is ready to install | Save your work, then choose Restart to update in Settings → General.');
    expect(installer.installs).toEqual([]);

    // A check while the update waits doesn't undo it.
    expect(await updates.check()).toMatchObject({ status: 'ready' });
    expect(updates.install()).toBe(true);
    expect(installer.installs).toEqual([[true, true]]);
  });

  it('says when the app is up to date', async () => {
    const installer = fakeInstaller('1.0.0');
    const { updates, notices } = setup({ installer: () => installer });
    expect(await updates.check()).toMatchObject({ status: 'current', latest: undefined });
    expect(notices).toEqual([]);
    expect(await updates.download()).toMatchObject({ status: 'current' });
    expect(updates.install()).toBe(false);
  });

  it('opens the release page where the app cannot install the update itself', async () => {
    const { updates, opened, notices } = setup({
      installer: () => undefined,
      latestRelease: async () => ({ version: '1.2.0', url: RELEASES_URL + '/tag/v1.2.0' }),
    });
    expect(await updates.check()).toMatchObject({ status: 'available', latest: '1.2.0', installs: false });
    expect(notices).toHaveLength(1);
    expect(await updates.download()).toMatchObject({ status: 'available' });
    expect(opened).toEqual([RELEASES_URL + '/tag/v1.2.0']);
    expect(updates.install()).toBe(false);
  });

  it('treats no published release as up to date', async () => {
    const { updates } = setup({ installer: () => undefined });
    expect(await updates.check()).toMatchObject({ status: 'current' });
  });

  it('reports a failed check or download in one line, and can try again', async () => {
    const offline = setup({ installer: () => fakeInstaller('1.1.0', { check: 'net::ERR_INTERNET_DISCONNECTED' }) });
    expect(await offline.updates.check()).toMatchObject({ status: 'failed', error: 'Could not check for updates: net::ERR_INTERNET_DISCONNECTED' });

    const installer = fakeInstaller('1.1.0', { download: 'Cannot find latest.yml' });
    const broken = setup({ installer: () => installer });
    await broken.updates.check();
    expect(await broken.updates.download()).toMatchObject({ status: 'failed', latest: '1.1.0',
      error: 'The update could not be downloaded: Cannot find latest.yml You can download it from the release page instead.' });
    broken.updates.openReleasePage();
    expect(broken.opened).toEqual([RELEASES_URL + '/tag/v1.1.0']);
    await broken.updates.download();
    expect(installer.downloads).toBe(2);
  });

  it('shares one check between callers', async () => {
    const installer = fakeInstaller('1.1.0');
    const { updates } = setup({ installer: () => installer });
    await Promise.all([updates.check(), updates.check()]);
    expect(installer.checks).toBe(1);
  });

  it('checks on its own only when the setting allows it', async () => {
    const installer = fakeInstaller('1.1.0');
    const { updates, settings } = setup({ installer: () => installer });
    settings.appUpdateChecks = false;
    const timers: Array<() => void> = [];
    const original = globalThis.setTimeout;
    globalThis.setTimeout = ((callback: () => void) => { timers.push(callback); return 0; }) as unknown as typeof setTimeout;
    try { updates.start(); } finally { globalThis.setTimeout = original; updates.stop(); }
    timers.forEach(run => run());
    await new Promise(resolve => original(resolve, 0));
    expect(installer.checks).toBe(0);
  });
});
