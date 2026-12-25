import { useEffect, useMemo, useState } from 'react';
import {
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
import type {
  BranchComposeMode,
  BranchCompositionSlotInput,
  CreateRefRequest,
  GraphCommitNode,
  PartItem,
  RefKind,
  UpsertBranchCompositionInput,
} from '../../types/models';
import { formatExactTime } from '../../utils/format';
import { slotLabel } from '../PartsWardrobeView';
import { ModalShell } from './ModalShell';

interface CreateBranchModalProps {
  open: boolean;
  onClose: () => void;
  assetName: string;
  baseCommit: GraphCommitNode | null;
  existingNames?: string[];
  availableBaseBranches?: string[];
  parts?: PartItem[];
  preselectedPart?: PartItem | null;
  initialMode?: 'plain' | 'composed';
  submitting: boolean;
  onSubmit: (req: CreateRefRequest) => Promise<void>;
  onSubmitComposed?: (req: UpsertBranchCompositionInput) => Promise<void>;
}

interface DraftComposedSlot extends BranchCompositionSlotInput {
  displayName: string;
  levelLabel: string;
}

export function CreateBranchModal({
  open,
  onClose,
  assetName,
  baseCommit,
  existingNames = [],
  availableBaseBranches = [],
  parts = [],
  preselectedPart = null,
  initialMode = 'plain',
  submitting,
  onSubmit,
  onSubmitComposed,
}: CreateBranchModalProps) {
  const [branchMode, setBranchMode] = useState<'plain' | 'composed'>('plain');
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

  const supportsComposed = Boolean(onSubmitComposed);

  const baseBranchOptions = useMemo(() => {
    const set = new Set<string>(['main', ...availableBaseBranches]);
    if (baseCommit?.branchName) set.add(baseCommit.branchName);
    return Array.from(set);
  }, [availableBaseBranches, baseCommit?.branchName]);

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
    if (existingNames.includes(val)) {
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

    if (branchMode === 'composed' && onSubmitComposed) {
      try {
        await onSubmitComposed({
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
            stripBaseMaterials: s.stripBaseMaterials ?? [],
            allowTextureRewrite: s.allowTextureRewrite !== false,
            enabled: true,
            notes: s.notes ?? '',
          })),
        });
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
        branchMode === 'composed'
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
            branchMode === 'composed'
              ? 'bg-emerald-500/15 border-emerald-500/35'
              : 'bg-[#4F8CFF]/15 border-[#4F8CFF]/35'
          }`}
        >
          {branchMode === 'composed' ? (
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
              branchMode === 'composed'
                ? 'bg-emerald-600 hover:bg-emerald-500'
                : 'bg-[#4F8CFF] hover:bg-[#6299FF]'
            }`}
          >
            {submitting && <Loader2 className="w-3.5 h-3.5 animate-spin" />}
            <span>
              {submitting
                ? branchMode === 'composed'
                  ? '正在创建派生分支...'
                  : '正在写入指针...'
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
        {/* Dual-mode segmented toggle */}
        {supportsComposed && (
          <div className="grid grid-cols-2 p-1 rounded-xl bg-[#0E1117] border border-[#242B3A] gap-1">
            <button
              type="button"
              onClick={() => setBranchMode('plain')}
              className={`h-8 rounded-lg text-[12px] font-medium flex items-center justify-center gap-1.5 transition cursor-pointer ${
                branchMode === 'plain'
                  ? 'bg-[#1C2A44] text-[#A4C7FF]'
                  : 'text-[#8B95A8] hover:text-white'
              }`}
            >
              <GitBranch className="w-3.5 h-3.5" />
              <span>普通分支 (0 字节)</span>
            </button>
            <button
              type="button"
              onClick={() => {
                setBranchMode('composed');
                setKind('branch');
              }}
              className={`h-8 rounded-lg text-[12px] font-medium flex items-center justify-center gap-1.5 transition cursor-pointer ${
                branchMode === 'composed'
                  ? 'bg-[#173026] text-emerald-300'
                  : 'text-[#8B95A8] hover:text-white'
              }`}
            >
              <Layers className="w-3.5 h-3.5" />
              <span>部件派生分支</span>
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
        ) : (
          <div className="p-3 rounded-xl bg-emerald-500/10 border border-emerald-500/30 text-[12px] text-emerald-100/90 leading-relaxed">
            <strong>跟随素体自动派生</strong>：绑定上游素体分支与发型/服装部件层；当上游素体更新时，系统自动检测漂移并支持一键或自动同步合成新版本。
          </div>
        )}

        {/* Name Input */}
        <div className="space-y-1.5">
          <label className="block text-[12px] font-medium text-[#C5CEDE]">
            {branchMode === 'composed' || kind === 'branch' ? '新分支名称' : '标签名称'}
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
              branchMode === 'composed'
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
            {(branchMode === 'composed'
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
                <div className="flex flex-wrap gap-1.5">
                  {selectedSlots.map((slot, idx) => (
                    <span
                      key={`${slot.slot}-${slot.targetAssetId ?? slot.partOccurrenceId ?? idx}`}
                      className="inline-flex items-center gap-1.5 px-2 py-1 rounded-lg bg-[#162335] border border-[#2E4870] text-[11.5px] text-[#CFE2FF]"
                    >
                      <span className="text-[10px] text-[#84B2FF]">
                        {slotLabel(slot.slot as PartItem['slot'])}
                      </span>
                      <span className="truncate max-w-[150px]">{slot.displayName}</span>
                      <span className="text-[10px] font-mono-num opacity-75">
                        {slot.levelLabel}
                      </span>
                      <button
                        type="button"
                        onClick={() =>
                          setSelectedSlots((prev) => prev.filter((_, i) => i !== idx))
                        }
                        className="text-[#8DA2C4] hover:text-rose-300 cursor-pointer"
                      >
                        <Trash2 className="w-3 h-3" />
                      </button>
                    </span>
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
                          {slotLabel(part.slot)} · {part.level} · {part.assetName}
                        </div>
                      </div>
                      <span className="text-[10.5px] text-[#84B2FF] shrink-0">+</span>
                    </button>
                  ))
                )}
              </div>
            </div>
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
