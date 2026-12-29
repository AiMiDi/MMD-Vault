import { render, screen } from '@testing-library/react';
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
});
