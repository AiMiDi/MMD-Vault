import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { SettingsModal } from './SettingsModal';
import { collabApi, runBrowserDirectSpeedtest } from '../../api/collabApi';
import type { AppSettings, VaultStats } from '../../types/models';

const EMPTY_STATS: VaultStats = {
  totalCharacters: 1,
  totalVariants: 1,
  totalVersions: 2,
  totalBlobs: 4,
  totalLogicalBytes: 1024,
  totalStoredBytes: 512,
  savedBytes: 512,
  dedupRatio: 0.5,
};

const NAS_SETTINGS: AppSettings = {
  workspaceRoot: '/data/models',
  vaultRoot: '/data/vault',
  blenderPath: '',
  pmxEditorPath: '',
  mdPath: '',
  pythonPath: '',
  autoSafetyBackup: true,
  autoGenerateThumbnails: true,
  remoteVaultUrl: '',
  remoteApiToken: '',
  autoPushToNas: false,
  extra: {},
};

describe('SettingsModal remote NAS escape hatch & speedtest regressions', () => {
  afterEach(() => {
    delete (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
    vi.restoreAllMocks();
  });

  it('keeps remote NAS section visible and pre-populated from localRemoteConfigOverride when isNasServer && allowRemoteSaveWhenNasMode', () => {
    render(
      <SettingsModal
        open
        onClose={() => undefined}
        settings={NAS_SETTINGS}
        stats={EMPTY_STATS}
        saving={false}
        verifying={false}
        verifyResult={null}
        testingNas={false}
        nasTestResult={null}
        isNasServer
        allowRemoteSaveWhenNasMode
        localRemoteConfigOverride={{
          url: 'https://nas.example.com',
          token: 'tok-local-123',
          cfAccessClientId: 'cf-id.access',
          cfAccessClientSecret: 'cf-secret',
        }}
        onSave={async () => undefined}
        onVerifyVault={async () => undefined}
        onTestNas={async () => undefined}
        onSaveRemoteDirect={async () => undefined}
      />,
    );

    expect(screen.getByTestId('settings-desktop-nas-mode-notice')).toBeInTheDocument();
    expect(screen.queryByTestId('settings-nas-server-notice')).not.toBeInTheDocument();
    expect(screen.getByTestId('settings-import-connect-input')).toBeInTheDocument();
    expect(screen.getByDisplayValue('https://nas.example.com')).toBeInTheDocument();
    expect(screen.getByTestId('settings-cf-id-input')).toHaveValue('cf-id.access');
    expect(screen.getByTestId('settings-speedtest-btn')).toBeEnabled();
    expect(screen.getByTestId('settings-save-remote-direct-btn')).toBeInTheDocument();
  });

  it('invokes Tauri IPC run_nas_speedtest_v2 instead of HTTP fetch when in Tauri runtime', async () => {
    const invokeMock = vi.fn().mockResolvedValue({
      ok: true,
      remoteUrl: 'https://nas.example.com',
      probeCount: 5,
      failedProbes: 0,
      minMs: 3.1,
      avgMs: 4.5,
      maxMs: 6.2,
      jitterMs: 0.9,
      samplesMs: [3.1, 4.0, 4.5, 4.7, 6.2],
      bandwidthSupported: true,
      download: { bytes: 4194304, elapsedMs: 50, mbps: 671.09, mbytesPerSec: 80.0 },
      upload: { bytes: 2097152, elapsedMs: 40, mbps: 419.43, mbytesPerSec: 50.0 },
      networkTier: 'good',
      recommendedUploadMode: 'placeholder_first',
    });
    const fetchSpy = vi.spyOn(globalThis, 'fetch');

    window.__TAURI_INTERNALS__ = { invoke: invokeMock };

    const res = await collabApi.runNasSpeedtest({
      remoteUrl: 'https://nas.example.com',
      apiToken: 'tok-abc',
      cfAccessClientId: 'id-1',
      cfAccessClientSecret: 'sec-1',
    });

    expect(invokeMock).toHaveBeenCalledWith('run_nas_speedtest_v2', {
      request: {
        remoteUrl: 'https://nas.example.com',
        apiToken: 'tok-abc',
        cfAccessClientId: 'id-1',
        cfAccessClientSecret: 'sec-1',
      },
    });
    expect(fetchSpy).not.toHaveBeenCalled();
    expect(res.ok).toBe(true);
    expect(res.networkTier).toBe('good');
    expect(res.downloadMbytesPerSec).toBe(80);
    expect(res.uploadMbytesPerSec).toBe(50);
  });

  it('returns ok:false with auth error on HTTP 401 during browser-direct speedtest', async () => {
    vi.spyOn(globalThis, 'fetch').mockResolvedValue(
      new Response('unauthorized', { status: 401 }),
    );

    const res = await runBrowserDirectSpeedtest({
      baseUrl: 'https://nas.example.com',
      probeCount: 2,
    });

    expect(res.ok).toBe(false);
    expect(res.error).toContain('401');
  });

  it('strips local-only remote NAS and CF Access fields on main NAS save when isNasServer && allowRemoteSaveWhenNasMode', async () => {
    const user = userEvent.setup();
    const onSave = vi.fn().mockResolvedValue(undefined);

    render(
      <SettingsModal
        open
        onClose={() => undefined}
        settings={{ ...NAS_SETTINGS, extra: { preferredUploadMode: 'direct' } }}
        stats={EMPTY_STATS}
        saving={false}
        verifying={false}
        verifyResult={null}
        testingNas={false}
        nasTestResult={null}
        isNasServer
        allowRemoteSaveWhenNasMode
        localRemoteConfigOverride={{
          url: 'https://nas.example.com',
          token: 'tok-local-123',
          cfAccessClientId: 'cf-id.access',
          cfAccessClientSecret: 'cf-secret',
        }}
        onSave={onSave}
        onVerifyVault={async () => undefined}
        onTestNas={async () => undefined}
        onSaveRemoteDirect={async () => undefined}
      />,
    );

    await user.click(screen.getByRole('button', { name: '保存设置' }));
    await waitFor(() => {
      expect(onSave).toHaveBeenCalledTimes(1);
    });
    const payload = onSave.mock.calls[0][0] as AppSettings;
    expect(payload.remoteVaultUrl).toBe('');
    expect(payload.remoteApiToken).toBe('');
    expect(payload.extra?.cfAccessClientId).toBeUndefined();
    expect(payload.extra?.cfAccessClientSecret).toBeUndefined();
    expect(payload.extra?.preferredUploadMode).toBe('direct');
  });

  it('keeps inputs editable and saves/reconnects locally when desktop NAS mode is offline, without resetting edits on re-render', async () => {
    const user = userEvent.setup();
    const onSave = vi.fn().mockResolvedValue(undefined);
    const onSaveRemoteDirect = vi.fn().mockResolvedValue(undefined);
    const onSaveRemoteAndReconnect = vi.fn().mockResolvedValue(undefined);

    const { rerender } = render(
      <SettingsModal
        open
        onClose={() => undefined}
        settings={NAS_SETTINGS}
        stats={EMPTY_STATS}
        saving={false}
        verifying={false}
        verifyResult={null}
        testingNas={false}
        nasTestResult={null}
        offlineMode
        settingsLoaded={false}
        isNasServer
        allowRemoteSaveWhenNasMode
        localRemoteConfigOverride={{
          url: 'https://old-nas.example.com',
          token: 'old-tok',
          cfAccessClientId: 'old-id',
          cfAccessClientSecret: 'old-sec',
        }}
        onSave={onSave}
        onVerifyVault={async () => undefined}
        onTestNas={async () => undefined}
        onSaveRemoteDirect={onSaveRemoteDirect}
        onSaveRemoteAndReconnect={onSaveRemoteAndReconnect}
      />,
    );

    const urlInput = screen.getByDisplayValue('https://old-nas.example.com');
    expect(urlInput).toBeEnabled();
    await user.clear(urlInput);
    await user.type(urlInput, 'https://fixed-nas.example.com');

    // Simulate parent re-render with new localRemoteConfigOverride object ref
    rerender(
      <SettingsModal
        open
        onClose={() => undefined}
        settings={{ ...NAS_SETTINGS }}
        stats={EMPTY_STATS}
        saving={false}
        verifying={false}
        verifyResult={null}
        testingNas={false}
        nasTestResult={null}
        offlineMode
        settingsLoaded={false}
        isNasServer
        allowRemoteSaveWhenNasMode
        localRemoteConfigOverride={{
          url: 'https://old-nas.example.com',
          token: 'old-tok',
          cfAccessClientId: 'old-id',
          cfAccessClientSecret: 'old-sec',
        }}
        onSave={onSave}
        onVerifyVault={async () => undefined}
        onTestNas={async () => undefined}
        onSaveRemoteDirect={onSaveRemoteDirect}
        onSaveRemoteAndReconnect={onSaveRemoteAndReconnect}
      />,
    );

    // User's edit must survive re-render
    expect(urlInput).toHaveValue('https://fixed-nas.example.com');

    // Primary save button falls back to local onSaveRemoteDirect (never blocked/failing against offline NAS)
    expect(screen.getByTestId('settings-offline-warning')).toHaveTextContent(
      '仍可直接修改并保存本机远端连接配置',
    );
    expect(screen.getByDisplayValue('/data/vault')).toHaveAttribute('readonly');
    expect(screen.getByDisplayValue('/data/models')).toHaveAttribute('readonly');
    expect(screen.getByTestId('settings-nas-paths-readonly-note')).toBeInTheDocument();

    const saveBtn = screen.getByRole('button', { name: '保存设置' });
    expect(saveBtn).toBeEnabled();
    await user.click(saveBtn);
    await waitFor(() => {
      expect(onSaveRemoteDirect).toHaveBeenCalledWith({
        remoteVaultUrl: 'https://fixed-nas.example.com',
        remoteApiToken: 'old-tok',
        cfAccessClientId: 'old-id',
        cfAccessClientSecret: 'old-sec',
      });
    });
    expect(onSave).not.toHaveBeenCalled();

    // "保存并重新连接 NAS" button invokes onSaveRemoteAndReconnect
    await user.click(screen.getByTestId('settings-save-and-reconnect-btn'));
    await waitFor(() => {
      expect(onSaveRemoteAndReconnect).toHaveBeenCalledWith({
        remoteVaultUrl: 'https://fixed-nas.example.com',
        remoteApiToken: 'old-tok',
        cfAccessClientId: 'old-id',
        cfAccessClientSecret: 'old-sec',
      });
    });
  });

  it('hydrates async settings updates while unedited, then preserves edits once user types', async () => {
    const user = userEvent.setup();
    const initial: AppSettings = {
      ...NAS_SETTINGS,
      workspaceRoot: 'D:\\OldWork',
      vaultRoot: 'D:\\OldVault',
      blenderPath: 'C:\\Old\\blender.exe',
    };
    const refreshed: AppSettings = {
      ...initial,
      workspaceRoot: 'E:\\FreshWork',
      vaultRoot: 'E:\\FreshVault',
      blenderPath: 'C:\\Fresh\\blender.exe',
    };
    const laterPropUpdate: AppSettings = {
      ...refreshed,
      blenderPath: 'C:\\StaleOverwrite\\blender.exe',
    };

    const { rerender } = render(
      <SettingsModal
        open
        onClose={() => undefined}
        settings={initial}
        stats={EMPTY_STATS}
        saving={false}
        verifying={false}
        verifyResult={null}
        testingNas={false}
        nasTestResult={null}
        settingsLoaded={false}
        loadingSettings
        onSave={async () => undefined}
        onVerifyVault={async () => undefined}
        onTestNas={async () => undefined}
      />,
    );

    expect(screen.getByDisplayValue('D:\\OldVault')).toBeInTheDocument();

    // Async getSettings() resolves while modal is open and user has NOT edited anything
    rerender(
      <SettingsModal
        open
        onClose={() => undefined}
        settings={refreshed}
        stats={EMPTY_STATS}
        saving={false}
        verifying={false}
        verifyResult={null}
        testingNas={false}
        nasTestResult={null}
        settingsLoaded
        loadingSettings={false}
        onSave={async () => undefined}
        onVerifyVault={async () => undefined}
        onTestNas={async () => undefined}
      />,
    );

    expect(screen.getByDisplayValue('E:\\FreshVault')).toBeInTheDocument();
    expect(screen.getByDisplayValue('E:\\FreshWork')).toBeInTheDocument();

    // Now user edits blenderPath; subsequent parent re-renders must NOT clobber it
    const blenderInput = screen.getByDisplayValue('C:\\Fresh\\blender.exe');
    await user.clear(blenderInput);
    await user.type(blenderInput, 'D:\\User\\blender.exe');

    rerender(
      <SettingsModal
        open
        onClose={() => undefined}
        settings={laterPropUpdate}
        stats={EMPTY_STATS}
        saving={false}
        verifying={false}
        verifyResult={null}
        testingNas={false}
        nasTestResult={null}
        settingsLoaded
        loadingSettings={false}
        onSave={async () => undefined}
        onVerifyVault={async () => undefined}
        onTestNas={async () => undefined}
      />,
    );

    expect(blenderInput).toHaveValue('D:\\User\\blender.exe');
  });

  it('persists edited remote connection fields locally when clicking main Save in online desktop NAS mode without leaking them to NAS', async () => {
    const user = userEvent.setup();
    const onSave = vi.fn().mockResolvedValue(undefined);
    const onSaveRemoteDirect = vi.fn().mockResolvedValue(undefined);

    render(
      <SettingsModal
        open
        onClose={() => undefined}
        settings={NAS_SETTINGS}
        stats={EMPTY_STATS}
        saving={false}
        verifying={false}
        verifyResult={null}
        testingNas={false}
        nasTestResult={null}
        settingsLoaded
        isNasServer
        allowRemoteSaveWhenNasMode
        localRemoteConfigOverride={{
          url: 'https://nas.example.com',
          token: 'tok-old',
          cfAccessClientId: 'cf-old',
          cfAccessClientSecret: 'sec-old',
        }}
        onSave={onSave}
        onVerifyVault={async () => undefined}
        onTestNas={async () => undefined}
        onSaveRemoteDirect={onSaveRemoteDirect}
      />,
    );

    const urlInput = screen.getByDisplayValue('https://nas.example.com');
    await user.clear(urlInput);
    await user.type(urlInput, 'https://nas-v2.example.com');

    await user.click(screen.getByRole('button', { name: '保存设置' }));
    await waitFor(() => {
      expect(onSaveRemoteDirect).toHaveBeenCalledWith({
        remoteVaultUrl: 'https://nas-v2.example.com',
        remoteApiToken: 'tok-old',
        cfAccessClientId: 'cf-old',
        cfAccessClientSecret: 'sec-old',
      });
      expect(onSave).toHaveBeenCalledTimes(1);
    });

    const nasPayload = onSave.mock.calls[0][0] as AppSettings;
    expect(nasPayload.remoteVaultUrl).toBe('');
    expect(nasPayload.remoteApiToken).toBe('');
    expect(nasPayload.extra?.cfAccessClientId).toBeUndefined();
    expect(nasPayload.extra?.cfAccessClientSecret).toBeUndefined();
  });

  it('renders clean Docker server read-only storage box and hides Windows software inputs when isNasServer && !allowRemoteSaveWhenNasMode', () => {
    render(
      <SettingsModal
        open
        onClose={() => undefined}
        settings={NAS_SETTINGS}
        stats={EMPTY_STATS}
        saving={false}
        verifying={false}
        verifyResult={null}
        testingNas={false}
        nasTestResult={null}
        isNasServer
        allowRemoteSaveWhenNasMode={false}
        onSave={async () => undefined}
        onVerifyVault={async () => undefined}
        onTestNas={async () => undefined}
      />,
    );

    const serverDirs = screen.getByTestId('settings-docker-server-dirs');
    expect(serverDirs).toHaveTextContent('/data/vault');
    expect(serverDirs).toHaveTextContent('/data/models');
    expect(screen.getByTestId('settings-nas-server-notice')).toBeInTheDocument();
    expect(screen.getByTestId('settings-docker-software-note')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '校验仓库完整性' })).toBeInTheDocument();
    expect(screen.getByText('默认开启恢复前自动备份快照')).toBeInTheDocument();

    // Windows desktop inputs & hints must be hidden in Docker server Web UI
    expect(screen.queryByText(/Z:\\model-vault/)).not.toBeInTheDocument();
    expect(screen.queryByText(/Blender 可执行文件/)).not.toBeInTheDocument();
    expect(screen.queryByText(/PmxEditor 可执行文件/)).not.toBeInTheDocument();
    expect(screen.queryByText(/Marvelous Designer 可执行文件/)).not.toBeInTheDocument();
    expect(screen.queryByTestId('settings-import-connect-input')).not.toBeInTheDocument();
  });

  it('keeps desktop directory and external 3D software inputs visible and editable when isNasServer is false', () => {
    render(
      <SettingsModal
        open
        onClose={() => undefined}
        settings={{
          ...NAS_SETTINGS,
          workspaceRoot: 'F:\\blender',
          vaultRoot: 'F:\\blender\\.model-vault',
          blenderPath: 'C:\\Blender\\blender.exe',
          pmxEditorPath: 'F:\\blender\\PmxEditor\\PmxEditor_x64.exe',
          mdPath: 'C:\\MD\\MarvelousDesigner.exe',
        }}
        stats={EMPTY_STATS}
        saving={false}
        verifying={false}
        verifyResult={null}
        testingNas={false}
        nasTestResult={null}
        isNasServer={false}
        onSave={async () => undefined}
        onVerifyVault={async () => undefined}
        onTestNas={async () => undefined}
      />,
    );

    expect(screen.queryByTestId('settings-docker-server-dirs')).not.toBeInTheDocument();
    expect(screen.queryByTestId('settings-docker-software-note')).not.toBeInTheDocument();
    expect(screen.getByDisplayValue('F:\\blender')).toBeEnabled();
    expect(screen.getByDisplayValue('F:\\blender\\.model-vault')).toBeEnabled();
    expect(screen.getByText(/Z:\\model-vault/)).toBeInTheDocument();
    expect(screen.getByDisplayValue('C:\\Blender\\blender.exe')).toBeEnabled();
    expect(screen.getByDisplayValue('F:\\blender\\PmxEditor\\PmxEditor_x64.exe')).toBeEnabled();
    expect(screen.getByDisplayValue('C:\\MD\\MarvelousDesigner.exe')).toBeEnabled();
  });

  it('saves locally via onSaveRemoteDirect and never calls remote NAS onSave in Desktop NAS AuthGate state', async () => {
    const user = userEvent.setup();
    const onSave = vi.fn().mockResolvedValue(undefined);
    const onSaveRemoteDirect = vi.fn().mockResolvedValue(undefined);

    render(
      <SettingsModal
        open
        onClose={() => undefined}
        settings={NAS_SETTINGS}
        stats={EMPTY_STATS}
        saving={false}
        verifying={false}
        verifyResult={null}
        testingNas={false}
        nasTestResult={null}
        offlineMode={false}
        settingsLoaded={false}
        loadError="远端 NAS 尚未登录，当前仅保存本机连接配置"
        isNasServer
        allowRemoteSaveWhenNasMode
        localRemoteConfigOverride={{
          url: 'https://nas-authgate.example.com',
          token: 'tok-gate',
          cfAccessClientId: 'cf-gate-id',
          cfAccessClientSecret: 'cf-gate-sec',
        }}
        onSave={onSave}
        onVerifyVault={async () => undefined}
        onTestNas={async () => undefined}
        onSaveRemoteDirect={onSaveRemoteDirect}
      />,
    );

    const urlInput = screen.getByDisplayValue('https://nas-authgate.example.com');
    await user.clear(urlInput);
    await user.type(urlInput, 'https://nas-authgate-fixed.example.com');

    await user.click(screen.getByRole('button', { name: '保存设置' }));
    await waitFor(() => {
      expect(onSaveRemoteDirect).toHaveBeenCalledWith({
        remoteVaultUrl: 'https://nas-authgate-fixed.example.com',
        remoteApiToken: 'tok-gate',
        cfAccessClientId: 'cf-gate-id',
        cfAccessClientSecret: 'cf-gate-sec',
      });
    });
    expect(onSave).not.toHaveBeenCalled();
  });

  it('allows saving on local Desktop Tauri even when offlineMode is true', async () => {
    const user = userEvent.setup();
    const onSave = vi.fn().mockResolvedValue(undefined);
    window.__TAURI_INTERNALS__ = { invoke: vi.fn().mockResolvedValue({}) };

    try {
      render(
        <SettingsModal
          open
          onClose={() => undefined}
          settings={{
            ...NAS_SETTINGS,
            workspaceRoot: 'F:\\blender',
            vaultRoot: 'F:\\blender\\.model-vault',
          }}
          stats={EMPTY_STATS}
          saving={false}
          verifying={false}
          verifyResult={null}
          testingNas={false}
          nasTestResult={null}
          offlineMode
          settingsLoaded={false}
          isNasServer={false}
          onSave={onSave}
          onVerifyVault={async () => undefined}
          onTestNas={async () => undefined}
        />,
      );

      expect(screen.getByTestId('settings-offline-warning')).toHaveTextContent(
        '仍可通过桌面端 IPC 直接修改并保存本机配置',
      );
      const saveBtn = screen.getByRole('button', { name: '保存设置' });
      expect(saveBtn).toBeEnabled();
      await user.click(saveBtn);
      await waitFor(() => {
        expect(onSave).toHaveBeenCalledTimes(1);
      });
    } finally {
      delete (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
    }
  });
});
