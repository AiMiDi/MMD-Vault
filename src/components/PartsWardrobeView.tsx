import { useEffect, useMemo, useRef, useState } from 'react';
import {
  AlertTriangle,
  Check,
  Copy,
  Edit3,
  EyeOff,
  GitBranch,
  Layers,
  Loader2,
  PackagePlus,
  Plus,
  RefreshCw,
  RotateCcw,
  Search,
  Settings2,
  Shirt,
  Sparkles,
  Tag,
  Trash2,
  X,
} from 'lucide-react';
import { vaultApi } from '../api/vaultApi';
import type {
  PartCapabilityLevel,
  PartItem,
  PartSlot,
  PartSlotDefinition,
  PartSlotRole,
  UpdatePartBindingRequest,
} from '../types/models';
import { copyTextToClipboard, formatPartRef } from '../utils/aiRef';
import { formatCompactCount } from '../utils/format';
import {
  DEFAULT_PART_SLOTS,
  ensurePartSlotRegistry,
  getSlotLabel,
  normalizePartSlotKey,
  SLOT_KEY_REGEX,
  sortPartSlots,
  validatePartSlotDraft,
} from '../utils/partSlots';

export interface IndexableCommitOption {
  assetId: string;
  assetName: string;
  commitId: string;
  versionLabel: string;
}

interface PartsWardrobeViewProps {
  parts: PartItem[];
  loading: boolean;
  indexing: boolean;
  canIndexCurrent: boolean;
  currentCommitLabel?: string;
  indexableOptions?: IndexableCommitOption[];
  slotDefinitions?: PartSlotDefinition[];
  onSavePartSlots?: (slots: PartSlotDefinition[]) => Promise<PartSlotDefinition[] | void>;
  onIndexSpecificCommit?: (commitId: string, label: string) => void;
  onRefresh: () => void;
  onIndexCurrentCommit: () => void;
  onUpdateBinding: (partId: string, req: UpdatePartBindingRequest) => Promise<void>;
  onExtractPart: (part: PartItem) => Promise<void>;
  onSendToOutfit?: (part: PartItem) => void;
  onCreateDerivedBranchFromPart?: (part: PartItem) => void;
  onCopiedAiRef?: (refText: string, label: string) => void;
}

export const SLOT_OPTIONS: Array<{ key: PartSlot | 'all'; label: string }> = [
  { key: 'all', label: '全部槽位' },
  ...DEFAULT_PART_SLOTS.map((s) => ({ key: s.key, label: s.label })),
];

export function slotLabel(slot: PartSlot, registry?: PartSlotDefinition[]): string {
  return getSlotLabel(slot, registry);
}

const ROLE_LABELS: Record<PartSlotRole, string> = {
  base: '基础素体',
  exclusive: '互斥单选',
  multi: '可叠加多选',
};

export function PartsWardrobeView({
  parts,
  loading,
  indexing,
  canIndexCurrent,
  currentCommitLabel,
  indexableOptions = [],
  slotDefinitions,
  onSavePartSlots,
  onIndexSpecificCommit,
  onRefresh,
  onIndexCurrentCommit,
  onUpdateBinding,
  onExtractPart,
  onSendToOutfit,
  onCreateDerivedBranchFromPart,
  onCopiedAiRef,
}: PartsWardrobeViewProps) {
  const [slotRegistry, setSlotRegistry] = useState<PartSlotDefinition[]>(() =>
    ensurePartSlotRegistry(slotDefinitions),
  );
  const [slotFilter, setSlotFilter] = useState<PartSlot | 'all'>('all');
  const [formatFilter, setFormatFilter] = useState<'all' | 'pmx' | 'blend'>('all');
  const [levelFilter, setLevelFilter] = useState<'all' | PartCapabilityLevel>('all');
  const [query, setQuery] = useState('');
  const [showExcluded, setShowExcluded] = useState(false);
  const [selectedIndexCommitId, setSelectedIndexCommitId] = useState('');

  const [editingId, setEditingId] = useState<string | null>(null);
  const [editName, setEditName] = useState('');
  const [editSlot, setEditSlot] = useState<PartSlot>('top');
  const [editCustomSlot, setEditCustomSlot] = useState('');
  const [editSlotError, setEditSlotError] = useState<string | null>(null);
  const [editGroup, setEditGroup] = useState('');
  const [busyPartId, setBusyPartId] = useState<string | null>(null);
  const [copiedPartId, setCopiedPartId] = useState<string | null>(null);
  const copyTimerRef = useRef<number | null>(null);

  // Slot Registry Manager modal state
  const [showSlotManager, setShowSlotManager] = useState(false);
  const [draftSlots, setDraftSlots] = useState<PartSlotDefinition[]>([]);
  const [draftKeywordTexts, setDraftKeywordTexts] = useState<Record<string, string>>({});
  const [newSlotKey, setNewSlotKey] = useState('');
  const [newSlotLabel, setNewSlotLabel] = useState('');
  const [newSlotRole, setNewSlotRole] = useState<PartSlotRole>('multi');
  const [newSlotKeywords, setNewSlotKeywords] = useState('');
  const [newSlotOrder, setNewSlotOrder] = useState('75');
  const [slotError, setSlotError] = useState<string | null>(null);
  const [savingSlots, setSavingSlots] = useState(false);

  // Sync external registry prop when provided
  useEffect(() => {
    if (slotDefinitions) {
      setSlotRegistry(ensurePartSlotRegistry(slotDefinitions));
    }
  }, [slotDefinitions]);

  // Otherwise load from backend API (falling back silently to 11 built-ins)
  useEffect(() => {
    if (slotDefinitions) return;
    let active = true;
    void vaultApi
      .getPartSlots()
      .then((res) => {
        if (!active) return;
        setSlotRegistry(ensurePartSlotRegistry(res.slots));
      })
      .catch(() => {
        // Keep built-in defaults in offline/unmocked environments
      });
    return () => {
      active = false;
    };
  }, [slotDefinitions]);

  useEffect(
    () => () => {
      if (copyTimerRef.current != null) window.clearTimeout(copyTimerRef.current);
    },
    [],
  );

  // Include any custom slot keys already present on parts even if not yet registered
  const effectiveSlots = useMemo(() => {
    const map = new Map<string, PartSlotDefinition>();
    for (const def of slotRegistry) {
      map.set(def.key, def);
    }
    for (const part of parts) {
      const key = normalizePartSlotKey(part.slot);
      if (key && !map.has(key)) {
        map.set(key, {
          key,
          label: part.slot,
          role: 'multi',
          keywords: [],
          defaultDrawOrder: 110,
          builtin: false,
        });
      }
    }
    return sortPartSlots(Array.from(map.values()));
  }, [slotRegistry, parts]);

  const filterSlotOptions = useMemo(
    () => [
      { key: 'all', label: '全部槽位' },
      ...effectiveSlots.map((s) => ({ key: s.key, label: s.label })),
    ],
    [effectiveSlots],
  );

  const handleCopyPartRef = async (part: PartItem) => {
    const refText = formatPartRef(part);
    const ok = await copyTextToClipboard(refText);
    if (ok) {
      setCopiedPartId(part.id);
      if (copyTimerRef.current != null) window.clearTimeout(copyTimerRef.current);
      copyTimerRef.current = window.setTimeout(() => setCopiedPartId(null), 1800);
      onCopiedAiRef?.(refText, '部件 AI 引用');
    }
  };

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return parts.filter((p) => {
      if (!showExcluded && p.excluded) return false;
      if (slotFilter !== 'all' && p.slot !== slotFilter) return false;
      if (formatFilter !== 'all' && p.sourceFormat !== formatFilter) return false;
      if (levelFilter !== 'all' && p.level !== levelFilter) return false;
      if (q) {
        const hay = [
          p.displayName,
          p.name,
          p.assetName,
          p.characterName ?? '',
          p.slot,
          slotLabel(p.slot, effectiveSlots),
          p.groupKey ?? '',
          ...p.materials,
          ...p.tags,
          ...p.compatibleChars,
        ]
          .join(' ')
          .toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [parts, showExcluded, slotFilter, formatFilter, levelFilter, query, effectiveSlots]);

  const startEdit = (part: PartItem) => {
    setEditingId(part.id);
    setEditName(part.displayName || part.name);
    setEditSlot(part.slot);
    setEditCustomSlot('');
    setEditSlotError(null);
    setEditGroup(part.groupKey ?? '');
  };

  const handleSaveEdit = async (part: PartItem) => {
    const customTrimmed = editCustomSlot.trim();
    const normalizedCustom = normalizePartSlotKey(customTrimmed);
    if (customTrimmed && !SLOT_KEY_REGEX.test(normalizedCustom)) {
      setEditSlotError('自定义槽位键须为 1–32 位小写字母/数字开头，仅允许小写字母、数字、_、-');
      return;
    }
    setEditSlotError(null);
    const chosenSlot = customTrimmed ? normalizedCustom : editSlot;
    setBusyPartId(part.id);
    try {
      await onUpdateBinding(part.id, {
        displayName: editName.trim() || part.name,
        slot: chosenSlot,
        groupKey: editGroup.trim() || null,
        reviewState: 'confirmed',
      });
      setEditingId(null);
      setEditCustomSlot('');
      setEditSlotError(null);
    } finally {
      setBusyPartId(null);
    }
  };

  const handleToggleExclude = async (part: PartItem) => {
    setBusyPartId(part.id);
    try {
      await onUpdateBinding(part.id, {
        excluded: !part.excluded,
        reviewState: !part.excluded ? 'excluded' : 'confirmed',
      });
    } finally {
      setBusyPartId(null);
    }
  };

  const handleExtract = async (part: PartItem) => {
    setBusyPartId(part.id);
    try {
      await onExtractPart(part);
    } finally {
      setBusyPartId(null);
    }
  };

  const parseKeywordsText = (text: string): string[] =>
    Array.from(
      new Set(
        text
          .split(/[,，\n]+/)
          .map((k) => k.trim().toLowerCase())
          .filter(Boolean),
      ),
    );

  const openSlotManager = () => {
    const nextSlots = slotRegistry.map((s) => ({ ...s, keywords: [...s.keywords] }));
    const nextTexts: Record<string, string> = {};
    for (const s of nextSlots) {
      nextTexts[s.key] = s.keywords.join(', ');
    }
    setDraftSlots(nextSlots);
    setDraftKeywordTexts(nextTexts);
    setNewSlotKey('');
    setNewSlotLabel('');
    setNewSlotRole('multi');
    setNewSlotKeywords('');
    setNewSlotOrder('75');
    setSlotError(null);
    setShowSlotManager(true);
  };

  const handleAddDraftSlot = () => {
    const key = normalizePartSlotKey(newSlotKey);
    const label = newSlotLabel.trim();
    const keywords = parseKeywordsText(newSlotKeywords);
    const err = validatePartSlotDraft(
      { key, label, keywords },
      draftSlots.map((s) => s.key),
    );
    if (err) {
      setSlotError(err);
      return;
    }
    if (draftSlots.length >= 64) {
      setSlotError('最多支持 64 个槽位');
      return;
    }
    const orderNum = Number.parseInt(newSlotOrder, 10);
    setDraftSlots((prev) =>
      sortPartSlots([
        ...prev,
        {
          key,
          label,
          role: newSlotRole,
          keywords,
          defaultDrawOrder: Number.isFinite(orderNum) ? orderNum : 75,
          builtin: false,
        },
      ]),
    );
    setDraftKeywordTexts((prev) => ({ ...prev, [key]: keywords.join(', ') }));
    setNewSlotKey('');
    setNewSlotLabel('');
    setNewSlotRole('multi');
    setNewSlotKeywords('');
    setSlotError(null);
  };

  const handleSaveSlotRegistry = async () => {
    const finalizedSlots = draftSlots.map((s) => {
      const rawText = draftKeywordTexts[s.key];
      const keywords = rawText !== undefined ? parseKeywordsText(rawText) : s.keywords;
      return { ...s, keywords };
    });
    for (const s of finalizedSlots) {
      const err = validatePartSlotDraft(s, [], true);
      if (err) {
        setSlotError(`[${s.key}] ${err}`);
        return;
      }
    }
    setSavingSlots(true);
    setSlotError(null);
    try {
      let saved: PartSlotDefinition[];
      if (onSavePartSlots) {
        const res = await onSavePartSlots(finalizedSlots);
        saved = ensurePartSlotRegistry(res ?? finalizedSlots);
      } else {
        const res = await vaultApi.savePartSlots(finalizedSlots);
        saved = ensurePartSlotRegistry(res.slots);
      }
      setSlotRegistry(saved);
      setShowSlotManager(false);
    } catch (err) {
      setSlotError(err instanceof Error ? err.message : String(err));
    } finally {
      setSavingSlots(false);
    }
  };

  return (
    <div
      data-testid="parts-wardrobe-view"
      className="flex-1 min-h-0 flex flex-col bg-[#0F1115] overflow-hidden"
    >
      {/* Top Filter Toolbar */}
      <div className="px-4 py-3 bg-[#12151B] border-b border-[#202632] space-y-2.5 shrink-0">
        <div className="flex flex-wrap items-center justify-between gap-2.5">
          <div className="flex items-center gap-2">
            <Shirt className="w-4.5 h-4.5 text-[#5E9BFF]" />
            <h2 className="text-[14.5px] font-semibold text-[#F2F5FA]">
              部件衣柜与跨工程索引 (M4)
            </h2>
            <span className="font-mono-num text-[11px] px-2 py-0.5 rounded bg-[#1A1F29] text-[#96A2B8]">
              {filtered.length} / {parts.length} 部件
            </span>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <div className="relative w-60">
              <Search className="w-3.5 h-3.5 text-[#7A8499] absolute left-2.5 top-1/2 -translate-y-1/2" />
              <input
                type="text"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder="搜部件、对象、材质、角色、分组..."
                className="w-full h-7.5 pl-8 pr-2.5 rounded-lg bg-[#0F1115] border border-[#282F3E] text-[12px] text-white placeholder:text-[#667084] focus:outline-none focus:border-[#4F8CFF]"
              />
            </div>

            {indexableOptions.length > 0 && onIndexSpecificCommit && (
              <select
                aria-label="选择待索引模型版本"
                value={selectedIndexCommitId}
                onChange={(e) => setSelectedIndexCommitId(e.target.value)}
                className="h-7.5 max-w-[200px] px-2 rounded-lg bg-[#0F1115] border border-[#282F3E] text-[11.5px] text-[#DCE3F0]"
              >
                <option value="">
                  {currentCommitLabel ? `当前：${currentCommitLabel}` : '选择资产版本...'}
                </option>
                {indexableOptions.map((opt) => (
                  <option key={opt.commitId} value={opt.commitId} className="bg-[#161A22]">
                    {opt.assetName} ({opt.versionLabel})
                  </option>
                ))}
              </select>
            )}

            <button
              type="button"
              onClick={openSlotManager}
              className="h-7.5 px-2.5 rounded-lg bg-[#1A202B] hover:bg-[#232B3A] border border-[#2C3547] text-[12px] text-[#DCE2EE] flex items-center gap-1 cursor-pointer"
            >
              <Settings2 className="w-3.5 h-3.5 text-[#9EC3FF]" />
              <span>槽位管理</span>
            </button>

            <button
              type="button"
              onClick={() => {
                if (selectedIndexCommitId && onIndexSpecificCommit) {
                  const chosen = indexableOptions.find((o) => o.commitId === selectedIndexCommitId);
                  onIndexSpecificCommit(
                    selectedIndexCommitId,
                    chosen ? `${chosen.assetName} ${chosen.versionLabel}` : selectedIndexCommitId,
                  );
                  return;
                }
                onIndexCurrentCommit();
              }}
              disabled={(selectedIndexCommitId ? false : !canIndexCurrent) || indexing}
              title={
                selectedIndexCommitId || canIndexCurrent
                  ? `只读分析选中版本 (${currentCommitLabel ?? ''}) 中的 PMX/BL 部件（不改动原文件）`
                  : '请先在下拉框或资产库选择一个已归档版本'
              }
              className="h-7.5 px-3 rounded-lg bg-[#1C283E] hover:bg-[#253654] disabled:opacity-40 border border-[#345082] text-[12px] font-medium text-[#A9CAFF] flex items-center gap-1.5 cursor-pointer"
            >
              {indexing ? (
                <Loader2 className="w-3.5 h-3.5 animate-spin" />
              ) : (
                <Sparkles className="w-3.5 h-3.5 text-[#5E9BFF]" />
              )}
              <span>{indexing ? '索引中...' : '索引部件'}</span>
            </button>

            <button
              type="button"
              onClick={onRefresh}
              disabled={loading}
              className="h-7.5 px-2.5 rounded-lg bg-[#1A202B] hover:bg-[#232B3A] border border-[#2C3547] text-[12px] text-[#DCE2EE] flex items-center gap-1 cursor-pointer"
            >
              <RefreshCw className={`w-3.5 h-3.5 text-[#5E9BFF] ${loading ? 'animate-spin' : ''}`} />
              <span>刷新</span>
            </button>
          </div>
        </div>

        {/* Slot + Format + Level Chips */}
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-1">
            {filterSlotOptions.map((opt) => (
              <button
                key={opt.key}
                type="button"
                onClick={() => setSlotFilter(opt.key)}
                className={`px-2.5 py-1 rounded-md text-[11.5px] font-medium transition cursor-pointer ${
                  slotFilter === opt.key
                    ? 'bg-[#25324A] text-[#9AC0FF] shadow-[inset_0_0_0_1px_rgba(79,140,255,0.4)]'
                    : 'bg-[#151922] text-[#8E98AC] hover:text-white'
                }`}
              >
                {opt.label}
              </button>
            ))}
          </div>

          <div className="flex flex-wrap items-center gap-2 text-[11.5px]">
            <div className="flex items-center gap-1 bg-[#0F1115] p-0.5 rounded-lg border border-[#232834]">
              {(['all', 'pmx', 'blend'] as const).map((fmt) => (
                <button
                  key={fmt}
                  type="button"
                  onClick={() => setFormatFilter(fmt)}
                  className={`px-2 py-0.5 rounded text-[11px] font-mono-num cursor-pointer ${
                    formatFilter === fmt
                      ? 'bg-[#25324A] text-[#9AC0FF]'
                      : 'text-[#8892A6] hover:text-white'
                  }`}
                >
                  {fmt === 'all' ? '全部格式' : fmt === 'pmx' ? 'PMX' : 'BL'}
                </button>
              ))}
            </div>

            <div className="flex items-center gap-1 bg-[#0F1115] p-0.5 rounded-lg border border-[#232834]">
              {(['all', 'L1', 'L2'] as const).map((lvl) => (
                <button
                  key={lvl}
                  type="button"
                  onClick={() => setLevelFilter(lvl)}
                  className={`px-2 py-0.5 rounded text-[11px] cursor-pointer ${
                    levelFilter === lvl
                      ? 'bg-emerald-500/20 text-emerald-300'
                      : 'text-[#8892A6] hover:text-white'
                  }`}
                >
                  {lvl === 'all' ? '全部等级' : lvl === 'L1' ? 'L1 工程内' : 'L2 独立部件'}
                </button>
              ))}
            </div>

            <label className="flex items-center gap-1.5 text-[#8E98AC] cursor-pointer">
              <input
                type="checkbox"
                checked={showExcluded}
                onChange={(e) => setShowExcluded(e.target.checked)}
                className="accent-[#4F8CFF] cursor-pointer"
              />
              <span>显示已排除</span>
            </label>
          </div>
        </div>
      </div>

      {/* Inline Slot Registry Manager Drawer */}
      {showSlotManager && (
        <div
          data-testid="part-slot-manager"
          className="px-4 py-3 bg-[#10141C] border-b border-[#2B374E] space-y-3 shrink-0"
        >
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <Settings2 className="w-4 h-4 text-[#5E9BFF]" />
              <h3 className="text-[13px] font-semibold text-[#F1F5FC]">
                自定义部件槽位管理 ({draftSlots.length})
              </h3>
              <span className="text-[11px] text-[#7D879B]">
                内置 11 项受保护不可删，可改名与关键词；可新增 ears、tail、cape 等自定义槽位
              </span>
            </div>
            <div className="flex items-center gap-2">
              <button
                type="button"
                onClick={() => {
                  const defaults = DEFAULT_PART_SLOTS.map((s) => ({
                    ...s,
                    keywords: [...s.keywords],
                  }));
                  const nextTexts: Record<string, string> = {};
                  for (const s of defaults) {
                    nextTexts[s.key] = s.keywords.join(', ');
                  }
                  setDraftSlots(defaults);
                  setDraftKeywordTexts(nextTexts);
                }}
                className="h-7 px-2.5 rounded-lg bg-[#1A202B] hover:bg-[#232B3A] border border-[#2C3547] text-[11px] text-[#C5D0E4] cursor-pointer"
              >
                恢复内置默认
              </button>
              <button
                type="button"
                onClick={() => setShowSlotManager(false)}
                aria-label="关闭槽位管理"
                className="p-1 rounded-lg hover:bg-[#1E2534] text-[#909BB0] hover:text-white cursor-pointer"
              >
                <X className="w-4 h-4" />
              </button>
            </div>
          </div>

          {slotError && (
            <div
              role="alert"
              className="px-3 py-1.5 rounded-lg bg-rose-500/12 border border-rose-500/35 text-[11.5px] text-rose-200"
            >
              {slotError}
            </div>
          )}

          {/* Add new custom slot row */}
          <div className="grid grid-cols-1 md:grid-cols-12 gap-2 p-2.5 rounded-xl bg-[#0C0F15] border border-[#232A38]">
            <input
              type="text"
              aria-label="新槽位键"
              value={newSlotKey}
              onChange={(e) => setNewSlotKey(e.target.value)}
              placeholder="槽位键 (如 ears)"
              className="md:col-span-2 h-7.5 px-2.5 rounded-lg bg-[#151922] border border-[#283142] font-mono-num text-[11.5px] text-white"
            />
            <input
              type="text"
              aria-label="新槽位名称"
              value={newSlotLabel}
              onChange={(e) => setNewSlotLabel(e.target.value)}
              placeholder="显示名称 (如 兽耳)"
              className="md:col-span-2 h-7.5 px-2.5 rounded-lg bg-[#151922] border border-[#283142] text-[11.5px] text-white"
            />
            <select
              aria-label="新槽位角色"
              value={newSlotRole}
              onChange={(e) => setNewSlotRole(e.target.value as PartSlotRole)}
              className="md:col-span-2 h-7.5 px-2 rounded-lg bg-[#151922] border border-[#283142] text-[11.5px] text-white"
            >
              <option value="multi">可叠加多选 (multi)</option>
              <option value="exclusive">互斥单选 (exclusive)</option>
              <option value="base">基础素体 (base)</option>
            </select>
            <input
              type="text"
              aria-label="新槽位关键词"
              value={newSlotKeywords}
              onChange={(e) => setNewSlotKeywords(e.target.value)}
              placeholder="关键词逗号分隔 (如 ear,猫耳,狐耳)"
              className="md:col-span-3 h-7.5 px-2.5 rounded-lg bg-[#151922] border border-[#283142] text-[11.5px] text-white"
            />
            <input
              type="number"
              aria-label="默认绘制顺序"
              value={newSlotOrder}
              onChange={(e) => setNewSlotOrder(e.target.value)}
              placeholder="排序"
              className="md:col-span-1 h-7.5 px-2 rounded-lg bg-[#151922] border border-[#283142] font-mono-num text-[11.5px] text-white"
            />
            <button
              type="button"
              onClick={handleAddDraftSlot}
              className="md:col-span-2 h-7.5 px-2.5 rounded-lg bg-[#1E3150] hover:bg-[#274069] border border-[#3B5E99] text-[11.5px] font-medium text-[#B8D4FF] flex items-center justify-center gap-1 cursor-pointer"
            >
              <Plus className="w-3.5 h-3.5" />
              <span>添加槽位</span>
            </button>
          </div>

          {/* Existing slots table */}
          <div className="max-h-48 overflow-y-auto space-y-1.5 pr-1">
            {draftSlots.map((slot, idx) => (
              <div
                key={slot.key}
                className="grid grid-cols-1 md:grid-cols-12 gap-2 items-center px-2.5 py-1.5 rounded-lg bg-[#141923] border border-[#222938]"
              >
                <div className="md:col-span-2 flex items-center gap-1.5 min-w-0">
                  <span className="font-mono-num text-[11.5px] text-[#9AC0FF] truncate">
                    {slot.key}
                  </span>
                  {slot.builtin && (
                    <span className="px-1 py-0.2 rounded bg-[#1E2635] text-[9.5px] text-[#8E9BB0] shrink-0">
                      内置
                    </span>
                  )}
                </div>
                <input
                  type="text"
                  aria-label={`槽位名称 ${slot.key}`}
                  value={slot.label}
                  onChange={(e) => {
                    const val = e.target.value;
                    setDraftSlots((prev) =>
                      prev.map((s, i) => (i === idx ? { ...s, label: val } : s)),
                    );
                  }}
                  className="md:col-span-2 h-7 px-2 rounded bg-[#0E1218] border border-[#263042] text-[11.5px] text-white"
                />
                <select
                  aria-label={`槽位角色 ${slot.key}`}
                  value={slot.role}
                  disabled={slot.key === 'body'}
                  onChange={(e) => {
                    const val = e.target.value as PartSlotRole;
                    setDraftSlots((prev) =>
                      prev.map((s, i) => (i === idx ? { ...s, role: val } : s)),
                    );
                  }}
                  className="md:col-span-2 h-7 px-1.5 rounded bg-[#0E1218] border border-[#263042] text-[11px] text-white disabled:opacity-60"
                >
                  <option value="base">{ROLE_LABELS.base}</option>
                  <option value="exclusive">{ROLE_LABELS.exclusive}</option>
                  <option value="multi">{ROLE_LABELS.multi}</option>
                </select>
                <input
                  type="text"
                  aria-label={`槽位关键词 ${slot.key}`}
                  value={draftKeywordTexts[slot.key] ?? slot.keywords.join(', ')}
                  onChange={(e) => {
                    const val = e.target.value;
                    setDraftKeywordTexts((prev) => ({ ...prev, [slot.key]: val }));
                  }}
                  onBlur={(e) => {
                    const parsed = parseKeywordsText(e.target.value);
                    setDraftSlots((prev) =>
                      prev.map((s, i) => (i === idx ? { ...s, keywords: parsed } : s)),
                    );
                    setDraftKeywordTexts((prev) => ({ ...prev, [slot.key]: parsed.join(', ') }));
                  }}
                  placeholder="无关键词"
                  className="md:col-span-4 h-7 px-2 rounded bg-[#0E1218] border border-[#263042] text-[11px] text-[#C8D2E3]"
                />
                <input
                  type="number"
                  aria-label={`绘制顺序 ${slot.key}`}
                  value={slot.defaultDrawOrder}
                  onChange={(e) => {
                    const num = Number.parseInt(e.target.value, 10);
                    setDraftSlots((prev) =>
                      prev.map((s, i) =>
                        i === idx ? { ...s, defaultDrawOrder: Number.isFinite(num) ? num : 100 } : s,
                      ),
                    );
                  }}
                  className="md:col-span-1 h-7 px-2 rounded bg-[#0E1218] border border-[#263042] font-mono-num text-[11px] text-white"
                />
                <div className="md:col-span-1 flex justify-end">
                  {!slot.builtin ? (
                    <button
                      type="button"
                      aria-label={`删除槽位 ${slot.key}`}
                      onClick={() => setDraftSlots((prev) => prev.filter((_, i) => i !== idx))}
                      className="p-1 rounded hover:bg-rose-500/15 text-[#8A95AA] hover:text-rose-300 cursor-pointer"
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </button>
                  ) : (
                    <span className="text-[10px] text-[#606B80]">锁定</span>
                  )}
                </div>
              </div>
            ))}
          </div>

          <div className="flex justify-end gap-2">
            <button
              type="button"
              onClick={() => setShowSlotManager(false)}
              className="h-7.5 px-3 rounded-lg bg-[#1A202B] text-[11.5px] text-[#C2CCE0] cursor-pointer"
            >
              取消
            </button>
            <button
              type="button"
              disabled={savingSlots}
              onClick={() => void handleSaveSlotRegistry()}
              className="h-7.5 px-3.5 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-45 text-[11.5px] font-semibold text-white flex items-center gap-1.5 cursor-pointer"
            >
              {savingSlots ? (
                <Loader2 className="w-3.5 h-3.5 animate-spin" />
              ) : (
                <Check className="w-3.5 h-3.5" />
              )}
              <span>保存槽位配置</span>
            </button>
          </div>
        </div>
      )}

      {/* Parts Grid */}
      <div className="flex-1 overflow-y-auto p-4">
        {loading && parts.length === 0 ? (
          <div className="py-16 flex flex-col items-center justify-center gap-2 text-[#8892A6]">
            <Loader2 className="w-6 h-6 animate-spin text-[#5E9BFF]" />
            <span className="text-[12.5px]">正在读取部件衣柜索引...</span>
          </div>
        ) : filtered.length === 0 ? (
          <div className="py-16 text-center text-[13px] text-[#7D879B] space-y-2">
            <Layers className="w-8 h-8 mx-auto opacity-50" />
            <div>当前筛选条件下未找到部件</div>
          </div>
        ) : (
          <div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-3.5">
            {filtered.map((part) => {
              const isEditing = editingId === part.id;
              const isBusy = busyPartId === part.id;
              const levelStyle =
                part.level === 'L2'
                  ? 'bg-emerald-500/15 border-emerald-500/35 text-emerald-300'
                  : part.level === 'L3'
                    ? 'bg-purple-500/15 border-purple-500/35 text-purple-200'
                    : 'bg-slate-500/15 border-slate-500/35 text-slate-300';

              return (
                <article
                  key={part.id}
                  data-testid={`part-card-${part.id}`}
                  className={`rounded-xl bg-[#141820] border p-3.5 flex flex-col gap-2.5 transition ${
                    part.excluded
                      ? 'border-rose-500/30 opacity-65'
                      : 'border-[#242B3A] hover:border-[#364157]'
                  }`}
                >
                  {/* Header Badges */}
                  <div className="flex items-start justify-between gap-2">
                    <div className="min-w-0">
                      <div className="flex items-center gap-1.5 flex-wrap">
                        <span
                          className={`px-1.5 py-0.5 rounded border text-[10px] font-semibold ${levelStyle}`}
                        >
                          {part.level === 'L1'
                            ? 'L1 工程内'
                            : part.level === 'L2'
                              ? 'L2 独立部件'
                              : 'L3 装配产物'}
                        </span>
                        <span
                          className={`px-1.5 py-0.5 rounded border text-[10px] font-mono-num font-semibold ${
                            part.sourceFormat === 'pmx'
                              ? 'bg-sky-500/15 border-sky-500/30 text-sky-300'
                              : 'bg-orange-500/15 border-orange-500/30 text-orange-300'
                          }`}
                        >
                          {part.sourceFormat.toUpperCase()}
                        </span>
                        <span
                          data-testid={`part-slot-badge-${part.id}`}
                          className="px-1.5 py-0.5 rounded bg-[#1B2230] text-[#9EB2D8] text-[10px]"
                        >
                          {slotLabel(part.slot, effectiveSlots)}
                        </span>
                        {part.needsReview && (
                          <span className="px-1.5 py-0.5 rounded bg-amber-500/15 border border-amber-400/35 text-amber-200 text-[10px] font-medium">
                            待人工核对
                          </span>
                        )}
                        {part.excluded && (
                          <span className="px-1.5 py-0.5 rounded bg-rose-500/15 text-rose-300 text-[10px]">
                            已排除
                          </span>
                        )}
                      </div>
                      <h3 className="text-[14px] font-semibold text-[#F1F4FA] mt-1.5 truncate">
                        {part.displayName || part.name}
                      </h3>
                      <div className="text-[11px] font-mono-num text-[#7E899E] truncate">
                        对象 {part.name} · 来自 {part.assetName} ({part.versionLabel})
                      </div>
                    </div>

                    <div className="flex items-center gap-1 shrink-0">
                      <button
                        type="button"
                        data-testid={`part-copy-ref-${part.id}`}
                        onClick={() => void handleCopyPartRef(part)}
                        title={`复制 AI 引用路径：${formatPartRef(part)}`}
                        aria-label={`复制部件 ${part.displayName || part.name} AI 引用`}
                        className={`h-7 px-2 rounded-lg border text-[11px] font-medium flex items-center gap-1 transition cursor-pointer ${
                          copiedPartId === part.id
                            ? 'bg-emerald-500/20 border-emerald-400/50 text-emerald-200'
                            : 'bg-[#1A202B] hover:bg-[#242C3C] border-[#293245] text-[#9BA5B8] hover:text-white'
                        }`}
                      >
                        {copiedPartId === part.id ? (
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
                        onClick={() => (isEditing ? setEditingId(null) : startEdit(part))}
                        title="重命名、改槽位或手动分组（重扫保留人工绑定）"
                        className="p-1.5 rounded-lg bg-[#1A202B] hover:bg-[#242C3C] text-[#9BA5B8] hover:text-white cursor-pointer"
                      >
                        <Edit3 className="w-3.5 h-3.5" />
                      </button>
                    </div>
                  </div>

                  {/* Inline Manual Binding Editor */}
                  {isEditing && (
                    <div
                      data-testid={`part-editor-${part.id}`}
                      className="p-2.5 rounded-lg bg-[#0F1218] border border-[#32466B] space-y-2"
                    >
                      <input
                        type="text"
                        value={editName}
                        onChange={(e) => setEditName(e.target.value)}
                        placeholder="显示名称"
                        className="w-full h-7.5 px-2.5 rounded bg-[#161B24] border border-[#2B3446] text-[12px] text-white"
                      />
                      <div className="grid grid-cols-2 gap-2">
                        <select
                          aria-label="选择槽位"
                          value={editSlot}
                          onChange={(e) => setEditSlot(e.target.value)}
                          className="h-7.5 px-2 rounded bg-[#161B24] border border-[#2B3446] text-[11.5px] text-white"
                        >
                          {effectiveSlots.map((o) => (
                            <option key={o.key} value={o.key} className="bg-[#161B24]">
                              {o.label}
                            </option>
                          ))}
                        </select>
                        <input
                          type="text"
                          value={editGroup}
                          onChange={(e) => setEditGroup(e.target.value)}
                          placeholder="分组键 (groupKey)"
                          className="h-7.5 px-2 rounded bg-[#161B24] border border-[#2B3446] font-mono-num text-[11.5px] text-white"
                        />
                      </div>
                      <input
                        type="text"
                        aria-label="自定义槽位键"
                        value={editCustomSlot}
                        onChange={(e) => {
                          setEditCustomSlot(e.target.value);
                          if (editSlotError) setEditSlotError(null);
                        }}
                        placeholder="或直接输入自定义槽位键 (如 ears, tail)"
                        className="w-full h-7 px-2.5 rounded bg-[#161B24] border border-[#2B3446] font-mono-num text-[11px] text-[#B8CAE8] placeholder:text-[#636E82]"
                      />
                      {editSlotError && (
                        <div role="alert" className="text-[11px] text-rose-300">
                          {editSlotError}
                        </div>
                      )}
                      <div className="flex justify-end gap-1.5">
                        <button
                          type="button"
                          onClick={() => setEditingId(null)}
                          className="px-2.5 py-1 rounded bg-[#1D222E] text-[11px] text-[#B8C2D4] cursor-pointer"
                        >
                          取消
                        </button>
                        <button
                          type="button"
                          disabled={isBusy}
                          onClick={() => void handleSaveEdit(part)}
                          className="px-2.5 py-1 rounded bg-[#4F8CFF] text-[11px] font-semibold text-white flex items-center gap-1 cursor-pointer"
                        >
                          <Check className="w-3 h-3" />
                          <span>保存绑定</span>
                        </button>
                      </div>
                    </div>
                  )}

                  {/* Telemetry & Tags */}
                  <div className="text-[11px] font-mono-num text-[#929DB2] flex flex-wrap items-center gap-x-2.5 gap-y-1">
                    <span>{formatCompactCount(part.vertexCount)} 顶点</span>
                    <span>· {formatCompactCount(part.faceCount)} 面</span>
                    <span>· {part.materials.length} 材质</span>
                    <span>· {part.dependencies.length} 依赖</span>
                    {part.groupKey && (
                      <span className="inline-flex items-center gap-0.5 text-[#8AB4FF]">
                        <Tag className="w-2.5 h-2.5" />
                        {part.groupKey}
                      </span>
                    )}
                  </div>

                  {/* Warnings (Shared Vertices / Merged Mesh / Texture Atlas) */}
                  {part.warnings.length > 0 && (
                    <div className="p-2 rounded-lg bg-amber-500/10 border border-amber-500/30 text-[11px] text-amber-200 flex items-start gap-1.5 leading-snug">
                      <AlertTriangle className="w-3.5 h-3.5 text-amber-400 shrink-0 mt-0.5" />
                      <span>{part.warnings.join('；')}</span>
                    </div>
                  )}

                  {/* Action Footer */}
                  <div className="mt-auto pt-2 border-t border-[#202634] flex flex-wrap items-center justify-between gap-1.5">
                    <button
                      type="button"
                      disabled={isBusy}
                      onClick={() => void handleExtract(part)}
                      className="h-7 px-2.5 rounded-lg bg-emerald-500/12 hover:bg-emerald-500/20 disabled:opacity-45 border border-emerald-500/35 text-[11px] font-semibold text-emerald-200 flex items-center gap-1 cursor-pointer"
                    >
                      {isBusy ? (
                        <Loader2 className="w-3 h-3 animate-spin" />
                      ) : (
                        <PackagePlus className="w-3 h-3 text-emerald-400" />
                      )}
                      <span>提取为独立部件 (L2)</span>
                    </button>

                    <div className="flex items-center gap-1.5">
                      {onCreateDerivedBranchFromPart && !part.excluded && (
                        <button
                          type="button"
                          onClick={() => onCreateDerivedBranchFromPart(part)}
                          className="h-7 px-2 rounded-lg bg-[#152820] hover:bg-[#1D382D] border border-emerald-500/35 text-[11px] text-emerald-200 flex items-center gap-1 cursor-pointer"
                        >
                          <GitBranch className="w-3 h-3 text-emerald-400" />
                          <span>新建派生分支</span>
                        </button>
                      )}
                      {onSendToOutfit && !part.excluded && (
                        <button
                          type="button"
                          onClick={() => onSendToOutfit(part)}
                          className="h-7 px-2 rounded-lg bg-[#1A2538] hover:bg-[#23334F] border border-[#324A75] text-[11px] text-[#9EC3FF] cursor-pointer"
                        >
                          加入搭配
                        </button>
                      )}
                      <button
                        type="button"
                        disabled={isBusy}
                        onClick={() => void handleToggleExclude(part)}
                        title={part.excluded ? '取消排除，恢复显示到衣柜' : '从衣柜中排除（不删除原模型文件）'}
                        className="h-7 px-2 rounded-lg bg-[#1A1F29] hover:bg-[#242B39] border border-[#2B3345] text-[11px] text-[#AEB8CA] flex items-center gap-1 cursor-pointer"
                      >
                        {part.excluded ? (
                          <>
                            <RotateCcw className="w-3 h-3" />
                            <span>恢复</span>
                          </>
                        ) : (
                          <>
                            <EyeOff className="w-3 h-3" />
                            <span>排除</span>
                          </>
                        )}
                      </button>
                    </div>
                  </div>
                </article>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}
