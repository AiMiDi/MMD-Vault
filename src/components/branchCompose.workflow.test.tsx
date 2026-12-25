import { describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { BranchGraph } from './BranchGraph';
import ModelViewer3D from './ModelViewer3D';
import { OutfitBuilderView } from './OutfitBuilderView';
import { PartsWardrobeView, type IndexableCommitOption } from './PartsWardrobeView';
import { VersionInspector } from './VersionInspector';
import { BranchSyncModal } from './modals/BranchSyncModal';
import { CreateBranchModal } from './modals/CreateBranchModal';
import { Preview3DModal } from './modals/Preview3DModal';
import { SnapshotModal } from './modals/SnapshotModal';
import { buildDemoParts, buildDemoSavedAssemblies } from '../data/wave3DemoData';
import { buildOutfitDerivedBranchInput } from '../utils/branchCompose';
import type {
  AssetGraphResponse,
  BranchCompositionSummary,
  BranchSyncPreviewResponse,
  BranchSyncResult,
  CommitPreviewSourcesResponse,
  DependentBranchSummary,
  GraphCommitNode,
  PartItem,
  VariantDetailResponse,
  VariantSummary,
} from '../types/models';

const BASE_VARIANT: VariantSummary = {
  id: 'var-base',
  assetId: 'asset-base',
  skinId: 'skin-default',
  characterId: 'char-hero',
  characterName: '测试角色',
  skinName: '常服',
  name: '基础素体',
  workDir: 'F:\\blender\\测试角色\\基础素体',
  activeVersionId: 'c-main-v2',
  currentVersionLabel: 'v2.0',
  isRelease: false,
  versionCount: 3,
  savePointsCount: 0,
  hasSavePoints: false,
  thumbnailPath: null,
  tags: ['素体'],
  pmxStats: null,
  fileCounts: { blend: 1, pmx: 1, texture: 4, md: 0, vmd: 0, thumbnail: 0, other: 1 },
  latestMessage: '素体 v2 调整肩宽',
  availability: 'archived',
  createdAt: '2026-12-20T10:00:00Z',
  updatedAt: '2026-12-25T10:00:00Z',
};

const COMMITS: GraphCommitNode[] = [
  {
    id: 'c-hair-sync',
    variantId: 'var-base',
    assetId: 'asset-base',
    parents: ['c-hair-v1', 'c-main-v2'],
    branchName: 'hair/披发',
    versionLabel: 'v1.2',
    message: '同步素体 main (v2.0) · 模式 pmx_assemble · 1 个部件层',
    isRelease: false,
    sourceType: 'snapshot',
    sourceRef: 'branch_sync:main@v2.0',
    thumbnailPath: null,
    totalRawSize: 52_000_000,
    totalStoredSize: 2_100_000,
    fileCount: 8,
    pmxStats: null,
    availability: 'archived',
    branches: ['hair/披发'],
    tags: [],
    createdAt: '2026-12-25T10:05:00Z',
  },
  {
    id: 'c-main-v2',
    variantId: 'var-base',
    assetId: 'asset-base',
    parents: ['c-main-v1'],
    branchName: 'main',
    versionLabel: 'v2.0',
    message: '素体 v2 调整肩宽',
    isRelease: false,
    sourceType: 'snapshot',
    sourceRef: null,
    thumbnailPath: null,
    totalRawSize: 48_000_000,
    totalStoredSize: 12_000_000,
    fileCount: 6,
    pmxStats: null,
    availability: 'archived',
    branches: ['main'],
    tags: [],
    createdAt: '2026-12-25T10:00:00Z',
  },
  {
    id: 'c-hair-v1',
    variantId: 'var-base',
    assetId: 'asset-base',
    parents: ['c-main-v1'],
    branchName: 'hair/披发',
    versionLabel: 'v1.1',
    message: '初次装配披发',
    isRelease: false,
    sourceType: 'snapshot',
    sourceRef: 'branch_sync:main@v1.0',
    thumbnailPath: null,
    totalRawSize: 51_000_000,
    totalStoredSize: 3_000_000,
    fileCount: 8,
    pmxStats: null,
    availability: 'archived',
    branches: [],
    tags: [],
    createdAt: '2026-12-21T10:00:00Z',
  },
  {
    id: 'c-plain-exp',
    variantId: 'var-base',
    assetId: 'asset-base',
    parents: ['c-main-v1'],
    branchName: 'exp/自由实验',
    versionLabel: 'v1.0-exp',
    message: '普通实验分支',
    isRelease: false,
    sourceType: 'snapshot',
    sourceRef: null,
    thumbnailPath: null,
    totalRawSize: 47_000_000,
    totalStoredSize: 1_000_000,
    fileCount: 6,
    pmxStats: null,
    availability: 'archived',
    branches: ['exp/自由实验'],
    tags: [],
    createdAt: '2026-12-20T18:00:00Z',
  },
  {
    id: 'c-main-v1',
    variantId: 'var-base',
    assetId: 'asset-base',
    parents: [],
    branchName: 'main',
    versionLabel: 'v1.0',
    message: '素体初版',
    isRelease: true,
    sourceType: 'snapshot',
    sourceRef: null,
    thumbnailPath: null,
    totalRawSize: 47_000_000,
    totalStoredSize: 47_000_000,
    fileCount: 6,
    pmxStats: null,
    availability: 'archived',
    branches: [],
    tags: [],
    createdAt: '2026-12-20T10:00:00Z',
  },
];

const DERIVED_COMP_OUTDATED: BranchCompositionSummary = {
  id: 'comp-hair-1',
  assetId: 'asset-base',
  branchName: 'hair/披发',
  branchHeadCommitId: 'c-hair-sync',
  branchHeadLabel: 'v1.2',
  baseAssetId: 'asset-base',
  baseAssetName: '基础素体',
  baseBranchName: 'main',
  baseHeadCommitId: 'c-main-v2',
  baseHeadLabel: 'v2.0',
  lastSyncedBaseCommitId: 'c-main-v1',
  lastSyncedBaseLabel: 'v1.0',
  lastSyncedBranchCommitId: 'c-hair-v1',
  composeMode: 'auto',
  autoSync: true,
  preserveLocalOverlays: true,
  driftStatus: 'base_updated',
  outdatedSlots: [],
  lastSyncStatus: 'synced',
  lastSyncMessage: '已同步 main@v1.0',
  lastSyncReport: null,
  slots: [
    {
      id: 'slot-hair-1',
      slot: 'hair',
      ordinal: 0,
      sourceKind: 'part_asset',
      targetAssetId: 'asset-part-hair',
      targetAssetName: '长披发组件',
      targetBranchName: 'main',
      trackingMode: 'follow_branch',
      pinnedCommitId: null,
      currentHeadCommitId: 'c-part-hair-1',
      currentHeadLabel: 'v1.0',
      lastSyncedCommitId: 'c-part-hair-1',
      partOccurrenceId: null,
      overlayPaths: [],
      stripBaseMaterials: ['Hair_Base'],
      allowTextureRewrite: true,
      enabled: true,
      notes: '',
      outdated: false,
      missing: false,
    },
  ],
  createdAt: '2026-12-21T09:00:00Z',
  updatedAt: '2026-12-25T10:00:00Z',
};

const DEPENDENT_BRANCHES: DependentBranchSummary[] = [
  {
    compositionId: 'comp-hair-1',
    assetId: 'asset-base',
    assetName: '基础素体',
    branchName: 'hair/披发',
    branchHeadCommitId: 'c-hair-sync',
    branchHeadLabel: 'v1.2',
    baseAssetId: 'asset-base',
    baseBranchName: 'main',
    lastSyncedBaseCommitId: 'c-main-v1',
    lastSyncedBaseLabel: 'v1.0',
    composeMode: 'auto',
    autoSync: true,
    driftStatus: 'base_updated',
    outdatedSlots: [],
    slotCount: 1,
    lastSyncStatus: 'synced',
    lastSyncMessage: '',
    isCrossAsset: false,
    updatedAt: '2026-12-25T10:00:00Z',
  },
  {
    compositionId: 'comp-outfit-2',
    assetId: 'asset-base',
    assetName: '基础素体',
    branchName: 'outfit/睡衣',
    branchHeadCommitId: 'c-outfit-v1',
    branchHeadLabel: 'v1.0',
    baseAssetId: 'asset-base',
    baseBranchName: 'main',
    lastSyncedBaseCommitId: 'c-main-v2',
    lastSyncedBaseLabel: 'v2.0',
    composeMode: 'file_overlay',
    autoSync: false,
    driftStatus: 'up_to_date',
    outdatedSlots: [],
    slotCount: 1,
    lastSyncStatus: 'synced',
    lastSyncMessage: '',
    isCrossAsset: false,
    updatedAt: '2026-12-25T10:00:00Z',
  },
];

const SAMPLE_GRAPH: AssetGraphResponse = {
  asset: {
    id: 'asset-base',
    kind: 'model',
    name: '基础素体',
    legacyVariantId: 'var-base',
    origin: 'workspace_scan',
    status: 'active',
    workspaceId: 'local',
    workDir: BASE_VARIANT.workDir,
    availability: 'archived',
    createdAt: BASE_VARIANT.createdAt,
    updatedAt: BASE_VARIANT.updatedAt,
  },
  refs: [
    {
      assetId: 'asset-base',
      kind: 'branch',
      name: 'main',
      targetVersionId: 'c-main-v2',
      generation: 2,
      isProtected: false,
      createdAt: BASE_VARIANT.createdAt,
      updatedAt: BASE_VARIANT.updatedAt,
    },
    {
      assetId: 'asset-base',
      kind: 'branch',
      name: 'hair/披发',
      targetVersionId: 'c-hair-sync',
      generation: 2,
      isProtected: false,
      createdAt: '2026-12-21T10:00:00Z',
      updatedAt: '2026-12-25T10:05:00Z',
    },
    {
      assetId: 'asset-base',
      kind: 'branch',
      name: 'exp/自由实验',
      targetVersionId: 'c-plain-exp',
      generation: 1,
      isProtected: false,
      createdAt: '2026-12-20T18:00:00Z',
      updatedAt: '2026-12-20T18:00:00Z',
    },
  ],
  commits: COMMITS,
  branchCompositions: [DERIVED_COMP_OUTDATED],
  dependentBranches: DEPENDENT_BRANCHES,
};

const SAMPLE_DETAIL: VariantDetailResponse = {
  variant: BASE_VARIANT,
  versions: COMMITS.map((c) => ({
    id: c.id,
    variantId: BASE_VARIANT.id,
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

const SAMPLE_PARTS: PartItem[] = [
  {
    id: 'occ-l1-hair',
    occurrenceId: 'occ-l1-hair',
    assetId: 'asset-base',
    assetName: '基础素体',
    characterName: '测试角色',
    commitId: 'c-main-v2',
    versionLabel: 'v2.0',
    fileId: 'f-pmx-1',
    sourceFormat: 'pmx',
    name: 'LongHair_Mesh',
    displayName: '披发部件L1',
    slot: 'hair',
    level: 'L1',
    partAssetId: null,
    partCommitId: null,
    vertexCount: 12400,
    faceCount: 18200,
    materials: ['Hair_Long'],
    textures: ['tex/hair.png'],
    bones: ['頭'],
    dependencies: [],
    confidence: 0.94,
    needsReview: false,
    excluded: false,
    reviewState: 'confirmed',
    compatibleChars: ['测试角色'],
    tags: ['长发'],
    warnings: [],
  },
  {
    id: 'occ-l2-top',
    occurrenceId: 'occ-l2-top',
    assetId: 'asset-base',
    assetName: '睡衣套装',
    characterName: '测试角色',
    commitId: 'c-main-v2',
    versionLabel: 'v1.0',
    fileId: 'f-pmx-2',
    sourceFormat: 'pmx',
    name: 'PajamaTop_Mesh',
    displayName: '睡衣上衣L2',
    slot: 'top',
    level: 'L2',
    partAssetId: 'asset-part-top',
    partCommitId: 'c-part-top-1',
    vertexCount: 9800,
    faceCount: 14100,
    materials: ['Cloth_Top'],
    textures: ['tex/top.png'],
    bones: ['上半身'],
    dependencies: [],
    confidence: 0.98,
    needsReview: false,
    excluded: false,
    reviewState: 'confirmed',
    compatibleChars: ['测试角色'],
    tags: ['睡衣'],
    warnings: [],
  },
];

describe('Parts-Driven Composable Branches & Auto-Propagation UI Workflows', () => {
  it('CreateBranchModal part-derived mode attaches L1/L2 parts and submits UpsertBranchCompositionInput', async () => {
    const onSubmitPlain = vi.fn().mockResolvedValue(undefined);
    const onSubmitComposed = vi.fn().mockResolvedValue(undefined);

    render(
      <CreateBranchModal
        open={true}
        onClose={vi.fn()}
        assetName="基础素体"
        baseCommit={COMMITS[1]}
        existingNames={['main']}
        availableBaseBranches={['main', 'exp/自由实验']}
        parts={SAMPLE_PARTS}
        submitting={false}
        onSubmit={onSubmitPlain}
        onSubmitComposed={onSubmitComposed}
      />,
    );

    // Switch to BL/MD 部件派生分支 mode
    fireEvent.click(screen.getByRole('button', { name: 'BL/MD 部件派生分支' }));

    // Enter hierarchical slash branch name
    fireEvent.change(screen.getByPlaceholderText(/hair\/披发/), {
      target: { value: 'hair/披发' },
    });

    // Search and attach L1 hair part + L2 top part
    fireEvent.change(screen.getByPlaceholderText('搜索部件...'), {
      target: { value: '披发' },
    });
    fireEvent.click(screen.getByRole('button', { name: /披发部件L1/ }));

    fireEvent.change(screen.getByPlaceholderText('搜索部件...'), {
      target: { value: '睡衣上衣' },
    });
    fireEvent.click(screen.getByRole('button', { name: /睡衣上衣L2/ }));

    expect(screen.getByText('已挂载部件 (2)')).toBeInTheDocument();

    // Submit composed derivative branch
    fireEvent.click(screen.getByRole('button', { name: '创建部件派生分支' }));

    await waitFor(() => {
      expect(onSubmitComposed).toHaveBeenCalledTimes(1);
    });
    expect(onSubmitPlain).not.toHaveBeenCalled();

    const payload = onSubmitComposed.mock.calls[0][0];
    expect(payload.branchName).toBe('hair/披发');
    expect(payload.baseBranchName).toBe('main');
    expect(payload.createBranchFromBase).toBe(true);
    expect(payload.fromCommitId).toBe('c-main-v2');
    expect(payload.autoExtractL1).toBe(true);
    expect(payload.runInitialSync).toBe(true);
    expect(payload.autoSync).toBe(true);
    expect(payload.preserveLocalOverlays).toBe(true);
    expect(payload.slots).toHaveLength(2);
    expect(payload.slots[0]).toMatchObject({
      slot: 'hair',
      ordinal: 0,
      sourceKind: 'part_occurrence',
      partOccurrenceId: 'occ-l1-hair',
    });
    expect(payload.slots[1]).toMatchObject({
      slot: 'top',
      ordinal: 1,
      sourceKind: 'part_asset',
      targetAssetId: 'asset-part-top',
      partOccurrenceId: null,
    });
  });

  it('BranchGraph renders derived ↳ main legend/pin with drift dot and emerald 素体同步 badge', () => {
    render(
      <BranchGraph
        commits={COMMITS}
        refs={SAMPLE_GRAPH.refs}
        branchCompositions={[DERIVED_COMP_OUTDATED]}
        selectedCommitId="c-hair-sync"
        activeVersionId="c-main-v2"
        compareMode={false}
        compareSelection={[]}
        v2Enabled={true}
        onSelectCommit={vi.fn()}
        onToggleCompareSelection={vi.fn()}
        onCreateBranchFromCommit={vi.fn()}
      />,
    );

    // Legend shows ↳ main on derived branch hair/披发
    const legend = screen.getByTestId('branch-graph-legend');
    expect(within(legend).getByText('hair/披发')).toBeInTheDocument();
    expect(within(legend).getByText('↳ main')).toBeInTheDocument();

    // Sync commit node shows distinct 素体同步 badge + branch pin with ↳ main
    const syncNode = screen.getByTestId('commit-node-c-hair-sync');
    expect(within(syncNode).getByTestId('branch-sync-badge-c-hair-sync')).toHaveTextContent(
      '素体同步',
    );
    expect(within(syncNode).getByText('↳ main')).toBeInTheDocument();
    expect(within(syncNode).queryByText('合并')).not.toBeInTheDocument();
  });

  it('VersionInspector shows inline parts/drift banner with 同步素体, base 全部同步, and plain-branch bind CTA', () => {
    const onQuickIndexParts = vi.fn();
    const onOpenBranchSync = vi.fn();
    const onOpenBindBranch = vi.fn();
    const onPropagateBranch = vi.fn();

    const { rerender } = render(
      <VersionInspector
        variant={BASE_VARIANT}
        detail={SAMPLE_DETAIL}
        graph={SAMPLE_GRAPH}
        v2Enabled={true}
        loading={false}
        selectedVersionId="c-hair-sync"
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
        indexedParts={SAMPLE_PARTS}
        onQuickIndexParts={onQuickIndexParts}
        onOpenBranchSync={onOpenBranchSync}
        onOpenBindBranch={onOpenBindBranch}
        onPropagateBranch={onPropagateBranch}
      />,
    );

    // Derived branch selected -> shows inline parts panel + drift banner + 同步素体 + 配置部件
    const panel = screen.getByTestId('inspector-parts-compose-panel');
    expect(within(panel).getByText('部件与派生状态')).toBeInTheDocument();
    expect(within(panel).getByText('派生 · 跟踪 main')).toBeInTheDocument();
    expect(within(panel).getByText(/发型 · 长披发组件/)).toBeInTheDocument();

    const driftBanner = within(panel).getByTestId('inspector-base-updated-banner');
    expect(driftBanner).toHaveTextContent('素体已更新 v1.0 → v2.0');

    fireEvent.click(within(driftBanner).getByRole('button', { name: '同步素体' }));
    expect(onOpenBranchSync).toHaveBeenCalledWith(DERIVED_COMP_OUTDATED, 'sync');

    fireEvent.click(within(panel).getByRole('button', { name: '配置部件' }));
    expect(onOpenBranchSync).toHaveBeenCalledWith(DERIVED_COMP_OUTDATED, 'config');

    fireEvent.click(within(panel).getByRole('button', { name: '索引部件' }));
    expect(onQuickIndexParts).toHaveBeenCalledWith(COMMITS[0]);

    // Switch selected commit to base branch `main` -> shows dependent strip & 全部同步 (1)
    rerender(
      <VersionInspector
        variant={BASE_VARIANT}
        detail={SAMPLE_DETAIL}
        graph={SAMPLE_GRAPH}
        v2Enabled={true}
        loading={false}
        selectedVersionId="c-main-v2"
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
        indexedParts={SAMPLE_PARTS}
        onQuickIndexParts={onQuickIndexParts}
        onOpenBranchSync={onOpenBranchSync}
        onOpenBindBranch={onOpenBindBranch}
        onPropagateBranch={onPropagateBranch}
      />,
    );

    const depStrip = screen.getByTestId('inspector-dependents-strip');
    expect(depStrip).toHaveTextContent('2 个派生分支');
    expect(depStrip).toHaveTextContent('1 个待同步');
    fireEvent.click(within(depStrip).getByRole('button', { name: /全部同步 \(1\)/ }));
    expect(onPropagateBranch).toHaveBeenCalledWith('main');

    // Switch selected commit to plain non-main branch -> offers 绑定素体与部件
    rerender(
      <VersionInspector
        variant={BASE_VARIANT}
        detail={SAMPLE_DETAIL}
        graph={SAMPLE_GRAPH}
        v2Enabled={true}
        loading={false}
        selectedVersionId="c-plain-exp"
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
        indexedParts={SAMPLE_PARTS}
        onQuickIndexParts={onQuickIndexParts}
        onOpenBranchSync={onOpenBranchSync}
        onOpenBindBranch={onOpenBindBranch}
        onPropagateBranch={onPropagateBranch}
      />,
    );

    fireEvent.click(screen.getByRole('button', { name: '绑定素体与部件' }));
    expect(onOpenBindBranch).toHaveBeenCalledWith('exp/自由实验');
  });

  it('BranchSyncModal resolves base/branch conflicts, surfaces desktop .blend warning, and edits slot config', async () => {
    const previewResp: BranchSyncPreviewResponse = {
      compositionId: DERIVED_COMP_OUTDATED.id,
      assetId: 'asset-base',
      branchName: 'hair/披发',
      baseAssetId: 'asset-base',
      baseBranchName: 'main',
      oldBaseCommitId: 'c-main-v1',
      oldBaseLabel: 'v1.0',
      newBaseCommitId: 'c-main-v2',
      newBaseLabel: 'v2.0',
      effectiveComposeMode: 'pmx_assemble',
      canSync: false,
      requiresDesktopRebuild: true,
      driftStatus: 'conflict',
      fileChanges: [
        { relPath: 'model.pmx', role: 'pmx', action: 'update', source: 'base' },
        { relPath: 'tex/face.png', role: 'texture', action: 'conflict', source: 'base' },
      ],
      conflicts: [
        {
          relPath: 'tex/face.png',
          role: 'texture',
          reason: '基础分支与派生分支均修改了该文件且内容不同',
        },
        {
          relPath: 'notes/custom.txt',
          role: 'other',
          reason: '双方均修改了说明文件',
        },
      ],
      slotUpdates: [
        {
          slotId: 'slot-hair-1',
          slot: 'hair',
          targetAssetId: 'asset-part-hair',
          targetAssetName: '长披发组件',
          changed: true,
        },
      ],
      warnings: ['BLEND_NEEDS_DESKTOP_REBUILD: 检测到双侧 .blend 文件'],
      pmxCompatibility: null,
    };

    const syncResult: BranchSyncResult = {
      compositionId: DERIVED_COMP_OUTDATED.id,
      assetId: 'asset-base',
      branchName: 'hair/披发',
      status: 'synced',
      effectiveComposeMode: 'pmx_assemble',
      warnings: [],
      message: '已同步 main@v2.0',
    };

    const onPreviewSync = vi.fn().mockResolvedValue(previewResp);
    const onExecuteSync = vi.fn().mockResolvedValue(syncResult);
    const onSaveComposition = vi.fn().mockResolvedValue(DERIVED_COMP_OUTDATED);
    const onDeleteComposition = vi.fn().mockResolvedValue(undefined);
    const onClose = vi.fn();

    render(
      <BranchSyncModal
        open={true}
        initialTab="sync"
        onClose={onClose}
        assetId="asset-base"
        assetName="基础素体"
        composition={DERIVED_COMP_OUTDATED}
        availableBaseBranches={['main', 'hair/披发', 'exp/自由实验']}
        parts={SAMPLE_PARTS}
        supportsBlendAssembly={false}
        onPreviewSync={onPreviewSync}
        onExecuteSync={onExecuteSync}
        onSaveComposition={onSaveComposition}
        onDeleteComposition={onDeleteComposition}
      />,
    );

    await waitFor(() => {
      expect(onPreviewSync).toHaveBeenCalledWith('comp-hair-1', {});
    });

    // Desktop .blend warning & slot update count shown
    expect(screen.getByTestId('branch-sync-desktop-warning')).toBeInTheDocument();
    expect(screen.getByText('槽位更新 1')).toBeInTheDocument();
    expect(screen.getByText('冲突 2')).toBeInTheDocument();

    // Pick 'base' for first conflict (tex/face.png), keep default 'branch' for second
    const baseButtons = screen.getAllByRole('button', { name: '采用素体 (base)' });
    fireEvent.click(baseButtons[0]);

    fireEvent.change(screen.getByPlaceholderText('可选：自定义同步提交说明...'), {
      target: { value: '解决贴图冲突并同步素体 v2' },
    });

    fireEvent.click(screen.getByRole('button', { name: '执行同步' }));

    await waitFor(() => {
      expect(onExecuteSync).toHaveBeenCalledWith('comp-hair-1', {
        resolutions: {
          'tex/face.png': 'base',
          'notes/custom.txt': 'branch',
        },
        overrideComposeMode: undefined,
        message: '解决贴图冲突并同步素体 v2',
        allowTextureRewrite: true,
        cascadeAutoSync: true,
      });
    });

    // Switch to 配置分支部件层 tab, add part, set stripBaseMaterials & trackingMode, save
    fireEvent.click(screen.getByRole('button', { name: '配置分支部件层' }));

    const stripInput = screen.getByPlaceholderText(/剥离素体旧材质名/);
    fireEvent.change(stripInput, { target: { value: 'Hair_Old, Bangs_Old' } });

    const trackSelect = screen.getByLabelText('追踪策略');
    fireEvent.change(trackSelect, { target: { value: 'pinned_commit' } });

    // Add L2 top part from wardrobe
    fireEvent.click(screen.getByRole('button', { name: /睡衣上衣L2/ }));

    fireEvent.click(screen.getByRole('button', { name: '保存部件层配置' }));
    await waitFor(() => {
      expect(onSaveComposition).toHaveBeenCalledTimes(1);
    });
    const savedReq = onSaveComposition.mock.calls[0][0];
    expect(savedReq.branchName).toBe('hair/披发');
    expect(savedReq.slots).toHaveLength(2);
    expect(savedReq.slots[0].stripBaseMaterials).toEqual(['Hair_Old', 'Bangs_Old']);
    expect(savedReq.slots[0].trackingMode).toBe('pinned_commit');

    // Unbind action works
    fireEvent.click(screen.getByRole('button', { name: '解除派生绑定' }));
    await waitFor(() => {
      expect(onDeleteComposition).toHaveBeenCalledWith('comp-hair-1');
    });
  });

  it('SnapshotModal shows dependent-branch impact banner and forwards autoPropagateDependents & autoIndexParts', async () => {
    const onSubmit = vi.fn().mockResolvedValue(undefined);

    render(
      <SnapshotModal
        open={true}
        onClose={vi.fn()}
        variant={BASE_VARIANT}
        detail={SAMPLE_DETAIL}
        branchHeads={{ main: 'c-main-v2' }}
        dependentBranches={DEPENDENT_BRANCHES}
        defaultBranchName="main"
        submitting={false}
        nasConfigured={false}
        defaultAutoPushToNas={false}
        onSubmit={onSubmit}
      />,
    );

    const banner = screen.getByTestId('snapshot-dependents-banner');
    expect(banner).toHaveTextContent('将影响 2 个派生分支（1 个自动跟随）');
    expect(within(banner).getByText('hair/披发 · 自动')).toBeInTheDocument();
    expect(within(banner).getByText('outfit/睡衣')).toBeInTheDocument();

    // Uncheck 同步索引 PMX 部件, keep 提交后自动同步跟随分支 checked
    const indexCheckbox = within(banner).getByLabelText('同步索引 PMX 部件');
    expect(indexCheckbox).toBeChecked();
    fireEvent.click(indexCheckbox);
    expect(indexCheckbox).not.toBeChecked();

    fireEvent.click(screen.getByRole('button', { name: '创建版本快照' }));

    await waitFor(() => {
      expect(onSubmit).toHaveBeenCalledTimes(1);
    });
    expect(onSubmit.mock.calls[0][0]).toMatchObject({
      branchName: 'main',
      autoPropagateDependents: true,
      autoIndexParts: false,
    });
  });

  it('PartsWardrobeView supports in-view asset/commit selector indexing and creating derived branch from a part', () => {
    const onIndexSpecificCommit = vi.fn();
    const onCreateDerivedBranchFromPart = vi.fn();
    const options: IndexableCommitOption[] = [
      {
        assetId: 'asset-base',
        assetName: '基础素体',
        commitId: 'c-main-v2',
        versionLabel: 'v2.0',
      },
      {
        assetId: 'asset-alt',
        assetName: '换装素体B',
        commitId: 'c-alt-v1',
        versionLabel: 'v1.0',
      },
    ];

    render(
      <PartsWardrobeView
        parts={SAMPLE_PARTS}
        loading={false}
        indexing={false}
        canIndexCurrent={false}
        indexableOptions={options}
        onIndexSpecificCommit={onIndexSpecificCommit}
        onRefresh={vi.fn()}
        onIndexCurrentCommit={vi.fn()}
        onUpdateBinding={vi.fn().mockResolvedValue(undefined)}
        onExtractPart={vi.fn().mockResolvedValue(undefined)}
        onCreateDerivedBranchFromPart={onCreateDerivedBranchFromPart}
      />,
    );

    // Select a specific model version inside PartsWardrobeView and trigger indexing
    const selector = screen.getByLabelText('选择待索引模型版本');
    fireEvent.change(selector, { target: { value: 'c-alt-v1' } });
    fireEvent.click(screen.getByRole('button', { name: '索引部件' }));
    expect(onIndexSpecificCommit).toHaveBeenCalledWith('c-alt-v1', '换装素体B v1.0');

    // Click 新建派生分支 on the first part card
    const firstCard = screen.getByTestId('part-card-occ-l1-hair');
    fireEvent.click(within(firstCard).getByRole('button', { name: '新建派生分支' }));
    expect(onCreateDerivedBranchFromPart).toHaveBeenCalledWith(SAMPLE_PARTS[0]);
  });

  it('OutfitBuilderView loads saved assemblies from drawer and saves current slots as a character derived branch', async () => {
    const parts = buildDemoParts();
    const savedAssemblies = buildDemoSavedAssemblies();
    const onRefreshSavedAssemblies = vi.fn();
    const onResolve = vi.fn().mockResolvedValue(undefined);
    const onSaveAsDerivedBranch = vi.fn().mockResolvedValue(undefined);

    render(
      <OutfitBuilderView
        parts={parts}
        resolved={null}
        resolving={false}
        building={false}
        saving={false}
        supportsBlendAssembly={false}
        activeJob={null}
        lastBuildResult={null}
        savedAssemblies={savedAssemblies}
        targetCharacterAssets={[
          { assetId: 'asset-base', name: '基础素体' },
          { assetId: 'asset-alt', name: '备用素体' },
        ]}
        onRefreshSavedAssemblies={onRefreshSavedAssemblies}
        onSaveAsDerivedBranch={onSaveAsDerivedBranch}
        onResolve={onResolve}
        onSaveAssembly={vi.fn()}
        onBuildAssembly={vi.fn()}
        onCancelJob={vi.fn()}
      />,
    );

    // Open saved assemblies drawer and load first saved outfit
    fireEvent.click(screen.getByRole('button', { name: /已保存搭配/ }));
    expect(onRefreshSavedAssemblies).toHaveBeenCalledTimes(1);

    const drawer = screen.getByTestId('saved-assemblies-drawer');
    const firstSaved = savedAssemblies[0];
    fireEvent.click(within(drawer).getByText(firstSaved.name));

    await waitFor(() => {
      expect(onResolve).toHaveBeenCalledWith(
        expect.objectContaining({
          name: firstSaved.name,
          requestedOutputs: ['sources', 'pmx'], // respects supportsBlendAssembly=false
        }),
      );
    });

    // Save loaded outfit as a character derived branch
    fireEvent.click(screen.getByRole('button', { name: '保存为角色派生分支' }));
    const deriveBar = screen.getByTestId('outfit-derive-branch-bar');
    const branchInput = within(deriveBar).getByPlaceholderText('outfit/长上衣');
    fireEvent.change(branchInput, { target: { value: 'outfit/睡衣长上衣' } });
    fireEvent.click(within(deriveBar).getByRole('button', { name: '确认创建并绑定' }));

    await waitFor(() => {
      expect(onSaveAsDerivedBranch).toHaveBeenCalledWith(
        'asset-base',
        'outfit/睡衣长上衣',
        expect.arrayContaining([
          expect.objectContaining({ slot: firstSaved.slots[0].slot }),
        ]),
      );
    });
  });

  it('saving an outfit with body + L1 part excludes body, defaults deriveAssetId to body, and maps L1 to part_occurrence', async () => {
    const req = buildOutfitDerivedBranchInput('asset-base', 'outfit/l1-hair', [
      {
        slot: 'body',
        assetId: 'asset-body-x',
        commitId: 'c-body-1',
        assetName: '角色素体',
        level: 'L2',
      },
      {
        slot: 'hair',
        assetId: 'asset-char-source',
        commitId: 'c-char-1',
        occurrenceId: 'occ-l1-hair',
        partAssetId: null,
        assetName: '披发部件L1',
        level: 'L1',
      },
      {
        slot: 'top',
        assetId: 'asset-part-top',
        commitId: 'c-part-top-1',
        occurrenceId: null,
        partAssetId: 'asset-part-top',
        assetName: '睡衣上衣L2',
        level: 'L2',
      },
    ]);

    expect(req.baseAssetId).toBe('asset-body-x');
    expect(req.autoExtractL1).toBe(true);
    expect(req.slots).toHaveLength(2);
    expect(req.slots.some((s) => s.slot === 'body')).toBe(false);
    expect(req.slots[0]).toMatchObject({
      slot: 'hair',
      ordinal: 0,
      sourceKind: 'part_occurrence',
      partOccurrenceId: 'occ-l1-hair',
      targetAssetId: 'asset-char-source',
    });
    expect(req.slots[1]).toMatchObject({
      slot: 'top',
      ordinal: 1,
      sourceKind: 'part_asset',
      targetAssetId: 'asset-part-top',
      partOccurrenceId: null,
    });

    // Missing occurrenceId on L1 slot fails fast instead of merging full character PMX
    expect(() =>
      buildOutfitDerivedBranchInput('asset-base', 'outfit/bad-l1', [
        {
          slot: 'hair',
          assetId: 'asset-char-source',
          commitId: 'c-char-1',
          assetName: '缺失occ的L1发',
          level: 'L1',
        },
      ]),
    ).toThrow(/occurrenceId/);

    // OutfitBuilderView preserves occurrenceId/partAssetId and defaults deriveAssetId to bodySlot.assetId
    const onSaveAsDerivedBranch = vi.fn().mockResolvedValue(undefined);
    render(
      <OutfitBuilderView
        parts={SAMPLE_PARTS}
        initialSlots={[
          {
            slot: 'body',
            assetId: 'asset-alt',
            commitId: 'c-alt-1',
            assetName: '备用素体',
            level: 'L2',
          },
        ]}
        resolved={null}
        resolving={false}
        building={false}
        saving={false}
        supportsBlendAssembly={false}
        activeJob={null}
        lastBuildResult={null}
        targetCharacterAssets={[
          { assetId: 'asset-base', name: '基础素体' },
          { assetId: 'asset-alt', name: '备用素体' },
        ]}
        onSaveAsDerivedBranch={onSaveAsDerivedBranch}
        onResolve={vi.fn()}
        onSaveAssembly={vi.fn()}
        onBuildAssembly={vi.fn()}
        onCancelJob={vi.fn()}
      />,
    );

    // Select L1 hair part in candidate panel
    fireEvent.click(screen.getByRole('button', { name: '发型' }));
    fireEvent.click(screen.getByText('披发部件L1'));

    fireEvent.click(screen.getByRole('button', { name: '保存为角色派生分支' }));
    const deriveBar = screen.getByTestId('outfit-derive-branch-bar');
    expect(within(deriveBar).getByRole('combobox')).toHaveValue('asset-alt');
    fireEvent.click(within(deriveBar).getByRole('button', { name: '确认创建并绑定' }));

    await waitFor(() => {
      expect(onSaveAsDerivedBranch).toHaveBeenCalledWith(
        'asset-alt',
        expect.any(String),
        expect.arrayContaining([
          expect.objectContaining({ slot: 'body', assetId: 'asset-alt' }),
          expect.objectContaining({
            slot: 'hair',
            level: 'L1',
            occurrenceId: 'occ-l1-hair',
            partAssetId: null,
          }),
        ]),
      );
    });
  });

  it('BranchSyncModal switching follow_branch slot with null pinnedCommitId to pinned_commit submits currentHeadCommitId', async () => {
    const onSaveComposition = vi.fn().mockResolvedValue(DERIVED_COMP_OUTDATED);
    const compWithNullPinned: BranchCompositionSummary = {
      ...DERIVED_COMP_OUTDATED,
      slots: [
        {
          ...DERIVED_COMP_OUTDATED.slots[0],
          trackingMode: 'follow_branch',
          pinnedCommitId: null,
          currentHeadCommitId: 'c-part-head',
          lastSyncedCommitId: 'c-part-old',
        },
      ],
    };

    render(
      <BranchSyncModal
        open={true}
        initialTab="config"
        onClose={vi.fn()}
        assetId="asset-base"
        assetName="基础素体"
        composition={compWithNullPinned}
        availableBaseBranches={['main', 'hair/披发']}
        parts={SAMPLE_PARTS}
        onPreviewSync={vi.fn()}
        onExecuteSync={vi.fn()}
        onSaveComposition={onSaveComposition}
      />,
    );

    fireEvent.change(screen.getByLabelText('追踪策略'), {
      target: { value: 'pinned_commit' },
    });

    fireEvent.click(screen.getByRole('button', { name: '保存部件层配置' }));

    await waitFor(() => {
      expect(onSaveComposition).toHaveBeenCalledTimes(1);
    });
    expect(onSaveComposition.mock.calls[0][0].slots[0]).toMatchObject({
      trackingMode: 'pinned_commit',
      pinnedCommitId: 'c-part-head',
    });
  });

  it('BranchSyncModal disables save and warns when pinned_commit slot has no available commit id', () => {
    const compWithNoCommitId: BranchCompositionSummary = {
      ...DERIVED_COMP_OUTDATED,
      slots: [
        {
          ...DERIVED_COMP_OUTDATED.slots[0],
          trackingMode: 'follow_branch',
          pinnedCommitId: null,
          currentHeadCommitId: null,
          lastSyncedCommitId: null,
        },
      ],
    };

    render(
      <BranchSyncModal
        open={true}
        initialTab="config"
        onClose={vi.fn()}
        assetId="asset-base"
        assetName="基础素体"
        composition={compWithNoCommitId}
        availableBaseBranches={['main', 'hair/披发']}
        parts={SAMPLE_PARTS}
        onPreviewSync={vi.fn()}
        onExecuteSync={vi.fn()}
        onSaveComposition={vi.fn()}
      />,
    );

    fireEvent.change(screen.getByLabelText('追踪策略'), {
      target: { value: 'pinned_commit' },
    });

    expect(screen.getByRole('alert')).toHaveTextContent('未找到可锁定的提交 ID');
    expect(screen.getByRole('button', { name: '保存部件层配置' })).toBeDisabled();
  });

  it('rejected onSaveConfig, onSync, and onCreateComposedBranch render visible inline errors and stay open', async () => {
    const onCloseSyncModal = vi.fn();
    const onSaveRejected = vi.fn().mockRejectedValue(new Error('检测到依赖环 cycle'));
    const onSyncRejected = vi.fn().mockRejectedValue(new Error('PMX 装配失败：材质越界'));

    const { unmount } = render(
      <BranchSyncModal
        open={true}
        initialTab="sync"
        onClose={onCloseSyncModal}
        assetId="asset-base"
        assetName="基础素体"
        composition={DERIVED_COMP_OUTDATED}
        availableBaseBranches={['main', 'hair/披发']}
        parts={SAMPLE_PARTS}
        onPreviewSync={vi.fn().mockResolvedValue({
          compositionId: DERIVED_COMP_OUTDATED.id,
          assetId: 'asset-base',
          branchName: 'hair/披发',
          baseAssetId: 'asset-base',
          baseBranchName: 'main',
          effectiveComposeMode: 'pmx_assemble',
          canSync: true,
          requiresDesktopRebuild: false,
          fileChanges: [],
          conflicts: [],
          slotUpdates: [],
          warnings: [],
        })}
        onExecuteSync={onSyncRejected}
        onSaveComposition={onSaveRejected}
      />,
    );

    await waitFor(() => {
      expect(screen.getByRole('button', { name: '执行同步' })).toBeEnabled();
    });
    fireEvent.click(screen.getByRole('button', { name: '执行同步' }));
    await waitFor(() => {
      expect(screen.getByRole('alert')).toHaveTextContent('PMX 装配失败：材质越界');
    });
    expect(onCloseSyncModal).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole('button', { name: '配置分支部件层' }));
    fireEvent.click(screen.getByRole('button', { name: '保存部件层配置' }));
    await waitFor(() => {
      expect(screen.getByRole('alert')).toHaveTextContent('检测到依赖环 cycle');
    });
    expect(onCloseSyncModal).not.toHaveBeenCalled();
    unmount();

    const onCloseCreate = vi.fn();
    const onCreateRejected = vi.fn().mockRejectedValue(new Error('派生深度超过 8 层'));
    render(
      <CreateBranchModal
        open={true}
        onClose={onCloseCreate}
        assetName="基础素体"
        baseCommit={COMMITS[1]}
        existingNames={['main']}
        availableBaseBranches={['main']}
        parts={SAMPLE_PARTS}
        initialMode="composed"
        submitting={false}
        onSubmit={vi.fn()}
        onSubmitComposed={onCreateRejected}
      />,
    );

    fireEvent.change(screen.getByPlaceholderText(/hair\/披发/), {
      target: { value: 'hair/deep-branch' },
    });
    fireEvent.click(screen.getByRole('button', { name: '创建部件派生分支' }));

    await waitFor(() => {
      expect(screen.getByRole('alert')).toHaveTextContent('派生深度超过 8 层');
    });
    expect(onCloseCreate).not.toHaveBeenCalled();
  });

  it('3-mode CreateBranchModal creates PMX export_shadow branch with autoSync forced false', async () => {
    const onSubmitComposed = vi.fn().mockResolvedValue(undefined);
    render(
      <CreateBranchModal
        open={true}
        onClose={vi.fn()}
        assetId="asset-base"
        assetName="基础素体"
        baseCommit={COMMITS[1]}
        existingNames={['main']}
        availableBaseBranches={['main']}
        sourceAssets={[
          { assetId: 'asset-bl-src', name: '源 BL 工程', branches: ['main', 'exp/rig'] },
        ]}
        submitting={false}
        onSubmit={vi.fn()}
        onSubmitComposed={onSubmitComposed}
      />,
    );

    fireEvent.click(screen.getByRole('button', { name: 'PMX 导出影子分支' }));
    expect(screen.getByTestId('create-shadow-notice')).toHaveTextContent('永不自动覆盖');

    fireEvent.change(screen.getByLabelText('上游 BL/MD 源资产'), {
      target: { value: 'asset-bl-src' },
    });
    fireEvent.change(screen.getByLabelText('上游源分支'), {
      target: { value: 'exp/rig' },
    });
    fireEvent.change(screen.getByPlaceholderText(/pmx\/main/), {
      target: { value: 'pmx/pe-tuned' },
    });
    fireEvent.click(screen.getByRole('button', { name: '创建 PMX 导出影子分支' }));

    await waitFor(() => {
      expect(onSubmitComposed).toHaveBeenCalledTimes(1);
    });
    expect(onSubmitComposed.mock.calls[0][0]).toMatchObject({
      branchName: 'pmx/pe-tuned',
      baseAssetId: 'asset-bl-src',
      baseBranchName: 'exp/rig',
      branchRole: 'export_shadow',
      autoSync: false,
      runInitialSync: false,
      slots: [],
    });
  });

  it('VersionInspector, BranchSyncModal, and SnapshotModal enforce export_shadow safety & GLB preview flag', async () => {
    const shadowComp: BranchCompositionSummary = {
      ...DERIVED_COMP_OUTDATED,
      id: 'comp-shadow-1',
      branchName: 'pmx/main',
      branchHeadCommitId: 'c-hair-sync',
      branchRole: 'export_shadow',
      autoSync: false,
      driftStatus: 'base_updated',
    };
    const shadowGraph: AssetGraphResponse = {
      ...SAMPLE_GRAPH,
      commits: SAMPLE_GRAPH.commits.map((c) =>
        c.id === 'c-hair-sync'
          ? { ...c, branchName: 'pmx/main', branches: ['pmx/main'] }
          : c,
      ),
      refs: [
        ...SAMPLE_GRAPH.refs,
        {
          assetId: 'asset-base',
          kind: 'branch',
          name: 'pmx/main',
          targetVersionId: 'c-hair-sync',
          generation: 1,
          isProtected: false,
          createdAt: BASE_VARIANT.createdAt,
          updatedAt: BASE_VARIANT.updatedAt,
        },
      ],
      branchCompositions: [shadowComp],
      dependentBranches: [
        ...DEPENDENT_BRANCHES,
        {
          compositionId: 'comp-shadow-1',
          assetId: 'asset-base',
          assetName: '基础素体',
          branchName: 'pmx/main',
          branchHeadCommitId: 'c-hair-sync',
          branchHeadLabel: 'v1.2',
          baseAssetId: 'asset-base',
          baseBranchName: 'main',
          composeMode: 'file_overlay',
          branchRole: 'export_shadow',
          autoSync: false,
          driftStatus: 'base_updated',
          outdatedSlots: [],
          slotCount: 0,
          isCrossAsset: false,
        },
      ],
    };

    const onMarkShadowSynced = vi.fn();
    const onOpenSnapshotForShadow = vi.fn();
    const { rerender } = render(
      <VersionInspector
        variant={BASE_VARIANT}
        detail={SAMPLE_DETAIL}
        graph={shadowGraph}
        v2Enabled={true}
        loading={false}
        selectedVersionId="c-hair-sync"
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
        onOpenBranchSync={vi.fn()}
        onMarkShadowSynced={onMarkShadowSynced}
        onOpenSnapshotForShadow={onOpenSnapshotForShadow}
      />,
    );

    const shadowBanner = screen.getByTestId('inspector-shadow-banner');
    expect(shadowBanner).toHaveTextContent('源工程已更新·待重导 PMX');
    expect(screen.queryByRole('button', { name: '同步素体' })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: '预览同步' })).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId('mark-shadow-synced-btn'));
    expect(onMarkShadowSynced).toHaveBeenCalledWith(shadowComp);

    fireEvent.click(screen.getByTestId('shadow-snapshot-align-btn'));
    expect(onOpenSnapshotForShadow).toHaveBeenCalledWith(shadowComp);

    // On source branch main, linked PMX shadow strip is separated from auto-sync dependents
    rerender(
      <VersionInspector
        variant={BASE_VARIANT}
        detail={SAMPLE_DETAIL}
        graph={shadowGraph}
        v2Enabled={true}
        loading={false}
        selectedVersionId="c-main-v2"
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
        onOpenBranchSync={vi.fn()}
        onPropagateBranch={vi.fn()}
      />,
    );

    expect(screen.getByTestId('inspector-linked-shadows-strip')).toHaveTextContent('pmx/main');
    expect(screen.getByTestId('inspector-dependents-strip')).toHaveTextContent('2 个派生分支');
    expect(screen.getByTestId('inspector-dependents-strip')).toHaveTextContent('1 个待同步');

    // BranchSyncModal guards export_shadow
    const { unmount: unmountSync } = render(
      <BranchSyncModal
        open={true}
        initialTab="sync"
        onClose={vi.fn()}
        assetId="asset-base"
        assetName="基础素体"
        composition={shadowComp}
        availableBaseBranches={['main', 'pmx/main']}
        parts={SAMPLE_PARTS}
        onPreviewSync={vi.fn()}
        onExecuteSync={vi.fn()}
        onSaveComposition={vi.fn()}
      />,
    );
    expect(screen.getByTestId('branch-sync-shadow-guard')).toHaveTextContent('禁止自动覆盖');
    expect(screen.getByRole('button', { name: '同步预览与冲突解决' })).toBeDisabled();
    expect(screen.getByLabelText(/自动同步已锁定关闭/)).toBeDisabled();
    expect(screen.getByLabelText(/自动同步已锁定关闭/)).not.toBeChecked();
    unmountSync();

    // SnapshotModal defaults markShadowSynced to false and supports generateGlbPreview
    const onSnapSubmit = vi.fn().mockResolvedValue(undefined);
    render(
      <SnapshotModal
        open={true}
        onClose={vi.fn()}
        variant={BASE_VARIANT}
        detail={SAMPLE_DETAIL}
        branchCompositions={[shadowComp]}
        defaultBranchName="pmx/main"
        canGenerateGlbPreview={true}
        submitting={false}
        nasConfigured={false}
        defaultAutoPushToNas={false}
        onSubmit={onSnapSubmit}
      />,
    );
    const alignBanner = screen.getByTestId('snapshot-shadow-align-banner');
    const alignCheckbox = within(alignBanner).getByRole('checkbox');
    expect(alignCheckbox).not.toBeChecked();

    const glbToggle = within(screen.getByTestId('snapshot-generate-glb-toggle')).getByRole(
      'checkbox',
    );
    fireEvent.click(glbToggle);
    fireEvent.click(screen.getByRole('button', { name: '创建版本快照' }));

    await waitFor(() => {
      expect(onSnapSubmit).toHaveBeenCalledTimes(1);
    });
    expect(onSnapSubmit.mock.calls[0][0]).toMatchObject({
      branchName: 'pmx/main',
      markShadowSynced: false,
      generateGlbPreview: true,
    });
  });

  it('Preview3DModal renders headless-safe source switcher, desktop generate GLB CTA, and NAS prompt with shadow jump', async () => {
    const baseSources: CommitPreviewSourcesResponse = {
      commitId: 'c-bl-1',
      assetId: 'asset-bl',
      branchName: 'main',
      versionLabel: 'v1.2',
      canGenerateGlbOnServer: true,
      pmxFiles: [],
      blendFiles: [
        {
          fileId: 'f-bl-1',
          relPath: 'model.blend',
          fileName: 'model.blend',
          blake3Hash: 'a'.repeat(64),
          rawSize: 20_000_000,
          isPrimary: true,
          availableInVault: true,
          glbPreview: null,
        },
      ],
      linkedShadows: [
        {
          compositionId: 'comp-sh-1',
          assetId: 'asset-pmx',
          assetName: '大凤 PMX',
          branchName: 'pmx/main',
          shadowCommitId: 'c-pmx-1',
          shadowVersionLabel: 'v1.1',
          driftStatus: 'base_updated',
          lastSyncedBaseCommitId: 'c-bl-0',
          lastSyncedBaseLabel: 'v1.1',
          isSyncedToThisCommit: false,
          hasPmx: true,
          primaryPmxFileId: 'f-pmx-1',
          primaryPmxFileName: 'model.pmx',
        },
      ],
      upstreamSource: null,
    };

    const onGenerateGlb = vi.fn().mockResolvedValue(undefined);
    const onSelectSourceTab = vi.fn();

    const { rerender } = render(
      <Preview3DModal
        open={true}
        onClose={vi.fn()}
        titleSubtitle="源 BL 工程 · v1.2"
        data={null}
        loading={false}
        error={null}
        previewSources={baseSources}
        activeSourceTab="blend_glb"
        onSelectSourceTab={onSelectSourceTab}
        onGenerateGlb={onGenerateGlb}
      />,
    );

    expect(screen.getByTestId('preview3d-source-switcher')).toBeInTheDocument();
    expect(screen.getByTestId('source-tab-blend-glb')).toHaveTextContent('源 BL (GLB)');
    expect(screen.getByTestId('source-tab-linked-shadow')).toHaveTextContent('关联 PMX 影子');

    // Desktop offers 1-click generate GLB
    fireEvent.click(screen.getByTestId('generate-blend-glb-btn'));
    expect(onGenerateGlb).toHaveBeenCalledWith('c-bl-1', 'f-bl-1');

    // Headless NAS hides generate button, shows Windows client hint, and lets user switch to linked PMX shadow
    rerender(
      <Preview3DModal
        open={true}
        onClose={vi.fn()}
        titleSubtitle="源 BL 工程 · v1.2"
        data={null}
        loading={false}
        error={null}
        previewSources={{ ...baseSources, canGenerateGlbOnServer: false }}
        activeSourceTab="blend_glb"
        onSelectSourceTab={onSelectSourceTab}
        onGenerateGlb={onGenerateGlb}
      />,
    );

    expect(screen.queryByTestId('generate-blend-glb-btn')).not.toBeInTheDocument();
    expect(screen.getByTestId('preview3d-glb-missing-card')).toHaveTextContent(
      '请在 Windows 客户端生成并推送 GLB 预览',
    );
    fireEvent.click(screen.getByTestId('switch-to-shadow-from-missing-glb'));
    expect(onSelectSourceTab).toHaveBeenCalledWith('linked_shadow', baseSources.linkedShadows[0]);
  });

  it('regression: cross-asset main shadow binding, BranchSyncModal main->main, ModelViewer3D persistent container, and Preview3DModal GLB footer', async () => {
    // 1. CreateBranchModal allows binding existing cross-asset PMX `main` AND loads remote upstream branches
    const onSubmitComposed = vi.fn().mockResolvedValue(undefined);
    const onLoadSourceBranches = vi.fn().mockResolvedValue(['main', 'exp/rig-v2']);
    const { unmount: unmountCreate } = render(
      <CreateBranchModal
        open={true}
        onClose={vi.fn()}
        assetId="asset-pmx"
        assetName="大凤 PMX"
        baseCommit={COMMITS[1]}
        existingNames={['main']}
        availableBaseBranches={['main']}
        sourceAssets={[{ assetId: 'asset-bl-src', name: '源 BL 工程', branches: ['main'] }]}
        onLoadSourceBranches={onLoadSourceBranches}
        submitting={false}
        onSubmit={vi.fn()}
        onSubmitComposed={onSubmitComposed}
      />,
    );

    fireEvent.click(screen.getByRole('button', { name: 'PMX 导出影子分支' }));
    fireEvent.change(screen.getByLabelText('上游 BL/MD 源资产'), {
      target: { value: 'asset-bl-src' },
    });
    await waitFor(() => {
      expect(onLoadSourceBranches).toHaveBeenCalledWith('asset-bl-src');
      expect(screen.getByRole('option', { name: 'exp/rig-v2' })).toBeInTheDocument();
    });
    fireEvent.change(screen.getByLabelText('上游源分支'), {
      target: { value: 'exp/rig-v2' },
    });
    fireEvent.change(screen.getByPlaceholderText(/pmx\/main/), {
      target: { value: 'main' },
    });
    fireEvent.click(screen.getByRole('button', { name: '创建 PMX 导出影子分支' }));

    await waitFor(() => {
      expect(onSubmitComposed).toHaveBeenCalledTimes(1);
    });
    expect(onSubmitComposed.mock.calls[0][0]).toMatchObject({
      branchName: 'main',
      baseAssetId: 'asset-bl-src',
      baseBranchName: 'exp/rig-v2',
      branchRole: 'export_shadow',
      autoSync: false,
      createBranchFromBase: false,
      fromCommitId: null,
    });

    // Creating a NEW cross-asset shadow branch sends createBranchFromBase: true + fromCommitId
    fireEvent.change(screen.getByPlaceholderText(/pmx\/main/), {
      target: { value: 'pmx/pe-v2' },
    });
    fireEvent.click(screen.getByRole('button', { name: '创建 PMX 导出影子分支' }));
    await waitFor(() => {
      expect(onSubmitComposed).toHaveBeenCalledTimes(2);
    });
    expect(onSubmitComposed.mock.calls[1][0]).toMatchObject({
      branchName: 'pmx/pe-v2',
      createBranchFromBase: true,
      fromCommitId: COMMITS[1].id,
    });
    unmountCreate();

    // 2. BranchSyncModal keeps `main` visible/selected for cross-asset main -> main export_shadow
    const crossShadowComp: BranchCompositionSummary = {
      ...DERIVED_COMP_OUTDATED,
      id: 'comp-cross-main',
      assetId: 'asset-pmx',
      branchName: 'main',
      baseAssetId: 'asset-bl-src',
      baseBranchName: 'main',
      branchRole: 'export_shadow',
      autoSync: false,
      driftStatus: 'base_updated',
    };
    const { unmount: unmountSync } = render(
      <BranchSyncModal
        open={true}
        initialTab="config"
        onClose={vi.fn()}
        assetId="asset-pmx"
        assetName="大凤 PMX"
        composition={crossShadowComp}
        availableBaseBranches={['main']}
        parts={[]}
        onPreviewSync={vi.fn()}
        onExecuteSync={vi.fn()}
        onSaveComposition={vi.fn()}
      />,
    );
    const upstreamSelect = screen.getByLabelText('上游源分支（溯源只读）');
    expect(upstreamSelect).toBeDisabled();
    expect(upstreamSelect).toHaveValue('main');
    unmountSync();

    // 3. ModelViewer3D keeps its container mounted across unavailableReason transitions
    const unavailableMesh = {
      commitId: 'c-1',
      fileName: 'source.blend',
      format: 'glb' as const,
      vertexCount: 0,
      faceCount: 0,
      submeshes: [],
      bones: [],
      rigidBodies: [],
      unavailableReason: '暂无 GLB 侧车',
    };
    const readyMesh = {
      ...unavailableMesh,
      unavailableReason: null,
      format: 'pmx' as const,
      fileName: 'model.pmx',
    };
    const { rerender: rerenderViewer, container } = render(
      <ModelViewer3D
        mesh={unavailableMesh}
        wireframe={false}
        showBones={false}
        showRigidBodies={false}
        showHeatmap={false}
        hiddenMaterials={{}}
      />,
    );
    expect(screen.getByTestId('preview3d-unavailable-card')).toBeInTheDocument();
    const mountDivBefore = container.querySelector('.relative.flex-1.w-full.h-full.min-h-0 > div');
    expect(mountDivBefore).not.toBeNull();

    rerenderViewer(
      <ModelViewer3D
        mesh={readyMesh}
        wireframe={false}
        showBones={false}
        showRigidBodies={false}
        showHeatmap={false}
        hiddenMaterials={{}}
      />,
    );
    expect(screen.queryByTestId('preview3d-unavailable-card')).not.toBeInTheDocument();
    const mountDivAfter = container.querySelector('.relative.flex-1.w-full.h-full.min-h-0 > div');
    expect(mountDivAfter).toBe(mountDivBefore);

    // 4. Preview3DModal hides stale PMX coordinate status footer on 源 BL (GLB) tab
    render(
      <Preview3DModal
        open={true}
        onClose={vi.fn()}
        titleSubtitle="源 BL 工程 · v1.2"
        data={{
          primary: {
            commitId: 'c-pmx-old',
            fileName: 'old.pmx',
            format: 'pmx',
            vertexCount: 100,
            faceCount: 50,
            submeshes: [],
            bones: [],
            rigidBodies: [],
          },
          disclaimer: '',
        }}
        loading={false}
        error={null}
        activeSourceTab="blend_glb"
        previewSources={{
          commitId: 'c-bl-1',
          assetId: 'asset-bl',
          branchName: 'main',
          versionLabel: 'v1.2',
          canGenerateGlbOnServer: false,
          pmxFiles: [],
          blendFiles: [
            {
              fileId: 'f-bl-1',
              relPath: 'model.blend',
              fileName: 'model.blend',
              blake3Hash: 'a'.repeat(64),
              rawSize: 1024,
              isPrimary: true,
              availableInVault: true,
              glbPreview: null,
            },
          ],
          linkedShadows: [],
          upstreamSource: null,
        }}
      />,
    );
    expect(screen.queryByText(/坐标系：PMX\(LH\)/)).not.toBeInTheDocument();
  });

  it('CreateBranchModal and BranchSyncModal support declarative AssemblyRecipeV1, per-slot hideBaseObjects, and verification status', async () => {
    const onSubmitComposed = vi.fn().mockResolvedValue(undefined);
    render(
      <CreateBranchModal
        open={true}
        onClose={vi.fn()}
        assetName="基础素体"
        baseCommit={COMMITS[1]}
        existingNames={['main']}
        availableBaseBranches={['main']}
        parts={SAMPLE_PARTS}
        submitting={false}
        initialMode="composed"
        onSubmit={vi.fn()}
        onSubmitComposed={onSubmitComposed}
      />,
    );

    fireEvent.change(screen.getByPlaceholderText(/hair\/披发/), {
      target: { value: 'outfit/exact-test' },
    });
    fireEvent.click(screen.getByRole('button', { name: /睡衣上衣L2/ }));
    fireEvent.change(screen.getByPlaceholderText(/hideBaseObjects/), {
      target: { value: 'Base_Inner' },
    });

    const createRecipe = screen.getByTestId('create-branch-recipe-editor');
    fireEvent.click(within(createRecipe).getByRole('button', { name: /装配配方（高级）/ }));
    fireEvent.change(within(createRecipe).getByLabelText('装配模式'), {
      target: { value: 'exact_restore' },
    });
    fireEvent.change(within(createRecipe).getByLabelText('材质绘制顺序'), {
      target: { value: 'slot:body, slot:top' },
    });
    fireEvent.click(screen.getByRole('button', { name: '创建部件派生分支' }));

    await waitFor(() => {
      expect(onSubmitComposed).toHaveBeenCalledTimes(1);
    });
    expect(onSubmitComposed.mock.calls[0][0].recipe).toMatchObject({
      mode: 'exact_restore',
      blender: { armatureMergePolicy: 'merge_incremental_bones' },
      pmx: { materialDrawOrder: ['slot:body', 'slot:top'] },
      slots: {
        top: expect.objectContaining({ hideBaseObjects: ['Base_Inner'] }),
      },
    });

    // BranchSyncModal displays exactRestoreEligible and verification status in sync tab
    const previewRes: BranchSyncPreviewResponse = {
      compositionId: 'comp-hair-1',
      assetId: 'asset-base',
      branchName: 'hair/披发',
      baseAssetId: 'asset-base',
      baseBranchName: 'main',
      effectiveComposeMode: 'pmx_assemble',
      exactRestoreEligible: true,
      canSync: true,
      requiresDesktopRebuild: false,
      fileChanges: [],
      conflicts: [],
      slotUpdates: [],
      warnings: [],
    };
    render(
      <BranchSyncModal
        open={true}
        initialTab="sync"
        onClose={vi.fn()}
        assetId="asset-base"
        assetName="基础素体"
        composition={{
          ...DERIVED_COMP_OUTDATED,
          lastSyncReport: {
            exactRestoreAttempted: true,
            exactRestoreVerified: true,
            sourceBlake3: 'a'.repeat(64),
            outputBlake3: 'a'.repeat(64),
          },
        }}
        availableBaseBranches={['main']}
        parts={SAMPLE_PARTS}
        onPreviewSync={vi.fn().mockResolvedValue(previewRes)}
        onExecuteSync={vi.fn().mockResolvedValue({
          compositionId: 'comp-hair-1',
          branchName: 'hair/披发',
          status: 'synced',
          warnings: [],
          message: 'ok',
        } satisfies BranchSyncResult)}
        onSaveComposition={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId('branch-sync-exact-eligible')).toHaveTextContent('支持无损精确还原');
      expect(screen.getByTestId('branch-sync-verification-status')).toHaveTextContent('上次精确还原校验通过');
    });
  });

  it('preserves advanced CLI/MCP recipe fields, clears hideBaseObjects, merges multi-slot overrides, and resets localSyncResult across compositions', async () => {
    const richRecipe = {
      schemaVersion: 1,
      mode: 'exact_restore' as const,
      baseSlot: 'body',
      strictExactRestore: true,
      blender: {
        armatureMergePolicy: 'merge_incremental_bones' as const,
        hideBaseObjects: ['Base_Old'],
        boneRemapMap: { SrcBone: 'DstBone' },
        preservePhysicsHelpers: true,
        verify: {
          checkDrivers: true,
          checkShapeKeys: true,
          poseTestBones: ['Arm_L'],
          referenceBlendPath: 'F:\\refs\\base.blend',
          maxVertexDelta: 0.0002,
        },
      },
      pmx: {
        materialDrawOrder: ['slot:body'],
        modelInfo: {
          preserveFromBase: true,
          nameJp: '元モデル',
          nameEn: 'OriginalModel',
          commentEn: 'EnglishNote',
        },
        texturePolicy: 'preserve_aliases' as const,
        displayFramePolicy: 'merge_by_name' as const,
        extraAssetPaths: ['hair_flow.png'],
      },
      slots: {
        hair: {
          hideBaseObjects: ['Base_Hair'],
          stripBaseMaterials: ['Hair_Old'],
          armatureMergePolicy: 'keep_separate' as const,
          boneRemapMap: { HairRoot: 'Head' },
          allowTextureRewrite: false,
          overlayPaths: ['overlay/hair.png'],
          extraOptions: { customFlag: 42 },
        },
      },
      hooks: {
        preMerge: 'pre_hook.py',
        postMerge: 'post_hook.py',
      },
    };

    const onSaveComposition = vi.fn().mockResolvedValue(undefined);
    const { rerender } = render(
      <BranchSyncModal
        open={true}
        initialTab="config"
        onClose={vi.fn()}
        assetId="asset-base"
        assetName="基础素体"
        composition={{
          ...DERIVED_COMP_OUTDATED,
          recipe: richRecipe,
        }}
        availableBaseBranches={['main']}
        parts={SAMPLE_PARTS}
        onPreviewSync={vi.fn().mockResolvedValue({
          compositionId: 'comp-hair-1',
          assetId: 'asset-base',
          branchName: 'hair/披发',
          baseAssetId: 'asset-base',
          baseBranchName: 'main',
          effectiveComposeMode: 'pmx_assemble',
          canSync: true,
          requiresDesktopRebuild: false,
          fileChanges: [],
          conflicts: [],
          slotUpdates: [],
          warnings: [],
        })}
        onExecuteSync={vi.fn().mockResolvedValue({
          compositionId: 'comp-hair-1',
          branchName: 'hair/披发',
          status: 'synced',
          warnings: [],
          message: 'ok',
          exactRestoreAttempted: true,
          exactRestoreVerified: true,
        })}
        onSaveComposition={onSaveComposition}
      />,
    );

    // Clear hideBaseObjects and stripBaseMaterials on the hair slot
    fireEvent.change(screen.getByDisplayValue('Base_Hair'), { target: { value: '' } });
    fireEvent.change(screen.getByDisplayValue('Hair_Base'), { target: { value: '' } });

    fireEvent.click(screen.getByRole('button', { name: '保存部件层配置' }));
    await waitFor(() => {
      expect(onSaveComposition).toHaveBeenCalledTimes(1);
    });

    const savedRecipe = onSaveComposition.mock.calls[0][0].recipe;
    // Unedited CLI/MCP fields must survive intact
    expect(savedRecipe.hooks).toEqual({ preMerge: 'pre_hook.py', postMerge: 'post_hook.py' });
    expect(savedRecipe.blender.boneRemapMap).toEqual({ SrcBone: 'DstBone' });
    expect(savedRecipe.blender.verify).toMatchObject({
      poseTestBones: ['Arm_L'],
      referenceBlendPath: 'F:\\refs\\base.blend',
      maxVertexDelta: 0.0002,
    });
    expect(savedRecipe.pmx.modelInfo).toMatchObject({
      nameJp: '元モデル',
      nameEn: 'OriginalModel',
      commentEn: 'EnglishNote',
    });
    // Cleared hideBaseObjects & stripBaseMaterials actually cleared, while slot advanced fields survive
    expect(savedRecipe.slots.hair).toMatchObject({
      hideBaseObjects: [],
      stripBaseMaterials: [],
      armatureMergePolicy: 'keep_separate',
      boneRemapMap: { HairRoot: 'Head' },
      allowTextureRewrite: false,
      overlayPaths: ['overlay/hair.png'],
      extraOptions: { customFlag: 42 },
    });

    // Multi-slot override merge check (CreateBranchModal)
    const earA: PartItem = { ...SAMPLE_PARTS[0], id: 'ear-a', occurrenceId: 'ear-a', slot: 'ears', displayName: '左耳', partAssetId: null, partCommitId: null };
    const earB: PartItem = { ...SAMPLE_PARTS[0], id: 'ear-b', occurrenceId: 'ear-b', slot: 'ears', displayName: '右耳', partAssetId: null, partCommitId: null };
    const onSubmitComposed = vi.fn().mockResolvedValue(undefined);
    const createView = render(
      <CreateBranchModal
        open={true}
        onClose={vi.fn()}
        assetName="基础素体"
        baseCommit={COMMITS[1]}
        existingNames={['main']}
        availableBaseBranches={['main']}
        parts={[earA, earB]}
        submitting={false}
        initialMode="composed"
        onSubmit={vi.fn()}
        onSubmitComposed={onSubmitComposed}
      />,
    );
    const createModal = createView.container;
    fireEvent.change(within(createModal).getByPlaceholderText(/hair\/披发/), { target: { value: 'ears/dual' } });
    fireEvent.click(within(createModal).getByRole('button', { name: /左耳/ }));
    fireEvent.click(within(createModal).getByRole('button', { name: /右耳/ }));
    const hideInputs = within(createModal).getAllByPlaceholderText(/hideBaseObjects/);
    fireEvent.change(hideInputs[0], { target: { value: 'Hide_A, Shared' } });
    fireEvent.change(hideInputs[1], { target: { value: 'Hide_B, Shared' } });
    fireEvent.click(within(createModal).getByRole('button', { name: '创建部件派生分支' }));
    await waitFor(() => {
      expect(onSubmitComposed).toHaveBeenCalledTimes(1);
    });
    expect(onSubmitComposed.mock.calls[0][0].recipe.slots.ears.hideBaseObjects).toEqual([
      'Hide_A',
      'Shared',
      'Hide_B',
    ]);

    // Switching composition resets stale localSyncResult so verification banner does not leak
    rerender(
      <BranchSyncModal
        open={true}
        initialTab="sync"
        onClose={vi.fn()}
        assetId="asset-base"
        assetName="基础素体"
        composition={{
          ...DERIVED_COMP_OUTDATED,
          id: 'comp-other-2',
          branchName: 'outfit/other',
          lastSyncReport: null,
        }}
        availableBaseBranches={['main']}
        parts={SAMPLE_PARTS}
        onPreviewSync={vi.fn().mockResolvedValue({
          compositionId: 'comp-other-2',
          assetId: 'asset-base',
          branchName: 'outfit/other',
          baseAssetId: 'asset-base',
          baseBranchName: 'main',
          effectiveComposeMode: 'file_overlay',
          canSync: true,
          requiresDesktopRebuild: false,
          fileChanges: [],
          conflicts: [],
          slotUpdates: [],
          warnings: [],
        })}
        onExecuteSync={vi.fn()}
        onSaveComposition={onSaveComposition}
      />,
    );
    await waitFor(() => {
      expect(screen.queryByTestId('branch-sync-verification-status')).not.toBeInTheDocument();
    });
  });
});
