import { lazy, Suspense, useEffect, useMemo, useState } from 'react';
import {
  AlertOctagon,
  AlertTriangle,
  Box,
  CheckCircle2,
  Clapperboard,
  Download,
  GitFork,
  HelpCircle,
  Layers,
  Loader2,
  Package,
  RefreshCw,
  Save,
  Search,
  ShieldAlert,
  Sparkles,
  Trash2,
  Wand2,
  X,
  XCircle,
} from 'lucide-react';
import { vaultApi } from '../api/vaultApi';
import type {
  AssemblyConsistencyReport,
  AssemblySlotInput,
  BuildAssemblyRequest,
  BuildAssemblyResponse,
  CompatStatusLevel,
  CreateAdaptationRequest,
  JobStatusRecord,
  MediaTrackItem,
  PartItem,
  PartSlot,
  PartSlotDefinition,
  Preview3dResponse,
  ResolveAssemblyRequest,
  ResolveAssemblyResponse,
  SaveAssemblyRequest,
  SavedAssemblySummary,
} from '../types/models';
import {
  createDefaultRecipeDraft,
  draftToRecipe,
  isRecipeDraftCustomized,
  type AssemblyRecipeDraft,
} from '../utils/assemblyRecipe';
import { formatBytes, formatCompactCount, formatNumber, shortHash } from '../utils/format';
import {
  ensurePartSlotRegistry,
  isSlotBase,
  isSlotMulti,
  normalizePartSlotKey,
  sortPartSlots,
} from '../utils/partSlots';
import { AssemblyRecipeEditor } from './AssemblyRecipeEditor';
import { slotLabel } from './PartsWardrobeView';

const LazyModelViewer3D = lazy(() => import('./ModelViewer3D'));

export interface OutfitBuilderViewProps {
  parts: PartItem[];
  initialSlots?: AssemblySlotInput[];
  resolved: ResolveAssemblyResponse | null;
  resolving: boolean;
  building: boolean;
  saving: boolean;
  adapting?: boolean;
  supportsBlendAssembly?: boolean;
  activeJob: JobStatusRecord | null;
  lastBuildResult: BuildAssemblyResponse | null;
  preview3d?: Preview3dResponse | null;
  availableTracks?: MediaTrackItem[];
  savedAssemblies?: SavedAssemblySummary[];
  savedAssembliesLoading?: boolean;
  targetCharacterAssets?: Array<{ assetId: string; name: string }>;
  slotDefinitions?: PartSlotDefinition[];
  onRefreshSavedAssemblies?: () => void;
  onSaveAsDerivedBranch?: (assetId: string, branchName: string, slots: AssemblySlotInput[]) => Promise<void> | void;
  onClearSlots?: () => void;
  onResolve: (req: ResolveAssemblyRequest) => Promise<void> | void;
  onSaveAssembly: (req: SaveAssemblyRequest) => Promise<void> | void;
  onBuildAssembly: (req: BuildAssemblyRequest) => Promise<void> | void;
  onCancelJob: (jobId: string) => Promise<void> | void;
  onCreateAdaptation?: (req: CreateAdaptationRequest) => Promise<void> | void;
  onLoadPreview?: () => Promise<void> | void;
}

function ConsistencySummaryCard({ report }: { report: AssemblyConsistencyReport }) {
  return (
    <div
      data-testid="outfit-consistency-report"
      className="px-2.5 py-2 rounded-lg bg-[#0F1218] border border-[#283449] space-y-1 text-[11px]"
    >
      <div className="flex items-center justify-between gap-2">
        <span className="font-semibold text-[#DDE4F0]">一致性复检 (Pass-2)</span>
        <span
          className={`px-1.5 py-0.2 rounded border text-[10px] font-semibold ${
            report.passed
              ? 'bg-emerald-500/15 border-emerald-500/35 text-emerald-300'
              : 'bg-rose-500/15 border-rose-500/35 text-rose-300'
          }`}
        >
          {report.passed ? '通过' : '发现异常'}
        </span>
      </div>
      <div className="flex flex-wrap gap-x-2.5 gap-y-0.5 font-mono-num text-[10.5px] text-[#9BA7BD]">
        <span>驱动 {report.driversChecked} (坏 {report.brokenDrivers.length})</span>
        <span>形态键异常 {report.shapeKeyErrors.length}</span>
        <span>姿态 {report.poseChecks.length}</span>
        {report.referenceParity && (
          <span>
            基准误差 {report.referenceParity.maxVertexDelta.toExponential(1)}
          </span>
        )}
      </div>
    </div>
  );
}

function compatBadgeMeta(status: CompatStatusLevel): {
  label: string;
  className: string;
  Icon: typeof CheckCircle2;
} {
  switch (status) {
    case 'compatible':
      return {
        label: '兼容',
        className: 'bg-emerald-500/15 border-emerald-500/35 text-emerald-300',
        Icon: CheckCircle2,
      };
    case 'needs_adaptation':
      return {
        label: '需要适配',
        className: 'bg-amber-500/15 border-amber-500/35 text-amber-300',
        Icon: AlertTriangle,
      };
    case 'incompatible':
      return {
        label: '不兼容',
        className: 'bg-rose-500/15 border-rose-500/35 text-rose-300',
        Icon: XCircle,
      };
    default:
      return {
        label: '未验证',
        className: 'bg-slate-500/15 border-slate-500/30 text-[#9DA8BC]',
        Icon: HelpCircle,
      };
  }
}

function CompatBadge({ status }: { status: CompatStatusLevel }) {
  const { label, className, Icon } = compatBadgeMeta(status);
  return (
    <span
      className={`inline-flex items-center gap-1 px-2 py-0.5 rounded-md border text-[11px] font-semibold ${className}`}
    >
      <Icon className="w-3 h-3 shrink-0" />
      <span>{label}</span>
    </span>
  );
}

function jobStatusBadge(status: JobStatusRecord['status']) {
  switch (status) {
    case 'succeeded':
      return { label: '已完成', cls: 'bg-emerald-500/15 border-emerald-500/35 text-emerald-300' };
    case 'failed':
      return { label: '失败', cls: 'bg-rose-500/15 border-rose-500/35 text-rose-300' };
    case 'cancelled':
      return { label: '已取消', cls: 'bg-slate-500/20 border-slate-500/35 text-[#AEB8CC]' };
    case 'queued':
      return { label: '排队中', cls: 'bg-sky-500/15 border-sky-500/35 text-sky-300' };
    default:
      return { label: '执行中', cls: 'bg-[#4F8CFF]/15 border-[#4F8CFF]/40 text-[#9EC2FF]' };
  }
}

export function OutfitBuilderView({
  parts,
  initialSlots,
  resolved,
  resolving,
  building,
  saving,
  adapting = false,
  supportsBlendAssembly = true,
  activeJob,
  lastBuildResult,
  preview3d,
  availableTracks = [],
  savedAssemblies = [],
  savedAssembliesLoading = false,
  targetCharacterAssets = [],
  slotDefinitions,
  onRefreshSavedAssemblies,
  onSaveAsDerivedBranch,
  onClearSlots,
  onResolve,
  onSaveAssembly,
  onBuildAssembly,
  onCancelJob,
  onCreateAdaptation,
  onLoadPreview,
}: OutfitBuilderViewProps) {
  const [slotRegistry, setSlotRegistry] = useState<PartSlotDefinition[]>(() =>
    ensurePartSlotRegistry(slotDefinitions),
  );
  const [recipeDraft, setRecipeDraft] = useState<AssemblyRecipeDraft>(() =>
    createDefaultRecipeDraft('body'),
  );
  const [builderMode, setBuilderMode] = useState<'outfit' | 'scene'>('outfit');
  const [outfitName, setOutfitName] = useState('自定义换装搭配');
  const [saveMessage, setSaveMessage] = useState('');
  const [activeSlot, setActiveSlot] = useState<PartSlot>('body');
  const [candidateQuery, setCandidateQuery] = useState('');
  const [showAllSlotCandidates, setShowAllSlotCandidates] = useState(false);
  const [show3dPreview, setShow3dPreview] = useState(false);
  const [showSavedDrawer, setShowSavedDrawer] = useState(false);
  const [showDerivePopover, setShowDerivePopover] = useState(false);
  const [deriveAssetId, setDeriveAssetId] = useState('');
  const [deriveBranchName, setDeriveBranchName] = useState('outfit/自定义搭配');
  const [derivingBranch, setDerivingBranch] = useState(false);
  const [deriveError, setDeriveError] = useState<string | null>(null);
  const [slots, setSlots] = useState<AssemblySlotInput[]>(() => initialSlots ?? []);
  const [selectedSceneTrackIds, setSelectedSceneTrackIds] = useState<string[]>(() =>
    availableTracks.map((t) => t.id),
  );

  // Sync external slot registry prop or fetch from API
  useEffect(() => {
    if (slotDefinitions) {
      setSlotRegistry(ensurePartSlotRegistry(slotDefinitions));
      return;
    }
    let active = true;
    void vaultApi
      .getPartSlots()
      .then((res) => {
        if (active) setSlotRegistry(ensurePartSlotRegistry(res.slots));
      })
      .catch(() => {
        // Fallback silently to built-in 11 slots
      });
    return () => {
      active = false;
    };
  }, [slotDefinitions]);

  const effectiveSlotDefs = useMemo(() => {
    const map = new Map<string, PartSlotDefinition>();
    for (const def of slotRegistry) {
      map.set(def.key, def);
    }
    for (const p of parts) {
      const k = normalizePartSlotKey(p.slot);
      if (k && !map.has(k)) {
        map.set(k, {
          key: k,
          label: p.slot,
          role: 'multi',
          keywords: [],
          defaultDrawOrder: 110,
          builtin: false,
        });
      }
    }
    for (const s of slots) {
      const k = normalizePartSlotKey(s.slot);
      if (k && !map.has(k)) {
        map.set(k, {
          key: k,
          label: s.slot,
          role: 'multi',
          keywords: [],
          defaultDrawOrder: 110,
          builtin: false,
        });
      }
    }
    return sortPartSlots(Array.from(map.values()));
  }, [slotRegistry, parts, slots]);

  const builderSlotKeys = useMemo(
    () => effectiveSlotDefs.map((s) => s.key),
    [effectiveSlotDefs],
  );

  // Sync external slot additions (e.g. "加入搭配" from PartsWardrobeView)
  useEffect(() => {
    if (!initialSlots || initialSlots.length === 0) return;
    setSlots(initialSlots);
  }, [initialSlots]);

  useEffect(() => {
    if (availableTracks.length > 0 && selectedSceneTrackIds.length === 0) {
      setSelectedSceneTrackIds(availableTracks.map((t) => t.id));
    }
  }, [availableTracks, selectedSceneTrackIds.length]);

  const buildResolveRequest = (
    nextSlots: AssemblySlotInput[],
    nameOverride?: string,
    recipeOverride?: AssemblyRecipeDraft,
  ): ResolveAssemblyRequest => {
    const draft = recipeOverride ?? recipeDraft;
    const req: ResolveAssemblyRequest = {
      name: (nameOverride ?? outfitName).trim() || '未命名换装搭配',
      slots: nextSlots,
      requestedOutputs: supportsBlendAssembly ? ['sources', 'pmx', 'blend'] : ['sources', 'pmx'],
    };
    if (isRecipeDraftCustomized(draft)) {
      req.recipe = draftToRecipe(draft);
    }
    return req;
  };

  // Trigger resolve whenever slots change
  const applySlotsAndResolve = (nextSlots: AssemblySlotInput[], nameOverride?: string) => {
    setSlots(nextSlots);
    if (nextSlots.length > 0) {
      void onResolve(buildResolveRequest(nextSlots, nameOverride));
    }
  };

  const handleSelectPart = (part: PartItem) => {
    const entry: AssemblySlotInput = {
      slot: part.slot,
      assetId: part.partAssetId || part.assetId,
      commitId: part.partCommitId || part.commitId,
      occurrenceId: part.occurrenceId ?? (part.partAssetId ? null : part.id),
      partAssetId: part.partAssetId ?? null,
      assetName: part.displayName || part.name,
      versionLabel: part.versionLabel,
      characterName: part.characterName,
      level: part.level,
    };

    const isSelected = slots.some(
      (s) => s.slot === entry.slot && s.assetId === entry.assetId && s.commitId === entry.commitId,
    );

    if (isSelected) {
      const next = slots.filter(
        (s) =>
          !(s.slot === entry.slot && s.assetId === entry.assetId && s.commitId === entry.commitId),
      );
      applySlotsAndResolve(next);
      return;
    }

    // Respect slot registry role: multi allows stacking multiple items; base/exclusive replaces
    const next = isSlotMulti(part.slot, effectiveSlotDefs)
      ? [...slots, entry]
      : [...slots.filter((s) => s.slot !== part.slot), entry];
    applySlotsAndResolve(next);
  };

  const handleRemoveSlot = (index: number) => {
    const next = slots.filter((_, i) => i !== index);
    applySlotsAndResolve(next);
  };

  const filteredCandidates = useMemo(() => {
    const q = candidateQuery.trim().toLowerCase();
    return parts.filter((p) => {
      if (p.excluded) return false;
      if (!showAllSlotCandidates && p.slot !== activeSlot) return false;
      if (!q) return true;
      return [p.displayName, p.name, p.assetName, p.characterName ?? '', ...p.tags]
        .join(' ')
        .toLowerCase()
        .includes(q);
    });
  }, [parts, activeSlot, candidateQuery, showAllSlotCandidates]);

  const slotCounts = useMemo(() => {
    const map = new Map<PartSlot, number>();
    for (const s of slots) {
      map.set(s.slot, (map.get(s.slot) ?? 0) + 1);
    }
    return map;
  }, [slots]);

  const compatibility = resolved?.compatibility ?? null;
  const overallCompat: CompatStatusLevel = compatibility?.overall ?? 'unverified';
  const isIncompatible = overallCompat === 'incompatible';
  const canBuildSources = slots.length > 0 && !building;
  const canBuildPmx =
    slots.length > 0 &&
    Boolean(resolved) &&
    !isIncompatible &&
    (resolved?.allowedOutputs.includes('pmx') ?? false) &&
    !building;
  const canBuildBlend =
    slots.length > 0 &&
    Boolean(resolved) &&
    !isIncompatible &&
    supportsBlendAssembly &&
    (resolved?.allowedOutputs.includes('blend') ?? false) &&
    !building;

  const bodySlot = slots.find((s) => isSlotBase(s.slot, effectiveSlotDefs));
  const crossCharSlot = slots.find(
    (s) =>
      !isSlotBase(s.slot, effectiveSlotDefs) &&
      bodySlot?.characterName &&
      s.characterName &&
      s.characterName !== bodySlot.characterName,
  );
  const showAdaptationCta =
    Boolean(onCreateAdaptation) &&
    (overallCompat === 'needs_adaptation' || Boolean(crossCharSlot));

  const isJobRunning =
    activeJob?.status === 'queued' || activeJob?.status === 'running';

  const verificationReport = lastBuildResult?.verificationReport ?? null;

  const handleSave = () => {
    if (slots.length === 0) return;
    const lockedTracks =
      builderMode === 'scene'
        ? availableTracks.filter((t) => selectedSceneTrackIds.includes(t.id))
        : undefined;
    const audioTrack = lockedTracks?.find((t) => t.trackKind === 'audio');
    const req: SaveAssemblyRequest = {
      kind: builderMode,
      name: outfitName.trim() || (builderMode === 'scene' ? '未命名演出工程' : '未命名换装搭配'),
      message: saveMessage.trim() || undefined,
      slots,
      tracks: lockedTracks,
      audioCommitId: audioTrack?.targetCommitId ?? null,
      audioFileId: audioTrack?.fileId ?? null,
    };
    if (isRecipeDraftCustomized(recipeDraft)) {
      req.recipe = draftToRecipe(recipeDraft);
    }
    void onSaveAssembly(req);
  };

  const handleBuild = (targetFormat: 'sources' | 'pmx' | 'blend') => {
    if (slots.length === 0) return;
    const req: BuildAssemblyRequest = {
      resolveRequest: buildResolveRequest(slots),
      targetFormat,
      saveAsAssetName: outfitName.trim() || undefined,
    };
    if (isRecipeDraftCustomized(recipeDraft)) {
      req.recipe = draftToRecipe(recipeDraft);
    }
    void onBuildAssembly(req);
  };

  const handleCreateAdaptationClick = () => {
    if (!onCreateAdaptation) return;
    const targetSlot = crossCharSlot ?? slots.find((s) => s.slot !== 'body') ?? slots[0];
    if (!targetSlot) return;
    void onCreateAdaptation({
      sourceAssetId: targetSlot.assetId,
      sourceCommitId: targetSlot.commitId,
      targetCharacter: bodySlot?.characterName || '目标角色',
      name: `${targetSlot.assetName ?? targetSlot.assetId} (${bodySlot?.characterName || '目标角色'} 适配版)`,
      notes: '由换装搭配器跨角色适配派生，等待骨架比例与权重校验',
    });
  };

  return (
    <section
      aria-label="换装搭配与演出工程视图"
      className="flex-1 min-w-0 flex flex-col bg-[#0F1115] overflow-hidden"
    >
      {/* Top Studio Bar */}
      <div className="px-4 py-3 bg-[#14171D] border-b border-[#242934] flex flex-wrap items-center justify-between gap-3 shrink-0">
        <div className="flex items-center gap-3 min-w-0">
          <div className="w-8 h-8 rounded-lg bg-[#4F8CFF]/15 border border-[#4F8CFF]/35 flex items-center justify-center shrink-0">
            <Wand2 className="w-4 h-4 text-[#78ADFF]" />
          </div>
          <div className="min-w-0">
            <div className="flex items-center gap-2">
              <h2 className="text-[14px] font-semibold text-[#F3F6FB]">
                换装搭配与 L3 装配台
              </h2>
              <div className="flex items-center gap-0.5 bg-[#0F1115] p-0.5 rounded-lg border border-[#242B39]">
                <button
                  type="button"
                  onClick={() => setBuilderMode('outfit')}
                  className={`px-2 py-0.5 rounded-md text-[11px] font-medium transition cursor-pointer ${
                    builderMode === 'outfit'
                      ? 'bg-[#253046] text-[#9CC0FF]'
                      : 'text-[#8B95A8] hover:text-white'
                  }`}
                >
                  换装搭配 (M7/M8)
                </button>
                <button
                  type="button"
                  onClick={() => setBuilderMode('scene')}
                  className={`px-2 py-0.5 rounded-md text-[11px] font-medium transition cursor-pointer flex items-center gap-1 ${
                    builderMode === 'scene'
                      ? 'bg-[#253046] text-[#9CC0FF]'
                      : 'text-[#8B95A8] hover:text-white'
                  }`}
                >
                  <Clapperboard className="w-3 h-3" />
                  <span>演出舞台 (M9)</span>
                </button>
              </div>
            </div>
            <p className="text-[11px] text-[#7D879B] truncate">
              所有槽位锁定至不可变 Commit 版本；冲突项自动阻止误装配，始终保留 L2 原件包安全下载
            </p>
          </div>
        </div>

        <div className="flex items-center gap-2 flex-wrap">
          <button
            type="button"
            onClick={() => {
              const next = !showSavedDrawer;
              setShowSavedDrawer(next);
              if (next && onRefreshSavedAssemblies) onRefreshSavedAssemblies();
            }}
            className="h-8 px-2.5 rounded-lg bg-[#1A202C] hover:bg-[#232B3A] border border-[#2C3547] text-[12px] text-[#DCE3F0] flex items-center gap-1.5 transition cursor-pointer"
          >
            <Layers className="w-3.5 h-3.5 text-[#8FB7FF]" />
            <span>已保存搭配 ({savedAssemblies.length})</span>
          </button>
          <input
            type="text"
            value={outfitName}
            onChange={(e) => setOutfitName(e.target.value)}
            placeholder={builderMode === 'scene' ? '演出工程名称...' : '换装搭配名称...'}
            aria-label="搭配名称"
            className="h-8 w-52 px-2.5 rounded-lg bg-[#0F1218] border border-[#2A3242] text-[12px] text-[#ECEEF2] placeholder:text-[#667085] focus:outline-none focus:border-[#4F8CFF]"
          />
          <button
            type="button"
            disabled={slots.length === 0 || resolving}
            onClick={() => void onResolve(buildResolveRequest(slots))}
            className="h-8 px-3 rounded-lg bg-[#1A202C] hover:bg-[#232B3A] disabled:opacity-40 border border-[#2C3547] text-[12px] text-[#DCE3F0] flex items-center gap-1.5 transition cursor-pointer"
          >
            <RefreshCw className={`w-3.5 h-3.5 text-[#7CA8FF] ${resolving ? 'animate-spin' : ''}`} />
            <span>{resolving ? '校验中...' : '校验兼容性'}</span>
          </button>
          {onSaveAsDerivedBranch && (
            <button
              type="button"
              disabled={slots.length === 0 || targetCharacterAssets.length === 0}
              onClick={() => {
                if (!showDerivePopover) {
                  const preferredAssetId =
                    (bodySlot?.assetId &&
                    targetCharacterAssets.some((a) => a.assetId === bodySlot.assetId)
                      ? bodySlot.assetId
                      : undefined) ??
                    targetCharacterAssets[0]?.assetId ??
                    '';
                  setDeriveAssetId(preferredAssetId);
                  setDeriveBranchName(
                    `outfit/${(outfitName || '自定义搭配').replace(/[\\/]/g, '-')}`,
                  );
                  setDeriveError(null);
                }
                setShowDerivePopover((v) => !v);
              }}
              className="h-8 px-3 rounded-lg bg-emerald-600/20 hover:bg-emerald-600/30 disabled:opacity-40 border border-emerald-500/40 text-[12px] font-medium text-emerald-200 flex items-center gap-1.5 transition cursor-pointer"
            >
              <GitFork className="w-3.5 h-3.5 text-emerald-400" />
              <span>保存为角色派生分支</span>
            </button>
          )}
          <button
            type="button"
            disabled={slots.length === 0 || saving}
            onClick={handleSave}
            className="h-8 px-3.5 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-40 text-[12px] font-semibold text-white flex items-center gap-1.5 transition cursor-pointer"
          >
            {saving ? <Loader2 className="w-3.5 h-3.5 animate-spin" /> : <Save className="w-3.5 h-3.5" />}
            <span>{builderMode === 'scene' ? '保存演出项目' : '保存搭配'}</span>
          </button>
        </div>
      </div>

      {/* Inline Saved Outfits Drawer */}
      {showSavedDrawer && (
        <div
          data-testid="saved-assemblies-drawer"
          className="px-4 py-2.5 bg-[#12161E] border-b border-[#242C3D] space-y-2 shrink-0"
        >
          <div className="flex items-center justify-between text-[11.5px] text-[#C5D0E4]">
            <span className="font-semibold">已保存搭配与演出工程</span>
            <button
              type="button"
              onClick={() => setShowSavedDrawer(false)}
              className="text-[#8892A6] hover:text-white cursor-pointer"
            >
              收起
            </button>
          </div>
          {savedAssembliesLoading ? (
            <div className="text-[11.5px] text-[#8A94A8] flex items-center gap-1.5 py-1">
              <Loader2 className="w-3.5 h-3.5 animate-spin" />
              <span>加载中...</span>
            </div>
          ) : savedAssemblies.length === 0 ? (
            <div className="text-[11.5px] text-[#7D879B] py-1">
              暂无已保存搭配。选择部件并点击「保存搭配」后即可在此处一键重新载入。
            </div>
          ) : (
            <div className="flex flex-wrap gap-2">
              {savedAssemblies.map((item) => (
                <button
                  key={item.assetId}
                  type="button"
                  onClick={() => {
                    const loadedSlots: AssemblySlotInput[] = item.slots.map((s) => ({
                      slot: s.slot as PartSlot,
                      assetId: s.assetId,
                      commitId: s.commitId,
                      assetName: s.assetName ?? s.assetId,
                      versionLabel: s.versionLabel ?? undefined,
                      characterName: s.characterName ?? undefined,
                      level: s.level ?? undefined,
                    }));
                    setOutfitName(item.name);
                    setBuilderMode(item.kind === 'scene' ? 'scene' : 'outfit');
                    applySlotsAndResolve(loadedSlots, item.name);
                    setShowSavedDrawer(false);
                  }}
                  className="text-left px-3 py-1.5 rounded-lg bg-[#181D27] hover:bg-[#222B3B] border border-[#2A3346] transition cursor-pointer"
                >
                  <div className="text-[12px] font-medium text-[#EEF2F9]">{item.name}</div>
                  <div className="text-[10.5px] font-mono-num text-[#8792A7]">
                    {item.latestVersionLabel} · {item.slots.length} 槽位 · {formatBytes(item.totalRawSize)}
                  </div>
                </button>
              ))}
            </div>
          )}
        </div>
      )}

      {/* Save as character derived branch bar */}
      {showDerivePopover && onSaveAsDerivedBranch && (
        <div
          data-testid="outfit-derive-branch-bar"
          className="px-4 py-2.5 bg-[#122019] border-b border-emerald-500/35 flex flex-wrap items-center gap-2 shrink-0"
        >
          <span className="text-[12px] font-medium text-emerald-200">目标角色：</span>
          <select
            value={deriveAssetId}
            onChange={(e) => setDeriveAssetId(e.target.value)}
            className="h-7.5 px-2 rounded-lg bg-[#0E1512] border border-emerald-500/35 text-[12px] text-white"
          >
            {targetCharacterAssets.map((a) => (
              <option key={a.assetId} value={a.assetId} className="bg-[#161A22]">
                {a.name}
              </option>
            ))}
          </select>
          <span className="text-[12px] font-medium text-emerald-200">派生分支名：</span>
          <input
            type="text"
            value={deriveBranchName}
            onChange={(e) => setDeriveBranchName(e.target.value)}
            placeholder="outfit/长上衣"
            className="h-7.5 w-48 px-2.5 rounded-lg bg-[#0E1512] border border-emerald-500/35 font-mono-num text-[12px] text-white"
          />
          <button
            type="button"
            disabled={derivingBranch || !deriveAssetId || !deriveBranchName.trim()}
            onClick={async () => {
              setDerivingBranch(true);
              setDeriveError(null);
              try {
                await onSaveAsDerivedBranch(deriveAssetId, deriveBranchName.trim(), slots);
                setShowDerivePopover(false);
              } catch (err) {
                setDeriveError(err instanceof Error ? err.message : String(err));
              } finally {
                setDerivingBranch(false);
              }
            }}
            className="h-7.5 px-3 rounded-lg bg-emerald-600 hover:bg-emerald-500 disabled:opacity-45 text-[12px] font-semibold text-white cursor-pointer"
          >
            {derivingBranch ? '创建中...' : '确认创建并绑定'}
          </button>
          <button
            type="button"
            onClick={() => {
              setDeriveError(null);
              setShowDerivePopover(false);
            }}
            className="h-7.5 px-2.5 rounded-lg bg-[#1A2420] text-[12px] text-[#A9BEB5] cursor-pointer"
          >
            取消
          </button>
          {deriveError && (
            <div
              role="alert"
              className="w-full text-[11.5px] text-rose-300 flex items-center gap-1.5 pt-0.5"
            >
              <AlertTriangle className="w-3.5 h-3.5 shrink-0 text-rose-400" />
              <span>{deriveError}</span>
            </div>
          )}
        </div>
      )}

      {/* Main 3-Column Studio Body */}
      <div className="flex-1 min-h-0 flex flex-col lg:flex-row overflow-hidden">
        {/* Left Column: Slot Selector & Candidate Wardrobe */}
        <aside className="w-full lg:w-[320px] shrink-0 bg-[#12151C] border-b lg:border-b-0 lg:border-r border-[#232834] flex flex-col overflow-hidden">
          <div className="p-3 border-b border-[#202531] space-y-2.5">
            <div className="text-[11px] font-semibold uppercase tracking-wider text-[#7A8499]">
              1. 选择槽位与部件候选
            </div>
            <div className="flex flex-wrap gap-1">
              {builderSlotKeys.map((slot) => {
                const count = slotCounts.get(slot) ?? 0;
                const active = !showAllSlotCandidates && activeSlot === slot;
                return (
                  <button
                    key={slot}
                    type="button"
                    onClick={() => {
                      setShowAllSlotCandidates(false);
                      setActiveSlot(slot);
                    }}
                    className={`px-2 py-1 rounded-md text-[11px] font-medium border flex items-center gap-1 transition cursor-pointer ${
                      active
                        ? 'bg-[#212D44] border-[#4F8CFF]/50 text-[#9EC2FF]'
                        : 'bg-[#171B24] border-[#262D3B] text-[#97A2B6] hover:text-white'
                    }`}
                  >
                    <span>{slotLabel(slot, effectiveSlotDefs)}</span>
                    {count > 0 && (
                      <span className="px-1 rounded bg-emerald-500/20 text-emerald-300 font-mono-num text-[10px]">
                        {count}
                      </span>
                    )}
                  </button>
                );
              })}
              <button
                type="button"
                onClick={() => setShowAllSlotCandidates((v) => !v)}
                className={`px-2 py-1 rounded-md text-[11px] font-medium border transition cursor-pointer ${
                  showAllSlotCandidates
                    ? 'bg-[#212D44] border-[#4F8CFF]/50 text-[#9EC2FF]'
                    : 'bg-[#171B24] border-[#262D3B] text-[#8A94A8] hover:text-white'
                }`}
              >
                全部候选
              </button>
            </div>

            <div className="relative">
              <Search className="w-3.5 h-3.5 text-[#707A8E] absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
              <input
                type="text"
                value={candidateQuery}
                onChange={(e) => setCandidateQuery(e.target.value)}
                placeholder="筛选部件、角色或来源..."
                className="w-full h-7.5 pl-8 pr-2.5 rounded-lg bg-[#0F1218] border border-[#262D3B] text-[12px] text-[#ECEEF2] placeholder:text-[#667085] focus:outline-none focus:border-[#4F8CFF]"
              />
            </div>
          </div>

          <div className="flex-1 overflow-y-auto p-2.5 space-y-1.5">
            {filteredCandidates.length === 0 ? (
              <div className="py-10 px-4 text-center rounded-xl bg-[#0F1218] border border-dashed border-[#252C3A] text-[12px] text-[#7D879B]">
                当前槽位暂无可选部件，可切换槽位或在「部件衣柜」先索引部件。
              </div>
            ) : (
              filteredCandidates.map((part) => {
                const candidateAssetId = part.partAssetId || part.assetId;
                const candidateCommitId = part.partCommitId || part.commitId;
                const selected = slots.some(
                  (s) =>
                    s.slot === part.slot &&
                    s.assetId === candidateAssetId &&
                    s.commitId === candidateCommitId,
                );
                const levelCls =
                  part.level === 'L3'
                    ? 'bg-emerald-500/15 border-emerald-500/35 text-emerald-300'
                    : part.level === 'L2'
                      ? 'bg-sky-500/15 border-sky-500/35 text-sky-300'
                      : 'bg-amber-500/15 border-amber-500/35 text-amber-300';

                return (
                  <button
                    key={part.id}
                    type="button"
                    onClick={() => handleSelectPart(part)}
                    className={`w-full text-left p-2.5 rounded-xl border transition cursor-pointer ${
                      selected
                        ? 'bg-[#1A2538] border-[#4F8CFF]/60 shadow-[inset_0_0_0_1px_rgba(79,140,255,0.25)]'
                        : 'bg-[#151922] border-[#232936] hover:border-[#344057] hover:bg-[#191F2B]'
                    }`}
                  >
                    <div className="flex items-start justify-between gap-2">
                      <div className="min-w-0">
                        <div className="text-[12.5px] font-medium text-[#EEF2F9] truncate">
                          {part.displayName || part.name}
                        </div>
                        <div className="text-[11px] text-[#838DA2] truncate mt-0.5">
                          {part.characterName ? `${part.characterName} · ` : ''}
                          {part.assetName} ({part.versionLabel})
                        </div>
                      </div>
                      <span
                        className={`px-1.5 py-0.5 rounded border text-[10px] font-mono-num font-semibold shrink-0 ${levelCls}`}
                      >
                        {part.level}
                      </span>
                    </div>
                    <div className="mt-2 flex items-center justify-between text-[10.5px] text-[#7D879C] font-mono-num">
                      <div className="flex items-center gap-1.5">
                        <span className="px-1.5 py-0.2 rounded bg-[#0F1218] border border-[#242B39] text-[#A9B5CA]">
                          {slotLabel(part.slot, effectiveSlotDefs)}
                        </span>
                        <span className="uppercase">{part.sourceFormat}</span>
                        <span>{formatCompactCount(part.vertexCount)} 顶点</span>
                      </div>
                      <span className={selected ? 'text-[#8AB4FF] font-semibold' : 'text-[#738099]'}>
                        {selected ? '已选入 ✓' : '+ 选入'}
                      </span>
                    </div>
                  </button>
                );
              })
            )}
          </div>
        </aside>

        {/* Center Column: Active Slot Stack + Optional 3D Preview + M9 Stage Tracks */}
        <div className="flex-1 min-w-0 overflow-y-auto p-4 space-y-4">
          {/* Active Slots Card */}
          <div className="rounded-xl bg-[#14171D] border border-[#242A36] p-4 space-y-3">
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <Layers className="w-4 h-4 text-[#78ADFF]" />
                <h3 className="text-[13px] font-semibold text-[#EEF2F9]">
                  已锁定搭配槽位 ({slots.length})
                </h3>
              </div>
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  onClick={() => {
                    const next = !show3dPreview;
                    setShow3dPreview(next);
                    if (next && !preview3d && onLoadPreview) {
                      void onLoadPreview();
                    }
                  }}
                  className="h-7 px-2.5 rounded-lg bg-[#1A202D] hover:bg-[#232B3C] border border-[#2E384D] text-[11.5px] text-[#C5D2EA] flex items-center gap-1.5 transition cursor-pointer"
                >
                  <Box className="w-3.5 h-3.5 text-[#7CA8FF]" />
                  <span>{show3dPreview ? '收起 3D 预览' : '展开 3D 预览'}</span>
                </button>
                {slots.length > 0 && (
                  <button
                    type="button"
                    onClick={() => {
                      setSlots([]);
                      onClearSlots?.();
                    }}
                    className="h-7 px-2 rounded-lg bg-[#1A1E28] hover:bg-rose-500/15 border border-[#293040] hover:border-rose-500/35 text-[11px] text-[#9AA4B8] hover:text-rose-300 transition cursor-pointer"
                  >
                    清空全部
                  </button>
                )}
              </div>
            </div>

            {slots.length === 0 ? (
              <div className="py-10 rounded-xl bg-[#0F1218] border border-dashed border-[#272F40] text-center space-y-1.5">
                <div className="text-[13px] font-medium text-[#CBD4E3]">尚未选择任何部件槽位</div>
                <p className="text-[11.5px] text-[#7B859A]">
                  在左侧先选择「素体 (body)」，再依次叠加发型、服装与饰品；系统将自动锁定版本并校验兼容性。
                </p>
              </div>
            ) : (
              <div className="grid grid-cols-1 md:grid-cols-2 gap-2">
                {slots.map((slotItem, idx) => (
                  <div
                    key={`${slotItem.slot}-${slotItem.assetId}-${slotItem.commitId}-${idx}`}
                    className="rounded-lg bg-[#0F1218] border border-[#252C3B] px-3 py-2.5 flex items-center justify-between gap-2"
                  >
                    <div className="min-w-0">
                      <div className="flex items-center gap-1.5">
                        <span className="px-1.5 py-0.5 rounded bg-[#1B2539] border border-[#324B7A] text-[#9CC0FF] text-[10px] font-semibold shrink-0">
                          {slotLabel(slotItem.slot, effectiveSlotDefs)}
                        </span>
                        {slotItem.level && (
                          <span className="px-1.5 py-0.5 rounded bg-[#1A1F2B] border border-[#2C3548] text-[#B8C4DA] text-[10px] font-mono-num shrink-0">
                            {slotItem.level}
                          </span>
                        )}
                        <span className="text-[12.5px] font-medium text-[#EEF2F9] truncate">
                          {slotItem.assetName || slotItem.assetId}
                        </span>
                      </div>
                      <div className="text-[11px] text-[#7F899E] font-mono-num mt-1 truncate">
                        {slotItem.characterName ? `${slotItem.characterName} · ` : ''}
                        版本 {slotItem.versionLabel || shortHash(slotItem.commitId, 8)}
                      </div>
                    </div>
                    <button
                      type="button"
                      onClick={() => handleRemoveSlot(idx)}
                      title="移除该槽位"
                      className="p-1.5 rounded-md hover:bg-rose-500/15 text-[#7F899E] hover:text-rose-300 transition cursor-pointer shrink-0"
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </button>
                  </div>
                ))}
              </div>
            )}

            {/* Optional Save Note */}
            <div className="pt-1 flex items-center gap-2">
              <span className="text-[11.5px] text-[#7E889C] shrink-0">版本备注：</span>
              <input
                type="text"
                value={saveMessage}
                onChange={(e) => setSaveMessage(e.target.value)}
                placeholder="可选：记录此次换装思路或舞台说明..."
                className="flex-1 h-7.5 px-2.5 rounded-lg bg-[#0F1218] border border-[#242B39] text-[12px] text-[#E4E9F2] placeholder:text-[#626B7E] focus:outline-none focus:border-[#4F8CFF]"
              />
            </div>

            {/* Collapsible Declarative Assembly Recipe */}
            <AssemblyRecipeEditor
              value={recipeDraft}
              onChange={(next) => {
                const baseSlotChanged = next.baseSlot !== recipeDraft.baseSlot;
                setRecipeDraft(next);
                if (baseSlotChanged && slots.length > 0) {
                  void onResolve(buildResolveRequest(slots, undefined, next));
                }
              }}
              slotDefinitions={effectiveSlotDefs}
              testId="outfit-recipe-editor"
            />
          </div>

          {/* Optional Lazy 3D Assembly Preview */}
          {show3dPreview && (
            <div className="rounded-xl bg-[#14171D] border border-[#242A36] overflow-hidden">
              <div className="px-3.5 py-2 border-b border-[#222835] flex items-center justify-between text-[11.5px] text-[#A9B5CA]">
                <span>3D 装配结构预览（可旋转缩放）</span>
                <span className="text-[10.5px] text-[#7D879B]">
                  仅作几何与槽位检视，非 MMD 物理实测
                </span>
              </div>
              <div className="h-[300px] w-full">
                {preview3d?.primary ? (
                  <Suspense
                    fallback={
                      <div className="h-full flex items-center justify-center gap-2 text-[12px] text-[#8D97AB]">
                        <Loader2 className="w-4 h-4 animate-spin text-[#5E9BFF]" />
                        <span>正在加载 3D 视口...</span>
                      </div>
                    }
                  >
                    <LazyModelViewer3D
                      mesh={preview3d.primary}
                      wireframe={false}
                      showBones={false}
                      showRigidBodies={false}
                      showHeatmap={false}
                      hiddenMaterials={{}}
                    />
                  </Suspense>
                ) : (
                  <div className="h-full flex items-center justify-center text-[12px] text-[#7A8499]">
                    当前组合暂无实时 3D 网格载荷，请先选择含 PMX 的基础素体或在资产库打开 3D 预览。
                  </div>
                )}
              </div>
            </div>
          )}

          {/* M9 Stage / Performance Multi-Track Lock Section */}
          {builderMode === 'scene' && (
            <div className="rounded-xl bg-[#14171D] border border-[#242A36] p-4 space-y-3">
              <div className="flex items-center justify-between">
                <div className="flex items-center gap-2">
                  <Clapperboard className="w-4 h-4 text-purple-400" />
                  <h3 className="text-[13px] font-semibold text-[#EEF2F9]">
                    演出工程轨道锁定 (M9 Scene)
                  </h3>
                </div>
                <span className="text-[11px] text-[#7D879B]">
                  已勾选 {selectedSceneTrackIds.length} / {availableTracks.length} 条轨道
                </span>
              </div>
              {availableTracks.length === 0 ? (
                <div className="p-3 rounded-lg bg-[#0F1218] border border-[#242A36] text-[12px] text-[#7E889C]">
                  当前暂无可绑定的动作/镜头/音频轨道，可先前往「动作音频」页配置并保存轨道。
                </div>
              ) : (
                <div className="space-y-1.5">
                  {availableTracks.map((trk) => {
                    const checked = selectedSceneTrackIds.includes(trk.id);
                    return (
                      <label
                        key={trk.id}
                        className="flex items-center justify-between gap-2 px-3 py-2 rounded-lg bg-[#0F1218] border border-[#242A37] hover:border-[#344057] cursor-pointer"
                      >
                        <div className="flex items-center gap-2.5 min-w-0">
                          <input
                            type="checkbox"
                            checked={checked}
                            onChange={() =>
                              setSelectedSceneTrackIds((prev) =>
                                prev.includes(trk.id)
                                  ? prev.filter((id) => id !== trk.id)
                                  : [...prev, trk.id],
                              )
                            }
                            className="accent-[#4F8CFF] cursor-pointer"
                          />
                          <span className="px-1.5 py-0.5 rounded bg-purple-500/15 border border-purple-500/30 text-purple-300 text-[10px] font-mono-num uppercase shrink-0">
                            {trk.trackKind}
                          </span>
                          <span className="text-[12px] text-[#E4E9F2] truncate">
                            {trk.trackName}
                          </span>
                        </div>
                        <span className="text-[11px] font-mono-num text-[#8792A7] shrink-0">
                          offset {trk.offsetUs} μs · {trk.fpsNum}/{trk.fpsDen}fps
                        </span>
                      </label>
                    );
                  })}
                </div>
              )}
            </div>
          )}

          {/* Locked Dependencies Manifest Table */}
          {resolved && resolved.dependencies.length > 0 && (
            <div className="rounded-xl bg-[#14171D] border border-[#242A36] p-4 space-y-2.5">
              <div className="flex items-center justify-between text-[12px]">
                <span className="font-semibold text-[#DDE4F0]">
                  已锁定版本依赖 ({resolved.dependencies.length} 项)
                </span>
                <span className="font-mono-num text-[11px] text-[#8E99AD]">
                  总计 {formatBytes(resolved.totalBytes)}
                  {resolved.manifestHash ? ` · 清单 ${shortHash(resolved.manifestHash, 8)}` : ''}
                </span>
              </div>
              <div className="divide-y divide-[#1E232F] rounded-lg bg-[#0F1218] border border-[#222835] overflow-hidden">
                {resolved.dependencies.map((dep, idx) => (
                  <div
                    key={`${dep.assetId}-${dep.commitId}-${idx}`}
                    className="px-3 py-2 flex items-center justify-between gap-2 text-[11.5px]"
                  >
                    <div className="flex items-center gap-2 min-w-0">
                      <span className="px-1.5 py-0.2 rounded bg-[#1A202D] text-[#98A6BE] text-[10px] shrink-0">
                        {dep.role}
                      </span>
                      <span className="text-[#DCE3F0] truncate">{dep.assetName}</span>
                    </div>
                    <span className="font-mono-num text-[11px] text-[#7D879B] shrink-0">
                      {dep.versionLabel || shortHash(dep.commitId, 7)} · {formatBytes(dep.rawSize)}
                    </span>
                  </div>
                ))}
              </div>
            </div>
          )}
        </div>

        {/* Right Column: Compatibility Matrix, Issues, Build Actions & Active Job */}
        <aside className="w-full lg:w-[376px] shrink-0 bg-[#12151C] border-t lg:border-t-0 lg:border-l border-[#232834] flex flex-col overflow-y-auto p-3.5 space-y-3.5">
          {/* Compatibility Matrix */}
          <div className="rounded-xl bg-[#161A22] border border-[#262D3B] p-3.5 space-y-3">
            <div className="flex items-center justify-between gap-2">
              <span className="text-[12.5px] font-semibold text-[#EEF2F9]">
                2. 兼容性检测矩阵
              </span>
              <CompatBadge status={overallCompat} />
            </div>

            <div className="grid grid-cols-2 gap-2">
              {(
                [
                  ['骨架', compatibility?.rig ?? 'unverified'],
                  ['贴图', compatibility?.textures ?? 'unverified'],
                  ['几何', compatibility?.geometry ?? 'unverified'],
                  ['动作', compatibility?.motion ?? 'unverified'],
                ] as Array<[string, CompatStatusLevel]>
              ).map(([label, status]) => (
                <div
                  key={label}
                  className="rounded-lg bg-[#0F1218] border border-[#232A37] px-2.5 py-2 flex items-center justify-between"
                >
                  <span className="text-[11.5px] text-[#9CA7BB]">{label}</span>
                  <CompatBadge status={status} />
                </div>
              ))}
            </div>

            {/* Issues & Conflicts */}
            {compatibility && compatibility.issues.length > 0 && (
              <div className="space-y-2 pt-1">
                <div className="text-[11px] font-semibold text-[#8E98AC]">
                  冲突与提示 ({compatibility.issues.length})
                </div>
                {compatibility.issues.map((issue, idx) => {
                  const isErr = issue.severity === 'error';
                  const isWarn = issue.severity === 'warning';
                  return (
                    <div
                      key={`${issue.code}-${idx}`}
                      className={`rounded-lg border p-2.5 space-y-1 text-[11.5px] ${
                        isErr
                          ? 'bg-rose-500/10 border-rose-500/35 text-rose-200'
                          : isWarn
                            ? 'bg-amber-500/10 border-amber-500/35 text-amber-200'
                            : 'bg-sky-500/10 border-sky-500/30 text-sky-200'
                      }`}
                    >
                      <div className="flex items-start gap-1.5">
                        {isErr ? (
                          <AlertOctagon className="w-3.5 h-3.5 text-rose-400 shrink-0 mt-0.5" />
                        ) : (
                          <AlertTriangle className="w-3.5 h-3.5 text-amber-400 shrink-0 mt-0.5" />
                        )}
                        <div className="min-w-0">
                          <div className="font-medium leading-snug">{issue.message}</div>
                          {issue.fixHint && (
                            <div className="text-[11px] opacity-85 mt-0.5 leading-snug">
                              建议：{issue.fixHint}
                            </div>
                          )}
                        </div>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}

            {/* Cross-Character Adaptation Action (M9) */}
            {showAdaptationCta && (
              <button
                type="button"
                disabled={adapting}
                onClick={handleCreateAdaptationClick}
                className="w-full h-8 px-3 rounded-lg bg-amber-500/15 hover:bg-amber-500/22 disabled:opacity-45 border border-amber-500/40 text-[12px] font-medium text-amber-200 flex items-center justify-center gap-1.5 transition cursor-pointer"
              >
                {adapting ? (
                  <Loader2 className="w-3.5 h-3.5 animate-spin" />
                ) : (
                  <GitFork className="w-3.5 h-3.5 text-amber-400" />
                )}
                <span>创建跨角色适配版 (M9)</span>
              </button>
            )}
          </div>

          {/* Output Actions (L2 Always Safe vs L3 Gated) */}
          <div className="rounded-xl bg-[#161A22] border border-[#262D3B] p-3.5 space-y-2.5">
            <div className="text-[12.5px] font-semibold text-[#EEF2F9]">
              3. 导出原件包或生成 L3 装配模型
            </div>

            {/* L2 Safe Source Pack — ALWAYS enabled when slots > 0 */}
            <button
              type="button"
              disabled={!canBuildSources}
              onClick={() => handleBuild('sources')}
              title="将所有已锁定版本的部件原件与清单打包下载（即使 L3 不兼容也可安全导出）"
              className="w-full h-9 px-3 rounded-lg bg-emerald-500/15 hover:bg-emerald-500/24 disabled:opacity-40 disabled:cursor-not-allowed border border-emerald-500/40 text-[12px] font-semibold text-emerald-200 flex items-center justify-center gap-2 transition cursor-pointer"
            >
              <Package className="w-4 h-4 text-emerald-400" />
              <span>下载 L2 原件包</span>
            </button>

            {/* L3 Verified PMX Assembly */}
            <button
              type="button"
              disabled={!canBuildPmx}
              onClick={() => handleBuild('pmx')}
              title={
                isIncompatible
                  ? '存在不兼容冲突，已禁止生成 L3 PMX 装配模型，请先解决冲突或下载 L2 原件包'
                  : '合并 PMX 网格、重映射材质与贴图，并经 libMMD 独立结构校验'
              }
              className="w-full h-9 px-3 rounded-lg bg-[#1A2842] hover:bg-[#233659] disabled:opacity-35 disabled:cursor-not-allowed border border-[#3B5E99] text-[12px] font-semibold text-[#B4D1FF] flex items-center justify-center gap-2 transition cursor-pointer"
            >
              <Sparkles className="w-4 h-4 text-[#6EA5FF]" />
              <span>生成 L3 装配模型 (PMX)</span>
            </button>

            {/* L3 Verified Blender Assembly */}
            <button
              type="button"
              disabled={!canBuildBlend}
              onClick={() => handleBuild('blend')}
              title={
                !supportsBlendAssembly
                  ? '当前节点未配置本地 Blender 5.x，不支持 .blend 自动装配'
                  : isIncompatible
                    ? '存在不兼容冲突，已禁止生成 L3 Blend 装配工程'
                    : '通过本地 Blender 5.x 无头工作器构建带骨架绑定的 .blend 装配工程'
              }
              className="w-full h-9 px-3 rounded-lg bg-[#231B33] hover:bg-[#2E2344] disabled:opacity-35 disabled:cursor-not-allowed border border-purple-500/40 text-[12px] font-semibold text-purple-200 flex items-center justify-center gap-2 transition cursor-pointer"
            >
              <Box className="w-4 h-4 text-purple-400" />
              <span>生成 L3 装配模型 (BL)</span>
            </button>

            {isIncompatible && (
              <div
                data-testid="outfit-l3-blocked-notice"
                className="flex items-start gap-1.5 px-2.5 py-2 rounded-lg bg-rose-500/10 border border-rose-500/30 text-[11px] text-rose-200"
              >
                <ShieldAlert className="w-3.5 h-3.5 text-rose-400 shrink-0 mt-0.5" />
                <span>
                  检测到不兼容项，已锁定 L3 自动装配按钮以避免损坏骨骼或权重；仍可安全使用「下载 L2 原件包」。
                </span>
              </div>
            )}
          </div>

          {/* Active Job Progress & Cancel Panel */}
          {activeJob && (
            <div
              data-testid="outfit-job-panel"
              className="rounded-xl bg-[#161A22] border border-[#2A3346] p-3.5 space-y-2.5"
            >
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-2 min-w-0">
                  {isJobRunning && <Loader2 className="w-3.5 h-3.5 animate-spin text-[#5E9BFF]" />}
                  <span className="text-[12px] font-semibold text-[#EEF2F9] truncate">
                    构建任务 · {shortHash(activeJob.id, 10)}
                  </span>
                </div>
                <span
                  className={`px-2 py-0.5 rounded border text-[10.5px] font-semibold shrink-0 ${
                    jobStatusBadge(activeJob.status).cls
                  }`}
                >
                  {jobStatusBadge(activeJob.status).label}
                </span>
              </div>

              <div className="space-y-1">
                <div className="flex items-center justify-between text-[11px] text-[#9BA6BA]">
                  <span className="truncate">{activeJob.stage || '处理中'}</span>
                  <span className="font-mono-num">{Math.round(activeJob.progress)}%</span>
                </div>
                <div className="h-1.5 rounded-full bg-[#0E1117] overflow-hidden border border-[#232A38]">
                  <div
                    className={`h-full transition-all ${
                      activeJob.status === 'failed'
                        ? 'bg-rose-500'
                        : activeJob.status === 'cancelled'
                          ? 'bg-slate-500'
                          : activeJob.status === 'succeeded'
                            ? 'bg-emerald-400'
                            : 'bg-[#4F8CFF]'
                    }`}
                    style={{ width: `${Math.min(100, Math.max(0, activeJob.progress))}%` }}
                  />
                </div>
              </div>

              {activeJob.message && (
                <div className="text-[11.5px] text-[#B8C2D6] leading-snug">{activeJob.message}</div>
              )}

              {activeJob.errorDetail && (
                <div className="p-2 rounded-lg bg-rose-500/10 border border-rose-500/30 text-[11px] text-rose-200 font-mono-num break-all">
                  {activeJob.errorCode ? `[${activeJob.errorCode}] ` : ''}
                  {activeJob.errorDetail}
                </div>
              )}

              <div className="flex items-center gap-2 pt-0.5">
                {isJobRunning && (
                  <button
                    type="button"
                    onClick={() => void onCancelJob(activeJob.id)}
                    className="h-7.5 px-3 rounded-lg bg-rose-500/15 hover:bg-rose-500/25 border border-rose-500/40 text-[11.5px] font-semibold text-rose-200 flex items-center gap-1.5 transition cursor-pointer"
                  >
                    <X className="w-3.5 h-3.5" />
                    <span>取消任务</span>
                  </button>
                )}
                {activeJob.downloadUrl && activeJob.status === 'succeeded' && (
                  <a
                    href={activeJob.downloadUrl}
                    target="_blank"
                    rel="noreferrer"
                    className="h-7.5 px-3 rounded-lg bg-emerald-500/18 hover:bg-emerald-500/28 border border-emerald-500/40 text-[11.5px] font-semibold text-emerald-200 inline-flex items-center gap-1.5 transition"
                  >
                    <Download className="w-3.5 h-3.5" />
                    <span>下载构建产物</span>
                  </a>
                )}
              </div>
            </div>
          )}

          {/* Independent Verification Report Card */}
          {verificationReport && (
            <div className="rounded-xl bg-[#161A22] border border-[#262D3B] p-3.5 space-y-2">
              <div className="flex items-center justify-between gap-2">
                <span className="text-[12px] font-semibold text-[#EEF2F9]">
                  独立结构校验报告
                </span>
                <span
                  className={`px-2 py-0.5 rounded border text-[10.5px] font-semibold ${
                    verificationReport.ok
                      ? 'bg-emerald-500/15 border-emerald-500/35 text-emerald-300'
                      : 'bg-rose-500/15 border-rose-500/35 text-rose-300'
                  }`}
                >
                  {verificationReport.ok ? '结构校验通过' : '校验未通过'}
                </span>
              </div>

              <div className="grid grid-cols-3 gap-1.5 text-center font-mono-num">
                <div className="rounded-lg bg-[#0F1218] border border-[#232A38] py-1.5 px-2">
                  <div className="text-[10px] text-[#7D879B]">顶点</div>
                  <div className="text-[12px] text-[#E6ECF7] font-semibold">
                    {verificationReport.vertexCount != null
                      ? formatNumber(verificationReport.vertexCount)
                      : '—'}
                  </div>
                </div>
                <div className="rounded-lg bg-[#0F1218] border border-[#232A38] py-1.5 px-2">
                  <div className="text-[10px] text-[#7D879B]">骨骼</div>
                  <div className="text-[12px] text-[#E6ECF7] font-semibold">
                    {verificationReport.boneCount != null
                      ? formatNumber(verificationReport.boneCount)
                      : '—'}
                  </div>
                </div>
                <div className="rounded-lg bg-[#0F1218] border border-[#232A38] py-1.5 px-2">
                  <div className="text-[10px] text-[#7D879B]">材质</div>
                  <div className="text-[12px] text-[#E6ECF7] font-semibold">
                    {verificationReport.materialCount != null
                      ? formatNumber(verificationReport.materialCount)
                      : '—'}
                  </div>
                </div>
              </div>

              {verificationReport.engine && (
                <div className="text-[11px] text-[#8E99AD] font-mono-num">
                  校验引擎：{verificationReport.engine}
                </div>
              )}

              {(verificationReport.missingTextures?.length ?? 0) > 0 && (
                <div className="text-[11px] text-rose-300">
                  缺失贴图：{verificationReport.missingTextures!.join(', ')}
                </div>
              )}

              {verificationReport.exactRestoreAttempted && (
                <div
                  data-testid="outfit-exact-restore-badge"
                  className={`px-2.5 py-1.5 rounded-lg border text-[11px] space-y-0.5 ${
                    verificationReport.exactRestoreVerified
                      ? 'bg-emerald-500/12 border-emerald-500/35 text-emerald-200'
                      : 'bg-amber-500/12 border-amber-500/35 text-amber-200'
                  }`}
                >
                  <div className="font-semibold">
                    {verificationReport.exactRestoreVerified
                      ? '无损精确还原校验通过 (exactRestoreVerified)'
                      : '精确还原未完全一致，已按策略处理'}
                  </div>
                  {verificationReport.sourceBlake3 && verificationReport.outputBlake3 && (
                    <div className="font-mono-num text-[10.5px] opacity-85">
                      源 {shortHash(verificationReport.sourceBlake3, 8)} / 输出{' '}
                      {shortHash(verificationReport.outputBlake3, 8)}
                    </div>
                  )}
                  {verificationReport.fallbackReason && (
                    <div className="text-[10.5px] opacity-90">
                      回退原因：{verificationReport.fallbackReason}
                    </div>
                  )}
                </div>
              )}

              {verificationReport.consistencyReport && (
                <ConsistencySummaryCard report={verificationReport.consistencyReport} />
              )}

              <div className="px-2.5 py-1.5 rounded-lg bg-amber-500/10 border border-amber-500/25 text-[11px] text-amber-200">
                {verificationReport.physicsVerified
                  ? '物理模拟状态：已验证'
                  : '物理模拟：未自动验证（仅覆盖结构/贴图/名称检查，请在 MMD / PmxEditor 实测穿模与刚体）'}
              </div>

              {lastBuildResult?.downloadUrl && (
                <a
                  href={lastBuildResult.downloadUrl}
                  target="_blank"
                  rel="noreferrer"
                  className="w-full h-8 px-3 rounded-lg bg-emerald-500/15 hover:bg-emerald-500/25 border border-emerald-500/35 text-[12px] font-semibold text-emerald-200 flex items-center justify-center gap-1.5 transition"
                >
                  <Download className="w-3.5 h-3.5" />
                  <span>下载装配产物</span>
                </a>
              )}
            </div>
          )}
        </aside>
      </div>
    </section>
  );
}
