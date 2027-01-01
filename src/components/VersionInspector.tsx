import { useEffect, useMemo, useRef, useState } from 'react';
import {
  Box,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  CloudDownload,
  CloudOff,
  CloudUpload,
  Copy,
  Download,
  FolderOpen,
  GitBranch,
  GitCompareArrows,
  GitMerge,
  History,
  Image as ImageIcon,
  ImageOff,
  Layers,
  Loader2,
  Maximize2,
  Minimize2,
  Pin,
  Plus,
  RefreshCw,
  RotateCcw,
  ScanLine,
  SlidersHorizontal,
  Sparkles,
  Star,
  Tag,
  Trash2,
  Upload,
  X,
} from 'lucide-react';
import type { CoverChoice } from '../utils/gallery';
import { copyTextToClipboard, formatAssetRef, formatVersionRef } from '../utils/aiRef';
import { buildRawFileUrl } from '../api/vaultApi';
import type {
  AssetAvailability,
  AssetGraphResponse,
  BranchCompositionSummary,
  CategoryRecord,
  DependentBranchSummary,
  FileRole,
  GraphCommitNode,
  NasPushTelemetry,
  PartItem,
  RefKind,
  VariantDetailResponse,
  VariantSummary,
  VersionFile,
  VersionRecord,
} from '../types/models';
import { driftStatusMeta } from '../utils/branchDrift';
import { slotLabel } from './PartsWardrobeView';
import {
  assetKindLabel,
  FILE_ROLE_META,
  formatBytes,
  formatExactTime,
  formatRelativeTime,
  PRESET_ASSET_KINDS,
  shortHash,
} from '../utils/format';
import { BranchGraph } from './BranchGraph';
import { ModelPreviewLightbox } from './ModelPreviewLightbox';

interface VersionInspectorProps {
  onClose?: () => void;
  isExpanded?: boolean;
  onToggleExpand?: () => void;
  coverChoice?: CoverChoice;
  onChooseCover?: (choice?: CoverChoice) => void;
  variant: VariantSummary | null;
  detail: VariantDetailResponse | null;
  graph: AssetGraphResponse | null;
  v2Enabled: boolean;
  loading: boolean;
  selectedVersionId: string | null;
  onSelectVersion: (versionId: string) => void;
  compareSelection: string[];
  onToggleCompareSelection: (versionId: string) => void;
  onClearCompareSelection: () => void;
  onOpenCompare: (fromId: string, toId: string) => void;
  onOpenRestore: (version: VersionRecord) => void;
  onOpenCreateBranch: (commit: GraphCommitNode) => void;
  onOpenDownload: (commit: GraphCommitNode) => void;
  onOpenPreview3d?: (commit: GraphCommitNode) => void;
  onOpenMerge: () => void;
  onOpenPruneHistory?: () => void;
  onOpenDeleteModel?: (variant: VariantSummary) => void;
  onDeleteRef?: (kind: RefKind, name: string) => void;
  onToggleRelease: (version: VersionRecord) => void;
  onImportSavePoints: () => void;
  importingSavePoints: boolean;
  nasConfigured: boolean;
  pushingToNas: boolean;
  nasPushProgress?: NasPushTelemetry | null;
  onPushToNas: (version: VersionRecord) => void;
  onCancelNasPush?: (jobId: string) => void;
  onUploadThumbnail?: (variantId: string, file: File, slot: 0 | 1) => Promise<void>;
  onDeleteThumbnail?: (variantId: string, slot: 0 | 1) => Promise<void>;
  uploadingThumbSlot?: 0 | 1 | null;
  onOpenSnapshot: () => void;
  onOpenFolder: (path: string) => void;
  onCopyPath: (path: string) => void;
  onCopiedAiRef?: (refText: string, label: string) => void;
  categories?: CategoryRecord[];
  assignedCategoryIds?: string[];
  assetKind?: string;
  onSaveAssetCategories?: (categoryIds: string[], assetKind?: string) => Promise<void>;
  indexedParts?: PartItem[];
  indexingParts?: boolean;
  propagatingSync?: boolean;
  onQuickIndexParts?: (commit: GraphCommitNode) => void;
  onOpenBranchSync?: (composition: BranchCompositionSummary, tab: 'sync' | 'config') => void;
  onOpenBindBranch?: (branchName: string) => void;
  onPropagateBranch?: (baseBranchName: string) => void;
  onMarkShadowSynced?: (composition: BranchCompositionSummary) => void;
  onOpenSnapshotForShadow?: (composition: BranchCompositionSummary) => void;
  onJumpToShadowAsset?: (shadow: DependentBranchSummary) => void;
  onPreviewShadow?: (shadow: DependentBranchSummary) => void;
  onHydrateCommit?: (commitId: string) => Promise<void> | void;
  hydratingCommitId?: string | null;
  canPinLocalCache?: boolean;
  isPinnedLocalCache?: boolean;
  onTogglePinLocalCache?: () => void;
  showThumbnails?: boolean;
}

const FILE_GROUP_ORDER: FileRole[] = ['blend', 'pmx', 'texture', 'md', 'vmd', 'thumbnail', 'other'];

function InspectorAvailabilityBadge({ availability }: { availability: AssetAvailability }) {
  if (availability === 'source_offline') {
    return (
      <span className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-md bg-sky-500/15 border border-sky-400/40 text-sky-300 text-[10px] font-medium">
        <CloudOff className="w-3 h-3" />
        <span>源文件离线（仍可下载）</span>
      </span>
    );
  }
  if (availability === 'archived') {
    return (
      <span className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-md bg-emerald-500/12 border border-emerald-400/35 text-emerald-300 text-[10px] font-medium">
        <CheckCircle2 className="w-3 h-3" />
        <span>已存档</span>
      </span>
    );
  }
  return (
    <span className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-md bg-slate-500/15 border border-slate-500/30 text-[#9BA5B8] text-[10px] font-medium">
      <ScanLine className="w-3 h-3" />
      <span>仅扫描</span>
    </span>
  );
}

export function VersionInspector({
  onClose,
  isExpanded,
  onToggleExpand,
  coverChoice,
  onChooseCover,
  variant,
  detail,
  graph,
  v2Enabled,
  loading,
  selectedVersionId,
  onSelectVersion,
  compareSelection,
  onToggleCompareSelection,
  onClearCompareSelection,
  onOpenCompare,
  onOpenRestore,
  onOpenCreateBranch,
  onOpenDownload,
  onOpenPreview3d,
  onOpenMerge,
  onOpenPruneHistory,
  onOpenDeleteModel,
  onDeleteRef,
  onToggleRelease,
  onImportSavePoints,
  importingSavePoints,
  nasConfigured,
  pushingToNas,
  nasPushProgress = null,
  onPushToNas,
  onCancelNasPush,
  onUploadThumbnail,
  onDeleteThumbnail,
  uploadingThumbSlot = null,
  onOpenSnapshot,
  onOpenFolder,
  onCopyPath,
  onCopiedAiRef,
  categories = [],
  assignedCategoryIds = [],
  assetKind = 'model',
  onSaveAssetCategories,
  indexedParts = [],
  indexingParts = false,
  propagatingSync = false,
  onQuickIndexParts,
  onOpenBranchSync,
  onOpenBindBranch,
  onPropagateBranch,
  onMarkShadowSynced,
  onOpenSnapshotForShadow,
  onJumpToShadowAsset,
  onPreviewShadow,
  onHydrateCommit,
  hydratingCommitId = null,
  canPinLocalCache = false,
  isPinnedLocalCache = false,
  onTogglePinLocalCache,
  showThumbnails = true,
}: VersionInspectorProps) {
  const [branchFilter, setBranchFilter] = useState<string>('ALL');
  const [compareMode, setCompareMode] = useState(false);
  const [copiedPath, setCopiedPath] = useState(false);
  const [copiedHeaderRef, setCopiedHeaderRef] = useState(false);
  const [copiedCommitId, setCopiedCommitId] = useState<string | null>(null);
  const copyRefTimerRef = useRef<number | null>(null);
  const copyCommitTimerRef = useRef<number | null>(null);
  const [groupPopoverOpen, setGroupPopoverOpen] = useState(false);
  const [draftCategoryIds, setDraftCategoryIds] = useState<string[]>([]);
  const [draftAssetKind, setDraftAssetKind] = useState<string>('model');
  const [savingCategories, setSavingCategories] = useState(false);
  const [failedUrl, setFailedUrl] = useState<string | null>(null);
  const [previewSlot, setPreviewSlot] = useState<0 | 1>(0);
  const [tempLoadPreview, setTempLoadPreview] = useState(false);
  const [lightboxOpen, setLightboxOpen] = useState(false);
  const [internalExpanded, setInternalExpanded] = useState(false);
  const isControlledExpanded = typeof isExpanded === 'boolean';
  const expanded = isControlledExpanded ? isExpanded : internalExpanded;
  const handleToggleExpand = () => {
    if (!isControlledExpanded) {
      setInternalExpanded((prev) => !prev);
    }
    onToggleExpand?.();
  };
  const fileInputSlot0Ref = useRef<HTMLInputElement | null>(null);
  const fileInputSlot1Ref = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    setFailedUrl(null);
    setPreviewSlot(coverChoice === 1 ? 1 : 0);
    setTempLoadPreview(false);
    setLightboxOpen(false);
    setCopiedHeaderRef(false);
    setCopiedCommitId(null);
  }, [variant?.id, coverChoice]);

  useEffect(
    () => () => {
      if (copyRefTimerRef.current != null) window.clearTimeout(copyRefTimerRef.current);
      if (copyCommitTimerRef.current != null) window.clearTimeout(copyCommitTimerRef.current);
    },
    [],
  );

  const slot0Raw = variant?.thumbnailPath ?? variant?.previewImages?.[0] ?? null;
  const slot1Raw =
    variant?.secondaryThumbnailPath ??
    (variant?.previewImages && variant.previewImages.length > 1
      ? variant.previewImages[1]
      : null);
  const slot0Url = buildRawFileUrl(slot0Raw);
  const slot1Url = buildRawFileUrl(slot1Raw);
  const activePreviewUrl = previewSlot === 0 ? slot0Url : slot1Url;
  const lightboxImages = useMemo(
    () =>
      [slot0Url, slot1Url].filter(
        (u): u is string => Boolean(u) && u !== failedUrl,
      ),
    [slot0Url, slot1Url, failedUrl],
  );
  const lightboxInitialIndex = useMemo(() => {
    if (!activePreviewUrl) return 0;
    const idx = lightboxImages.indexOf(activePreviewUrl);
    return idx >= 0 ? idx : 0;
  }, [lightboxImages, activePreviewUrl]);
  const [openGroups, setOpenGroups] = useState<Record<string, boolean>>({
    blend: true,
    pmx: true,
    texture: false,
    md: false,
    vmd: false,
  });

  const versions = detail?.versions ?? [];

  // Unified graph commits: prefer v2 DAG graph commits, fallback cleanly to v1 linear versions
  const graphCommits: GraphCommitNode[] = useMemo(() => {
    if (graph && graph.commits.length > 0) return graph.commits;
    return versions.map((v) => ({
      id: v.id,
      variantId: v.variantId,
      parents: v.parentVersionId ? [v.parentVersionId] : [],
      branchName: v.branchName,
      versionLabel: v.versionLabel,
      message: v.message,
      isRelease: v.isRelease,
      sourceType: v.sourceType,
      sourceRef: v.sourceRef,
      thumbnailPath: v.thumbnailPath,
      totalRawSize: v.totalRawSize,
      totalStoredSize: v.totalStoredSize,
      fileCount: v.fileCount,
      pmxStats: v.pmxStats,
      availability: variant?.availability ?? 'archived',
      branches: v.id === detail?.variant.activeVersionId ? [v.branchName || 'main'] : [],
      tags: [],
      createdAt: v.createdAt,
    }));
  }, [graph, versions, variant?.availability, detail?.variant.activeVersionId]);

  const refs = graph?.refs ?? [];
  const branchCompositions = graph?.branchCompositions ?? [];
  const dependentBranches = graph?.dependentBranches ?? [];
  const branchRefs = useMemo(() => refs.filter((r) => r.kind === 'branch'), [refs]);

  const branches = useMemo(() => {
    const set = new Set<string>();
    for (const r of branchRefs) set.add(r.name);
    for (const c of graphCommits) set.add(c.branchName || 'main');
    return Array.from(set);
  }, [branchRefs, graphCommits]);

  const effectiveBranch =
    branchFilter !== 'ALL' && !branches.includes(branchFilter) ? 'ALL' : branchFilter;

  const visibleCommits = useMemo(
    () =>
      effectiveBranch === 'ALL'
        ? graphCommits
        : graphCommits.filter(
            (c) =>
              c.branchName === effectiveBranch ||
              c.branches.includes(effectiveBranch),
          ),
    [graphCommits, effectiveBranch],
  );

  const selectedCommit = useMemo(
    () =>
      graphCommits.find((c) => c.id === selectedVersionId) ??
      graphCommits.find((c) => c.id === detail?.variant.activeVersionId) ??
      graphCommits[0] ??
      null,
    [graphCommits, selectedVersionId, detail?.variant.activeVersionId],
  );

  const selectedVersionRecord: VersionRecord | null = useMemo(() => {
    if (!selectedCommit) return null;
    const fromV1 = versions.find((v) => v.id === selectedCommit.id);
    if (fromV1) return fromV1;
    return {
      id: selectedCommit.id,
      variantId: variant?.id ?? '',
      parentVersionId: selectedCommit.parents[0] ?? null,
      branchName: selectedCommit.branchName,
      versionLabel: selectedCommit.versionLabel,
      message: selectedCommit.message,
      isRelease: selectedCommit.isRelease,
      sourceType: selectedCommit.sourceType,
      sourceRef: selectedCommit.sourceRef,
      thumbnailPath: selectedCommit.thumbnailPath,
      totalRawSize: selectedCommit.totalRawSize,
      totalStoredSize: selectedCommit.totalStoredSize,
      fileCount: selectedCommit.fileCount,
      pmxStats: selectedCommit.pmxStats,
      createdAt: selectedCommit.createdAt,
    };
  }, [selectedCommit, versions, variant?.id]);

  const displayFiles: VersionFile[] = useMemo(() => {
    if (!detail) return [];
    if (detail.currentFiles.length > 0) return detail.currentFiles;
    return detail.workingFiles;
  }, [detail]);

  const groupedFiles = useMemo(() => {
    const map = new Map<FileRole, VersionFile[]>();
    for (const role of FILE_GROUP_ORDER) {
      map.set(role, []);
    }
    for (const file of displayFiles) {
      const bucket = map.get(file.role) ?? [];
      bucket.push(file);
      map.set(file.role, bucket);
    }
    return FILE_GROUP_ORDER.filter((role) => (map.get(role)?.length ?? 0) > 0).map((role) => ({
      role,
      files: map.get(role)!,
    }));
  }, [displayFiles]);

  const handleCopy = () => {
    if (!variant?.workDir) return;
    onCopyPath(variant.workDir);
    setCopiedPath(true);
    window.setTimeout(() => setCopiedPath(false), 1600);
  };

  const activeAiRefPreview = useMemo(() => {
    if (!variant) return '';
    return selectedCommit
      ? formatVersionRef(variant, selectedCommit, { assetKind })
      : formatAssetRef(variant, { assetKind });
  }, [variant, selectedCommit, assetKind]);

  const handleCopyHeaderAiRef = async () => {
    if (!activeAiRefPreview) return;
    const ok = await copyTextToClipboard(activeAiRefPreview);
    if (ok) {
      setCopiedHeaderRef(true);
      if (copyRefTimerRef.current != null) window.clearTimeout(copyRefTimerRef.current);
      copyRefTimerRef.current = window.setTimeout(() => setCopiedHeaderRef(false), 1800);
      onCopiedAiRef?.(
        activeAiRefPreview,
        selectedCommit ? `版本 ${selectedCommit.versionLabel} AI 引用` : '资产 AI 引用',
      );
    }
  };

  const handleCopyCommitAiRef = async (commit: GraphCommitNode) => {
    if (!variant) return;
    const refText = formatVersionRef(variant, commit, { assetKind });
    const ok = await copyTextToClipboard(refText);
    if (ok) {
      setCopiedCommitId(commit.id);
      if (copyCommitTimerRef.current != null) window.clearTimeout(copyCommitTimerRef.current);
      copyCommitTimerRef.current = window.setTimeout(() => setCopiedCommitId(null), 1800);
      onCopiedAiRef?.(refText, `版本 ${commit.versionLabel} AI 引用`);
    }
  };

  const handleCompareButton = () => {
    if (compareSelection.length === 2) {
      onOpenCompare(compareSelection[0], compareSelection[1]);
      return;
    }
    if (graphCommits.length < 2) return;
    const currentIdx = selectedCommit
      ? graphCommits.findIndex((c) => c.id === selectedCommit.id)
      : 0;
    const target = graphCommits[currentIdx >= 0 ? currentIdx : 0];
    const older =
      graphCommits.find((c) => c.id === target.parents[0]) ??
      graphCommits[currentIdx + 1] ??
      graphCommits[currentIdx === 0 ? 1 : 0];
    if (target && older && target.id !== older.id) {
      onOpenCompare(older.id, target.id);
    }
  };

  const toggleGroup = (role: string) => {
    setOpenGroups((prev) => ({ ...prev, [role]: !prev[role] }));
  };

  if (!variant) {
    return (
      <aside className="w-[368px] shrink-0 bg-[#14171D] border-l border-[#242934] flex flex-col items-center justify-center p-6 text-center">
        <div className="w-12 h-12 rounded-2xl bg-[#1A1F29] border border-[#283040] flex items-center justify-center mb-3">
          <History className="w-6 h-6 text-[#647087]" />
        </div>
        <div className="text-[13.5px] font-medium text-[#D2D9E6]">分支图与版本详情面板</div>
        <p className="text-[12px] text-[#757F94] mt-1.5 leading-relaxed">
          在中间模型网格点击任意资产，即可浏览分支图、从历史版本开分支、独立下载或对比 PMX 结构差异。
        </p>
      </aside>
    );
  }

  const activeBranchName =
    effectiveBranch !== 'ALL'
      ? effectiveBranch
      : (selectedCommit?.branchName || 'main');

  const activeComposition = useMemo(
    () => branchCompositions.find((c) => c.branchName === activeBranchName) ?? null,
    [branchCompositions, activeBranchName],
  );

  const activeBranchDependents = useMemo(
    () => dependentBranches.filter((d) => d.baseBranchName === activeBranchName),
    [dependentBranches, activeBranchName],
  );

  const activeSourceDependents = useMemo(
    () => activeBranchDependents.filter((d) => d.branchRole !== 'export_shadow'),
    [activeBranchDependents],
  );

  const activeShadowDependents = useMemo(
    () => activeBranchDependents.filter((d) => d.branchRole === 'export_shadow'),
    [activeBranchDependents],
  );

  const pendingDependentCount = useMemo(
    () => activeSourceDependents.filter((d) => d.driftStatus !== 'up_to_date').length,
    [activeSourceDependents],
  );

  const selectedCommitParts = useMemo(() => {
    if (!selectedCommit) return [];
    return indexedParts.filter((p) => p.commitId === selectedCommit.id && !p.excluded);
  }, [indexedParts, selectedCommit]);

  const showPartsComposePanel =
    v2Enabled &&
    Boolean(
      onQuickIndexParts ||
        activeComposition ||
        activeBranchDependents.length > 0 ||
        (activeBranchName !== 'main' && onOpenBindBranch),
    );

  const savePointsAvailable = detail?.savePoints.length ?? variant.savePointsCount ?? 0;
  const effectiveAvailability: AssetAvailability =
    graph?.asset.availability ??
    variant.availability ??
    (graphCommits.length > 0 ? 'archived' : 'scanned_only');

  const expandToggleButton = (
    <button
      type="button"
      data-testid="inspector-expand-toggle"
      onClick={handleToggleExpand}
      aria-pressed={expanded}
      aria-label={expanded ? '还原侧栏' : '放大到当前页'}
      title={expanded ? '还原为右侧窄栏视图' : '放大到当前页以宽屏浏览分支图'}
      className={`h-6 px-2 rounded-md border text-[10.5px] font-medium flex items-center gap-1 transition cursor-pointer shrink-0 whitespace-nowrap ${
        expanded
          ? 'bg-[#21304A] hover:bg-[#2A3E60] border-[#4F8CFF]/55 text-[#B4D0FF]'
          : 'bg-[#171C26] hover:bg-[#212938] border-[#2C3548] text-[#B8C4D8] hover:text-white'
      }`}
    >
      {expanded ? (
        <>
          <Minimize2 className="w-3 h-3 shrink-0" />
          <span>还原侧栏</span>
        </>
      ) : (
        <>
          <Maximize2 className="w-3 h-3 shrink-0" />
          <span>放大到当前页</span>
        </>
      )}
    </button>
  );

  const headerActionButtons = (
    <>
      {canPinLocalCache && onTogglePinLocalCache && (
        <button
          type="button"
          data-testid="inspector-pin-cache-btn"
          onClick={onTogglePinLocalCache}
          aria-pressed={isPinnedLocalCache}
          className={`h-6 px-2 rounded-md border text-[10.5px] font-medium flex items-center gap-1 transition cursor-pointer shrink-0 whitespace-nowrap ${
            isPinnedLocalCache
              ? 'bg-emerald-500/20 border-emerald-400/50 text-emerald-200 hover:bg-emerald-500/30'
              : 'bg-[#1A2538] hover:bg-[#23324D] border-[#314A73] text-[#BBD7FF] hover:text-white'
          }`}
        >
          <Pin className="w-3 h-3 shrink-0" />
          <span>{isPinnedLocalCache ? '已固定缓存' : '固定到本地缓存'}</span>
        </button>
      )}
      <button
        type="button"
        data-testid="inspector-copy-ai-ref"
        onClick={() => void handleCopyHeaderAiRef()}
        title={`复制 AI 引用路径：${activeAiRefPreview}`}
        className={`h-6 px-2 rounded-md border text-[10.5px] font-medium flex items-center gap-1 transition cursor-pointer shrink-0 whitespace-nowrap ${
          copiedHeaderRef
            ? 'bg-emerald-500/20 border-emerald-400/50 text-emerald-200'
            : 'bg-[#1A2233] hover:bg-[#24324D] border-[#2E3C59] text-[#A8C6FF] hover:text-white'
        }`}
      >
        {copiedHeaderRef ? (
          <>
            <Check className="w-3 h-3 shrink-0" />
            <span>已复制</span>
          </>
        ) : (
          <>
            <Copy className="w-3 h-3 shrink-0" />
            <span>复制引用</span>
          </>
        )}
      </button>
      {expandToggleButton}
      {onOpenDeleteModel && (
        <button
          type="button"
          data-testid="inspector-delete-model-btn"
          onClick={() => onOpenDeleteModel(variant)}
          title="从当前库删除整个模型及其全部版本"
          className="h-6 px-2 rounded-md bg-rose-500/12 hover:bg-rose-500/22 border border-rose-500/35 text-[10.5px] font-medium text-rose-200 hover:text-rose-100 flex items-center gap-1 transition cursor-pointer shrink-0 whitespace-nowrap"
        >
          <Trash2 className="w-3 h-3 shrink-0" />
          <span>删除模型</span>
        </button>
      )}
    </>
  );

  const headerStatusBadges = (
    <div className="flex items-center gap-1 shrink-0 flex-wrap">
      <InspectorAvailabilityBadge availability={effectiveAvailability} />
      {selectedCommit?.isRelease && (
        <span className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-md bg-[#F5B942]/15 border border-[#F5B942]/40 text-[#FFD57A] text-[10px] font-semibold">
          <Star className="w-2.5 h-2.5 fill-[#F5B942] text-[#F5B942]" />
          正式版
        </span>
      )}
    </div>
  );

  const closeHeaderButton = onClose ? (
    <button
      type="button"
      onClick={onClose}
      aria-label="收起详情"
      className="rounded-md p-1.5 hover:bg-white/10 text-slate-400 hover:text-white cursor-pointer shrink-0"
    >
      <X size={15} />
    </button>
  ) : null;

  const headerTopRow = expanded ? (
    <div data-testid="inspector-header-top-row" className="flex items-start justify-between gap-3">
      <div className="min-w-[160px] flex-1">
        <div className="text-[11px] text-[#7D889D] truncate">
          {variant.characterName} / {variant.skinName}
        </div>
        <div className="flex items-center gap-2 mt-0.5 flex-wrap">
          <h2
            className="text-[16px] font-semibold text-[#F3F6FB] truncate"
            title={variant.name}
          >
            {variant.name}
          </h2>
          {headerStatusBadges}
        </div>
      </div>
      <div className="flex items-start gap-1.5 min-w-0 justify-end">
        <div
          data-testid="inspector-header-actions"
          className="flex items-center gap-1.5 flex-wrap justify-end min-w-0"
        >
          {headerActionButtons}
        </div>
        {closeHeaderButton}
      </div>
    </div>
  ) : (
    <div data-testid="inspector-header-top-row" className="space-y-2">
      <div className="flex items-start justify-between gap-2">
        <div className="min-w-0 flex-1">
          <div className="text-[11px] text-[#7D889D] truncate">
            {variant.characterName} / {variant.skinName}
          </div>
          <h2
            className="text-[14.5px] font-semibold text-[#F3F6FB] truncate mt-0.5"
            title={variant.name}
          >
            {variant.name}
          </h2>
        </div>
        {closeHeaderButton}
      </div>
      <div
        data-testid="inspector-header-actions"
        className="flex flex-wrap items-center gap-1.5 w-full"
      >
        {headerActionButtons}
        <div className="flex items-center gap-1 flex-wrap ml-auto">
          <InspectorAvailabilityBadge availability={effectiveAvailability} />
          {selectedCommit?.isRelease && (
            <span className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-md bg-[#F5B942]/15 border border-[#F5B942]/40 text-[#FFD57A] text-[10px] font-semibold">
              <Star className="w-2.5 h-2.5 fill-[#F5B942] text-[#F5B942]" />
              正式版
            </span>
          )}
        </div>
      </div>
    </div>
  );

  const previewCardSection = !showThumbnails && !tempLoadPreview ? (
    <div
      data-testid="inspector-thumb-hidden-bar"
      className="rounded-xl bg-[#0F1218] border border-[#242B39] px-3 py-2.5 flex items-center justify-between gap-2 text-[11.5px]"
    >
      <span className="inline-flex items-center gap-1.5 text-[#8E9AB0]">
        <ImageOff className="w-3.5 h-3.5 text-amber-300/85" />
        <span>缩略图已关闭</span>
      </span>
      <button
        type="button"
        data-testid="inspector-temp-load-preview-btn"
        onClick={() => setTempLoadPreview(true)}
        className="h-6.5 px-2.5 rounded-md bg-[#1A2438] hover:bg-[#24324D] border border-[#32466B] text-[11px] font-medium text-[#C5DCFF] cursor-pointer"
      >
        临时加载预览图
      </button>
    </div>
  ) : (
    <div
      data-testid="inspector-dual-preview"
      className="rounded-xl bg-[#0F1218] border border-[#242B39] overflow-hidden"
    >
      <div className="relative aspect-[16/9] bg-[#0B0E14] flex items-center justify-center overflow-hidden">
        {activePreviewUrl && activePreviewUrl !== failedUrl ? (
          <>
            <img
              src={activePreviewUrl}
              onError={() => setFailedUrl(activePreviewUrl)}
              alt={`${variant.name} 预览图 ${previewSlot + 1}`}
              title="点击或双击查看大图"
              onClick={() => setLightboxOpen(true)}
              onDoubleClick={() => setLightboxOpen(true)}
              className="w-full h-full object-contain cursor-zoom-in hover:scale-[1.02] transition-transform duration-200"
            />
            <button
              type="button"
              onClick={() => setLightboxOpen(true)}
              title="放大查看预览图"
              aria-label="放大查看预览图"
              className="absolute top-2 right-2 p-1 rounded-md bg-[#0D1016]/80 hover:bg-[#1E2A40] border border-white/15 text-[#DCE5F5] cursor-pointer"
            >
              <Maximize2 className="w-3 h-3" />
            </button>
          </>
        ) : (
          <div className="flex flex-col items-center gap-1 text-[#687389] text-[11px]">
            <ImageIcon className="w-5 h-5 opacity-70" />
            <span>{activePreviewUrl ? '封面无法读取，可重新上传' : `图 ${previewSlot + 1} 尚未上传`}</span>
          </div>
        )}

        {/* Slot Tabs */}
        <div className="absolute bottom-2 left-2 flex items-center gap-1 bg-[#0D1016]/85 backdrop-blur-sm p-0.5 rounded-lg border border-white/10">
          <button
            type="button"
            onClick={() => setPreviewSlot(0)}
            className={`px-2 py-0.5 rounded text-[10.5px] font-medium flex items-center gap-1 cursor-pointer transition ${
              previewSlot === 0
                ? 'bg-[#4F8CFF] text-white'
                : 'text-[#B4BECE] hover:text-white'
            }`}
          >
            <span>图 1</span>
            {slot0Url && <span className="w-1.5 h-1.5 rounded-full bg-emerald-300" />}
          </button>
          <button
            type="button"
            onClick={() => setPreviewSlot(1)}
            className={`px-2 py-0.5 rounded text-[10.5px] font-medium flex items-center gap-1 cursor-pointer transition ${
              previewSlot === 1
                ? 'bg-[#4F8CFF] text-white'
                : 'text-[#B4BECE] hover:text-white'
            }`}
          >
            <span>图 2</span>
            {slot1Url && <span className="w-1.5 h-1.5 rounded-full bg-emerald-300" />}
          </button>
        </div>
      </div>

      {onChooseCover && (slot0Url || slot1Url) && (
        <div className="mv-cover-actions">
          <span>本机封面</span>
          <button type="button" disabled={!activePreviewUrl || activePreviewUrl === failedUrl}
            aria-pressed={coverChoice === previewSlot}
            onClick={() => onChooseCover(previewSlot)}>设为封面</button>
          <button type="button" aria-pressed={coverChoice === 'missing'}
            onClick={() => onChooseCover('missing')}>标为待补</button>
          {coverChoice != null && <button type="button" onClick={() => onChooseCover()}>重置</button>}
        </div>
      )}

      {onUploadThumbnail && (
        <div className="px-2 py-1.5 border-t border-[#1E2430] bg-[#12161E] flex items-center justify-between gap-1.5">
          <input
            ref={fileInputSlot0Ref}
            type="file"
            accept="image/*"
            aria-label="选择预览图 1 文件"
            className="hidden"
            onChange={(e) => {
              const f = e.target.files?.[0];
              e.target.value = '';
              if (f && variant) {
                setPreviewSlot(0);
                void onUploadThumbnail(variant.id, f, 0);
              }
            }}
          />
          <input
            ref={fileInputSlot1Ref}
            type="file"
            accept="image/*"
            aria-label="选择预览图 2 文件"
            className="hidden"
            onChange={(e) => {
              const f = e.target.files?.[0];
              e.target.value = '';
              if (f && variant) {
                setPreviewSlot(1);
                void onUploadThumbnail(variant.id, f, 1);
              }
            }}
          />
          <div className="flex items-center gap-1.5">
            <button
              type="button"
              disabled={uploadingThumbSlot !== null}
              onClick={() => fileInputSlot0Ref.current?.click()}
              className="h-6 px-2 rounded bg-[#1A2130] hover:bg-[#242F44] disabled:opacity-45 border border-[#2C364A] text-[10.5px] text-[#C8D4EA] flex items-center gap-1 cursor-pointer"
            >
              {uploadingThumbSlot === 0 ? (
                <Loader2 className="w-3 h-3 animate-spin text-[#5E9BFF]" />
              ) : (
                <Upload className="w-3 h-3 text-[#5E9BFF]" />
              )}
              <span>上传图 1</span>
            </button>
            <button
              type="button"
              disabled={uploadingThumbSlot !== null}
              onClick={() => fileInputSlot1Ref.current?.click()}
              className="h-6 px-2 rounded bg-[#1A2130] hover:bg-[#242F44] disabled:opacity-45 border border-[#2C364A] text-[10.5px] text-[#C8D4EA] flex items-center gap-1 cursor-pointer"
            >
              {uploadingThumbSlot === 1 ? (
                <Loader2 className="w-3 h-3 animate-spin text-[#5E9BFF]" />
              ) : (
                <Upload className="w-3 h-3 text-emerald-400" />
              )}
              <span>上传图 2</span>
            </button>
          </div>
          {slot1Url && onDeleteThumbnail && (
            <button
              type="button"
              disabled={uploadingThumbSlot !== null}
              onClick={() => void onDeleteThumbnail(variant.id, 1)}
              title="移除图 2 封面"
              aria-label="清除图 2"
              className="h-6 px-1.5 rounded hover:bg-rose-500/15 text-[#7E899E] hover:text-rose-300 flex items-center gap-0.5 text-[10.5px] cursor-pointer"
            >
              <Trash2 className="w-3 h-3" />
            </button>
          )}
        </div>
      )}
    </div>
  );

  const categoriesSection = (
    <div className="space-y-1.5">
      <div className="flex flex-wrap items-center gap-1.5">
        <span className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded bg-purple-500/15 border border-purple-500/35 text-purple-200 text-[10.5px] font-medium">
          <Tag className="w-2.5 h-2.5" />
          <span>{assetKindLabel(assetKind)}</span>
        </span>
        {assignedCategoryIds.map((cid) => {
          const cat = categories.find((c) => c.id === cid);
          if (!cat) return null;
          return (
            <span
              key={cat.id}
              className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded bg-[#101319] border border-[#2A3346] text-[#CBD6E8] text-[10.5px]"
            >
              <span
                className="w-2 h-2 rounded-full shrink-0"
                style={{ backgroundColor: cat.color || '#38bdf8' }}
              />
              <span>{cat.name}</span>
            </span>
          );
        })}
        {onSaveAssetCategories && (
          <button
            type="button"
            onClick={() => {
              if (!groupPopoverOpen) {
                setDraftCategoryIds([...assignedCategoryIds]);
                setDraftAssetKind(assetKind || 'model');
              }
              setGroupPopoverOpen((v) => !v);
            }}
            className="px-2 py-0.5 rounded bg-[#1B2435] hover:bg-[#24324A] border border-[#324975] text-[10.5px] font-medium text-[#9CC0FF] transition cursor-pointer"
          >
            + 归入分组 / 改类型
          </button>
        )}
      </div>

      {groupPopoverOpen && onSaveAssetCategories && (
        <div
          data-testid="asset-group-popover"
          className="p-2.5 rounded-xl bg-[#0F1218] border border-[#344C7A] space-y-2.5 shadow-lg"
        >
          <div className="space-y-1.5">
            <div className="text-[11px] font-semibold text-[#CBD5E8]">所属自定义分组（可多选）</div>
            {categories.length === 0 ? (
              <div className="text-[11px] text-[#788296]">
                请先在左侧「自定义分组与类型」新建分组
              </div>
            ) : (
              <div className="max-h-32 overflow-y-auto space-y-1">
                {categories.map((cat) => {
                  const checked = draftCategoryIds.includes(cat.id);
                  return (
                    <label
                      key={cat.id}
                      className="flex items-center gap-2 px-2 py-1 rounded hover:bg-[#171C26] text-[11.5px] text-[#DCE3F0] cursor-pointer"
                    >
                      <input
                        type="checkbox"
                        checked={checked}
                        onChange={() =>
                          setDraftCategoryIds((prev) =>
                            prev.includes(cat.id)
                              ? prev.filter((id) => id !== cat.id)
                              : [...prev, cat.id],
                          )
                        }
                        className="accent-[#4F8CFF] cursor-pointer"
                      />
                      <span
                        className="w-2 h-2 rounded-full shrink-0"
                        style={{ backgroundColor: cat.color || '#38bdf8' }}
                      />
                      <span className="truncate">{cat.name}</span>
                    </label>
                  );
                })}
              </div>
            )}
          </div>

          <div className="space-y-1.5 pt-1 border-t border-[#1F2533]">
            <div className="text-[11px] font-semibold text-[#CBD5E8]">资产类型（支持自定义）</div>
            <div className="flex flex-wrap gap-1">
              {PRESET_ASSET_KINDS.map((pk) => (
                <button
                  key={pk.key}
                  type="button"
                  onClick={() => setDraftAssetKind(pk.key)}
                  className={`px-2 py-0.5 rounded border text-[10.5px] cursor-pointer ${
                    draftAssetKind === pk.key
                      ? 'bg-[#253046] border-[#4F8CFF]/50 text-[#9CC0FF]'
                      : 'bg-[#171B24] border-[#262D3B] text-[#98A3B8] hover:text-white'
                  }`}
                >
                  {pk.label}
                </button>
              ))}
            </div>
            <input
              type="text"
              value={draftAssetKind}
              onChange={(e) => setDraftAssetKind(e.target.value)}
              placeholder="输入自定义类型（如：精修素体、二创换装）"
              aria-label="自定义资产类型"
              className="w-full h-7 px-2 rounded-lg bg-[#171B24] border border-[#2A3244] text-[11.5px] text-white placeholder:text-[#667085] focus:outline-none focus:border-[#4F8CFF]"
            />
          </div>

          <div className="flex items-center justify-end gap-1.5">
            <button
              type="button"
              onClick={() => setGroupPopoverOpen(false)}
              className="h-7 px-2.5 rounded-lg bg-[#1B202C] text-[11px] text-[#A2ACC0] hover:text-white cursor-pointer"
            >
              取消
            </button>
            <button
              type="button"
              disabled={savingCategories}
              onClick={async () => {
                setSavingCategories(true);
                try {
                  await onSaveAssetCategories(
                    draftCategoryIds,
                    draftAssetKind.trim() || 'model',
                  );
                  setGroupPopoverOpen(false);
                } finally {
                  setSavingCategories(false);
                }
              }}
              className="h-7 px-3 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-45 text-[11px] font-semibold text-white cursor-pointer"
            >
              保存分组与类型
            </button>
          </div>
        </div>
      )}
    </div>
  );

  const workDirSection = (
    <div className="flex items-center gap-1.5 bg-[#0F1218] border border-[#242A36] rounded-lg px-2.5 py-1.5">
      <span
        className="flex-1 min-w-0 text-[11px] font-mono-num text-[#9BA5B8] truncate"
        title={variant.workDir}
      >
        {variant.workDir || '纯归档资产（无本地目录）'}
      </span>
      {variant.workDir && (
        <>
          <button
            type="button"
            onClick={handleCopy}
            title="复制工作目录路径"
            className="p-1 rounded hover:bg-[#1E2431] text-[#8A94A6] hover:text-white transition cursor-pointer shrink-0"
          >
            {copiedPath ? (
              <Check className="w-3.5 h-3.5 text-emerald-400" />
            ) : (
              <Copy className="w-3.5 h-3.5" />
            )}
          </button>
          <button
            type="button"
            onClick={() => onOpenFolder(variant.workDir)}
            title="在资源管理器中打开目录"
            className="p-1 rounded hover:bg-[#1E2431] text-[#8A94A6] hover:text-white transition cursor-pointer shrink-0"
          >
            <FolderOpen className="w-3.5 h-3.5" />
          </button>
        </>
      )}
    </div>
  );

  const branchControlsSection = (
    <div className="space-y-2">
      <div className="flex items-center justify-between gap-2">
        <label className="flex items-center gap-1.5 bg-[#10131A] border border-[#262D3B] rounded-lg px-2 h-7 text-[11.5px] text-[#C8D1E2] flex-1 min-w-0">
          <GitBranch className="w-3.5 h-3.5 text-[#5E9BFF] shrink-0" />
          <select
            value={effectiveBranch}
            onChange={(e) => setBranchFilter(e.target.value)}
            className="bg-transparent w-full focus:outline-none truncate cursor-pointer"
          >
            <option value="ALL" className="bg-[#161A22]">
              全部分支 ({graphCommits.length})
            </option>
            {branches.map((b) => (
              <option key={b} value={b} className="bg-[#161A22]">
                {b}
              </option>
            ))}
          </select>
        </label>

        <button
          type="button"
          onClick={() => {
            if (compareMode) {
              setCompareMode(false);
              onClearCompareSelection();
            } else {
              setCompareMode(true);
            }
          }}
          className={`h-7 px-2.5 rounded-lg border text-[11px] font-medium flex items-center gap-1 transition cursor-pointer shrink-0 ${
            compareMode || compareSelection.length > 0
              ? 'bg-[#212D44] border-[#4F8CFF]/50 text-[#8FB7FF]'
              : 'bg-[#10131A] border-[#262D3B] text-[#9BA5B8] hover:text-white'
          }`}
        >
          <GitCompareArrows className="w-3.5 h-3.5" />
          <span>{compareMode ? '退出勾选' : '多选对比'}</span>
        </button>
      </div>

      {(compareMode || compareSelection.length > 0) && (
        <div className="flex items-center justify-between gap-2 px-2.5 py-1.5 rounded-lg bg-[#1B263B] border border-[#4F8CFF]/35 text-[11px]">
          <span className="text-[#B8D0FF] truncate">
            {compareSelection.length === 0
              ? '请勾选任意 2 个版本进行对比'
              : compareSelection.length === 1
                ? '已选 1 个，再选 1 个版本即可对比'
                : '已选 2 个版本，点击开始对比'}
          </span>
          <div className="flex items-center gap-1 shrink-0">
            {compareSelection.length === 2 && (
              <button
                type="button"
                onClick={() => onOpenCompare(compareSelection[0], compareSelection[1])}
                className="px-2 py-0.5 rounded bg-[#4F8CFF] hover:bg-[#6299FF] text-white font-semibold cursor-pointer"
              >
                开始对比
              </button>
            )}
            {compareSelection.length > 0 && (
              <button
                type="button"
                onClick={onClearCompareSelection}
                className="px-1.5 py-0.5 rounded bg-white/10 hover:bg-white/15 text-[#DCE2EE] cursor-pointer"
              >
                清空
              </button>
            )}
          </div>
        </div>
      )}
    </div>
  );

  const syncStatusBanner = selectedCommit?.syncState === 'placeholder' ? (
    <div
      data-testid="inspector-sync-banner-placeholder"
      title={
        selectedCommit.originNodeName || selectedCommit.originNodeId
          ? `来源节点：${selectedCommit.originNodeName || selectedCommit.originNodeId}`
          : undefined
      }
      className="px-2.5 py-2 rounded-lg bg-amber-500/12 border border-amber-400/40 text-[11px] text-amber-200 flex flex-wrap items-center justify-between gap-2"
    >
      <span>
        待上传占位 ({selectedCommit.uploadedFiles ?? 0}/
        {selectedCommit.totalFiles ?? selectedCommit.fileCount})
        {selectedCommit.originNodeName ? ` · 来源 ${selectedCommit.originNodeName}` : ''}
      </span>
      <span className="text-[10px] text-amber-300/85">等待发起端完成上传</span>
    </div>
  ) : selectedCommit?.syncState === 'uploading' ? (() => {
    const pct =
      selectedCommit.totalBytes && selectedCommit.totalBytes > 0
        ? Math.min(
            100,
            Math.round(((selectedCommit.uploadedBytes ?? 0) / selectedCommit.totalBytes) * 100),
          )
        : selectedCommit.totalFiles && selectedCommit.totalFiles > 0
          ? Math.min(
              100,
              Math.round(
                ((selectedCommit.uploadedFiles ?? 0) / selectedCommit.totalFiles) * 100,
              ),
            )
          : 0;
    return (
      <div
        data-testid="inspector-sync-banner-uploading"
        className="px-2.5 py-2 rounded-lg bg-sky-500/12 border border-sky-400/40 text-[11px] text-sky-200 space-y-1 animate-pulse"
      >
        <div className="flex items-center justify-between gap-2">
          <span>
            上传中 {pct}% ({selectedCommit.uploadedFiles ?? 0}/
            {selectedCommit.totalFiles ?? selectedCommit.fileCount})
          </span>
          {selectedCommit.totalBytes && selectedCommit.totalBytes > 0 && (
            <span className="font-mono-num text-[10px]">
              {formatBytes(selectedCommit.uploadedBytes ?? 0)} /{' '}
              {formatBytes(selectedCommit.totalBytes)}
            </span>
          )}
        </div>
        <div className="h-1 rounded-full bg-sky-950/80 overflow-hidden">
          <div className="h-full bg-sky-400" style={{ width: `${pct}%` }} />
        </div>
      </div>
    );
  })() : selectedCommit?.syncState === 'remote_stub' ? (
    <div
      data-testid="inspector-sync-banner-remote-stub"
      className="px-2.5 py-2 rounded-lg bg-violet-500/14 border border-violet-400/45 text-[11px] text-violet-200 flex flex-wrap items-center justify-between gap-2"
    >
      <span>
        远端元数据（未拉取本体）
        {selectedCommit.originNodeName ? ` · 来源 ${selectedCommit.originNodeName}` : ''}
      </span>
      {onHydrateCommit && (
        <button
          type="button"
          data-testid="inspector-hydrate-btn"
          disabled={hydratingCommitId === selectedCommit.id}
          onClick={() => void onHydrateCommit(selectedCommit.id)}
          className="h-6 px-2.5 rounded-md bg-violet-600 hover:bg-violet-500 disabled:opacity-50 text-[10.5px] font-semibold text-white inline-flex items-center gap-1 cursor-pointer shrink-0"
        >
          {hydratingCommitId === selectedCommit.id ? (
            <Loader2 className="w-3 h-3 animate-spin" />
          ) : (
            <CloudDownload className="w-3 h-3" />
          )}
          <span>按需拉取本体 (Hydrate)</span>
        </button>
      )}
    </div>
  ) : null;

  const selectedVersionSummarySection = selectedCommit ? (
    <div
      data-testid="inspector-selected-version-card"
      className="rounded-xl bg-[#10141C] border border-[#242C3D] p-3 space-y-2"
    >
      <div className="flex items-start justify-between gap-2">
        <div className="flex items-center gap-1.5 flex-wrap min-w-0">
          <span className="text-[11px] font-semibold uppercase tracking-wider text-[#6E788C]">
            当前版本
          </span>
          <span className="font-mono-num text-[13px] font-semibold text-[#F1F4FA]">
            {selectedCommit.versionLabel}
          </span>
          <span className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded bg-[#182234] border border-[#2D3E5E] text-[10.5px] font-mono-num text-[#A8C6FF]">
            <GitBranch className="w-2.5 h-2.5" />
            <span>{selectedCommit.branchName || 'main'}</span>
          </span>
          {selectedCommit.isRelease && (
            <span className="inline-flex items-center gap-0.5 px-1.5 py-0.5 rounded bg-[#F5B942]/18 border border-[#F5B942]/40 text-[#FFD57A] text-[10px] font-semibold">
              <Star className="w-2.5 h-2.5 fill-[#F5B942] text-[#F5B942]" />
              <span>正式版</span>
            </span>
          )}
        </div>
        <span
          className="text-[10.5px] text-[#7D879B] shrink-0"
          title={formatExactTime(selectedCommit.createdAt)}
        >
          {formatRelativeTime(selectedCommit.createdAt)}
        </span>
      </div>

      <p className="text-[12px] text-[#CED7E8] leading-relaxed whitespace-pre-wrap break-words">
        {selectedCommit.message || '（无版本备注）'}
      </p>

      {syncStatusBanner}

      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] font-mono-num text-[#8A96AC] pt-1 border-t border-[#1D2433]">
        <span>{selectedCommit.fileCount} 文件</span>
        <span>原大小 {formatBytes(selectedCommit.totalRawSize)}</span>
        <span>实占 {formatBytes(selectedCommit.totalStoredSize)}</span>
        {selectedCommit.parents.length > 1 && (
          <span className="text-purple-300">合并 ({selectedCommit.parents.length} 父)</span>
        )}
      </div>

      {selectedCommit.pmxStats && (
        <div className="grid grid-cols-3 gap-1.5 pt-1">
          <div className="rounded-lg bg-[#141923] border border-[#222A3A] px-2 py-1">
            <div className="text-[9.5px] text-[#778296]">顶点 / 材质</div>
            <div className="text-[11px] font-mono-num text-[#D6DFF0]">
              {selectedCommit.pmxStats.vertexCount.toLocaleString()} / {selectedCommit.pmxStats.materialCount}
            </div>
          </div>
          <div className="rounded-lg bg-[#141923] border border-[#222A3A] px-2 py-1">
            <div className="text-[9.5px] text-[#778296]">骨骼 / 表情</div>
            <div className="text-[11px] font-mono-num text-[#D6DFF0]">
              {selectedCommit.pmxStats.boneCount} / {selectedCommit.pmxStats.morphCount}
            </div>
          </div>
          <div className="rounded-lg bg-[#141923] border border-[#222A3A] px-2 py-1">
            <div className="text-[9.5px] text-[#778296]">刚体 / 关节</div>
            <div className="text-[11px] font-mono-num text-[#D6DFF0]">
              {selectedCommit.pmxStats.rigidBodyCount} / {selectedCommit.pmxStats.jointCount}
            </div>
          </div>
        </div>
      )}
    </div>
  ) : null;

  const partsComposeSection = showPartsComposePanel ? (
    <div
      data-testid="inspector-parts-compose-panel"
      className="rounded-xl bg-[#10141C] border border-[#242C3D] p-2.5 space-y-2"
    >
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-1.5 text-[11px] font-semibold text-[#C9D4E8] min-w-0">
          <Layers className="w-3.5 h-3.5 text-[#5E9BFF] shrink-0" />
          <span className="truncate">部件与派生状态</span>
          {selectedCommit && (
            <span className="font-mono-num text-[10px] px-1.5 py-0.2 rounded bg-[#182030] text-[#98ACD0]">
              {selectedCommitParts.length} 部件
            </span>
          )}
        </div>
        {onQuickIndexParts && selectedCommit && (
          <button
            type="button"
            disabled={indexingParts}
            onClick={() => onQuickIndexParts(selectedCommit)}
            className="h-6 px-2 rounded-md bg-[#182438] hover:bg-[#223452] disabled:opacity-45 border border-[#324D7D] text-[10.5px] font-medium text-[#A4C7FF] flex items-center gap-1 transition cursor-pointer shrink-0"
          >
            {indexingParts ? (
              <Loader2 className="w-3 h-3 animate-spin" />
            ) : (
              <Sparkles className="w-3 h-3" />
            )}
            <span>{indexingParts ? '索引中' : '索引部件'}</span>
          </button>
        )}
      </div>

      {/* Active branch is a composed derivative branch OR PMX export shadow */}
      {activeComposition && (() => {
        const isShadow = activeComposition.branchRole === 'export_shadow';
        const meta = driftStatusMeta(activeComposition.driftStatus, activeComposition.branchRole);
        const needsSync = activeComposition.driftStatus !== 'up_to_date';
        return (
          <div className="space-y-1.5 pt-1 border-t border-[#1D2433]">
            <div className="flex items-center justify-between gap-1.5 flex-wrap">
              <span
                className={`inline-flex items-center gap-1 px-1.5 py-0.5 rounded border text-[10.5px] font-mono-num ${
                  isShadow
                    ? 'bg-violet-500/15 border-dashed border-violet-400/50 text-violet-200'
                    : 'bg-[#16253A] border-[#2C4770] text-[#9FC4FF]'
                }`}
              >
                <GitBranch className="w-2.5 h-2.5" />
                <span>
                  {isShadow
                    ? `PMX 导出影子 · 源 ${activeComposition.baseAssetName && activeComposition.baseAssetId !== activeComposition.assetId ? `${activeComposition.baseAssetName}/` : ''}${activeComposition.baseBranchName}`
                    : `派生 · 跟踪 ${activeComposition.baseBranchName}`}
                </span>
              </span>
              <div className="flex items-center gap-1">
                <span
                  className={`inline-flex items-center gap-1 px-1.5 py-0.5 rounded border text-[10px] font-medium ${meta.badgeClass}`}
                >
                  <span className={`w-1.5 h-1.5 rounded-full ${meta.dotClass}`} />
                  <span>{meta.label}</span>
                </span>
                {onOpenBranchSync && (
                  <button
                    type="button"
                    onClick={() => onOpenBranchSync(activeComposition, isShadow ? 'config' : 'config')}
                    className="h-5.5 px-1.5 rounded bg-[#1A202D] hover:bg-[#242D40] border border-[#2D384F] text-[10px] text-[#CBD5E8] flex items-center gap-0.5 cursor-pointer"
                  >
                    <SlidersHorizontal className="w-2.5 h-2.5" />
                    <span>{isShadow ? '溯源信息' : '配置部件'}</span>
                  </button>
                )}
              </div>
            </div>

            {isShadow ? (
              <div
                data-testid="inspector-shadow-banner"
                className={`p-2 rounded-lg border space-y-1.5 ${
                  needsSync
                    ? 'bg-amber-500/10 border-amber-500/35'
                    : 'bg-emerald-500/10 border-emerald-500/30'
                }`}
              >
                <div
                  className={`text-[10.5px] font-medium flex items-center justify-between gap-2 ${
                    needsSync ? 'text-amber-200' : 'text-emerald-200'
                  }`}
                >
                  <span>
                    {meta.label}
                    {activeComposition.lastSyncedBaseLabel &&
                    activeComposition.baseHeadLabel &&
                    needsSync
                      ? `（${activeComposition.lastSyncedBaseLabel} → ${activeComposition.baseHeadLabel}）`
                      : activeComposition.lastSyncedBaseLabel
                        ? `（对齐 ${activeComposition.lastSyncedBaseLabel}）`
                        : ''}
                  </span>
                </div>
                <div className="text-[10px] text-[#A9B5CC] leading-snug">
                  影子分支禁止自动覆盖，以保护 PE 物理与权重精调结果。
                </div>
                <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
                  {onMarkShadowSynced && (
                    <button
                      type="button"
                      data-testid="mark-shadow-synced-btn"
                      onClick={() => onMarkShadowSynced(activeComposition)}
                      className="h-6 px-2 rounded bg-violet-600 hover:bg-violet-500 text-[10.5px] font-semibold text-white cursor-pointer"
                    >
                      登记重导并对齐源版本
                    </button>
                  )}
                  {onOpenSnapshotForShadow && (
                    <button
                      type="button"
                      data-testid="shadow-snapshot-align-btn"
                      onClick={() => onOpenSnapshotForShadow(activeComposition)}
                      className="h-6 px-2 rounded bg-[#1B2436] hover:bg-[#25324B] border border-[#3B517A] text-[10.5px] font-medium text-[#C2D8FF] cursor-pointer"
                    >
                      重导后提交新快照
                    </button>
                  )}
                </div>
              </div>
            ) : (
              <>
                {activeComposition.slots.length > 0 && (
                  <div className="flex flex-wrap gap-1">
                    {activeComposition.slots.map((slot) => (
                      <span
                        key={slot.id}
                        className={`px-1.5 py-0.5 rounded text-[10px] border ${
                          slot.outdated
                            ? 'bg-amber-500/12 border-amber-500/35 text-amber-200'
                            : 'bg-[#141A24] border-[#263044] text-[#AEBBD1]'
                        }`}
                      >
                        {slotLabel(slot.slot as PartItem['slot'])}
                        {slot.targetAssetName ? ` · ${slot.targetAssetName}` : ''}
                      </span>
                    ))}
                  </div>
                )}

                {needsSync && onOpenBranchSync && (
                  <div
                    data-testid="inspector-base-updated-banner"
                    className="p-2 rounded-lg bg-amber-500/10 border border-amber-500/35 flex items-center justify-between gap-2"
                  >
                    <span className="text-[10.5px] text-amber-200 font-medium truncate">
                      {meta.label}
                      {activeComposition.lastSyncedBaseLabel &&
                      activeComposition.baseHeadLabel
                        ? ` ${activeComposition.lastSyncedBaseLabel} → ${activeComposition.baseHeadLabel}`
                        : ''}
                    </span>
                    <div className="flex items-center gap-1 shrink-0">
                      <button
                        type="button"
                        onClick={() => onOpenBranchSync(activeComposition, 'sync')}
                        className="h-6 px-2 rounded bg-amber-500/20 hover:bg-amber-500/30 border border-amber-400/45 text-[10.5px] font-semibold text-amber-100 cursor-pointer"
                      >
                        预览同步
                      </button>
                      <button
                        type="button"
                        onClick={() => onOpenBranchSync(activeComposition, 'sync')}
                        className="h-6 px-2 rounded bg-emerald-600 hover:bg-emerald-500 text-[10.5px] font-semibold text-white cursor-pointer"
                      >
                        同步素体
                      </button>
                    </div>
                  </div>
                )}
              </>
            )}
          </div>
        );
      })()}

      {/* Active branch is a source branch with linked PMX export shadows */}
      {activeShadowDependents.length > 0 && (
        <div
          data-testid="inspector-linked-shadows-strip"
          className="space-y-1.5 pt-1 border-t border-[#1D2433]"
        >
          <div className="text-[10.5px] font-medium text-violet-200 flex items-center justify-between">
            <span>关联 PMX 导出影子 ({activeShadowDependents.length})</span>
          </div>
          <div className="space-y-1">
            {activeShadowDependents.map((sh) => {
              const meta = driftStatusMeta(sh.driftStatus, 'export_shadow');
              const displayLabel = sh.assetName ? `${sh.assetName} · ${sh.branchName}` : sh.branchName;
              return (
                <div
                  key={sh.compositionId}
                  className="px-2 py-1.5 rounded-lg bg-[#14131E] border border-dashed border-violet-500/35 flex items-center justify-between gap-2"
                >
                  <div className="min-w-0">
                    <div className="flex items-center gap-1.5 text-[10.5px] font-mono-num text-[#E4E0FA] truncate">
                      <span className={`w-1.5 h-1.5 rounded-full shrink-0 ${meta.dotClass}`} />
                      <span className="truncate">{displayLabel}</span>
                    </div>
                    <div className="text-[9.5px] text-[#9A9EC0] mt-0.5">{meta.label}</div>
                  </div>
                  <div className="flex items-center gap-1 shrink-0">
                    {onJumpToShadowAsset && (
                      <button
                        type="button"
                        onClick={() => onJumpToShadowAsset(sh)}
                        className="h-5.5 px-1.5 rounded bg-violet-500/18 hover:bg-violet-500/28 border border-violet-400/40 text-[10px] text-violet-100 cursor-pointer"
                      >
                        跳转
                      </button>
                    )}
                    {onPreviewShadow && sh.branchHeadCommitId && (
                      <button
                        type="button"
                        onClick={() => onPreviewShadow(sh)}
                        className="h-5.5 px-1.5 rounded bg-[#182235] hover:bg-[#22314D] border border-[#344D7C] text-[10px] text-[#A9CAFF] cursor-pointer"
                      >
                        3D
                      </button>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      )}

      {/* Active branch is a base branch with derived source dependents */}
      {activeSourceDependents.length > 0 && (
        <div
          data-testid="inspector-dependents-strip"
          className="flex items-center justify-between gap-2 pt-1 border-t border-[#1D2433]"
        >
          <span className="text-[11px] text-[#B8C6DF] truncate">
            {activeSourceDependents.length} 个派生分支
            {pendingDependentCount > 0 && (
              <span className="text-amber-300 font-medium">
                （{pendingDependentCount} 个待同步）
              </span>
            )}
          </span>
          {pendingDependentCount > 0 && onPropagateBranch && (
            <button
              type="button"
              disabled={propagatingSync}
              onClick={() => onPropagateBranch(activeBranchName)}
              className="h-6 px-2 rounded-md bg-emerald-600 hover:bg-emerald-500 disabled:opacity-45 text-[10.5px] font-semibold text-white flex items-center gap-1 cursor-pointer shrink-0"
            >
              {propagatingSync ? (
                <Loader2 className="w-3 h-3 animate-spin" />
              ) : (
                <RefreshCw className="w-3 h-3" />
              )}
              <span>全部同步 ({pendingDependentCount})</span>
            </button>
          )}
        </div>
      )}

      {/* Plain non-main branch: offer in-place upgrade to derived branch */}
      {!activeComposition &&
        activeBranchName !== 'main' &&
        onOpenBindBranch && (
          <div className="pt-1 border-t border-[#1D2433] flex items-center justify-between gap-2">
            <span className="text-[10.5px] text-[#7E889E] truncate">
              当前分支 {activeBranchName} 尚未绑定上游素体
            </span>
            <button
              type="button"
              onClick={() => onOpenBindBranch(activeBranchName)}
              className="h-6 px-2 rounded-md bg-[#182234] hover:bg-[#22304A] border border-[#2F466E] text-[10.5px] text-[#9BC0FF] cursor-pointer shrink-0"
            >
              绑定素体与部件
            </button>
          </div>
        )}
    </div>
  ) : null;

  const loadingBlock = (
    <div className="py-12 flex flex-col items-center justify-center gap-2 text-[#808B9F]">
      <Loader2 className="w-5 h-5 animate-spin text-[#5E9BFF]" />
      <span className="text-[12px]">正在加载分支图与文件清单...</span>
    </div>
  );

  const branchGraphSection = (
    <div className={expanded ? 'p-4 lg:p-5' : 'p-3.5'}>
      <div className="flex items-center justify-between mb-2.5 gap-2">
        <span className="text-[11px] font-semibold uppercase tracking-wider text-[#6E788C] flex items-center gap-1.5">
          <span>{v2Enabled ? '分支图 (DAG)' : '版本时间线'}</span>
          <span className="font-mono-num">({visibleCommits.length})</span>
        </span>
        <div className="flex items-center gap-1.5">
          {v2Enabled && onOpenPruneHistory && graphCommits.length > 1 && (
            <button
              type="button"
              data-testid="inspector-prune-history-btn"
              onClick={onOpenPruneHistory}
              title="选择删除不再需要的旧历史版本并释放存储空间（自动保护分支头、标签、正式版及共享引用）"
              className="h-6 px-2 rounded-md bg-rose-500/12 hover:bg-rose-500/22 border border-rose-500/35 text-[10.5px] font-medium text-rose-200 flex items-center gap-1 transition cursor-pointer"
            >
              <Trash2 className="w-3 h-3" />
              <span>清理旧版本</span>
            </button>
          )}
          {selectedCommit && (
            <span className="text-[11px] font-mono-num text-[#7E899E]">
              已选 {selectedCommit.versionLabel}
            </span>
          )}
        </div>
      </div>

      {visibleCommits.length === 0 ? (
        <div className="rounded-xl bg-[#101319] border border-dashed border-[#2A3140] p-4 text-center space-y-2.5">
          <div className="text-[12.5px] font-medium text-[#C8D0DF]">
            该资产尚无已归档版本
          </div>
          <p className="text-[11.5px] text-[#788296] leading-relaxed">
            立即创建首个去重快照，即可启用分支图、从历史版本开分支及离线安全下载。
          </p>
          <button
            type="button"
            onClick={onOpenSnapshot}
            className="h-7 px-3 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] text-[11.5px] font-semibold text-white inline-flex items-center gap-1 transition cursor-pointer"
          >
            <Plus className="w-3.5 h-3.5" />
            <span>创建首个快照</span>
          </button>
        </div>
      ) : (
        <BranchGraph
          commits={visibleCommits}
          refs={refs}
          branchCompositions={branchCompositions}
          dependentBranches={dependentBranches}
          selectedCommitId={selectedCommit?.id ?? null}
          activeVersionId={detail?.variant.activeVersionId ?? null}
          compareMode={compareMode}
          compareSelection={compareSelection}
          v2Enabled={v2Enabled}
          spacious={expanded}
          onSelectCommit={onSelectVersion}
          onToggleCompareSelection={onToggleCompareSelection}
          onCreateBranchFromCommit={onOpenCreateBranch}
          onDeleteRef={onDeleteRef}
          onCopyCommitRef={(commit) => void handleCopyCommitAiRef(commit)}
          onJumpToShadowAsset={onJumpToShadowAsset}
          onHydrateCommit={onHydrateCommit ? (id) => void onHydrateCommit(id) : undefined}
          hydratingCommitId={hydratingCommitId}
          copiedCommitId={copiedCommitId}
        />
      )}
    </div>
  );

  const filesSection = (
    <div className={expanded ? 'pt-2 border-t border-[#202531]' : 'px-3.5 pb-4 pt-2 border-t border-[#202531]'}>
      <div className="flex items-center justify-between mb-2">
        <span className="text-[11px] font-semibold uppercase tracking-wider text-[#6E788C]">
          关联文件清单 ({displayFiles.length})
        </span>
        <span className="text-[10.5px] text-[#727C90]">
          {detail && detail.currentFiles.length > 0 ? '已归档文件' : '工作区文件'}
        </span>
      </div>

      {groupedFiles.length === 0 ? (
        <div className="text-[11.5px] text-[#6E778B] py-2">暂无可显示的关联文件</div>
      ) : (
        <div className="space-y-1.5">
          {groupedFiles.map(({ role, files }) => {
            const meta = FILE_ROLE_META[role];
            const isOpen = Boolean(openGroups[role]);
            const totalSize = files.reduce((s, f) => s + f.rawSize, 0);

            return (
              <div
                key={role}
                className="rounded-lg bg-[#101319] border border-[#212734] overflow-hidden"
              >
                <button
                  type="button"
                  onClick={() => toggleGroup(role)}
                  className="w-full px-2.5 py-2 flex items-center justify-between hover:bg-[#161B24] transition cursor-pointer"
                >
                  <span className="flex items-center gap-2 min-w-0">
                    {isOpen ? (
                      <ChevronDown className="w-3.5 h-3.5 text-[#778296]" />
                    ) : (
                      <ChevronRight className="w-3.5 h-3.5 text-[#778296]" />
                    )}
                    <span
                      className="w-2 h-2 rounded-full shrink-0"
                      style={{ backgroundColor: meta.dotColor }}
                    />
                    <span className="text-[12px] font-medium text-[#DCE2EE] truncate">
                      {meta.groupTitle}
                    </span>
                    <span className="font-mono-num text-[10.5px] text-[#7D879B]">
                      {files.length}
                    </span>
                  </span>
                  <span className="font-mono-num text-[10.5px] text-[#7D879B] shrink-0">
                    {formatBytes(totalSize)}
                  </span>
                </button>

                {isOpen && (
                  <div className="border-t border-[#1D222E] divide-y divide-[#1A1F29]">
                    {files.map((file) => (
                      <div
                        key={file.id}
                        className="px-3 py-1.5 flex items-center justify-between gap-2 hover:bg-[#151A22]"
                      >
                        <span
                          className="text-[11.5px] text-[#BDC6D6] truncate font-mono-num"
                          title={file.relPath}
                        >
                          {file.relPath}
                        </span>
                        <span className="flex items-center gap-2 shrink-0 text-[10.5px] font-mono-num text-[#747E92]">
                          <span>{formatBytes(file.rawSize)}</span>
                          {file.blake3Hash && (
                            <span
                              title={`BLAKE3: ${file.blake3Hash}`}
                              className="px-1 py-0.2 rounded bg-[#1B202B] text-[#8E9BB0]"
                            >
                              {shortHash(file.blake3Hash, 7)}
                            </span>
                          )}
                        </span>
                      </div>
                    ))}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );

  const bottomActionsSection = (
    <div className="p-3 border-t border-[#222733] bg-[#11141A] space-y-2 shrink-0">
      {/* Clear 4 Core Actions */}
      <div className="grid grid-cols-2 gap-1.5">
        <button
          type="button"
          disabled={!v2Enabled || !selectedCommit}
          onClick={() => selectedCommit && onOpenCreateBranch(selectedCommit)}
          title={
            !v2Enabled
              ? '当前服务端版本不支持 /api/v2 分支指针，请升级后端'
              : selectedCommit
                ? `从 ${selectedCommit.versionLabel} 创建分支或标签（0 字节新增，不改动工作目录）`
                : '请先选择一个版本'
          }
          className="h-8 px-2.5 rounded-lg bg-[#18253B] hover:bg-[#203352] disabled:opacity-35 disabled:cursor-not-allowed border border-[#345182] text-[11.5px] font-semibold text-[#A4C7FF] flex items-center justify-center gap-1.5 transition cursor-pointer"
        >
          <GitBranch className="w-3.5 h-3.5 text-[#5E9BFF] shrink-0" />
          <span className="truncate">从此版本开分支</span>
        </button>

        <button
          type="button"
          disabled={!v2Enabled || !selectedCommit}
          onClick={() => selectedCommit && onOpenDownload(selectedCommit)}
          title={
            !v2Enabled
              ? '当前服务端版本不支持 /api/v2 离线安全下载'
              : selectedCommit
                ? `下载 ${selectedCommit.versionLabel} 的独立副本（单文件/依赖包/ZIP64，不改动工作区）`
                : '请先选择一个版本'
          }
          className="h-8 px-2.5 rounded-lg bg-emerald-500/12 hover:bg-emerald-500/20 disabled:opacity-35 disabled:cursor-not-allowed border border-emerald-500/35 text-[11.5px] font-semibold text-emerald-200 flex items-center justify-center gap-1.5 transition cursor-pointer"
        >
          <Download className="w-3.5 h-3.5 text-emerald-400 shrink-0" />
          <span className="truncate">下载该版本</span>
        </button>

        <button
          type="button"
          disabled={!v2Enabled || branchRefs.length < 2}
          onClick={onOpenMerge}
          title={
            !v2Enabled
              ? '当前服务端不支持 /api/v2 三方合并'
              : branchRefs.length < 2
                ? '至少存在 2 个分支时可进行三方合并'
                : '预览并执行基于共同祖先的三方分支合并'
          }
          className="h-8 px-2.5 rounded-lg bg-[#1F1A2D] hover:bg-[#2A223D] disabled:opacity-35 disabled:cursor-not-allowed border border-purple-500/35 text-[11.5px] font-medium text-purple-200 flex items-center justify-center gap-1.5 transition cursor-pointer"
        >
          <GitMerge className="w-3.5 h-3.5 text-purple-400 shrink-0" />
          <span>合并分支</span>
        </button>

        <button
          type="button"
          disabled={!selectedVersionRecord}
          onClick={() => selectedVersionRecord && onOpenRestore(selectedVersionRecord)}
          title="恢复到本地目录（默认新建空目录；原位覆盖强制先创建安全备份）"
          className="h-8 px-2.5 rounded-lg bg-[#241E15] hover:bg-[#302719] disabled:opacity-35 disabled:cursor-not-allowed border border-amber-500/35 text-[11.5px] font-medium text-amber-200 flex items-center justify-center gap-1.5 transition cursor-pointer"
        >
          <RotateCcw className="w-3.5 h-3.5 text-amber-400 shrink-0" />
          <span>恢复到本地</span>
        </button>
      </div>

      {/* Secondary Compact Row: 3D Preview / Compare / Release / SavePoints */}
      <div className="grid grid-cols-2 gap-1.5">
        {onOpenPreview3d && (
          <button
            type="button"
            disabled={!v2Enabled || !selectedCommit}
            onClick={() => selectedCommit && onOpenPreview3d(selectedCommit)}
            title="打开交互式 Three.js 3D 视口，检视材质分区、线框、骨架与刚体"
            className="h-7 px-2 rounded-lg bg-[#162236] hover:bg-[#1E2E4A] disabled:opacity-35 disabled:cursor-not-allowed border border-[#2F4A75] text-[11px] font-medium text-[#A9CCFF] flex items-center justify-center gap-1 transition cursor-pointer"
          >
            <Box className="w-3 h-3 text-[#6AA3FF]" />
            <span>3D 预览</span>
          </button>
        )}

        <button
          type="button"
          disabled={graphCommits.length < 2 && compareSelection.length < 2}
          onClick={handleCompareButton}
          title="对比两个版本的 PMX 结构与文件差异"
          className="h-7 px-2 rounded-lg bg-[#171C26] hover:bg-[#202735] disabled:opacity-35 disabled:cursor-not-allowed border border-[#272F40] text-[11px] text-[#CBD3E1] flex items-center justify-center gap-1 transition cursor-pointer"
        >
          <GitCompareArrows className="w-3 h-3 text-[#5E9BFF]" />
          <span>对比</span>
        </button>

        <button
          type="button"
          disabled={!selectedVersionRecord}
          onClick={() => selectedVersionRecord && onToggleRelease(selectedVersionRecord)}
          className={`h-7 px-2 rounded-lg disabled:opacity-35 disabled:cursor-not-allowed border text-[11px] flex items-center justify-center gap-1 transition cursor-pointer ${
            selectedVersionRecord?.isRelease
              ? 'bg-[#F5B942]/15 hover:bg-[#F5B942]/22 border-[#F5B942]/40 text-[#FFD57A]'
              : 'bg-[#171C26] hover:bg-[#202735] border-[#272F40] text-[#CBD3E1]'
          }`}
        >
          <Star
            className={`w-3 h-3 ${
              selectedVersionRecord?.isRelease
                ? 'fill-[#F5B942] text-[#F5B942]'
                : 'text-[#F5B942]'
            }`}
          />
          <span className="truncate">
            {selectedVersionRecord?.isRelease ? '取消正式' : '设正式版'}
          </span>
        </button>

        <button
          type="button"
          disabled={importingSavePoints}
          onClick={onImportSavePoints}
          title={
            savePointsAvailable > 0
              ? `检测到 ${savePointsAvailable} 条 SavePoints 记录，点击导入`
              : '扫描并导入 SavePoints 历史存档'
          }
          className="h-7 px-2 rounded-lg bg-[#171C26] hover:bg-[#202735] disabled:opacity-45 border border-[#272F40] text-[11px] text-[#CBD3E1] flex items-center justify-center gap-1 transition cursor-pointer"
        >
          {importingSavePoints ? (
            <Loader2 className="w-3 h-3 animate-spin text-teal-400" />
          ) : (
            <Download className="w-3 h-3 text-teal-400" />
          )}
          <span className="truncate">
            SavePoints{savePointsAvailable > 0 ? `(${savePointsAvailable})` : ''}
          </span>
        </button>
      </div>

      {nasConfigured && (
        nasPushProgress &&
        (nasPushProgress.status === 'queued' || nasPushProgress.status === 'running') ? (
          <div
            data-testid="nas-push-progress"
            className="rounded-lg bg-[#121A2A] border border-[#2E4875] p-2.5 space-y-1.5"
          >
            <div className="flex items-center justify-between gap-2 text-[11px]">
              <span className="flex items-center gap-1.5 font-semibold text-[#A9CAFF] truncate">
                <Loader2 className="w-3.5 h-3.5 animate-spin text-[#5E9BFF] shrink-0" />
                <span className="truncate">
                  推送 {nasPushProgress.versionLabel} ·{' '}
                  {nasPushProgress.stage === 'prepare'
                    ? '校验缺块'
                    : nasPushProgress.stage === 'uploading'
                      ? '并发上传'
                      : nasPushProgress.stage === 'finalizing'
                        ? '远端提交'
                        : nasPushProgress.stage || '同步中'}
                </span>
              </span>
              <div className="flex items-center gap-1.5 shrink-0">
                <span className="font-mono-num font-semibold text-[#DCE8FF]">
                  {Math.round(nasPushProgress.progressPct)}%
                </span>
                {onCancelNasPush && nasPushProgress.jobId && (
                  <button
                    type="button"
                    onClick={() => onCancelNasPush(nasPushProgress.jobId)}
                    className="px-1.5 py-0.5 rounded bg-rose-500/18 hover:bg-rose-500/30 border border-rose-500/40 text-rose-200 text-[10px] font-semibold cursor-pointer"
                  >
                    取消
                  </button>
                )}
              </div>
            </div>

            <div className="h-1.5 rounded-full bg-[#0C111B] overflow-hidden border border-[#223250]">
              <div
                className="h-full bg-gradient-to-r from-[#4F8CFF] to-emerald-400 transition-all duration-200"
                style={{ width: `${Math.min(100, Math.max(2, nasPushProgress.progressPct))}%` }}
              />
            </div>

            <div className="flex flex-wrap items-center justify-between gap-1 text-[10.5px] font-mono-num text-[#95A8CA]">
              <span>
                {nasPushProgress.totalItems > 0
                  ? `已传 ${nasPushProgress.uploadedItems}/${nasPushProgress.totalItems} 块`
                  : nasPushProgress.message || '准备传输...'}
                {nasPushProgress.totalUploadBytes > 0 &&
                  ` · ${formatBytes(nasPushProgress.uploadedBytes)} / ${formatBytes(nasPushProgress.totalUploadBytes)}`}
                {nasPushProgress.speedBytesPerSec > 0 &&
                  ` · ${formatBytes(nasPushProgress.speedBytesPerSec)}/s`}
              </span>
              {nasPushProgress.skippedItems > 0 && (
                <span className="px-1.5 py-0.2 rounded bg-emerald-500/15 text-emerald-300">
                  跳过 {nasPushProgress.skippedItems} 块
                </span>
              )}
            </div>
          </div>
        ) : (
          <button
            type="button"
            disabled={!selectedVersionRecord || pushingToNas}
            onClick={() => selectedVersionRecord && onPushToNas(selectedVersionRecord)}
            title={
              selectedVersionRecord
                ? `将版本 ${selectedVersionRecord.versionLabel} 增量去重推送至 NAS 远程历史仓库`
                : '请先创建并选择一个版本快照'
            }
            className="w-full h-7.5 px-3 rounded-lg bg-[#152033] hover:bg-[#1D2D48] disabled:opacity-40 disabled:cursor-not-allowed border border-[#2E4875] text-[11.5px] font-medium text-[#A9CAFF] flex items-center justify-center gap-1.5 transition cursor-pointer"
          >
            {pushingToNas ? (
              <Loader2 className="w-3.5 h-3.5 animate-spin text-[#5E9BFF]" />
            ) : (
              <CloudUpload className="w-3.5 h-3.5 text-[#5E9BFF]" />
            )}
            <span>
              {pushingToNas
                ? '正在启动 NAS 推送...'
                : `推送 ${selectedVersionRecord?.versionLabel ?? ''} 到 NAS`}
            </span>
          </button>
        )
      )}
    </div>
  );

  return (
    <aside
      data-expanded={expanded ? 'true' : 'false'}
      className={
        expanded
          ? 'vault-inspector absolute inset-0 z-30 w-full h-full bg-[#14171D] flex flex-col overflow-hidden'
          : 'vault-inspector w-[368px] shrink-0 bg-[#14171D] border-l border-[#242934] flex flex-col overflow-hidden'
      }
    >
      {expanded ? (
        <>
          {/* Full-Page Header Bar */}
          <div className="px-5 py-3 border-b border-[#222733] bg-[#161A22] shrink-0">
            {headerTopRow}
          </div>

          {/* Spacious 2-Column Split Layout */}
          <div className="flex-1 min-h-0 flex flex-col lg:grid lg:grid-cols-[minmax(0,58fr)_minmax(0,42fr)] overflow-y-auto lg:overflow-hidden">
            {/* Left / Main Spacious Column: Version History & BranchGraph */}
            <section
              data-testid="inspector-graph-column"
              aria-label="版本历史与分支图"
              className="min-w-0 shrink-0 flex flex-col lg:shrink lg:min-h-0 lg:h-full lg:border-r lg:border-[#242934] lg:overflow-hidden"
            >
              <div className="px-4 lg:px-5 py-3 border-b border-[#222733] bg-[#151921] shrink-0">
                {branchControlsSection}
              </div>
              <div className="lg:flex-1 lg:min-h-0 lg:overflow-y-auto">
                {loading ? loadingBlock : branchGraphSection}
              </div>
            </section>

            {/* Right Column: Preview Hero, Metadata, Selected Version, Composition & Files */}
            <section
              data-testid="inspector-details-column"
              aria-label="模型详情与文件清单"
              className="min-w-0 shrink-0 flex flex-col lg:shrink lg:min-h-0 lg:h-full lg:overflow-hidden bg-[#12151B] border-t lg:border-t-0 border-[#242934]"
            >
              <div className="lg:flex-1 lg:min-h-0 lg:overflow-y-auto p-4 lg:p-5 space-y-3.5">
                {previewCardSection}
                {categoriesSection}
                {workDirSection}
                {loading ? loadingBlock : (
                  <>
                    {selectedVersionSummarySection}
                    {partsComposeSection}
                    {filesSection}
                  </>
                )}
              </div>
              {bottomActionsSection}
            </section>
          </div>
        </>
      ) : (
        <>
          {/* Selected Variant Header */}
          <div className="p-3.5 border-b border-[#222733] space-y-2.5 bg-[#161A22]">
            {headerTopRow}
            {previewCardSection}
            {categoriesSection}
            {workDirSection}
            {branchControlsSection}
            {syncStatusBanner}
            {partsComposeSection}
          </div>

          {/* Main Scrollable Branch Graph + Associated Files */}
          <div className="flex-1 overflow-y-auto">
            {loading ? (
              loadingBlock
            ) : (
              <>
                {branchGraphSection}
                {filesSection}
              </>
            )}
          </div>

          {/* Bottom 4-Action Separated Controls + Secondary Tools */}
          {bottomActionsSection}
        </>
      )}

      {/* Fullscreen Lightbox for Preview Image */}
      <ModelPreviewLightbox
        open={lightboxOpen && lightboxImages.length > 0}
        title={variant.name}
        subtitle={`${variant.characterName} / ${variant.skinName}`}
        images={lightboxImages}
        initialIndex={lightboxInitialIndex}
        onClose={() => setLightboxOpen(false)}
      />
    </aside>
  );
}
