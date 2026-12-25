import { useEffect, useMemo, useState } from 'react';
import {
  AlertTriangle,
  GitBranch,
  Layers,
  Loader2,
  Lock,
  Search,
  ShieldCheck,
  Sparkles,
  Tag,
  Trash2,
} from 'lucide-react';
import { vaultApi } from '../../api/vaultApi';
import type {
  BranchComposeMode,
  BranchCompositionSlotInput,
  CreateRefRequest,
  GraphCommitNode,
  PartItem,
  PartSlotDefinition,
  RefKind,
  UpsertBranchCompositionInput,
} from '../../types/models';
import {
  createDefaultRecipeDraft,
  draftToRecipe,
  isRecipeDraftCustomized,
  mergeSlotOverrides,
  parseListText,
  type AssemblyRecipeDraft,
} from '../../utils/assemblyRecipe';
import { formatExactTime } from '../../utils/format';
import { ensurePartSlotRegistry } from '../../utils/partSlots';
import { AssemblyRecipeEditor } from '../AssemblyRecipeEditor';
import { slotLabel } from '../PartsWardrobeView';
import { ModalShell } from './ModalShell';

export interface CreateBranchSourceAssetOption {
  assetId: string;
  name: string;
  branches?: string[];
}

interface CreateBranchModalProps {
  open: boolean;
  onClose: () => void;
  assetId?: string;
  assetName: string;
  baseCommit: GraphCommitNode | null;
  existingNames?: string[];
  availableBaseBranches?: string[];
  sourceAssets?: CreateBranchSourceAssetOption[];
  onLoadSourceBranches?: (sourceAssetId: string) => Promise<string[]>;
  parts?: PartItem[];
  preselectedPart?: PartItem | null;
  slotDefinitions?: PartSlotDefinition[];
  initialMode?: 'plain' | 'composed' | 'shadow';
  submitting: boolean;
  onSubmit: (req: CreateRefRequest) => Promise<void>;
  onSubmitComposed?: (req: UpsertBranchCompositionInput) => Promise<void>;
}

interface DraftComposedSlot extends BranchCompositionSlotInput {
  displayName: string;
  levelLabel: string;
  hideBaseObjectsText?: string;
  stripBaseMaterialsText?: string;
}

export function CreateBranchModal({
  open,
  onClose,
  assetId,
  assetName,
  baseCommit,
  existingNames = [],
  availableBaseBranches = [],
  sourceAssets = [],
  onLoadSourceBranches,
  parts = [],
  preselectedPart = null,
  slotDefinitions,
  initialMode = 'plain',
  submitting,
  onSubmit,
  onSubmitComposed,
}: CreateBranchModalProps) {
  const [branchMode, setBranchMode] = useState<'plain' | 'composed' | 'shadow'>('plain');
  const [kind, setKind] = useState<RefKind>('branch');
  const [name, setName] = useState('');
  const [isProtected, setIsProtected] = useState(false);
  const [validationError, setValidationError] = useState<string | null>(null);

  // Composed derivative branch state
  const [baseBranchName, setBaseBranchName] = useState('main');
  const [composeMode, setComposeMode] = useState<BranchComposeMode>('auto');
  const [preserveLocalOverlays, setPreserveLocalOverlays] = useState(true);
  const [autoSync, setAutoSync] = useState(true);
  const [runInitialSync, setRunInitialSync] = useState(true);
  const [selectedSlots, setSelectedSlots] = useState<DraftComposedSlot[]>([]);
  const [partQuery, setPartQuery] = useState('');
  const [recipeDraft, setRecipeDraft] = useState<AssemblyRecipeDraft>(() =>
    createDefaultRecipeDraft('body'),
  );
  const [fetchedSlotDefs, setFetchedSlotDefs] = useState<PartSlotDefinition[] | null>(null);

  useEffect(() => {
    if (!open || slotDefinitions) return;
    let active = true;
    void vaultApi
      .getPartSlots()
      .then((res) => {
        if (active) setFetchedSlotDefs(ensurePartSlotRegistry(res.slots));
      })
      .catch(() => {
        // Fallback silently to DEFAULT_PART_SLOTS
      });
    return () => {
      active = false;
    };
  }, [open, slotDefinitions]);

  const effectiveSlotDefs = useMemo(
    () => ensurePartSlotRegistry(slotDefinitions ?? fetchedSlotDefs),
    [slotDefinitions, fetchedSlotDefs],
  );

  // Export shadow branch state
  const [shadowBaseAssetId, setShadowBaseAssetId] = useState('');
  const [shadowSourceCommitId, setShadowSourceCommitId] = useState('');
  const [fetchedBranchesByAsset, setFetchedBranchesByAsset] = useState<Record<string, string[]>>({});

  const supportsComposed = Boolean(onSubmitComposed);

  const sourceAssetOptions = useMemo(() => {
    const list: CreateBranchSourceAssetOption[] = [];
    if (assetId) {
      list.push({
        assetId,
        name: `${assetName}（当前资产）`,
        branches: availableBaseBranches.length > 0 ? availableBaseBranches : ['main'],
      });
    }
    for (const item of sourceAssets) {
      if (item.assetId && item.assetId !== assetId) {
        list.push(item);
      }
    }
    if (list.length === 0) {
      list.push({
        assetId: '',
        name: `${assetName}（当前资产）`,
        branches: availableBaseBranches.length > 0 ? availableBaseBranches : ['main'],
      });
    }
    return list;
  }, [assetId, assetName, availableBaseBranches, sourceAssets]);

  const baseBranchOptions = useMemo(() => {
    const set = new Set<string>(['main', ...availableBaseBranches]);
    if (baseCommit?.branchName) set.add(baseCommit.branchName);
    if (branchMode === 'shadow' && shadowBaseAssetId && shadowBaseAssetId !== assetId) {
      const selected = sourceAssetOptions.find((a) => a.assetId === shadowBaseAssetId);
      const fetched = fetchedBranchesByAsset[shadowBaseAssetId] ?? [];
      const otherSet = new Set<string>(['main', ...(selected?.branches ?? []), ...fetched]);
      return Array.from(otherSet);
    }
    return Array.from(set);
  }, [
    availableBaseBranches,
    baseCommit?.branchName,
    branchMode,
    shadowBaseAssetId,
    assetId,
    sourceAssetOptions,
    fetchedBranchesByAsset,
  ]);

  useEffect(() => {
    if (!open || !baseCommit) return;
    const mode = supportsComposed ? initialMode : 'plain';
    setBranchMode(mode);
    setKind('branch');
    setIsProtected(false);
    setValidationError(null);
    setBaseBranchName(
      baseBranchOptions.includes('main') ? 'main' : (baseCommit.branchName || 'main'),
    );
    setComposeMode('auto');
    setPreserveLocalOverlays(true);
    setAutoSync(true);
    setRunInitialSync(true);
    setPartQuery('');
    setRecipeDraft(createDefaultRecipeDraft('body'));
    setShadowBaseAssetId(assetId ?? '');
    setShadowSourceCommitId(baseCommit.id);
    setFetchedBranchesByAsset({});

    if (preselectedPart) {
      const isL2 = Boolean(preselectedPart.partAssetId);
      setName(`${preselectedPart.slot}/${preselectedPart.displayName || preselectedPart.name}`);
      setSelectedSlots([
        {
          slot: preselectedPart.slot,
          ordinal: 0,
          sourceKind: isL2 ? 'part_asset' : 'part_occurrence',
          targetAssetId: preselectedPart.partAssetId ?? preselectedPart.assetId,
          targetBranchName: 'main',
          pinnedCommitId: preselectedPart.partCommitId ?? preselectedPart.commitId,
          trackingMode: 'follow_branch',
          partOccurrenceId: isL2 ? null : (preselectedPart.occurrenceId ?? preselectedPart.id),
          overlayPaths: [],
          stripBaseMaterials: [],
          allowTextureRewrite: true,
          enabled: true,
          notes: '',
          displayName: preselectedPart.displayName || preselectedPart.name,
          levelLabel: preselectedPart.level,
        },
      ]);
    } else {
      setName('');
      setSelectedSlots([]);
    }
  }, [open, baseCommit?.id, initialMode, preselectedPart?.id, supportsComposed]);

  const filteredParts = useMemo(() => {
    const q = partQuery.trim().toLowerCase();
    return parts.filter((p) => {
      if (p.excluded) return false;
      if (!q) return true;
      return [p.displayName, p.name, p.assetName, p.characterName ?? '', p.slot, ...p.tags]
        .join(' ')
        .toLowerCase()
        .includes(q);
    });
  }, [parts, partQuery]);

  const trimmedName = name.trim();

  const validate = (val: string): string | null => {
    if (!val) return '请输入分支或标签名称';
    if (val.includes('..') || val.startsWith('/') || val.endsWith('/') || val.includes('\\')) {
      return '名称不能包含 ..、反斜杠或首尾斜杠';
    }
    if (branchMode !== 'shadow' && existingNames.includes(val)) {
      return `已存在同名${branchMode === 'plain' && kind === 'tag' ? '标签' : '分支'}「${val}」`;
    }
    return null;
  };

  const handleAddPart = (part: PartItem) => {
    const isL2 = Boolean(part.partAssetId);
    const exists = selectedSlots.some((s) =>
      isL2
        ? s.targetAssetId === part.partAssetId
        : s.partOccurrenceId === (part.occurrenceId ?? part.id),
    );
    if (exists) return;
    setSelectedSlots((prev) => [
      ...prev,
      {
        slot: part.slot,
        ordinal: prev.length,
        sourceKind: isL2 ? 'part_asset' : 'part_occurrence',
        targetAssetId: part.partAssetId ?? part.assetId,
        targetBranchName: 'main',
        pinnedCommitId: part.partCommitId ?? part.commitId,
        trackingMode: 'follow_branch',
        partOccurrenceId: isL2 ? null : (part.occurrenceId ?? part.id),
        overlayPaths: [],
        stripBaseMaterials: [],
        allowTextureRewrite: true,
        enabled: true,
        notes: '',
        displayName: part.displayName || part.name,
        levelLabel: part.level,
      },
    ]);
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!baseCommit) return;
    const err = validate(trimmedName);
    if (err) {
      setValidationError(err);
      return;
    }
    setValidationError(null);

    if (branchMode === 'shadow' && onSubmitComposed) {
      const targetBaseAssetId = shadowBaseAssetId || assetId || undefined;
      const isCrossAsset = Boolean(assetId && targetBaseAssetId && targetBaseAssetId !== assetId);
      if (trimmedName === 'main' && !isCrossAsset) {
        setValidationError('同资产下的 PMX 导出影子分支不能命名为 main，请使用如 pmx/main');
        return;
      }
      const isNewBranch = !existingNames.includes(trimmedName);
      try {
        await onSubmitComposed({
          branchName: trimmedName,
          baseAssetId: targetBaseAssetId,
          baseBranchName,
          composeMode: 'file_overlay',
          branchRole: 'export_shadow',
          sourceCommitId: shadowSourceCommitId.trim() || null,
          autoSync: false,
          preserveLocalOverlays: true,
          createBranchFromBase: isNewBranch,
          fromCommitId: isNewBranch ? baseCommit.id : null,
          autoExtractL1: false,
          runInitialSync: false,
          slots: [],
        });
      } catch (err) {
        setValidationError(err instanceof Error ? err.message : String(err));
      }
      return;
    }

    if (branchMode === 'composed' && onSubmitComposed) {
      try {
        const slotOverrides = mergeSlotOverrides(
          selectedSlots.map((s) => ({
            slot: s.slot,
            hideBaseObjects: parseListText(s.hideBaseObjectsText ?? ''),
            stripBaseMaterials: parseListText(s.stripBaseMaterialsText ?? ''),
            overlayPaths: s.overlayPaths ?? [],
          })),
        );
        const nonEmptySlotOverrides = Object.fromEntries(
          Object.entries(slotOverrides).filter(
            ([, v]) =>
              v.hideBaseObjects.length > 0 ||
              v.stripBaseMaterials.length > 0 ||
              v.overlayPaths.length > 0,
          ),
        );
        const payload: UpsertBranchCompositionInput = {
          branchName: trimmedName,
          baseBranchName,
          composeMode,
          autoSync,
          preserveLocalOverlays,
          createBranchFromBase: true,
          fromCommitId: baseCommit.id,
          autoExtractL1: true,
          runInitialSync,
          slots: selectedSlots.map((s, idx) => ({
            slot: s.slot,
            ordinal: idx,
            sourceKind: s.sourceKind,
            targetAssetId: s.targetAssetId,
            targetBranchName: s.targetBranchName ?? 'main',
            pinnedCommitId: s.pinnedCommitId,
            trackingMode: s.trackingMode ?? 'follow_branch',
            partOccurrenceId: s.partOccurrenceId,
            overlayPaths: s.overlayPaths ?? [],
            stripBaseMaterials: parseListText(s.stripBaseMaterialsText ?? ''),
            allowTextureRewrite: s.allowTextureRewrite !== false,
            enabled: true,
            notes: s.notes ?? '',
          })),
        };
        if (isRecipeDraftCustomized(recipeDraft) || Object.keys(nonEmptySlotOverrides).length > 0) {
          payload.recipe = draftToRecipe(recipeDraft, nonEmptySlotOverrides);
        }
        await onSubmitComposed(payload);
      } catch (err) {
        setValidationError(err instanceof Error ? err.message : String(err));
      }
      return;
    }

    try {
      await onSubmit({
        kind,
        name: trimmedName,
        fromCommitId: baseCommit.id,
        isProtected: kind === 'tag' ? isProtected : false,
      });
    } catch (err) {
      setValidationError(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <ModalShell
      open={open && Boolean(baseCommit)}
      onClose={onClose}
      title={
        branchMode === 'shadow'
          ? '新建 PMX 导出影子分支'
          : branchMode === 'composed'
            ? '新建部件派生分支'
            : kind === 'branch'
              ? '从此版本开分支'
              : '为此版本打固定标签'
      }
      subtitle={
        baseCommit
          ? `${assetName} · 基线 ${baseCommit.versionLabel} (${formatExactTime(baseCommit.createdAt)})`
          : undefined
      }
      icon={
        <div
          className={`w-8 h-8 rounded-lg flex items-center justify-center border ${
            branchMode === 'shadow'
              ? 'bg-violet-500/15 border-violet-500/35'
              : branchMode === 'composed'
                ? 'bg-emerald-500/15 border-emerald-500/35'
                : 'bg-[#4F8CFF]/15 border-[#4F8CFF]/35'
          }`}
        >
          {branchMode === 'shadow' ? (
            <GitBranch className="w-4 h-4 text-violet-300" />
          ) : branchMode === 'composed' ? (
            <Sparkles className="w-4 h-4 text-emerald-400" />
          ) : kind === 'branch' ? (
            <GitBranch className="w-4 h-4 text-[#5E9BFF]" />
          ) : (
            <Tag className="w-4 h-4 text-amber-400" />
          )}
        </div>
      }
      maxWidthClass={branchMode === 'composed' ? 'max-w-2xl' : 'max-w-lg'}
      footer={
        <>
          <button
            type="button"
            onClick={onClose}
            disabled={submitting}
            className="h-8.5 px-3.5 rounded-lg bg-[#1D222E] hover:bg-[#252C3B] text-[12.5px] text-[#CBD3E1] transition cursor-pointer"
          >
            取消
          </button>
          <button
            type="submit"
            form="create-ref-form"
            disabled={submitting || !trimmedName}
            className={`h-8.5 px-4 rounded-lg disabled:opacity-50 text-[12.5px] font-semibold text-white flex items-center gap-1.5 transition cursor-pointer ${
              branchMode === 'shadow'
                ? 'bg-violet-600 hover:bg-violet-500'
                : branchMode === 'composed'
                  ? 'bg-emerald-600 hover:bg-emerald-500'
                  : 'bg-[#4F8CFF] hover:bg-[#6299FF]'
            }`}
          >
            {submitting && <Loader2 className="w-3.5 h-3.5 animate-spin" />}
            <span>
              {submitting
                ? branchMode === 'shadow'
                  ? '正在创建影子分支...'
                  : branchMode === 'composed'
                    ? '正在创建派生分支...'
                    : '正在写入指针...'
                : branchMode === 'shadow'
                  ? '创建 PMX 导出影子分支'
                  : branchMode === 'composed'
                    ? '创建部件派生分支'
                    : kind === 'branch'
                      ? '创建分支指针'
                      : '创建固定标签'}
            </span>
          </button>
        </>
      }
    >
      <form id="create-ref-form" onSubmit={handleSubmit} className="space-y-4">
        {/* 3-mode segmented toggle */}
        {supportsComposed && (
          <div className="grid grid-cols-3 p-1 rounded-xl bg-[#0E1117] border border-[#242B3A] gap-1">
            <button
              type="button"
              onClick={() => setBranchMode('plain')}
              className={`h-8 rounded-lg text-[11.5px] font-medium flex items-center justify-center gap-1 transition cursor-pointer ${
                branchMode === 'plain'
                  ? 'bg-[#1C2A44] text-[#A4C7FF]'
                  : 'text-[#8B95A8] hover:text-white'
              }`}
            >
              <GitBranch className="w-3.5 h-3.5 shrink-0" />
              <span className="truncate">普通分支</span>
            </button>
            <button
              type="button"
              onClick={() => {
                setBranchMode('composed');
                setKind('branch');
              }}
              className={`h-8 rounded-lg text-[11.5px] font-medium flex items-center justify-center gap-1 transition cursor-pointer ${
                branchMode === 'composed'
                  ? 'bg-[#173026] text-emerald-300'
                  : 'text-[#8B95A8] hover:text-white'
              }`}
            >
              <Layers className="w-3.5 h-3.5 shrink-0" />
              <span className="truncate">BL/MD 部件派生分支</span>
            </button>
            <button
              type="button"
              onClick={() => {
                setBranchMode('shadow');
                setKind('branch');
                setAutoSync(false);
                if (!name.trim()) {
                  setName(`pmx/${baseBranchName || 'main'}`);
                }
              }}
              className={`h-8 rounded-lg text-[11.5px] font-medium flex items-center justify-center gap-1 transition cursor-pointer ${
                branchMode === 'shadow'
                  ? 'bg-[#281E3E] text-violet-200'
                  : 'text-[#8B95A8] hover:text-white'
              }`}
            >
              <AlertTriangle className="w-3.5 h-3.5 shrink-0" />
              <span className="truncate">PMX 导出影子分支</span>
            </button>
          </div>
        )}

        {branchMode === 'plain' ? (
          <>
            {/* Zero-byte guarantee callout */}
            <div className="p-3 rounded-xl bg-emerald-500/10 border border-emerald-500/30 flex items-start gap-2.5">
              <ShieldCheck className="w-4 h-4 text-emerald-400 shrink-0 mt-0.5" />
              <div className="text-[12px] text-emerald-100/90 leading-relaxed">
                <strong>0 字节新增 · 不改动工作目录</strong>：仅在仓库中插入指向{' '}
                <code className="font-mono-num text-emerald-300">{baseCommit?.versionLabel}</code>{' '}
                的轻量引用指针，主分支保持原状，不会复制模型文件或覆写本地工程。
              </div>
            </div>

            {/* Kind Selector */}
            <div className="grid grid-cols-2 gap-2">
              <button
                type="button"
                onClick={() => setKind('branch')}
                className={`p-3 rounded-xl border text-left transition cursor-pointer ${
                  kind === 'branch'
                    ? 'bg-[#1A2538] border-[#4F8CFF] text-white'
                    : 'bg-[#0F1218] border-[#252C3A] text-[#9BA5B8] hover:border-[#364054]'
                }`}
              >
                <div className="flex items-center gap-1.5 text-[12.5px] font-semibold">
                  <GitBranch className="w-3.5 h-3.5 text-[#5E9BFF]" />
                  <span>实验分支 (Branch)</span>
                </div>
                <div className="text-[11px] opacity-75 mt-1">
                  可继续提交新版本并独立演进，互不影响主线
                </div>
              </button>

              <button
                type="button"
                onClick={() => setKind('tag')}
                className={`p-3 rounded-xl border text-left transition cursor-pointer ${
                  kind === 'tag'
                    ? 'bg-[#262015] border-[#F5B942] text-white'
                    : 'bg-[#0F1218] border-[#252C3A] text-[#9BA5B8] hover:border-[#364054]'
                }`}
              >
                <div className="flex items-center gap-1.5 text-[12.5px] font-semibold">
                  <Tag className="w-3.5 h-3.5 text-amber-400" />
                  <span>固定标签 (Tag)</span>
                </div>
                <div className="text-[11px] opacity-75 mt-1">
                  永久锁定当前提交节点，便于正式版配布与回溯
                </div>
              </button>
            </div>
          </>
        ) : branchMode === 'shadow' ? (
          <div
            data-testid="create-shadow-notice"
            className="p-3 rounded-xl bg-violet-500/10 border border-violet-500/35 text-[12px] text-violet-100/90 leading-relaxed flex items-start gap-2.5"
          >
            <AlertTriangle className="w-4 h-4 text-amber-300 shrink-0 mt-0.5" />
            <div>
              <strong>仅告警提醒 · 永不自动覆盖</strong>：上游 BL/MD 源工程更新后，该影子分支仅标记「源工程已更新·待重导 PMX」，强制关闭自动同步，绝对不会覆盖你在 PmxEditor 中精调的物理、刚体与权重。
            </div>
          </div>
        ) : (
          <div className="p-3 rounded-xl bg-emerald-500/10 border border-emerald-500/30 text-[12px] text-emerald-100/90 leading-relaxed">
            <strong>跟随素体自动派生</strong>：绑定上游素体分支与发型/服装部件层；当上游素体更新时，系统自动检测漂移并支持一键或自动同步合成新版本。
          </div>
        )}

        {/* Name Input */}
        <div className="space-y-1.5">
          <label className="block text-[12px] font-medium text-[#C5CEDE]">
            {branchMode === 'shadow'
              ? 'PMX 影子分支名称'
              : branchMode === 'composed' || kind === 'branch'
                ? '新分支名称'
                : '标签名称'}
          </label>
          <input
            type="text"
            autoFocus
            value={name}
            onChange={(e) => {
              setName(e.target.value);
              if (validationError) setValidationError(null);
            }}
            placeholder={
              branchMode === 'shadow'
                ? '例如：pmx/main 或 pmx/正式导出'
                : branchMode === 'composed'
                  ? '例如：hair/披发 或 outfit/睡衣'
                  : kind === 'branch'
                    ? '例如：实验/发片优化 或 实验/腰部联动'
                    : '例如：正式版-v1.4'
            }
            className="w-full h-9 px-3 rounded-lg bg-[#0F1218] border border-[#2A3140] font-mono-num text-[12.5px] text-white placeholder:text-[#636C7E] focus:outline-none focus:border-[#4F8CFF]"
          />
          {validationError && (
            <p role="alert" className="text-[11.5px] text-rose-400">
              {validationError}
            </p>
          )}
          <div className="flex flex-wrap gap-1.5 pt-0.5">
            {(branchMode === 'shadow'
              ? ['pmx/main', 'pmx/pe-tune', 'pmx/release']
              : branchMode === 'composed'
                ? ['hair/披发', 'outfit/睡衣', 'outfit/长上衣']
                : kind === 'branch'
                  ? ['实验/发片优化', '实验/腰部联动', '实验/无褶影']
                  : [`正式版-${baseCommit?.versionLabel ?? 'v1.0'}`, '里程碑-配布基准']
            ).map((preset) => (
              <button
                key={preset}
                type="button"
                onClick={() => {
                  setName(preset);
                  setValidationError(null);
                }}
                className="px-2 py-0.5 rounded bg-[#181D27] hover:bg-[#232A38] border border-[#2A3140] text-[11px] text-[#A9B4C9] cursor-pointer"
              >
                {preset}
              </button>
            ))}
          </div>
        </div>

        {/* Export shadow branch options */}
        {branchMode === 'shadow' && (
          <div className="space-y-3 pt-1">
            <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
              <div className="space-y-1">
                <label className="block text-[11.5px] font-medium text-[#C5CEDE]">
                  上游 BL/MD 源资产
                </label>
                <select
                  aria-label="上游 BL/MD 源资产"
                  value={shadowBaseAssetId}
                  onChange={(e) => {
                    const nextId = e.target.value;
                    setShadowBaseAssetId(nextId);
                    if (nextId !== assetId) {
                      setShadowSourceCommitId('');
                      if (nextId && onLoadSourceBranches && !fetchedBranchesByAsset[nextId]) {
                        void onLoadSourceBranches(nextId)
                          .then((branches) => {
                            if (branches.length > 0) {
                              setFetchedBranchesByAsset((prev) => ({
                                ...prev,
                                [nextId]: branches,
                              }));
                            }
                          })
                          .catch(() => {});
                      }
                    } else if (baseCommit) {
                      setShadowSourceCommitId(baseCommit.id);
                    }
                    setBaseBranchName('main');
                  }}
                  className="w-full h-8.5 px-2.5 rounded-lg bg-[#0F1218] border border-[#2A3140] text-[12px] text-white"
                >
                  {sourceAssetOptions.map((a) => (
                    <option key={a.assetId || 'self'} value={a.assetId} className="bg-[#161A22]">
                      {a.name}
                    </option>
                  ))}
                </select>
              </div>
              <div className="space-y-1">
                <label className="block text-[11.5px] font-medium text-[#C5CEDE]">
                  上游源分支
                </label>
                <select
                  aria-label="上游源分支"
                  value={baseBranchName}
                  onChange={(e) => setBaseBranchName(e.target.value)}
                  className="w-full h-8.5 px-2.5 rounded-lg bg-[#0F1218] border border-[#2A3140] font-mono-num text-[12px] text-white"
                >
                  {baseBranchOptions.map((b) => (
                    <option key={b} value={b} className="bg-[#161A22]">
                      {b}
                    </option>
                  ))}
                </select>
              </div>
            </div>

            <div className="space-y-1">
              <label className="block text-[11.5px] font-medium text-[#C5CEDE]">
                可选：指定当前已对齐的源提交 ID（留空则仅登记绑定关系）
              </label>
              <input
                type="text"
                value={shadowSourceCommitId}
                onChange={(e) => setShadowSourceCommitId(e.target.value)}
                placeholder="例如：c-main-v1"
                className="w-full h-8.5 px-3 rounded-lg bg-[#0F1218] border border-[#2A3140] font-mono-num text-[12px] text-white placeholder:text-[#636C7E] focus:outline-none focus:border-violet-400"
              />
            </div>

            <div className="px-3 py-2 rounded-lg bg-[#161321] border border-violet-500/30 text-[11.5px] text-violet-200 flex items-center justify-between">
              <span>自动同步覆盖（autoSync）</span>
              <span className="font-mono-num text-amber-300">已强制关闭 (false)</span>
            </div>
          </div>
        )}

        {/* Composed mode options */}
        {branchMode === 'composed' && (
          <div className="space-y-3 pt-1">
            <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
              <div className="space-y-1">
                <label className="block text-[11.5px] font-medium text-[#C5CEDE]">
                  跟踪上游素体分支
                </label>
                <select
                  value={baseBranchName}
                  onChange={(e) => setBaseBranchName(e.target.value)}
                  className="w-full h-8.5 px-2.5 rounded-lg bg-[#0F1218] border border-[#2A3140] font-mono-num text-[12px] text-white"
                >
                  {baseBranchOptions.map((b) => (
                    <option key={b} value={b} className="bg-[#161A22]">
                      {b}
                    </option>
                  ))}
                </select>
              </div>
              <div className="space-y-1">
                <label className="block text-[11.5px] font-medium text-[#C5CEDE]">
                  合成模式
                </label>
                <select
                  value={composeMode}
                  onChange={(e) => setComposeMode(e.target.value as BranchComposeMode)}
                  className="w-full h-8.5 px-2.5 rounded-lg bg-[#0F1218] border border-[#2A3140] text-[12px] text-white"
                >
                  <option value="auto" className="bg-[#161A22]">自动 (PMX装配 / 零拷贝覆盖)</option>
                  <option value="file_overlay" className="bg-[#161A22]">纯文件覆盖 (0 拷贝)</option>
                  <option value="pmx_assemble" className="bg-[#161A22]">PMX 部件装配</option>
                  <option value="blend_assemble" className="bg-[#161A22]">Blender 装配 (仅桌面端)</option>
                </select>
              </div>
            </div>

            <div className="grid grid-cols-1 md:grid-cols-3 gap-2">
              <label className="flex items-center justify-between px-2.5 py-2 rounded-lg bg-[#0F1218] border border-[#252C3A] text-[11.5px] text-[#DCE3F0] cursor-pointer">
                <span>保留本地覆盖层</span>
                <input
                  type="checkbox"
                  checked={preserveLocalOverlays}
                  onChange={(e) => setPreserveLocalOverlays(e.target.checked)}
                  className="accent-[#4F8CFF] cursor-pointer"
                />
              </label>
              <label className="flex items-center justify-between px-2.5 py-2 rounded-lg bg-[#0F1218] border border-[#252C3A] text-[11.5px] text-[#DCE3F0] cursor-pointer">
                <span>自动跟随更新</span>
                <input
                  type="checkbox"
                  checked={autoSync}
                  onChange={(e) => setAutoSync(e.target.checked)}
                  className="accent-emerald-400 cursor-pointer"
                />
              </label>
              <label className="flex items-center justify-between px-2.5 py-2 rounded-lg bg-[#0F1218] border border-[#252C3A] text-[11.5px] text-[#DCE3F0] cursor-pointer">
                <span>立即生成初始提交</span>
                <input
                  type="checkbox"
                  checked={runInitialSync}
                  onChange={(e) => setRunInitialSync(e.target.checked)}
                  className="accent-emerald-400 cursor-pointer"
                />
              </label>
            </div>

            {/* Selected slots */}
            {selectedSlots.length > 0 && (
              <div className="space-y-1.5">
                <div className="text-[11.5px] font-medium text-[#CBD5E8]">
                  已挂载部件 ({selectedSlots.length})
                </div>
                <div className="space-y-1.5">
                  {selectedSlots.map((slot, idx) => (
                    <div
                      key={`${slot.slot}-${slot.partOccurrenceId ?? slot.targetAssetId ?? 's'}-${idx}`}
                      className="p-2 rounded-lg bg-[#162335] border border-[#2E4870] space-y-1.5"
                    >
                      <div className="flex items-center justify-between gap-2 text-[11.5px] text-[#CFE2FF]">
                        <div className="flex items-center gap-1.5 min-w-0">
                          <span className="text-[10px] text-[#84B2FF] shrink-0">
                            {slotLabel(slot.slot, effectiveSlotDefs)}
                          </span>
                          <span className="truncate max-w-[180px]">{slot.displayName}</span>
                          <span className="text-[10px] font-mono-num opacity-75 shrink-0">
                            {slot.levelLabel}
                          </span>
                        </div>
                        <button
                          type="button"
                          onClick={() =>
                            setSelectedSlots((prev) => prev.filter((_, i) => i !== idx))
                          }
                          className="text-[#8DA2C4] hover:text-rose-300 cursor-pointer shrink-0"
                        >
                          <Trash2 className="w-3 h-3" />
                        </button>
                      </div>
                      <div className="grid grid-cols-1 md:grid-cols-2 gap-1.5">
                        <input
                          type="text"
                          value={slot.stripBaseMaterialsText ?? ''}
                          onChange={(e) => {
                            const val = e.target.value;
                            setSelectedSlots((prev) =>
                              prev.map((item, i) =>
                                i === idx ? { ...item, stripBaseMaterialsText: val } : item,
                              ),
                            );
                          }}
                          placeholder="可选：剥离基础材质 (逗号分隔)"
                          className="h-6.5 px-2 rounded bg-[#0E1624] border border-[#263C5E] font-mono-num text-[10.5px] text-[#DCE6F5] placeholder:text-[#667999]"
                        />
                        <input
                          type="text"
                          value={slot.hideBaseObjectsText ?? ''}
                          onChange={(e) => {
                            const val = e.target.value;
                            setSelectedSlots((prev) =>
                              prev.map((item, i) =>
                                i === idx ? { ...item, hideBaseObjectsText: val } : item,
                              ),
                            );
                          }}
                          placeholder="可选：隐藏基础对象 (hideBaseObjects)"
                          className="h-6.5 px-2 rounded bg-[#0E1624] border border-[#263C5E] font-mono-num text-[10.5px] text-[#DCE6F5] placeholder:text-[#667999]"
                        />
                      </div>
                    </div>
                  ))}
                </div>
              </div>
            )}

            {/* Wardrobe part selector */}
            <div className="space-y-2 pt-1 border-t border-[#202634]">
              <div className="flex items-center justify-between gap-2">
                <span className="text-[11.5px] font-medium text-[#A9B5CA]">
                  选择挂载部件 (L2 / L1 自动提取)
                </span>
                <div className="relative w-48">
                  <Search className="w-3.5 h-3.5 text-[#707A8E] absolute left-2 top-1/2 -translate-y-1/2" />
                  <input
                    type="text"
                    value={partQuery}
                    onChange={(e) => setPartQuery(e.target.value)}
                    placeholder="搜索部件..."
                    className="w-full h-7 pl-7 pr-2 rounded-lg bg-[#0F1218] border border-[#262D3B] text-[11.5px] text-white placeholder:text-[#636C7E] focus:outline-none focus:border-[#4F8CFF]"
                  />
                </div>
              </div>
              <div className="grid grid-cols-1 md:grid-cols-2 gap-1.5 max-h-36 overflow-y-auto">
                {filteredParts.length === 0 ? (
                  <div className="col-span-2 py-3 text-center text-[11.5px] text-[#788296]">
                    暂无可用部件（仍可创建纯覆盖层派生分支）
                  </div>
                ) : (
                  filteredParts.slice(0, 30).map((part) => (
                    <button
                      key={part.id}
                      type="button"
                      onClick={() => handleAddPart(part)}
                      className="text-left px-2.5 py-1.5 rounded-lg bg-[#141820] hover:bg-[#1B2434] border border-[#232A38] hover:border-[#3A5380] transition flex items-center justify-between gap-2 cursor-pointer"
                    >
                      <div className="min-w-0">
                        <div className="text-[11.5px] font-medium text-[#E5ECF7] truncate">
                          {part.displayName || part.name}
                        </div>
                        <div className="text-[10px] text-[#7D879B] truncate">
                          {slotLabel(part.slot, effectiveSlotDefs)} · {part.level} · {part.assetName}
                        </div>
                      </div>
                      <span className="text-[10.5px] text-[#84B2FF] shrink-0">+</span>
                    </button>
                  ))
                )}
              </div>
            </div>

            {/* Collapsible Assembly Recipe (Advanced) */}
            <AssemblyRecipeEditor
              value={recipeDraft}
              onChange={setRecipeDraft}
              slotDefinitions={effectiveSlotDefs}
              compact={true}
              testId="create-branch-recipe-editor"
            />
          </div>
        )}

        {branchMode === 'plain' && kind === 'tag' && (
          <label className="flex items-center justify-between p-3 rounded-xl bg-[#10141C] border border-[#252C3A] cursor-pointer">
            <div className="flex items-center gap-2">
              <Lock className="w-4 h-4 text-amber-400" />
              <div>
                <div className="text-[12.5px] font-medium text-[#E8EDF7]">设为受保护标签</div>
                <div className="text-[11px] text-[#7D879B]">
                  受保护标签禁止误删，且删除分支时该提交保持永久可达
                </div>
              </div>
            </div>
            <input
              type="checkbox"
              checked={isProtected}
              onChange={(e) => setIsProtected(e.target.checked)}
              className="w-4 h-4 accent-[#F5B942] cursor-pointer"
            />
          </label>
        )}
      </form>
    </ModalShell>
  );
}
