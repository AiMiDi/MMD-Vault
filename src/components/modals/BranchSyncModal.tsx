import { useEffect, useMemo, useState } from 'react';
import {
  AlertTriangle,
  ArrowRight,
  CheckCircle2,
  GitBranch,
  Layers,
  Loader2,
  RefreshCw,
  Search,
  ShieldAlert,
  SlidersHorizontal,
  Sparkles,
  Trash2,
  Unlink,
} from 'lucide-react';
import { vaultApi } from '../../api/vaultApi';
import type {
  AssemblyConsistencyReport,
  BranchComposeMode,
  BranchCompositionSlotInput,
  BranchCompositionSummary,
  BranchSlotTrackingMode,
  BranchSyncExecuteRequest,
  BranchSyncPreviewRequest,
  BranchSyncPreviewResponse,
  BranchSyncResult,
  PartItem,
  PartSlotDefinition,
  UpsertBranchCompositionInput,
} from '../../types/models';
import {
  createDefaultRecipeDraft,
  draftToRecipe,
  isRecipeDraftCustomized,
  mergeSlotOverrides,
  parseListText,
  recipeToDraft,
  type AssemblyRecipeDraft,
} from '../../utils/assemblyRecipe';
import { driftStatusMeta } from '../../utils/branchDrift';
import { shortHash } from '../../utils/format';
import { ensurePartSlotRegistry } from '../../utils/partSlots';
import { AssemblyRecipeEditor } from '../AssemblyRecipeEditor';
import { slotLabel } from '../PartsWardrobeView';
import { ModalShell } from './ModalShell';

export { driftStatusMeta };

export type BranchSyncModalTab = 'sync' | 'config';

interface BranchSyncModalProps {
  open: boolean;
  initialTab?: BranchSyncModalTab;
  onClose: () => void;
  assetId: string;
  assetName: string;
  composition: BranchCompositionSummary | null;
  targetBranchName?: string;
  availableBaseBranches: string[];
  parts: PartItem[];
  slotDefinitions?: PartSlotDefinition[];
  lastSyncResult?: BranchSyncResult | null;
  supportsBlendAssembly?: boolean;
  onPreviewSync: (
    compositionId: string,
    req?: BranchSyncPreviewRequest,
  ) => Promise<BranchSyncPreviewResponse>;
  onExecuteSync: (
    compositionId: string,
    req: BranchSyncExecuteRequest,
  ) => Promise<BranchSyncResult>;
  onSaveComposition: (req: UpsertBranchCompositionInput) => Promise<BranchCompositionSummary | void>;
  onDeleteComposition?: (compositionId: string) => Promise<void>;
}

const COMPOSE_MODE_OPTIONS: Array<{
  value: BranchComposeMode;
  label: string;
  desc: string;
}> = [
  { value: 'auto', label: '自动 (推荐)', desc: '含 PMX 时走无头装配，否则零拷贝文件覆盖' },
  { value: 'file_overlay', label: '文件覆盖 (0 拷贝)', desc: '纯三方文件叠加，毫秒级完成，全平台可用' },
  { value: 'pmx_assemble', label: 'PMX 部件装配', desc: 'Rust 无头合并 PMX + 独立重解析校验' },
  { value: 'blend_assemble', label: 'Blender 装配', desc: '需桌面端 Blender；NAS 会标记待桌面重建' },
];

interface EditableSlot extends BranchCompositionSlotInput {
  displayName?: string;
  stripText: string;
  hideText: string;
  fallbackCommitId?: string | null;
}

export function BranchSyncModal({
  open,
  initialTab = 'sync',
  onClose,
  assetId,
  assetName,
  composition,
  targetBranchName,
  availableBaseBranches,
  parts,
  slotDefinitions,
  lastSyncResult: externalSyncResult = null,
  supportsBlendAssembly = true,
  onPreviewSync,
  onExecuteSync,
  onSaveComposition,
  onDeleteComposition,
}: BranchSyncModalProps) {
  const [tab, setTab] = useState<BranchSyncModalTab>(initialTab);
  const [previewLoading, setPreviewLoading] = useState(false);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [preview, setPreview] = useState<BranchSyncPreviewResponse | null>(null);
  const [resolutions, setResolutions] = useState<Record<string, 'base' | 'branch'>>({});
  const [syncMessage, setSyncMessage] = useState('');
  const [cascadeAutoSync, setCascadeAutoSync] = useState(true);
  const [overrideMode, setOverrideMode] = useState<BranchComposeMode | ''>('');
  const [syncing, setSyncing] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const [localSyncResult, setLocalSyncResult] = useState<BranchSyncResult | null>(null);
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

  // Config tab state
  const effectiveBranchName = composition?.branchName ?? targetBranchName ?? '';
  const [baseBranchName, setBaseBranchName] = useState('main');
  const [composeMode, setComposeMode] = useState<BranchComposeMode>('auto');
  const [autoSync, setAutoSync] = useState(false);
  const [preserveLocalOverlays, setPreserveLocalOverlays] = useState(true);
  const [editableSlots, setEditableSlots] = useState<EditableSlot[]>([]);
  const [partSearch, setPartSearch] = useState('');
  const [savingConfig, setSavingConfig] = useState(false);
  const [unbinding, setUnbinding] = useState(false);

  const loadPreview = async (compId: string, modeOverride?: BranchComposeMode) => {
    setPreviewLoading(true);
    setPreviewError(null);
    try {
      const res = await onPreviewSync(
        compId,
        modeOverride ? { overrideComposeMode: modeOverride } : {},
      );
      setPreview(res);
      const nextRes: Record<string, 'base' | 'branch'> = {};
      for (const c of res.conflicts) {
        nextRes[c.relPath] = 'branch';
      }
      setResolutions(nextRes);
    } catch (err) {
      setPreviewError(err instanceof Error ? err.message : String(err));
    } finally {
      setPreviewLoading(false);
    }
  };

  const isShadow = composition?.branchRole === 'export_shadow';
  const isCrossAssetComp = Boolean(composition?.baseAssetId && composition.baseAssetId !== assetId);

  const upstreamBranchOptions = useMemo(() => {
    const baseList = isCrossAssetComp
      ? availableBaseBranches
      : availableBaseBranches.filter((b) => b !== effectiveBranchName);
    const set = new Set<string>(baseList);
    if (baseBranchName) set.add(baseBranchName);
    return Array.from(set);
  }, [availableBaseBranches, effectiveBranchName, isCrossAssetComp, baseBranchName]);

  useEffect(() => {
    if (!open) return;
    const nextTab: BranchSyncModalTab = composition
      ? isShadow
        ? 'config'
        : initialTab
      : 'config';
    setTab(nextTab);
    setPreview(null);
    setPreviewError(null);
    setActionError(null);
    setLocalSyncResult(null);
    setResolutions({});
    setSyncMessage('');
    setOverrideMode('');
    setCascadeAutoSync(true);
    setPartSearch('');

    if (composition) {
      setBaseBranchName(composition.baseBranchName || 'main');
      setComposeMode(composition.composeMode || 'auto');
      setAutoSync(isShadow ? false : composition.autoSync);
      setPreserveLocalOverlays(composition.preserveLocalOverlays);
      setRecipeDraft(recipeToDraft(composition.recipe));
      setEditableSlots(
        composition.slots.map((s) => {
          const fallbackCommitId =
            s.pinnedCommitId ?? s.currentHeadCommitId ?? s.lastSyncedCommitId ?? null;
          const slotOverride = composition.recipe?.slots?.[s.slot];
          return {
            slot: s.slot,
            ordinal: s.ordinal,
            sourceKind: s.sourceKind,
            targetAssetId: s.targetAssetId,
            targetBranchName: s.targetBranchName ?? 'main',
            pinnedCommitId: fallbackCommitId,
            fallbackCommitId,
            trackingMode: s.trackingMode,
            partOccurrenceId: s.partOccurrenceId,
            overlayPaths: s.overlayPaths,
            stripBaseMaterials: s.stripBaseMaterials,
            allowTextureRewrite: s.allowTextureRewrite,
            enabled: s.enabled,
            notes: s.notes,
            displayName:
              s.targetAssetName || (s.sourceKind === 'branch_overlay' ? '分支本地覆盖层' : s.slot),
            stripText: s.stripBaseMaterials.join(', '),
            hideText: (slotOverride?.hideBaseObjects ?? []).join(', '),
          };
        }),
      );
      if (nextTab === 'sync') {
        void loadPreview(composition.id);
      }
    } else {
      const defaultBase =
        availableBaseBranches.find((b) => b === 'main') ??
        availableBaseBranches.find((b) => b !== effectiveBranchName) ??
        'main';
      setBaseBranchName(defaultBase);
      setComposeMode('auto');
      setAutoSync(false);
      setPreserveLocalOverlays(true);
      setRecipeDraft(createDefaultRecipeDraft('body'));
      setEditableSlots([]);
    }
  }, [open, composition?.id, initialTab, targetBranchName]);

  const filteredParts = useMemo(() => {
    const q = partSearch.trim().toLowerCase();
    return parts.filter((p) => {
      if (p.excluded) return false;
      if (!q) return true;
      return [p.displayName, p.name, p.assetName, p.characterName ?? '', p.slot, ...p.tags]
        .join(' ')
        .toLowerCase()
        .includes(q);
    });
  }, [parts, partSearch]);

  const handleAddPartSlot = (part: PartItem) => {
    const isL2 = Boolean(part.partAssetId);
    const exists = editableSlots.some((s) =>
      isL2
        ? s.targetAssetId === part.partAssetId
        : s.partOccurrenceId === (part.occurrenceId ?? part.id),
    );
    if (exists) return;
    const partCommitId = part.partCommitId ?? part.commitId ?? null;
    setEditableSlots((prev) => [
      ...prev,
      {
        slot: part.slot,
        ordinal: prev.length,
        sourceKind: isL2 ? 'part_asset' : 'part_occurrence',
        targetAssetId: part.partAssetId ?? part.assetId,
        targetBranchName: 'main',
        pinnedCommitId: partCommitId,
        fallbackCommitId: partCommitId,
        trackingMode: 'follow_branch',
        partOccurrenceId: isL2 ? null : (part.occurrenceId ?? part.id),
        overlayPaths: [],
        stripBaseMaterials: [],
        allowTextureRewrite: true,
        enabled: true,
        notes: '',
        displayName: part.displayName || part.name,
        stripText: '',
        hideText: '',
      },
    ]);
  };

  const hasInvalidPinnedSlot = editableSlots.some(
    (s) => s.trackingMode === 'pinned_commit' && !s.pinnedCommitId,
  );

  const handleExecuteSync = async () => {
    if (!composition) return;
    setSyncing(true);
    setActionError(null);
    try {
      const req: BranchSyncExecuteRequest = {
        resolutions: preview && preview.conflicts.length > 0 ? resolutions : undefined,
        overrideComposeMode: overrideMode || undefined,
        message: syncMessage.trim() || undefined,
        allowTextureRewrite: true,
        cascadeAutoSync,
      };
      if (isRecipeDraftCustomized(recipeDraft)) {
        req.overrideRecipe = draftToRecipe(recipeDraft);
      }
      const res = await onExecuteSync(composition.id, req);
      if (res) setLocalSyncResult(res);
      onClose();
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      setSyncing(false);
    }
  };

  const handleSaveConfig = async () => {
    if (!effectiveBranchName) return;
    if (hasInvalidPinnedSlot) {
      setActionError('部分「锁定提交」槽位缺少可用提交 ID，请改回「跟随分支头」或先同步上游。');
      return;
    }
    setSavingConfig(true);
    setActionError(null);
    try {
      const slotOverrides = mergeSlotOverrides(
        editableSlots.map((s) => ({
          slot: s.slot,
          hideBaseObjects: parseListText(s.hideText),
          stripBaseMaterials: parseListText(s.stripText),
          overlayPaths: s.overlayPaths ?? [],
        })),
      );
      const replaceKeys = Array.from(
        new Set([
          ...editableSlots.map((s) => s.slot.trim().toLowerCase()),
          ...Object.keys(composition?.recipe?.slots ?? {}).map((k) => k.trim().toLowerCase()),
        ]),
      );
      const hasAnyNonEmptyOverride = Object.values(slotOverrides).some(
        (v) =>
          v.hideBaseObjects.length > 0 ||
          v.stripBaseMaterials.length > 0 ||
          v.overlayPaths.length > 0,
      );
      const payload: UpsertBranchCompositionInput = {
        branchName: effectiveBranchName,
        baseAssetId: composition?.baseAssetId,
        baseBranchName,
        composeMode: isShadow ? 'file_overlay' : composeMode,
        branchRole: composition?.branchRole,
        autoSync: isShadow ? false : autoSync,
        preserveLocalOverlays,
        autoExtractL1: true,
        runInitialSync: false,
        slots: editableSlots.map((s, idx) => ({
          slot: s.slot,
          ordinal: idx,
          sourceKind: s.sourceKind,
          targetAssetId: s.targetAssetId,
          targetBranchName: s.targetBranchName ?? 'main',
          pinnedCommitId:
            s.trackingMode === 'pinned_commit'
              ? (s.pinnedCommitId ?? s.fallbackCommitId ?? null)
              : null,
          trackingMode: s.trackingMode ?? 'follow_branch',
          partOccurrenceId: s.partOccurrenceId,
          overlayPaths: s.overlayPaths ?? [],
          stripBaseMaterials: parseListText(s.stripText),
          allowTextureRewrite: s.allowTextureRewrite !== false,
          enabled: s.enabled !== false,
          notes: s.notes ?? '',
        })),
      };
      if (isRecipeDraftCustomized(recipeDraft) || hasAnyNonEmptyOverride) {
        payload.recipe = draftToRecipe(recipeDraft, slotOverrides, replaceKeys);
      }
      await onSaveComposition(payload);
      onClose();
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      setSavingConfig(false);
    }
  };

  const handleUnbind = async () => {
    if (!composition || !onDeleteComposition) return;
    setUnbinding(true);
    setActionError(null);
    try {
      await onDeleteComposition(composition.id);
      onClose();
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      setUnbinding(false);
    }
  };

  const allConflictsResolved =
    !preview || preview.conflicts.every((c) => Boolean(resolutions[c.relPath]));

  const driftMeta = composition
    ? driftStatusMeta(composition.driftStatus, composition.branchRole)
    : null;

  return (
    <ModalShell
      open={open}
      onClose={onClose}
      title={
        isShadow
          ? 'PMX 导出影子溯源与保护配置'
          : tab === 'sync'
            ? '同步素体与部件层'
            : '配置分支部件层'
      }
      subtitle={`${assetName} · 分支 ${effectiveBranchName || '—'}${
        composition ? ` ← ${isShadow ? '源 ' : '跟踪 '}${composition.baseBranchName}` : ''
      }`}
      icon={
        <div className="w-8 h-8 rounded-lg bg-emerald-500/15 border border-emerald-500/35 flex items-center justify-center">
          {tab === 'sync' ? (
            <RefreshCw className="w-4 h-4 text-emerald-400" />
          ) : (
            <SlidersHorizontal className="w-4 h-4 text-[#6EA5FF]" />
          )}
        </div>
      }
      maxWidthClass="max-w-3xl"
      footer={
        tab === 'sync' ? (
          <>
            <button
              type="button"
              onClick={onClose}
              disabled={syncing}
              className="h-8.5 px-3.5 rounded-lg bg-[#1D222E] hover:bg-[#252C3B] text-[12.5px] text-[#CBD3E1] transition cursor-pointer"
            >
              取消
            </button>
            <button
              type="button"
              disabled={!composition || syncing || previewLoading || !allConflictsResolved || isShadow}
              onClick={() => void handleExecuteSync()}
              className="h-8.5 px-4 rounded-lg bg-emerald-600 hover:bg-emerald-500 disabled:opacity-45 text-[12.5px] font-semibold text-white flex items-center gap-1.5 transition cursor-pointer"
            >
              {syncing ? (
                <Loader2 className="w-3.5 h-3.5 animate-spin" />
              ) : (
                <Sparkles className="w-3.5 h-3.5" />
              )}
              <span>{isShadow ? '禁止自动覆盖' : syncing ? '正在合成提交...' : '执行同步'}</span>
            </button>
          </>
        ) : (
          <div className="w-full flex items-center justify-between gap-2">
            <div>
              {composition && onDeleteComposition && (
                <button
                  type="button"
                  disabled={unbinding || savingConfig}
                  onClick={() => void handleUnbind()}
                  className="h-8.5 px-3 rounded-lg bg-rose-500/12 hover:bg-rose-500/22 border border-rose-500/35 text-[12px] text-rose-200 flex items-center gap-1.5 transition cursor-pointer"
                >
                  {unbinding ? (
                    <Loader2 className="w-3.5 h-3.5 animate-spin" />
                  ) : (
                    <Unlink className="w-3.5 h-3.5" />
                  )}
                  <span>解除派生绑定</span>
                </button>
              )}
            </div>
            <div className="flex items-center gap-2">
              <button
                type="button"
                onClick={onClose}
                disabled={savingConfig}
                className="h-8.5 px-3.5 rounded-lg bg-[#1D222E] hover:bg-[#252C3B] text-[12.5px] text-[#CBD3E1] transition cursor-pointer"
              >
                取消
              </button>
              <button
                type="button"
                disabled={savingConfig || !effectiveBranchName || hasInvalidPinnedSlot}
                onClick={() => void handleSaveConfig()}
                className="h-8.5 px-4 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-45 text-[12.5px] font-semibold text-white flex items-center gap-1.5 transition cursor-pointer"
              >
                {savingConfig && <Loader2 className="w-3.5 h-3.5 animate-spin" />}
                <span>{savingConfig ? '正在保存...' : '保存部件层配置'}</span>
              </button>
            </div>
          </div>
        )
      }
    >
      <div className="space-y-4">
        {/* Dual-mode tabs */}
        <div className="flex items-center justify-between gap-2 flex-wrap">
          <div className="inline-flex items-center p-0.5 rounded-lg bg-[#0F1218] border border-[#242B39]">
            <button
              type="button"
              disabled={!composition || isShadow}
              onClick={() => {
                setActionError(null);
                setTab('sync');
                if (composition && !preview) {
                  void loadPreview(composition.id, overrideMode || undefined);
                }
              }}
              className={`px-3 py-1 rounded-md text-[12px] font-medium transition cursor-pointer disabled:opacity-40 ${
                tab === 'sync'
                  ? 'bg-[#1D2F27] text-emerald-300'
                  : 'text-[#8B95A8] hover:text-white'
              }`}
            >
              同步预览与冲突解决
            </button>
            <button
              type="button"
              onClick={() => {
                setActionError(null);
                setTab('config');
              }}
              className={`px-3 py-1 rounded-md text-[12px] font-medium transition cursor-pointer ${
                tab === 'config'
                  ? 'bg-[#1D2A42] text-[#9CC0FF]'
                  : 'text-[#8B95A8] hover:text-white'
              }`}
            >
              配置分支部件层
            </button>
          </div>
          {driftMeta && (
            <span
              className={`inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full border text-[11px] font-medium ${driftMeta.badgeClass}`}
            >
              <span className={`w-2 h-2 rounded-full ${driftMeta.dotClass}`} />
              <span>{driftMeta.label}</span>
            </span>
          )}
        </div>

        {isShadow && (
          <div
            data-testid="branch-sync-shadow-guard"
            className="p-3 rounded-xl bg-violet-500/12 border border-violet-400/40 text-[12px] text-violet-100 flex items-start gap-2"
          >
            <ShieldAlert className="w-4 h-4 text-amber-300 shrink-0 mt-0.5" />
            <div>
              <strong>PMX 导出影子分支禁止自动覆盖</strong>：本分支为源工程的导出快照追踪分支，仅用于告警提醒（「源工程已更新·待重导 PMX」），不执行自动覆盖同步，以保护 PmxEditor 精调的刚体、物理与权重。请在手动重导后使用「登记重导并对齐源版本」或「重导后提交新快照」。
            </div>
          </div>
        )}

        {actionError && (
          <div
            role="alert"
            className="p-3 rounded-xl bg-rose-500/12 border border-rose-500/40 text-[12px] text-rose-200 flex items-start gap-2"
          >
            <AlertTriangle className="w-4 h-4 text-rose-400 shrink-0 mt-0.5" />
            <span>操作失败：{actionError}</span>
          </div>
        )}

        {/* Tab 1: Sync Preview & Conflict Resolution */}
        {tab === 'sync' && composition && (
          <div className="space-y-3.5">
            {/* Override compose mode + refresh preview */}
            <div className="flex flex-wrap items-center justify-between gap-2 p-2.5 rounded-xl bg-[#0F1218] border border-[#242B3A]">
              <div className="flex items-center gap-2 text-[12px] text-[#C8D1E2]">
                <GitBranch className="w-3.5 h-3.5 text-[#5E9BFF]" />
                <span className="font-mono-num">{composition.baseBranchName}</span>
                {preview && (
                  <>
                    <span className="text-[#6F798D]">
                      ({preview.oldBaseLabel || '初始'})
                    </span>
                    <ArrowRight className="w-3.5 h-3.5 text-emerald-400" />
                    <span className="font-mono-num text-emerald-300">
                      {preview.newBaseLabel || '最新'}
                    </span>
                  </>
                )}
              </div>
              <div className="flex items-center gap-2">
                <select
                  aria-label="合成模式覆盖"
                  value={overrideMode}
                  onChange={(e) => {
                    const next = e.target.value as BranchComposeMode | '';
                    setOverrideMode(next);
                    void loadPreview(composition.id, next || undefined);
                  }}
                  className="h-7 px-2 rounded-lg bg-[#161B24] border border-[#2B3446] text-[11.5px] text-[#DCE3F0]"
                >
                  <option value="">默认 ({composition.composeMode})</option>
                  {COMPOSE_MODE_OPTIONS.map((m) => (
                    <option key={m.value} value={m.value}>
                      {m.label}
                    </option>
                  ))}
                </select>
                <button
                  type="button"
                  disabled={previewLoading}
                  onClick={() => void loadPreview(composition.id, overrideMode || undefined)}
                  className="h-7 px-2.5 rounded-lg bg-[#1A202D] hover:bg-[#232B3C] border border-[#2C3547] text-[11.5px] text-[#CBD5E8] flex items-center gap-1 cursor-pointer"
                >
                  <RefreshCw className={`w-3 h-3 ${previewLoading ? 'animate-spin' : ''}`} />
                  <span>重新预览</span>
                </button>
              </div>
            </div>

            {previewLoading ? (
              <div className="py-10 flex items-center justify-center gap-2 text-[12.5px] text-[#8E99AD]">
                <Loader2 className="w-4 h-4 animate-spin text-emerald-400" />
                <span>正在计算素体三方差异与部件兼容性...</span>
              </div>
            ) : previewError ? (
              <div className="p-3.5 rounded-xl bg-rose-500/10 border border-rose-500/35 text-[12px] text-rose-200 flex items-start gap-2">
                <AlertTriangle className="w-4 h-4 text-rose-400 shrink-0 mt-0.5" />
                <span>预览失败：{previewError}</span>
              </div>
            ) : preview ? (
              <>
                {/* Desktop rebuild warning */}
                {preview.requiresDesktopRebuild && (
                  <div
                    data-testid="branch-sync-desktop-warning"
                    className="p-3 rounded-xl bg-cyan-500/10 border border-cyan-500/35 text-[12px] text-cyan-200 flex items-start gap-2"
                  >
                    <ShieldAlert className="w-4 h-4 text-cyan-400 shrink-0 mt-0.5" />
                    <div>
                      <strong>需要桌面端 Blender 重建 .blend</strong>：当前环境无法无头合成 `.blend`
                      工程文件；仍可同步 PMX 与非 `.blend` 资源，待回到 Windows 桌面端后补建工程。
                    </div>
                  </div>
                )}

                {/* Effective mode summary */}
                <div className="flex flex-wrap items-center gap-2 text-[11.5px]">
                  <span className="px-2 py-0.5 rounded bg-[#182132] border border-[#2D4063] text-[#9DC1FF]">
                    实际模式：{preview.effectiveComposeMode}
                  </span>
                  <span className="px-2 py-0.5 rounded bg-[#151A24] border border-[#262E3E] text-[#CBD4E5] font-mono-num">
                    变更文件 {preview.fileChanges.length}
                  </span>
                  <span className="px-2 py-0.5 rounded bg-[#151A24] border border-[#262E3E] text-[#CBD4E5] font-mono-num">
                    槽位更新 {preview.slotUpdates.filter((s) => s.changed).length}
                  </span>
                  {preview.conflicts.length > 0 && (
                    <span className="px-2 py-0.5 rounded bg-rose-500/15 border border-rose-500/35 text-rose-200 font-mono-num">
                      冲突 {preview.conflicts.length}
                    </span>
                  )}
                  {preview.exactRestoreEligible !== undefined && (
                    <span
                      data-testid="branch-sync-exact-eligible"
                      className={`px-2 py-0.5 rounded border text-[11px] font-medium ${
                        preview.exactRestoreEligible
                          ? 'bg-emerald-500/15 border-emerald-500/35 text-emerald-200'
                          : 'bg-slate-500/15 border-slate-500/35 text-slate-300'
                      }`}
                    >
                      {preview.exactRestoreEligible ? '支持无损精确还原' : '自由装配模式'}
                    </span>
                  )}
                </div>

                {/* Previous or latest exact-restore & consistency status */}
                {(() => {
                  const activeResult = externalSyncResult ?? localSyncResult;
                  const reportObj =
                    activeResult?.consistencyReport ??
                    ((composition.lastSyncReport?.consistencyReport as AssemblyConsistencyReport | undefined) ??
                      null);
                  const exactAttempted =
                    activeResult?.exactRestoreAttempted ??
                    Boolean(composition.lastSyncReport?.exactRestoreAttempted);
                  const exactVerified =
                    activeResult?.exactRestoreVerified ??
                    Boolean(composition.lastSyncReport?.exactRestoreVerified);
                  const fallbackReason =
                    activeResult?.fallbackReason ??
                    (typeof composition.lastSyncReport?.fallbackReason === 'string'
                      ? composition.lastSyncReport.fallbackReason
                      : null);
                  const srcHash =
                    activeResult?.sourceBlake3 ??
                    (typeof composition.lastSyncReport?.sourceBlake3 === 'string'
                      ? composition.lastSyncReport.sourceBlake3
                      : null);
                  const outHash =
                    activeResult?.outputBlake3 ??
                    (typeof composition.lastSyncReport?.outputBlake3 === 'string'
                      ? composition.lastSyncReport.outputBlake3
                      : null);

                  if (!exactAttempted && !reportObj) return null;
                  return (
                    <div
                      data-testid="branch-sync-verification-status"
                      className="p-2.5 rounded-xl bg-[#0F1218] border border-[#283449] space-y-1.5 text-[11.5px]"
                    >
                      {exactAttempted && (
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <span
                            className={`px-2 py-0.5 rounded border text-[10.5px] font-semibold ${
                              exactVerified
                                ? 'bg-emerald-500/15 border-emerald-500/35 text-emerald-300'
                                : 'bg-amber-500/15 border-amber-500/35 text-amber-200'
                            }`}
                          >
                            {exactVerified ? '上次精确还原校验通过' : '精确还原已回退'}
                          </span>
                          {srcHash && outHash && (
                            <span className="font-mono-num text-[10.5px] text-[#909CB2]">
                              源 {shortHash(srcHash, 8)} / 输出 {shortHash(outHash, 8)}
                            </span>
                          )}
                        </div>
                      )}
                      {fallbackReason && (
                        <div className="text-[11px] text-amber-200">
                          回退原因：{fallbackReason}
                        </div>
                      )}
                      {reportObj && (
                        <div className="flex flex-wrap items-center gap-2 text-[11px] text-[#B8C4DA]">
                          <span
                            className={`px-1.5 py-0.2 rounded border text-[10px] font-semibold ${
                              reportObj.passed
                                ? 'bg-emerald-500/15 border-emerald-500/35 text-emerald-300'
                                : 'bg-rose-500/15 border-rose-500/35 text-rose-300'
                            }`}
                          >
                            {reportObj.passed ? '一致性校验通过' : '一致性校验存在异常'}
                          </span>
                          <span className="font-mono-num">
                            驱动 {reportObj.driversChecked} (异常 {reportObj.brokenDrivers.length})
                          </span>
                          <span className="font-mono-num">
                            形态键异常 {reportObj.shapeKeyErrors.length}
                          </span>
                          <span className="font-mono-num">
                            姿态测试 {reportObj.poseChecks.length}
                          </span>
                        </div>
                      )}
                    </div>
                  );
                })()}

                {/* Warnings */}
                {preview.warnings.length > 0 && (
                  <div className="p-2.5 rounded-xl bg-amber-500/10 border border-amber-500/30 text-[11.5px] text-amber-200 space-y-1">
                    {preview.warnings.map((w, i) => (
                      <div key={i} className="flex items-start gap-1.5">
                        <AlertTriangle className="w-3.5 h-3.5 text-amber-400 shrink-0 mt-0.5" />
                        <span>{w}</span>
                      </div>
                    ))}
                  </div>
                )}

                {/* Conflicts per-file resolution */}
                {preview.conflicts.length > 0 && (
                  <div className="rounded-xl bg-[#11141B] border border-rose-500/35 overflow-hidden">
                    <div className="px-3 py-2 bg-rose-500/10 border-b border-rose-500/25 text-[12px] font-semibold text-rose-200">
                      检测到双方均改动的文件，请逐项选择保留来源
                    </div>
                    <div className="divide-y divide-[#1E232F]">
                      {preview.conflicts.map((conflict) => {
                        const choice = resolutions[conflict.relPath] ?? 'branch';
                        return (
                          <div
                            key={conflict.relPath}
                            className="px-3 py-2 flex flex-wrap items-center justify-between gap-2 text-[11.5px]"
                          >
                            <div className="min-w-0">
                              <div className="font-mono-num text-[#E9EEF7] truncate">
                                {conflict.relPath}
                              </div>
                              {conflict.reason && (
                                <div className="text-[10.5px] text-[#8E98AC]">
                                  {conflict.reason}
                                </div>
                              )}
                            </div>
                            <div className="inline-flex rounded-lg overflow-hidden border border-[#2C3548] shrink-0">
                              <button
                                type="button"
                                onClick={() =>
                                  setResolutions((prev) => ({
                                    ...prev,
                                    [conflict.relPath]: 'base',
                                  }))
                                }
                                className={`px-2.5 py-1 text-[11px] font-medium cursor-pointer transition ${
                                  choice === 'base'
                                    ? 'bg-[#4F8CFF] text-white'
                                    : 'bg-[#171C26] text-[#9BA6BA] hover:text-white'
                                }`}
                              >
                                采用素体 (base)
                              </button>
                              <button
                                type="button"
                                onClick={() =>
                                  setResolutions((prev) => ({
                                    ...prev,
                                    [conflict.relPath]: 'branch',
                                  }))
                                }
                                className={`px-2.5 py-1 text-[11px] font-medium cursor-pointer transition ${
                                  choice === 'branch'
                                    ? 'bg-emerald-600 text-white'
                                    : 'bg-[#171C26] text-[#9BA6BA] hover:text-white'
                                }`}
                              >
                                保留分支 (branch)
                              </button>
                            </div>
                          </div>
                        );
                      })}
                    </div>
                  </div>
                )}

                {/* File changes diff list */}
                <div className="rounded-xl bg-[#0F1218] border border-[#232936] overflow-hidden">
                  <div className="px-3 py-2 border-b border-[#1D2330] text-[11.5px] font-semibold text-[#C8D1E2] flex items-center justify-between">
                    <span>预计同步文件变更</span>
                    <span className="font-mono-num text-[10.5px] text-[#7D879B]">
                      {preview.fileChanges.length} 项
                    </span>
                  </div>
                  <div className="max-h-52 overflow-y-auto divide-y divide-[#1A1F29]">
                    {preview.fileChanges.length === 0 ? (
                      <div className="p-4 text-center text-[12px] text-[#7E899E] flex items-center justify-center gap-1.5">
                        <CheckCircle2 className="w-4 h-4 text-emerald-400" />
                        <span>无额外文件差异，执行同步将更新基线追踪记录</span>
                      </div>
                    ) : (
                      preview.fileChanges.map((fc, idx) => (
                        <div
                          key={`${fc.relPath}-${idx}`}
                          className="px-3 py-1.5 flex items-center justify-between gap-2 text-[11.5px]"
                        >
                          <span className="font-mono-num text-[#CBD4E5] truncate">
                            {fc.relPath}
                          </span>
                          <span
                            className={`px-1.5 py-0.2 rounded text-[10px] font-mono-num shrink-0 ${
                              fc.action === 'add' || fc.action === 'added'
                                ? 'bg-emerald-500/15 text-emerald-300'
                                : fc.action === 'remove' || fc.action === 'removed' || fc.action === 'conflict'
                                  ? 'bg-rose-500/15 text-rose-300'
                                  : fc.action === 'preserved_overlay'
                                    ? 'bg-purple-500/15 text-purple-200'
                                    : 'bg-amber-500/15 text-amber-200'
                            }`}
                          >
                            {fc.action}
                          </span>
                        </div>
                      ))
                    )}
                  </div>
                </div>

                {/* Sync commit note + cascade toggle */}
                <div className="grid grid-cols-1 md:grid-cols-2 gap-2.5">
                  <input
                    type="text"
                    value={syncMessage}
                    onChange={(e) => setSyncMessage(e.target.value)}
                    placeholder="可选：自定义同步提交说明..."
                    className="h-8.5 px-3 rounded-lg bg-[#0F1218] border border-[#2A3140] text-[12px] text-white placeholder:text-[#636C7E] focus:outline-none focus:border-[#4F8CFF]"
                  />
                  <label className="flex items-center justify-between px-3 rounded-lg bg-[#0F1218] border border-[#242B3A] text-[11.5px] text-[#CBD4E5] cursor-pointer">
                    <span>同步后级联更新下游自动跟随分支</span>
                    <input
                      type="checkbox"
                      checked={cascadeAutoSync}
                      onChange={(e) => setCascadeAutoSync(e.target.checked)}
                      className="accent-emerald-400 cursor-pointer"
                    />
                  </label>
                </div>

                {!supportsBlendAssembly && (
                  <div className="text-[11px] text-[#7E899E]">
                    提示：当前服务端未启用本地 Blender 装配，`.blend` 资产仅做文件覆盖或标记待桌面重建。
                  </div>
                )}
              </>
            ) : null}
          </div>
        )}

        {/* Tab 2: Configure Branch Composition Slots */}
        {tab === 'config' && (
          <div className="space-y-3.5">
            <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
              <div className="space-y-1">
                <label className="block text-[11.5px] font-medium text-[#C5CEDE]">
                  {isShadow ? '上游源分支（溯源只读）' : '上游素体 / 基准分支'}
                </label>
                <select
                  aria-label={isShadow ? '上游源分支（溯源只读）' : '上游素体 / 基准分支'}
                  disabled={isShadow}
                  value={baseBranchName}
                  onChange={(e) => setBaseBranchName(e.target.value)}
                  className="w-full h-8.5 px-2.5 rounded-lg bg-[#0F1218] border border-[#2A3140] font-mono-num text-[12px] text-white disabled:opacity-65 disabled:cursor-not-allowed"
                >
                  {upstreamBranchOptions.map((b) => (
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
                  {COMPOSE_MODE_OPTIONS.map((m) => (
                    <option key={m.value} value={m.value} className="bg-[#161A22]">
                      {m.label} — {m.desc}
                    </option>
                  ))}
                </select>
              </div>
            </div>

            <div className="grid grid-cols-1 md:grid-cols-2 gap-2.5">
              <label className="flex items-center justify-between p-2.5 rounded-xl bg-[#0F1218] border border-[#252C3A] text-[12px] text-[#DCE3F0] cursor-pointer">
                <span>保留分支本地覆盖层 (overlay)</span>
                <input
                  type="checkbox"
                  checked={preserveLocalOverlays}
                  onChange={(e) => setPreserveLocalOverlays(e.target.checked)}
                  className="accent-[#4F8CFF] cursor-pointer"
                />
              </label>
              <label
                className={`flex items-center justify-between p-2.5 rounded-xl bg-[#0F1218] border border-[#252C3A] text-[12px] text-[#DCE3F0] ${
                  isShadow ? 'opacity-60 cursor-not-allowed' : 'cursor-pointer'
                }`}
              >
                <span>
                  {isShadow ? '自动同步已锁定关闭（影子分支只告警）' : '素体更新时自动跟随同步'}
                </span>
                <input
                  type="checkbox"
                  disabled={isShadow}
                  checked={isShadow ? false : autoSync}
                  onChange={(e) => setAutoSync(e.target.checked)}
                  className="accent-emerald-400 cursor-pointer disabled:cursor-not-allowed"
                />
              </label>
            </div>

            {/* Bound Slots */}
            <div className="space-y-2">
              <div className="flex items-center justify-between text-[12px] font-medium text-[#CBD5E8]">
                <span className="flex items-center gap-1.5">
                  <Layers className="w-3.5 h-3.5 text-[#5E9BFF]" />
                  <span>已绑定部件层 ({editableSlots.length})</span>
                </span>
              </div>

              {editableSlots.length === 0 ? (
                <div className="p-3 rounded-xl bg-[#0F1218] border border-dashed border-[#2A3140] text-[11.5px] text-[#7D879B] text-center">
                  尚未绑定部件槽位，仍可作为纯覆盖层派生分支跟踪上游；或从下方衣柜添加部件。
                </div>
              ) : (
                <div className="space-y-2 max-h-48 overflow-y-auto pr-0.5">
                  {editableSlots.map((slot, idx) => (
                    <div
                      key={`${slot.slot}-${slot.partOccurrenceId ?? slot.targetAssetId ?? 's'}-${idx}`}
                      className="p-2.5 rounded-xl bg-[#0F1218] border border-[#252C3B] space-y-2"
                    >
                      <div className="flex items-center justify-between gap-2">
                        <div className="flex items-center gap-2 min-w-0">
                          <span className="px-1.5 py-0.5 rounded bg-[#1B2539] border border-[#324B7A] text-[#9CC0FF] text-[10px] font-semibold shrink-0">
                            {slotLabel(slot.slot, effectiveSlotDefs)}
                          </span>
                          <span className="text-[12px] font-medium text-[#EEF2F9] truncate">
                            {slot.displayName || slot.targetAssetId || slot.slot}
                          </span>
                          <span className="text-[10px] font-mono-num text-[#7D879B] shrink-0">
                            {slot.sourceKind === 'part_occurrence'
                              ? 'L1 自动提取'
                              : slot.sourceKind === 'branch_overlay'
                                ? '本地覆盖'
                                : 'L2 部件'}
                          </span>
                        </div>
                        <div className="flex items-center gap-1.5 shrink-0">
                          <select
                            aria-label="追踪策略"
                            value={slot.trackingMode ?? 'follow_branch'}
                            onChange={(e) => {
                              const mode = e.target.value as BranchSlotTrackingMode;
                              setEditableSlots((prev) =>
                                prev.map((item, i) =>
                                  i === idx
                                    ? {
                                        ...item,
                                        trackingMode: mode,
                                        pinnedCommitId:
                                          mode === 'pinned_commit'
                                            ? (item.pinnedCommitId ?? item.fallbackCommitId ?? null)
                                            : item.pinnedCommitId,
                                      }
                                    : item,
                                ),
                              );
                            }}
                            className="h-6.5 px-1.5 rounded bg-[#161B24] border border-[#2B3446] text-[11px] text-[#DCE3F0]"
                          >
                            <option value="follow_branch">跟随分支头</option>
                            <option value="pinned_commit">锁定提交</option>
                          </select>
                          <button
                            type="button"
                            onClick={() =>
                              setEditableSlots((prev) => prev.filter((_, i) => i !== idx))
                            }
                            className="p-1 rounded hover:bg-rose-500/15 text-[#7F899E] hover:text-rose-300 cursor-pointer"
                            title="移除此部件层"
                          >
                            <Trash2 className="w-3.5 h-3.5" />
                          </button>
                        </div>
                      </div>
                      <div className="grid grid-cols-1 md:grid-cols-2 gap-1.5">
                        <input
                          type="text"
                          value={slot.stripText}
                          onChange={(e) => {
                            const val = e.target.value;
                            setEditableSlots((prev) =>
                              prev.map((item, i) => (i === idx ? { ...item, stripText: val } : item)),
                            );
                          }}
                          placeholder="可选：剥离素体旧材质名（逗号分隔）"
                          className="w-full h-7 px-2 rounded bg-[#161B24] border border-[#252E3F] text-[11px] font-mono-num text-[#D5DDEC] placeholder:text-[#636C7E] focus:outline-none focus:border-[#4F8CFF]"
                        />
                        <input
                          type="text"
                          value={slot.hideText}
                          onChange={(e) => {
                            const val = e.target.value;
                            setEditableSlots((prev) =>
                              prev.map((item, i) => (i === idx ? { ...item, hideText: val } : item)),
                            );
                          }}
                          placeholder="可选：隐藏基础对象 (hideBaseObjects)"
                          className="w-full h-7 px-2 rounded bg-[#161B24] border border-[#252E3F] text-[11px] font-mono-num text-[#D5DDEC] placeholder:text-[#636C7E] focus:outline-none focus:border-[#4F8CFF]"
                        />
                      </div>
                      {slot.trackingMode === 'pinned_commit' && !slot.pinnedCommitId && (
                        <div
                          role="alert"
                          className="text-[11px] text-amber-300 flex items-center gap-1.5"
                        >
                          <AlertTriangle className="w-3.5 h-3.5 text-amber-400 shrink-0" />
                          <span>未找到可锁定的提交 ID，请改回「跟随分支头」或先同步上游。</span>
                        </div>
                      )}
                    </div>
                  ))}
                </div>
              )}
            </div>

            {/* Part picker from Wardrobe */}
            <div className="space-y-2 pt-2 border-t border-[#202634]">
              <div className="flex items-center justify-between gap-2">
                <span className="text-[11.5px] font-medium text-[#A9B5CA]">
                  从部件衣柜添加 (L2 独立部件 / L1 自动提取)
                </span>
                <div className="relative w-56">
                  <Search className="w-3.5 h-3.5 text-[#707A8E] absolute left-2.5 top-1/2 -translate-y-1/2" />
                  <input
                    type="text"
                    value={partSearch}
                    onChange={(e) => setPartSearch(e.target.value)}
                    placeholder="搜部件名称、槽位、角色..."
                    className="w-full h-7 pl-8 pr-2 rounded-lg bg-[#0F1218] border border-[#262D3B] text-[11.5px] text-white placeholder:text-[#636C7E] focus:outline-none focus:border-[#4F8CFF]"
                  />
                </div>
              </div>
              <div className="grid grid-cols-1 md:grid-cols-2 gap-1.5 max-h-40 overflow-y-auto">
                {filteredParts.length === 0 ? (
                  <div className="col-span-2 py-4 text-center text-[11.5px] text-[#788296]">
                    暂无可选部件，可先在「部件衣柜」或详情面板执行「索引部件」。
                  </div>
                ) : (
                  filteredParts.slice(0, 40).map((part) => (
                    <button
                      key={part.id}
                      type="button"
                      onClick={() => handleAddPartSlot(part)}
                      className="text-left px-2.5 py-2 rounded-lg bg-[#141820] hover:bg-[#1B2434] border border-[#232A38] hover:border-[#3A5380] transition flex items-center justify-between gap-2 cursor-pointer"
                    >
                      <div className="min-w-0">
                        <div className="text-[11.5px] font-medium text-[#E5ECF7] truncate">
                          {part.displayName || part.name}
                        </div>
                        <div className="text-[10px] text-[#7D879B] truncate">
                          {slotLabel(part.slot, effectiveSlotDefs)} · {part.level} · {part.assetName}
                        </div>
                      </div>
                      <span className="text-[11px] text-[#84B2FF] font-semibold shrink-0">+ 添加</span>
                    </button>
                  ))
                )}
              </div>
            </div>

            {/* Collapsible Declarative Assembly Recipe Editor */}
            {!isShadow && (
              <AssemblyRecipeEditor
                value={recipeDraft}
                onChange={setRecipeDraft}
                slotDefinitions={effectiveSlotDefs}
                compact={true}
                testId="branch-sync-recipe-editor"
              />
            )}
          </div>
        )}
      </div>
    </ModalShell>
  );
}
