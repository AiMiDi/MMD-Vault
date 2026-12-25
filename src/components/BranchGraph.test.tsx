import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { BranchGraph } from './BranchGraph';
import { ModelGrid } from './ModelGrid';
import type {
  AssetRef,
  BranchCompositionSummary,
  GraphCommitNode,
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
});
