import { describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { buildDemoParts, buildDemoSavedAssemblies, buildDemoCategories, buildDemoMediaTracks, buildDemoPreview3d, buildDemoReferences, buildDemoReferenceVersionDetail, buildDemoReferenceVersions, buildDemoResolveAssembly } from '../data/wave3DemoData';
import { DEMO_LIBRARY, buildDemoVariantDetail, buildDemoAssetGraph } from '../data/demoData';
import { matchesLibraryScope } from '../App';
import { MediaStudioView, type MediaAssetOption } from './MediaStudioView';
import { ModelGrid } from './ModelGrid';
import { OutfitBuilderView } from './OutfitBuilderView';
import { PartsWardrobeView } from './PartsWardrobeView';
import { ReferenceGalleryView } from './ReferenceGalleryView';
import { Sidebar } from './Sidebar';
import { StorageStatsView } from './StorageStatsView';
import { TopHeader } from './TopHeader';
import { VersionInspector } from './VersionInspector';
import { Preview3DModal } from './modals/Preview3DModal';
import { PruneHistoryModal } from './modals/PruneHistoryModal';
import { SettingsModal } from './modals/SettingsModal';
import { DEFAULT_PART_SLOTS } from '../utils/partSlots';
import type {
  AppSettings,
  AssemblySlotInput,
  DeleteVersionsReport,
  DeleteVersionsRequest,
  GcV2Report,
  JobStatusRecord,
  PartItem,
  PartSlotDefinition,
  StorageStatsResponse,
} from '../types/models';

describe('Wave 3 (M4-M9) & Custom Library Groups Workflows', () => {
  it('M4 PartsWardrobeView filters parts, saves manual binding edits, and triggers L2 extraction', async () => {
    const parts = buildDemoParts();
    const onUpdateBinding = vi.fn().mockResolvedValue(undefined);
    const onExtractPart = vi.fn().mockResolvedValue(undefined);
    const onSendToOutfit = vi.fn();

    render(
      <PartsWardrobeView
        parts={parts}
        loading={false}
        indexing={false}
        canIndexCurrent={true}
        currentCommitLabel="睡衣 v1.4"
        onRefresh={vi.fn()}
        onIndexCurrentCommit={vi.fn()}
        onUpdateBinding={onUpdateBinding}
        onExtractPart={onExtractPart}
        onSendToOutfit={onSendToOutfit}
      />,
    );

    // Filter to 发型 slot
    fireEvent.click(screen.getByRole('button', { name: '发型' }));
    const hairPart = parts.find((p) => p.slot === 'hair')!;
    expect(screen.getByText(hairPart.displayName)).toBeInTheDocument();

    // Open inline manual binding editor and update name + groupKey
    const editBtn = screen.getByTitle('重命名、改槽位或手动分组（重扫保留人工绑定）');
    fireEvent.click(editBtn);

    const editor = screen.getByTestId(`part-editor-${hairPart.id}`);
    fireEvent.change(within(editor).getByPlaceholderText('显示名称'), {
      target: { value: '双辫长发-人工纠偏版' },
    });
    fireEvent.change(within(editor).getByPlaceholderText('分组键 (groupKey)'), {
      target: { value: 'anchorage-hair-v2' },
    });
    fireEvent.click(within(editor).getByRole('button', { name: '保存绑定' }));

    await waitFor(() => {
      expect(onUpdateBinding).toHaveBeenCalledWith(hairPart.id, {
        displayName: '双辫长发-人工纠偏版',
        slot: 'hair',
        groupKey: 'anchorage-hair-v2',
        reviewState: 'confirmed',
      });
    });

    // Trigger L2 part extraction
    fireEvent.click(screen.getByRole('button', { name: '提取为独立部件 (L2)' }));
    await waitFor(() => {
      expect(onExtractPart).toHaveBeenCalledWith(hairPart);
    });
  });

  it('M5 MediaStudioView switches standalone VMD/WAV projects, surfaces same-name BLAKE3 conflict, adjusts integer offsetUs, and saves tracks', async () => {
    const media = buildDemoMediaTracks();
    const onSaveTracks = vi.fn().mockResolvedValue(undefined);
    const onDownloadCategory = vi.fn();
    const onSelectMediaAsset = vi.fn();
    const standaloneMediaAssets = [
      {
        id: media.assetId,
        kind: 'motion',
        name: '演示动作与音频',
        legacyVariantId: null,
        origin: 'workspace_scan',
        status: 'active',
        workspaceId: null,
        workDir: 'F:\\blender\\演示动作与音频',
        createdAt: '2026-12-16T00:00:00Z',
        updatedAt: '2026-12-16T00:00:00Z',
      },
      {
        id: 'asset-audio-ost',
        kind: 'audio',
        name: '港区配乐原曲集',
        legacyVariantId: null,
        origin: 'workspace_scan',
        status: 'active',
        workspaceId: null,
        workDir: 'F:\\blender\\港区配乐原曲集',
        createdAt: '2026-12-16T00:00:00Z',
        updatedAt: '2026-12-16T00:00:00Z',
      },
    ];

    render(
      <MediaStudioView
        data={media}
        loading={false}
        mediaAssets={standaloneMediaAssets}
        selectedMediaAssetId={media.assetId}
        onSelectMediaAsset={onSelectMediaAsset}
        onRefresh={vi.fn()}
        onSaveTracks={onSaveTracks}
        onDownloadCategory={onDownloadCategory}
      />,
    );

    // Standalone VMD/WAV project selector renders both projects and switches cleanly (#119)
    const selector = screen.getByTestId('media-asset-selector');
    expect(within(selector).getByText('演示动作与音频')).toBeInTheDocument();
    fireEvent.click(within(selector).getByRole('button', { name: /港区配乐原曲集/ }));
    expect(onSelectMediaAsset).toHaveBeenCalledWith('asset-audio-ost');

    // Same-name-conflict warning must be visible
    expect(screen.getByText('同名异内容')).toBeInTheDocument();

    // Adjust first motion track offset by +2 frames (0 -> 33,333 -> 66,666 µs)
    const firstTrack = screen.getByTestId('media-track-trk-dancer-a');
    fireEvent.click(within(firstTrack).getByRole('button', { name: '+1帧' }));
    fireEvent.click(within(firstTrack).getByRole('button', { name: '+1帧' }));

    // Adopt the second pairing candidate explicitly
    const pairingList = screen.getByTestId('audio-pairing-list');
    const adoptButtons = within(pairingList).getAllByRole('button', { name: /采纳此配对|已选定此音频/ });
    fireEvent.click(adoptButtons[1]);

    // Save new commit with integer offsetUs
    fireEvent.change(
      screen.getByPlaceholderText(/填写新版本备注/),
      { target: { value: '校准人声起始偏移 +1 帧' } },
    );
    fireEvent.click(screen.getByRole('button', { name: '保存配对与偏移为新版本' }));

    await waitFor(() => {
      expect(onSaveTracks).toHaveBeenCalledTimes(1);
    });
    const req = onSaveTracks.mock.calls[0][0];
    expect(req.audioFileId).toBe('f-wav-2');
    const savedMotion = req.tracks.find((t: { id: string }) => t.id === 'trk-dancer-a');
    expect(Number.isInteger(savedMotion.offsetUs)).toBe(true);
    expect(savedMotion.offsetUs).toBe(66_666);
  });

  it('M6 Preview3DModal disables heatmap on topology mismatch and toggles viewer overlays safely in jsdom', async () => {
    const demo3d = buildDemoPreview3d('ver-ac-14', 'ver-ac-12');
    const mismatched = {
      ...demo3d,
      vertexDiff: {
        topologyMatched: false,
        coveragePct: 42,
        reason: '顶点数从 82,400 变更为 85,240，拓扑不一致',
        changedVertexCount: 0,
        weightChangedCount: 0,
        positionChangedCount: 0,
      },
    };

    const { rerender } = render(
      <Preview3DModal
        open={true}
        onClose={vi.fn()}
        titleSubtitle="睡衣 · v1.4 对比 v1.2"
        data={mismatched}
        loading={false}
        error={null}
      />,
    );

    // Topology mismatch banner is shown & heatmap toggle strictly disabled
    expect(screen.getByTestId('preview3d-topology-mismatch')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '差异热力图' })).toBeDisabled();
    expect(screen.getByTestId('preview3d-disclaimer')).toBeInTheDocument();

    // Toggling wireframe / bones / rigid bodies works cleanly without WebGL crash
    fireEvent.click(screen.getByRole('button', { name: '线框' }));
    fireEvent.click(screen.getByRole('button', { name: '骨骼' }));
    fireEvent.click(screen.getByRole('button', { name: '刚体' }));

    // Re-render with matched topology -> heatmap button becomes enabled
    rerender(
      <Preview3DModal
        open={true}
        onClose={vi.fn()}
        titleSubtitle="睡衣 · v1.4 对比 v1.2"
        data={demo3d}
        loading={false}
        error={null}
      />,
    );

    expect(screen.queryByTestId('preview3d-topology-mismatch')).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: '差异热力图' })).not.toBeDisabled();
  });

  it('M7/M8/M9 OutfitBuilderView blocks L3 build when incompatible while keeping L2 sources enabled, and supports cancelling active jobs', async () => {
    const parts = buildDemoParts();
    const l1OnlySlots: AssemblySlotInput[] = [
      {
        slot: 'outfit',
        assetId: 'asset-merged-l1',
        commitId: 'commit-l1',
        assetName: '未拆分整套合并网格',
        versionLabel: 'v1.0',
        characterName: '安克雷奇',
        level: 'L1',
      },
    ];
    const incompatibleResolved = buildDemoResolveAssembly({
      name: '冲突测试搭配',
      slots: l1OnlySlots,
      requestedOutputs: ['sources', 'pmx', 'blend'],
    });

    const onBuildAssembly = vi.fn().mockResolvedValue(undefined);
    const onCancelJob = vi.fn().mockResolvedValue(undefined);
    const onResolve = vi.fn().mockResolvedValue(undefined);

    const runningJob: JobStatusRecord = {
      id: 'job-assembly-001',
      kind: 'assembly_pmx',
      status: 'running',
      progress: 45,
      stage: 'libMMD 结构校验中',
      message: '正在验证材质贴图索引与骨骼层级...',
      createdAt: new Date().toISOString(),
      updatedAt: new Date().toISOString(),
    };

    const { rerender } = render(
      <OutfitBuilderView
        parts={parts}
        initialSlots={l1OnlySlots}
        resolved={incompatibleResolved}
        resolving={false}
        building={false}
        saving={false}
        activeJob={runningJob}
        lastBuildResult={null}
        onResolve={onResolve}
        onSaveAssembly={vi.fn()}
        onBuildAssembly={onBuildAssembly}
        onCancelJob={onCancelJob}
      />,
    );

    // Conflict notice visible; L3 PMX & BL buttons strictly disabled; L2 source pack enabled!
    expect(screen.getByTestId('outfit-l3-blocked-notice')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '生成 L3 装配模型 (PMX)' })).toBeDisabled();
    expect(screen.getByRole('button', { name: '生成 L3 装配模型 (BL)' })).toBeDisabled();

    const l2Btn = screen.getByRole('button', { name: '下载 L2 原件包' });
    expect(l2Btn).not.toBeDisabled();
    fireEvent.click(l2Btn);
    await waitFor(() => {
      expect(onBuildAssembly).toHaveBeenCalledWith(
        expect.objectContaining({ targetFormat: 'sources' }),
      );
    });

    // Cancel running job button invokes onCancelJob
    fireEvent.click(screen.getByRole('button', { name: '取消任务' }));
    await waitFor(() => {
      expect(onCancelJob).toHaveBeenCalledWith('job-assembly-001');
    });

    // Compatible combination unlocks L3 PMX & BL buttons
    const compatibleSlots: AssemblySlotInput[] = [
      {
        slot: 'body',
        assetId: 'asset-body-ac',
        commitId: 'commit-body-1',
        assetName: '安克雷奇高模素体',
        versionLabel: 'v2.0',
        characterName: '安克雷奇',
        level: 'L3',
      },
      {
        slot: 'hair',
        assetId: 'asset-hair-ac',
        commitId: 'commit-hair-1',
        assetName: '安克雷奇双辫长发',
        versionLabel: 'v1.4',
        characterName: '安克雷奇',
        level: 'L2',
      },
    ];
    const compatibleResolved = buildDemoResolveAssembly({
      name: '兼容测试搭配',
      slots: compatibleSlots,
      requestedOutputs: ['sources', 'pmx', 'blend'],
    });

    rerender(
      <OutfitBuilderView
        parts={parts}
        initialSlots={compatibleSlots}
        resolved={compatibleResolved}
        resolving={false}
        building={false}
        saving={false}
        activeJob={null}
        lastBuildResult={null}
        onResolve={onResolve}
        onSaveAssembly={vi.fn()}
        onBuildAssembly={onBuildAssembly}
        onCancelJob={onCancelJob}
      />,
    );

    const l3PmxBtn = screen.getByRole('button', { name: '生成 L3 装配模型 (PMX)' });
    expect(l3PmxBtn).not.toBeDisabled();
    fireEvent.click(l3PmxBtn);
    await waitFor(() => {
      expect(onBuildAssembly).toHaveBeenCalledWith(
        expect.objectContaining({ targetFormat: 'pmx' }),
      );
    });
  });

  it('Custom Library Groups (#109): creates group, filters by group/type, assigns multi-group + custom asset kind, and safely deletes group', async () => {
    const demoCats = buildDemoCategories();
    const onSelect = vi.fn();
    const onCreateCategory = vi.fn().mockResolvedValue(undefined);
    const onDeleteCategory = vi.fn().mockResolvedValue(undefined);

    render(
      <Sidebar
        characters={DEMO_LIBRARY.characters}
        stats={DEMO_LIBRARY.stats}
        selection={{ type: 'all' }}
        onSelect={onSelect}
        onOpenSettings={vi.fn()}
        categories={demoCats.categories}
        assetCategories={demoCats.assetCategories}
        assetKinds={demoCats.assetKinds}
        onCreateCategory={onCreateCategory}
        onDeleteCategory={onDeleteCategory}
      />,
    );

    // 1. Create a new custom group
    fireEvent.click(screen.getByRole('button', { name: '新建分组' }));
    fireEvent.change(screen.getByLabelText('新分组名称'), {
      target: { value: '舞台精选' },
    });
    fireEvent.click(screen.getByRole('button', { name: '创建' }));

    await waitFor(() => {
      expect(onCreateCategory).toHaveBeenCalledWith(
        expect.objectContaining({ name: '舞台精选', kind: 'custom' }),
      );
    });

    // 2. Click custom group to filter grid immediately
    fireEvent.click(screen.getByRole('button', { name: /^重点精修/ }));
    expect(onSelect).toHaveBeenCalledWith({ type: 'category', categoryId: 'cat-wip' });

    // 3. Click asset-type pill to filter by kind immediately
    fireEvent.click(screen.getByRole('button', { name: /搭配/ }));
    expect(onSelect).toHaveBeenCalledWith({ type: 'assetKind', assetKind: 'outfit' });

    // 4. Delete group shows explicit safety confirmation ("仅移除分组，不会删除任何模型或版本")
    fireEvent.click(screen.getByLabelText('删除分组 重点精修'));
    const confirmBox = screen.getByTestId('confirm-delete-cat-cat-wip');
    expect(confirmBox).toHaveTextContent('仅移除分组，不会删除任何模型或版本');
    fireEvent.click(within(confirmBox).getByRole('button', { name: '确认删除分组' }));
    await waitFor(() => {
      expect(onDeleteCategory).toHaveBeenCalledWith('cat-wip');
    });

    // 5. Multi-group assignment + custom asset type inside VersionInspector
    const variant = DEMO_LIBRARY.characters[0].skins[2].variants[0];
    const detail = buildDemoVariantDetail(variant.id)!;
    const graph = buildDemoAssetGraph(variant.id)!;
    const onSaveAssetCategories = vi.fn().mockResolvedValue(undefined);

    render(
      <VersionInspector
        variant={variant}
        detail={detail}
        graph={graph}
        v2Enabled={true}
        loading={false}
        selectedVersionId={detail.versions[0].id}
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
        categories={demoCats.categories}
        assignedCategoryIds={['cat-wip']}
        assetKind="model"
        onSaveAssetCategories={onSaveAssetCategories}
      />,
    );

    fireEvent.click(screen.getByRole('button', { name: '+ 归入分组 / 改类型' }));
    const popover = screen.getByTestId('asset-group-popover');
    // Check a second group (multi-group membership)
    fireEvent.click(within(popover).getByLabelText('可发布成品'));
    // Enter custom asset type
    fireEvent.change(within(popover).getByLabelText('自定义资产类型'), {
      target: { value: '精修素体' },
    });
    fireEvent.click(within(popover).getByRole('button', { name: '保存分组与类型' }));

    await waitFor(() => {
      expect(onSaveAssetCategories).toHaveBeenCalledWith(
        ['cat-wip', 'cat-release'],
        '精修素体',
      );
    });
  });

  it('SettingsModal (#145): blocks saving when offline/unloaded and hides self-loop NAS client config on NAS server', () => {
    const emptySettings: AppSettings = {
      workspaceRoot: '',
      vaultRoot: '',
      blenderPath: '',
      pmxEditorPath: '',
      mdPath: '',
      pythonPath: '',
      autoSafetyBackup: true,
      autoGenerateThumbnails: true,
      remoteVaultUrl: '',
      remoteApiToken: '',
      autoPushToNas: false,
    };

    const { rerender } = render(
      <SettingsModal
        open={true}
        onClose={vi.fn()}
        settings={emptySettings}
        stats={DEMO_LIBRARY.stats}
        saving={false}
        verifying={false}
        verifyResult={null}
        testingNas={false}
        nasTestResult={null}
        offlineMode={true}
        settingsLoaded={false}
        isNasServer={false}
        onSave={vi.fn().mockResolvedValue(undefined)}
        onVerifyVault={vi.fn().mockResolvedValue(undefined)}
        onTestNas={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    // Offline warning is visible, save button is disabled, and zero fake Windows paths appear in inputs
    expect(screen.getByTestId('settings-offline-warning')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '保存设置' })).toBeDisabled();
    expect(screen.queryByDisplayValue(/F:\\blender/i)).not.toBeInTheDocument();

    // Online NAS Docker server mode: shows server notice & hides self-loop NAS test button
    rerender(
      <SettingsModal
        open={true}
        onClose={vi.fn()}
        settings={{ ...emptySettings, workspaceRoot: '/data/models', vaultRoot: '/data/vault' }}
        stats={DEMO_LIBRARY.stats}
        saving={false}
        verifying={false}
        verifyResult={null}
        testingNas={false}
        nasTestResult={null}
        offlineMode={false}
        settingsLoaded={true}
        isNasServer={true}
        onSave={vi.fn().mockResolvedValue(undefined)}
        onVerifyVault={vi.fn().mockResolvedValue(undefined)}
        onTestNas={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    expect(screen.queryByTestId('settings-offline-warning')).not.toBeInTheDocument();
    expect(screen.getByTestId('settings-nas-server-notice')).toHaveTextContent(
      '当前已是 NAS 服务端，无需填本机地址；该项仅供 Windows 桌面客户端连接本机使用',
    );
    expect(screen.queryByRole('button', { name: '测试 NAS 连接' })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: '保存设置' })).not.toBeDisabled();
  });

  it('Dual Preview Switcher (#158), MMD 3D controls (#158), and live NAS push progress bar (#160)', async () => {
    const baseVariant = DEMO_LIBRARY.characters[0].skins[2].variants[0];
    const dualVariant = {
      ...baseVariant,
      thumbnailPath: '/api/blobs/cover1hash',
      secondaryThumbnailPath: '/api/blobs/cover2hash',
      previewImages: ['/api/blobs/cover1hash', '/api/blobs/cover2hash'],
    };
    const onSelectVariant = vi.fn();

    render(
      <ModelGrid
        breadcrumb={['安克雷奇', '睡衣']}
        variants={[dualVariant]}
        selectedVariantId={null}
        onSelectVariant={onSelectVariant}
        sortKey="updatedAt"
        onSortChange={vi.fn()}
        cardSize="medium"
        onCardSizeChange={vi.fn()}
        workspaceRoot="F:\\blender"
        scanning={false}
        generatingThumbs={false}
        onScanWorkspace={vi.fn()}
        onRefreshThumbnails={vi.fn()}
        hasActiveSearchOrFilter={false}
        onResetFilters={vi.fn()}
      />,
    );

    // Card starts on 1/2 and switches cleanly to 2/2 without triggering card selection click
    expect(screen.getByText('1/2')).toBeInTheDocument();
    fireEvent.click(screen.getByLabelText(`下一张预览图 ${dualVariant.name}`));
    expect(screen.getByText('2/2')).toBeInTheDocument();
    expect(onSelectVariant).not.toHaveBeenCalled();

    // VersionInspector dual preview upload (slot 0 & slot 1) + live NAS push progress bar + cancel
    const detail = buildDemoVariantDetail(baseVariant.id)!;
    const graph = buildDemoAssetGraph(baseVariant.id)!;
    const onUploadThumbnail = vi.fn().mockResolvedValue(undefined);
    const onCancelNasPush = vi.fn();

    render(
      <VersionInspector
        variant={dualVariant}
        detail={detail}
        graph={graph}
        v2Enabled={true}
        loading={false}
        selectedVersionId={detail.versions[0].id}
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
        nasConfigured={true}
        pushingToNas={true}
        nasPushProgress={{
          jobId: 'job-push-99',
          versionLabel: 'v1.4',
          status: 'running',
          progressPct: 64,
          stage: 'uploading',
          message: '正在并发上传缺失块',
          uploadedItems: 16,
          totalItems: 25,
          skippedItems: 12,
          uploadedBytes: 32_400_000,
          totalUploadBytes: 85_000_000,
          savedBytes: 42_000_000,
          speedBytesPerSec: 28_500_000,
        }}
        onPushToNas={vi.fn()}
        onCancelNasPush={onCancelNasPush}
        onUploadThumbnail={onUploadThumbnail}
        onOpenSnapshot={vi.fn()}
        onOpenFolder={vi.fn()}
        onCopyPath={vi.fn()}
      />,
    );

    const dualCard = screen.getByTestId('inspector-dual-preview');
    fireEvent.click(within(dualCard).getByRole('button', { name: '图 2' }));
    const fileSlot1 = new File(['png-bytes'], 'cover2.png', { type: 'image/png' });
    fireEvent.change(within(dualCard).getByLabelText('选择预览图 2 文件'), {
      target: { files: [fileSlot1] },
    });
    await waitFor(() => {
      expect(onUploadThumbnail).toHaveBeenCalledWith(dualVariant.id, fileSlot1, 1);
    });

    const pushBar = screen.getByTestId('nas-push-progress');
    expect(pushBar).toHaveTextContent('64%');
    expect(pushBar).toHaveTextContent('并发上传');
    expect(pushBar).toHaveTextContent('已传 16/25 块');
    expect(pushBar).toHaveTextContent('跳过 12 块');
    fireEvent.click(within(pushBar).getByRole('button', { name: '取消' }));
    expect(onCancelNasPush).toHaveBeenCalledWith('job-push-99');

    // Preview3DModal MMD shading modes + outline + camera preset controls
    const demo3d = buildDemoPreview3d('ver-ac-14');
    render(
      <Preview3DModal
        open={true}
        onClose={vi.fn()}
        titleSubtitle="安克雷奇_睡衣版 · v1.4"
        data={demo3d}
        loading={false}
        error={null}
      />,
    );

    expect(screen.getByRole('button', { name: 'MMD 卡通' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '贴图标准' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '素模白模' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '正面' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '背面' })).toBeInTheDocument();

    const outlineBtn = screen.getByRole('button', { name: '描边' });
    expect(outlineBtn).not.toBeDisabled();
    fireEvent.click(outlineBtn);
    fireEvent.click(screen.getByRole('button', { name: '素模白模' }));
    expect(outlineBtn).toBeDisabled();
    fireEvent.click(screen.getByRole('button', { name: '正面' }));

    // Large modal Fullscreen & Collapsible Material Panel toggles (#171)
    expect(screen.getByTestId('preview3d-material-panel')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: '收起材质栏' }));
    expect(screen.queryByTestId('preview3d-material-panel')).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: '材质栏' }));
    expect(screen.getByTestId('preview3d-material-panel')).toBeInTheDocument();

    const dialog = screen.getByRole('dialog');
    expect(dialog.className).toContain('w-[95vw]');
    expect(dialog.className).toContain('h-[90vh]');
    fireEvent.click(screen.getByRole('button', { name: '全屏' }));
    expect(dialog.className).toContain('w-screen');
    expect(dialog.className).toContain('h-screen');
    fireEvent.click(screen.getByRole('button', { name: '退出全屏' }));
    expect(dialog.className).toContain('w-[95vw]');
  });

  it('Desktop Data Source Switcher, Library Scope Separation, and 2-Pane MediaStudioView Sidebar (#196)', () => {
    // 1. TopHeader Desktop Local <-> NAS switcher
    const onChangeDataSource = vi.fn();
    const { rerender } = render(
      <TopHeader
        activeView="library"
        onChangeView={vi.fn()}
        showDataSourceSwitcher={true}
        dataSource="local"
        remoteNasConfigured={true}
        onChangeDataSource={onChangeDataSource}
        searchQuery=""
        onSearchChange={vi.fn()}
        quickFilter="all"
        onQuickFilterChange={vi.fn()}
        stats={DEMO_LIBRARY.stats}
        scanning={false}
        onScanWorkspace={vi.fn()}
        onOpenSettings={vi.fn()}
        onOpenSnapshot={vi.fn()}
        canCreateSnapshot={true}
      />,
    );

    const switcher = screen.getByTestId('data-source-switcher');
    expect(within(switcher).getByRole('button', { name: /本地库/ })).toBeInTheDocument();
    fireEvent.click(within(switcher).getByRole('button', { name: /NAS 库/ }));
    expect(onChangeDataSource).toHaveBeenCalledWith('nas');

    // In Web mode (showDataSourceSwitcher=false), switcher is hidden
    rerender(
      <TopHeader
        activeView="library"
        onChangeView={vi.fn()}
        showDataSourceSwitcher={false}
        dataSource="local"
        remoteNasConfigured={false}
        onChangeDataSource={onChangeDataSource}
        searchQuery=""
        onSearchChange={vi.fn()}
        quickFilter="all"
        onQuickFilterChange={vi.fn()}
        stats={DEMO_LIBRARY.stats}
        scanning={false}
        onScanWorkspace={vi.fn()}
        onOpenSettings={vi.fn()}
        onOpenSnapshot={vi.fn()}
        canCreateSnapshot={true}
      />,
    );
    expect(screen.queryByTestId('data-source-switcher')).not.toBeInTheDocument();

    // 2. ModelGrid Library Scope Switcher (模型库 | 场景库 | 全部资产)
    const onLibraryScopeChange = vi.fn();
    render(
      <ModelGrid
        breadcrumb={['全部模型']}
        variants={DEMO_LIBRARY.characters[0].skins[2].variants}
        selectedVariantId={null}
        onSelectVariant={vi.fn()}
        sortKey="updatedAt"
        onSortChange={vi.fn()}
        cardSize="medium"
        onCardSizeChange={vi.fn()}
        workspaceRoot="F:\\blender"
        scanning={false}
        generatingThumbs={false}
        onScanWorkspace={vi.fn()}
        onRefreshThumbnails={vi.fn()}
        hasActiveSearchOrFilter={false}
        onResetFilters={vi.fn()}
        libraryScope="models"
        onLibraryScopeChange={onLibraryScopeChange}
        scopeCounts={{ models: 143, scenes: 28, all: 223 }}
      />,
    );

    const scopeBar = screen.getByTestId('library-scope-switcher');
    expect(within(scopeBar).getByText('143')).toBeInTheDocument();
    expect(within(scopeBar).getByText('28')).toBeInTheDocument();
    expect(within(scopeBar).getByText('223')).toBeInTheDocument();
    fireEvent.click(within(scopeBar).getByRole('button', { name: /场景库/ }));
    expect(onLibraryScopeChange).toHaveBeenCalledWith('scenes');
    fireEvent.click(within(scopeBar).getByRole('button', { name: /全部资产/ }));
    expect(onLibraryScopeChange).toHaveBeenCalledWith('all');

    // 3. Pure 2-pane MediaStudioView left searchable sidebar + type & subgroup filters
    const media = buildDemoMediaTracks();
    const onSelectMediaAsset = vi.fn();
    const mediaList: MediaAssetOption[] = [
      {
        id: 'm-mei-1',
        kind: 'motion',
        name: 'MEI_极乐净土_双人',
        skinName: 'MEI',
        vmdCount: 3,
        legacyVariantId: null,
        origin: 'workspace_scan',
        status: 'active',
        workspaceId: null,
        workDir: '/data/models/MEI_极乐净土',
        createdAt: '2026-12-16T00:00:00Z',
        updatedAt: '2026-12-16T00:00:00Z',
      },
      {
        id: 'm-wudou-1',
        kind: 'motion',
        name: '武斗_剑舞连招',
        skinName: '武斗',
        vmdCount: 2,
        legacyVariantId: null,
        origin: 'workspace_scan',
        status: 'active',
        workspaceId: null,
        workDir: '/data/models/武斗_剑舞连招',
        createdAt: '2026-12-16T00:00:00Z',
        updatedAt: '2026-12-16T00:00:00Z',
      },
      {
        id: 'a-ost-1',
        kind: 'audio',
        name: '夜曲_WAV原曲',
        skinName: '配乐',
        vmdCount: 0,
        legacyVariantId: null,
        origin: 'workspace_scan',
        status: 'active',
        workspaceId: null,
        workDir: '/data/models/夜曲',
        createdAt: '2026-12-16T00:00:00Z',
        updatedAt: '2026-12-16T00:00:00Z',
      },
    ];

    render(
      <MediaStudioView
        data={media}
        loading={false}
        mediaAssets={mediaList}
        selectedMediaAssetId="m-mei-1"
        onSelectMediaAsset={onSelectMediaAsset}
        onRefresh={vi.fn()}
        onSaveTracks={vi.fn().mockResolvedValue(undefined)}
        onDownloadCategory={vi.fn()}
      />,
    );

    const sidebar = screen.getByTestId('media-asset-selector');
    // Filter by subgroup chip "武斗 1"
    fireEvent.click(within(sidebar).getByRole('button', { name: /^武斗\s*1$/ }));
    expect(within(sidebar).getByText('武斗_剑舞连招')).toBeInTheDocument();
    expect(within(sidebar).queryByText('MEI_极乐净土_双人')).not.toBeInTheDocument();

    // Reset subgroup to 全部分类，filter by type "音频 WAV"
    fireEvent.click(within(sidebar).getByRole('button', { name: '全部分类' }));
    fireEvent.click(within(sidebar).getByRole('button', { name: '音频 WAV' }));
    expect(within(sidebar).getByText('夜曲_WAV原曲')).toBeInTheDocument();
    expect(within(sidebar).queryByText('武斗_剑舞连招')).not.toBeInTheDocument();

    // Switch back to 全部 and search by keyword
    fireEvent.click(within(sidebar).getByRole('button', { name: '全部' }));
    fireEvent.change(within(sidebar).getByPlaceholderText('搜索动作、姿势、音频...'), {
      target: { value: '剑舞' },
    });
    expect(within(sidebar).getByText('武斗_剑舞连招')).toBeInTheDocument();
    expect(within(sidebar).queryByText('夜曲_WAV原曲')).not.toBeInTheDocument();
    fireEvent.click(within(sidebar).getByRole('button', { name: /武斗_剑舞连招/ }));
    expect(onSelectMediaAsset).toHaveBeenCalledWith('m-wudou-1');
  });

  it('ReferenceGalleryView (#203): filters by refType/character/search, creates & uploads reference set, toggles Lightbox mirror flip + dual-sheet compare, and excludes reference from 模型库 scope', async () => {
    // 1. Scope separation strictly excludes reference, scene, motion, audio from default 模型库
    expect(matchesLibraryScope('reference', 'models')).toBe(false);
    expect(matchesLibraryScope('scene', 'models')).toBe(false);
    expect(matchesLibraryScope('motion', 'models')).toBe(false);
    expect(matchesLibraryScope('audio', 'models')).toBe(false);
    expect(matchesLibraryScope('model', 'models')).toBe(true);
    expect(matchesLibraryScope('part', 'models')).toBe(true);
    expect(matchesLibraryScope('outfit', 'models')).toBe(true);
    expect(matchesLibraryScope('reference', 'references')).toBe(true);
    expect(matchesLibraryScope('reference', 'all')).toBe(true);

    // 2. TopHeader renders 参考图 tab cleanly
    const onChangeView = vi.fn();
    render(
      <TopHeader
        activeView="library"
        onChangeView={onChangeView}
        referenceCount={3}
        searchQuery=""
        onSearchChange={vi.fn()}
        quickFilter="all"
        onQuickFilterChange={vi.fn()}
        stats={DEMO_LIBRARY.stats}
        scanning={false}
        onScanWorkspace={vi.fn()}
        onOpenSettings={vi.fn()}
        onOpenSnapshot={vi.fn()}
        canCreateSnapshot={true}
      />,
    );
    fireEvent.click(screen.getByRole('button', { name: /参考图/ }));
    expect(onChangeView).toHaveBeenCalledWith('references');

    // 3. ReferenceGalleryView filtering, create+upload modal, and Symmetry Lightbox
    const demoRefs = buildDemoReferences();
    const demoCats = buildDemoCategories();
    const onCreateReference = vi.fn().mockResolvedValue(demoRefs.references[0]);
    const onUploadImage = vi.fn().mockResolvedValue(demoRefs.references[0]);
    const onUpdateReference = vi.fn().mockResolvedValue(demoRefs.references[0]);
    const onDeleteImage = vi.fn().mockResolvedValue(demoRefs.references[0]);

    render(
      <ReferenceGalleryView
        references={demoRefs.references}
        loading={false}
        knownCharacters={['安克雷奇', '纳西莫夫']}
        categories={demoCats.categories}
        onRefresh={vi.fn()}
        onCreateReference={onCreateReference}
        onUploadImage={onUploadImage}
        onUpdateReference={onUpdateReference}
        onDeleteImage={onDeleteImage}
      />,
    );

    // Filter by refType chip (服装细节)
    const typeFilters = screen.getByTestId('reference-type-filters');
    fireEvent.click(within(typeFilters).getByRole('button', { name: /服装细节/ }));
    expect(screen.getByText('纳西莫夫 · 赛车服漆皮材质设定')).toBeInTheDocument();
    expect(screen.queryByText('安克雷奇 · 睡衣三视图正侧背')).not.toBeInTheDocument();

    // Reset refType to 全部 and filter by character chip (安克雷奇)
    fireEvent.click(within(typeFilters).getByRole('button', { name: /全部/ }));
    const charFilters = screen.getByTestId('reference-character-filters');
    fireEvent.click(within(charFilters).getByRole('button', { name: /安克雷奇/ }));
    expect(screen.getByText('安克雷奇 · 睡衣三视图正侧背')).toBeInTheDocument();
    expect(screen.getByText('舟畔共明月 · 双辫发束拆分参考')).toBeInTheDocument();
    expect(screen.queryByText('纳西莫夫 · 赛车服漆皮材质设定')).not.toBeInTheDocument();

    // Instant search query narrows further
    fireEvent.change(screen.getByLabelText('搜索参考图'), { target: { value: '双辫' } });
    expect(screen.getByText('舟畔共明月 · 双辫发束拆分参考')).toBeInTheDocument();
    expect(screen.queryByText('安克雷奇 · 睡衣三视图正侧背')).not.toBeInTheDocument();

    // Clear search and character filter
    fireEvent.change(screen.getByLabelText('搜索参考图'), { target: { value: '' } });
    fireEvent.click(within(charFilters).getByRole('button', { name: '全部角色' }));

    // Open Create / Upload Reference Modal, stage 2 images, and submit
    fireEvent.click(screen.getByRole('button', { name: /新建 \/ 上传参考图/ }));
    const modal = screen.getByTestId('create-reference-modal');
    const file1 = new File(['png1'], 'front.png', { type: 'image/png' });
    const file2 = new File(['png2'], 'side.png', { type: 'image/png' });
    fireEvent.change(within(modal).getByLabelText('选择参考图片文件'), {
      target: { files: [file1, file2] },
    });
    fireEvent.change(within(modal).getByLabelText('图集标题'), {
      target: { value: '安克雷奇 · 校服三视图' },
    });
    fireEvent.change(within(modal).getByLabelText('关联角色'), {
      target: { value: '安克雷奇' },
    });
    fireEvent.change(within(modal).getByLabelText('参考图标签'), {
      target: { value: '三视图, 校服' },
    });
    fireEvent.click(within(modal).getByRole('button', { name: /创建并上传 2 张/ }));

    await waitFor(() => {
      expect(onCreateReference).toHaveBeenCalledWith(
        expect.objectContaining({
          title: '安克雷奇 · 校服三视图',
          characterName: '安克雷奇',
          refType: 'turnaround',
          tags: ['三视图', '校服'],
        }),
        [file1, file2],
        expect.any(Function),
      );
    });

    // Open Lightbox on 3-image turnaround set -> verify Zoom, Horizontal Mirror Flip, Dual-Sheet Compare, and Metadata Save
    fireEvent.click(screen.getByTestId('reference-card-ref-anch-turnaround'));
    const lightbox = screen.getByTestId('reference-lightbox');

    fireEvent.click(within(lightbox).getByLabelText('放大参考图'));
    expect(within(lightbox).getByText('125%')).toBeInTheDocument();

    const mirrorBtn = within(lightbox).getByRole('button', { name: '水平镜像' });
    expect(mirrorBtn).toHaveAttribute('aria-pressed', 'false');
    fireEvent.click(mirrorBtn);
    expect(mirrorBtn).toHaveAttribute('aria-pressed', 'true');
    expect(within(lightbox).getByTestId('reference-mirror-indicator')).toBeInTheDocument();
    expect(within(lightbox).getByTestId('reference-lightbox-image')).toHaveAttribute(
      'data-flipped',
      'true',
    );

    // Toggle Dual-Sheet Compare mode (Front + Side side-by-side)
    const dualBtn = within(lightbox).getByRole('button', { name: '双图对照' });
    expect(dualBtn).not.toBeDisabled();
    fireEvent.click(dualBtn);
    expect(dualBtn).toHaveAttribute('aria-pressed', 'true');
    expect(within(lightbox).getByTestId('reference-dual-compare-stage')).toBeInTheDocument();

    // Inline metadata save inside Lightbox
    fireEvent.change(within(lightbox).getByLabelText('编辑参考图标题'), {
      target: { value: '安克雷奇 · 睡衣三视图 (精校版)' },
    });
    fireEvent.click(within(lightbox).getByRole('button', { name: '保存图集信息' }));
    await waitFor(() => {
      expect(onUpdateReference).toHaveBeenCalledWith(
        'ref-anch-turnaround',
        expect.objectContaining({ title: '安克雷奇 · 睡衣三视图 (精校版)' }),
      );
    });
  });

  it('Copy AI Reference (#221) across views & Lightbox Wheel Zoom + Drag Pan + Double-Click Reset (#224)', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      writable: true,
      value: { writeText },
    });

    const onCopiedAiRef = vi.fn();
    const baseVariant = DEMO_LIBRARY.characters[0].skins[2].variants[0];
    const detail = buildDemoVariantDetail(baseVariant.id)!;
    const graph = buildDemoAssetGraph(baseVariant.id)!;

    // 1. ModelGrid card quick-copy AI ref (does not trigger card selection)
    const onSelectVariant = vi.fn();
    render(
      <ModelGrid
        breadcrumb={['安克雷奇', '睡衣']}
        variants={[baseVariant]}
        selectedVariantId={null}
        onSelectVariant={onSelectVariant}
        sortKey="updatedAt"
        onSortChange={vi.fn()}
        cardSize="medium"
        onCardSizeChange={vi.fn()}
        workspaceRoot="F:\\blender"
        scanning={false}
        generatingThumbs={false}
        onScanWorkspace={vi.fn()}
        hasActiveSearchOrFilter={false}
        onResetFilters={vi.fn()}
        onCopiedAiRef={onCopiedAiRef}
      />,
    );

    fireEvent.click(screen.getByTestId(`card-copy-ref-${baseVariant.id}`));
    await waitFor(() => {
      expect(writeText).toHaveBeenCalledWith(
        expect.stringContaining(`mmd-vault://a/${baseVariant.id} | `),
      );
    });
    expect(onSelectVariant).not.toHaveBeenCalled();

    // 2. VersionInspector header & per-commit copy AI ref
    render(
      <VersionInspector
        variant={baseVariant}
        detail={detail}
        graph={graph}
        v2Enabled={true}
        loading={false}
        selectedVersionId={detail.versions[0].id}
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
        onCopiedAiRef={onCopiedAiRef}
      />,
    );

    fireEvent.click(screen.getByTestId('inspector-copy-ai-ref'));
    await waitFor(() => {
      expect(writeText).toHaveBeenLastCalledWith(
        expect.stringContaining(
          `mmd-vault://v/${baseVariant.id}@${detail.versions[0].id}`,
        ),
      );
    });

    const secondCommit = graph.commits[1];
    if (secondCommit) {
      fireEvent.click(screen.getByTestId(`commit-copy-ref-${secondCommit.id}`));
      await waitFor(() => {
        expect(writeText).toHaveBeenLastCalledWith(
          expect.stringContaining(
            `mmd-vault://v/${baseVariant.id}@${secondCommit.id}`,
          ),
        );
      });
    }

    // 3. PartsWardrobeView & MediaStudioView copy AI ref
    const demoParts = buildDemoParts();
    render(
      <PartsWardrobeView
        parts={[demoParts[0]]}
        loading={false}
        indexing={false}
        canIndexCurrent={true}
        onRefresh={vi.fn()}
        onIndexCurrentCommit={vi.fn()}
        onUpdateBinding={vi.fn().mockResolvedValue(undefined)}
        onExtractPart={vi.fn().mockResolvedValue(undefined)}
        onCopiedAiRef={onCopiedAiRef}
      />,
    );
    fireEvent.click(screen.getByTestId(`part-copy-ref-${demoParts[0].id}`));
    await waitFor(() => {
      expect(writeText).toHaveBeenLastCalledWith(
        expect.stringContaining(`mmd-vault://p/${demoParts[0].id} | `),
      );
    });

    const demoMedia = buildDemoMediaTracks();
    render(
      <MediaStudioView
        data={demoMedia}
        loading={false}
        mediaAssets={[
          {
            id: demoMedia.assetId,
            kind: 'motion',
            name: demoMedia.assetName,
            legacyVariantId: null,
            origin: 'workspace_scan',
            status: 'active',
            workspaceId: null,
            createdAt: '2026-12-16T00:00:00Z',
            updatedAt: '2026-12-16T00:00:00Z',
          },
        ]}
        selectedMediaAssetId={demoMedia.assetId}
        onRefresh={vi.fn()}
        onSaveTracks={vi.fn().mockResolvedValue(undefined)}
        onDownloadCategory={vi.fn()}
        onCopiedAiRef={onCopiedAiRef}
      />,
    );
    fireEvent.click(screen.getByTestId('media-copy-ai-ref'));
    await waitFor(() => {
      expect(writeText).toHaveBeenLastCalledWith(
        expect.stringContaining(`mmd-vault://m/${demoMedia.assetId}@${demoMedia.commitId}`),
      );
    });

    // 4. ReferenceGalleryView card copy + Lightbox image copy + Wheel Zoom + Drag Pan + Double-Click Reset (#221 + #224)
    const demoRefs = buildDemoReferences();
    const demoCats = buildDemoCategories();
    const { container } = render(
      <ReferenceGalleryView
        references={demoRefs.references}
        loading={false}
        knownCharacters={['安克雷奇', '纳西莫夫']}
        categories={demoCats.categories}
        onRefresh={vi.fn()}
        onCreateReference={vi.fn().mockResolvedValue(null)}
        onUploadImage={vi.fn().mockResolvedValue(null)}
        onUpdateReference={vi.fn().mockResolvedValue(null)}
        onDeleteImage={vi.fn().mockResolvedValue(null)}
        onCopiedAiRef={onCopiedAiRef}
      />,
    );

    // Switch out of folder overview into "全部图集" to see reference cards
    fireEvent.click(within(container).getByRole('button', { name: /全部图集/ }));

    const refCard = await screen.findByTestId('reference-card-ref-anch-turnaround');
    fireEvent.click(within(refCard).getByTestId('reference-copy-ref-ref-anch-turnaround'));
    await waitFor(() => {
      expect(writeText).toHaveBeenLastCalledWith(
        expect.stringContaining('mmd-vault://r/ref-anch-turnaround | '),
      );
    });

    // Open Lightbox -> copy image AI ref
    fireEvent.click(refCard);
    const lightbox = screen.getByTestId('reference-lightbox');
    fireEvent.click(within(lightbox).getByTestId('lightbox-copy-image-ref'));
    await waitFor(() => {
      expect(writeText).toHaveBeenLastCalledWith(
        expect.stringContaining('mmd-vault://r/ref-anch-turnaround/rf-anch-1 | '),
      );
    });

    // Wheel zoom in (> 100%) on viewport
    const viewport = within(lightbox).getByTestId('reference-lightbox-viewport');
    const img = within(lightbox).getByTestId('reference-lightbox-image');
    expect(Number(img.getAttribute('data-zoom'))).toBe(100);

    fireEvent.wheel(viewport, { deltaY: -100, clientX: 200, clientY: 150 });
    expect(Number(img.getAttribute('data-zoom'))).toBeGreaterThan(100);

    // Drag pan with pointer events (left button)
    fireEvent.pointerDown(viewport, { button: 0, pointerId: 1, clientX: 100, clientY: 100 });
    fireEvent.pointerMove(viewport, { pointerId: 1, clientX: 160, clientY: 145 });
    fireEvent.pointerUp(viewport, { pointerId: 1, clientX: 160, clientY: 145 });
    expect(Number(img.getAttribute('data-pan-x'))).toBe(60);
    expect(Number(img.getAttribute('data-pan-y'))).toBe(45);
    expect(img.style.transform).toContain('translate3d(60px, 45px, 0)');

    // Double-click resets zoom = 100% and pan = (0, 0)
    fireEvent.doubleClick(viewport);
    expect(Number(img.getAttribute('data-zoom'))).toBe(100);
    expect(Number(img.getAttribute('data-pan-x'))).toBe(0);
    expect(Number(img.getAttribute('data-pan-y'))).toBe(0);

    // Wheel zoom + keyboard '0' reset also works
    fireEvent.wheel(viewport, { deltaY: -120 });
    expect(Number(img.getAttribute('data-zoom'))).toBeGreaterThan(100);
    fireEvent.keyDown(window, { key: '0' });
    expect(Number(img.getAttribute('data-zoom'))).toBe(100);

    // Dual-compare mode: independent secondary pane zoom + secondary copy button
    fireEvent.click(within(lightbox).getByRole('button', { name: '双图对照' }));
    const secViewport = within(lightbox).getByTestId('reference-dual-viewport-secondary');
    const priImg = within(lightbox).getByTestId('reference-dual-image-primary');
    const secImg = within(lightbox).getByTestId('reference-dual-image-secondary');

    fireEvent.wheel(secViewport, { deltaY: -100 });
    expect(Number(secImg.getAttribute('data-zoom'))).toBeGreaterThan(100);
    expect(Number(priImg.getAttribute('data-zoom'))).toBe(100);

    fireEvent.click(within(lightbox).getByTestId('lightbox-dual-copy-secondary'));
    await waitFor(() => {
      expect(writeText).toHaveBeenLastCalledWith(
        expect.stringContaining('mmd-vault://r/ref-anch-turnaround/rf-anch-2 | '),
      );
    });
  });

  it('Reference Versioning & Skin Sub-Classification (#234): nested character->skin filter, time-travel inspection, historical vs current dual compare, restore, replaceExisting upload, and version-aware AI ref copy', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      writable: true,
      value: { writeText },
    });

    const demoRefs = buildDemoReferences();
    const demoCats = buildDemoCategories();
    const targetRef = demoRefs.references[0]; // 安克雷奇 · 睡衣 (2 versions)
    const demoVerList = buildDemoReferenceVersions(targetRef);
    const histVerSummary = demoVerList.versions[1];
    const histVerDetail = buildDemoReferenceVersionDetail(targetRef, histVerSummary.versionId);

    const onCreateReference = vi.fn().mockResolvedValue(targetRef);
    const onUploadImage = vi.fn().mockResolvedValue(targetRef);
    const onListVersions = vi.fn().mockResolvedValue(demoVerList);
    const onGetVersion = vi.fn().mockResolvedValue(histVerDetail);
    const onCreateVersion = vi.fn().mockResolvedValue(targetRef);
    const onUpdateVersion = vi.fn().mockResolvedValue({ ...histVerDetail, isRelease: true });
    const onRestoreVersion = vi.fn().mockResolvedValue(targetRef);

    render(
      <ReferenceGalleryView
        references={demoRefs.references}
        loading={false}
        knownCharacters={['安克雷奇', '纳西莫夫']}
        knownSkinsByCharacter={{ 安克雷奇: ['睡衣', '舟畔共明月', '素体'] }}
        categories={demoCats.categories}
        onRefresh={vi.fn()}
        onCreateReference={onCreateReference}
        onUploadImage={onUploadImage}
        onUpdateReference={vi.fn().mockResolvedValue(targetRef)}
        onDeleteImage={vi.fn().mockResolvedValue(targetRef)}
        onListVersions={onListVersions}
        onGetVersion={onGetVersion}
        onCreateVersion={onCreateVersion}
        onUpdateVersion={onUpdateVersion}
        onRestoreVersion={onRestoreVersion}
      />,
    );

    // 1. Nested character -> skin sub-item filtering in ReferenceDirectory
    const skinTree = screen.getByTestId('reference-char-skins-安克雷奇');
    fireEvent.click(within(skinTree).getByRole('button', { name: /睡衣/ }));
    expect(screen.getByText('安克雷奇 · 睡衣三视图正侧背')).toBeInTheDocument();
    expect(screen.queryByText('舟畔共明月 · 双辫发束拆分参考')).not.toBeInTheDocument();
    expect(screen.queryByText('纳西莫夫 · 赛车服漆皮材质设定')).not.toBeInTheDocument();

    // Card shows character · skin and version badge
    const card = screen.getByTestId('reference-card-ref-anch-turnaround');
    expect(within(card).getByText('安克雷奇 · 睡衣')).toBeInTheDocument();
    expect(within(card).getByText('v1.1 · 2 版')).toBeInTheDocument();

    // 2. Create modal pre-fills character & skin from active filter
    fireEvent.click(screen.getByRole('button', { name: /新建 \/ 上传参考图/ }));
    const createModal = screen.getByTestId('create-reference-modal');
    expect(within(createModal).getByLabelText('关联皮肤')).toHaveValue('睡衣');
    fireEvent.change(within(createModal).getByLabelText('图集标题'), {
      target: { value: '睡衣细节补充' },
    });
    fireEvent.click(within(createModal).getByRole('button', { name: '创建参考图集' }));
    await waitFor(() => {
      expect(onCreateReference).toHaveBeenCalledWith(
        expect.objectContaining({
          title: '睡衣细节补充',
          characterName: '安克雷奇',
          skinName: '睡衣',
        }),
        [],
        expect.any(Function),
      );
    });

    // 3. Open Lightbox -> open Version History drawer -> inspect historical v1.0 -> copy version-aware AI ref
    fireEvent.click(card);
    const lightbox = screen.getByTestId('reference-lightbox');
    await waitFor(() => expect(onListVersions).toHaveBeenCalledWith('ref-anch-turnaround'));

    fireEvent.click(within(lightbox).getByTestId('lightbox-versions-toggle'));
    const drawer = within(lightbox).getByTestId('reference-version-drawer');
    const histRow = within(drawer).getByTestId(`ref-version-item-${histVerSummary.versionId}`);
    fireEvent.click(within(histRow).getByRole('button', { name: '回看' }));

    await waitFor(() => {
      expect(onGetVersion).toHaveBeenCalledWith('ref-anch-turnaround', histVerSummary.versionId);
    });
    const histBanner = await within(lightbox).findByTestId('reference-historical-banner');
    expect(histBanner).toHaveTextContent('正在回看历史版本 v1.0（只读）');

    // Copy AI image ref while viewing historical v1.0 emits compact @<versionId>
    fireEvent.click(within(lightbox).getByTestId('lightbox-copy-image-ref'));
    await waitFor(() => {
      expect(writeText).toHaveBeenLastCalledWith(
        expect.stringContaining(
          `mmd-vault://r/ref-anch-turnaround@${histVerSummary.versionId}/rf-anch-1 | `,
        ),
      );
      expect(writeText).toHaveBeenLastCalledWith(expect.stringContaining('@v1.0/'));
    });

    // 4. Historical vs Current side-by-side compare
    fireEvent.click(within(histBanner).getByTestId('reference-compare-current-btn'));
    const dualStage = within(lightbox).getByTestId('reference-dual-compare-stage');
    expect(dualStage).toHaveTextContent('历史 v1.0');
    expect(dualStage).toHaveTextContent('当前 v1.1');

    // 5. Non-destructive restore to current version
    fireEvent.click(within(histBanner).getByTestId('reference-restore-version-btn'));
    await waitFor(() => {
      expect(onRestoreVersion).toHaveBeenCalledWith('ref-anch-turnaround', histVerSummary.versionId, {
        message: '恢复自版本 v1.0',
      });
    });
    expect(within(lightbox).queryByTestId('reference-historical-banner')).not.toBeInTheDocument();

    // 6. Replace-as-new-version upload toggle in Lightbox filmstrip
    fireEvent.click(within(lightbox).getByLabelText('同名覆盖为新版本'));
    fireEvent.change(within(lightbox).getByLabelText('上传版本备注'), {
      target: { value: '重绘正面线稿' },
    });
    const revisedFile = new File(['png-v2'], 'anchorage_pajama_front.png', { type: 'image/png' });
    fireEvent.change(within(lightbox).getByLabelText('在检视器中追加参考图片'), {
      target: { files: [revisedFile] },
    });
    await waitFor(() => {
      expect(onUploadImage).toHaveBeenCalledWith('ref-anch-turnaround', revisedFile, {
        fileName: 'anchorage_pajama_front.png',
        replaceExisting: true,
        message: '重绘正面线稿',
      });
    });

    // 7. Create explicit snapshot from Version History drawer
    fireEvent.click(within(drawer).getByRole('button', { name: '新建版本快照' }));
    const snapForm = within(drawer).getByTestId('reference-snapshot-form');
    fireEvent.change(within(snapForm).getByLabelText('新快照版本号'), {
      target: { value: 'v2.0' },
    });
    fireEvent.change(within(snapForm).getByLabelText('新快照版本备注'), {
      target: { value: '三视图定稿' },
    });
    fireEvent.click(within(snapForm).getByRole('button', { name: '创建快照' }));
    await waitFor(() => {
      expect(onCreateVersion).toHaveBeenCalledWith('ref-anch-turnaround', {
        versionLabel: 'v2.0',
        message: '三视图定稿',
        isRelease: false,
      });
    });
  });

  it('PruneHistoryModal & StorageStatsView GC preview-first cleanup workflow', async () => {
    const mockReport = (dryRun: boolean, versionIds: string[]): DeleteVersionsReport => ({
      assetId: 'asset-prune-1',
      dryRun,
      requestedCount: versionIds.length,
      deletable: versionIds
        .filter((id) => id === 'ver-old-1')
        .map((id) => ({
          versionId: id,
          versionLabel: 'v1.0',
          branchName: 'main',
          message: '早期草稿',
          createdAt: '2026-12-10T00:00:00Z',
          fileCount: 7,
          rawSize: 10_485_760,
          exclusiveBytes: 4_194_304,
        })),
      protected: versionIds
        .filter((id) => id !== 'ver-old-1')
        .map((id) => ({
          versionId: id,
          versionLabel: 'v1.1',
          branchName: 'main',
          reasons: ['分支头引用: main', '当前活跃版本'],
        })),
      deletedVersionIds: dryRun ? [] : versionIds.filter((id) => id === 'ver-old-1'),
      reparentedCommits: [],
      estimatedReclaimableBytes: 4_194_304,
      reclaimableBlobs: 2,
      reclaimableChunks: 0,
      sharedProtectedFiles: 5,
      sharedProtectedChunks: 0,
      removedBlobs: dryRun ? 0 : 2,
      removedChunks: 0,
      reclaimedBytes: dryRun ? 0 : 4_194_304,
      remainingVersions: dryRun ? 2 : 1,
    });

    const onDeleteVersions = vi
      .fn()
      .mockImplementation(async (_assetId: string, req: DeleteVersionsRequest) =>
        mockReport(Boolean(req.dryRun), req.versionIds),
      );
    const onCompleted = vi.fn();

    render(
      <PruneHistoryModal
        open={true}
        assetId="asset-prune-1"
        assetTitle="安克雷奇 · 睡衣"
        versions={[
          {
            id: 'ver-head-2',
            versionLabel: 'v1.1',
            branchName: 'main',
            message: '当前版本',
            isRelease: false,
            isCurrent: true,
            fileCount: 7,
            rawSize: 10_485_760,
            createdAt: '2026-12-12T00:00:00Z',
          },
          {
            id: 'ver-old-1',
            versionLabel: 'v1.0',
            branchName: 'main',
            message: '早期草稿',
            isRelease: false,
            isCurrent: false,
            fileCount: 7,
            rawSize: 10_485_760,
            createdAt: '2026-12-10T00:00:00Z',
          },
        ]}
        onClose={vi.fn()}
        onDeleteVersions={onDeleteVersions}
        onCompleted={onCompleted}
      />,
    );

    // Wait for initial server protection scan (dryRun=true)
    await waitFor(() => {
      expect(onDeleteVersions).toHaveBeenCalledWith('asset-prune-1', {
        versionIds: ['ver-head-2', 'ver-old-1'],
        dryRun: true,
        runGc: true,
      });
    });

    // Protected HEAD checkbox must be disabled; old version checkbox selectable
    const headRow = screen.getByTestId('prune-ver-row-ver-head-2');
    const oldRow = screen.getByTestId('prune-ver-row-ver-old-1');
    const headCb = within(headRow).getByRole('checkbox') as HTMLInputElement;
    const oldCb = within(oldRow).getByRole('checkbox') as HTMLInputElement;
    expect(headCb.disabled).toBe(true);
    expect(oldCb.disabled).toBe(false);

    fireEvent.click(oldCb);
    await waitFor(() => {
      expect(screen.getByTestId('prune-history-preview-summary')).toHaveTextContent('5 文件');
    });

    // Confirm permanent deletion -> calls dryRun=false
    fireEvent.click(screen.getByTestId('prune-history-confirm-btn'));
    await waitFor(() => {
      expect(onDeleteVersions).toHaveBeenCalledWith('asset-prune-1', {
        versionIds: ['ver-old-1'],
        dryRun: false,
        skipProtected: false,
        runGc: true,
      });
    });
    expect(onCompleted).toHaveBeenCalledTimes(1);

    // StorageStatsView GC preview + execute
    const mockStats: StorageStatsResponse = {
      totalLogicalBytes: 100_000_000,
      perCharacterUniqueSumBytes: 60_000_000,
      globalUniqueFileBytes: 50_000_000,
      crossCharacterSavedBytes: 10_000_000,
      globalUniqueChunkBytes: 30_000_000,
      compressedPayloadBytes: 25_000_000,
      dbAndIndexBytes: 1_000_000,
      cacheBytes: 2_000_000,
      exportsBytes: 512_000,
      workspaceCopiesBytes: 0,
      totalFiles: 120,
      uniqueFiles: 40,
      totalChunks: 200,
      uniqueChunks: 80,
      wholeBlobFiles: 25,
      chunkedFiles: 15,
      perCharacter: [],
    };
    const onRunGc = vi.fn().mockImplementation(
      async (dryRun: boolean): Promise<GcV2Report> => ({
        dryRun,
        rootCommits: 4,
        reachableCommits: 10,
        reachableFiles: 40,
        reachableChunks: 80,
        candidateVersions: 2,
        removedVersions: dryRun ? 0 : 2,
        candidateBlobs: 3,
        candidateChunks: 1,
        removedBlobs: dryRun ? 0 : 3,
        removedChunks: dryRun ? 0 : 1,
        reclaimableBytes: 8_388_608,
        reclaimedBytes: dryRun ? 0 : 8_388_608,
        orphanDiskFiles: 1,
        orphanDiskBytes: 1024,
        expiredExportFiles: 1,
        expiredExportBytes: 512_000,
        orphanThumbnailFiles: 1,
        orphanThumbnailBytes: 2048,
        retainedReasons: ['分支引用(4)'],
      }),
    );

    render(
      <StorageStatsView
        stats={mockStats}
        loading={false}
        onRefresh={vi.fn()}
        onRunGc={onRunGc}
      />,
    );

    fireEvent.click(screen.getByTestId('storage-gc-preview-btn'));
    await waitFor(() => {
      expect(onRunGc).toHaveBeenCalledWith(true);
      expect(screen.getByTestId('storage-gc-preview-card')).toHaveTextContent('GC 预览');
    });

    fireEvent.click(screen.getByTestId('storage-gc-execute-btn'));
    await waitFor(() => {
      expect(onRunGc).toHaveBeenCalledWith(false);
      expect(screen.getByTestId('storage-gc-done-card')).toHaveTextContent('垃圾回收完成');
    });
  });

  it('supports built-in head slot, custom slot badges & Slot Manager in PartsWardrobeView', async () => {
    const earsPart: PartItem = {
      ...buildDemoParts()[0],
      id: 'part-ears-1',
      name: 'FoxEars_Mesh',
      displayName: '狐耳饰品',
      slot: 'ears',
    };
    const headPart: PartItem = {
      ...buildDemoParts()[0],
      id: 'part-head-1',
      name: 'OrigHead_Mesh',
      displayName: '角色原头',
      slot: 'head',
    };
    const onSavePartSlots = vi.fn().mockImplementation(async (slots: PartSlotDefinition[]) => slots);

    render(
      <PartsWardrobeView
        parts={[headPart, earsPart]}
        loading={false}
        indexing={false}
        canIndexCurrent={false}
        slotDefinitions={DEFAULT_PART_SLOTS}
        onSavePartSlots={onSavePartSlots}
        onRefresh={vi.fn()}
        onIndexCurrentCommit={vi.fn()}
        onUpdateBinding={vi.fn().mockResolvedValue(undefined)}
        onExtractPart={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    // head displays 头/脸 and custom slot ears displays 'ears' (NOT collapsed to 其他)
    expect(screen.getByTestId('part-slot-badge-part-head-1')).toHaveTextContent('头/脸');
    expect(screen.getByTestId('part-slot-badge-part-ears-1')).toHaveTextContent('ears');

    // Open slot manager drawer, add custom slot `tail: 尾巴`, and save
    fireEvent.click(screen.getByRole('button', { name: '槽位管理' }));
    const manager = screen.getByTestId('part-slot-manager');
    fireEvent.change(within(manager).getByLabelText('新槽位键'), { target: { value: 'tail' } });
    fireEvent.change(within(manager).getByLabelText('新槽位名称'), { target: { value: '尾巴' } });
    fireEvent.change(within(manager).getByLabelText('新槽位关键词'), { target: { value: 'tail,尾巴' } });
    fireEvent.click(within(manager).getByRole('button', { name: '添加槽位' }));
    fireEvent.click(within(manager).getByRole('button', { name: '保存槽位配置' }));

    await waitFor(() => {
      expect(onSavePartSlots).toHaveBeenCalledTimes(1);
    });
    const savedArg = onSavePartSlots.mock.calls[0][0] as PartSlotDefinition[];
    expect(savedArg.find((s) => s.key === 'tail')).toMatchObject({
      key: 'tail',
      label: '尾巴',
      role: 'multi',
      builtin: false,
    });
  });

  it('OutfitBuilderView renders dynamic head/custom multi slots, submits AssemblyRecipeV1, and displays exactRestoreVerified badge', async () => {
    const earsSlotDef: PartSlotDefinition = {
      key: 'ears',
      label: '兽耳',
      role: 'multi',
      keywords: ['ear'],
      defaultDrawOrder: 65,
      builtin: false,
    };
    const bodyPart: PartItem = {
      ...buildDemoParts()[0],
      id: 'p-body',
      displayName: '基础素体A',
      slot: 'body',
      level: 'L2',
    };
    const ear1: PartItem = {
      ...buildDemoParts()[0],
      id: 'p-ear-1',
      assetId: 'asset-ear-1',
      commitId: 'c-ear-1',
      partAssetId: 'part-ear-1',
      partCommitId: 'pc-ear-1',
      displayName: '猫耳左',
      slot: 'ears',
      level: 'L2',
    };
    const ear2: PartItem = {
      ...buildDemoParts()[0],
      id: 'p-ear-2',
      assetId: 'asset-ear-2',
      commitId: 'c-ear-2',
      partAssetId: 'part-ear-2',
      partCommitId: 'pc-ear-2',
      displayName: '猫耳右',
      slot: 'ears',
      level: 'L2',
    };
    const onResolve = vi.fn().mockResolvedValue(undefined);
    const onBuildAssembly = vi.fn().mockResolvedValue(undefined);

    render(
      <OutfitBuilderView
        parts={[bodyPart, ear1, ear2]}
        initialSlots={[
          { slot: 'body', assetId: bodyPart.assetId, commitId: bodyPart.commitId, assetName: '基础素体A', level: 'L2' },
        ]}
        slotDefinitions={[...DEFAULT_PART_SLOTS, earsSlotDef]}
        resolved={{
          name: '自定义测试',
          slots: [],
          dependencies: [],
          totalBytes: 1024,
          compatibility: {
            overall: 'compatible',
            rig: 'compatible',
            textures: 'compatible',
            geometry: 'compatible',
            motion: 'compatible',
            issues: [],
          },
          allowedOutputs: ['sources', 'pmx', 'blend'],
        }}
        resolving={false}
        building={false}
        saving={false}
        activeJob={null}
        lastBuildResult={{
          jobId: 'job-ex-1',
          status: 'succeeded',
          targetFormat: 'pmx',
          verificationReport: {
            ok: true,
            engine: 'scanner-pmx-exact-v1',
            vertexCount: 5000,
            boneCount: 120,
            materialCount: 10,
            exactRestoreAttempted: true,
            exactRestoreVerified: true,
            sourceBlake3: 'a'.repeat(64),
            outputBlake3: 'a'.repeat(64),
            consistencyReport: {
              schemaVersion: 1,
              passed: true,
              engine: 'blender-consistency-v1',
              meshes: [],
              driversChecked: 6,
              brokenDrivers: [],
              shapeKeyErrors: [],
              poseChecks: [],
              missingObjects: [],
              missingImages: [],
              missingLibraries: [],
              warnings: [],
              errors: [],
            },
          },
        }}
        onResolve={onResolve}
        onSaveAssembly={vi.fn()}
        onBuildAssembly={onBuildAssembly}
        onCancelJob={vi.fn()}
      />,
    );

    // Dynamic head & custom multi ears slot buttons appear
    expect(screen.getByRole('button', { name: '头/脸' })).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: '兽耳' }));
    // Stacking two items in a custom `multi` slot works!
    fireEvent.click(screen.getByRole('button', { name: /猫耳左/ }));
    fireEvent.click(screen.getByRole('button', { name: /猫耳右/ }));
    expect(screen.getByText('已锁定搭配槽位 (3)')).toBeInTheDocument();

    // Expand advanced recipe editor & configure exact_restore + materialDrawOrder
    const recipeEditor = screen.getByTestId('outfit-recipe-editor');
    fireEvent.click(within(recipeEditor).getByRole('button', { name: /装配配方（高级）/ }));
    fireEvent.change(within(recipeEditor).getByLabelText('装配模式'), {
      target: { value: 'exact_restore' },
    });
    fireEvent.change(within(recipeEditor).getByLabelText('材质绘制顺序'), {
      target: { value: 'slot:body\nslot:head\nslot:ears' },
    });
    fireEvent.change(within(recipeEditor).getByLabelText('贴图策略'), {
      target: { value: 'preserve_aliases' },
    });

    fireEvent.click(screen.getByRole('button', { name: '生成 L3 装配模型 (PMX)' }));
    await waitFor(() => {
      expect(onBuildAssembly).toHaveBeenCalledWith(
        expect.objectContaining({
          targetFormat: 'pmx',
          recipe: expect.objectContaining({
            mode: 'exact_restore',
            blender: expect.objectContaining({
              armatureMergePolicy: 'merge_incremental_bones',
            }),
            pmx: expect.objectContaining({
              materialDrawOrder: ['slot:body', 'slot:head', 'slot:ears'],
              texturePolicy: 'preserve_aliases',
            }),
          }),
        }),
      );
    });

    // Exact restore & consistency badges rendered
    expect(screen.getByTestId('outfit-exact-restore-badge')).toHaveTextContent('exactRestoreVerified');
    expect(screen.getByTestId('outfit-consistency-report')).toHaveTextContent('驱动 6 (坏 0)');

    // Changing baseSlot re-triggers onResolve
    onResolve.mockClear();
    fireEvent.change(within(recipeEditor).getByLabelText('基础素体槽位'), {
      target: { value: 'head' },
    });
    await waitFor(() => {
      expect(onResolve).toHaveBeenCalledWith(
        expect.objectContaining({
          recipe: expect.objectContaining({ baseSlot: 'head' }),
        }),
      );
    });
  });

  it('PartsWardrobeView keyword editor preserves commas/spaces while typing and validates inline custom slot keys', async () => {
    const earsPart: PartItem = {
      ...buildDemoParts()[0],
      id: 'part-kw-1',
      displayName: '兽耳件',
      slot: 'ears',
    };
    const onSavePartSlots = vi.fn().mockImplementation(async (slots: PartSlotDefinition[]) => slots);
    const onUpdateBinding = vi.fn().mockResolvedValue(undefined);

    render(
      <PartsWardrobeView
        parts={[earsPart]}
        loading={false}
        indexing={false}
        canIndexCurrent={false}
        slotDefinitions={DEFAULT_PART_SLOTS}
        onSavePartSlots={onSavePartSlots}
        onRefresh={vi.fn()}
        onIndexCurrentCommit={vi.fn()}
        onUpdateBinding={onUpdateBinding}
        onExtractPart={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    // 1. Typing commas and spaces into existing slot keyword input does NOT get swallowed
    fireEvent.click(screen.getByRole('button', { name: '槽位管理' }));
    const manager = screen.getByTestId('part-slot-manager');
    const kwInput = within(manager).getByLabelText('槽位关键词 body') as HTMLInputElement;
    fireEvent.change(kwInput, { target: { value: 'body, skin，素体, my body' } });
    expect(kwInput.value).toBe('body, skin，素体, my body');
    fireEvent.click(within(manager).getByRole('button', { name: '保存槽位配置' }));
    await waitFor(() => {
      expect(onSavePartSlots).toHaveBeenCalledTimes(1);
    });
    const savedBody = (onSavePartSlots.mock.calls[0][0] as PartSlotDefinition[]).find(
      (s) => s.key === 'body',
    )!;
    expect(savedBody.keywords).toEqual(['body', 'skin', '素体', 'my body']);

    // 2. Inline custom slot key rejects invalid key before calling onUpdateBinding
    fireEvent.click(screen.getByTitle('重命名、改槽位或手动分组（重扫保留人工绑定）'));
    const editor = screen.getByTestId('part-editor-part-kw-1');
    fireEvent.change(within(editor).getByLabelText('自定义槽位键'), {
      target: { value: 'bad slot/!' },
    });
    fireEvent.click(within(editor).getByRole('button', { name: '保存绑定' }));
    expect(within(editor).getByRole('alert')).toHaveTextContent('自定义槽位键');
    expect(onUpdateBinding).not.toHaveBeenCalled();

    // Valid uppercase custom key normalizes cleanly to lowercase
    fireEvent.change(within(editor).getByLabelText('自定义槽位键'), {
      target: { value: '  Fox_Tail ' },
    });
    fireEvent.click(within(editor).getByRole('button', { name: '保存绑定' }));
    await waitFor(() => {
      expect(onUpdateBinding).toHaveBeenCalledWith(
        'part-kw-1',
        expect.objectContaining({ slot: 'fox_tail' }),
      );
    });
  });

  it('syncs Gap 4.1 DEFAULT_PART_SLOTS keywords and verifies AssemblyRecipeEditor toggles round-trip cleanly', async () => {
    const bodyDef = DEFAULT_PART_SLOTS.find((s) => s.key === 'body')!;
    const headDef = DEFAULT_PART_SLOTS.find((s) => s.key === 'head')!;
    const accDef = DEFAULT_PART_SLOTS.find((s) => s.key === 'accessory')!;

    for (const kw of ['乳头', '肩头', '指头', '脚趾', '趾甲', '骨头', '锁骨', '躯干', '乳', '臀', '腰', '背', '腹', '局部结构', '体毛']) {
      expect(bodyDef.keywords).toContain(kw);
    }
    expect(headDef.keywords).not.toContain('头');
    for (const kw of ['头部', '头模', '头皮', '头顶', '素头', '裸头', '头骨', '含泪', '泪', '潮红', '浅绯', '红晕', '頬', 'まつげ', 'まゆ']) {
      expect(headDef.keywords).toContain(kw);
    }
    for (const kw of ['飾', '腰封', '帯']) {
      expect(accDef.keywords).toContain(kw);
    }

    const onBuildAssembly = vi.fn().mockResolvedValue(undefined);
    const bodyPart = buildDemoParts()[0];

    render(
      <OutfitBuilderView
        parts={[bodyPart]}
        initialSlots={[
          { slot: 'body', assetId: bodyPart.assetId, commitId: bodyPart.commitId, assetName: bodyPart.displayName, level: 'L2' },
        ]}
        resolved={buildDemoResolveAssembly({
          name: '配方开关测试',
          slots: [{ slot: 'body', assetId: bodyPart.assetId, commitId: bodyPart.commitId }],
          requestedOutputs: ['sources', 'pmx', 'blend'],
        })}
        resolving={false}
        building={false}
        saving={false}
        activeJob={null}
        lastBuildResult={{
          jobId: 'job-docs-1',
          status: 'succeeded',
          targetFormat: 'pmx',
          verificationReport: {
            ok: true,
            preservedDocFiles: ['Read me.txt', '原皮使用规则.txt'],
          },
        }}
        onResolve={vi.fn()}
        onSaveAssembly={vi.fn()}
        onBuildAssembly={onBuildAssembly}
        onCancelJob={vi.fn()}
      />,
    );

    const recipeEditor = screen.getByTestId('outfit-recipe-editor');
    fireEvent.click(within(recipeEditor).getByRole('button', { name: /装配配方（高级）/ }));

    const pruneBones = within(recipeEditor).getByLabelText('换装时清理原基底未引用多余骨骼') as HTMLInputElement;
    const prunePhysics = within(recipeEditor).getByLabelText('清理孤立物理刚体/关节') as HTMLSelectElement;
    const includeDocs = within(recipeEditor).getByLabelText('自动打包作者说明与使用规则') as HTMLInputElement;

    expect(pruneBones.checked).toBe(false);
    expect(prunePhysics.value).toBe('auto');
    expect(includeDocs.checked).toBe(true);

    // Entering hideBaseObjects + enabling pruneUnusedBones while keeping prunePhysics on 'auto'
    // MUST omit explicit pruneOrphanPhysicsHelpers so backend smart default applies!
    fireEvent.change(within(recipeEditor).getByLabelText('隐藏基础对象'), {
      target: { value: 'Base_OldTop' },
    });
    fireEvent.click(pruneBones);
    expect(prunePhysics.value).toBe('auto');
    fireEvent.click(includeDocs);
    expect(includeDocs.checked).toBe(false);

    fireEvent.click(screen.getByRole('button', { name: '生成 L3 装配模型 (PMX)' }));
    await waitFor(() => {
      expect(onBuildAssembly).toHaveBeenCalledTimes(1);
    });
    const firstRecipe = onBuildAssembly.mock.calls[0][0].recipe;
    expect(firstRecipe.blender.pruneUnusedBones).toBe(true);
    expect(firstRecipe.blender.hideBaseObjects).toEqual(['Base_OldTop']);
    expect('pruneOrphanPhysicsHelpers' in firstRecipe.blender).toBe(false);
    expect(firstRecipe.pmx.includeDocFiles).toBe(false);

    // Explicitly toggling 'off' / 'on' serializes boolean false / true
    fireEvent.change(prunePhysics, { target: { value: 'off' } });
    fireEvent.click(screen.getByRole('button', { name: '生成 L3 装配模型 (PMX)' }));
    await waitFor(() => {
      expect(onBuildAssembly).toHaveBeenCalledTimes(2);
    });
    expect(onBuildAssembly.mock.calls[1][0].recipe.blender.pruneOrphanPhysicsHelpers).toBe(false);

    fireEvent.change(prunePhysics, { target: { value: 'on' } });
    fireEvent.click(screen.getByRole('button', { name: '生成 L3 装配模型 (PMX)' }));
    await waitFor(() => {
      expect(onBuildAssembly).toHaveBeenCalledTimes(3);
    });
    expect(onBuildAssembly.mock.calls[2][0].recipe.blender.pruneOrphanPhysicsHelpers).toBe(true);

    expect(screen.getByTestId('outfit-preserved-docs')).toHaveTextContent('Read me.txt');
    expect(screen.getByTestId('outfit-preserved-docs')).toHaveTextContent('原皮使用规则.txt');
  });

  it('OutfitBuilderView UX overhaul: L2-first default, L1 grouped 1-click select, body auto-lock/unlock, RPG slot grid & quick saved bar', async () => {
    const bodyAc: PartItem = {
      ...buildDemoParts()[0],
      id: 'p-body-ac',
      assetId: 'asset-body-ac',
      commitId: 'c-body-ac',
      partAssetId: 'part-body-ac',
      partCommitId: 'pc-body-ac',
      characterName: '安克雷奇',
      assetName: '12 睡衣新版',
      displayName: '安克雷奇素体 L2',
      slot: 'body',
      level: 'L2',
      sourceFormat: 'pmx',
    };
    const headL2Ac: PartItem = {
      ...bodyAc,
      id: 'p-head-l2',
      assetId: 'asset-head-l2',
      commitId: 'c-head-l2',
      partAssetId: 'part-head-l2',
      partCommitId: 'pc-head-l2',
      displayName: '12 睡衣新版整头 L2',
      slot: 'head',
      level: 'L2',
      sourceFormat: 'pmx',
    };
    const headL1Blush: PartItem = {
      ...bodyAc,
      id: 'occ-head-blush',
      occurrenceId: 'occ-head-blush',
      assetId: 'asset-src-12',
      commitId: 'c-src-12',
      partAssetId: null,
      partCommitId: null,
      assetName: '12 睡衣新版',
      displayName: 'AC_潮红',
      slot: 'head',
      level: 'L1',
      sourceFormat: 'pmx',
    };
    const headL1Tear: PartItem = {
      ...headL1Blush,
      id: 'occ-head-tear',
      occurrenceId: 'occ-head-tear',
      displayName: 'AC_含泪',
    };
    const hairOtherChar: PartItem = {
      ...bodyAc,
      id: 'p-hair-nakh',
      assetId: 'asset-hair-nakh',
      commitId: 'c-hair-nakh',
      partAssetId: 'part-hair-nakh',
      partCommitId: 'pc-hair-nakh',
      characterName: '纳西莫夫',
      assetName: '赛车服',
      displayName: '纳西莫夫双马尾 BL',
      slot: 'hair',
      level: 'L2',
      sourceFormat: 'blend',
    };

    const saved = buildDemoSavedAssemblies();
    const onResolve = vi.fn().mockResolvedValue(undefined);
    const onRefreshSaved = vi.fn();

    // 1. L2-first default + auto-lock + RPG slot click-to-focus + quick saved bar + L1 group select
    const { unmount } = render(
      <OutfitBuilderView
        parts={[headL1Blush, headL1Tear, headL2Ac, bodyAc, hairOtherChar]}
        resolved={null}
        resolving={false}
        building={false}
        saving={false}
        activeJob={null}
        lastBuildResult={null}
        savedAssemblies={saved}
        onRefreshSavedAssemblies={onRefreshSaved}
        onResolve={onResolve}
        onSaveAssembly={vi.fn()}
        onBuildAssembly={vi.fn()}
        onCancelJob={vi.fn()}
      />,
    );

    // Quick saved outfits bar renders and loads in 1 click
    const quickBar = screen.getByTestId('quick-saved-outfits-bar');
    expect(within(quickBar).getByText(saved[0].name)).toBeInTheDocument();
    expect(within(quickBar).getByRole('button', { name: `查看全部 (${saved.length})` })).toBeInTheDocument();

    // Pick body -> auto-locks character to 安克雷奇 and format to PMX
    fireEvent.click(screen.getByRole('button', { name: /安克雷奇素体 L2/ }));
    const lockPill = screen.getByTestId('outfit-autolock-pill');
    expect(lockPill).toHaveTextContent('已锁定: 安克雷奇 · PMX');
    expect((screen.getByTestId('outfit-character-filter') as HTMLSelectElement).value).toBe('安克雷奇');

    // Click RPG empty slot card for head -> focuses left panel on head slot
    fireEvent.click(screen.getByTestId('rpg-slot-head'));
    // L2 standalone head part is shown by default while L1 slices are hidden
    expect(screen.getByRole('button', { name: /12 睡衣新版整头 L2/ })).toBeInTheDocument();
    expect(screen.queryByText('AC_潮红')).not.toBeInTheDocument();

    // Switch to 全部 -> L2 appears before L1 group
    fireEvent.click(within(screen.getByTestId('outfit-level-filter')).getByRole('button', { name: '全部' }));
    const l2Node = screen.getByRole('button', { name: /12 睡衣新版整头 L2/ });
    const l1Group = screen.getByTestId('l1-group-asset-src-12-head');
    expect(Boolean(l2Node.compareDocumentPosition(l1Group) & Node.DOCUMENT_POSITION_FOLLOWING)).toBe(true);

    // Switch to L1 材质切片 -> 1-click 「整组选入」 selects both AC_潮红 and AC_含泪
    fireEvent.click(within(screen.getByTestId('outfit-level-filter')).getByRole('button', { name: 'L1 材质切片' }));
    expect(within(l1Group).getByText('(2 个材质切片)')).toBeInTheDocument();
    fireEvent.click(within(l1Group).getByRole('button', { name: '整组选入' }));
    expect(screen.getByText('已锁定搭配槽位 (3)')).toBeInTheDocument();
    expect(within(l1Group).getByRole('button', { name: '取消整组' })).toBeInTheDocument();

    // Unchecking and re-selecting a single L1 slice preserves its same-group sibling!
    fireEvent.click(within(l1Group).getByRole('button', { name: /AC_潮红/ }));
    expect(screen.getByText('已锁定搭配槽位 (2)')).toBeInTheDocument();
    fireEvent.click(within(l1Group).getByRole('button', { name: /AC_潮红/ }));
    expect(screen.getByText('已锁定搭配槽位 (3)')).toBeInTheDocument();
    expect(within(l1Group).getByRole('button', { name: '取消整组' })).toBeInTheDocument();

    // Selecting an L2 part on the same exclusive slot replaces the L1 slices
    fireEvent.click(within(screen.getByTestId('outfit-level-filter')).getByRole('button', { name: 'L2 独立部件' }));
    fireEvent.click(screen.getByRole('button', { name: /12 睡衣新版整头 L2/ }));
    expect(screen.getByText('已锁定搭配槽位 (2)')).toBeInTheDocument();

    // Click RPG slot card for hair -> locked out 纳西莫夫 BL part until unlocked
    fireEvent.click(screen.getByTestId('rpg-slot-hair'));
    expect(screen.queryByRole('button', { name: /纳西莫夫双马尾 BL/ })).not.toBeInTheDocument();

    // 1-click unlock restores cross-character & cross-format kitbash
    fireEvent.click(within(lockPill).getByRole('button', { name: '解锁筛选' }));
    expect(screen.queryByTestId('outfit-autolock-pill')).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: /纳西莫夫双马尾 BL/ })).toBeInTheDocument();

    unmount();

    // 2. When only L1 items exist, level toggle falls back cleanly to 全部
    //    AND reloading a saved L1 outfit preserves explicit occurrenceId & falls back for legacy omitted occurrenceId
    const onResolveReload = vi.fn().mockResolvedValue(undefined);
    render(
      <OutfitBuilderView
        parts={[headL1Blush, headL1Tear]}
        resolved={null}
        resolving={false}
        building={false}
        saving={false}
        activeJob={null}
        lastBuildResult={null}
        savedAssemblies={[
          {
            assetId: 'saved-l1-with-occ',
            name: 'L1头部切片搭配',
            kind: 'outfit',
            latestCommitId: 'c-saved-1',
            latestVersionLabel: 'v1.0',
            totalRawSize: 1024,
            updatedAt: '2026-12-25T10:00:00Z',
            slots: [
              {
                slot: 'head',
                assetId: headL1Blush.assetId,
                commitId: headL1Blush.commitId,
                occurrenceId: 'occ-head-blush',
                assetName: 'AC_潮红',
                level: 'L1',
              },
              {
                slot: 'head',
                assetId: headL1Tear.assetId,
                commitId: headL1Tear.commitId,
                occurrenceId: null,
                assetName: 'AC_含泪',
                level: 'L1',
              },
            ],
          },
        ]}
        onResolve={onResolveReload}
        onSaveAssembly={vi.fn()}
        onBuildAssembly={vi.fn()}
        onCancelJob={vi.fn()}
      />,
    );
    fireEvent.click(screen.getByTestId('rpg-slot-head'));
    expect(screen.getByText('AC_潮红')).toBeInTheDocument();
    expect(screen.getByText('AC_含泪')).toBeInTheDocument();

    fireEvent.click(within(screen.getByTestId('quick-saved-outfits-bar')).getByRole('button', { name: /L1头部切片搭配/ }));
    await waitFor(() => {
      expect(onResolveReload).toHaveBeenCalledWith(
        expect.objectContaining({
          slots: [
            expect.objectContaining({ occurrenceId: 'occ-head-blush', assetName: 'AC_潮红' }),
            expect.objectContaining({ occurrenceId: 'occ-head-tear', assetName: 'AC_含泪' }),
          ],
        }),
      );
    });
  });
});
