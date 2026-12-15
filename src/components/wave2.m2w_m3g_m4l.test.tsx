import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import {
  buildDemoCompatibilityPreview,
  buildDemoStorageStats,
  buildDemoWorkspaceStatus,
} from '../data/demoData';
import type { WorkspaceActionPlanResponse } from '../types/models';
import { StorageStatsView } from './StorageStatsView';
import { WorkspacePanel } from './WorkspacePanel';
import { CompatibilityModal } from './modals/CompatibilityModal';
import { ReleaseSpaceModal } from './modals/ReleaseSpaceModal';

describe('Wave 2: M2W Workspace, M3G Storage Stats & M4L Compatibility UI', () => {
  it('1. supports partial commit selection while keeping unselected files on baseline', async () => {
    const user = userEvent.setup();
    const demoStatus = buildDemoWorkspaceStatus();
    const onSubmitChanges = vi.fn().mockResolvedValue(undefined);

    render(
      <WorkspacePanel
        status={demoStatus}
        loading={false}
        refreshing={false}
        workspaceWrite={true}
        onRefresh={vi.fn()}
        onRequestPlan={vi.fn()}
        onApplyPlan={vi.fn()}
        onSubmitChanges={onSubmitChanges}
        onCreateShelf={vi.fn()}
        onApplyShelf={vi.fn()}
      />,
    );

    // Baseline preservation callout must be visible
    expect(screen.getByText(/未勾选的文件将继续沿用基线版本/)).toBeInTheDocument();

    // Uncheck the .blend file so ONLY the .pmx and new texture are committed
    const blendCheckbox = screen.getByLabelText(/安克雷奇_睡衣版_main\.blend/);
    expect(blendCheckbox).toBeChecked();
    await user.click(blendCheckbox);
    expect(blendCheckbox).not.toBeChecked();

    await user.type(
      screen.getByPlaceholderText(/输入本次提交说明/),
      '仅提交 PMX 与高光贴图，保留原 BL',
    );
    await user.click(screen.getByRole('button', { name: /提交所选修改/ }));

    expect(onSubmitChanges).toHaveBeenCalledTimes(1);
    expect(onSubmitChanges).toHaveBeenCalledWith(
      expect.objectContaining({
        copyId: 'copy-shirt-managed',
        branchName: '实验/发片优化',
        message: '仅提交 PMX 与高光贴图，保留原 BL',
        selectedPaths: ['安克雷奇_睡衣版.pmx', 'tex/hair_highlight_v2.png'],
      }),
    );
  });

  it('2. surfaces offline outbox pending & conflict queue items cleanly', () => {
    const demoStatus = buildDemoWorkspaceStatus();
    demoStatus.nasReachable = false;
    demoStatus.outbox.push({
      id: 'outbox-conflict',
      copyId: 'copy-shirt-managed',
      assetId: 'var-anch-pajama',
      assetName: '安克雷奇_睡衣版',
      commitId: 'local-c-092',
      branchName: 'main',
      status: 'conflict',
      errorCode: 'HEAD_MOVED',
      errorMessage: '远端分支已推进，请先处理冲突',
      attempts: 2,
      createdAt: '2026-12-16T01:00:00Z',
      updatedAt: '2026-12-16T01:05:00Z',
    });

    render(
      <WorkspacePanel
        status={demoStatus}
        loading={false}
        refreshing={false}
        workspaceWrite={true}
        onRefresh={vi.fn()}
        onRequestPlan={vi.fn()}
        onApplyPlan={vi.fn()}
        onSubmitChanges={vi.fn()}
        onCreateShelf={vi.fn()}
        onApplyShelf={vi.fn()}
      />,
    );

    const outboxList = screen.getByTestId('workspace-outbox-list');
    expect(outboxList).toHaveTextContent('本地已存 · 离线待推');
    expect(outboxList).toHaveTextContent('冲突暂停 (HEAD_MOVED)');
    expect(outboxList).toHaveTextContent('远端分支已推进');
  });

  it('3. enforces Release Space safety gating for unmanaged, modified/offline, and verified managed copies', async () => {
    const user = userEvent.setup();
    const demoStatus = buildDemoWorkspaceStatus();
    const unmanagedCopy = demoStatus.copies[2]; // managed: false
    const cleanManagedCopy = demoStatus.copies[1]; // managed: true, synced

    // Case A: managed=false (read-only bound original dir) must be blocked
    const blockedPlan: WorkspaceActionPlanResponse = {
      planId: 'plan-unmanaged',
      copyId: unmanagedCopy.id,
      action: 'release',
      managed: false,
      nasReachable: true,
      nasCommitVerified: false,
      canExecute: false,
      eligibleFiles: 0,
      skippedFiles: 1,
      netBytesToFree: 0,
      estimatedDownloadBytes: 0,
      estimatedDiskBytes: 0,
      blockingReasons: ['只读绑定的原始工程目录不允许释放本地空间'],
      warnings: [],
      entries: [],
    };

    const { rerender } = render(
      <ReleaseSpaceModal
        open={true}
        onClose={vi.fn()}
        copy={unmanagedCopy}
        workspaceWrite={true}
        nasReachable={true}
        onRequestPlan={vi.fn().mockResolvedValue(blockedPlan)}
        onApplyPlan={vi.fn()}
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId('release-blocking-alert')).toBeInTheDocument();
    });
    expect(screen.getByRole('button', { name: /未通过安全预检，无法释放/ })).toBeDisabled();

    // Case B: NAS offline blocks even a clean managed copy
    const offlinePlan: WorkspaceActionPlanResponse = {
      ...blockedPlan,
      planId: 'plan-offline',
      copyId: cleanManagedCopy.id,
      managed: true,
      nasReachable: false,
      canExecute: false,
      blockingReasons: ['NAS 不可达'],
    };

    rerender(
      <ReleaseSpaceModal
        open={true}
        onClose={vi.fn()}
        copy={cleanManagedCopy}
        workspaceWrite={true}
        nasReachable={false}
        onRequestPlan={vi.fn().mockResolvedValue(offlinePlan)}
        onApplyPlan={vi.fn()}
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId('release-blocking-alert')).toHaveTextContent(/NAS 远程仓库不可达/);
    });
    expect(screen.getByRole('button', { name: /未通过安全预检，无法释放/ })).toBeDisabled();

    // Case C: Verified managed copy with NAS online enables release and applies plan
    const readyPlan: WorkspaceActionPlanResponse = {
      planId: 'plan-ready-release',
      copyId: cleanManagedCopy.id,
      action: 'release',
      managed: true,
      nasReachable: true,
      nasCommitVerified: true,
      baseVersionLabel: 'v1.3',
      canExecute: true,
      eligibleFiles: 3,
      skippedFiles: 0,
      netBytesToFree: 142_600_000,
      estimatedDownloadBytes: 0,
      estimatedDiskBytes: 0,
      blockingReasons: [],
      warnings: [],
      entries: [
        {
          relPath: '纳西莫夫赛车服_精修.pmx',
          role: 'pmx',
          blake3Hash: 'aa223344',
          rawSize: 22_400_000,
          action: 'release',
          eligible: true,
          nasVerified: true,
          skipReason: null,
        },
      ],
    };
    const onApplyPlan = vi.fn().mockResolvedValue({
      planId: 'plan-ready-release',
      action: 'release',
      appliedFiles: 3,
      skippedFiles: 0,
      netBytesFreed: 142_600_000,
      warnings: [],
    });

    rerender(
      <ReleaseSpaceModal
        open={true}
        onClose={vi.fn()}
        copy={cleanManagedCopy}
        workspaceWrite={true}
        nasReachable={true}
        onRequestPlan={vi.fn().mockResolvedValue(readyPlan)}
        onApplyPlan={onApplyPlan}
      />,
    );

    const confirmBtn = await screen.findByRole('button', { name: /确认释放/ });
    expect(confirmBtn).not.toBeDisabled();
    await user.click(confirmBtn);
    await waitFor(() => {
      expect(onApplyPlan).toHaveBeenCalledWith('plan-ready-release');
    });
    expect(screen.getByTestId('release-done-banner')).toHaveTextContent('已安全释放');
  });

  it('4. gates all workspace write actions when capabilities.workspaceWrite is false (NAS web mode)', () => {
    const demoStatus = buildDemoWorkspaceStatus();

    render(
      <WorkspacePanel
        status={demoStatus}
        loading={false}
        refreshing={false}
        workspaceWrite={false}
        onRefresh={vi.fn()}
        onRequestPlan={vi.fn()}
        onApplyPlan={vi.fn()}
        onSubmitChanges={vi.fn()}
        onCreateShelf={vi.fn()}
        onApplyShelf={vi.fn()}
      />,
    );

    expect(screen.getByTestId('workspace-readonly-banner')).toHaveTextContent('NAS 网页只读模式');
    expect(screen.getByRole('button', { name: /获取最新/ })).toBeDisabled();
    expect(screen.getByRole('button', { name: /提交修改/ })).toBeDisabled();
    expect(screen.getByRole('button', { name: /释放本地空间/ })).toBeDisabled();
    expect(screen.getByRole('button', { name: /暂存所选/ })).toBeDisabled();
    expect(screen.getByRole('button', { name: /撤销所选/ })).toBeDisabled();
    expect(screen.getByRole('button', { name: /取回暂存/ })).toBeDisabled();
  });

  it('5. renders M3G storage breakdown distinguishing logical, cross-character savings, chunked & cache bytes', () => {
    const stats = buildDemoStorageStats();

    render(<StorageStatsView stats={stats} loading={false} onRefresh={vi.fn()} />);

    const view = screen.getByTestId('storage-stats-view');
    expect(view).toHaveTextContent('逻辑总量 ≠ 删除可释放空间');
    expect(view).toHaveTextContent('2. 各角色内部去重合计');
    expect(view).toHaveTextContent('3. 全库唯一文件量 (G1)');
    expect(view).toHaveTextContent('4. 分块后唯一块量 (G2)');
    expect(view).toHaveTextContent('5. 压缩实占载荷');
    expect(screen.getByTestId('cross-character-saved')).toHaveTextContent('219 MB');
    expect(view).toHaveTextContent('安克雷奇');
    expect(view).toHaveTextContent('纳西莫夫');
  });

  it('6. renders M4L PMX+VMD compatibility coverage, missing bones, warnings & pure-camera notApplicable', async () => {
    const user = userEvent.setup();
    const pmxChoices = [
      {
        commitId: 'c1',
        versionLabel: 'v1.4',
        fileId: 'f-pmx',
        relPath: '07_Moon_v1.pmx',
        assetName: '安克雷奇',
      },
    ];
    const vmdChoices = [
      {
        commitId: 'c1',
        versionLabel: 'v1.4',
        fileId: 'f-step-vmd',
        relPath: 'StepTest.vmd',
        assetName: '安克雷奇',
      },
      {
        commitId: 'c1',
        versionLabel: 'v1.4',
        fileId: 'f-camera-vmd',
        relPath: 'Toon_Camera.vmd',
        assetName: '安克雷奇',
      },
    ];

    const onPreview = vi
      .fn()
      .mockImplementation(async (req) => buildDemoCompatibilityPreview(req));

    render(
      <CompatibilityModal
        open={true}
        onClose={vi.fn()}
        pmxChoices={pmxChoices}
        vmdChoices={vmdChoices}
        onPreview={onPreview}
      />,
    );

    expect(screen.getByTestId('compat-physics-disclaimer')).toHaveTextContent(
      '仅名称覆盖检查 · 物理与穿模需独立验收',
    );

    await waitFor(() => {
      expect(screen.getByTestId('compat-result-panel')).toBeInTheDocument();
    });
    expect(screen.getByText('93.5%')).toBeInTheDocument();
    expect(screen.getByText('左足先EX')).toBeInTheDocument();
    expect(screen.getByText('右足先EX')).toBeInTheDocument();

    // Check Shift-JIS truncation warning tab
    await user.click(screen.getByRole('button', { name: /Shift-JIS/ }));
    expect(screen.getByText('Shift-JIS 截断')).toBeInTheDocument();

    // Switch to pure-camera VMD -> shows "纯镜头动作：不适用"
    const selects = screen.getAllByRole('combobox');
    await user.selectOptions(selects[1], 'c1::f-camera-vmd');
    await waitFor(() => {
      expect(screen.getByTestId('compat-camera-not-applicable')).toHaveTextContent(
        '纯镜头动作：不适用',
      );
    });
  });
});
