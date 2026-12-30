import { useEffect, useMemo, useRef, useState, type RefObject } from 'react';
import {
  ArrowUpDown,
  Check,
  Copy,
  Footprints,
  Mountain,
  UserRound,
  List,
  CheckCircle2,
  ChevronLeft,
  ChevronRight,
  CloudOff,
  FolderSearch,
  History,
  Image as ImageIcon,
  ImageOff,
  LayoutGrid,
  Pin,
  RefreshCw,
  ScanLine,
  Search,
  Sparkles,
  Star,
  X,
} from 'lucide-react';
import './gallery.css';
import { copyTextToClipboard, formatAssetRef } from '../utils/aiRef';
import { coverPaths, type CoverChoice, type CoverChoices } from '../utils/gallery';
import { buildRawFileUrl } from '../api/vaultApi';
import { ModelPreviewLightbox } from './ModelPreviewLightbox';
import type {
  AssetAvailability,
  CardSizeKey,
  CategoryRecord,
  FileRole,
  QuickFilterKey,
  SortKey,
  VariantSummary,
} from '../types/models';
import {
  assetKindLabel,
  FILE_ROLE_META,
  formatCompactCount,
  formatRelativeTime,
} from '../utils/format';

export type LibraryScopeKey = 'models' | 'scenes' | 'references' | 'all';

interface ModelGridProps {
  breadcrumb: string[];
  coverChoices?: CoverChoices;
  variants: VariantSummary[];
  selectedVariantId: string | null;
  onSelectVariant: (variant: VariantSummary) => void;
  sortKey: SortKey;
  onSortChange: (sort: SortKey) => void;
  cardSize: CardSizeKey;
  onCardSizeChange: (size: CardSizeKey) => void;
  workspaceRoot: string;
  scanning: boolean;
  generatingThumbs: boolean;
  refreshingLibrary?: boolean;
  onScanWorkspace: () => void;
  onRefreshLibrary?: () => void;
  onRefreshThumbnails?: () => void;
  hasActiveSearchOrFilter: boolean;
  onResetFilters: () => void;
  categories?: CategoryRecord[];
  assetCategories?: Record<string, string[]>;
  assetKinds?: Record<string, string>;
  libraryScope?: LibraryScopeKey;
  onLibraryScopeChange?: (scope: LibraryScopeKey) => void;
  scopeCounts?: { models: number; scenes: number; references?: number; all: number };
  onCopiedAiRef?: (refText: string, label: string) => void;
  canPinLocalCache?: boolean;
  pinnedAssetIds?: ReadonlySet<string>;
  pinnedCharacters?: ReadonlySet<string>;
  onTogglePinModelCache?: (variant: VariantSummary) => void;
  onPinCurrentDirectoryToCache?: () => void;
  currentDirectoryLabel?: string | null;
  currentDirectoryPinned?: boolean;
  showThumbnails?: boolean;
  onToggleShowThumbnails?: () => void;
  searchQuery?: string;
  onSearchChange?: (value: string) => void;
  quickFilter?: QuickFilterKey;
  onQuickFilterChange?: (filter: QuickFilterKey) => void;
  searchInputRef?: RefObject<HTMLInputElement | null>;
}

const FILTER_CHIPS: Array<{ key: QuickFilterKey; label: string }> = [
  { key: 'all', label: '全部' },
  { key: 'hasPmx', label: '含 PMX' },
  { key: 'hasBlend', label: '含 Blend' },
  { key: 'missingCover', label: '待补图' },
  { key: 'releaseOnly', label: '仅正式版' },
  { key: 'hasSavePoints', label: '含 SavePoints' },
];

const BADGE_ROLES: FileRole[] = ['blend', 'pmx', 'texture', 'md', 'vmd'];

const GRID_CLASS_BY_SIZE: Record<CardSizeKey, string> = {
  compact: 'grid-cols-2 sm:grid-cols-3 lg:grid-cols-4 2xl:grid-cols-5 gap-3',
  medium: 'grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 2xl:grid-cols-4 gap-3.5',
  large: 'grid-cols-1 md:grid-cols-2 2xl:grid-cols-3 gap-4',
};

function activeFormat(variant: VariantSummary) {
  const files = variant.fileCounts;
  if (files.pmx) return 'PMX';
  if (files.blend) return 'BLEND';
  if (files.vmd) return files.vmd + ' 项';
  if (files.md) return 'MD';
  return '';
}

function AvailabilityBadge({ availability }: { availability: AssetAvailability }) {
  if (availability === 'source_offline') {
    return (
      <span
        title="源工作目录当前离线，但仓库已归档此资产的历史版本，仍可直接下载"
        className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded bg-[#0D1016]/85 border border-sky-400/45 text-sky-300 text-[10px] font-medium"
      >
        <CloudOff className="w-2.5 h-2.5 shrink-0" />
        <span>源文件离线（仍可下载）</span>
      </span>
    );
  }
  if (availability === 'archived') {
    return (
      <span
        title="已归档至去重仓库，支持任意历史版本独立下载与开分支"
        className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded bg-[#0D1016]/85 border border-emerald-400/40 text-emerald-300 text-[10px] font-medium"
      >
        <CheckCircle2 className="w-2.5 h-2.5 shrink-0" />
        <span>已存档</span>
      </span>
    );
  }
  return (
    <span
      title="已扫描建档，尚未创建去重版本快照"
      className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded bg-[#0D1016]/80 border border-slate-500/35 text-[#AEB8CA] text-[10px] font-medium"
    >
      <ScanLine className="w-2.5 h-2.5 shrink-0" />
      <span>仅扫描</span>
    </span>
  );
}

// Some scene thumbnails are two landscape shots stacked on a square, with black side bars.
// A tiny local sample detects the sheet without downloading the original image.
function fitScene(image: HTMLImageElement) {
  if (image.naturalWidth !== image.naturalHeight) return;
  try {
    const sample = document.createElement('canvas');
    sample.width = sample.height = 32;
    const ctx = sample.getContext('2d');
    if (!ctx) return;
    ctx.drawImage(image, 0, 0, 32, 32);
    const pixels = ctx.getImageData(0, 0, 32, 32).data;
    const bright = (x: number, y: number) => {
      const i = 4 * (x + y * 32);
      return pixels[i] + pixels[i+1] + pixels[i+2] > 54;
    };
    let lit = 0;
    for (let y = 1; y <= 30; y++) {
      if (bright(0, y) || bright(31, y)) return;
      if (bright(4, y) || bright(27, y)) lit++;
    }
    if (lit > 24) image.dataset.spread = 'true';
  } catch {
    // Remote desktop images may be cross-origin. Keep the default centered crop.
  }
}

function VariantThumbnail({
  variant,
  kind,
  choice,
  onOpenLightbox,
}: {
  variant: VariantSummary;
  kind?: string;
  choice?: CoverChoice;
  onOpenLightbox?: (images: string[], activeIndex: number) => void;
}) {
  const Icon = kind === 'scene' ? Mountain : variant.fileCounts.vmd ? Footprints : UserRound;
  const [failedUrls, setFailedUrls] = useState<Record<string, boolean>>({});
  const [activeIndex, setActiveIndex] = useState(0);

  const previewUrls = useMemo(() => {
    const resolved = coverPaths(variant, choice)
      .map((p) => buildRawFileUrl(p))
      .filter((u): u is string => Boolean(u));
    return Array.from(new Set(resolved)).slice(0, 2);
  }, [choice, variant.previewImages, variant.thumbnailPath, variant.secondaryThumbnailPath]);

  const validUrls = useMemo(
    () => previewUrls.filter((u) => !failedUrls[u]),
    [previewUrls, failedUrls],
  );

  useEffect(() => {
    setActiveIndex(0);
  }, [variant.id, choice, validUrls.length]);

  const safeIndex = validUrls.length > 0 ? activeIndex % validUrls.length : 0;

  // Deterministic subtle studio hue per character name
  const charHash = Array.from(variant.characterName || variant.name).reduce(
    (acc, ch) => acc + ch.charCodeAt(0),
    0,
  );
  const gradients = [
    'from-[#1E2B44] via-[#151B28] to-[#11151E]',
    'from-[#262344] via-[#171A29] to-[#11141D]',
    'from-[#19303B] via-[#141D26] to-[#10141C]',
    'from-[#2D2438] via-[#1A1826] to-[#11131B]',
  ];
  const gradient = gradients[charHash % gradients.length];

  if (validUrls.length > 0) {
    return (
      <div
        className="relative w-full h-full"
        onDoubleClick={(e) => {
          const target = e.target as HTMLElement | null;
          if (target?.closest('button')) return;
          e.stopPropagation();
          onOpenLightbox?.(validUrls, safeIndex);
        }}
      >
        {validUrls.map((url, idx) => idx === safeIndex && (
          <img
            key={url}
            src={url}
            alt={`${variant.name} 预览图 ${idx + 1}`}
            title="双击查看大图"
            loading="lazy"
            decoding="async"
            onLoad={kind === 'scene' ? e => fitScene(e.currentTarget) : undefined}
            onError={() => setFailedUrls((prev) => ({ ...prev, [url]: true }))}
            className={`absolute inset-0 w-full h-full object-cover object-top transition-opacity duration-200 ${
              idx === safeIndex ? 'opacity-100' : 'opacity-0 pointer-events-none'
            } group-hover:scale-[1.03] transition-transform duration-300`}
          />
        ))}

        {/* Two Preview Images Switcher (#158) */}
        {validUrls.length >= 2 && (
          <div
            data-testid={`card-preview-switcher-${variant.id}`}
            onClick={(e) => e.stopPropagation()}
            className="absolute inset-x-0 top-1/2 -translate-y-1/2 z-20 px-1.5 flex items-center justify-between pointer-events-none opacity-85 group-hover:opacity-100 transition-opacity"
          >
            <button
              type="button"
              aria-label={`上一张预览图 ${variant.name}`}
              title="切换至上一张预览图"
              onClick={(e) => {
                e.stopPropagation();
                setActiveIndex((prev) => (prev - 1 + validUrls.length) % validUrls.length);
              }}
              className="pointer-events-auto w-6 h-6 rounded-full bg-[#0D1016]/80 hover:bg-[#1E2A40]/95 border border-white/15 text-[#E5ECF7] flex items-center justify-center shadow cursor-pointer"
            >
              <ChevronLeft className="w-3.5 h-3.5" />
            </button>
            <button
              type="button"
              aria-label={`下一张预览图 ${variant.name}`}
              title="切换至下一张预览图"
              onClick={(e) => {
                e.stopPropagation();
                setActiveIndex((prev) => (prev + 1) % validUrls.length);
              }}
              className="pointer-events-auto w-6 h-6 rounded-full bg-[#0D1016]/80 hover:bg-[#1E2A40]/95 border border-white/15 text-[#E5ECF7] flex items-center justify-center shadow cursor-pointer"
            >
              <ChevronRight className="w-3.5 h-3.5" />
            </button>
          </div>
        )}

        {validUrls.length >= 2 && (
          <button
            type="button"
            aria-label={`切换预览图 ${variant.name} (${safeIndex + 1}/${validUrls.length})`}
            title="点击在两张预览图间切换"
            onClick={(e) => {
              e.stopPropagation();
              setActiveIndex((prev) => (prev + 1) % validUrls.length);
            }}
            className="absolute bottom-8 right-2 z-20 px-1.5 py-0.5 rounded-md bg-[#0D1016]/85 hover:bg-[#1E2A40] backdrop-blur-sm border border-white/15 text-[10px] font-mono-num font-semibold text-[#DCE5F5] cursor-pointer transition"
          >
            {safeIndex + 1}/{validUrls.length}
          </button>
        )}
      </div>
    );
  }

  return (
    <div
      className={`w-full h-full bg-gradient-to-br ${gradient} relative flex flex-col items-center justify-center overflow-hidden`}
    >
      {/* Subtle 3D viewport floor grid */}
      <div
        className="absolute inset-0 opacity-[0.18]"
        style={{
          backgroundImage:
            'linear-gradient(rgba(148,163,184,0.28) 1px, transparent 1px), linear-gradient(90deg, rgba(148,163,184,0.28) 1px, transparent 1px)',
          backgroundSize: '20px 20px',
          maskImage: 'radial-gradient(ellipse at center, black 35%, transparent 80%)',
        }}
      />
      <div className="relative z-10 flex flex-col items-center gap-2">
        <div className="w-11 h-11 rounded-xl bg-[#0F131C]/75 border border-white/10 flex items-center justify-center shadow-lg">
          <Icon className="w-5 h-5 text-[#7CA8FF]" />
        </div>
        <div className="text-[11px] font-medium text-[#A5B1C7] tracking-wide px-2.5 py-0.5 rounded-full bg-black/30 border border-white/5">
          {previewUrls.length ? '封面不可用' : '待补图'}
        </div>
      </div>
    </div>
  );
}

export function ModelGrid({
  breadcrumb,
  coverChoices = {},
  variants,
  selectedVariantId,
  onSelectVariant,
  sortKey,
  onSortChange,
  cardSize,
  onCardSizeChange,
  workspaceRoot,
  scanning,
  generatingThumbs,
  refreshingLibrary = false,
  onScanWorkspace,
  onRefreshLibrary,
  onRefreshThumbnails,
  hasActiveSearchOrFilter,
  onResetFilters,
  categories = [],
  assetCategories = {},
  assetKinds = {},
  libraryScope = 'models',
  onLibraryScopeChange,
  scopeCounts,
  onCopiedAiRef,
  canPinLocalCache = false,
  pinnedAssetIds,
  pinnedCharacters,
  onTogglePinModelCache,
  onPinCurrentDirectoryToCache,
  currentDirectoryLabel,
  currentDirectoryPinned = false,
  showThumbnails = true,
  onToggleShowThumbnails,
  searchQuery = '',
  onSearchChange,
  quickFilter = 'all',
  onQuickFilterChange,
  searchInputRef,
}: ModelGridProps) {
  const [details, setDetails] = useState(false);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [lightboxState, setLightboxState] = useState<{
    title: string;
    subtitle: string;
    images: string[];
    initialIndex: number;
  } | null>(null);
  const copyTimerRef = useRef<number | null>(null);
  const internalSearchInputRef = useRef<HTMLInputElement>(null);
  const resolvedSearchInputRef = searchInputRef ?? internalSearchInputRef;

  useEffect(() => {
    if (!onSearchChange || searchInputRef) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        resolvedSearchInputRef.current?.focus();
        resolvedSearchInputRef.current?.select();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [onSearchChange, searchInputRef, resolvedSearchInputRef]);

  useEffect(
    () => () => {
      if (copyTimerRef.current != null) window.clearTimeout(copyTimerRef.current);
    },
    [],
  );

  const handleCopyCardRef = async (variant: VariantSummary, kind?: string) => {
    const refText = formatAssetRef(variant, { assetKind: kind });
    const ok = await copyTextToClipboard(refText);
    if (ok) {
      setCopiedId(variant.id);
      if (copyTimerRef.current != null) window.clearTimeout(copyTimerRef.current);
      copyTimerRef.current = window.setTimeout(() => setCopiedId(null), 1800);
      onCopiedAiRef?.(refText, '资产 AI 引用');
    }
  };

  const categoryById = useMemo(
    () => new Map(categories.map((c) => [c.id, c])),
    [categories],
  );
  const sizeValue = cardSize === 'compact' ? 0 : cardSize === 'medium' ? 1 : 2;

  return (
    <section className="mv-gallery flex-1 min-w-0 bg-[#0F1115] flex flex-col overflow-hidden">
      {/* Grid Toolbar */}
      <div className="mv-tools shrink-0 px-4 border-b border-[#1E232D] bg-[#12151B]/90 flex flex-col gap-2 select-none">
        {/* Row 1: Library Scope Switcher + Breadcrumb | View & Cache Controls */}
        <div className="flex flex-wrap items-center justify-between gap-2.5 min-w-0">
          {/* Library Scope Switcher + Breadcrumb (#196) */}
          <div className="flex flex-wrap items-center gap-2.5 min-w-0">
            {onLibraryScopeChange && (
              <div
                data-testid="library-scope-switcher"
                className="flex items-center gap-0.5 bg-[#0F1115] p-0.5 rounded-lg border border-[#232833] shrink-0"
              >
                {(
                  [
                    ['models', '模型库', scopeCounts?.models],
                    ['scenes', '场景库', scopeCounts?.scenes],
                    ['references', '参考图', scopeCounts?.references],
                    ['all', '全部资产', scopeCounts?.all],
                  ] as Array<[LibraryScopeKey, string, number | undefined]>
                ).map(([key, label, count]) => {
                  const active = libraryScope === key;
                  return (
                    <button
                      key={key}
                      type="button"
                      onClick={() => onLibraryScopeChange(key)}
                      className={`px-2 py-0.5 rounded-md text-[11.5px] font-medium flex items-center gap-1 whitespace-nowrap shrink-0 transition cursor-pointer ${
                        active
                          ? 'bg-[#253046] text-[#9CC0FF] shadow-[inset_0_0_0_1px_rgba(79,140,255,0.35)]'
                          : 'text-[#8F98A8] hover:text-white hover:bg-[#191D26]'
                      }`}
                    >
                      <span>{label}</span>
                      {count != null && (
                        <span className="font-mono-num text-[10px] opacity-80">{count}</span>
                      )}
                    </button>
                  );
                })}
              </div>
            )}

            <div className="mv-breadcrumb flex items-center gap-1.5 min-w-0">
              {(!scopeCounts || variants.length !== scopeCounts[libraryScope]) && <>
              {breadcrumb.map((part, idx) => (
                <span key={`${part}-${idx}`} className="flex items-center gap-1.5 min-w-0">
                  {idx > 0 && <span className="text-[#566074]">/</span>}
                  <span
                    className={
                      idx === breadcrumb.length - 1
                        ? 'text-[13px] font-semibold text-[#EFF2F7] truncate'
                        : 'text-[12.5px] text-[#8E98AA] truncate'
                    }
                  >
                    {part}
                  </span>
                </span>
              ))}
              <span className="ml-1 px-1.5 py-0.5 rounded bg-[#1A1F29] text-[11px] font-mono-num text-[#8C96A8] shrink-0 whitespace-nowrap">
                {variants.length} 项
              </span>
              </>}
            </div>
          </div>

          {/* Controls */}
          <div className="flex flex-wrap items-center gap-2 min-w-0">
            {/* Sort Selector */}
            <label className="flex items-center gap-1.5 bg-[#171B23] border border-[#272D3A] rounded-lg px-2.5 h-7 text-[11.5px] text-[#B8C2D4] shrink-0 whitespace-nowrap">
              <ArrowUpDown className="w-3 h-3 text-[#7D879A] shrink-0" />
              <select
                aria-label="资产排序"
                value={sortKey}
                onChange={(e) => onSortChange(e.target.value as SortKey)}
                className="bg-transparent text-[#DCE2EE] focus:outline-none cursor-pointer"
              >
                <option value="gallery" className="bg-[#171B23]">封面优先</option>
                <option value="updatedAt" className="bg-[#171B23]">
                  最近修改
                </option>
                <option value="name" className="bg-[#171B23]">
                  按名称排序
                </option>
                <option value="versionCount" className="bg-[#171B23]">
                  按版本数
                </option>
              </select>
            </label>

            {/* Card Size Slider */}
            <div
              className="hidden sm:flex items-center gap-2 bg-[#171B23] border border-[#272D3A] rounded-lg px-2.5 h-7 shrink-0"
              title="调整卡片尺寸（紧凑 / 标准 / 大图）"
            >
              <LayoutGrid className="w-3.5 h-3.5 text-[#7D879A] shrink-0" />
              <input
                aria-label="卡片尺寸"
                type="range"
                min={0}
                max={2}
                step={1}
                value={sizeValue}
                onChange={(e) => {
                  const v = Number(e.target.value);
                  onCardSizeChange(v === 0 ? 'compact' : v === 1 ? 'medium' : 'large');
                }}
                className="w-16 accent-[#4F8CFF] cursor-pointer"
              />
              <span className="text-[11px] text-[#8E98AA] w-8 text-right whitespace-nowrap shrink-0">
                {cardSize === 'compact' ? '紧凑' : cardSize === 'medium' ? '标准' : '大图'}
              </span>
            </div>

            <button type="button" className="mv-mode whitespace-nowrap shrink-0" onClick={() => setDetails(!details)}
              aria-pressed={details} title={details ? '切换到画廊' : '显示版本、文件和模型参数'}>
              {details ? <LayoutGrid size={15} className="shrink-0" /> : <List size={15} className="shrink-0" />}
              {details ? '画廊' : '详细'}
            </button>
            {onToggleShowThumbnails && (
              <button
                type="button"
                data-testid="toggle-thumbnails-btn"
                onClick={onToggleShowThumbnails}
                aria-pressed={!showThumbnails}
                title={showThumbnails ? '关闭缩略图以减少图片请求、加速弱网浏览' : '重新显示模型缩略图'}
                className={`h-7 px-2.5 rounded-lg border text-[11.5px] flex items-center gap-1.5 transition cursor-pointer shrink-0 whitespace-nowrap ${
                  !showThumbnails
                    ? 'bg-amber-500/15 border-amber-400/45 text-amber-200 hover:bg-amber-500/22'
                    : 'bg-[#171B23] hover:bg-[#202634] border-[#272D3A] text-[#C8D0DF]'
                }`}
              >
                {showThumbnails ? (
                  <ImageOff className="w-3.5 h-3.5 text-[#8AB4FF] shrink-0" />
                ) : (
                  <ImageIcon className="w-3.5 h-3.5 text-amber-300 shrink-0" />
                )}
                <span className="hidden md:inline">
                  {showThumbnails ? '隐藏缩略图' : '显示缩略图'}
                </span>
              </button>
            )}
            {canPinLocalCache && variants.length > 0 && onPinCurrentDirectoryToCache && (
              <button
                type="button"
                data-testid="grid-pin-dir-cache-btn"
                onClick={onPinCurrentDirectoryToCache}
                title={
                  currentDirectoryLabel
                    ? `将「${currentDirectoryLabel}」加入本地缓存固定清单`
                    : '将当前目录模型加入本地缓存'
                }
                className={`h-7 px-2.5 rounded-lg border text-[11.5px] flex items-center gap-1.5 transition cursor-pointer shrink-0 whitespace-nowrap ${
                  currentDirectoryPinned
                    ? 'bg-emerald-500/15 border-emerald-400/45 text-emerald-200 hover:bg-emerald-500/25'
                    : 'bg-[#172336] hover:bg-[#1F304A] border-[#304A73] text-[#BBD7FF]'
                }`}
              >
                <Pin className="w-3.5 h-3.5 shrink-0" />
                <span className="hidden lg:inline">
                  {currentDirectoryPinned ? '已固定当前目录' : '缓存当前目录到本地'}
                </span>
              </button>
            )}
            {onRefreshLibrary && (
              <button
                type="button"
                data-testid="library-refresh-btn"
                onClick={onRefreshLibrary}
                disabled={refreshingLibrary}
                title="刷新模型库、分类与版本列表"
                className="h-7 px-2.5 rounded-lg bg-[#171B23] hover:bg-[#202634] disabled:opacity-45 border border-[#272D3A] text-[11.5px] text-[#C8D0DF] flex items-center gap-1.5 transition cursor-pointer shrink-0 whitespace-nowrap"
              >
                <RefreshCw
                  className={`w-3.5 h-3.5 text-[#8AB4FF] shrink-0 ${refreshingLibrary ? 'animate-spin' : ''}`}
                />
                <span>{refreshingLibrary ? '刷新中...' : '刷新'}</span>
              </button>
            )}
            {onRefreshThumbnails && <button
              type="button"
              onClick={onRefreshThumbnails}
              disabled={generatingThumbs || variants.length === 0}
              title="提取或渲染缺失的模型预览缩略图"
              className="h-7 px-2.5 rounded-lg bg-[#171B23] hover:bg-[#202634] disabled:opacity-45 border border-[#272D3A] text-[11.5px] text-[#C8D0DF] flex items-center gap-1.5 transition cursor-pointer shrink-0 whitespace-nowrap"
            >
              <ImageIcon
                className={`w-3.5 h-3.5 text-[#8AB4FF] shrink-0 ${generatingThumbs ? 'animate-pulse' : ''}`}
              />
              <span className="hidden md:inline">
                {generatingThumbs ? '生成中...' : '刷新缩略图'}
              </span>
            </button>}
          </div>
        </div>

        {/* Row 2: Instant Search & Quick Filter Chips */}
        {(onSearchChange || onQuickFilterChange) && (
          <div
            data-testid="library-search-filter-bar"
            className="flex flex-wrap items-center gap-2 pt-2 border-t border-[#1C212B] min-w-0"
          >
            {onSearchChange && (
              <div className="relative flex-1 min-w-[200px] max-w-[360px]">
                <Search className="w-3.5 h-3.5 text-[#7A8294] absolute left-3 top-1/2 -translate-y-1/2 pointer-events-none" />
                <input
                  ref={resolvedSearchInputRef}
                  type="text"
                  data-testid="library-search-input"
                  aria-label="搜索模型"
                  value={searchQuery}
                  onChange={(e) => onSearchChange(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === 'Escape') {
                      if (searchQuery) {
                        onSearchChange('');
                      } else {
                        e.currentTarget.blur();
                      }
                    }
                  }}
                  placeholder="搜索模型、角色、标签…"
                  className="w-full h-8 pl-8.5 pr-16 rounded-lg bg-[#0F1115] border border-[#282E3B] text-[12.5px] text-[#ECEEF2] placeholder:text-[#666E80] focus:outline-none focus:border-[#4F8CFF] focus:ring-2 focus:ring-[#4F8CFF]/20 transition"
                />
                {searchQuery ? (
                  <button
                    type="button"
                    data-testid="library-search-clear-btn"
                    aria-label="清除搜索"
                    onClick={() => onSearchChange('')}
                    title="清除搜索"
                    className="absolute right-2 top-1/2 -translate-y-1/2 p-1 rounded text-[#858E9F] hover:text-white hover:bg-[#232834] transition cursor-pointer"
                  >
                    <X className="w-3.5 h-3.5" />
                  </button>
                ) : (
                  <kbd className="pointer-events-none absolute right-2 top-1/2 -translate-y-1/2 px-1.5 py-0.5 text-[10px] font-mono-num text-[#7E8799] bg-[#191D26] border border-[#2B3140] rounded whitespace-nowrap">
                    Ctrl+K
                  </kbd>
                )}
              </div>
            )}

            {onQuickFilterChange && (
              <div
                data-testid="library-filter-chips"
                role="group"
                aria-label="快速筛选"
                className="flex flex-wrap items-center gap-1 bg-[#0F1115] p-1 rounded-lg border border-[#232833] min-w-0"
              >
                {FILTER_CHIPS.map((chip) => {
                  const active = quickFilter === chip.key;
                  return (
                    <button
                      key={chip.key}
                      type="button"
                      aria-pressed={active}
                      onClick={() => onQuickFilterChange(chip.key)}
                      className={`px-2.5 py-1 rounded-md text-[11.5px] font-medium whitespace-nowrap shrink-0 transition cursor-pointer ${
                        active
                          ? 'bg-[#253046] text-[#8AB4FF] shadow-[inset_0_0_0_1px_rgba(79,140,255,0.4)]'
                          : 'text-[#8F98A8] hover:text-[#E2E6EF] hover:bg-[#191D26]'
                      }`}
                    >
                      {chip.label}
                    </button>
                  );
                })}
              </div>
            )}
          </div>
        )}
      </div>

      {/* Grid Content or Empty State */}
      <div className="mv-scroll flex-1 overflow-y-auto p-4">
        {variants.length === 0 ? (
          <div className="h-full min-h-[340px] flex items-center justify-center">
            <div className="max-w-md w-full rounded-2xl bg-[#14171D] border border-[#242A36] p-7 text-center space-y-4 shadow-xl">
              <div className="w-14 h-14 mx-auto rounded-2xl bg-[#1A2233] border border-[#4F8CFF]/30 flex items-center justify-center">
                <FolderSearch className="w-7 h-7 text-[#5E9BFF]" />
              </div>
              {hasActiveSearchOrFilter ? (
                <>
                  <div className="space-y-1.5">
                    <h3 className="text-[15px] font-semibold text-[#F1F4F9]">
                      未找到匹配的模型变体
                    </h3>
                    <p className="text-[12.5px] text-[#8B95A8]">
                      当前搜索词或快速筛选条件未命中任何模型，试试清除筛选条件。
                    </p>
                  </div>
                  <button
                    type="button"
                    onClick={onResetFilters}
                    className="h-9 px-4 rounded-lg bg-[#232A38] hover:bg-[#2B3446] text-[12.5px] font-medium text-white transition cursor-pointer"
                  >
                    重置搜索与筛选
                  </button>
                </>
              ) : (
                <>
                  <div className="space-y-1.5">
                    <h3 className="text-[15px] font-semibold text-[#F1F4F9]">
                      模型库尚未导入资产
                    </h3>
                    <p className="text-[12.5px] text-[#8B95A8] leading-relaxed">
                      扫描工作目录将自动识别角色、皮肤变体、Blender/PMX/贴图/MD
                      关联文件及 SavePoints 历史（全程只读，不会修改原文件）。
                    </p>
                  </div>
                  <button
                    type="button"
                    onClick={onScanWorkspace}
                    disabled={scanning}
                    className="h-9 px-5 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-60 text-[12.5px] font-semibold text-white inline-flex items-center gap-2 shadow-[0_2px_12px_rgba(79,140,255,0.3)] transition cursor-pointer"
                  >
                    <Sparkles className="w-4 h-4" />
                    <span>
                      {scanning ? '正在扫描工作区...' : `扫描 ${workspaceRoot} 导入模型库`}
                    </span>
                  </button>
                </>
              )}
            </div>
          </div>
        ) : (
          <div
            className={
              !showThumbnails
                ? 'grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 2xl:grid-cols-4 gap-2.5'
                : details
                  ? `grid ${GRID_CLASS_BY_SIZE[cardSize]}`
                  : `mv-covers ${cardSize} ${libraryScope}`
            }
          >
            {variants.map((variant) => {
              const selected = variant.id === selectedVariantId;
              const kind = assetKinds[variant.assetId ?? variant.id] ?? assetKinds[variant.id] ?? variant.assetKind;
              const isOutfit = variant.name.startsWith(variant.characterName + '_');
              const title = isOutfit ? variant.characterName : variant.name;
              const caption = isOutfit
                ? variant.name.slice(title.length + 1).replaceAll('_', ' · ')
                : [variant.characterName.replace(/^外部收集[.·]*/, ''), variant.skinName]
                    .filter(part => part && part !== title).join(' · ');
              const format = activeFormat(variant);
              const activeBadges = BADGE_ROLES.filter(
                (role) => (variant.fileCounts[role] ?? 0) > 0,
              );
              const effectiveAssetId = variant.assetId ?? variant.id;
              const individuallyPinned = Boolean(
                pinnedAssetIds?.has(effectiveAssetId) ||
                  pinnedAssetIds?.has(variant.id),
              );
              const charPinnedOnly =
                !individuallyPinned &&
                Boolean(pinnedCharacters?.has(variant.characterName));
              const isPinned = individuallyPinned || charPinnedOnly;
              const pinLabel = charPinnedOnly
                ? '随目录固定'
                : isPinned
                  ? '已固定缓存'
                  : '缓存到本地';
              const pinTitle = charPinnedOnly
                ? `随角色目录「${variant.characterName}」固定，请在左侧目录取消固定`
                : isPinned
                  ? '取消本地缓存固定'
                  : '固定到本地缓存并后台拉取';

              if (!showThumbnails) {
                return (
                  <article
                    key={variant.id}
                    tabIndex={0}
                    aria-label={variant.name}
                    onKeyDown={(e) => {
                      if (e.target === e.currentTarget && (e.key === 'Enter' || e.key === ' ')) {
                        e.preventDefault();
                        onSelectVariant(variant);
                      }
                    }}
                    onClick={() => onSelectVariant(variant)}
                    className={`mv-grid-card group rounded-xl p-3 bg-[#171B22] border transition-all duration-150 cursor-pointer flex flex-col gap-2 ${
                      selected
                        ? 'border-[#4F8CFF] ring-2 ring-[#4F8CFF]/25 bg-[#1B2230] shadow-[0_8px_24px_rgba(0,0,0,0.45)]'
                        : 'border-[#242A36] hover:border-[#374156] hover:bg-[#1B202A]'
                    }`}
                  >
                    <div className="flex items-start justify-between gap-2 min-w-0">
                      <div className="min-w-0">
                        <h3
                          className="text-[13px] font-semibold text-[#F0F3F8] truncate leading-snug"
                          title={variant.name}
                        >
                          {variant.name}
                        </h3>
                        <div className="text-[11px] text-[#8A94A6] truncate mt-0.5">
                          {caption || assetKindLabel(kind || 'model')}
                          {variant.versionCount > 0 && (
                            <span className="ml-1.5 text-[#6D778B] font-mono-num">
                              ({variant.versionCount} 版)
                            </span>
                          )}
                        </div>
                      </div>
                      <span className="font-mono-num text-[10.5px] font-semibold px-1.5 py-0.5 rounded bg-[#0D1016] border border-white/10 text-[#DCE5F5] shrink-0">
                        {variant.currentVersionLabel ?? (format || '未快照')}
                      </span>
                    </div>

                    <div className="flex flex-wrap items-center gap-1">
                      <AvailabilityBadge
                        availability={
                          variant.availability ??
                          (variant.versionCount > 0 ? 'archived' : 'scanned_only')
                        }
                      />
                      {variant.isRelease && (
                        <span className="inline-flex items-center gap-0.5 px-1.5 py-0.5 rounded bg-[#0D1016]/85 border border-[#F5B942]/60 text-[#FFD57A] text-[10px] font-semibold">
                          <Star className="w-2.5 h-2.5 fill-[#F5B942] text-[#F5B942]" />
                          <span>正式版</span>
                        </span>
                      )}
                      {activeBadges.map((role) => {
                        const meta = FILE_ROLE_META[role];
                        return (
                          <span
                            key={role}
                            className={`inline-flex items-center gap-1 px-1.5 py-0.5 rounded border text-[10px] font-mono-num font-semibold ${meta.pillClass}`}
                          >
                            <span>{meta.code}</span>
                            <span className="opacity-80">{variant.fileCounts[role]}</span>
                          </span>
                        );
                      })}
                    </div>

                    <div className="mt-auto pt-1.5 border-t border-[#222733] flex items-center justify-between gap-2">
                      <span className="text-[10.5px] font-mono-num text-[#7E889C] truncate">
                        {variant.pmxStats
                          ? `${formatCompactCount(variant.pmxStats.vertexCount)} 顶点 · ${variant.pmxStats.boneCount} 骨`
                          : formatRelativeTime(variant.updatedAt)}
                      </span>
                      <div className="flex items-center gap-1 shrink-0">
                        {canPinLocalCache && onTogglePinModelCache && (
                          <button
                            type="button"
                            data-testid={`card-pin-cache-${variant.id}`}
                            onClick={(e) => {
                              e.stopPropagation();
                              onTogglePinModelCache(variant);
                            }}
                            title={pinTitle}
                            aria-pressed={isPinned}
                            className={`h-6 px-1.5 rounded-md border text-[10px] font-medium inline-flex items-center gap-1 transition cursor-pointer ${
                              isPinned
                                ? 'bg-emerald-500/18 border-emerald-400/50 text-emerald-200 hover:bg-emerald-500/28'
                                : 'bg-[#101319] border-[#283144] text-[#9EB7E5] hover:text-white hover:bg-[#1E2A40]'
                            }`}
                          >
                            <Pin className="w-2.5 h-2.5" />
                            <span>{pinLabel}</span>
                          </button>
                        )}
                        <button
                          type="button"
                          data-testid={`card-copy-ref-${variant.id}`}
                          title={`复制 AI 引用路径：${formatAssetRef(variant, { assetKind: kind })}`}
                          aria-label={`复制 ${variant.name} AI 引用`}
                          onClick={(e) => {
                            e.stopPropagation();
                            void handleCopyCardRef(variant, kind);
                          }}
                          className={`h-6 px-1.5 rounded-md border text-[10px] font-medium flex items-center gap-1 transition cursor-pointer ${
                            copiedId === variant.id
                              ? 'bg-emerald-500/20 border-emerald-400/50 text-emerald-300'
                              : 'bg-[#101319] hover:bg-[#1F293B] border-[#283144] text-[#9BA7BC] hover:text-white'
                          }`}
                        >
                          {copiedId === variant.id ? <Check className="w-3 h-3" /> : <Copy className="w-3 h-3" />}
                        </button>
                      </div>
                    </div>
                  </article>
                );
              }

              return (
                <article
                  key={variant.id}
                  tabIndex={0}
                  aria-label={variant.name}
                  onKeyDown={e => {
                    if (e.target === e.currentTarget && (e.key === 'Enter' || e.key === ' ')) {
                      e.preventDefault();
                      onSelectVariant(variant);
                    }
                  }}
                  onClick={() => onSelectVariant(variant)}
                  className={`mv-grid-card group rounded-xl overflow-hidden bg-[#171B22] border transition-all duration-150 cursor-pointer flex flex-col ${
                    selected
                      ? 'border-[#4F8CFF] ring-2 ring-[#4F8CFF]/25 bg-[#1B2230] shadow-[0_8px_24px_rgba(0,0,0,0.45)]'
                      : 'border-[#242A36] hover:border-[#374156] hover:bg-[#1B202A]'
                  }`}
                >
                  {/* Visual Preview Frame */}
                  <div
                    className={`relative overflow-hidden bg-[#101319] ${
                      cardSize === 'compact' ? 'aspect-[4/3]' : 'aspect-[16/11]'
                    }`}
                  >
                    <VariantThumbnail
                      variant={variant}
                      kind={kind}
                      choice={coverChoices[variant.id]}
                      onOpenLightbox={(images, initialIndex) =>
                        setLightboxState({
                          title: variant.name,
                          subtitle: [variant.characterName, variant.skinName]
                            .filter(Boolean)
                            .join(' / '),
                          images,
                          initialIndex,
                        })
                      }
                    />

                    {/* Cover-First Subtle Quick-Copy AI Ref & Pin-Cache Buttons (#221) */}
                    {!details && (
                      <div className="absolute top-2 right-2 z-20 flex items-center gap-1">
                        {canPinLocalCache && onTogglePinModelCache && (
                          <button
                            type="button"
                            data-testid={`card-pin-cache-${variant.id}`}
                            title={pinTitle}
                            aria-label={isPinned ? `取消缓存 ${variant.name}` : `缓存 ${variant.name} 到本地`}
                            aria-pressed={isPinned}
                            onClick={(e) => {
                              e.stopPropagation();
                              onTogglePinModelCache(variant);
                            }}
                            className={`h-6 px-1.5 rounded-md backdrop-blur-sm border text-[10.5px] font-medium flex items-center gap-1 transition cursor-pointer ${
                              isPinned
                                ? 'opacity-100 bg-emerald-500/25 border-emerald-400/60 text-emerald-200 hover:bg-emerald-500/35'
                                : 'opacity-0 group-hover:opacity-100 focus:opacity-100 bg-[#0D1016]/82 hover:bg-[#1E2A40]/95 border-white/15 text-[#DCE5F5]'
                            }`}
                          >
                            <Pin className="w-3 h-3 shrink-0" />
                            <span>{pinLabel}</span>
                          </button>
                        )}
                        <button
                          type="button"
                          data-testid={`card-copy-ref-${variant.id}`}
                          title={`复制 AI 引用路径：${formatAssetRef(variant, { assetKind: kind })}`}
                          aria-label={`复制 ${variant.name} AI 引用`}
                          onClick={(e) => {
                            e.stopPropagation();
                            void handleCopyCardRef(variant, kind);
                          }}
                          className={`h-6 px-1.5 rounded-md backdrop-blur-sm border text-[10.5px] font-medium flex items-center gap-1 transition cursor-pointer ${
                            copiedId === variant.id
                              ? 'opacity-100 bg-emerald-500/25 border-emerald-400/60 text-emerald-200'
                              : 'opacity-0 group-hover:opacity-100 focus:opacity-100 bg-[#0D1016]/82 hover:bg-[#1E2A40]/95 border-white/15 text-[#DCE5F5]'
                          }`}
                        >
                          {copiedId === variant.id ? (
                            <>
                              <Check className="w-3 h-3 shrink-0" />
                              <span>已复制</span>
                            </>
                          ) : (
                            <>
                              <Copy className="w-3 h-3 shrink-0" />
                              <span>引用</span>
                            </>
                          )}
                        </button>
                      </div>
                    )}

                    {details && <>

                    {/* Top-left Version Pill */}
                    <div className="absolute top-2 left-2 z-10 flex items-center gap-1.5">
                      <span className="font-mono-num text-[11px] font-semibold px-2 py-0.5 rounded-md bg-[#0D1016]/85 backdrop-blur-sm border border-white/10 text-[#E6ECF7]">
                        {variant.currentVersionLabel ??
                          (variant.versionCount > 0 ? `v1.${variant.versionCount}` : '未快照')}
                      </span>
                      {variant.hasSavePoints && (
                        <span
                          title={`检测到 ${variant.savePointsCount || 1} 条 SavePoints 历史`}
                          className="text-[10px] font-medium px-1.5 py-0.5 rounded-md bg-[#0D1016]/85 backdrop-blur-sm border border-teal-400/50 text-teal-300 flex items-center gap-0.5 shadow"
                        >
                          <History className="w-2.5 h-2.5" />
                          <span>SP</span>
                        </span>
                      )}
                    </div>

                    {/* Top-right Formal Release Star Badge */}
                    {variant.isRelease && (
                      <div className="absolute top-2 right-2 z-10 px-2 py-0.5 rounded-md bg-[#0D1016]/85 backdrop-blur-sm border border-[#F5B942]/65 text-[#FFD57A] text-[10.5px] font-semibold flex items-center gap-1 shadow-md">
                        <Star className="w-3 h-3 fill-[#F5B942] text-[#F5B942]" />
                        <span>正式版</span>
                      </div>
                    )}

                    {/* Bottom overlay gradient + availability badge + relative time */}
                    <div className="pointer-events-none absolute inset-x-0 bottom-0 z-10 h-9 bg-gradient-to-t from-[#101319]/95 to-transparent flex items-end justify-between gap-1.5 px-2.5 pb-1.5">
                      <AvailabilityBadge
                        availability={
                          variant.availability ??
                          (variant.versionCount > 0 ? 'archived' : 'scanned_only')
                        }
                      />
                      <span className="text-[10.5px] text-[#B7C0D1]/85 shrink-0">
                        {formatRelativeTime(variant.updatedAt)}
                      </span>
                    </div>
                    </>}
                  </div>

                  {!details ? (
                    <div className="mv-caption" title={variant.name}>
                      <h3>{title}</h3>
                      <span>{caption || assetKindLabel(kind || 'model')}</span>
                      <small>{variant.versionCount > 1 ? variant.versionCount + ' 版' : format}</small>
                    </div>
                  ) : <div className="p-3 flex-1 flex flex-col gap-2">
                    <div className="flex items-start justify-between gap-1.5 min-w-0">
                      <div className="min-w-0">
                        <h3
                          className="text-[13.5px] font-semibold text-[#F0F3F8] truncate leading-snug"
                          title={variant.name}
                        >
                          {variant.name}
                        </h3>
                        <div className="text-[11.5px] text-[#8A94A6] truncate mt-0.5">
                          {variant.characterName}
                          <span className="mx-1 text-[#50596B]">·</span>
                          {variant.skinName}
                          {variant.versionCount > 0 && (
                            <span className="ml-1.5 text-[#6D778B] font-mono-num">
                              ({variant.versionCount} 版)
                            </span>
                          )}
                        </div>
                      </div>
                      <div className="flex items-center gap-1 shrink-0">
                        {canPinLocalCache && onTogglePinModelCache && (
                          <button
                            type="button"
                            data-testid={`card-pin-cache-${variant.id}`}
                            title={pinTitle}
                            aria-pressed={isPinned}
                            onClick={(e) => {
                              e.stopPropagation();
                              onTogglePinModelCache(variant);
                            }}
                            className={`h-6 px-1.5 rounded-md border text-[10px] font-medium flex items-center gap-1 transition cursor-pointer ${
                              isPinned
                                ? 'bg-emerald-500/18 border-emerald-400/50 text-emerald-200 hover:bg-emerald-500/28'
                                : 'bg-[#101319] hover:bg-[#1F293B] border-[#283144] text-[#9EB7E5] hover:text-white'
                            }`}
                          >
                            <Pin className="w-3 h-3" />
                            <span>{pinLabel}</span>
                          </button>
                        )}
                        <button
                          type="button"
                          data-testid={`card-copy-ref-${variant.id}`}
                          title={`复制 AI 引用路径：${formatAssetRef(variant, { assetKind: kind })}`}
                          aria-label={`复制 ${variant.name} AI 引用`}
                          onClick={(e) => {
                            e.stopPropagation();
                            void handleCopyCardRef(variant, kind);
                          }}
                          className={`shrink-0 h-6 px-1.5 rounded-md border text-[10.5px] font-medium flex items-center gap-1 transition cursor-pointer ${
                            copiedId === variant.id
                              ? 'bg-emerald-500/20 border-emerald-400/50 text-emerald-300'
                              : 'bg-[#101319] hover:bg-[#1F293B] border-[#283144] text-[#9BA7BC] hover:text-white'
                          }`}
                        >
                          {copiedId === variant.id ? (
                            <>
                              <Check className="w-3 h-3" />
                              <span>已复制</span>
                            </>
                          ) : (
                            <Copy className="w-3 h-3" />
                          )}
                        </button>
                      </div>
                    </div>

                    {/* Color-coded File Association Badges */}
                    <div className="flex flex-wrap items-center gap-1">
                      {activeBadges.length > 0 ? (
                        activeBadges.map((role) => {
                          const meta = FILE_ROLE_META[role];
                          const count = variant.fileCounts[role];
                          return (
                            <span
                              key={role}
                              title={`${meta.label}: ${count} 个文件`}
                              className={`inline-flex items-center gap-1 px-1.5 py-0.5 rounded border text-[10px] font-mono-num font-semibold ${meta.pillClass}`}
                            >
                              <span>{meta.code}</span>
                              <span className="opacity-80">{count}</span>
                            </span>
                          );
                        })
                      ) : (
                        <span className="text-[10.5px] text-[#667084]">尚未索引关联文件</span>
                      )}
                    </div>

                    {/* Custom Group Chips & Custom Asset Type Badge (#109) */}
                    {(() => {
                      const keyId = variant.assetId ?? variant.id;
                      const catIds =
                        assetCategories[keyId] ??
                        assetCategories[variant.id] ??
                        variant.categoryIds ??
                        [];
                      const assignedCats = catIds
                        .map((id) => categoryById.get(id))
                        .filter((c): c is CategoryRecord => Boolean(c));
                      const customKind =
                        assetKinds[keyId] ?? assetKinds[variant.id] ?? variant.assetKind;
                      const showKind = Boolean(customKind && customKind !== 'model');

                      if (!showKind && assignedCats.length === 0) return null;

                      return (
                        <div className="flex flex-wrap items-center gap-1">
                          {showKind && (
                            <span className="px-1.5 py-0.5 rounded bg-purple-500/15 border border-purple-500/35 text-purple-200 text-[10px] font-medium">
                              {assetKindLabel(customKind)}
                            </span>
                          )}
                          {assignedCats.slice(0, 2).map((cat) => (
                            <span
                              key={cat.id}
                              className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded bg-[#101319] border border-[#283042] text-[#C5D0E4] text-[10px]"
                            >
                              <span
                                className="w-1.5 h-1.5 rounded-full shrink-0"
                                style={{ backgroundColor: cat.color || '#38bdf8' }}
                              />
                              <span className="truncate max-w-[82px]">{cat.name}</span>
                            </span>
                          ))}
                          {assignedCats.length > 2 && (
                            <span className="text-[10px] font-mono-num text-[#7E889C]">
                              +{assignedCats.length - 2}
                            </span>
                          )}
                        </div>
                      );
                    })()}

                    {/* PMX Mini-Telemetry Footer */}
                    {variant.pmxStats && (
                      <div className="mt-auto pt-2 border-t border-[#222733] flex items-center justify-between text-[11px] font-mono-num text-[#929DB2]">
                        <span className="truncate">
                          {formatCompactCount(variant.pmxStats.vertexCount)} 顶点
                          <span className="mx-1 text-[#4E5668]">·</span>
                          {variant.pmxStats.boneCount} 骨
                          <span className="mx-1 text-[#4E5668]">·</span>
                          {variant.pmxStats.rigidBodyCount} 刚体
                        </span>
                      </div>
                    )}
                  </div>}
                </article>
              );
            })}
          </div>
        )}
      </div>

      <ModelPreviewLightbox
        open={Boolean(lightboxState)}
        title={lightboxState?.title ?? ''}
        subtitle={lightboxState?.subtitle}
        images={lightboxState?.images ?? []}
        initialIndex={lightboxState?.initialIndex ?? 0}
        onClose={() => setLightboxState(null)}
      />
    </section>
  );
}
