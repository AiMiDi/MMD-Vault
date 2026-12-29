import { useMemo, useState } from 'react';
import {
  Check,
  ChevronDown,
  ChevronRight,
  Edit3,
  FolderKanban,
  HardDrive,
  Layers,
  Pin,
  Plus,
  Settings,
  Tag,
  Trash2,
  UserRound,
  X,
} from 'lucide-react';
import type {
  CategoryRecord,
  CharacterNode,
  CreateCategoryRequest,
  UpdateCategoryRequest,
  VariantSummary,
  VaultStats,
} from '../types/models';
import {
  assetKindLabel,
  CATEGORY_COLOR_PRESETS,
  formatBytes,
  formatDedupPercent,
  PRESET_ASSET_KINDS,
} from '../utils/format';

export type NavSelection =
  | { type: 'all' }
  | { type: 'character'; characterId: string }
  | { type: 'skin'; characterId: string; skinId: string }
  | { type: 'category'; categoryId: string }
  | { type: 'assetKind'; assetKind: string };

interface SidebarProps {
  characters: CharacterNode[];
  allCharacters?: CharacterNode[];
  scopeLabel?: string;
  treeHeading?: string;
  treeUnit?: string;
  stats: VaultStats;
  selection: NavSelection;
  onSelect: (sel: NavSelection) => void;
  onOpenSettings: () => void;
  categories?: CategoryRecord[];
  assetCategories?: Record<string, string[]>;
  assetKinds?: Record<string, string>;
  extraKindCounts?: Record<string, number>;
  onCreateCategory?: (req: CreateCategoryRequest) => Promise<void>;
  onUpdateCategory?: (categoryId: string, req: UpdateCategoryRequest) => Promise<void>;
  onDeleteCategory?: (categoryId: string) => Promise<void>;
  canPinLocalCache?: boolean;
  pinnedCharacters?: ReadonlySet<string>;
  onTogglePinCharacterCache?: (characterName: string) => void;
  onPinSkinToCache?: (characterName: string, skinName: string, variants: VariantSummary[]) => void;
}

export function Sidebar({
  characters,
  allCharacters,
  scopeLabel = '全部模型',
  treeHeading = '角色与皮肤目录',
  treeUnit = '角色',
  stats,
  selection,
  onSelect,
  onOpenSettings,
  categories = [],
  assetCategories = {},
  assetKinds = {},
  extraKindCounts = {},
  onCreateCategory,
  onUpdateCategory,
  onDeleteCategory,
  canPinLocalCache = false,
  pinnedCharacters,
  onTogglePinCharacterCache,
  onPinSkinToCache,
}: SidebarProps) {
  const [showTree, setShowTree] = useState(false);
  const [collapsedChars, setCollapsedChars] = useState<Record<string, boolean>>({});
  const [collapsedCats, setCollapsedCats] = useState<Record<string, boolean>>({});

  // Inline create / edit / delete category controls
  const [creatingCat, setCreatingCat] = useState(false);
  const [newCatName, setNewCatName] = useState('');
  const [newCatParentId, setNewCatParentId] = useState<string>('');
  const [newCatColor, setNewCatColor] = useState<string>(CATEGORY_COLOR_PRESETS[0]);
  const [catSaving, setCatSaving] = useState(false);

  const [editingCatId, setEditingCatId] = useState<string | null>(null);
  const [editCatName, setEditCatName] = useState('');
  const [editCatColor, setEditCatColor] = useState(CATEGORY_COLOR_PRESETS[0]);

  const [confirmDeleteCatId, setConfirmDeleteCatId] = useState<string | null>(null);

  const totalVariantCount = useMemo(
    () =>
      characters.reduce(
        (sum, ch) => sum + ch.skins.reduce((s, sk) => s + sk.variants.length, 0),
        0,
      ),
    [characters],
  );

  const globalCharacters = allCharacters ?? characters;

  // Collect preset + custom asset kinds with live vault-wide counts
  const kindPills = useMemo(() => {
    const counts = new Map<string, number>();
    const allVariants = globalCharacters.flatMap((c) => c.skins.flatMap((s) => s.variants));
    for (const v of allVariants) {
      const k = assetKinds[v.assetId ?? v.id] ?? assetKinds[v.id] ?? v.assetKind ?? 'model';
      counts.set(k, (counts.get(k) ?? 0) + 1);
    }
    for (const [k, extra] of Object.entries(extraKindCounts)) {
      if (extra > 0) {
        counts.set(k, Math.max(counts.get(k) ?? 0, extra));
      }
    }
    const keys = new Set<string>(PRESET_ASSET_KINDS.map((p) => p.key));
    for (const k of counts.keys()) keys.add(k);
    return Array.from(keys).map((key) => ({
      key,
      label: assetKindLabel(key),
      count: counts.get(key) ?? 0,
    }));
  }, [globalCharacters, assetKinds, extraKindCounts]);

  // Compute live asset count per category uniquely per variant (fallback to server assetCount)
  const categoryLiveCounts = useMemo(() => {
    const counts = new Map<string, number>();
    const allVariants = globalCharacters.flatMap((c) => c.skins.flatMap((s) => s.variants));
    const hasClientMap = Object.keys(assetCategories).length > 0;
    if (hasClientMap && allVariants.length > 0) {
      for (const v of allVariants) {
        const ids =
          assetCategories[v.assetId ?? v.id] ??
          assetCategories[v.id] ??
          v.categoryIds ??
          [];
        for (const cid of new Set(ids)) {
          counts.set(cid, (counts.get(cid) ?? 0) + 1);
        }
      }
    }
    for (const c of categories) {
      if (!hasClientMap) {
        counts.set(c.id, c.assetCount ?? 0);
      } else if (!counts.has(c.id)) {
        counts.set(c.id, 0);
      }
    }
    return counts;
  }, [globalCharacters, categories, assetCategories]);

  // Organize categories into parent -> children tree
  const childrenByParent = useMemo(() => {
    const map = new Map<string | null, CategoryRecord[]>();
    const existingIds = new Set(categories.map((c) => c.id));
    const sorted = [...categories].sort(
      (a, b) => a.sortOrder - b.sortOrder || a.name.localeCompare(b.name, 'zh-CN'),
    );
    for (const cat of sorted) {
      const parentKey = cat.parentId && existingIds.has(cat.parentId) ? cat.parentId : null;
      const bucket = map.get(parentKey) ?? [];
      bucket.push(cat);
      map.set(parentKey, bucket);
    }
    return map;
  }, [categories]);

  const toggleCharacter = (id: string, collapsed: boolean) => {
    setCollapsedChars((prev) => ({ ...prev, [id]: !collapsed }));
  };

  const toggleCategory = (id: string) => {
    setCollapsedCats((prev) => ({ ...prev, [id]: !prev[id] }));
  };

  const handleCreateCategorySubmit = async () => {
    const trimmed = newCatName.trim();
    if (!trimmed || !onCreateCategory) return;
    setCatSaving(true);
    try {
      await onCreateCategory({
        name: trimmed,
        parentId: newCatParentId || null,
        kind: 'custom',
        color: newCatColor,
        icon: 'folder',
      });
      setNewCatName('');
      setNewCatParentId('');
      setCreatingCat(false);
    } finally {
      setCatSaving(false);
    }
  };

  const handleEditCategorySubmit = async (catId: string) => {
    const trimmed = editCatName.trim();
    if (!trimmed || !onUpdateCategory) return;
    setCatSaving(true);
    try {
      await onUpdateCategory(catId, { name: trimmed, color: editCatColor });
      setEditingCatId(null);
    } finally {
      setCatSaving(false);
    }
  };

  const handleConfirmDelete = async (catId: string) => {
    if (!onDeleteCategory) return;
    setCatSaving(true);
    try {
      await onDeleteCategory(catId);
      setConfirmDeleteCatId(null);
      if (selection.type === 'category' && selection.categoryId === catId) {
        onSelect({ type: 'all' });
      }
    } finally {
      setCatSaving(false);
    }
  };

  const renderCategoryTree = (parentId: string | null, depth = 0) => {
    const nodes = childrenByParent.get(parentId) ?? [];
    if (nodes.length === 0) return null;

    return nodes.map((cat) => {
      const kids = childrenByParent.get(cat.id) ?? [];
      const isCollapsed = Boolean(collapsedCats[cat.id]);
      const isActive = selection.type === 'category' && selection.categoryId === cat.id;
      const isEditing = editingCatId === cat.id;
      const isConfirmingDelete = confirmDeleteCatId === cat.id;
      const count = categoryLiveCounts.get(cat.id) ?? 0;

      return (
        <div key={cat.id} className="space-y-0.5">
          {isEditing ? (
            <div
              className="p-2 rounded-lg bg-[#101319] border border-[#344A75] space-y-1.5"
              style={{ marginLeft: depth * 12 }}
            >
              <input
                type="text"
                value={editCatName}
                onChange={(e) => setEditCatName(e.target.value)}
                aria-label="编辑分组名称"
                className="w-full h-7 px-2 rounded bg-[#171C26] border border-[#2C3548] text-[11.5px] text-white focus:outline-none focus:border-[#4F8CFF]"
              />
              <div className="flex items-center justify-between gap-1">
                <div className="flex items-center gap-1">
                  {CATEGORY_COLOR_PRESETS.slice(0, 6).map((c) => (
                    <button
                      key={c}
                      type="button"
                      onClick={() => setEditCatColor(c)}
                      aria-label={`选择颜色 ${c}`}
                      className={`w-3.5 h-3.5 rounded-full cursor-pointer ${
                        editCatColor === c ? 'ring-2 ring-white ring-offset-1 ring-offset-[#101319]' : ''
                      }`}
                      style={{ backgroundColor: c }}
                    />
                  ))}
                </div>
                <div className="flex items-center gap-1">
                  <button
                    type="button"
                    disabled={catSaving || !editCatName.trim()}
                    onClick={() => void handleEditCategorySubmit(cat.id)}
                    aria-label="保存分组编辑"
                    className="p-1 rounded bg-[#4F8CFF] hover:bg-[#6299FF] text-white cursor-pointer"
                  >
                    <Check className="w-3 h-3" />
                  </button>
                  <button
                    type="button"
                    onClick={() => setEditingCatId(null)}
                    aria-label="取消分组编辑"
                    className="p-1 rounded bg-[#1E2430] text-[#98A3B8] hover:text-white cursor-pointer"
                  >
                    <X className="w-3 h-3" />
                  </button>
                </div>
              </div>
            </div>
          ) : (
            <div
              className={`group flex items-center rounded-lg transition ${
                isActive
                  ? 'bg-[#212C40] text-[#9CC0FF] shadow-[inset_0_0_0_1px_rgba(79,140,255,0.35)]'
                  : 'text-[#C6CFE0] hover:bg-[#1A1F28]'
              }`}
              style={{ marginLeft: depth * 12 }}
            >
              {kids.length > 0 ? (
                <button
                  type="button"
                  onClick={() => toggleCategory(cat.id)}
                  aria-label={isCollapsed ? `展开分组 ${cat.name}` : `折叠分组 ${cat.name}`}
                  className="p-1 text-[#788296] hover:text-white cursor-pointer"
                >
                  {isCollapsed ? (
                    <ChevronRight className="w-3 h-3" />
                  ) : (
                    <ChevronDown className="w-3 h-3" />
                  )}
                </button>
              ) : (
                <span className="w-4 shrink-0" />
              )}

              <button
                type="button"
                onClick={() => onSelect({ type: 'category', categoryId: cat.id })}
                className="flex-1 flex items-center justify-between py-1.5 pr-1.5 text-left min-w-0 cursor-pointer"
              >
                <span className="flex items-center gap-1.5 min-w-0">
                  <span
                    className="w-2.5 h-2.5 rounded-full shrink-0"
                    style={{ backgroundColor: cat.color || '#38bdf8' }}
                  />
                  <span className="truncate text-[12px] font-medium">{cat.name}</span>
                </span>
                <span className="font-mono-num text-[10.5px] text-[#7D879A] ml-1.5 shrink-0">
                  {count}
                </span>
              </button>

              {(onUpdateCategory || onDeleteCategory) && (
                <div className="flex items-center pr-1 opacity-0 group-hover:opacity-100 focus-within:opacity-100 transition shrink-0">
                  {onUpdateCategory && (
                    <button
                      type="button"
                      onClick={(e) => {
                        e.stopPropagation();
                        setConfirmDeleteCatId(null);
                        setEditingCatId(cat.id);
                        setEditCatName(cat.name);
                        setEditCatColor(cat.color || CATEGORY_COLOR_PRESETS[0]);
                      }}
                      title={`重命名分组 ${cat.name}`}
                      aria-label={`编辑分组 ${cat.name}`}
                      className="p-1 rounded hover:bg-[#242C3C] text-[#8490A6] hover:text-white cursor-pointer"
                    >
                      <Edit3 className="w-3 h-3" />
                    </button>
                  )}
                  {onDeleteCategory && (
                    <button
                      type="button"
                      onClick={(e) => {
                        e.stopPropagation();
                        setEditingCatId(null);
                        setConfirmDeleteCatId(cat.id);
                      }}
                      title={`删除分组 ${cat.name}（仅移除分组，不删除模型）`}
                      aria-label={`删除分组 ${cat.name}`}
                      className="p-1 rounded hover:bg-rose-500/20 text-[#8490A6] hover:text-rose-300 cursor-pointer"
                    >
                      <Trash2 className="w-3 h-3" />
                    </button>
                  )}
                </div>
              )}
            </div>
          )}

          {isConfirmingDelete && (
            <div
              data-testid={`confirm-delete-cat-${cat.id}`}
              className="p-2 rounded-lg bg-rose-500/10 border border-rose-500/35 space-y-1.5 text-[11px]"
              style={{ marginLeft: depth * 12 }}
            >
              <div className="text-rose-200 leading-snug">
                确认删除分组「{cat.name}」？<strong>仅移除分组，不会删除任何模型或版本</strong>。
              </div>
              <div className="flex items-center justify-end gap-1.5">
                <button
                  type="button"
                  onClick={() => setConfirmDeleteCatId(null)}
                  className="px-2 py-0.5 rounded bg-[#1B202B] text-[#B8C2D6] hover:text-white cursor-pointer"
                >
                  取消
                </button>
                <button
                  type="button"
                  disabled={catSaving}
                  onClick={() => void handleConfirmDelete(cat.id)}
                  className="px-2 py-0.5 rounded bg-rose-600 hover:bg-rose-500 text-white font-semibold cursor-pointer"
                >
                  确认删除分组
                </button>
              </div>
            </div>
          )}

          {!isCollapsed && kids.length > 0 && renderCategoryTree(cat.id, depth + 1)}
        </div>
      );
    });
  };

  const storedPercent =
    stats.totalLogicalBytes > 0
      ? Math.min(100, Math.max(4, Math.round((stats.totalStoredBytes / stats.totalLogicalBytes) * 100)))
      : 0;

  return (
    <>
    <button type="button" className="mv-tree-switch" aria-expanded={showTree}
      onClick={() => setShowTree(!showTree)}>{showTree ? '收起目录' : '浏览目录'}</button>
    <aside data-open={showTree} className="mv-tree w-[244px] shrink-0 bg-[#14171D] border-r border-[#242934] flex flex-col select-none">
      {/* Top All Models Node */}
      <div className="p-2.5 border-b border-[#1E232D]">
        <button
          type="button"
          onClick={() => onSelect({ type: 'all' })}
          className={`w-full flex items-center justify-between px-2.5 py-2 rounded-lg text-[12.5px] font-medium transition cursor-pointer ${
            selection.type === 'all'
              ? 'bg-[#212C40] text-[#9CC0FF] shadow-[inset_0_0_0_1px_rgba(79,140,255,0.35)]'
              : 'text-[#D6DCE8] hover:bg-[#1B2029]'
          }`}
        >
          <span className="flex items-center gap-2 min-w-0">
            <Layers className="w-4 h-4 shrink-0 text-[#5E9BFF]" />
            <span className="truncate">{scopeLabel}</span>
          </span>
          <span className="font-mono-num text-[11px] px-1.5 py-0.5 rounded bg-[#0F1115]/80 text-[#96A0B4]">
            {totalVariantCount}
          </span>
        </button>
      </div>

      {/* Scrollable Navigation: Character->Skin Tree + Custom Groups & Types */}
      <div className="flex-1 overflow-y-auto px-2 py-2.5 space-y-3">
        {/* Character -> Skin Tree */}
        <div className="space-y-1">
          <div className="px-2 pb-1 text-[10.5px] font-semibold uppercase tracking-wider text-[#666F82] flex items-center justify-between">
            <span>{treeHeading}</span>
            <span className="font-mono-num text-[#7B8498]">{characters.length} {treeUnit}</span>
          </div>

          {characters.length === 0 ? (
            <div className="px-3 py-4 text-center text-[12px] text-[#6B7487]">
              暂无角色目录，点击上方「扫描工作区」自动导入模型结构
            </div>
          ) : (
            characters.map((ch) => {
              const isCollapsed = collapsedChars[ch.id] ?? ch.skins.length > 3;
              const charCount = ch.skins.reduce((acc, sk) => acc + sk.variants.length, 0);
              const isCharActive =
                selection.type === 'character' && selection.characterId === ch.id;

              return (
                <div key={ch.id} className="space-y-0.5">
                  <div
                    className={`group flex items-center rounded-lg transition ${
                      isCharActive
                        ? 'bg-[#212C40] text-[#9CC0FF] shadow-[inset_0_0_0_1px_rgba(79,140,255,0.35)]'
                        : 'text-[#DCE2EE] hover:bg-[#1A1F28]'
                    }`}
                  >
                    <button
                      type="button"
                      onClick={() => toggleCharacter(ch.id, isCollapsed)}
                      aria-label={isCollapsed ? `展开 ${ch.name}` : `折叠 ${ch.name}`}
                      className="p-1.5 text-[#788296] hover:text-white transition cursor-pointer"
                    >
                      {isCollapsed ? (
                        <ChevronRight className="w-3.5 h-3.5" />
                      ) : (
                        <ChevronDown className="w-3.5 h-3.5" />
                      )}
                    </button>
                    <button
                      type="button"
                      onClick={() => onSelect({ type: 'character', characterId: ch.id })}
                      className="flex-1 flex items-center justify-between py-1.5 pr-2.5 text-left min-w-0 cursor-pointer"
                    >
                      <span className="flex items-center gap-1.5 min-w-0">
                        <UserRound
                          className={`w-3.5 h-3.5 shrink-0 ${
                            isCharActive ? 'text-[#5E9BFF]' : 'text-[#8792A6]'
                          }`}
                        />
                        <span className="truncate font-medium text-[12.5px]">{ch.name}</span>
                      </span>
                      <span className="font-mono-num text-[11px] text-[#7D879A] ml-2">
                        {charCount}
                      </span>
                    </button>
                    {canPinLocalCache && onTogglePinCharacterCache && (() => {
                      const isPinned = Boolean(pinnedCharacters?.has(ch.name));
                      return (
                        <button
                          type="button"
                          data-testid={`sidebar-pin-char-${ch.name}`}
                          onClick={(e) => {
                            e.stopPropagation();
                            onTogglePinCharacterCache(ch.name);
                          }}
                          title={isPinned ? `取消「${ch.name}」本地缓存固定` : `将「${ch.name}」整个角色目录加入本地缓存`}
                          aria-label={isPinned ? `取消固定 ${ch.name}` : `缓存目录 ${ch.name}`}
                          aria-pressed={isPinned}
                          className={`mr-1 p-1 rounded-md transition cursor-pointer shrink-0 ${
                            isPinned
                              ? 'text-emerald-300 bg-emerald-500/15 hover:bg-emerald-500/25'
                              : 'text-[#738096] opacity-0 group-hover:opacity-100 focus:opacity-100 hover:text-[#9CC0FF] hover:bg-[#232C3E]'
                          }`}
                        >
                          <Pin className="w-3 h-3" />
                        </button>
                      );
                    })()}
                  </div>

                  {!isCollapsed && (
                    <div className="ml-3.5 pl-2.5 border-l border-[#242A36] space-y-0.5 py-0.5">
                      {ch.skins.map((skin) => {
                        const isSkinActive =
                          selection.type === 'skin' &&
                          selection.characterId === ch.id &&
                          selection.skinId === skin.id;
                        return (
                          <div
                            key={skin.id}
                            className={`group/skin flex items-center rounded-md transition ${
                              isSkinActive
                                ? 'bg-[#212C40] text-[#9CC0FF] font-medium shadow-[inset_0_0_0_1px_rgba(79,140,255,0.32)]'
                                : 'text-[#A2ACB9] hover:text-[#ECEEF2] hover:bg-[#1B2029]'
                            }`}
                          >
                            <button
                              type="button"
                              onClick={() =>
                                onSelect({
                                  type: 'skin',
                                  characterId: ch.id,
                                  skinId: skin.id,
                                })
                              }
                              className="flex-1 flex items-center justify-between px-2.5 py-1.5 text-[12px] text-left min-w-0 cursor-pointer"
                            >
                              <span className="flex items-center gap-2 min-w-0">
                                <FolderKanban
                                  className={`w-3.5 h-3.5 shrink-0 ${
                                    isSkinActive ? 'text-[#5E9BFF]' : 'text-[#677185]'
                                  }`}
                                />
                                <span className="truncate">{skin.name}</span>
                              </span>
                              <span className="font-mono-num text-[11px] text-[#737D91]">
                                {skin.variants.length}
                              </span>
                            </button>
                            {canPinLocalCache && onPinSkinToCache && skin.variants.length > 0 && (
                              <button
                                type="button"
                                onClick={(e) => {
                                  e.stopPropagation();
                                  onPinSkinToCache(ch.name, skin.name, skin.variants);
                                }}
                                title="将该目录模型加入本地缓存"
                                aria-label={`缓存目录 ${ch.name}/${skin.name}`}
                                className="mr-1 p-1 rounded opacity-0 group-hover/skin:opacity-100 focus:opacity-100 text-[#738096] hover:text-emerald-300 hover:bg-emerald-500/15 transition cursor-pointer shrink-0"
                              >
                                <Pin className="w-2.5 h-2.5" />
                              </button>
                            )}
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>
              );
            })
          )}
        </div>

        {/* Custom Groups & Asset Types Section (#109) */}
        <div className="pt-2.5 border-t border-[#1F2430] space-y-2">
          <div className="px-2 flex items-center justify-between">
            <span className="text-[10.5px] font-semibold uppercase tracking-wider text-[#666F82] flex items-center gap-1">
              <Tag className="w-3 h-3 text-[#7A8499]" />
              <span>自定义分组与类型</span>
            </span>
            {onCreateCategory && (
              <button
                type="button"
                onClick={() => {
                  setCreatingCat((v) => !v);
                  setEditingCatId(null);
                  setConfirmDeleteCatId(null);
                }}
                title="新建自定义库分组"
                className="px-1.5 py-0.5 rounded bg-[#1B2230] hover:bg-[#253046] border border-[#2D3850] text-[10.5px] font-medium text-[#9CC0FF] flex items-center gap-0.5 transition cursor-pointer"
              >
                <Plus className="w-3 h-3" />
                <span>新建分组</span>
              </button>
            )}
          </div>

          {/* Quick Asset-Type Filter Pills */}
          <div className="px-1.5 flex flex-wrap gap-1" aria-label="资产类型筛选">
            {kindPills.map((kp) => {
              const active = selection.type === 'assetKind' && selection.assetKind === kp.key;
              return (
                <button
                  key={kp.key}
                  type="button"
                  onClick={() =>
                    onSelect(
                      active ? { type: 'all' } : { type: 'assetKind', assetKind: kp.key },
                    )
                  }
                  className={`px-2 py-0.5 rounded-md border text-[10.5px] font-medium flex items-center gap-1 transition cursor-pointer ${
                    active
                      ? 'bg-[#253046] border-[#4F8CFF]/50 text-[#9CC0FF]'
                      : 'bg-[#101319] border-[#232937] text-[#96A1B6] hover:text-white hover:border-[#323B4E]'
                  }`}
                >
                  <span>{kp.label}</span>
                  {kp.count > 0 && (
                    <span className="font-mono-num text-[9.5px] opacity-75">{kp.count}</span>
                  )}
                </button>
              );
            })}
          </div>

          {/* Inline Create Group Form */}
          {creatingCat && onCreateCategory && (
            <div className="mx-1 p-2.5 rounded-xl bg-[#101319] border border-[#324A77] space-y-2">
              <div className="text-[11px] font-semibold text-[#C8D7F2]">新建自定义分组</div>
              <input
                type="text"
                value={newCatName}
                onChange={(e) => setNewCatName(e.target.value)}
                placeholder="分组名称（如：待精修、成品）"
                aria-label="新分组名称"
                className="w-full h-7.5 px-2 rounded-lg bg-[#171C26] border border-[#2C3548] text-[11.5px] text-white placeholder:text-[#667085] focus:outline-none focus:border-[#4F8CFF]"
              />
              <select
                value={newCatParentId}
                onChange={(e) => setNewCatParentId(e.target.value)}
                aria-label="父级分组"
                className="w-full h-7 px-2 rounded-lg bg-[#171C26] border border-[#2C3548] text-[11px] text-[#CBD3E1] focus:outline-none cursor-pointer"
              >
                <option value="" className="bg-[#171C26]">
                  顶级分组（无父级）
                </option>
                {categories.map((c) => (
                  <option key={c.id} value={c.id} className="bg-[#171C26]">
                    父级：{c.name}
                  </option>
                ))}
              </select>
              <div className="flex items-center gap-1.5 flex-wrap">
                {CATEGORY_COLOR_PRESETS.map((color) => (
                  <button
                    key={color}
                    type="button"
                    onClick={() => setNewCatColor(color)}
                    aria-label={`分组颜色 ${color}`}
                    className={`w-4 h-4 rounded-full cursor-pointer transition ${
                      newCatColor === color
                        ? 'ring-2 ring-white ring-offset-1 ring-offset-[#101319] scale-110'
                        : 'opacity-80 hover:opacity-100'
                    }`}
                    style={{ backgroundColor: color }}
                  />
                ))}
              </div>
              <div className="flex items-center justify-end gap-1.5 pt-0.5">
                <button
                  type="button"
                  onClick={() => {
                    setCreatingCat(false);
                    setNewCatName('');
                  }}
                  className="h-6.5 px-2.5 rounded bg-[#1B202C] text-[11px] text-[#A2ACC0] hover:text-white cursor-pointer"
                >
                  取消
                </button>
                <button
                  type="button"
                  disabled={catSaving || !newCatName.trim()}
                  onClick={() => void handleCreateCategorySubmit()}
                  className="h-6.5 px-2.5 rounded bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-40 text-[11px] font-semibold text-white cursor-pointer"
                >
                  创建
                </button>
              </div>
            </div>
          )}

          {/* Nested Custom Group Tree */}
          <div className="space-y-0.5">
            {categories.length === 0 ? (
              <div className="px-2.5 py-2 text-[11px] text-[#6E778B]">
                暂无自定义分组，可点击「+ 新建分组」按专题、进度或自定义类型整理模型库。
              </div>
            ) : (
              renderCategoryTree(null, 0)
            )}
          </div>
        </div>
      </div>

      {/* Bottom Vault Stats & Settings */}
      <div className="p-3 border-t border-[#222733] bg-[#11141A] space-y-2.5">
        <details className="space-y-1.5">
          <summary className="flex items-center justify-between text-[11px] text-[#8A94A6] cursor-pointer">
            <span className="flex items-center gap-1.5">
              <HardDrive className="w-3.5 h-3.5 text-[#5E9BFF]" />
              <span>去重仓库占用</span>
            </span>
            <span className="font-mono-num text-emerald-400">
              省 {formatDedupPercent(stats.dedupRatio)}
            </span>
          </summary>
          <div className="h-1.5 rounded-full bg-[#1F2430] overflow-hidden">
            <div
              className="h-full rounded-full bg-gradient-to-r from-[#4F8CFF] to-emerald-400 transition-all duration-300"
              style={{ width: `${storedPercent}%` }}
            />
          </div>
          <div className="flex items-center justify-between text-[10.5px] font-mono-num text-[#747E91]">
            <span>实占 {formatBytes(stats.totalStoredBytes)}</span>
            <span>逻辑 {formatBytes(stats.totalLogicalBytes)}</span>
          </div>
          <div className="grid grid-cols-3 gap-1 pt-1 text-center">
            <div className="rounded bg-[#171B23] py-1 px-1">
              <div className="font-mono-num text-[12px] font-semibold text-[#E5E9F2]">
                {stats.totalVariants}
              </div>
              <div className="text-[10px] text-[#6E7789]">变体</div>
            </div>
            <div className="rounded bg-[#171B23] py-1 px-1">
              <div className="font-mono-num text-[12px] font-semibold text-[#E5E9F2]">
                {stats.totalVersions}
              </div>
              <div className="text-[10px] text-[#6E7789]">版本</div>
            </div>
            <div className="rounded bg-[#171B23] py-1 px-1">
              <div className="font-mono-num text-[12px] font-semibold text-[#E5E9F2]">
                {stats.totalBlobs}
              </div>
              <div className="text-[10px] text-[#6E7789]">对象块</div>
            </div>
          </div>
        </details>

        <button
          type="button"
          onClick={onOpenSettings}
          className="w-full h-8 rounded-lg bg-[#1B202B] hover:bg-[#232A38] border border-[#2C3445] text-[12px] font-medium text-[#D5DCE8] flex items-center justify-center gap-1.5 transition cursor-pointer"
        >
          <Settings className="w-3.5 h-3.5 text-[#8A94A6]" />
          <span>仓库与软件设置</span>
        </button>
      </div>
    </aside>
    </>
  );
}
