import { useEffect, useMemo, useState } from 'react';
import {
  AlertTriangle,
  Camera,
  CloudUpload,
  GitBranch,
  Loader2,
  RefreshCw,
  Star,
} from 'lucide-react';
import type {
  BranchCompositionSummary,
  CreateVersionRequest,
  DependentBranchSummary,
  VariantDetailResponse,
  VariantSummary,
  VersionFile,
} from '../../types/models';
import { FILE_ROLE_META, formatBytes, shortHash, suggestNextVersionLabel } from '../../utils/format';
import { ModalShell } from './ModalShell';

export interface HeadConflictState {
  expectedHeadId: string | null;
  actualHeadId: string | null;
  message: string;
}

export interface SnapshotSubmitOptions {
  pushToNas: boolean;
  expectedHeadId: string | null;
  idempotencyKey: string;
}

interface SnapshotModalProps {
  open: boolean;
  onClose: () => void;
  variant: VariantSummary | null;
  detail: VariantDetailResponse | null;
  branchHeads?: Record<string, string>;
  branchCompositions?: BranchCompositionSummary[];
  dependentBranches?: DependentBranchSummary[];
  defaultBranchName?: string;
  initialMarkShadowSynced?: boolean;
  canGenerateGlbPreview?: boolean;
  headConflict?: HeadConflictState | null;
  onRefreshHead?: () => Promise<void>;
  onBranchFromBaseline?: (fromCommitId: string) => void;
  onClearConflict?: () => void;
  submitting: boolean;
  nasConfigured: boolean;
  nasUrl?: string;
  defaultAutoPushToNas: boolean;
  onSubmit: (req: CreateVersionRequest, opts: SnapshotSubmitOptions) => Promise<void>;
}

type ChangeState = 'added' | 'modified' | 'unchanged';

function makeIdempotencyKey(): string {
  if (typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function') {
    return crypto.randomUUID();
  }
  return `snap-${Date.now()}-${Math.random().toString(36).slice(2, 10)}`;
}

export function SnapshotModal({
  open,
  onClose,
  variant,
  detail,
  branchHeads = {},
  branchCompositions = [],
  dependentBranches = [],
  defaultBranchName,
  initialMarkShadowSynced = false,
  canGenerateGlbPreview = false,
  headConflict = null,
  onRefreshHead,
  onBranchFromBaseline,
  onClearConflict,
  submitting,
  nasConfigured,
  nasUrl,
  defaultAutoPushToNas,
  onSubmit,
}: SnapshotModalProps) {
  const [branchName, setBranchName] = useState('main');
  const [versionLabel, setVersionLabel] = useState('v1.0');
  const [message, setMessage] = useState('');
  const [isRelease, setIsRelease] = useState(false);
  const [pushToNas, setPushToNas] = useState(false);
  const [autoPropagateDependents, setAutoPropagateDependents] = useState(true);
  const [autoIndexParts, setAutoIndexParts] = useState(true);
  const [markShadowSynced, setMarkShadowSynced] = useState(false);
  const [generateGlbPreview, setGenerateGlbPreview] = useState(false);
  const [idempotencyKey, setIdempotencyKey] = useState('');
  const [refreshingHead, setRefreshingHead] = useState(false);

  const versions = detail?.versions ?? [];

  const existingBranches = useMemo(() => {
    const set = new Set<string>(['main', ...Object.keys(branchHeads)]);
    for (const v of versions) {
      if (v.branchName && v.branchName !== 'safety-backup') set.add(v.branchName);
    }
    return Array.from(set);
  }, [versions, branchHeads]);

  useEffect(() => {
    if (!open) return;
    const defaultBranch =
      defaultBranchName ||
      (versions[0]?.branchName && versions[0].branchName !== 'safety-backup'
        ? versions[0].branchName
        : 'main');
    setBranchName(defaultBranch);
    setVersionLabel(suggestNextVersionLabel(versions, defaultBranch));
    setMessage('');
    setIsRelease(false);
    setPushToNas(nasConfigured && defaultAutoPushToNas);
    setAutoPropagateDependents(true);
    setAutoIndexParts(true);
    setMarkShadowSynced(Boolean(initialMarkShadowSynced));
    setGenerateGlbPreview(false);
    setIdempotencyKey(makeIdempotencyKey());
  }, [open, variant?.id, defaultBranchName, initialMarkShadowSynced, nasConfigured, defaultAutoPushToNas]);

  const filePreview = useMemo(() => {
    const working = detail?.workingFiles ?? [];
    const current = detail?.currentFiles ?? [];
    const sourceList: VersionFile[] = working.length > 0 ? working : current;
    const prevByPath = new Map<string, VersionFile>();
    for (const f of current) prevByPath.set(f.relPath, f);

    return sourceList.map((file) => {
      const prev = prevByPath.get(file.relPath);
      let state: ChangeState = 'unchanged';
      if (!prev) {
        state = current.length === 0 ? 'added' : 'added';
      } else if (
        (file.blake3Hash && prev.blake3Hash && file.blake3Hash !== prev.blake3Hash) ||
        file.rawSize !== prev.rawSize
      ) {
        state = 'modified';
      }
      return { file, state };
    });
  }, [detail]);

  const changedCount = filePreview.filter((i) => i.state !== 'unchanged').length;
  const totalSize = filePreview.reduce((s, i) => s + i.file.rawSize, 0);
  const targetBranchKey = branchName.trim() || 'main';
  const activeShadowComposition = useMemo(
    () =>
      branchCompositions.find(
        (c) => c.branchName === targetBranchKey && c.branchRole === 'export_shadow',
      ) ?? null,
    [branchCompositions, targetBranchKey],
  );
  const hasBlendFile = useMemo(
    () =>
      filePreview.some((i) => i.file.role === 'blend') ||
      (variant?.fileCounts?.blend ?? 0) > 0,
    [filePreview, variant?.fileCounts?.blend],
  );
  const branchDependents = useMemo(
    () =>
      dependentBranches.filter(
        (d) => d.baseBranchName === targetBranchKey && d.branchRole !== 'export_shadow',
      ),
    [dependentBranches, targetBranchKey],
  );
  const branchShadowDependents = useMemo(
    () =>
      dependentBranches.filter(
        (d) => d.baseBranchName === targetBranchKey && d.branchRole === 'export_shadow',
      ),
    [dependentBranches, targetBranchKey],
  );
  const autoSyncDepCount = branchDependents.filter((d) => d.autoSync).length;

  const handleBranchPick = (b: string) => {
    setBranchName(b);
    setVersionLabel(suggestNextVersionLabel(versions, b));
    setIdempotencyKey(makeIdempotencyKey());
    onClearConflict?.();
  };

  const currentBranchHeadId =
    branchHeads[branchName.trim() || 'main'] ??
    versions.find((v) => v.branchName === (branchName.trim() || 'main'))?.id ??
    null;

  const handleRefreshLatestHead = async () => {
    if (!onRefreshHead) return;
    setRefreshingHead(true);
    try {
      await onRefreshHead();
      setIdempotencyKey(makeIdempotencyKey());
      onClearConflict?.();
    } finally {
      setRefreshingHead(false);
    }
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!variant) return;
    await onSubmit(
      {
        versionLabel: versionLabel.trim() || undefined,
        branchName: branchName.trim() || 'main',
        message: message.trim() || `快照 ${versionLabel.trim() || '新版本'}`,
        isRelease,
        autoPropagateDependents: branchDependents.length > 0 ? autoPropagateDependents : undefined,
        autoIndexParts,
        markShadowSynced: activeShadowComposition ? markShadowSynced : undefined,
        syncedSourceCommitId:
          activeShadowComposition && markShadowSynced
            ? (activeShadowComposition.baseHeadCommitId ?? undefined)
            : undefined,
        generateGlbPreview: canGenerateGlbPreview && hasBlendFile ? generateGlbPreview : undefined,
      },
      {
        pushToNas: nasConfigured && pushToNas,
        expectedHeadId: currentBranchHeadId,
        idempotencyKey: idempotencyKey || makeIdempotencyKey(),
      },
    );
  };

  return (
    <ModalShell
      open={open && Boolean(variant)}
      onClose={onClose}
      title="新建版本快照"
      subtitle={
        variant
          ? `${variant.characterName} / ${variant.skinName} · ${variant.name}`
          : undefined
      }
      icon={
        <div className="w-8 h-8 rounded-lg bg-[#4F8CFF]/15 border border-[#4F8CFF]/35 flex items-center justify-center">
          <Camera className="w-4 h-4 text-[#5E9BFF]" />
        </div>
      }
      maxWidthClass="max-w-xl"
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
            form="snapshot-create-form"
            disabled={submitting}
            className="h-8.5 px-4 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-50 text-[12.5px] font-semibold text-white flex items-center gap-1.5 transition cursor-pointer"
          >
            {submitting && <Loader2 className="w-3.5 h-3.5 animate-spin" />}
            <span>{submitting ? '正在归档去重...' : '创建版本快照'}</span>
          </button>
        </>
      }
    >
      <form id="snapshot-create-form" onSubmit={handleSubmit} className="space-y-4">
        {/* HEAD_MOVED (409) Optimistic Concurrency Conflict Banner */}
        {headConflict && (
          <div
            data-testid="head-moved-conflict-banner"
            className="p-3.5 rounded-xl bg-amber-500/12 border border-amber-500/45 space-y-2.5"
          >
            <div className="flex items-start gap-2">
              <AlertTriangle className="w-4 h-4 text-amber-400 shrink-0 mt-0.5" />
              <div className="min-w-0 space-y-0.5">
                <div className="text-[12.5px] font-semibold text-amber-200">
                  分支头已发生并发更新 (HEAD_MOVED · 409)
                </div>
                <p className="text-[11.5px] text-amber-100/85 leading-snug">
                  {headConflict.message}
                  {headConflict.expectedHeadId && headConflict.actualHeadId && (
                    <span className="block font-mono-num text-[11px] text-amber-200/90 mt-1">
                      预期头 {shortHash(headConflict.expectedHeadId, 8)} → 最新头{' '}
                      {shortHash(headConflict.actualHeadId, 8)}
                    </span>
                  )}
                </p>
              </div>
            </div>
            <div className="flex flex-wrap items-center gap-2 pl-6">
              {onRefreshHead && (
                <button
                  type="button"
                  onClick={() => void handleRefreshLatestHead()}
                  disabled={refreshingHead}
                  className="h-7.5 px-3 rounded-lg bg-[#24324C] hover:bg-[#2F4163] border border-[#4F8CFF]/50 text-[#B4D0FF] text-[11.5px] font-medium flex items-center gap-1.5 cursor-pointer"
                >
                  <RefreshCw className={`w-3.5 h-3.5 ${refreshingHead ? 'animate-spin' : ''}`} />
                  <span>刷新最新头</span>
                </button>
              )}
              {onBranchFromBaseline && headConflict.expectedHeadId && (
                <button
                  type="button"
                  onClick={() => onBranchFromBaseline(headConflict.expectedHeadId!)}
                  className="h-7.5 px-3 rounded-lg bg-amber-500/20 hover:bg-amber-500/30 border border-amber-400/45 text-amber-200 text-[11.5px] font-medium flex items-center gap-1.5 cursor-pointer"
                >
                  <GitBranch className="w-3.5 h-3.5" />
                  <span>从当前基线另开分支</span>
                </button>
              )}
            </div>
          </div>
        )}

        <div className="grid grid-cols-2 gap-3">
          <div className="space-y-1.5">
            <label className="block text-[12px] font-medium text-[#C5CEDE]">版本号</label>
            <input
              type="text"
              value={versionLabel}
              onChange={(e) => setVersionLabel(e.target.value)}
              placeholder="例如 v1.5"
              className="w-full h-9 px-3 rounded-lg bg-[#0F1218] border border-[#2A3140] font-mono-num text-[13px] text-white focus:outline-none focus:border-[#4F8CFF]"
            />
          </div>

          <div className="space-y-1.5">
            <label className="block text-[12px] font-medium text-[#C5CEDE] flex items-center gap-1">
              <GitBranch className="w-3.5 h-3.5 text-[#5E9BFF]" />
              <span>分支名称</span>
            </label>
            <input
              type="text"
              value={branchName}
              onChange={(e) => setBranchName(e.target.value)}
              placeholder="main"
              className="w-full h-9 px-3 rounded-lg bg-[#0F1218] border border-[#2A3140] font-mono-num text-[13px] text-white focus:outline-none focus:border-[#4F8CFF]"
            />
            {existingBranches.length > 1 && (
              <div className="flex flex-wrap gap-1 pt-0.5">
                {existingBranches.map((b) => (
                  <button
                    key={b}
                    type="button"
                    onClick={() => handleBranchPick(b)}
                    className={`px-1.5 py-0.5 rounded text-[10.5px] font-mono-num cursor-pointer transition ${
                      branchName === b
                        ? 'bg-[#26344E] text-[#8AB4FF]'
                        : 'bg-[#1A1F29] text-[#8C96A8] hover:text-white'
                    }`}
                  >
                    {b}
                  </button>
                ))}
              </div>
            )}
          </div>
        </div>

        {/* Changelog */}
        <div className="space-y-1.5">
          <label className="block text-[12px] font-medium text-[#C5CEDE]">版本备注 / 变更说明</label>
          <textarea
            rows={3}
            value={message}
            onChange={(e) => setMessage(e.target.value)}
            placeholder="例如：腰部物理阻尼调校、修复五圈裙摆穿插、更新丝绸反光贴图..."
            className="w-full p-3 rounded-lg bg-[#0F1218] border border-[#2A3140] text-[12.5px] text-white placeholder:text-[#636C7E] focus:outline-none focus:border-[#4F8CFF] resize-none"
          />
        </div>

        {/* Export Shadow Alignment Toggle (defaults to false to keep PE tuning alerts) */}
        {activeShadowComposition && (
          <div
            data-testid="snapshot-shadow-align-banner"
            className="p-3 rounded-xl bg-violet-500/12 border border-violet-400/40 space-y-2"
          >
            <div className="text-[12px] font-semibold text-violet-200">
              当前为 PMX 导出影子分支（源：{activeShadowComposition.baseBranchName}）
            </div>
            <label className="flex items-start gap-2 text-[11.5px] text-violet-100/90 cursor-pointer">
              <input
                type="checkbox"
                checked={markShadowSynced}
                onChange={(e) => setMarkShadowSynced(e.target.checked)}
                className="accent-violet-400 mt-0.5 cursor-pointer"
              />
              <span>
                本次快照已基于最新源工程重导 PMX（对齐源版本）
                <span className="block text-[10.5px] text-violet-300/80 mt-0.5">
                  默认不勾选：仅调校 PE 物理/权重时保持「源工程已更新·待重导 PMX」提醒。
                </span>
              </span>
            </label>
          </div>
        )}

        {/* Dependent derivative branch impact banner (source branches only) */}
        {branchDependents.length > 0 && (
          <div
            data-testid="snapshot-dependents-banner"
            className="p-3 rounded-xl bg-emerald-500/10 border border-emerald-500/35 space-y-2"
          >
            <div className="text-[12px] font-semibold text-emerald-200 flex items-center gap-1.5">
              <GitBranch className="w-3.5 h-3.5 text-emerald-400" />
              <span>
                将影响 {branchDependents.length} 个派生分支（{autoSyncDepCount} 个自动跟随）
              </span>
            </div>
            <div className="flex flex-wrap gap-1.5">
              {branchDependents.map((d) => (
                <span
                  key={d.compositionId}
                  className="px-1.5 py-0.5 rounded bg-[#0F1814] border border-emerald-500/30 font-mono-num text-[10.5px] text-emerald-200"
                >
                  {d.branchName}
                  {d.autoSync ? ' · 自动' : ''}
                </span>
              ))}
            </div>
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2 pt-0.5 text-[11.5px] text-emerald-100/90">
              <label className="flex items-center gap-2 cursor-pointer">
                <input
                  type="checkbox"
                  checked={autoPropagateDependents}
                  onChange={(e) => setAutoPropagateDependents(e.target.checked)}
                  className="accent-emerald-400 cursor-pointer"
                />
                <span>提交后自动同步跟随分支</span>
              </label>
              <label className="flex items-center gap-2 cursor-pointer">
                <input
                  type="checkbox"
                  checked={autoIndexParts}
                  onChange={(e) => setAutoIndexParts(e.target.checked)}
                  className="accent-emerald-400 cursor-pointer"
                />
                <span>同步索引 PMX 部件</span>
              </label>
            </div>
          </div>
        )}

        {/* Linked PMX export shadows (alert-only impact summary) */}
        {branchShadowDependents.length > 0 && (
          <div
            data-testid="snapshot-shadow-impact-banner"
            className="p-3 rounded-xl bg-amber-500/10 border border-dashed border-amber-400/45 space-y-1.5"
          >
            <div className="text-[12px] font-semibold text-amber-200 flex items-center gap-1.5">
              <AlertTriangle className="w-3.5 h-3.5 text-amber-400" />
              <span>
                仅告警提醒：{branchShadowDependents.length} 个关联 PMX 导出影子（不会自动覆盖）
              </span>
            </div>
            <div className="flex flex-wrap gap-1.5">
              {branchShadowDependents.map((sh) => (
                <span
                  key={sh.compositionId}
                  className="px-1.5 py-0.5 rounded bg-[#18140E] border border-amber-400/35 font-mono-num text-[10.5px] text-amber-200"
                >
                  {sh.assetName ? `${sh.assetName} · ${sh.branchName}` : sh.branchName} · 待重导
                </span>
              ))}
            </div>
          </div>
        )}

        {/* Optional Blender -> GLB Preview Sidecar Generation */}
        {canGenerateGlbPreview && hasBlendFile && (
          <label
            data-testid="snapshot-generate-glb-toggle"
            className="flex items-center justify-between p-3 rounded-xl bg-[#101826] border border-cyan-500/30 cursor-pointer hover:border-cyan-400/50 transition"
          >
            <div className="min-w-0 pr-2">
              <div className="text-[12.5px] font-medium text-cyan-100">
                生成 3D 预览 GLB（推送 NAS 时自动同步）
              </div>
              <div className="text-[11px] text-[#8EA4BD]">
                仅在本地生成轻量只读预览侧车文件，不影响 .blend 原件，供手机/Web/NAS 零开销预览
              </div>
            </div>
            <input
              type="checkbox"
              checked={generateGlbPreview}
              onChange={(e) => setGenerateGlbPreview(e.target.checked)}
              className="w-4 h-4 accent-cyan-400 cursor-pointer shrink-0"
            />
          </label>
        )}

        {/* Release Toggle */}
        <label className="flex items-center justify-between p-3 rounded-xl bg-[#10141C] border border-[#252C3A] cursor-pointer hover:border-[#364054] transition">
          <div className="flex items-center gap-2.5">
            <Star
              className={`w-4 h-4 ${
                isRelease ? 'fill-[#F5B942] text-[#F5B942]' : 'text-[#7C869A]'
              }`}
            />
            <div>
              <div className="text-[12.5px] font-medium text-[#E8EDF7]">标记为正式版</div>
              <div className="text-[11px] text-[#7D879B]">
                正式版会在网格与时间线中高亮金色徽章，便于筛选与发布导出
              </div>
            </div>
          </div>
          <input
            type="checkbox"
            checked={isRelease}
            onChange={(e) => setIsRelease(e.target.checked)}
            className="w-4 h-4 accent-[#F5B942] cursor-pointer"
          />
        </label>

        {/* Optional Sync to NAS Toggle (only when NAS remoteVaultUrl is configured) */}
        {nasConfigured && (
          <label className="flex items-center justify-between p-3 rounded-xl bg-[#101622] border border-[#283B5E] cursor-pointer hover:border-[#3D598C] transition">
            <div className="flex items-center gap-2.5 min-w-0">
              <CloudUpload
                className={`w-4 h-4 shrink-0 ${
                  pushToNas ? 'text-[#5E9BFF]' : 'text-[#7C869A]'
                }`}
              />
              <div className="min-w-0">
                <div className="text-[12.5px] font-medium text-[#E8EDF7]">
                  保存后同步到 NAS
                </div>
                <div className="text-[11px] text-[#7D8BA6] truncate font-mono-num">
                  仅增量上传未存在于 {nasUrl || 'NAS'} 的新对象块
                </div>
              </div>
            </div>
            <input
              type="checkbox"
              checked={pushToNas}
              onChange={(e) => setPushToNas(e.target.checked)}
              className="w-4 h-4 accent-[#4F8CFF] cursor-pointer shrink-0"
            />
          </label>
        )}

        {/* File Preview List */}
        <div className="space-y-2">
          <div className="flex items-center justify-between text-[11.5px]">
            <span className="font-medium text-[#C4CDDD]">
              待快照文件预览 ({filePreview.length} 个文件 · {formatBytes(totalSize)})
            </span>
            <span className="text-[#8893A7]">
              {changedCount > 0 ? (
                <span className="text-amber-300 font-medium">{changedCount} 项较上版有变更</span>
              ) : (
                <span>未变更文件将通过 BLAKE3 自动去重秒存</span>
              )}
            </span>
          </div>

          <div className="max-h-48 overflow-y-auto rounded-xl bg-[#0E1117] border border-[#232936] divide-y divide-[#1A1F29]">
            {filePreview.length === 0 ? (
              <div className="p-4 text-center text-[12px] text-[#737D91]">
                后端将在创建快照时直接扫描工作目录并索引关联文件
              </div>
            ) : (
              filePreview.map(({ file, state }) => {
                const roleMeta = FILE_ROLE_META[file.role];
                return (
                  <div
                    key={file.id}
                    className="px-3 py-1.5 flex items-center justify-between gap-2 text-[11.5px]"
                  >
                    <div className="flex items-center gap-2 min-w-0">
                      <span
                        className={`px-1.5 py-0.2 rounded border text-[9.5px] font-mono-num font-semibold shrink-0 ${roleMeta.pillClass}`}
                      >
                        {roleMeta.code}
                      </span>
                      <span className="truncate font-mono-num text-[#CBD3E1]" title={file.relPath}>
                        {file.relPath}
                      </span>
                    </div>
                    <div className="flex items-center gap-2 shrink-0">
                      <span className="font-mono-num text-[11px] text-[#7A8499]">
                        {formatBytes(file.rawSize)}
                      </span>
                      {state === 'added' && (
                        <span className="px-1.5 py-0.2 rounded bg-emerald-500/15 text-emerald-300 text-[10px]">
                          新增
                        </span>
                      )}
                      {state === 'modified' && (
                        <span className="px-1.5 py-0.2 rounded bg-amber-500/15 text-amber-300 text-[10px]">
                          已修改
                        </span>
                      )}
                      {state === 'unchanged' && (
                        <span className="px-1.5 py-0.2 rounded bg-slate-500/15 text-[#7F899D] text-[10px]">
                          复用去重
                        </span>
                      )}
                    </div>
                  </div>
                );
              })
            )}
          </div>
        </div>
      </form>
    </ModalShell>
  );
}
