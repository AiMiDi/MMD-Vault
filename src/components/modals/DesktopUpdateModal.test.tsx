import { act, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { DesktopUpdateModal } from './DesktopUpdateModal';
import { collabApi } from '../../api/collabApi';
import type { DesktopUpdateCheckResult, DesktopUpdateProgress } from '../../types/collab';

vi.mock('../../api/collabApi', async () => {
  const actual = await vi.importActual<typeof import('../../api/collabApi')>('../../api/collabApi');
  return {
    ...actual,
    collabApi: {
      ...actual.collabApi,
      checkDesktopUpdate: vi.fn(),
      getDesktopUpdateStatus: vi.fn(),
      startDesktopSelfUpdate: vi.fn(),
    },
  };
});

const mockedApi = vi.mocked(collabApi);

const IDLE_PROGRESS: DesktopUpdateProgress = {
  stage: 'idle',
  message: '',
  downloadedBytes: 0,
  updatedAt: '2026-12-29T07:00:00Z',
};

const NSIS_UPDATE_INFO: DesktopUpdateCheckResult = {
  currentVersion: '0.1.0',
  currentCommit: 'dcb8ad9',
  currentCommitFull: 'dcb8ad988dda787e9bf13edffda7c75125f01eea',
  currentBuildTime: '2026-12-29T05:50:00Z',
  installMode: 'installed_nsis',
  exePath: 'C:\\Users\\demo\\AppData\\Local\\Programs\\MMD Vault Manager\\mmd-vault-manager.exe',
  canSelfUpdate: true,
  updateAvailable: true,
  latestVersion: '0.1.0',
  latestTag: 'desktop-latest',
  latestCommit: 'a1b2c3d',
  latestCommitFull: 'a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2',
  publishedAt: '2026-12-29T07:30:00Z',
  releaseNotes: '- 修复远端代理与 CF Access 拦截\n- 支持原地升级',
  releasePageUrl: 'https://github.com/AiMiDi/MMD-Vault/releases/tag/desktop-latest',
  selectedAsset: {
    name: 'MMD-Vault-Manager_0.1.0_x64-setup.exe',
    kind: 'installer_nsis',
    sizeBytes: 19_896_114,
    downloadUrl: 'https://github.com/AiMiDi/MMD-Vault/releases/download/desktop-latest/setup.exe',
    sha256: '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef',
    source: 'github',
  },
  checksumVerifiedSource: 'release-meta.json',
  sourceUsed: 'github',
  checkedAt: '2026-12-29T07:35:00Z',
};

describe('DesktopUpdateModal', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mockedApi.getDesktopUpdateStatus.mockResolvedValue(IDLE_PROGRESS);
    mockedApi.checkDesktopUpdate.mockResolvedValue(NSIS_UPDATE_INFO);
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it('renders available NSIS update, switches source, starts upgrade, and polls progress to restarting', async () => {
    const user = userEvent.setup();
    const onUpdateInfo = vi.fn();

    mockedApi.checkDesktopUpdate
      .mockResolvedValueOnce(NSIS_UPDATE_INFO)
      .mockResolvedValueOnce({
        ...NSIS_UPDATE_INFO,
        sourceUsed: 'nas',
        selectedAsset: {
          ...NSIS_UPDATE_INFO.selectedAsset!,
          source: 'nas',
        },
      });

    mockedApi.startDesktopSelfUpdate.mockResolvedValue({
      stage: 'downloading',
      message: '正在下载 MMD-Vault-Manager_0.1.0_x64-setup.exe',
      downloadedBytes: 5_000_000,
      totalBytes: 20_000_000,
      percent: 25,
      targetAssetName: 'MMD-Vault-Manager_0.1.0_x64-setup.exe',
      targetCommit: 'a1b2c3d',
      updatedAt: '2026-12-29T07:36:00Z',
    });

    render(
      <DesktopUpdateModal
        open
        onClose={() => undefined}
        onUpdateInfo={onUpdateInfo}
      />,
    );

    expect(await screen.findByTestId('desktop-update-install-mode-badge')).toHaveTextContent(
      'NSIS 安装版',
    );
    expect(screen.getByTestId('desktop-update-asset-source-badge')).toHaveTextContent('GitHub');
    expect(screen.getByText(/MMD-Vault-Manager_0\.1\.0_x64-setup\.exe/)).toBeInTheDocument();
    expect(onUpdateInfo).toHaveBeenCalledWith(NSIS_UPDATE_INFO);

    // Switch update source to NAS
    await user.selectOptions(screen.getByTestId('desktop-update-source-select'), 'nas');
    await waitFor(() => {
      expect(mockedApi.checkDesktopUpdate).toHaveBeenLastCalledWith('nas');
    });
    expect(await screen.findByTestId('desktop-update-asset-source-badge')).toHaveTextContent(
      'NAS 缓存',
    );

    // Queue next polled statuses before starting upgrade
    mockedApi.getDesktopUpdateStatus
      .mockResolvedValueOnce({
        stage: 'downloading',
        message: '下载中…',
        downloadedBytes: 15_000_000,
        totalBytes: 20_000_000,
        percent: 75,
        updatedAt: '2026-12-29T07:36:01Z',
      })
      .mockResolvedValueOnce({
        stage: 'restarting',
        message: '已启动 NSIS 静默升级脚本',
        downloadedBytes: 20_000_000,
        totalBytes: 20_000_000,
        percent: 100,
        updatedAt: '2026-12-29T07:36:02Z',
      });

    await user.click(screen.getByTestId('desktop-update-start-btn'));
    await waitFor(() => {
      expect(mockedApi.startDesktopSelfUpdate).toHaveBeenCalledWith({
        preferSource: 'nas',
        allowSameVersionReinstall: false,
      });
    });

    expect(await screen.findByTestId('desktop-update-stage-label')).toHaveTextContent(
      '正在下载安装包',
    );
    expect(screen.getByText('25%')).toBeInTheDocument();

    // Wait for polling ticks (350ms interval)
    await act(async () => {
      await new Promise((r) => window.setTimeout(r, 420));
    });
    expect(screen.getByText('75%')).toBeInTheDocument();

    await act(async () => {
      await new Promise((r) => window.setTimeout(r, 420));
    });
    expect(screen.getByTestId('desktop-update-stage-label')).toHaveTextContent(
      '升级程序已接管，即将自动关闭并重启…',
    );
  });

  it('renders portable mode badge and reinstall button when already up to date', async () => {
    mockedApi.checkDesktopUpdate.mockResolvedValueOnce({
      ...NSIS_UPDATE_INFO,
      installMode: 'portable',
      updateAvailable: false,
      selectedAsset: {
        ...NSIS_UPDATE_INFO.selectedAsset!,
        name: 'MMD-Vault-Manager_0.1.0_x64-portable.zip',
        kind: 'portable_zip',
      },
    });

    render(<DesktopUpdateModal open onClose={() => undefined} />);

    expect(await screen.findByTestId('desktop-update-install-mode-badge')).toHaveTextContent(
      '便携版',
    );
    expect(screen.getByTestId('desktop-update-start-btn')).toBeDisabled();
    expect(screen.getByTestId('desktop-update-reinstall-btn')).toBeEnabled();
  });

  it('disables self-update and shows amber explanation in dev build mode', async () => {
    mockedApi.checkDesktopUpdate.mockResolvedValueOnce({
      ...NSIS_UPDATE_INFO,
      installMode: 'dev',
      canSelfUpdate: false,
      cannotUpdateReason: '当前为开发调试构建，禁止原地覆盖 target/debug',
    });

    render(<DesktopUpdateModal open onClose={() => undefined} />);

    expect(await screen.findByTestId('desktop-update-install-mode-badge')).toHaveTextContent(
      '开发调试版',
    );
    expect(screen.getByTestId('desktop-update-cannot-update')).toHaveTextContent(
      '当前为开发调试构建，禁止原地覆盖 target/debug',
    );
    expect(screen.getByTestId('desktop-update-start-btn')).toBeDisabled();
  });

  it('shows failure state instead of up-to-date label when remote update check fails', async () => {
    mockedApi.checkDesktopUpdate.mockResolvedValueOnce({
      ...NSIS_UPDATE_INFO,
      updateAvailable: false,
      selectedAsset: null,
      latestVersion: null,
      latestTag: null,
      latestCommit: null,
      latestCommitFull: null,
      publishedAt: null,
      releaseNotes: null,
      checksumVerifiedSource: null,
      error: 'GitHub 检查失败: GitHub API 返回 HTTP 403',
    });

    render(<DesktopUpdateModal open onClose={() => undefined} />);

    expect(await screen.findByTestId('desktop-update-error')).toHaveTextContent(
      'GitHub 检查失败: GitHub API 返回 HTTP 403',
    );
    expect(screen.getByTestId('desktop-update-status-label')).toHaveTextContent(
      '检查更新失败（无法获取远端版本）',
    );
    expect(screen.getByTestId('desktop-update-failure-hint')).toHaveTextContent(
      '请稍后重试，或点击左下角「前往 GitHub Releases 手动下载」',
    );
    expect(screen.queryByText('当前已是最新版本')).not.toBeInTheDocument();
    expect(screen.getByTestId('desktop-update-start-btn')).toBeDisabled();
  });
});
