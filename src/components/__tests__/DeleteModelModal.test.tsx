import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import type { DeleteVariantResponse, VariantSummary } from '../../types/models';
import { VersionInspector } from '../VersionInspector';
import { DeleteModelModal } from '../modals/DeleteModelModal';

function makeVariant(overrides: Partial<VariantSummary> = {}): VariantSummary {
  return {
    id: 'var-anchorage-01',
    assetId: 'asset-anchorage-01',
    skinId: 'skin-default',
    characterId: 'char-anchorage',
    characterName: '安克雷奇',
    skinName: '原皮',
    name: '安克雷奇_精修版',
    workDir: 'F:\\blender\\Anchorage\\default',
    activeVersionId: 'ver-3',
    currentVersionLabel: 'v3.0',
    isRelease: false,
    versionCount: 3,
    savePointsCount: 0,
    hasSavePoints: false,
    thumbnailPath: null,
    tags: [],
    pmxStats: null,
    fileCounts: {
      blend: 1,
      pmx: 1,
      texture: 2,
      md: 0,
      vmd: 0,
      thumbnail: 0,
      other: 0,
    },
    latestMessage: '修正发束权重',
    availability: 'archived',
    sourceExists: true,
    createdAt: '2026-12-01T00:00:00Z',
    updatedAt: '2026-12-10T00:00:00Z',
    ...overrides,
  };
}

function makeDeleteResponse(variantId: string): DeleteVariantResponse {
  return {
    deleted: true,
    variantId,
    reclaimedBytes: 2048,
    removedBlobs: 4,
    removedChunks: 9,
  };
}

describe('DeleteModelModal', () => {
  it('renders model info, version count, NAS scope warning, and safety assurance', () => {
    const variant = makeVariant();
    render(
      <DeleteModelModal
        open
        onClose={vi.fn()}
        variant={variant}
        versionCount={3}
        sourceScopeLabel="NAS 远端库"
        isRemoteNas
        onConfirmDelete={vi.fn().mockResolvedValue(makeDeleteResponse(variant.id))}
      />,
    );

    expect(screen.getByTestId('delete-model-modal')).toBeInTheDocument();
    expect(screen.getByText('安克雷奇 / 原皮 / 安克雷奇_精修版')).toBeInTheDocument();
    expect(screen.getByText('共 3 个历史版本')).toBeInTheDocument();
    expect(screen.getByText('作用域：NAS 远端库')).toBeInTheDocument();
    expect(
      screen.getByText(/将从 NAS 主库永久移除该模型及其全部版本，其他边缘节点下次同步时将清理对应远端缓存/),
    ).toBeInTheDocument();
    expect(screen.getByText(/不会删除本地工作目录中的原始工程文件/)).toBeInTheDocument();
    expect(screen.getByText(/换装搭配、依赖关系、演出轨道或活动任务锁定/)).toBeInTheDocument();
  });

  it('renders local cache scope warning when isRemoteNas is false', () => {
    const variant = makeVariant();
    render(
      <DeleteModelModal
        open
        onClose={vi.fn()}
        variant={variant}
        versionCount={2}
        sourceScopeLabel="本机缓存库"
        isRemoteNas={false}
        onConfirmDelete={vi.fn().mockResolvedValue(makeDeleteResponse(variant.id))}
      />,
    );

    expect(screen.getByText('作用域：本机缓存库')).toBeInTheDocument();
    expect(screen.getByText(/仅移除本机库记录与缓存/)).toBeInTheDocument();
    expect(
      screen.queryByText(/将从 NAS 主库永久移除该模型及其全部版本/),
    ).not.toBeInTheDocument();
  });

  it('gates confirmation behind checkbox when versionCount > 0 and calls onConfirmDelete', async () => {
    const user = userEvent.setup();
    const variant = makeVariant();
    const onConfirmDelete = vi.fn().mockResolvedValue(makeDeleteResponse(variant.id));

    render(
      <DeleteModelModal
        open
        onClose={vi.fn()}
        variant={variant}
        versionCount={5}
        sourceScopeLabel="NAS 远端库"
        isRemoteNas
        onConfirmDelete={onConfirmDelete}
      />,
    );

    const checkbox = screen.getByTestId('delete-model-confirm-checkbox');
    const confirmBtn = screen.getByTestId('delete-model-confirm-btn');
    expect(
      screen.getByText('我已确认从「NAS 远端库」永久删除该模型及全部 5 个版本'),
    ).toBeInTheDocument();
    expect(confirmBtn).toBeDisabled();

    await user.click(confirmBtn);
    expect(onConfirmDelete).not.toHaveBeenCalled();

    await user.click(checkbox);
    expect(confirmBtn).toBeEnabled();

    await user.click(confirmBtn);
    await waitFor(() => {
      expect(onConfirmDelete).toHaveBeenCalledTimes(1);
      expect(onConfirmDelete).toHaveBeenCalledWith(variant.id);
    });
  });

  it('allows direct confirmation without checkbox when versionCount === 0', async () => {
    const user = userEvent.setup();
    const variant = makeVariant({ versionCount: 0, activeVersionId: null });
    const onConfirmDelete = vi.fn().mockResolvedValue(makeDeleteResponse(variant.id));

    render(
      <DeleteModelModal
        open
        onClose={vi.fn()}
        variant={variant}
        versionCount={0}
        sourceScopeLabel="本机缓存库"
        isRemoteNas={false}
        onConfirmDelete={onConfirmDelete}
      />,
    );

    expect(screen.queryByTestId('delete-model-confirm-checkbox')).not.toBeInTheDocument();
    const confirmBtn = screen.getByTestId('delete-model-confirm-btn');
    expect(confirmBtn).toBeEnabled();

    await user.click(confirmBtn);
    await waitFor(() => {
      expect(onConfirmDelete).toHaveBeenCalledWith(variant.id);
    });
  });

  it('displays exact inline blocker error on failure without closing modal', async () => {
    const user = userEvent.setup();
    const variant = makeVariant();
    const onClose = vi.fn();
    const blockerMsg = '无法删除模型：正被换装搭配「舞台组合A」与演出轨道「Track_01」引用';
    const onConfirmDelete = vi.fn().mockRejectedValue(new Error(blockerMsg));

    render(
      <DeleteModelModal
        open
        onClose={onClose}
        variant={variant}
        versionCount={3}
        sourceScopeLabel="NAS 远端库"
        isRemoteNas
        onConfirmDelete={onConfirmDelete}
      />,
    );

    await user.click(screen.getByTestId('delete-model-confirm-checkbox'));
    await user.click(screen.getByTestId('delete-model-confirm-btn'));

    const errorAlert = await screen.findByTestId('delete-model-error');
    expect(errorAlert).toHaveTextContent(blockerMsg);
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByTestId('delete-model-modal')).toBeInTheDocument();
    expect(screen.getByTestId('delete-model-confirm-btn')).toBeEnabled();
  });

  it('disables cancel and blocks Escape close while deletion is in flight', async () => {
    const user = userEvent.setup();
    const variant = makeVariant();
    const onClose = vi.fn();
    let resolveDelete!: (val: DeleteVariantResponse) => void;
    const onConfirmDelete = vi.fn(
      () =>
        new Promise<DeleteVariantResponse>((resolve) => {
          resolveDelete = resolve;
        }),
    );

    render(
      <DeleteModelModal
        open
        onClose={onClose}
        variant={variant}
        versionCount={0}
        sourceScopeLabel="本机缓存库"
        isRemoteNas={false}
        onConfirmDelete={onConfirmDelete}
      />,
    );

    await user.click(screen.getByTestId('delete-model-confirm-btn'));
    expect(screen.getByTestId('delete-model-confirm-btn')).toHaveTextContent('正在删除...');
    expect(screen.getByTestId('delete-model-confirm-btn')).toBeDisabled();
    expect(screen.getByRole('button', { name: '取消' })).toBeDisabled();

    await user.keyboard('{Escape}');
    await user.click(screen.getByRole('button', { name: '关闭' }));
    expect(onClose).not.toHaveBeenCalled();

    resolveDelete(makeDeleteResponse(variant.id));
    await waitFor(() => {
      expect(screen.getByTestId('delete-model-confirm-btn')).toHaveTextContent('确认删除模型');
    });
  });
});

describe('VersionInspector delete model button', () => {
  it('renders inspector-delete-model-btn in sidebar and expanded modes and invokes onOpenDeleteModel', async () => {
    const user = userEvent.setup();
    const variant = makeVariant();
    const onOpenDeleteModel = vi.fn();

    const { rerender } = render(
      <VersionInspector
        variant={variant}
        detail={null}
        graph={null}
        v2Enabled
        loading={false}
        selectedVersionId={null}
        onSelectVersion={vi.fn()}
        compareSelection={[]}
        onToggleCompareSelection={vi.fn()}
        onClearCompareSelection={vi.fn()}
        onOpenCompare={vi.fn()}
        onOpenRestore={vi.fn()}
        onOpenCreateBranch={vi.fn()}
        onOpenDownload={vi.fn()}
        onOpenMerge={vi.fn()}
        onOpenDeleteModel={onOpenDeleteModel}
        onToggleRelease={vi.fn()}
        onImportSavePoints={vi.fn()}
        importingSavePoints={false}
        nasConfigured={false}
        pushingToNas={false}
        onPushToNas={vi.fn()}
        onOpenSnapshot={vi.fn()}
        onOpenFolder={vi.fn()}
        onCopyPath={vi.fn()}
      />,
    );

    const btn = screen.getByTestId('inspector-delete-model-btn');
    expect(btn).toHaveTextContent('删除模型');
    expect(btn).toHaveAttribute('title', '从当前库删除整个模型及其全部版本');
    await user.click(btn);
    expect(onOpenDeleteModel).toHaveBeenCalledTimes(1);
    expect(onOpenDeleteModel).toHaveBeenCalledWith(variant);

    rerender(
      <VersionInspector
        isExpanded
        variant={variant}
        detail={null}
        graph={null}
        v2Enabled
        loading={false}
        selectedVersionId={null}
        onSelectVersion={vi.fn()}
        compareSelection={[]}
        onToggleCompareSelection={vi.fn()}
        onClearCompareSelection={vi.fn()}
        onOpenCompare={vi.fn()}
        onOpenRestore={vi.fn()}
        onOpenCreateBranch={vi.fn()}
        onOpenDownload={vi.fn()}
        onOpenMerge={vi.fn()}
        onOpenDeleteModel={onOpenDeleteModel}
        onToggleRelease={vi.fn()}
        onImportSavePoints={vi.fn()}
        importingSavePoints={false}
        nasConfigured={false}
        pushingToNas={false}
        onPushToNas={vi.fn()}
        onOpenSnapshot={vi.fn()}
        onOpenFolder={vi.fn()}
        onCopyPath={vi.fn()}
      />,
    );

    await user.click(screen.getByTestId('inspector-delete-model-btn'));
    expect(onOpenDeleteModel).toHaveBeenCalledTimes(2);
  });

  it('uses two-row header layout in narrow sidebar mode and wrapping min-w-0 actions in expanded mode', () => {
    const variant = makeVariant();
    const onClose = vi.fn();

    const { rerender } = render(
      <VersionInspector
        onClose={onClose}
        variant={variant}
        detail={null}
        graph={null}
        v2Enabled
        loading={false}
        selectedVersionId={null}
        onSelectVersion={vi.fn()}
        compareSelection={[]}
        onToggleCompareSelection={vi.fn()}
        onClearCompareSelection={vi.fn()}
        onOpenCompare={vi.fn()}
        onOpenRestore={vi.fn()}
        onOpenCreateBranch={vi.fn()}
        onOpenDownload={vi.fn()}
        onOpenMerge={vi.fn()}
        onOpenDeleteModel={vi.fn()}
        onToggleRelease={vi.fn()}
        onImportSavePoints={vi.fn()}
        importingSavePoints={false}
        nasConfigured={false}
        pushingToNas={false}
        onPushToNas={vi.fn()}
        onOpenSnapshot={vi.fn()}
        onOpenFolder={vi.fn()}
        onCopyPath={vi.fn()}
        canPinLocalCache
        onTogglePinLocalCache={vi.fn()}
      />,
    );

    const sidebarTopRow = screen.getByTestId('inspector-header-top-row');
    const sidebarActions = screen.getByTestId('inspector-header-actions');
    const sidebarClose = screen.getByRole('button', { name: '收起详情' });
    expect(sidebarTopRow.className).toContain('space-y-2');
    expect(sidebarActions.className).toContain('flex-wrap');
    expect(sidebarActions.className).toContain('w-full');
    expect(sidebarActions.className).not.toContain('max-w-[64%]');
    expect(sidebarActions).toContainElement(screen.getByTestId('inspector-delete-model-btn'));
    expect(sidebarActions).toContainElement(screen.getByTestId('inspector-pin-cache-btn'));
    expect(sidebarActions).not.toContainElement(sidebarClose);
    expect(sidebarClose.className).toContain('shrink-0');

    rerender(
      <VersionInspector
        isExpanded
        onClose={onClose}
        variant={variant}
        detail={null}
        graph={null}
        v2Enabled
        loading={false}
        selectedVersionId={null}
        onSelectVersion={vi.fn()}
        compareSelection={[]}
        onToggleCompareSelection={vi.fn()}
        onClearCompareSelection={vi.fn()}
        onOpenCompare={vi.fn()}
        onOpenRestore={vi.fn()}
        onOpenCreateBranch={vi.fn()}
        onOpenDownload={vi.fn()}
        onOpenMerge={vi.fn()}
        onOpenDeleteModel={vi.fn()}
        onToggleRelease={vi.fn()}
        onImportSavePoints={vi.fn()}
        importingSavePoints={false}
        nasConfigured={false}
        pushingToNas={false}
        onPushToNas={vi.fn()}
        onOpenSnapshot={vi.fn()}
        onOpenFolder={vi.fn()}
        onCopyPath={vi.fn()}
        canPinLocalCache
        onTogglePinLocalCache={vi.fn()}
      />,
    );

    const expandedActions = screen.getByTestId('inspector-header-actions');
    const expandedClose = screen.getByRole('button', { name: '收起详情' });
    expect(expandedActions.className).toContain('min-w-0');
    expect(expandedActions.className).toContain('flex-wrap');
    expect(expandedActions.className).not.toContain('shrink-0');
    expect(expandedActions.parentElement?.className).toContain('min-w-0');
    expect(expandedActions.parentElement?.className).not.toContain('shrink-0');
    expect(expandedActions).not.toContainElement(expandedClose);
    expect(expandedClose.className).toContain('shrink-0');
  });
});
