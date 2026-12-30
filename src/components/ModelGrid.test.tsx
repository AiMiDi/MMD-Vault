import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { ModelGrid } from './ModelGrid';
import type { VariantSummary } from '../types/models';

const SAMPLE_VARIANT: VariantSummary = {
  id: 'var-1',
  assetId: 'asset-taiho',
  skinId: 'skin-1',
  characterId: 'char-1',
  characterName: '大凤',
  skinName: '素体',
  name: '大凤_素体',
  workDir: 'F:\\blender\\大凤\\素体',
  activeVersionId: 'ver-1',
  currentVersionLabel: 'v1.2',
  isRelease: true,
  versionCount: 2,
  savePointsCount: 0,
  hasSavePoints: false,
  thumbnailPath: '/api/blobs/thumb-1',
  tags: [],
  pmxStats: {
    vertexCount: 12000,
    materialCount: 10,
    boneCount: 120,
    morphCount: 20,
    rigidBodyCount: 40,
    jointCount: 30,
    textureCount: 5,
  },
  fileCounts: {
    blend: 1,
    pmx: 1,
    texture: 5,
    md: 0,
    vmd: 0,
    thumbnail: 1,
    other: 0,
  },
  latestMessage: '更新权重',
  availability: 'archived',
  createdAt: '2026-12-28T08:00:00Z',
  updatedAt: '2026-12-29T08:00:00Z',
};

describe('ModelGrid thumbnails toggle & pin-to-local-cache controls', () => {
  it('mounts 0 <img> elements when showThumbnails is false and toggles cleanly', async () => {
    const user = userEvent.setup();
    const onToggleShowThumbnails = vi.fn();

    const { rerender } = render(
      <ModelGrid
        breadcrumb={['大凤']}
        variants={[SAMPLE_VARIANT]}
        selectedVariantId={null}
        onSelectVariant={() => undefined}
        sortKey="gallery"
        onSortChange={() => undefined}
        cardSize="medium"
        onCardSizeChange={() => undefined}
        workspaceRoot="F:\\blender"
        scanning={false}
        generatingThumbs={false}
        onScanWorkspace={() => undefined}
        hasActiveSearchOrFilter={false}
        onResetFilters={() => undefined}
        showThumbnails={false}
        onToggleShowThumbnails={onToggleShowThumbnails}
      />,
    );

    expect(screen.queryAllByRole('img')).toHaveLength(0);
    const toggleBtn = screen.getByTestId('toggle-thumbnails-btn');
    expect(toggleBtn).toHaveTextContent('显示缩略图');
    await user.click(toggleBtn);
    expect(onToggleShowThumbnails).toHaveBeenCalledTimes(1);

    rerender(
      <ModelGrid
        breadcrumb={['大凤']}
        variants={[SAMPLE_VARIANT]}
        selectedVariantId={null}
        onSelectVariant={() => undefined}
        sortKey="gallery"
        onSortChange={() => undefined}
        cardSize="medium"
        onCardSizeChange={() => undefined}
        workspaceRoot="F:\\blender"
        scanning={false}
        generatingThumbs={false}
        onScanWorkspace={() => undefined}
        hasActiveSearchOrFilter={false}
        onResetFilters={() => undefined}
        showThumbnails
        onToggleShowThumbnails={onToggleShowThumbnails}
      />,
    );

    expect(screen.getAllByRole('img')).toHaveLength(1);
    expect(screen.getByTestId('toggle-thumbnails-btn')).toHaveTextContent('隐藏缩略图');
  });

  it('invokes pin-to-cache callbacks for card and directory without triggering card select', async () => {
    const user = userEvent.setup();
    const onSelectVariant = vi.fn();
    const onTogglePinModelCache = vi.fn();
    const onPinCurrentDirectoryToCache = vi.fn();

    render(
      <ModelGrid
        breadcrumb={['大凤']}
        variants={[SAMPLE_VARIANT]}
        selectedVariantId={null}
        onSelectVariant={onSelectVariant}
        sortKey="gallery"
        onSortChange={() => undefined}
        cardSize="medium"
        onCardSizeChange={() => undefined}
        workspaceRoot="F:\\blender"
        scanning={false}
        generatingThumbs={false}
        onScanWorkspace={() => undefined}
        hasActiveSearchOrFilter={false}
        onResetFilters={() => undefined}
        canPinLocalCache
        pinnedAssetIds={new Set()}
        pinnedCharacters={new Set()}
        onTogglePinModelCache={onTogglePinModelCache}
        onPinCurrentDirectoryToCache={onPinCurrentDirectoryToCache}
        currentDirectoryLabel="大凤"
        showThumbnails={false}
      />,
    );

    await user.click(screen.getByTestId('grid-pin-dir-cache-btn'));
    expect(onPinCurrentDirectoryToCache).toHaveBeenCalledTimes(1);
    expect(onSelectVariant).not.toHaveBeenCalled();

    await user.click(screen.getByTestId('card-pin-cache-var-1'));
    expect(onTogglePinModelCache).toHaveBeenCalledWith(SAMPLE_VARIANT);
    expect(onSelectVariant).not.toHaveBeenCalled();
  });

  it('renders search box and filter chips inside toolbar with Ctrl+K, Escape, clear, and nowrap chips', async () => {
    const user = userEvent.setup();
    const onSearchChange = vi.fn();
    const onQuickFilterChange = vi.fn();

    const { rerender } = render(
      <ModelGrid
        breadcrumb={['全部模型']}
        variants={[SAMPLE_VARIANT]}
        selectedVariantId={null}
        onSelectVariant={() => undefined}
        sortKey="gallery"
        onSortChange={() => undefined}
        cardSize="medium"
        onCardSizeChange={() => undefined}
        workspaceRoot="F:\\blender"
        scanning={false}
        generatingThumbs={false}
        onScanWorkspace={() => undefined}
        hasActiveSearchOrFilter={false}
        onResetFilters={() => undefined}
        searchQuery=""
        onSearchChange={onSearchChange}
        quickFilter="all"
        onQuickFilterChange={onQuickFilterChange}
      />,
    );

    const searchInput = screen.getByTestId('library-search-input');
    expect(searchInput).toHaveAttribute('aria-label', '搜索模型');
    expect(screen.getByText('Ctrl+K')).toBeInTheDocument();

    // Ctrl+K focuses search input
    await user.keyboard('{Control>}k{/Control}');
    expect(searchInput).toHaveFocus();

    // Typing triggers onSearchChange
    await user.type(searchInput, '大');
    expect(onSearchChange).toHaveBeenCalledWith('大');

    // Escape blurs when empty
    await user.keyboard('{Escape}');
    expect(searchInput).not.toHaveFocus();

    // All 6 filter chips exist with whitespace-nowrap shrink-0 and fire onQuickFilterChange
    const chipsGroup = screen.getByTestId('library-filter-chips');
    const expectedLabels = ['全部', '含 PMX', '含 Blend', '待补图', '仅正式版', '含 SavePoints'];
    for (const label of expectedLabels) {
      const btn = within(chipsGroup).getByRole('button', { name: label });
      expect(btn.className).toContain('whitespace-nowrap');
      expect(btn.className).toContain('shrink-0');
    }
    expect(within(chipsGroup).getByRole('button', { name: '全部' })).toHaveAttribute(
      'aria-pressed',
      'true',
    );
    await user.click(within(chipsGroup).getByRole('button', { name: '待补图' }));
    expect(onQuickFilterChange).toHaveBeenCalledWith('missingCover');

    // Rerender with active searchQuery to test clear button and Escape clearing
    rerender(
      <ModelGrid
        breadcrumb={['全部模型']}
        variants={[SAMPLE_VARIANT]}
        selectedVariantId={null}
        onSelectVariant={() => undefined}
        sortKey="gallery"
        onSortChange={() => undefined}
        cardSize="medium"
        onCardSizeChange={() => undefined}
        workspaceRoot="F:\\blender"
        scanning={false}
        generatingThumbs={false}
        onScanWorkspace={() => undefined}
        hasActiveSearchOrFilter={true}
        onResetFilters={() => undefined}
        searchQuery="大凤"
        onSearchChange={onSearchChange}
        quickFilter="missingCover"
        onQuickFilterChange={onQuickFilterChange}
      />,
    );

    expect(within(chipsGroup).getByRole('button', { name: '待补图' })).toHaveAttribute(
      'aria-pressed',
      'true',
    );
    await user.click(screen.getByTestId('library-search-clear-btn'));
    expect(onSearchChange).toHaveBeenLastCalledWith('');

    onSearchChange.mockClear();
    await user.keyboard('{Control>}k{/Control}');
    await user.keyboard('{Escape}');
    expect(onSearchChange).toHaveBeenCalledWith('');
  });

  it('renders library refresh button, calls onRefreshLibrary on click, and disables while refreshing', async () => {
    const user = userEvent.setup();
    const onRefreshLibrary = vi.fn();

    const { rerender } = render(
      <ModelGrid
        breadcrumb={['全部模型']}
        variants={[SAMPLE_VARIANT]}
        selectedVariantId={null}
        onSelectVariant={() => undefined}
        sortKey="gallery"
        onSortChange={() => undefined}
        cardSize="medium"
        onCardSizeChange={() => undefined}
        workspaceRoot="F:\\blender"
        scanning={false}
        generatingThumbs={false}
        refreshingLibrary={false}
        onScanWorkspace={() => undefined}
        onRefreshLibrary={onRefreshLibrary}
        hasActiveSearchOrFilter={false}
        onResetFilters={() => undefined}
      />,
    );

    const refreshBtn = screen.getByTestId('library-refresh-btn');
    expect(refreshBtn).toBeEnabled();
    expect(refreshBtn).toHaveTextContent('刷新');
    expect(refreshBtn).toHaveAttribute('title', '刷新模型库、分类与版本列表');
    await user.click(refreshBtn);
    expect(onRefreshLibrary).toHaveBeenCalledTimes(1);

    rerender(
      <ModelGrid
        breadcrumb={['全部模型']}
        variants={[SAMPLE_VARIANT]}
        selectedVariantId={null}
        onSelectVariant={() => undefined}
        sortKey="gallery"
        onSortChange={() => undefined}
        cardSize="medium"
        onCardSizeChange={() => undefined}
        workspaceRoot="F:\\blender"
        scanning={false}
        generatingThumbs={false}
        refreshingLibrary={true}
        onScanWorkspace={() => undefined}
        onRefreshLibrary={onRefreshLibrary}
        hasActiveSearchOrFilter={false}
        onResetFilters={() => undefined}
      />,
    );

    const busyBtn = screen.getByTestId('library-refresh-btn');
    expect(busyBtn).toBeDisabled();
    expect(busyBtn).toHaveTextContent('刷新中...');
  });
});
