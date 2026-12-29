import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { TransferStatusBar, formatEta, formatSpeed } from './TransferStatusBar';
import { collabApi } from '../api/collabApi';
import type { LiveTransferStatus } from '../types/collab';

vi.mock('../api/collabApi', async () => {
  const actual = await vi.importActual<typeof import('../api/collabApi')>('../api/collabApi');
  return {
    ...actual,
    collabApi: {
      ...actual.collabApi,
      getLiveTransferStatus: vi.fn(),
      cancelTransferTask: vi.fn(),
    },
  };
});

const mockedApi = vi.mocked(collabApi);

const ACTIVE_STATUS: LiveTransferStatus = {
  uploadBytesPerSec: 12 * 1024 * 1024,
  downloadBytesPerSec: 512 * 1024,
  activeCount: 2,
  serverTime: '2026-12-29T07:45:00Z',
  tasks: [
    {
      id: 't-push-1',
      kind: 'nas_push',
      title: '推送大凤 v5 至 NAS',
      direction: 'upload',
      status: 'running',
      stage: 'uploading',
      message: '上传去重对象块',
      progress: 0.5,
      transferredBytes: 128 * 1024 * 1024,
      totalBytes: 256 * 1024 * 1024,
      uploadBytesPerSec: 12 * 1024 * 1024,
      downloadBytesPerSec: 0,
      etaSeconds: 11,
      completedItems: 12,
      totalItems: 24,
      startedAt: '2026-12-29T07:44:40Z',
      updatedAt: '2026-12-29T07:45:00Z',
      cancellable: true,
      jobId: 'job-push-1',
    },
    {
      id: 't-sync-2',
      kind: 'mirror_sync',
      title: '边缘镜像双向同步',
      direction: 'sync',
      status: 'running',
      stage: 'pulling',
      message: '拉取元数据增量',
      progress: -1,
      transferredBytes: 0,
      totalBytes: null,
      uploadBytesPerSec: 0,
      downloadBytesPerSec: 512 * 1024,
      etaSeconds: null,
      completedItems: 3,
      totalItems: 10,
      startedAt: '2026-12-29T07:44:50Z',
      updatedAt: '2026-12-29T07:45:00Z',
      cancellable: false,
      jobId: null,
    },
  ],
};

describe('TransferStatusBar', () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it('formats speeds and ETA cleanly', () => {
    expect(formatSpeed(0)).toBe('0 B/s');
    expect(formatSpeed(420 * 1024)).toBe('420 KB/s');
    expect(formatSpeed(12.4 * 1024 * 1024)).toBe('12.4 MB/s');
    expect(formatEta(24)).toBe('剩余约 24s');
    expect(formatEta(95)).toBe('剩余约 1m 35s');
  });

  it('shows idle state when no transfers are active', async () => {
    const user = userEvent.setup();
    mockedApi.getLiveTransferStatus.mockResolvedValue({
      uploadBytesPerSec: 0,
      downloadBytesPerSec: 0,
      activeCount: 0,
      tasks: [],
      serverTime: '2026-12-29T07:45:00Z',
    });

    render(<TransferStatusBar enabled />);

    await waitFor(() => {
      expect(mockedApi.getLiveTransferStatus).toHaveBeenCalled();
    });
    expect(screen.getByTestId('transfer-upload-speed')).toHaveTextContent('0 B/s');
    expect(screen.getByTestId('transfer-download-speed')).toHaveTextContent('0 B/s');
    expect(screen.queryByTestId('transfer-active-badge')).not.toBeInTheDocument();

    await user.click(screen.getByTestId('transfer-status-pill'));
    expect(screen.getByTestId('transfer-empty-state')).toBeInTheDocument();
  });

  it('renders live speeds, active badge, progress bar, popover task details, and triggers cancel', async () => {
    const user = userEvent.setup();
    const onCancelJob = vi.fn().mockResolvedValue(undefined);
    mockedApi.getLiveTransferStatus.mockResolvedValue(ACTIVE_STATUS);

    render(<TransferStatusBar enabled onCancelJob={onCancelJob} />);

    expect(await screen.findByTestId('transfer-active-badge')).toHaveTextContent('2 任务');
    expect(screen.getByTestId('transfer-upload-speed')).toHaveTextContent('12.0 MB/s');
    expect(screen.getByTestId('transfer-download-speed')).toHaveTextContent('512 KB/s');
    expect(screen.getByTestId('transfer-pill-progress')).toHaveStyle({ width: '50%' });

    await user.click(screen.getByTestId('transfer-status-pill'));
    expect(await screen.findByTestId('transfer-popover')).toBeInTheDocument();
    expect(screen.getByText('推送大凤 v5 至 NAS')).toBeInTheDocument();
    expect(screen.getByText(/128 MB \/ 256 MB/)).toBeInTheDocument();
    expect(screen.getByText(/12 \/ 24 项/)).toBeInTheDocument();
    expect(screen.getByText(/剩余约 11s/)).toBeInTheDocument();
    expect(screen.getByText('边缘镜像双向同步')).toBeInTheDocument();

    await user.click(screen.getByTestId('transfer-cancel-t-push-1'));
    await waitFor(() => {
      expect(onCancelJob).toHaveBeenCalledWith('job-push-1');
    });
  });

  it('portals popover into document.body, stays open on inside click, and closes on outside click or Escape', async () => {
    const user = userEvent.setup();
    mockedApi.getLiveTransferStatus.mockResolvedValue(ACTIVE_STATUS);

    render(<TransferStatusBar enabled />);

    const pill = await screen.findByTestId('transfer-status-pill');
    const bar = screen.getByTestId('transfer-status-bar');
    vi.spyOn(pill, 'getBoundingClientRect').mockReturnValue({
      top: 12,
      bottom: 44,
      left: 900,
      right: 1120,
      width: 220,
      height: 32,
      x: 900,
      y: 12,
      toJSON: () => ({}),
    } as DOMRect);

    await user.click(pill);
    const popover = await screen.findByTestId('transfer-popover');

    expect(popover.parentElement).toBe(document.body);
    expect(bar.contains(popover)).toBe(false);
    expect(popover).toHaveClass('fixed', 'z-[9999]');
    expect(popover.style.top).toBe('52px');

    // Inside click keeps popover open
    await user.click(screen.getByText('实时传输与任务进度'));
    expect(screen.getByTestId('transfer-popover')).toBeInTheDocument();

    // Outside click closes popover
    await user.click(document.body);
    await waitFor(() => {
      expect(screen.queryByTestId('transfer-popover')).not.toBeInTheDocument();
    });

    // Re-open and press Escape to close
    await user.click(pill);
    expect(await screen.findByTestId('transfer-popover')).toBeInTheDocument();
    await user.keyboard('{Escape}');
    await waitFor(() => {
      expect(screen.queryByTestId('transfer-popover')).not.toBeInTheDocument();
    });
  });

  it('cancels a cancellable non-job task directly via collabApi.cancelTransferTask', async () => {
    const user = userEvent.setup();
    mockedApi.cancelTransferTask.mockResolvedValueOnce({
      ok: true,
      cancelled: true,
      taskId: 't-tool-upload-1',
    });
    mockedApi.getLiveTransferStatus.mockResolvedValue({
      uploadBytesPerSec: 1024 * 1024,
      downloadBytesPerSec: 0,
      activeCount: 1,
      serverTime: '2026-12-29T07:45:00Z',
      tasks: [
        {
          id: 't-tool-upload-1',
          kind: 'tool_upload',
          title: '压缩上传 Blender 插件包',
          direction: 'upload',
          status: 'running',
          stage: 'packing',
          message: '第 1/2 批',
          progress: 0.4,
          transferredBytes: 1024,
          totalBytes: 2560,
          uploadBytesPerSec: 1024 * 1024,
          downloadBytesPerSec: 0,
          startedAt: '2026-12-29T07:44:50Z',
          updatedAt: '2026-12-29T07:45:00Z',
          cancellable: true,
          jobId: null,
        },
      ],
    });

    render(<TransferStatusBar enabled />);

    await user.click(await screen.findByTestId('transfer-status-pill'));
    await user.click(await screen.findByTestId('transfer-cancel-t-tool-upload-1'));
    await waitFor(() => {
      expect(mockedApi.cancelTransferTask).toHaveBeenCalledWith('t-tool-upload-1');
    });
  });
});
