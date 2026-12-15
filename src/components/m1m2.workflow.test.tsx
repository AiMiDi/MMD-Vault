import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { BranchGraph } from './BranchGraph';
import { VersionInspector } from './VersionInspector';
import { CreateBranchModal } from './modals/CreateBranchModal';
import { DownloadModal } from './modals/DownloadModal';
import { MergeModal } from './modals/MergeModal';
import { RestoreModal } from './modals/RestoreModal';
import { SnapshotModal } from './modals/SnapshotModal';
import type {
  AssetGraphResponse,
  CommitManifestFile,
  DownloadPlanResponse,
  GraphCommitNode,
  VariantDetailResponse,
  VariantSummary,
} from '../types/models';

const SAMPLE_VARIANT: VariantSummary = {
  id: 'var-shirt',
  assetId: 'asset-shirt',
  skinId: 'skin-pajama',
  characterId: 'char-anchorage',
  characterName: '安克雷奇',
  skinName: '睡衣',
  name: '偏肩长上衣',
  workDir: 'F:\\blender\\睡衣皮肤版\\正式版1\\01_长上衣版',
  activeVersionId: 'c-main-head',
  currentVersionLabel: 'v2.2',
  isRelease: true,
  versionCount: 3,
  savePointsCount: 0,
  hasSavePoints: false,
  thumbnailPath: null,
  tags: ['长上衣'],
  pmxStats: null,
  fileCounts: { blend: 1, pmx: 1, texture: 28, md: 0, vmd: 0, thumbnail: 1, other: 4 },
  latestMessage: '五圈下摆',
  availability: 'archived',
  createdAt: '2026-12-10T10:00:00Z',
  updatedAt: '2026-12-16T00:00:00Z',
};

const SAMPLE_COMMITS: GraphCommitNode[] = [
  {
    id: 'c-main-head',
    variantId: 'var-shirt',
    assetId: 'asset-shirt',
    parents: ['c-old-a'],
    branchName: 'main',
    versionLabel: 'v2.2',
    message: '五圈下摆正式提交',
    isRelease: true,
    sourceType: 'snapshot',
    sourceRef: null,
    thumbnailPath: null,
    totalRawSize: 199_000_000,
    totalStoredSize: 55_000_000,
    fileCount: 35,
    pmxStats: null,
    availability: 'archived',
    branches: ['main'],
    tags: ['正式版-v2.2'],
    createdAt: '2026-12-16T00:00:00Z',
  },
  {
    id: 'c-exp-d',
    variantId: 'var-shirt',
    assetId: 'asset-shirt',
    parents: ['c-old-a'],
    branchName: '实验/发片优化',
    versionLabel: 'v2.0-exp1',
    message: '实验分支：发束平滑',
    isRelease: false,
    sourceType: 'snapshot',
    sourceRef: null,
    thumbnailPath: null,
    totalRawSize: 198_000_000,
    totalStoredSize: 12_000_000,
    fileCount: 35,
    pmxStats: null,
    availability: 'archived',
    branches: ['实验/发片优化'],
    tags: [],
    createdAt: '2026-12-15T18:00:00Z',
  },
  {
    id: 'c-old-a',
    variantId: 'var-shirt',
    assetId: 'asset-shirt',
    parents: [],
    branchName: 'main',
    versionLabel: 'v2.0',
    message: '偏肩长上衣初版',
    isRelease: false,
    sourceType: 'snapshot',
    sourceRef: null,
    thumbnailPath: null,
    totalRawSize: 198_290_000,
    totalStoredSize: 120_000_000,
    fileCount: 35,
    pmxStats: null,
    availability: 'source_offline',
    branches: [],
    tags: [],
    createdAt: '2026-12-10T10:00:00Z',
  },
];

const SAMPLE_GRAPH: AssetGraphResponse = {
  asset: {
    id: 'asset-shirt',
    kind: 'model',
    name: '偏肩长上衣',
    legacyVariantId: 'var-shirt',
    origin: 'workspace_scan',
    status: 'active',
    workspaceId: 'local',
    workDir: SAMPLE_VARIANT.workDir,
    availability: 'archived',
    createdAt: SAMPLE_VARIANT.createdAt,
    updatedAt: SAMPLE_VARIANT.updatedAt,
  },
  refs: [
    {
      assetId: 'asset-shirt',
      kind: 'branch',
      name: 'main',
      targetVersionId: 'c-main-head',
      generation: 2,
      isProtected: false,
      createdAt: SAMPLE_VARIANT.createdAt,
      updatedAt: SAMPLE_VARIANT.updatedAt,
    },
    {
      assetId: 'asset-shirt',
      kind: 'branch',
      name: '实验/发片优化',
      targetVersionId: 'c-exp-d',
      generation: 1,
      isProtected: false,
      createdAt: '2026-12-15T18:00:00Z',
      updatedAt: '2026-12-15T18:00:00Z',
    },
    {
      assetId: 'asset-shirt',
      kind: 'tag',
      name: '正式版-v2.2',
      targetVersionId: 'c-main-head',
      generation: 1,
      isProtected: true,
      createdAt: SAMPLE_VARIANT.updatedAt,
      updatedAt: SAMPLE_VARIANT.updatedAt,
    },
  ],
  commits: SAMPLE_COMMITS,
};

const SAMPLE_DETAIL: VariantDetailResponse = {
  variant: SAMPLE_VARIANT,
  versions: SAMPLE_COMMITS.map((c) => ({
    id: c.id,
    variantId: 'var-shirt',
    parentVersionId: c.parents[0] ?? null,
    branchName: c.branchName,
    versionLabel: c.versionLabel,
    message: c.message,
    isRelease: c.isRelease,
    sourceType: c.sourceType,
    sourceRef: c.sourceRef,
    thumbnailPath: c.thumbnailPath,
    totalRawSize: c.totalRawSize,
    totalStoredSize: c.totalStoredSize,
    fileCount: c.fileCount,
    pmxStats: c.pmxStats,
    createdAt: c.createdAt,
  })),
  currentFiles: [],
  workingFiles: [],
  savePoints: [],
};

const SAMPLE_MANIFEST: CommitManifestFile[] = [
  {
    fileId: 'f-pmx',
    relPath: 'PMX/AC_Sleep_v1.pmx',
    role: 'pmx',
    blake3Hash: 'd6ba9c901c1c19a8',
    rawSize: 40_739_432,
    isPrimary: true,
    availableInVault: true,
  },
  {
    fileId: 'f-tex',
    relPath: 'PMX/tex/0026_Sleep_Color.png',
    role: 'texture',
    blake3Hash: '85c868d606321968',
    rawSize: 5_342_564,
    isPrimary: false,
    availableInVault: true,
  },
];

describe('M1 + M2 Frontend Workflows', () => {
  it('1. creates a 0-byte branch pointer from a historical commit via CreateBranchModal', async () => {
    const user = userEvent.setup();
    const onSubmit = vi.fn().mockResolvedValue(undefined);
    const oldCommit = SAMPLE_COMMITS[2];

    render(
      <CreateBranchModal
        open={true}
        onClose={vi.fn()}
        assetName="偏肩长上衣"
        baseCommit={oldCommit}
        existingNames={['main']}
        submitting={false}
        onSubmit={onSubmit}
      />,
    );

    expect(screen.getByText(/0 字节新增/)).toBeInTheDocument();

    const input = screen.getByPlaceholderText(/实验\/发片优化/);
    await user.type(input, '实验/腰部联动');
    await user.click(screen.getByRole('button', { name: /创建分支指针/ }));

    expect(onSubmit).toHaveBeenCalledTimes(1);
    expect(onSubmit).toHaveBeenCalledWith({
      kind: 'branch',
      name: '实验/腰部联动',
      fromCommitId: 'c-old-a',
      isProtected: false,
    });
  });

  it('2. selecting an older commit shows read-only historical notice without mutating main branch', async () => {
    const user = userEvent.setup();
    const onSelectCommit = vi.fn();
    const onCreateBranchFromCommit = vi.fn();

    render(
      <BranchGraph
        commits={SAMPLE_COMMITS}
        refs={SAMPLE_GRAPH.refs}
        selectedCommitId="c-old-a"
        activeVersionId="c-main-head"
        compareMode={false}
        compareSelection={[]}
        v2Enabled={true}
        onSelectCommit={onSelectCommit}
        onToggleCompareSelection={vi.fn()}
        onCreateBranchFromCommit={onCreateBranchFromCommit}
      />,
    );

    // Main branch HEAD remains strictly on c-main-head (v2.2)
    expect(screen.getByText('主线 HEAD')).toBeInTheDocument();

    // Selecting old commit displays read-only notice & prominent branch button
    const banner = screen.getByTestId('historical-readonly-banner');
    expect(banner).toHaveTextContent('浏览历史版本（只读）');
    expect(banner).toHaveTextContent('不会改动本地工作目录，也不会倒退主分支');

    await user.click(screen.getByRole('button', { name: /从此版本开分支（0 字节新增）/ }));
    expect(onCreateBranchFromCommit).toHaveBeenCalledWith(SAMPLE_COMMITS[2]);

    // Clicking another commit only selects it in UI state
    await user.click(screen.getByTestId('commit-node-c-exp-d').querySelector('.cursor-pointer')!);
    expect(onSelectCommit).toHaveBeenCalledWith('c-exp-d');
  });

  it('3. previews download plan, surfaces missing dependencies & blocks path collisions', async () => {
    const user = userEvent.setup();

    // Case A: Missing dependency warning (still downloadable, never falsely marked complete)
    const missingDepPlan: DownloadPlanResponse = {
      planId: 'plan-warn-1',
      expiresAt: '2026-12-16T02:00:00Z',
      scope: 'with_dependencies',
      format: 'zip',
      totalFiles: 2,
      totalBytes: 46_081_996,
      missingDependencies: ['PMX/tex/external_missing_toon.png'],
      collisions: [],
      warnings: [],
      entries: [
        {
          relPath: 'PMX/AC_Sleep_v1.pmx',
          archivePath: 'PMX/AC_Sleep_v1.pmx',
          role: 'pmx',
          rawSize: 40_739_432,
        },
      ],
    };

    const onRequestPlan = vi.fn().mockResolvedValue(missingDepPlan);
    const onExecuteDownload = vi.fn().mockResolvedValue({
      downloadId: 'dl-99',
      status: 'ready',
      fileName: '偏肩长上衣_v2.0.zip',
      totalBytes: 46_081_996,
      blake3Hash: 'abcdef1234567890',
      downloadUrl: '/api/v2/downloads/dl-99/content',
    });
    const onTriggerBrowserDownload = vi.fn();

    const { rerender } = render(
      <DownloadModal
        open={true}
        onClose={vi.fn()}
        assetId="asset-shirt"
        assetName="偏肩长上衣"
        commit={SAMPLE_COMMITS[2]}
        allCommits={SAMPLE_COMMITS}
        manifestFiles={SAMPLE_MANIFEST}
        manifestLoading={false}
        onRequestPlan={onRequestPlan}
        onExecuteDownload={onExecuteDownload}
        onTriggerBrowserDownload={onTriggerBrowserDownload}
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId('download-missing-deps-alert')).toBeInTheDocument();
    });
    expect(screen.getByText(/external_missing_toon\.png/)).toBeInTheDocument();

    const downloadBtn = screen.getByRole('button', { name: /仍下载（含缺失依赖提示）/ });
    expect(downloadBtn).not.toBeDisabled();
    await user.click(downloadBtn);

    await waitFor(() => {
      expect(onExecuteDownload).toHaveBeenCalledWith('plan-warn-1');
    });
    expect(onTriggerBrowserDownload).toHaveBeenCalledWith(
      '/api/v2/downloads/dl-99/content',
      '偏肩长上衣_v2.0.zip',
    );
    expect(screen.getByTestId('download-ready-banner')).toHaveTextContent('偏肩长上衣_v2.0.zip');

    // Case B: Path collision must disable download button
    const collisionPlan: DownloadPlanResponse = {
      ...missingDepPlan,
      planId: 'plan-collision',
      missingDependencies: [],
      collisions: ['PMX/tex/Face.png 与 PMX/tex/face.png 在 Windows 大小写碰撞'],
    };
    const onRequestCollisionPlan = vi.fn().mockResolvedValue(collisionPlan);

    rerender(
      <DownloadModal
        open={true}
        onClose={vi.fn()}
        assetId="asset-shirt"
        assetName="偏肩长上衣"
        commit={SAMPLE_COMMITS[0]}
        allCommits={SAMPLE_COMMITS}
        manifestFiles={SAMPLE_MANIFEST}
        manifestLoading={false}
        onRequestPlan={onRequestCollisionPlan}
        onExecuteDownload={onExecuteDownload}
        onTriggerBrowserDownload={onTriggerBrowserDownload}
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId('download-collisions-alert')).toBeInTheDocument();
    });
    expect(screen.getByRole('button', { name: /存在路径冲突，无法打包/ })).toBeDisabled();
  });

  it('4. surfaces HEAD_MOVED (409) conflict in SnapshotModal with refresh & branch recovery', async () => {
    const user = userEvent.setup();
    const onRefreshHead = vi.fn().mockResolvedValue(undefined);
    const onBranchFromBaseline = vi.fn();
    const onSubmit = vi.fn().mockResolvedValue(undefined);

    render(
      <SnapshotModal
        open={true}
        onClose={vi.fn()}
        variant={SAMPLE_VARIANT}
        detail={SAMPLE_DETAIL}
        branchHeads={{ main: 'c-main-head' }}
        headConflict={{
          expectedHeadId: 'c-old-a',
          actualHeadId: 'c-main-head',
          message: '分支 main 已被另一台客户端推进',
        }}
        onRefreshHead={onRefreshHead}
        onBranchFromBaseline={onBranchFromBaseline}
        onClearConflict={vi.fn()}
        submitting={false}
        nasConfigured={false}
        defaultAutoPushToNas={false}
        onSubmit={onSubmit}
      />,
    );

    const conflictBanner = screen.getByTestId('head-moved-conflict-banner');
    expect(conflictBanner).toHaveTextContent('HEAD_MOVED · 409');
    expect(conflictBanner).toHaveTextContent('c-old-a');

    await user.click(screen.getByRole('button', { name: /刷新最新头/ }));
    expect(onRefreshHead).toHaveBeenCalledTimes(1);

    await user.click(screen.getByRole('button', { name: /从当前基线另开分支/ }));
    expect(onBranchFromBaseline).toHaveBeenCalledWith('c-old-a');
  });

  it('5. gates v2 branch/download/merge buttons gracefully when /api/v2 is unavailable', () => {
    render(
      <VersionInspector
        variant={SAMPLE_VARIANT}
        detail={SAMPLE_DETAIL}
        graph={null}
        v2Enabled={false}
        loading={false}
        selectedVersionId="c-main-head"
        onSelectVersion={vi.fn()}
        compareSelection={[]}
        onToggleCompareSelection={vi.fn()}
        onClearCompareSelection={vi.fn()}
        onOpenCompare={vi.fn()}
        onOpenRestore={vi.fn()}
        onOpenCreateBranch={vi.fn()}
        onOpenDownload={vi.fn()}
        onOpenMerge={vi.fn()}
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

    expect(screen.getByRole('button', { name: /从此版本开分支/ })).toBeDisabled();
    expect(screen.getByRole('button', { name: /下载该版本/ })).toBeDisabled();
    expect(screen.getByRole('button', { name: /合并分支/ })).toBeDisabled();
    // v1 features remain operable!
    expect(screen.getByRole('button', { name: /恢复到本地/ })).not.toBeDisabled();
    expect(screen.getByRole('button', { name: '对比' })).not.toBeDisabled();
  });

  it('6. defaults RestoreModal to a new empty directory, clears stale plan on mode switch, and enforces safety backup in-place', async () => {
    const user = userEvent.setup();
    const onSubmit = vi.fn().mockResolvedValue(undefined);
    const onRequestPlan = vi.fn().mockImplementation(async (req) => ({
      planId: req.inPlace ? 'rp-inplace-2' : 'rp-newdir-1',
      commitId: req.commitId,
      versionLabel: 'v2.0',
      targetDir: req.targetDir ?? 'F:\\blender\\restore_v2.0',
      isNewDir: !req.inPlace,
      isInPlace: Boolean(req.inPlace),
      requiresSafetyBackup: Boolean(req.inPlace),
      filesToWrite: 35,
      filesToOverwrite: req.inPlace ? 4 : 0,
      untrackedPreserved: req.inPlace ? 2 : 0,
      totalBytes: 198_290_000,
      warnings: [],
      entries: [],
    }));

    render(
      <RestoreModal
        open={true}
        onClose={vi.fn()}
        variant={SAMPLE_VARIANT}
        version={SAMPLE_DETAIL.versions[2]}
        defaultAutoBackup={true}
        v2Enabled={true}
        submitting={false}
        onRequestPlan={onRequestPlan}
        onSubmit={onSubmit}
      />,
    );

    // Wait for initial new_dir plan to resolve
    await waitFor(() => {
      expect(screen.getByRole('button', { name: /恢复到新建目录/ })).not.toBeDisabled();
    });

    // Switching to in-place immediately invalidates the old new_dir plan & disables submit until fresh in_place plan resolves
    await user.click(screen.getByText(/原位覆盖原工作目录/));
    expect(screen.getByText(/原位恢复已强制开启安全备份/)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /先备份再原位恢复/ })).toBeDisabled();

    // Once the fresh in_place plan resolves, submit button re-enables and sends the fresh planId + inPlace/mode
    await waitFor(() => {
      expect(screen.getByRole('button', { name: /先备份再原位恢复/ })).not.toBeDisabled();
    });
    await user.click(screen.getByRole('button', { name: /先备份再原位恢复/ }));
    expect(onSubmit).toHaveBeenCalledWith(
      expect.objectContaining({
        planId: 'rp-inplace-2',
        inPlace: true,
        mode: 'in_place',
        createSafetyBackup: true,
        targetDir: null,
      }),
    );
  });

  it('7. lets user choose explicit per-file conflict resolutions in MergeModal', async () => {
    const user = userEvent.setup();
    const onPreviewMerge = vi.fn().mockResolvedValue({
      assetId: 'asset-shirt',
      baseCommitId: 'c-old-a',
      sourceCommitId: 'c-exp-d',
      targetBranch: 'main',
      targetHeadId: 'c-main-head',
      canAutoMerge: false,
      autoMergedFiles: [],
      conflicts: [
        {
          relPath: 'PMX/AC_Sleep_v1.pmx',
          role: 'pmx',
          oursHash: 'aaa11111',
          theirsHash: 'bbb22222',
        },
      ],
      warnings: [],
    });
    const onCommitMerge = vi.fn().mockResolvedValue(undefined);

    render(
      <MergeModal
        open={true}
        onClose={vi.fn()}
        assetId="asset-shirt"
        assetName="偏肩长上衣"
        branchRefs={SAMPLE_GRAPH.refs.filter((r) => r.kind === 'branch')}
        defaultSourceBranch="实验/发片优化"
        onPreviewMerge={onPreviewMerge}
        onCommitMerge={onCommitMerge}
      />,
    );

    await waitFor(() => {
      expect(screen.getByText('PMX/AC_Sleep_v1.pmx')).toBeInTheDocument();
    });

    await user.click(screen.getByRole('button', { name: '采用来源分支' }));
    await user.click(screen.getByRole('button', { name: /确认提交合并/ }));

    expect(onCommitMerge).toHaveBeenCalledWith(
      expect.objectContaining({
        assetId: 'asset-shirt',
        sourceRefOrCommit: '实验/发片优化',
        targetBranch: 'main',
        resolutions: { 'PMX/AC_Sleep_v1.pmx': 'theirs' },
      }),
    );
  });
});
