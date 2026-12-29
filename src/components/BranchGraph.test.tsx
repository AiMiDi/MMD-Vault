import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { BranchGraph } from './BranchGraph';
import { ModelGrid } from './ModelGrid';
import { VersionInspector } from './VersionInspector';
import type {
  AssetGraphResponse,
  AssetRef,
  BranchCompositionSummary,
  GraphCommitNode,
  VariantDetailResponse,
  VariantSummary,
} from '../types/models';

const MULTI_BRANCH_COMMITS: GraphCommitNode[] = [
  {
    id: 'c-sleep-v1',
    parents: ['c-main-v1'],
    branchName: '睡衣',
    versionLabel: 'v1',
    message: '直接从 main/v1 派生，接入睡衣套装',
    isRelease: false,
    sourceType: 'snapshot',
    sourceRef: null,
    thumbnailPath: null,
    totalRawSize: 100_000,
    totalStoredSize: 0,
    fileCount: 15,
    pmxStats: null,
    availability: 'archived',
    branches: ['睡衣'],
    tags: [],
    createdAt: '2026-12-24T12:00:00Z',
  },
  {
    id: 'c-longhair-v1',
    parents: ['c-main-v1'],
    branchName: '长发',
    versionLabel: 'v1',
    message: '直接从 main/v1 派生，接入官方长发，排除头饰与服装',
    isRelease: false,
    sourceType: 'snapshot',
    sourceRef: null,
    thumbnailPath: null,
    totalRawSize: 120_000,
    totalStoredSize: 0,
    fileCount: 18,
    pmxStats: null,
    availability: 'archived',
    branches: ['长发'],
    tags: [],
    createdAt: '2026-12-24T11:00:00Z',
  },
  {
    id: 'c-main-v1',
    parents: [],
    branchName: 'main',
    versionLabel: 'v1',
    message: '大凤不带头素体主线 v1，完整工程',
    isRelease: true,
    sourceType: 'snapshot',
    sourceRef: null,
    thumbnailPath: null,
    totalRawSize: 150_000,
    totalStoredSize: 0,
    fileCount: 15,
    pmxStats: null,
    availability: 'archived',
    branches: ['main'],
    tags: [],
    createdAt: '2026-12-24T10:00:00Z',
  },
];

const MULTI_BRANCH_REFS: AssetRef[] = [
  {
    assetId: 'asset-taiho',
    kind: 'branch',
    name: 'main',
    targetVersionId: 'c-main-v1',
    generation: 1,
    isProtected: false,
    createdAt: '2026-12-24T10:00:00Z',
    updatedAt: '2026-12-24T10:00:00Z',
  },
  {
    assetId: 'asset-taiho',
    kind: 'branch',
    name: '长发',
    targetVersionId: 'c-longhair-v1',
    generation: 1,
    isProtected: false,
    createdAt: '2026-12-24T11:00:00Z',
    updatedAt: '2026-12-24T11:00:00Z',
  },
  {
    assetId: 'asset-taiho',
    kind: 'branch',
    name: '睡衣',
    targetVersionId: 'c-sleep-v1',
    generation: 1,
    isProtected: false,
    createdAt: '2026-12-24T12:00:00Z',
    updatedAt: '2026-12-24T12:00:00Z',
  },
];

const SAMPLE_VARIANT_WITH_PREVIEWS: VariantSummary = {
  id: 'var-taiho',
  assetId: 'asset-taiho',
  skinId: 'skin-base',
  characterId: 'char-taiho',
  characterName: '大凤',
  skinName: '素体',
  name: '大凤素体主线',
  workDir: 'F:\\blender\\taiho',
  activeVersionId: 'c-main-v1',
  currentVersionLabel: 'v1',
  isRelease: true,
  versionCount: 3,
  savePointsCount: 0,
  hasSavePoints: false,
  thumbnailPath: '/data/thumbs/taiho_1.png',
  secondaryThumbnailPath: '/data/thumbs/taiho_2.png',
  previewImages: ['/data/thumbs/taiho_1.png', '/data/thumbs/taiho_2.png'],
  tags: ['素体'],
  pmxStats: null,
  fileCounts: { blend: 1, pmx: 1, texture: 10, md: 0, vmd: 0, thumbnail: 2, other: 0 },
  latestMessage: '大凤不带头素体主线 v1',
  availability: 'archived',
  createdAt: '2026-12-24T10:00:00Z',
  updatedAt: '2026-12-24T12:00:00Z',
};

describe('BranchGraph continuous DAG & ModelGrid double-click lightbox', () => {
  it('renders a single continuous SVG DAG with distinct non-overlapping lanes and branch legend', async () => {
    const user = userEvent.setup();
    const onSelectCommit = vi.fn();

    render(
      <BranchGraph
        commits={MULTI_BRANCH_COMMITS}
        refs={MULTI_BRANCH_REFS}
        selectedCommitId="c-main-v1"
        activeVersionId="c-main-v1"
        compareMode={false}
        compareSelection={[]}
        v2Enabled={true}
        onSelectCommit={onSelectCommit}
        onToggleCompareSelection={vi.fn()}
        onCreateBranchFromCommit={vi.fn()}
      />,
    );

    const svg = screen.getByTestId('branch-graph-svg');
    expect(svg).toBeInTheDocument();

    // All three commit nodes sit on distinct horizontal lanes (main=lane 0, 睡衣=lane 1, 长发=lane 2)
    const getNodeCx = (id: string) => {
      const group = screen.getByTestId(`graph-node-dot-${id}`);
      const circles = group.querySelectorAll('circle');
      expect(circles.length).toBeGreaterThan(0);
      return Number(circles[0].getAttribute('cx'));
    };

    const mainCx = getNodeCx('c-main-v1');
    const sleepCx = getNodeCx('c-sleep-v1');
    const longhairCx = getNodeCx('c-longhair-v1');

    expect(mainCx).toBeLessThan(sleepCx);
    expect(sleepCx).toBeLessThan(longhairCx);

    // Branch legend renders all branches and jumps to branch head on click
    const legend = screen.getByTestId('branch-graph-legend');
    expect(legend).toHaveTextContent('main');
    expect(legend).toHaveTextContent('睡衣');
    expect(legend).toHaveTextContent('长发');

    await user.click(within(legend).getByRole('button', { name: '长发' }));
    expect(onSelectCommit).toHaveBeenCalledWith('c-longhair-v1');
  });

  it('routes a 2-parent merge commit cleanly without overlapping lanes', () => {
    const mergeCommits: GraphCommitNode[] = [
      {
        ...MULTI_BRANCH_COMMITS[2],
        id: 'c-merge',
        versionLabel: 'v2',
        parents: ['c-main-v1', 'c-feat-v1'],
        branches: ['main'],
        branchName: 'main',
      },
      {
        ...MULTI_BRANCH_COMMITS[1],
        id: 'c-feat-v1',
        versionLabel: 'v1-feat',
        parents: ['c-main-v1'],
        branches: ['长发'],
        branchName: '长发',
      },
      {
        ...MULTI_BRANCH_COMMITS[2],
        id: 'c-main-v1',
        versionLabel: 'v1',
        parents: [],
        branches: [],
        branchName: 'main',
      },
    ];

    render(
      <BranchGraph
        commits={mergeCommits}
        refs={[
          { ...MULTI_BRANCH_REFS[0], targetVersionId: 'c-merge' },
          { ...MULTI_BRANCH_REFS[1], targetVersionId: 'c-feat-v1' },
        ]}
        selectedCommitId="c-merge"
        activeVersionId="c-merge"
        compareMode={false}
        compareSelection={[]}
        v2Enabled={true}
        onSelectCommit={vi.fn()}
        onToggleCompareSelection={vi.fn()}
        onCreateBranchFromCommit={vi.fn()}
      />,
    );

    const svg = screen.getByTestId('branch-graph-svg');
    const paths = svg.querySelectorAll('path');
    // 3 edges (merge->main, merge->feat, feat->main) with halo/glow layers
    expect(paths.length).toBeGreaterThanOrEqual(3);

    const getNodeCx = (id: string) =>
      Number(screen.getByTestId(`graph-node-dot-${id}`).querySelector('circle')!.getAttribute('cx'));
    expect(getNodeCx('c-merge')).toBe(getNodeCx('c-main-v1'));
    expect(getNodeCx('c-feat-v1')).toBeGreaterThan(getNodeCx('c-main-v1'));
  });

  it('opens ModelPreviewLightbox when double-clicking a model preview image in ModelGrid', async () => {
    const user = userEvent.setup();
    const onSelectVariant = vi.fn();

    render(
      <ModelGrid
        breadcrumb={['模型库']}
        variants={[SAMPLE_VARIANT_WITH_PREVIEWS]}
        selectedVariantId={null}
        onSelectVariant={onSelectVariant}
        sortKey="gallery"
        onSortChange={vi.fn()}
        cardSize="medium"
        onCardSizeChange={vi.fn()}
        workspaceRoot="F:\\blender"
        scanning={false}
        generatingThumbs={false}
        onScanWorkspace={vi.fn()}
        hasActiveSearchOrFilter={false}
        onResetFilters={vi.fn()}
      />,
    );

    expect(screen.queryByTestId('model-preview-lightbox')).not.toBeInTheDocument();

    const previewImg = screen.getByAltText('大凤素体主线 预览图 1');
    await user.dblClick(previewImg);

    const dialog = screen.getByTestId('model-preview-lightbox');
    expect(dialog).toBeInTheDocument();
    expect(dialog).toHaveTextContent('大凤素体主线');
    expect(dialog).toHaveTextContent('图 1 / 2');

    // Switch to image 2 inside lightbox
    await user.click(screen.getByRole('button', { name: '下一张预览图' }));
    expect(dialog).toHaveTextContent('图 2 / 2');

    // Close via Escape key
    await user.keyboard('{Escape}');
    expect(screen.queryByTestId('model-preview-lightbox')).not.toBeInTheDocument();
  });

  it('collapses export_shadow branches onto inline source badges by default and expands to dashed rails on toggle', async () => {
    const user = userEvent.setup();
    const commitsWithShadow: GraphCommitNode[] = [
      {
        ...MULTI_BRANCH_COMMITS[0],
        id: 'c-pmx-shadow-1',
        parents: ['c-main-v1'],
        branchName: 'pmx/main',
        versionLabel: 'pmx-v1',
        message: 'PE 精调刚体导出影子',
        branches: ['pmx/main'],
      },
      {
        ...MULTI_BRANCH_COMMITS[2],
        id: 'c-main-v2',
        parents: ['c-main-v1'],
        branchName: 'main',
        versionLabel: 'v2',
        message: 'BL 源工程更新',
        branches: ['main'],
        createdAt: '2026-12-24T13:00:00Z',
      },
      {
        ...MULTI_BRANCH_COMMITS[2],
        id: 'c-main-v1',
        parents: [],
        branchName: 'main',
        versionLabel: 'v1',
        branches: [],
      },
    ];

    const refsWithShadow: AssetRef[] = [
      { ...MULTI_BRANCH_REFS[0], targetVersionId: 'c-main-v2' },
      {
        ...MULTI_BRANCH_REFS[0],
        name: 'pmx/main',
        targetVersionId: 'c-pmx-shadow-1',
      },
    ];

    const shadowComp: BranchCompositionSummary = {
      id: 'comp-shadow-1',
      assetId: 'asset-taiho',
      branchName: 'pmx/main',
      branchHeadCommitId: 'c-pmx-shadow-1',
      branchHeadLabel: 'pmx-v1',
      baseAssetId: 'asset-taiho',
      baseAssetName: '大凤素体主线',
      baseBranchName: 'main',
      baseHeadCommitId: 'c-main-v2',
      baseHeadLabel: 'v2',
      lastSyncedBaseCommitId: 'c-main-v1',
      lastSyncedBaseLabel: 'v1',
      lastSyncedBranchCommitId: 'c-pmx-shadow-1',
      composeMode: 'file_overlay',
      branchRole: 'export_shadow',
      autoSync: false,
      preserveLocalOverlays: true,
      driftStatus: 'base_updated',
      outdatedSlots: [],
      lastSyncStatus: 'synced',
      lastSyncMessage: '',
      slots: [],
      updatedAt: '2026-12-24T13:00:00Z',
    };

    render(
      <BranchGraph
        commits={commitsWithShadow}
        refs={refsWithShadow}
        branchCompositions={[shadowComp]}
        selectedCommitId="c-main-v2"
        activeVersionId="c-main-v2"
        compareMode={false}
        compareSelection={[]}
        v2Enabled={true}
        onSelectCommit={vi.fn()}
        onToggleCompareSelection={vi.fn()}
        onCreateBranchFromCommit={vi.fn()}
      />,
    );

    // Shadow commit is collapsed by default
    expect(screen.queryByTestId('commit-node-c-pmx-shadow-1')).not.toBeInTheDocument();
    expect(screen.getByTestId('inline-shadows-c-main-v1')).toHaveTextContent('PMX 影子: pmx/main');
    const toggleBtn = screen.getByTestId('toggle-shadow-branches');
    expect(toggleBtn).toHaveTextContent('显示 PMX 影子 (1)');

    // Expand shadows -> renders on dashed rail with PMX 影子 pill
    await user.click(toggleBtn);
    expect(toggleBtn).toHaveTextContent('隐藏 PMX 影子 (1)');
    expect(screen.getByTestId('commit-node-c-pmx-shadow-1')).toBeInTheDocument();
    expect(screen.getByTestId('shadow-pill-c-pmx-shadow-1')).toHaveTextContent('PMX 影子');
    const svg = screen.getByTestId('branch-graph-svg');
    expect(svg.querySelectorAll('path[data-shadow-rail="true"]').length).toBeGreaterThanOrEqual(1);
  });

  it('toggles VersionInspector between side-panel and full-page expanded 2-column layout with BranchGraph', async () => {
    const user = userEvent.setup();
    const observeSpy = vi.fn();
    const disconnectSpy = vi.fn();
    const originalResizeObserver = globalThis.ResizeObserver;

    class MockResizeObserver {
      observe = observeSpy;
      unobserve = vi.fn();
      disconnect = disconnectSpy;
    }
    globalThis.ResizeObserver = MockResizeObserver as unknown as typeof ResizeObserver;

    try {
      const detail: VariantDetailResponse = {
        variant: {
          ...SAMPLE_VARIANT_WITH_PREVIEWS,
          versionCount: MULTI_BRANCH_COMMITS.length,
        },
        versions: MULTI_BRANCH_COMMITS.map((c) => ({
          id: c.id,
          variantId: SAMPLE_VARIANT_WITH_PREVIEWS.id,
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

      const graph: AssetGraphResponse = {
        asset: {
          id: 'asset-taiho',
          kind: 'model',
          name: SAMPLE_VARIANT_WITH_PREVIEWS.name,
          legacyVariantId: SAMPLE_VARIANT_WITH_PREVIEWS.id,
          origin: 'workspace_scan',
          status: 'active',
          workspaceId: null,
          workDir: SAMPLE_VARIANT_WITH_PREVIEWS.workDir,
          availability: 'archived',
          createdAt: '2026-12-24T10:00:00Z',
          updatedAt: '2026-12-24T12:00:00Z',
        },
        commits: MULTI_BRANCH_COMMITS,
        refs: MULTI_BRANCH_REFS,
        branchCompositions: [],
        dependentBranches: [],
      };

      render(
        <VersionInspector
          onClose={vi.fn()}
          variant={SAMPLE_VARIANT_WITH_PREVIEWS}
          detail={detail}
          graph={graph}
          v2Enabled={true}
          loading={false}
          selectedVersionId="c-main-v1"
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

      const aside = screen.getByRole('complementary');
      expect(aside).toHaveAttribute('data-expanded', 'false');
      expect(screen.getByTestId('inspector-expand-toggle')).toHaveTextContent('放大到当前页');
      expect(screen.queryByTestId('inspector-graph-column')).not.toBeInTheDocument();
      expect(screen.queryByTestId('inspector-details-column')).not.toBeInTheDocument();
      expect(observeSpy).toHaveBeenCalled();

      observeSpy.mockClear();

      // Expand to full-page 2-column layout
      await user.click(screen.getByTestId('inspector-expand-toggle'));

      expect(aside).toHaveAttribute('data-expanded', 'true');
      expect(screen.getByTestId('inspector-expand-toggle')).toHaveTextContent('还原侧栏');

      const graphCol = screen.getByTestId('inspector-graph-column');
      const detailsCol = screen.getByTestId('inspector-details-column');
      expect(graphCol).toBeInTheDocument();
      expect(detailsCol).toBeInTheDocument();

      // BranchGraph lives inside left spacious column, preview & selected version live inside right column
      expect(within(graphCol).getByTestId('branch-graph-svg')).toBeInTheDocument();
      expect(within(graphCol).getByTestId('branch-graph-legend')).toBeInTheDocument();
      expect(within(detailsCol).getByTestId('inspector-dual-preview')).toBeInTheDocument();
      expect(within(detailsCol).getByTestId('inspector-selected-version-card')).toBeInTheDocument();

      // ResizeObserver cleanly re-attaches when switching into expanded mode
      expect(observeSpy).toHaveBeenCalled();

      // Restore side-panel mode
      await user.click(screen.getByTestId('inspector-expand-toggle'));
      expect(aside).toHaveAttribute('data-expanded', 'false');
      expect(screen.getByTestId('inspector-expand-toggle')).toHaveTextContent('放大到当前页');
      expect(screen.queryByTestId('inspector-graph-column')).not.toBeInTheDocument();
      expect(screen.queryByTestId('inspector-details-column')).not.toBeInTheDocument();
      expect(screen.getByTestId('branch-graph-svg')).toBeInTheDocument();
    } finally {
      globalThis.ResizeObserver = originalResizeObserver;
    }
  });

  it('renders placeholder, uploading, and remote_stub badges and fires hydrate callback', async () => {
    const user = userEvent.setup();
    const onHydrateCommit = vi.fn();

    const syncCommits: GraphCommitNode[] = [
      {
        ...MULTI_BRANCH_COMMITS[2],
        id: 'c-placeholder',
        versionLabel: 'v2-ph',
        syncState: 'placeholder',
        originNodeName: 'studio-win',
        uploadedFiles: 2,
        totalFiles: 5,
        branches: ['main'],
        tags: [],
      },
      {
        ...MULTI_BRANCH_COMMITS[2],
        id: 'c-uploading',
        versionLabel: 'v3-up',
        parents: ['c-placeholder'],
        syncState: 'uploading',
        originNodeName: 'laptop',
        uploadedFiles: 3,
        totalFiles: 4,
        uploadedBytes: 750,
        totalBytes: 1000,
        branches: [],
        tags: [],
      },
      {
        ...MULTI_BRANCH_COMMITS[2],
        id: 'c-stub',
        versionLabel: 'v4-stub',
        parents: ['c-uploading'],
        syncState: 'remote_stub',
        originNodeName: 'home-nas',
        branches: [],
        tags: [],
      },
    ];

    render(
      <BranchGraph
        commits={syncCommits}
        refs={[]}
        selectedCommitId="c-stub"
        activeVersionId="c-placeholder"
        compareMode={false}
        compareSelection={[]}
        v2Enabled={true}
        onSelectCommit={vi.fn()}
        onToggleCompareSelection={vi.fn()}
        onCreateBranchFromCommit={vi.fn()}
        onHydrateCommit={onHydrateCommit}
      />,
    );

    const phBadge = screen.getByTestId('commit-sync-badge-c-placeholder');
    expect(phBadge).toHaveTextContent('待上传占位 (2/5)');
    expect(phBadge).toHaveAttribute('title', '来源节点：studio-win');

    const upBadge = screen.getByTestId('commit-sync-badge-c-uploading');
    expect(upBadge).toHaveTextContent('上传中 75%');

    const stubBadge = screen.getByTestId('commit-sync-badge-c-stub');
    expect(stubBadge).toHaveTextContent('远端元数据（未拉取本体）');

    await user.click(screen.getByTestId('commit-hydrate-btn-c-stub'));
    expect(onHydrateCommit).toHaveBeenCalledWith('c-stub');
  });

  it('renders VersionInspector hydrate banner for selected remote_stub commit', async () => {
    const user = userEvent.setup();
    const onHydrateCommit = vi.fn();

    const stubCommit: GraphCommitNode = {
      ...MULTI_BRANCH_COMMITS[2],
      id: 'c-stub-insp',
      versionLabel: 'v9-remote',
      syncState: 'remote_stub',
      originNodeName: 'nas-primary',
      branches: ['main'],
      tags: [],
    };
    const stubGraph: AssetGraphResponse = {
      asset: {
        id: 'asset-taiho',
        kind: 'model',
        name: '大凤素体主线',
        legacyVariantId: 'var-taiho',
        origin: 'nas_mirror',
        status: 'active',
        workspaceId: null,
        createdAt: '2026-12-24T10:00:00Z',
        updatedAt: '2026-12-24T12:00:00Z',
      },
      refs: [],
      commits: [stubCommit],
    };
    const stubDetail: VariantDetailResponse = {
      variant: SAMPLE_VARIANT_WITH_PREVIEWS,
      versions: [],
      currentFiles: [],
      workingFiles: [],
      savePoints: [],
    };

    render(
      <VersionInspector
        variant={SAMPLE_VARIANT_WITH_PREVIEWS}
        detail={stubDetail}
        graph={stubGraph}
        v2Enabled={true}
        loading={false}
        selectedVersionId="c-stub-insp"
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
        onHydrateCommit={onHydrateCommit}
      />,
    );

    const banner = screen.getByTestId('inspector-sync-banner-remote-stub');
    expect(banner).toHaveTextContent('远端元数据（未拉取本体）');
    expect(banner).toHaveTextContent('nas-primary');

    await user.click(screen.getByTestId('inspector-hydrate-btn'));
    expect(onHydrateCommit).toHaveBeenCalledWith('c-stub-insp');
  });
});
