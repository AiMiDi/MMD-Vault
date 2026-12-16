import { useEffect, useMemo, useRef, useState } from 'react';
import {
  Check,
  ChevronLeft,
  ChevronRight,
  Columns2,
  Copy,
  Download,
  FlipHorizontal2,
  ListChecks,
  PanelLeft,
  Image as ImageIcon,
  ImagePlus,
  Loader2,
  PanelRightClose,
  PanelRightOpen,
  Plus,
  RefreshCw,
  RotateCcw,
  Search,
  Sparkles,
  Tag,
  Trash2,
  Upload,
  UserRound,
  X,
  ZoomIn,
  ZoomOut,
} from 'lucide-react';
import { BatchOrganizer, CharacterFolders, ReferenceDirectory } from './ReferenceDirectory';
import {
  clampZoom,
  DEFAULT_ZOOM_PAN,
  MAX_ZOOM,
  MIN_ZOOM,
  ZoomPanImagePane,
  type ZoomPanState,
} from './ZoomPanImagePane';
import { ModalShell } from './modals/ModalShell';
import {
  copyTextToClipboard,
  formatReferenceImageRef,
  formatReferenceSetRef,
} from '../utils/aiRef';
import {
  allRefs,
  filterReferences,
  indexReferences,
  parseTagInput,
  type ReferenceFilter,
  type ReferenceSort,
} from '../utils/references';
import type {
  CategoryRecord,
  CreateCategoryRequest,
  CreateReferenceRequest,
  ReferenceImageDto,
  ReferenceSetDto,
  ReferenceType,
  UpdateReferenceRequest,
} from '../types/models';
import {
  formatBytes,
  formatRelativeTime,
  REFERENCE_TYPE_OPTIONS,
  referenceTypeMeta,
  shortHash,
} from '../utils/format';

interface ReferenceGalleryViewProps {
  references: ReferenceSetDto[];
  loading: boolean;
  knownCharacters: string[];
  categories: CategoryRecord[];
  onRefresh: () => void;
  onCreateGroup?: (req: CreateCategoryRequest) => Promise<CategoryRecord | null>;
  onCreateReference: (
    req: CreateReferenceRequest,
    files: File[],
    onProgress?: (current: number, total: number) => void,
  ) => Promise<ReferenceSetDto | null>;
  onUploadImage: (assetId: string, file: File) => Promise<ReferenceSetDto | null>;
  onUpdateReference: (
    assetId: string,
    req: UpdateReferenceRequest,
    quiet?: boolean,
  ) => Promise<ReferenceSetDto | null>;
  onDeleteReference?: (assetId: string) => Promise<boolean>;
  onDeleteImage: (assetId: string, fileId: string) => Promise<ReferenceSetDto | null>;
  onCopiedAiRef?: (refText: string, label: string) => void;
}

const IMAGE_ACCEPT = 'image/png,image/jpeg,image/webp,image/bmp,image/*';

export function ReferenceGalleryView({
  references,
  loading,
  knownCharacters,
  categories,
  onRefresh,
  onCreateGroup,
  onCreateReference,
  onUploadImage,
  onUpdateReference,
  onDeleteImage,
  onDeleteReference,
  onCopiedAiRef,
}: ReferenceGalleryViewProps) {
  const [filters, setFilters] = useState(allRefs);
  const [folders, setFolders] = useState(true);
  const [directoryOpen, setDirectoryOpen] = useState(() => window.innerWidth > 820);
  const [sort, setSort] = useState<ReferenceSort>('recent');
  const [selection, setSelection] = useState<string[] | null>(null);
  const [batch, setBatch] = useState<ReferenceSetDto[] | null>(null);
  const [notice, setNotice] = useState('');
  const gridRef = useRef<HTMLDivElement>(null);
  const index = useMemo(() => indexReferences(references, categories), [references, categories]);
  const { results: filteredReferences, typeCounts } = useMemo(
    () => filterReferences(references, index, filters, sort),
    [references, index, filters, sort],
  );
  const selectedIds = useMemo(() => new Set(selection), [selection]);
  const selected = selection ? filteredReferences.filter((r) => selectedIds.has(r.assetId)) : [];
  const hasActiveFilter = Boolean(
    filters.query ||
    filters.type ||
    filters.tags.length ||
    filters.category !== null ||
    filters.character !== null ||
    filters.untagged,
  );

  const navigate = (next: ReferenceFilter, albums = false) => {
    setFilters(
      !next.query &&
        !next.type &&
        next.character === null &&
        next.category === null &&
        !next.tags.length &&
        !next.untagged
        ? allRefs
        : next,
    );
    setFolders(albums);
    setNotice('');
    setSelection(null);
    if (gridRef.current) gridRef.current.scrollTop = 0;
  };
  const resetFilters = () => navigate(allRefs);
  const filter = (change: Partial<ReferenceFilter>) => navigate({ ...filters, ...change });
  const toggle = (id: string) =>
    setSelection((prev) =>
      !prev ? null : prev.includes(id) ? prev.filter((i) => i !== id) : [...prev, id],
    );
  const activeChips: [string, Partial<ReferenceFilter>][] = [];
  if (filters.character !== null)
    activeChips.push([filters.character || '未关联角色', { character: null }]);
  if (filters.category !== null)
    activeChips.push([
      filters.category === '' ? '未分组' : (index.labels.get(filters.category) ?? '失效分组'),
      { category: null },
    ]);
  if (filters.untagged) activeChips.push(['无标签', { untagged: false }]);
  for (const tag of filters.tags)
    activeChips.push(['#' + tag, { tags: filters.tags.filter((t) => t !== tag) }]);

  // Create/Upload modal state
  const [createOpen, setCreateOpen] = useState(false);
  const [newTitle, setNewTitle] = useState('');
  const [newCharacter, setNewCharacter] = useState('');
  const [newRefType, setNewRefType] = useState<ReferenceType>('turnaround');
  const [newTagsRaw, setNewTagsRaw] = useState('');
  const [newNotes, setNewNotes] = useState('');
  const [newCategoryIds, setNewCategoryIds] = useState<string[]>([]);
  const [stagedFiles, setStagedFiles] = useState<Array<{ file: File; previewUrl: string }>>([]);
  const [dragOver, setDragOver] = useState(false);
  const [creating, setCreating] = useState(false);
  const [uploadProgress, setUploadProgress] = useState<{ current: number; total: number } | null>(
    null,
  );
  const createFileInputRef = useRef<HTMLInputElement>(null);

  // Quick append image per card
  const [appendingAssetId, setAppendingAssetId] = useState<string | null>(null);
  const quickAppendInputRef = useRef<HTMLInputElement>(null);
  const quickAppendTargetRef = useRef<string | null>(null);

  // Lightbox & Symmetry Inspector state
  const [activeSetId, setActiveSetId] = useState<string | null>(null);
  const [activeImageIdx, setActiveImageIdx] = useState(0);
  const [compareImageIdx, setCompareImageIdx] = useState(1);
  const [primaryView, setPrimaryView] = useState<ZoomPanState>(DEFAULT_ZOOM_PAN);
  const [secondaryView, setSecondaryView] = useState<ZoomPanState>(DEFAULT_ZOOM_PAN);
  const [flippedH, setFlippedH] = useState(false);
  const [dualCompare, setDualCompare] = useState(false);
  const [showInspector, setShowInspector] = useState(true);
  const [deleteTarget, setDeleteTarget] = useState<
    | { kind: 'image'; assetId: string; fileId: string; name: string }
    | { kind: 'sets'; sets: ReferenceSetDto[] }
    | null
  >(null);
  const [deleting, setDeleting] = useState(false);

  // Inline metadata edit state inside Lightbox
  const [editTitle, setEditTitle] = useState('');
  const [editCharacter, setEditCharacter] = useState('');
  const [editRefType, setEditRefType] = useState<string>('concept');
  const [editTagsRaw, setEditTagsRaw] = useState('');
  const [editNotes, setEditNotes] = useState('');
  const [editCategoryIds, setEditCategoryIds] = useState<string[]>([]);
  const [savingMeta, setSavingMeta] = useState(false);

  // Copy AI Ref inline feedback (#221)
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const copyTimerRef = useRef<number | null>(null);

  useEffect(
    () => () => {
      if (copyTimerRef.current != null) window.clearTimeout(copyTimerRef.current);
    },
    [],
  );

  const handleCopyRefSet = async (refSet: ReferenceSetDto) => {
    const refText = formatReferenceSetRef(refSet);
    const ok = await copyTextToClipboard(refText);
    if (ok) {
      const key = `set:${refSet.assetId}`;
      setCopiedKey(key);
      if (copyTimerRef.current != null) window.clearTimeout(copyTimerRef.current);
      copyTimerRef.current = window.setTimeout(() => setCopiedKey(null), 1800);
      onCopiedAiRef?.(refText, '参考图集 AI 引用');
    }
  };

  const handleCopyRefImage = async (
    refSet: ReferenceSetDto,
    image: ReferenceImageDto | null,
    keySuffix = 'primary',
  ) => {
    const refText = image
      ? formatReferenceImageRef(refSet, image)
      : formatReferenceSetRef(refSet);
    const ok = await copyTextToClipboard(refText);
    if (ok) {
      const key = image ? `img:${image.fileId}:${keySuffix}` : `set:${refSet.assetId}:${keySuffix}`;
      setCopiedKey(key);
      if (copyTimerRef.current != null) window.clearTimeout(copyTimerRef.current);
      copyTimerRef.current = window.setTimeout(() => setCopiedKey(null), 1800);
      onCopiedAiRef?.(refText, image ? '参考图片 AI 引用' : '参考图集 AI 引用');
    }
  };

  const lightboxAppendInputRef = useRef<HTMLInputElement>(null);

  const activeSet = useMemo(
    () => (activeSetId ? (references.find((r) => r.assetId === activeSetId) ?? null) : null),
    [references, activeSetId],
  );

  // Sync Lightbox edit fields whenever activeSet changes
  useEffect(() => {
    if (!activeSet) return;
    setEditTitle(activeSet.title);
    setEditCharacter(activeSet.characterName);
    setEditRefType(activeSet.refType || 'concept');
    setEditTagsRaw(activeSet.tags.join(', '));
    setEditNotes(activeSet.notes || '');
    setEditCategoryIds(activeSet.categoryIds ?? []);
    setActiveImageIdx((prev) =>
      activeSet.images.length === 0 ? 0 : Math.min(prev, activeSet.images.length - 1),
    );
    setCompareImageIdx((prev) => {
      if (activeSet.images.length < 2) return 0;
      const clamped = Math.min(prev, activeSet.images.length - 1);
      return clamped === 0 ? 1 : clamped;
    });
    if (activeSet.images.length < 2) {
      setDualCompare(false);
    }
  }, [activeSet]);

  // Reset pan & zoom cleanly when switching active images or sets (#224)
  useEffect(() => {
    setPrimaryView(DEFAULT_ZOOM_PAN);
  }, [activeSetId, activeImageIdx]);

  useEffect(() => {
    setSecondaryView(DEFAULT_ZOOM_PAN);
  }, [activeSetId, compareImageIdx]);

  // Keyboard navigation in Lightbox (Left/Right/0/Escape)
  useEffect(() => {
    if (!activeSet || deleteTarget) return;
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const inInput =
        target != null &&
        (target.tagName === 'INPUT' ||
          target.tagName === 'TEXTAREA' ||
          target.tagName === 'SELECT');
      if (e.key === 'Escape') {
        setActiveSetId(null);
        return;
      }
      if (inInput) return;
      if (e.key === '0') {
        e.preventDefault();
        setPrimaryView(DEFAULT_ZOOM_PAN);
        setSecondaryView(DEFAULT_ZOOM_PAN);
        return;
      }
      if (activeSet.images.length <= 1) return;
      if (e.key === 'ArrowLeft') {
        e.preventDefault();
        setActiveImageIdx((i) => (i - 1 + activeSet.images.length) % activeSet.images.length);
      } else if (e.key === 'ArrowRight') {
        e.preventDefault();
        setActiveImageIdx((i) => (i + 1) % activeSet.images.length);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [activeSet, deleteTarget]);

  // Keep existing thumbnail URLs alive when the user adds a second batch of files.
  const stagedUrls = useRef(new Set<string>());
  useEffect(() => {
    const current = new Set(
      stagedFiles.map((s) => s.previewUrl).filter((url) => url.startsWith('blob:')),
    );
    for (const url of stagedUrls.current) if (!current.has(url)) URL.revokeObjectURL(url);
    stagedUrls.current = current;
  }, [stagedFiles]);
  useEffect(
    () => () => {
      for (const url of stagedUrls.current) URL.revokeObjectURL(url);
    },
    [],
  );

  const characterOptions = useMemo(
    () =>
      [
        ...new Set(
          [...index.characters.map((c) => c.name), ...knownCharacters.map((c) => c.trim())].filter(
            Boolean,
          ),
        ),
      ].sort((a, b) => a.localeCompare(b, 'zh-CN')),
    [index, knownCharacters],
  );

  const addStagedFiles = (fileList: FileList | File[]) => {
    const incoming = Array.from(fileList).filter(
      (f) => f.type.startsWith('image/') || /\.(png|jpe?g|webp|bmp|gif)$/i.test(f.name),
    );
    if (incoming.length === 0) return;
    const additions = incoming.map((file) => ({
      file,
      previewUrl:
        typeof URL !== 'undefined' && typeof URL.createObjectURL === 'function'
          ? URL.createObjectURL(file)
          : '',
    }));
    setStagedFiles((prev) => [...prev, ...additions]);
    if (!newTitle.trim() && incoming[0]) {
      setNewTitle(incoming[0].name.replace(/\.[^.]+$/, ''));
    }
  };

  const removeStagedFile = (idx: number) => {
    setStagedFiles((prev) => prev.filter((_, i) => i !== idx));
  };

  const openCreateModal = () => {
    setNewTitle('');
    setNewCharacter(filters.character || '');
    setNewRefType((filters.type || 'turnaround') as ReferenceType);
    setNewTagsRaw(filters.tags.join(', '));
    setNewNotes('');
    setNewCategoryIds(
      filters.category && index.byId.has(filters.category) ? [filters.category] : [],
    );
    setStagedFiles([]);
    setUploadProgress(null);
    setCreateOpen(true);
  };

  const handleCreateSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const title = newTitle.trim();
    if (!title) return;
    setCreating(true);
    setUploadProgress(stagedFiles.length > 0 ? { current: 0, total: stagedFiles.length } : null);
    try {
      const created = await onCreateReference(
        {
          title,
          characterName: newCharacter.trim() || undefined,
          refType: newRefType,
          tags: parseTagInput(newTagsRaw),
          notes: newNotes.trim() || undefined,
          categoryIds: newCategoryIds.length > 0 ? newCategoryIds : undefined,
        },
        stagedFiles.map((s) => s.file),
        (current, total) => setUploadProgress({ current, total }),
      );
      if (created) {
        setCreateOpen(false);
        setStagedFiles([]);
        setUploadProgress(null);
      }
    } finally {
      setCreating(false);
    }
  };

  const handleTriggerQuickAppend = (assetId: string) => {
    quickAppendTargetRef.current = assetId;
    if (quickAppendInputRef.current) {
      quickAppendInputRef.current.value = '';
      quickAppendInputRef.current.click();
    }
  };

  const handleAppendFiles = async (assetId: string, files: FileList | null) => {
    if (!files || files.length === 0) return;
    setAppendingAssetId(assetId);
    try {
      for (const file of Array.from(files)) {
        await onUploadImage(assetId, file);
      }
    } finally {
      setAppendingAssetId(null);
    }
  };

  const openLightbox = (ref: ReferenceSetDto) => {
    setActiveSetId(ref.assetId);
    setActiveImageIdx(0);
    setCompareImageIdx(ref.images.length > 1 ? 1 : 0);
    setPrimaryView(DEFAULT_ZOOM_PAN);
    setSecondaryView(DEFAULT_ZOOM_PAN);
    setFlippedH(false);
    setDualCompare(false);
    setShowInspector(true);
  };

  const resetLightboxView = () => {
    setPrimaryView(DEFAULT_ZOOM_PAN);
    setSecondaryView(DEFAULT_ZOOM_PAN);
  };

  const stepToolbarZoom = (delta: number) => {
    setPrimaryView((prev) => ({
      ...prev,
      zoom: clampZoom(Math.round((prev.zoom + delta) * 100) / 100),
    }));
  };

  const primaryZoomPct = Math.round(primaryView.zoom * 100);
  const isViewTransformed =
    primaryZoomPct !== 100 ||
    Math.round(primaryView.panX) !== 0 ||
    Math.round(primaryView.panY) !== 0 ||
    (dualCompare &&
      (Math.round(secondaryView.zoom * 100) !== 100 ||
        Math.round(secondaryView.panX) !== 0 ||
        Math.round(secondaryView.panY) !== 0));

  const handleSaveMeta = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!activeSet) return;
    setSavingMeta(true);
    try {
      await onUpdateReference(activeSet.assetId, {
        title: editTitle.trim() || activeSet.title,
        characterName: editCharacter.trim(),
        refType: editRefType,
        tags: parseTagInput(editTagsRaw),
        notes: editNotes.trim(),
        categoryIds: editCategoryIds,
      });
    } finally {
      setSavingMeta(false);
    }
  };

  const confirmDelete = async () => {
    if (!deleteTarget || deleting) return;
    setDeleting(true);
    try {
      if (deleteTarget.kind === 'image') {
        if (await onDeleteImage(deleteTarget.assetId, deleteTarget.fileId)) setDeleteTarget(null);
        return;
      }
      if (!onDeleteReference) return;
      const failed: string[] = [];
      for (const { assetId } of deleteTarget.sets) {
        if (!(await onDeleteReference(assetId))) {
          failed.push(assetId);
        } else if (assetId === activeSetId) {
          setActiveSetId(null);
        }
      }
      const removedCount = deleteTarget.sets.length - failed.length;
      setSelection(failed.length && selection ? failed : null);
      setNotice(
        failed.length
          ? `已删除 ${removedCount} 组，${failed.length} 组删除失败`
          : `已删除 ${removedCount} 个图集`,
      );
      setDeleteTarget(null);
    } finally {
      setDeleting(false);
    }
  };

  const primaryImage = activeSet?.images[activeImageIdx] ?? null;
  const secondaryImage =
    activeSet && activeSet.images.length > 1
      ? (activeSet.images[compareImageIdx] ??
        activeSet.images[(activeImageIdx + 1) % activeSet.images.length])
      : null;

  return (
    <section
      data-testid="reference-gallery-view"
      className="flex-1 min-w-0 flex flex-col bg-[#0F1115] overflow-hidden"
    >
      {/* Hidden Quick-Append File Input */}
      <input
        ref={quickAppendInputRef}
        type="file"
        multiple
        accept={IMAGE_ACCEPT}
        className="hidden"
        aria-label="追加参考图片文件"
        onChange={(e) => {
          const target = quickAppendTargetRef.current;
          if (target) void handleAppendFiles(target, e.target.files);
          e.target.value = '';
        }}
      />

      {/* Character Autocomplete Datalist */}
      <datalist id="ref-character-suggestions">
        {characterOptions.map((name) => (
          <option key={name} value={name} />
        ))}
      </datalist>

      <div className="ref-split" data-open={directoryOpen}>
        {directoryOpen && (
          <ReferenceDirectory
            index={index}
            count={references.length}
            folders={folders}
            filters={filters}
            onCreateGroup={onCreateGroup}
            onChange={(next, albums) => {
              navigate(next, albums);
              if (window.innerWidth <= 820) setDirectoryOpen(false);
            }}
          />
        )}
        <div className="ref-main">
          {directoryOpen && (
            <button
              className="ref-dismiss"
              aria-label="关闭目录"
              onClick={() => setDirectoryOpen(false)}
            />
          )}
          <div className="ref-tools">
            <div className="ref-line">
              <button
                className="ref-action"
                aria-label="切换参考图目录"
                aria-expanded={directoryOpen}
                title="切换目录"
                onClick={() => setDirectoryOpen(!directoryOpen)}
              >
                <PanelLeft size={16} />
              </button>
              {!folders && (
                <button
                  className="ref-action"
                  title="返回角色目录"
                  aria-label="返回角色目录"
                  onClick={() => navigate(allRefs, true)}
                >
                  <ChevronLeft size={16} />
                </button>
              )}
              <h1>{folders ? '角色目录' : (filters.character ?? '全部图集') || '未关联角色'}</h1>
              <span className="ref-total">
                {folders ? index.characters.length + ' 个目录 · ' : ''}
                {filteredReferences.length} 组
              </span>
              <label className="ref-query">
                <Search size={15} />
                <input
                  value={filters.query}
                  placeholder="搜索图集、角色、标签或文件"
                  aria-label="搜索参考图"
                  onChange={(e) => filter({ query: e.target.value })}
                />
                {filters.query && (
                  <button aria-label="清空参考图搜索" onClick={() => filter({ query: '' })}>
                    <X size={14} />
                  </button>
                )}
              </label>
              <button
                className="ref-action"
                onClick={onRefresh}
                disabled={loading}
                title="刷新参考图库"
                aria-label="刷新参考图库"
              >
                <RefreshCw size={15} className={loading ? 'animate-spin' : ''} />
              </button>
              <button
                className="ref-action ref-blue"
                onClick={openCreateModal}
                aria-label="新建 / 上传参考图"
              >
                <Plus size={16} />
                新建图集
              </button>
            </div>
            <div className="ref-line">
              <div
                className="ref-types"
                data-testid="reference-type-filters"
                aria-label="参考图类型"
              >
                <button aria-pressed={!filters.type} onClick={() => filter({ type: '' })}>
                  全部
                </button>
                {REFERENCE_TYPE_OPTIONS.map((opt) => (
                  <button
                    key={opt.key}
                    aria-pressed={filters.type === opt.key}
                    onClick={() => filter({ type: filters.type === opt.key ? '' : opt.key })}
                  >
                    {opt.label}
                    {!!typeCounts.get(opt.key) && <small>{typeCounts.get(opt.key)}</small>}
                  </button>
                ))}
              </div>
              <select
                aria-label="参考图排序"
                className="ref-action"
                value={sort}
                onChange={(e) => setSort(e.target.value as ReferenceSort)}
              >
                <option value="recent">最近更新</option>
                <option value="name">按名称</option>
                <option value="images">图片最多</option>
              </select>
              <button
                className="ref-action"
                disabled={!filteredReferences.length && !selection}
                aria-pressed={!!selection}
                onClick={() => {
                  setNotice('');
                  setFolders(false);
                  setSelection(selection ? null : []);
                }}
              >
                <ListChecks size={15} />
                {selection ? '退出多选' : '多选'}
              </button>
            </div>
            {hasActiveFilter && (
              <div className="ref-line ref-chips">
                {activeChips.map(([label, patch], i) => (
                  <button key={i} onClick={() => filter(patch)} title={'移除筛选 ' + label}>
                    <span>{label}</span>
                    <X size={13} />
                  </button>
                ))}
                <button onClick={resetFilters}>清除筛选</button>
              </div>
            )}
            {selection && (
              <div className="ref-line ref-select">
                <button
                  className="ref-action"
                  onClick={() =>
                    setSelection(
                      selected.length === filteredReferences.length
                        ? []
                        : filteredReferences.map((r) => r.assetId),
                    )
                  }
                >
                  {selected.length === filteredReferences.length ? '取消全选' : '全选当前结果'}
                </button>
                <span>已选 {selected.length} 组</span>
                <button
                  className="ref-action ref-blue"
                  disabled={!selected.length}
                  onClick={() => setBatch(selected)}
                >
                  批量整理
                </button>
                {onDeleteReference && (
                  <button
                    type="button"
                    className="ref-action ref-delete"
                    disabled={!selected.length}
                    onClick={() => setDeleteTarget({ kind: 'sets', sets: selected })}
                  >
                    <Trash2 size={15} />
                    删除所选
                  </button>
                )}
              </div>
            )}
            {notice && (
              <div className="ref-line" role="status">
                {notice}
                <button aria-label="关闭提示" onClick={() => setNotice('')}>
                  <X size={14} />
                </button>
              </div>
            )}
          </div>

          {/* Main High-Res Reference Card Grid */}
          <div className="ref-content" ref={gridRef}>
            {loading && references.length === 0 ? (
              <div className="h-full flex flex-col items-center justify-center gap-3 text-[#8E98AC]">
                <Loader2 className="w-7 h-7 animate-spin text-[#4F8CFF]" />
                <span className="text-[13px]">正在加载参考图库...</span>
              </div>
            ) : filteredReferences.length === 0 ? (
              <div className="h-full min-h-[340px] flex flex-col items-center justify-center text-center max-w-md mx-auto">
                <div className="w-16 h-16 rounded-2xl bg-[#161B24] border border-[#262E3E] flex items-center justify-center mb-4">
                  <Sparkles className="w-8 h-8 text-violet-400" />
                </div>
                <h2 className="text-[16px] font-semibold text-[#F0F3F9]">
                  {hasActiveFilter ? '没有匹配的参考图集' : '参考图库还是空的'}
                </h2>
                <p className="text-[12.5px] text-[#8B95A8] mt-1.5 leading-relaxed">
                  {hasActiveFilter
                    ? '可以清空搜索关键词，或切换角色与参考类型筛选。'
                    : '上传三视图或设定稿，填好关联角色就会自动归入角色目录。'}
                </p>
                <div className="mt-5 flex items-center gap-2.5">
                  {hasActiveFilter ? (
                    <button
                      type="button"
                      onClick={resetFilters}
                      className="h-9 px-4 rounded-lg bg-[#1F2736] hover:bg-[#283246] border border-[#344058] text-[#D7E0F0] text-[12.5px] font-medium cursor-pointer transition"
                    >
                      重置筛选
                    </button>
                  ) : (
                    <button
                      type="button"
                      onClick={openCreateModal}
                      className="h-9 px-4 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] text-white text-[12.5px] font-semibold flex items-center gap-2 shadow-[0_0_20px_rgba(79,140,255,0.3)] cursor-pointer transition"
                    >
                      <Plus className="w-4 h-4" />
                      <span>新建 / 上传第一组参考图</span>
                    </button>
                  )}
                </div>
              </div>
            ) : folders ? (
              <CharacterFolders
                index={index}
                sort={sort}
                onOpen={(name) => filter({ character: name })}
              />
            ) : (
              <div className="ref-grid">
                {filteredReferences.map((ref) => {
                  const typeMeta = referenceTypeMeta(ref.refType);
                  const cover = ref.coverUrl || ref.previewImages[0] || ref.images[0]?.url || null;
                  const isAppending = appendingAssetId === ref.assetId;
                  const catBadges = ref.categoryIds
                    .map((id) => index.byId.get(id))
                    .filter((c): c is CategoryRecord => Boolean(c));

                  return (
                    <div
                      key={ref.assetId}
                      data-testid={`reference-card-${ref.assetId}`}
                      onClick={() => (selection ? toggle(ref.assetId) : openLightbox(ref))}
                      aria-pressed={selection ? selectedIds.has(ref.assetId) : undefined}
                      aria-label={selection ? '选择图集 ' + ref.title : ref.title}
                      role="button"
                      tabIndex={0}
                      onKeyDown={(e) => {
                        if (e.target === e.currentTarget && (e.key === 'Enter' || e.key === ' ')) {
                          e.preventDefault();
                          if (selection) toggle(ref.assetId);
                          else openLightbox(ref);
                        }
                      }}
                      className="group rounded-xl bg-[#151922] border border-[#242B38] hover:border-[#4F8CFF]/60 hover:bg-[#191E2A] overflow-hidden flex flex-col transition shadow-[0_6px_18px_rgba(0,0,0,0.22)] cursor-pointer text-left"
                    >
                      {/* Aspect-friendly preview canvas (object-contain so heads & 3-views are never cropped) */}
                      <div className="relative aspect-[4/3] bg-[#0B0E14] border-b border-[#202634] overflow-hidden flex items-center justify-center">
                        {cover ? (
                          <img
                            src={cover}
                            alt={ref.title}
                            loading="lazy"
                            className="w-full h-full object-contain p-1 group-hover:scale-[1.02] transition-transform duration-200"
                          />
                        ) : (
                          <div className="flex flex-col items-center gap-1.5 text-[#626D82]">
                            <ImageIcon className="w-8 h-8 opacity-60" />
                            <span className="text-[11px]">暂无图片 · 点击追加</span>
                          </div>
                        )}

                        {selection && (
                          <span className="ref-check">
                            {selectedIds.has(ref.assetId) && <Check size={16} />}
                          </span>
                        )}
                        <span
                          className={`absolute top-2 left-2 z-10 px-2 py-0.5 rounded-md border text-[10.5px] font-semibold backdrop-blur-sm ${typeMeta.badgeClass}`}
                        >
                          {typeMeta.label}
                        </span>

                        {/* Top-Right Sheet Count Badge */}
                        <span className="absolute top-2 right-2 z-10 px-2 py-0.5 rounded-md bg-[#0B0E14]/85 border border-[#2C3548] text-[#D8E1F0] font-mono-num text-[10.5px] font-semibold">
                          {ref.imageCount} 张
                        </span>

                        {!selection && (
                          <div className="absolute bottom-2 right-2 z-10 flex items-center gap-1">
                            <button
                              type="button"
                              data-testid={`reference-copy-ref-${ref.assetId}`}
                              onClick={(e) => {
                                e.stopPropagation();
                                void handleCopyRefSet(ref);
                              }}
                              title={`复制 AI 引用路径：${formatReferenceSetRef(ref)}`}
                              aria-label={`复制 ${ref.title} AI 引用`}
                              className={`h-6.5 px-2 rounded-md border text-[11px] flex items-center gap-1 transition cursor-pointer ${
                                copiedKey === `set:${ref.assetId}`
                                  ? 'opacity-100 bg-emerald-500/25 border-emerald-400/60 text-emerald-200'
                                  : 'opacity-0 group-hover:opacity-100 focus:opacity-100 bg-[#121722]/90 hover:bg-[#24334F] border-[#344058] text-[#DCE4F5] hover:text-white'
                              }`}
                            >
                              {copiedKey === `set:${ref.assetId}` ? (
                                <>
                                  <Check className="w-3 h-3" />
                                  <span>已复制</span>
                                </>
                              ) : (
                                <>
                                  <Copy className="w-3 h-3" />
                                  <span>复制引用</span>
                                </>
                              )}
                            </button>
                            <button
                              type="button"
                              disabled={isAppending}
                              onClick={(e) => {
                                e.stopPropagation();
                                handleTriggerQuickAppend(ref.assetId);
                              }}
                              title="快速追加图片到此参考图集"
                              className="h-6.5 px-2 rounded-md bg-[#121722]/90 hover:bg-[#4F8CFF] border border-[#344058] hover:border-[#4F8CFF] text-[11px] text-[#DCE4F5] hover:text-white flex items-center gap-1 opacity-0 group-hover:opacity-100 focus:opacity-100 transition cursor-pointer"
                            >
                              {isAppending ? (
                                <Loader2 className="w-3 h-3 animate-spin" />
                              ) : (
                                <ImagePlus className="w-3 h-3" />
                              )}
                              <span>追加</span>
                            </button>
                          </div>
                        )}
                      </div>

                      {/* Card Info */}
                      <div className="p-3 flex-1 flex flex-col gap-1.5">
                        <div className="flex items-start justify-between gap-2">
                          <h3 className="text-[13px] font-semibold text-[#F0F3F9] leading-snug line-clamp-1">
                            {ref.title}
                          </h3>
                          {ref.activeVersionLabel && (
                            <span className="font-mono-num text-[10px] px-1.5 py-0.5 rounded bg-[#0F1218] border border-[#273042] text-[#8FA2C4] shrink-0">
                              {ref.activeVersionLabel}
                            </span>
                          )}
                        </div>

                        <div className="flex items-center justify-between gap-2 text-[11px] text-[#8E98AC]">
                          <span className="flex items-center gap-1 truncate">
                            <UserRound className="w-3 h-3 text-[#6F82A6] shrink-0" />
                            <span className="truncate">{ref.characterName || '未指定角色'}</span>
                          </span>
                          <span className="font-mono-num text-[10.5px] text-[#758096] shrink-0">
                            {formatBytes(ref.totalBytes)}
                          </span>
                        </div>

                        {(ref.tags.length > 0 || catBadges.length > 0) && (
                          <div className="flex flex-wrap items-center gap-1 pt-1">
                            {catBadges.slice(0, 2).map((cat) => (
                              <span
                                key={cat.id}
                                className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded bg-[#10141C] border border-[#262F40] text-[10px] text-[#C5D0E4]"
                              >
                                <span
                                  className="w-1.5 h-1.5 rounded-full"
                                  style={{ backgroundColor: cat.color || '#38bdf8' }}
                                />
                                <span>{cat.name}</span>
                              </span>
                            ))}
                            {ref.tags.slice(0, 3).map((tag) => (
                              <span
                                key={tag}
                                className="px-1.5 py-0.5 rounded bg-[#1C2230] text-[#98A6C0] text-[10px]"
                              >
                                #{tag}
                              </span>
                            ))}
                            {ref.tags.length > 3 && (
                              <span className="text-[10px] text-[#6E788E]">
                                +{ref.tags.length - 3}
                              </span>
                            )}
                          </div>
                        )}

                        <div className="mt-auto pt-1.5 border-t border-[#1E2431] flex items-center justify-between text-[10.5px] text-[#6E788E]">
                          <span className="truncate">{ref.notes}</span>
                          <span className="shrink-0 ml-2">{formatRelativeTime(ref.updatedAt)}</span>
                        </div>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        </div>
      </div>

      {batch && (
        <BatchOrganizer
          selected={batch}
          index={index}
          onSave={onUpdateReference}
          onClose={() => setBatch(null)}
          onComplete={(failed) => {
            setBatch(null);
            setSelection(failed.length ? failed : null);
            setNotice(
              failed.length
                ? failed.length + ' 组保存失败，已保留勾选，可重试'
                : '已整理 ' + batch.length + ' 个图集',
            );
          }}
        />
      )}

      {/* Create / Upload Reference Modal */}
      {createOpen && (
        <div
          className="fixed inset-0 z-50 bg-black/70 backdrop-blur-sm flex items-center justify-center p-4"
          onClick={() => !creating && setCreateOpen(false)}
        >
          <div
            role="dialog"
            aria-modal="true"
            aria-label="新建参考图集"
            data-testid="create-reference-modal"
            onClick={(e) => e.stopPropagation()}
            className="w-full max-w-2xl max-h-[90vh] rounded-2xl bg-[#151922] border border-[#2B3345] shadow-2xl flex flex-col overflow-hidden"
          >
            <div className="px-5 py-3.5 border-b border-[#232A38] flex items-center justify-between">
              <div className="flex items-center gap-2">
                <Upload className="w-4 h-4 text-[#5E9BFF]" />
                <h2 className="text-[14.5px] font-semibold text-[#F1F4FA]">新建 / 上传参考图集</h2>
              </div>
              <button
                type="button"
                disabled={creating}
                onClick={() => setCreateOpen(false)}
                aria-label="关闭新建参考图弹窗"
                className="p-1 rounded-lg text-[#8A94A8] hover:text-white hover:bg-[#222938] cursor-pointer"
              >
                <X className="w-4 h-4" />
              </button>
            </div>

            <form onSubmit={handleCreateSubmit} className="flex-1 overflow-y-auto p-5 space-y-4">
              {/* Drag & Drop Multi-File Zone */}
              <div
                onDragOver={(e) => {
                  e.preventDefault();
                  setDragOver(true);
                }}
                onDragLeave={() => setDragOver(false)}
                onDrop={(e) => {
                  e.preventDefault();
                  setDragOver(false);
                  if (e.dataTransfer.files?.length) {
                    addStagedFiles(e.dataTransfer.files);
                  }
                }}
                className={`rounded-xl border-2 border-dashed p-4 text-center transition ${
                  dragOver
                    ? 'border-[#4F8CFF] bg-[#4F8CFF]/10'
                    : 'border-[#2B3447] bg-[#0F1218] hover:border-[#3D4B66]'
                }`}
              >
                <input
                  ref={createFileInputRef}
                  type="file"
                  multiple
                  accept={IMAGE_ACCEPT}
                  aria-label="选择参考图片文件"
                  className="hidden"
                  onChange={(e) => {
                    if (e.target.files?.length) addStagedFiles(e.target.files);
                    e.target.value = '';
                  }}
                />
                <ImagePlus className="w-6 h-6 text-[#5E9BFF] mx-auto mb-1.5" />
                <div className="text-[12.5px] text-[#DFE6F4] font-medium">
                  拖拽 PNG / JPG / WebP / BMP 参考图到此处，或
                  <button
                    type="button"
                    onClick={() => createFileInputRef.current?.click()}
                    className="ml-1 text-[#68A2FF] hover:underline cursor-pointer"
                  >
                    选择多张图片
                  </button>
                </div>
                <div className="text-[11px] text-[#778298] mt-1">
                  支持一次选择正/侧/背多张图；相同内容自动通过 BLAKE3 去重
                </div>

                {stagedFiles.length > 0 && (
                  <div className="mt-3 grid grid-cols-3 sm:grid-cols-4 gap-2 text-left">
                    {stagedFiles.map((item, idx) => (
                      <div
                        key={`${item.file.name}-${idx}`}
                        className="relative rounded-lg bg-[#151A24] border border-[#283142] p-1.5 flex flex-col gap-1"
                      >
                        <div className="aspect-[4/3] rounded bg-[#0B0E14] overflow-hidden flex items-center justify-center">
                          {item.previewUrl ? (
                            <img
                              src={item.previewUrl}
                              alt={item.file.name}
                              className="w-full h-full object-contain"
                            />
                          ) : (
                            <ImageIcon className="w-5 h-5 text-[#667085]" />
                          )}
                        </div>
                        <span className="text-[10.5px] text-[#CBD4E6] truncate">
                          {item.file.name}
                        </span>
                        <button
                          type="button"
                          onClick={() => removeStagedFile(idx)}
                          aria-label={`移除待上传图片 ${item.file.name}`}
                          className="absolute top-1 right-1 p-0.5 rounded bg-black/75 text-[#CBD4E6] hover:text-rose-300 cursor-pointer"
                        >
                          <X className="w-3 h-3" />
                        </button>
                      </div>
                    ))}
                  </div>
                )}
              </div>

              {/* Metadata Fields */}
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                <label className="block space-y-1">
                  <span className="text-[11.5px] font-medium text-[#B8C2D6]">
                    图集标题 <span className="text-rose-400">*</span>
                  </span>
                  <input
                    type="text"
                    required
                    value={newTitle}
                    onChange={(e) => setNewTitle(e.target.value)}
                    placeholder="例如：安克雷奇 · 睡衣三视图"
                    aria-label="图集标题"
                    className="w-full h-8.5 px-3 rounded-lg bg-[#0E1117] border border-[#283042] text-[12.5px] text-white focus:outline-none focus:border-[#4F8CFF]"
                  />
                </label>

                <label className="block space-y-1">
                  <span className="text-[11.5px] font-medium text-[#B8C2D6]">关联角色</span>
                  <input
                    type="text"
                    list="ref-character-suggestions"
                    value={newCharacter}
                    onChange={(e) => setNewCharacter(e.target.value)}
                    placeholder="输入或选择角色名（如 安克雷奇）"
                    aria-label="关联角色"
                    className="w-full h-8.5 px-3 rounded-lg bg-[#0E1117] border border-[#283042] text-[12.5px] text-white focus:outline-none focus:border-[#4F8CFF]"
                  />
                </label>
              </div>

              {/* Reference Type Selector */}
              <div className="space-y-1.5">
                <span className="text-[11.5px] font-medium text-[#B8C2D6]">参考类型</span>
                <div className="flex flex-wrap gap-1.5">
                  {REFERENCE_TYPE_OPTIONS.map((opt) => (
                    <button
                      key={opt.key}
                      type="button"
                      onClick={() => setNewRefType(opt.key)}
                      className={`px-2.5 py-1 rounded-lg border text-[11.5px] font-medium transition cursor-pointer ${
                        newRefType === opt.key
                          ? opt.badgeClass
                          : 'bg-[#0F1218] border-[#262E3E] text-[#8E98AC] hover:text-white'
                      }`}
                    >
                      {opt.label}
                    </button>
                  ))}
                </div>
              </div>

              <label className="block space-y-1">
                <span className="text-[11.5px] font-medium text-[#B8C2D6]">标签（逗号分隔）</span>
                <input
                  type="text"
                  value={newTagsRaw}
                  onChange={(e) => setNewTagsRaw(e.target.value)}
                  placeholder="三视图, 睡衣, 比例基准, 发型细节"
                  aria-label="参考图标签"
                  className="w-full h-8.5 px-3 rounded-lg bg-[#0E1117] border border-[#283042] text-[12.5px] text-white focus:outline-none focus:border-[#4F8CFF]"
                />
              </label>

              <label className="block space-y-1">
                <span className="text-[11.5px] font-medium text-[#B8C2D6]">备注说明</span>
                <textarea
                  rows={2}
                  value={newNotes}
                  onChange={(e) => setNewNotes(e.target.value)}
                  placeholder="记录头身比、布料材质要点、发型分束说明等..."
                  aria-label="参考图备注"
                  className="w-full p-2.5 rounded-lg bg-[#0E1117] border border-[#283042] text-[12px] text-white focus:outline-none focus:border-[#4F8CFF] resize-none"
                />
              </label>

              {/* Custom Group Checkboxes */}
              {categories.length > 0 && (
                <div className="space-y-1.5">
                  <span className="text-[11.5px] font-medium text-[#B8C2D6]">归入自定义分组</span>
                  <div className="flex flex-wrap gap-1.5">
                    {index.tree.map((cat) => {
                      const checked = newCategoryIds.includes(cat.id);
                      return (
                        <button
                          key={cat.id}
                          type="button"
                          onClick={() =>
                            setNewCategoryIds((prev) =>
                              prev.includes(cat.id)
                                ? prev.filter((id) => id !== cat.id)
                                : [...prev, cat.id],
                            )
                          }
                          className={`px-2.5 py-1 rounded-lg border text-[11.5px] flex items-center gap-1.5 transition cursor-pointer ${
                            checked
                              ? 'bg-[#212D44] border-[#4F8CFF]/55 text-[#A5C6FF]'
                              : 'bg-[#0F1218] border-[#262E3E] text-[#8E98AC] hover:text-white'
                          }`}
                        >
                          <span
                            className="w-2 h-2 rounded-full"
                            style={{ backgroundColor: cat.color || '#38bdf8' }}
                          />
                          <span>{cat.label}</span>
                          {checked && <Check className="w-3 h-3" />}
                        </button>
                      );
                    })}
                  </div>
                </div>
              )}

              {/* Upload Progress */}
              {uploadProgress && creating && (
                <div className="rounded-lg bg-[#101622] border border-[#2B3D5E] p-2.5 space-y-1.5">
                  <div className="flex items-center justify-between text-[11.5px] text-[#A8C8FF]">
                    <span className="flex items-center gap-1.5">
                      <Loader2 className="w-3.5 h-3.5 animate-spin" />
                      <span>
                        正在上传图片 ({uploadProgress.current}/{uploadProgress.total})...
                      </span>
                    </span>
                    <span className="font-mono-num">
                      {Math.round(
                        (uploadProgress.current / Math.max(1, uploadProgress.total)) * 100,
                      )}
                      %
                    </span>
                  </div>
                  <div className="h-1.5 rounded-full bg-[#1C2538] overflow-hidden">
                    <div
                      className="h-full bg-[#4F8CFF] transition-all duration-200"
                      style={{
                        width: `${Math.max(
                          8,
                          Math.round(
                            (uploadProgress.current / Math.max(1, uploadProgress.total)) * 100,
                          ),
                        )}%`,
                      }}
                    />
                  </div>
                </div>
              )}

              <div className="pt-2 border-t border-[#222836] flex items-center justify-end gap-2">
                <button
                  type="button"
                  disabled={creating}
                  onClick={() => setCreateOpen(false)}
                  className="h-8.5 px-3.5 rounded-lg bg-[#1D2330] hover:bg-[#272F40] text-[#CBD4E6] text-[12px] font-medium cursor-pointer"
                >
                  取消
                </button>
                <button
                  type="submit"
                  disabled={creating || !newTitle.trim()}
                  className="h-8.5 px-4 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-50 text-white text-[12px] font-semibold flex items-center gap-1.5 cursor-pointer"
                >
                  {creating ? (
                    <Loader2 className="w-3.5 h-3.5 animate-spin" />
                  ) : (
                    <Upload className="w-3.5 h-3.5" />
                  )}
                  <span>
                    {stagedFiles.length > 0
                      ? `创建并上传 ${stagedFiles.length} 张`
                      : '创建参考图集'}
                  </span>
                </button>
              </div>
            </form>
          </div>
        </div>
      )}

      {/* High-Res Reference Sheet Lightbox & Symmetry Inspector */}
      {activeSet && (
        <div
          role="dialog"
          aria-modal="true"
          aria-label={`参考图检视器：${activeSet.title}`}
          data-testid="reference-lightbox"
          className="fixed inset-0 z-50 bg-[#07090D]/95 backdrop-blur-md flex flex-col overflow-hidden"
        >
          {/* Hidden Lightbox Append Input */}
          <input
            ref={lightboxAppendInputRef}
            type="file"
            multiple
            accept={IMAGE_ACCEPT}
            className="hidden"
            aria-label="在检视器中追加参考图片"
            onChange={(e) => {
              void handleAppendFiles(activeSet.assetId, e.target.files);
              e.target.value = '';
            }}
          />

          {/* Lightbox Top Controls */}
          <div className="shrink-0 px-3 py-2 bg-[#12161F] border-b border-[#232A38] flex flex-wrap items-center justify-between gap-2 select-none">
            <div className="flex items-center gap-2.5 min-w-0">
              <span
                className={`px-2 py-0.5 rounded-md border text-[11px] font-semibold shrink-0 ${referenceTypeMeta(activeSet.refType).badgeClass}`}
              >
                {referenceTypeMeta(activeSet.refType).label}
              </span>
              <h2 className="text-[14px] font-semibold text-[#F1F4FA] truncate">
                {activeSet.title}
              </h2>
              {activeSet.characterName && (
                <span className="hidden md:inline-flex items-center gap-1 px-2 py-0.5 rounded bg-[#1B2230] text-[11px] text-[#A8B6CE] shrink-0">
                  <UserRound className="w-3 h-3" />
                  {activeSet.characterName}
                </span>
              )}
              {primaryImage && (
                <span className="hidden xl:inline font-mono-num text-[11px] text-[#7D89A0] shrink-0">
                  {activeImageIdx + 1} / {activeSet.images.length}
                  {primaryImage.width && primaryImage.height
                    ? ` · ${primaryImage.width}×${primaryImage.height}`
                    : ''}
                  {` · ${formatBytes(primaryImage.rawSize)}`}
                </span>
              )}
            </div>

            {/* Artist Inspection Controls: Zoom 50-300%, Horizontal Mirror Flip, Dual-Sheet Compare */}
            <div className="flex max-w-full flex-wrap items-center gap-1.5">
              {/* Zoom Step & Reset Controls (25%-600% + Wheel/Drag Pan #224) */}
              <div className="flex items-center bg-[#0D1016] border border-[#272F40] rounded-lg p-0.5">
                <button
                  type="button"
                  onClick={() => stepToolbarZoom(-0.25)}
                  disabled={primaryView.zoom <= MIN_ZOOM + 1e-4}
                  aria-label="缩小参考图"
                  title="缩小 (-25%，支持滚轮平滑缩放至 25%)"
                  className="p-1.5 rounded text-[#A6B1C6] hover:text-white disabled:opacity-35 cursor-pointer"
                >
                  <ZoomOut className="w-3.5 h-3.5" />
                </button>
                <button
                  type="button"
                  onClick={resetLightboxView}
                  title="点击复位为 100% 居中（也可双击画面或按 0）"
                  className="px-2 text-[11.5px] font-mono-num text-[#DCE4F5] hover:text-white cursor-pointer"
                >
                  {primaryZoomPct}%
                </button>
                <button
                  type="button"
                  onClick={() => stepToolbarZoom(0.25)}
                  disabled={primaryView.zoom >= MAX_ZOOM - 1e-4}
                  aria-label="放大参考图"
                  title="放大 (+25%，支持滚轮平滑缩放至 600%)"
                  className="p-1.5 rounded text-[#A6B1C6] hover:text-white disabled:opacity-35 cursor-pointer"
                >
                  <ZoomIn className="w-3.5 h-3.5" />
                </button>
                <button
                  type="button"
                  onClick={resetLightboxView}
                  disabled={!isViewTransformed}
                  aria-label="复位缩放与位置"
                  title="复位缩放与拖拽位置（快捷键 0 / 双击画面）"
                  className="px-1.5 py-1 rounded text-[11px] text-[#A6B1C6] hover:text-white disabled:opacity-35 flex items-center gap-1 cursor-pointer"
                >
                  <RotateCcw className="w-3 h-3" />
                  <span className="hidden xl:inline">复位</span>
                </button>
              </div>

              {/* Horizontal Mirror Flip (Symmetry Check) */}
              <button
                type="button"
                aria-pressed={flippedH}
                onClick={() => setFlippedH((v) => !v)}
                title="水平镜像翻转（检查角色三视图与五官左右对称）"
                className={`h-8 px-2.5 rounded-lg border text-[11.5px] font-medium flex items-center gap-1.5 transition cursor-pointer ${
                  flippedH
                    ? 'bg-sky-500/20 border-sky-400/50 text-sky-200'
                    : 'bg-[#181E2B] border-[#2A3346] text-[#B8C2D6] hover:text-white'
                }`}
              >
                <FlipHorizontal2 className="w-3.5 h-3.5" />
                <span>水平镜像</span>
              </button>

              {/* Dual-Sheet Compare (e.g. Front + Side/Back 3-View) */}
              <button
                type="button"
                aria-pressed={dualCompare}
                disabled={activeSet.images.length < 2}
                onClick={() => setDualCompare((v) => !v)}
                title={
                  activeSet.images.length < 2
                    ? '该图集需至少 2 张图片才可开启双图对照'
                    : '双图并排对照（如正面 + 侧面/背面三视图对照）'
                }
                className={`h-8 px-2.5 rounded-lg border text-[11.5px] font-medium flex items-center gap-1.5 transition cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed ${
                  dualCompare
                    ? 'bg-violet-500/22 border-violet-400/55 text-violet-200'
                    : 'bg-[#181E2B] border-[#2A3346] text-[#B8C2D6] hover:text-white'
                }`}
              >
                <Columns2 className="w-3.5 h-3.5" />
                <span>双图对照</span>
              </button>

              {/* Prominent Copy AI Image Reference Button (#221) */}
              <button
                type="button"
                data-testid="lightbox-copy-image-ref"
                onClick={() => void handleCopyRefImage(activeSet, primaryImage, 'toolbar')}
                title={`复制 AI 引用路径：${
                  primaryImage
                    ? formatReferenceImageRef(activeSet, primaryImage)
                    : formatReferenceSetRef(activeSet)
                }`}
                className={`h-8 px-2.5 rounded-lg border text-[11.5px] font-medium flex items-center gap-1.5 transition cursor-pointer ${
                  copiedKey ===
                  (primaryImage
                    ? `img:${primaryImage.fileId}:toolbar`
                    : `set:${activeSet.assetId}:toolbar`)
                    ? 'bg-emerald-500/22 border-emerald-400/55 text-emerald-200'
                    : 'bg-[#1A263C] hover:bg-[#243656] border-[#35507D] text-[#A8CAFF] hover:text-white'
                }`}
              >
                {copiedKey ===
                (primaryImage
                  ? `img:${primaryImage.fileId}:toolbar`
                  : `set:${activeSet.assetId}:toolbar`) ? (
                  <>
                    <Check className="w-3.5 h-3.5" />
                    <span>已复制</span>
                  </>
                ) : (
                  <>
                    <Copy className="w-3.5 h-3.5" />
                    <span>{primaryImage ? '复制图片引用' : '复制图集引用'}</span>
                  </>
                )}
              </button>

              {primaryImage && (
                <a
                  href={primaryImage.url}
                  download={primaryImage.fileName}
                  className="h-8 px-2.5 rounded-lg bg-[#181E2B] hover:bg-[#232B3D] border border-[#2A3346] text-[11.5px] text-[#C6D0E4] flex items-center gap-1.5 transition"
                  title="下载当前原图"
                >
                  <Download className="w-3.5 h-3.5" />
                  <span className="hidden lg:inline">原图</span>
                </a>
              )}

              {primaryImage && (
                <button
                  type="button"
                  className="ref-action ref-delete"
                  title="移除当前图片"
                  aria-label="移除当前图片"
                  onClick={() =>
                    setDeleteTarget({
                      kind: 'image',
                      assetId: activeSet.assetId,
                      fileId: primaryImage.fileId,
                      name: primaryImage.fileName,
                    })
                  }
                >
                  <Trash2 size={15} />
                  <span className="hidden sm:inline">移除图片</span>
                </button>
              )}
              {onDeleteReference && (
                <button
                  type="button"
                  className="ref-action ref-delete"
                  title="删除图集"
                  aria-label="删除图集"
                  onClick={() => setDeleteTarget({ kind: 'sets', sets: [activeSet] })}
                >
                  <Trash2 size={15} />
                  <span className="hidden sm:inline">删除图集</span>
                </button>
              )}
              <button
                type="button"
                onClick={() => setShowInspector((v) => !v)}
                title={showInspector ? '收起信息编辑栏' : '展开信息编辑栏'}
                className="h-8 px-2.5 rounded-lg bg-[#181E2B] hover:bg-[#232B3D] border border-[#2A3346] text-[11.5px] text-[#C6D0E4] flex items-center gap-1 transition cursor-pointer"
              >
                {showInspector ? (
                  <PanelRightClose className="w-3.5 h-3.5" />
                ) : (
                  <PanelRightOpen className="w-3.5 h-3.5" />
                )}
                <span className="hidden sm:inline">{showInspector ? '收起信息' : '信息栏'}</span>
              </button>

              <button
                type="button"
                onClick={() => setActiveSetId(null)}
                aria-label="关闭参考图检视器"
                className="h-8 w-8 rounded-lg bg-[#1E2432] hover:bg-rose-500/25 hover:text-rose-200 text-[#B8C2D6] flex items-center justify-center transition cursor-pointer"
              >
                <X className="w-4 h-4" />
              </button>
            </div>
          </div>

          {/* Lightbox Body: Image Stage + Collapsible Metadata Sidebar */}
          <div className="flex-1 min-h-0 flex overflow-hidden">
            {/* Left Canvas + Filmstrip */}
            <div className="flex-1 min-w-0 flex flex-col overflow-hidden">
              <div className="flex-1 min-h-0 relative overflow-hidden flex items-center justify-center bg-[#090C11]">
                {/* Mirror active badge */}
                {flippedH && (
                  <div
                    data-testid="reference-mirror-indicator"
                    className="absolute top-3 left-3 z-20 px-2.5 py-1 rounded-md bg-sky-500/20 border border-sky-400/50 text-sky-200 text-[11px] font-semibold flex items-center gap-1.5 backdrop-blur-sm pointer-events-none"
                  >
                    <FlipHorizontal2 className="w-3.5 h-3.5" />
                    <span>已启用水平镜像</span>
                  </div>
                )}

                {activeSet.images.length === 0 ? (
                  <div className="text-center space-y-3 p-4">
                    <ImageIcon className="w-12 h-12 text-[#546078] mx-auto" />
                    <div className="text-[13.5px] text-[#A2AEC4]">该参考图集暂无图片</div>
                    <button
                      type="button"
                      onClick={() => lightboxAppendInputRef.current?.click()}
                      className="h-8.5 px-4 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] text-white text-[12px] font-semibold inline-flex items-center gap-1.5 cursor-pointer"
                    >
                      <ImagePlus className="w-3.5 h-3.5" />
                      <span>立即上传参考图</span>
                    </button>
                  </div>
                ) : dualCompare && primaryImage && secondaryImage ? (
                  <div
                    data-testid="reference-dual-compare-stage"
                    className="w-full h-full grid grid-cols-1 md:grid-cols-2 gap-3 p-3"
                  >
                    {[
                      {
                        label: '主图',
                        img: primaryImage,
                        isSecondary: false,
                        paneView: primaryView,
                        setPaneView: setPrimaryView,
                      },
                      {
                        label: '对照图',
                        img: secondaryImage,
                        isSecondary: true,
                        paneView: secondaryView,
                        setPaneView: setSecondaryView,
                      },
                    ].map((pane) => (
                      <div
                        key={pane.label}
                        className="rounded-xl bg-[#0D1118] border border-[#222938] flex flex-col overflow-hidden min-h-0"
                      >
                        <div className="px-3 py-1.5 border-b border-[#1E2534] flex items-center justify-between gap-2 text-[11px] text-[#9EABC2] shrink-0">
                          <span className="font-semibold text-[#D6E1F5] truncate">
                            {pane.label} · {pane.img.fileName}
                          </span>
                          <div className="flex items-center gap-1.5 shrink-0">
                            <span className="font-mono-num text-[10.5px] text-[#8E9BB4]">
                              {Math.round(pane.paneView.zoom * 100)}%
                            </span>
                            <button
                              type="button"
                              data-testid={`lightbox-dual-copy-${pane.isSecondary ? 'secondary' : 'primary'}`}
                              onClick={() =>
                                void handleCopyRefImage(
                                  activeSet,
                                  pane.img,
                                  pane.isSecondary ? 'dual-b' : 'dual-a',
                                )
                              }
                              title={`复制${pane.label} AI 引用：${formatReferenceImageRef(activeSet, pane.img)}`}
                              className={`h-6 px-2 rounded border text-[10.5px] font-medium flex items-center gap-1 transition cursor-pointer ${
                                copiedKey ===
                                `img:${pane.img.fileId}:${pane.isSecondary ? 'dual-b' : 'dual-a'}`
                                  ? 'bg-emerald-500/20 border-emerald-400/50 text-emerald-200'
                                  : 'bg-[#151B27] hover:bg-[#202B40] border-[#2B3549] text-[#A8C6FF] hover:text-white'
                              }`}
                            >
                              {copiedKey ===
                              `img:${pane.img.fileId}:${pane.isSecondary ? 'dual-b' : 'dual-a'}` ? (
                                <>
                                  <Check className="w-3 h-3" />
                                  <span>已复制</span>
                                </>
                              ) : (
                                <>
                                  <Copy className="w-3 h-3" />
                                  <span>复制引用</span>
                                </>
                              )}
                            </button>
                            {pane.isSecondary && activeSet.images.length > 2 && (
                              <select
                                value={compareImageIdx}
                                onChange={(e) => setCompareImageIdx(Number(e.target.value))}
                                aria-label="选择对照参考图"
                                className="bg-[#151B27] border border-[#2B3549] rounded px-1.5 py-0.5 text-[11px] text-white"
                              >
                                {activeSet.images.map((im, i) => (
                                  <option key={im.fileId} value={i}>
                                    图 {i + 1}: {im.fileName}
                                  </option>
                                ))}
                              </select>
                            )}
                          </div>
                        </div>
                        <ZoomPanImagePane
                          src={pane.img.url}
                          alt={pane.img.fileName}
                          flippedH={flippedH}
                          view={pane.paneView}
                          onChangeView={pane.setPaneView}
                          viewportTestId={
                            pane.isSecondary
                              ? 'reference-dual-viewport-secondary'
                              : 'reference-dual-viewport-primary'
                          }
                          imageTestId={
                            pane.isSecondary
                              ? 'reference-dual-image-secondary'
                              : 'reference-dual-image-primary'
                          }
                          showHint={!pane.isSecondary}
                        />
                      </div>
                    ))}
                  </div>
                ) : primaryImage ? (
                  <ZoomPanImagePane
                    src={primaryImage.url}
                    alt={primaryImage.fileName}
                    flippedH={flippedH}
                    view={primaryView}
                    onChangeView={setPrimaryView}
                    viewportTestId="reference-lightbox-viewport"
                    imageTestId="reference-lightbox-image"
                    showHint={true}
                  >
                    {activeSet.images.length > 1 && (
                      <button
                        type="button"
                        onClick={() =>
                          setActiveImageIdx(
                            (i) => (i - 1 + activeSet.images.length) % activeSet.images.length,
                          )
                        }
                        aria-label="上一张参考图"
                        className="absolute left-3 top-1/2 -translate-y-1/2 z-20 w-9 h-9 rounded-full bg-[#141924]/85 hover:bg-[#232D42] border border-[#303B52] text-white flex items-center justify-center cursor-pointer transition"
                      >
                        <ChevronLeft className="w-5 h-5" />
                      </button>
                    )}

                    {activeSet.images.length > 1 && (
                      <button
                        type="button"
                        onClick={() => setActiveImageIdx((i) => (i + 1) % activeSet.images.length)}
                        aria-label="下一张参考图"
                        className="absolute right-3 top-1/2 -translate-y-1/2 z-20 w-9 h-9 rounded-full bg-[#141924]/85 hover:bg-[#232D42] border border-[#303B52] text-white flex items-center justify-center cursor-pointer transition"
                      >
                        <ChevronRight className="w-5 h-5" />
                      </button>
                    )}
                  </ZoomPanImagePane>
                ) : null}
              </div>

              {/* Bottom Filmstrip Thumbnails */}
              <div className="h-20 shrink-0 bg-[#10141C] border-t border-[#222937] px-3 py-2 flex items-center gap-2 overflow-x-auto select-none">
                {activeSet.images.map((img, idx) => {
                  const isPrimary = idx === activeImageIdx;
                  const isSecondary = dualCompare && idx === compareImageIdx;
                  return (
                    <button
                      key={img.fileId}
                      type="button"
                      onClick={() => setActiveImageIdx(idx)}
                      onContextMenu={(e) => {
                        if (dualCompare) {
                          e.preventDefault();
                          setCompareImageIdx(idx);
                        }
                      }}
                      title={`${img.fileName}${dualCompare ? '（左键设主图，右键设对照图）' : ''}`}
                      className={`relative h-14 w-20 shrink-0 rounded-lg overflow-hidden bg-[#0A0D13] border-2 transition cursor-pointer ${
                        isPrimary
                          ? 'border-[#4F8CFF] shadow-[0_0_12px_rgba(79,140,255,0.35)]'
                          : isSecondary
                            ? 'border-violet-400'
                            : 'border-[#252C3B] hover:border-[#495775]'
                      }`}
                    >
                      <img
                        src={img.url}
                        alt={img.fileName}
                        className="w-full h-full object-contain"
                      />
                      <span className="absolute bottom-0.5 right-0.5 px-1 rounded bg-black/75 text-[9.5px] font-mono-num text-[#DCE4F5]">
                        {idx + 1}
                      </span>
                      {dualCompare && isPrimary && (
                        <span className="absolute top-0.5 left-0.5 px-1 rounded bg-[#4F8CFF] text-[9px] font-bold text-white">
                          主
                        </span>
                      )}
                      {dualCompare && isSecondary && !isPrimary && (
                        <span className="absolute top-0.5 left-0.5 px-1 rounded bg-violet-500 text-[9px] font-bold text-white">
                          对
                        </span>
                      )}
                    </button>
                  );
                })}

                <button
                  type="button"
                  disabled={appendingAssetId === activeSet.assetId}
                  onClick={() => lightboxAppendInputRef.current?.click()}
                  className="h-14 px-3 shrink-0 rounded-lg border border-dashed border-[#344058] hover:border-[#4F8CFF] bg-[#141924] hover:bg-[#1A2233] text-[11.5px] text-[#A8B6CE] hover:text-white flex items-center gap-1.5 transition cursor-pointer"
                >
                  {appendingAssetId === activeSet.assetId ? (
                    <Loader2 className="w-3.5 h-3.5 animate-spin" />
                  ) : (
                    <ImagePlus className="w-3.5 h-3.5 text-[#5E9BFF]" />
                  )}
                  <span>追加图片</span>
                </button>
              </div>
            </div>

            {/* Right Collapsible Metadata & Inline Edit Panel */}
            {showInspector && (
              <aside className="w-80 shrink-0 bg-[#131720] border-l border-[#232A38] flex flex-col overflow-y-auto p-4 space-y-4">
                <form onSubmit={handleSaveMeta} className="space-y-3">
                  <div className="flex items-center justify-between">
                    <span className="text-[12px] font-semibold text-[#E8EEF8] flex items-center gap-1.5">
                      <Tag className="w-3.5 h-3.5 text-[#5E9BFF]" />
                      <span>图集信息编辑</span>
                    </span>
                    <span className="font-mono-num text-[10.5px] text-[#7D89A0]">
                      {activeSet.activeVersionLabel || 'v1.0'} · {activeSet.imageCount} 张
                    </span>
                  </div>

                  <label className="block space-y-1">
                    <span className="text-[11px] text-[#8E98AC]">标题</span>
                    <input
                      type="text"
                      value={editTitle}
                      onChange={(e) => setEditTitle(e.target.value)}
                      aria-label="编辑参考图标题"
                      className="w-full h-8 px-2.5 rounded-lg bg-[#0D1016] border border-[#262E3F] text-[12px] text-white focus:outline-none focus:border-[#4F8CFF]"
                    />
                  </label>

                  <label className="block space-y-1">
                    <span className="text-[11px] text-[#8E98AC]">关联角色</span>
                    <input
                      type="text"
                      list="ref-character-suggestions"
                      value={editCharacter}
                      onChange={(e) => setEditCharacter(e.target.value)}
                      placeholder="例如：安克雷奇"
                      aria-label="编辑关联角色"
                      className="w-full h-8 px-2.5 rounded-lg bg-[#0D1016] border border-[#262E3F] text-[12px] text-white focus:outline-none focus:border-[#4F8CFF]"
                    />
                  </label>

                  <label className="block space-y-1">
                    <span className="text-[11px] text-[#8E98AC]">参考类型</span>
                    <select
                      value={editRefType}
                      onChange={(e) => setEditRefType(e.target.value)}
                      aria-label="编辑参考类型"
                      className="w-full h-8 px-2.5 rounded-lg bg-[#0D1016] border border-[#262E3F] text-[12px] text-white focus:outline-none focus:border-[#4F8CFF]"
                    >
                      {REFERENCE_TYPE_OPTIONS.map((opt) => (
                        <option key={opt.key} value={opt.key} className="bg-[#14171D]">
                          {opt.label}
                        </option>
                      ))}
                    </select>
                  </label>

                  <label className="block space-y-1">
                    <span className="text-[11px] text-[#8E98AC]">标签（逗号分隔）</span>
                    <input
                      type="text"
                      value={editTagsRaw}
                      onChange={(e) => setEditTagsRaw(e.target.value)}
                      aria-label="编辑参考图标签"
                      className="w-full h-8 px-2.5 rounded-lg bg-[#0D1016] border border-[#262E3F] text-[12px] text-white focus:outline-none focus:border-[#4F8CFF]"
                    />
                  </label>

                  <label className="block space-y-1">
                    <span className="text-[11px] text-[#8E98AC]">备注说明</span>
                    <textarea
                      rows={3}
                      value={editNotes}
                      onChange={(e) => setEditNotes(e.target.value)}
                      aria-label="编辑参考图备注"
                      className="w-full p-2 rounded-lg bg-[#0D1016] border border-[#262E3F] text-[11.5px] text-white focus:outline-none focus:border-[#4F8CFF] resize-none"
                    />
                  </label>

                  {categories.length > 0 && (
                    <div className="space-y-1.5">
                      <span className="text-[11px] text-[#8E98AC]">自定义分组</span>
                      <div className="flex flex-wrap gap-1">
                        {index.tree.map((cat) => {
                          const checked = editCategoryIds.includes(cat.id);
                          return (
                            <button
                              key={cat.id}
                              type="button"
                              onClick={() =>
                                setEditCategoryIds((prev) =>
                                  prev.includes(cat.id)
                                    ? prev.filter((id) => id !== cat.id)
                                    : [...prev, cat.id],
                                )
                              }
                              className={`px-2 py-0.5 rounded border text-[11px] flex items-center gap-1 cursor-pointer transition ${
                                checked
                                  ? 'bg-[#212D44] border-[#4F8CFF]/50 text-[#A5C6FF]'
                                  : 'bg-[#0F1218] border-[#262E3E] text-[#8E98AC] hover:text-white'
                              }`}
                            >
                              <span
                                className="w-1.5 h-1.5 rounded-full"
                                style={{ backgroundColor: cat.color || '#38bdf8' }}
                              />
                              <span>{cat.label}</span>
                            </button>
                          );
                        })}
                      </div>
                    </div>
                  )}

                  <button
                    type="submit"
                    disabled={savingMeta}
                    className="w-full h-8.5 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-50 text-white text-[12px] font-semibold flex items-center justify-center gap-1.5 cursor-pointer transition"
                  >
                    {savingMeta ? (
                      <Loader2 className="w-3.5 h-3.5 animate-spin" />
                    ) : (
                      <Check className="w-3.5 h-3.5" />
                    )}
                    <span>保存图集信息</span>
                  </button>
                </form>

                {/* Active Image Details & Safe Delete */}
                {primaryImage && (
                  <div className="pt-3 border-t border-[#222937] space-y-2 text-[11.5px]">
                    <div className="font-semibold text-[#DCE4F5]">当前图片信息</div>
                    <div className="rounded-lg bg-[#0E1117] border border-[#222937] p-2.5 space-y-1 text-[#9BA6BC]">
                      <div className="truncate text-[#E5ECF8] font-medium">
                        {primaryImage.fileName}
                      </div>
                      <div className="flex items-center justify-between font-mono-num text-[11px]">
                        <span>
                          {primaryImage.width && primaryImage.height
                            ? `${primaryImage.width} × ${primaryImage.height}`
                            : primaryImage.format.toUpperCase()}
                        </span>
                        <span>{formatBytes(primaryImage.rawSize)}</span>
                      </div>
                      <div className="font-mono text-[10.5px] text-[#6F7B92]">
                        BLAKE3: {shortHash(primaryImage.blake3Hash, 12)}
                      </div>
                    </div>
                  </div>
                )}
              </aside>
            )}
          </div>
        </div>
      )}
      <ModalShell
        open={deleteTarget !== null}
        onClose={() => !deleting && setDeleteTarget(null)}
        title={deleteTarget?.kind === 'image' ? '移除当前图片' : '删除参考图集'}
        maxWidthClass="max-w-md"
      >
        {deleteTarget && (
          <div className="space-y-4 text-[13px] text-[#cad3e4]">
            {deleteTarget.kind === 'image' ? (
              <p>从当前版本移除「{deleteTarget.name}」，以前的版本仍可查看这张图。</p>
            ) : (
              <>
                <p>永久删除以下 {deleteTarget.sets.length} 个图集及其历史版本。此操作无法撤销。</p>
                <ul className="max-h-44 overflow-auto space-y-1.5 rounded-lg bg-[#0f131a] px-3 py-2">
                  {deleteTarget.sets.map((set) => (
                    <li key={set.assetId} className="flex justify-between gap-2">
                      <span>{set.title}</span>
                      <span className="shrink-0 text-[#92a2bb]">{set.imageCount} 张</span>
                    </li>
                  ))}
                </ul>
              </>
            )}
            <div className="flex justify-end gap-2">
              <button
                type="button"
                autoFocus
                className="ref-action"
                disabled={deleting}
                onClick={() => setDeleteTarget(null)}
              >
                取消
              </button>
              <button
                type="button"
                className="ref-action ref-delete-confirm"
                disabled={deleting}
                onClick={() => void confirmDelete()}
              >
                {deleting ? '处理中…' : deleteTarget.kind === 'image' ? '确认移除' : '永久删除'}
              </button>
            </div>
          </div>
        )}
      </ModalShell>
    </section>
  );
}
