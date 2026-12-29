import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { ClientDownloadModal } from './ClientDownloadModal';
import { collabApi } from '../../api/collabApi';
import { copyTextToClipboard } from '../../utils/aiRef';
import { parseRemoteConnectInput } from '../../utils/remoteConnect';

vi.mock('../../api/collabApi', async () => {
  const actual = await vi.importActual<typeof import('../../api/collabApi')>('../../api/collabApi');
  return {
    ...actual,
    collabApi: {
      ...actual.collabApi,
      getClientReleases: vi.fn(),
    },
  };
});

vi.mock('../../utils/aiRef', async () => {
  const actual = await vi.importActual<typeof import('../../utils/aiRef')>('../../utils/aiRef');
  return {
    ...actual,
    copyTextToClipboard: vi.fn(async () => true),
  };
});

const mockedCollabApi = vi.mocked(collabApi);
const mockedCopy = vi.mocked(copyTextToClipboard);

describe('ClientDownloadModal', () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it('renders prioritized local NAS files and GitHub release assets', async () => {
    mockedCollabApi.getClientReleases.mockResolvedValue({
      serverVersion: '0.2.0',
      repo: 'AiMiDi/MMD-Vault',
      githubReleasesPageUrl: 'https://github.com/AiMiDi/MMD-Vault/releases',
      recommendedDownloadUrl: '/api/v2/client-releases/local/MMD-Vault-Setup.exe',
      recommendedSource: 'local',
      localReleasesDir: '/data/vault/releases',
      localFiles: [
        {
          fileName: 'MMD-Vault-Setup.exe',
          sizeBytes: 18_500_000,
          downloadUrl: '/api/v2/client-releases/local/MMD-Vault-Setup.exe',
        },
      ],
      githubRelease: {
        tagName: 'desktop-latest',
        name: 'MMD Vault Desktop Latest',
        publishedAt: '2026-12-28T10:00:00Z',
        htmlUrl: 'https://github.com/AiMiDi/MMD-Vault/releases/tag/desktop-latest',
        assets: [
          {
            name: 'MMD-Vault-Manager_0.2.0_x64-setup.exe',
            sizeBytes: 19_000_000,
            downloadUrl: 'https://github.com/AiMiDi/MMD-Vault/releases/download/desktop-latest/setup.exe',
          },
          {
            name: 'MMD-Vault-Manager_0.2.0_x64-portable.zip',
            sizeBytes: 21_000_000,
            downloadUrl: 'https://github.com/AiMiDi/MMD-Vault/releases/download/desktop-latest/portable.zip',
          },
          {
            name: 'SHA256SUMS.txt',
            sizeBytes: 256,
            downloadUrl: 'https://github.com/AiMiDi/MMD-Vault/releases/download/desktop-latest/SHA256SUMS.txt',
          },
        ],
      },
      githubError: null,
      cachedAt: '2026-12-28T10:05:00Z',
    });

    render(<ClientDownloadModal open onClose={() => undefined} />);

    await waitFor(() => {
      expect(screen.getByTestId('local-releases-section')).toBeInTheDocument();
    });

    expect(screen.getByText('MMD-Vault-Setup.exe')).toBeInTheDocument();
    expect(screen.getByText('MMD-Vault-Manager_0.2.0_x64-setup.exe')).toBeInTheDocument();
    expect(screen.getByText('MMD-Vault-Manager_0.2.0_x64-portable.zip')).toBeInTheDocument();
    expect(screen.getByText('SHA256SUMS.txt')).toBeInTheDocument();
  });

  it('shows graceful fallback when GitHub is unreachable', async () => {
    mockedCollabApi.getClientReleases.mockResolvedValue({
      serverVersion: '0.2.0',
      repo: 'AiMiDi/MMD-Vault',
      githubReleasesPageUrl: 'https://github.com/AiMiDi/MMD-Vault/releases',
      localFiles: [],
      githubRelease: null,
      githubError: 'connect timed out',
    });

    render(<ClientDownloadModal open onClose={() => undefined} />);

    await waitFor(() => {
      expect(screen.getByTestId('github-release-fallback')).toBeInTheDocument();
    });
    expect(screen.getByText(/connect timed out/)).toBeInTheDocument();
    expect(screen.getByTestId('remote-connect-generator')).toBeInTheDocument();
  });

  it('copies a valid mmdvault://connect code containing url, token, and CF Access headers', async () => {
    mockedCollabApi.getClientReleases.mockResolvedValue({
      serverVersion: '0.2.0',
      repo: 'AiMiDi/MMD-Vault',
      githubReleasesPageUrl: 'https://github.com/AiMiDi/MMD-Vault/releases',
      localFiles: [],
      githubRelease: null,
    });

    const onNotify = vi.fn();
    render(<ClientDownloadModal open onClose={() => undefined} onNotify={onNotify} />);

    await waitFor(() => {
      expect(screen.getByTestId('connect-code-url-input')).toBeInTheDocument();
    });

    fireEvent.change(screen.getByTestId('connect-code-url-input'), {
      target: { value: 'https://nas.example.com' },
    });
    fireEvent.change(screen.getByTestId('connect-code-token-input'), {
      target: { value: 'tok_secret_abc' },
    });
    fireEvent.click(screen.getByText(/Cloudflare Access Service Token/));
    fireEvent.change(screen.getByTestId('connect-code-cf-id-input'), {
      target: { value: 'cf-id-123.access' },
    });
    fireEvent.change(screen.getByTestId('connect-code-cf-secret-input'), {
      target: { value: 'cf-sec-456' },
    });

    fireEvent.click(screen.getByTestId('copy-remote-connect-code-btn'));

    await waitFor(() => {
      expect(mockedCopy).toHaveBeenCalledTimes(1);
    });
    const copied = mockedCopy.mock.calls[0][0];
    expect(copied.startsWith('mmdvault://connect?v=1&data=')).toBe(true);
    const parsed = parseRemoteConnectInput(copied);
    expect(parsed).toEqual({
      ok: true,
      source: 'uri',
      profile: {
        url: 'https://nas.example.com',
        token: 'tok_secret_abc',
        cfAccessClientId: 'cf-id-123.access',
        cfAccessClientSecret: 'cf-sec-456',
      },
    });
    expect(onNotify).toHaveBeenCalledWith('success', expect.stringContaining('已复制'), expect.any(String));
  });
});
