import { lazy, Suspense, useEffect, useMemo, useState } from 'react';
import {
  AlertTriangle,
  Archive,
  CheckCircle2,
  CloudDownload,
  CloudOff,
  CloudUpload,
  FolderGit2,
  GitBranch,
  HardDrive,
  Info,
  Layers,
  Loader2,
  Lock,
  RefreshCw,
  RotateCcw,
  Send,
  Server,
} from 'lucide-react';
import type {
  CreateShelfRequest,
  OutboxEntry,
  ShelfEntry,
  WorkingCopyStatus,
  WorkspaceActionPlanRequest,
  WorkspaceActionPlanResponse,
  WorkspaceApplyPlanResponse,
  WorkspaceFileEntry,
  WorkspaceFileStatusKind,
  WorkspaceStatusResponse,
  WorkspaceSubmitRequest,
  WorkspaceVisibleStatus,
} from '../types/models';
import {
  FILE_ROLE_META,
  formatBytes,
  formatExactTime,
  formatRelativeTime,
  shortHash,
} from '../utils/format';
const ReleaseSpaceModal = lazy(() =>
  import('./modals/ReleaseSpaceModal').then((m) => ({ default: m.ReleaseSpaceModal })),
);

interface WorkspacePanelProps {
  status: WorkspaceStatusResponse | null;
  loading: boolean;
  refreshing: boolean;
  workspaceWrite: boolean;
  onRefresh: () => void;
  onRequestPlan: (req: WorkspaceActionPlanRequest) => Promise<WorkspaceActionPlanResponse>;
  onApplyPlan: (planId: string) => Promise<WorkspaceApplyPlanResponse>;
  onSubmitChanges: (req: WorkspaceSubmitRequest) => Promise<void>;
  onCreateShelf: (req: CreateShelfRequest) => Promise<void>;
  onApplyShelf: (shelfId: string) => Promise<void>;
}

const COPY_STATUS_META: Record<
  WorkspaceVisibleStatus,
  { label: string; className: string }
> = {
  nas_only: {
    label: '仅 NAS',
    className: 'bg-sky-500/15 text-sky-300 border-sky-400/35',
  },
  local_only: {
    label: '仅本地',
    className: 'bg-slate-500/20 text-slate-200 border-slate-400/35',
  },
  synced: {
    label: '已同步',
    className: 'bg-emerald-500/15 text-emerald-300 border-emerald-400/35',
  },
  modified: {
    label: '已修改',
    className: 'bg-amber-500/15 text-amber-200 border-amber-400/40',
  },
  nas_ahead: {
    label: 'NAS 有更新',
    className: 'bg-indigo-500/18 text-indigo-200 border-indigo-400/40',
  },
  conflict: {
    label: '待处理冲突',
    className: 'bg-rose-500/18 text-rose-200 border-rose-400/45',
  },
  offline: {
    label: '离线',
    className: 'bg-zinc-500/20 text-zinc-300 border-zinc-400/35',
  },
};

const FILE_STATUS_LABEL: Record<
  WorkspaceFileStatusKind,
  { label: string; badgeClass: string; selectable: boolean }
> = {
  modified: {
    label: '已修改',
    badgeClass: 'bg-amber-500/15 text-amber-300 border-amber-500/35',
    selectable: true,
  },
  added: {
    label: '新增',
    badgeClass: 'bg-emerald-500/15 text-emerald-300 border-emerald-500/35',
    selectable: true,
  },
  missing_confirm: {
    label: '缺失待确认删除',
    badgeClass: 'bg-rose-500/15 text-rose-300 border-rose-500/35',
    selectable: true,
  },
  renamed: {
    label: '重命名',
    badgeClass: 'bg-purple-500/15 text-purple-300 border-purple-500/35',
    selectable: true,
  },
  untracked: {
    label: '未跟踪',
    badgeClass: 'bg-slate-500/15 text-slate-300 border-slate-500/30',
    selectable: true,
  },
  mtime_only: {
    label: '仅时间变化',
    badgeClass: 'bg-slate-500/12 text-[#8C96A8] border-slate-500/25',
    selectable: false,
  },
  not_fetched: {
    label: '未下载（沿用基线）',
    badgeClass: 'bg-sky-500/12 text-sky-300 border-sky-500/30',
    selectable: false,
  },
  released: {
    label: '已释放（NAS 归档）',
    badgeClass: 'bg-teal-500/12 text-teal-300 border-teal-500/30',
    selectable: false,
  },
  synced: {
    label: '已同步',
    badgeClass: 'bg-emerald-500/10 text-emerald-300/80 border-emerald-500/20',
    selectable: false,
  },
};

const OUTBOX_STATUS_META: Record<
  OutboxEntry['status'],
  { label: string; className: string }
> = {
  pending: {
    label: '本地已存 · 离线待推',
    className: 'bg-amber-500/15 text-amber-200 border-amber-400/35',
  },
  pushing: {
    label: '同步中...',
    className: 'bg-[#4F8CFF]/20 text-[#9AC0FF] border-[#4F8CFF]/40',
  },
  confirmed: {
    label: 'NAS 已确认',
    className: 'bg-emerald-500/15 text-emerald-300 border-emerald-400/35',
  },
  conflict: {
    label: '冲突暂停 (HEAD_MOVED)',
    className: 'bg-rose-500/18 text-rose-200 border-rose-400/45',
  },
  failed: {
    label: '推送失败（待重试）',
    className: 'bg-rose-500/15 text-rose-300 border-rose-400/35',
  },
};

export function WorkspacePanel({
  status,
  loading,
  refreshing,
  workspaceWrite,
  onRefresh,
  onRequestPlan,
  onApplyPlan,
  onSubmitChanges,
  onCreateShelf,
  onApplyShelf,
}: WorkspacePanelProps) {
  const [selectedCopyId, setSelectedCopyId] = useState<string | null>(null);
  const [selectedPaths, setSelectedPaths] = useState<string[]>([]);
  const [commitMessage, setCommitMessage] = useState('');
  const [targetBranch, setTargetBranch] = useState('main');
  const [submitting, setSubmitting] = useState(false);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [releaseOpen, setReleaseOpen] = useState(false);

  const copies = status?.copies ?? [];
  const selectedCopy: WorkingCopyStatus | null = useMemo(
    () => copies.find((c) => c.id === selectedCopyId) ?? copies[0] ?? null,
    [copies, selectedCopyId],
  );

  const pendingFiles = useMemo(() => {
    if (!selectedCopy) return [];
    return selectedCopy.files.filter((f) => FILE_STATUS_LABEL[f.status]?.selectable);
  }, [selectedCopy]);

  const copyShelves: ShelfEntry[] = useMemo(() => {
    if (!status || !selectedCopy) return [];
    return status.shelves.filter((s) => s.copyId === selectedCopy.id);
  }, [status, selectedCopy]);

  // Reset checklist when switching copy
  useEffect(() => {
    if (!selectedCopy) {
      setSelectedPaths([]);
      return;
    }
    setTargetBranch(selectedCopy.branchName || 'main');
    const defaultSelected = selectedCopy.files
      .filter((f) => f.status === 'modified' || f.status === 'added' || f.status === 'renamed')
      .map((f) => f.relPath);
    setSelectedPaths(defaultSelected);
    setCommitMessage('');
  }, [selectedCopy?.id]);

  const togglePath = (relPath: string) => {
    setSelectedPaths((prev) =>
      prev.includes(relPath) ? prev.filter((p) => p !== relPath) : [...prev, relPath],
    );
  };

  const handleSubmitPartialCommit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!workspaceWrite || !selectedCopy || selectedPaths.length === 0) return;

    const explicitDeletes = selectedCopy.files
      .filter((f) => f.status === 'missing_confirm' && selectedPaths.includes(f.relPath))
      .map((f) => f.relPath);

    setSubmitting(true);
    try {
      await onSubmitChanges({
        copyId: selectedCopy.id,
        branchName: targetBranch.trim() || selectedCopy.branchName || 'main',
        message:
          commitMessage.trim() ||
          `部分提交 ${selectedPaths.length} 个文件 (${selectedCopy.assetName})`,
        selectedPaths,
        explicitDeletes,
        pushToNas: Boolean(status?.nasReachable),
        idempotencyKey: `ws-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
      });
      setCommitMessage('');
    } finally {
      setSubmitting(false);
    }
  };

  const handleFetchLatest = async () => {
    if (!workspaceWrite || !selectedCopy) return;
    setBusyAction('fetch');
    try {
      const plan = await onRequestPlan({
        copyId: selectedCopy.id,
        action: 'fetch',
        targetBranch: selectedCopy.branchName,
      });
      if (plan.canExecute) {
        await onApplyPlan(plan.planId);
      }
    } finally {
      setBusyAction(null);
    }
  };

  const handleRevertSelected = async () => {
    if (!workspaceWrite || !selectedCopy || selectedPaths.length === 0) return;
    setBusyAction('revert');
    try {
      const plan = await onRequestPlan({
        copyId: selectedCopy.id,
        action: 'revert',
        selectedPaths,
      });
      if (plan.canExecute) {
        await onApplyPlan(plan.planId);
      }
    } finally {
      setBusyAction(null);
    }
  };

  const handleShelfSelected = async () => {
    if (!workspaceWrite || !selectedCopy || selectedPaths.length === 0) return;
    setBusyAction('shelf');
    try {
      await onCreateShelf({
        copyId: selectedCopy.id,
        name: `暂存 ${selectedPaths.length} 项 (${new Date().toLocaleTimeString('zh-CN', { hour12: false })})`,
        message: commitMessage.trim() || '工作区快速暂存',
        selectedPaths,
        revertAfterShelf: false,
      });
    } finally {
      setBusyAction(null);
    }
  };

  if (loading && !status) {
    return (
      <div className="flex-1 flex flex-col items-center justify-center gap-2.5 text-[#8892A6]">
        <Loader2 className="w-6 h-6 animate-spin text-[#5E9BFF]" />
        <span className="text-[13px]">正在扫描个人工作区副本与待推队列...</span>
      </div>
    );
  }

  const nasReachable = Boolean(status?.nasReachable);

  return (
    <div className="flex-1 min-h-0 flex flex-col bg-[#0F1115] overflow-hidden">
      {/* NAS Read-Only Capability Banner when workspaceWrite is false */}
      {!workspaceWrite && (
        <div
          data-testid="workspace-readonly-banner"
          className="px-4 py-2 bg-[#162133] border-b border-[#2D446B] text-[12px] text-[#B8D2FF] flex items-center gap-2 shrink-0"
        >
          <Server className="w-4 h-4 text-[#5E9BFF] shrink-0" />
          <span>
            <strong>NAS 网页只读模式</strong>：本地工作区写入（获取最新、提交修改、暂存、撤销、释放本地空间）仅在
            Windows 桌面端可用；您仍可正常浏览资产、下载历史版本、查看存储统计与 PMX/VMD 兼容性。
          </span>
        </div>
      )}

      {/* Workspace Header Strip */}
      <div className="h-[48px] shrink-0 px-4 bg-[#12151B] border-b border-[#202632] flex items-center justify-between gap-3">
        <div className="flex items-center gap-2.5 min-w-0">
          <FolderGit2 className="w-4 h-4 text-[#5E9BFF] shrink-0" />
          <span className="text-[13.5px] font-semibold text-[#F1F4FA] truncate">
            {status?.workspace.name ?? '个人工作区 (M2W)'}
          </span>
          {status?.workspace.localRoot && (
            <span className="hidden md:inline font-mono-num text-[11px] px-2 py-0.5 rounded bg-[#181D27] border border-[#262E3E] text-[#8E99AD] truncate max-w-[260px]">
              {status.workspace.localRoot}
            </span>
          )}
        </div>

        <div className="flex items-center gap-2.5 shrink-0">
          <span
            className={`inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg border text-[11px] font-medium ${
              nasReachable
                ? 'bg-emerald-500/12 border-emerald-500/35 text-emerald-300'
                : 'bg-zinc-500/15 border-zinc-500/35 text-zinc-300'
            }`}
          >
            {nasReachable ? (
              <CheckCircle2 className="w-3.5 h-3.5" />
            ) : (
              <CloudOff className="w-3.5 h-3.5" />
            )}
            <span>
              {nasReachable
                ? `NAS 在线 · 上次核验 ${formatRelativeTime(status?.lastVerifiedAt)}`
                : `NAS 离线 · 上次核验 ${formatExactTime(status?.lastVerifiedAt)}`}
            </span>
          </span>

          <button
            type="button"
            onClick={onRefresh}
            disabled={refreshing}
            className="h-7.5 px-3 rounded-lg bg-[#1A202B] hover:bg-[#232B3A] disabled:opacity-50 border border-[#2C3547] text-[12px] text-[#DCE2EE] flex items-center gap-1.5 transition cursor-pointer"
          >
            <RefreshCw className={`w-3.5 h-3.5 text-[#5E9BFF] ${refreshing ? 'animate-spin' : ''}`} />
            <span>{refreshing ? '刷新中...' : '刷新状态'}</span>
          </button>
        </div>
      </div>

      {/* Main Split Body */}
      <div className="flex-1 min-h-0 flex overflow-hidden">
        {/* Left Rail: Working Copies + Outbox Queue */}
        <aside className="w-[312px] shrink-0 bg-[#14171D] border-r border-[#242934] flex flex-col overflow-hidden">
          <div className="flex-1 overflow-y-auto p-3 space-y-2">
            <div className="text-[11px] font-semibold uppercase tracking-wider text-[#6F798E] px-1">
              本地工作副本 ({copies.length})
            </div>

            {copies.length === 0 ? (
              <div className="rounded-xl bg-[#101319] border border-dashed border-[#2A3140] p-4 text-center text-[12px] text-[#7D879B]">
                暂无登记的本地工作副本，可从资产库绑定已有目录或取回受管副本。
              </div>
            ) : (
              copies.map((copy) => {
                const active = selectedCopy?.id === copy.id;
                const badge = COPY_STATUS_META[copy.status] ?? COPY_STATUS_META.synced;
                return (
                  <button
                    key={copy.id}
                    type="button"
                    onClick={() => setSelectedCopyId(copy.id)}
                    className={`w-full text-left p-3 rounded-xl border transition cursor-pointer space-y-1.5 ${
                      active
                        ? 'bg-[#1B2434] border-[#4F8CFF]/65 shadow'
                        : 'bg-[#10141B] border-[#212734] hover:border-[#323C4F]'
                    }`}
                  >
                    <div className="flex items-start justify-between gap-2">
                      <div className="min-w-0">
                        <div className="text-[13px] font-semibold text-[#F1F4FA] truncate">
                          {copy.assetName}
                        </div>
                        {(copy.characterName || copy.skinName) && (
                          <div className="text-[10.5px] text-[#838EA3] truncate">
                            {copy.characterName} · {copy.skinName}
                          </div>
                        )}
                      </div>
                      <span
                        className={`shrink-0 px-1.5 py-0.5 rounded border text-[10px] font-semibold ${badge.className}`}
                      >
                        {badge.label}
                      </span>
                    </div>

                    <div className="flex items-center flex-wrap gap-1.5 text-[10.5px] font-mono-num">
                      <span className="inline-flex items-center gap-1 px-1.5 py-0.2 rounded bg-[#182334] text-[#9BC0FF]">
                        <GitBranch className="w-2.5 h-2.5" />
                        {copy.branchName}
                      </span>
                      <span
                        className={`px-1.5 py-0.2 rounded border text-[10px] ${
                          copy.managed
                            ? 'bg-emerald-500/10 border-emerald-500/30 text-emerald-300'
                            : 'bg-slate-500/15 border-slate-500/30 text-[#9BA5B8]'
                        }`}
                      >
                        {copy.managed ? '受管副本' : '只读绑定'}
                      </span>
                      <span className="text-[#7B8599] ml-auto">{formatBytes(copy.localBytes)}</span>
                    </div>

                    {(copy.modifiedCount > 0 ||
                      copy.addedCount > 0 ||
                      copy.pendingOutboxCount > 0) && (
                      <div className="flex items-center gap-2 text-[10.5px] text-amber-300/90 pt-0.5">
                        {copy.modifiedCount + copy.addedCount > 0 && (
                          <span>待提交 {copy.modifiedCount + copy.addedCount}</span>
                        )}
                        {copy.pendingOutboxCount > 0 && (
                          <span className="text-[#8AB4FF]">
                            待推 NAS {copy.pendingOutboxCount}
                          </span>
                        )}
                      </div>
                    )}
                  </button>
                );
              })
            )}
          </div>

          {/* Outbox Sync Queue */}
          <div className="border-t border-[#222733] bg-[#11141A] p-3 space-y-2 max-h-[220px] overflow-y-auto">
            <div className="flex items-center justify-between text-[11px] font-semibold uppercase tracking-wider text-[#6F798E]">
              <span className="flex items-center gap-1.5">
                <CloudUpload className="w-3.5 h-3.5 text-[#5E9BFF]" />
                <span>待推队列 Outbox ({status?.outbox.length ?? 0})</span>
              </span>
            </div>

            {!status || status.outbox.length === 0 ? (
              <div className="text-[11.5px] text-[#6E788C]">所有提交均已与 NAS 同步确认</div>
            ) : (
              <div className="space-y-1.5" data-testid="workspace-outbox-list">
                {status.outbox.map((item) => {
                  const meta = OUTBOX_STATUS_META[item.status] ?? OUTBOX_STATUS_META.pending;
                  return (
                    <div
                      key={item.id}
                      className="rounded-lg bg-[#161B24] border border-[#242C3D] p-2 space-y-1"
                    >
                      <div className="flex items-center justify-between gap-1.5">
                        <span className="text-[11.5px] font-medium text-[#E6ECF7] truncate">
                          {item.assetName || item.assetId} ·{' '}
                          <code className="font-mono-num text-[#9AC0FF]">{item.branchName}</code>
                        </span>
                        <span
                          className={`shrink-0 px-1.5 py-0.2 rounded border text-[9.5px] font-semibold ${meta.className}`}
                        >
                          {meta.label}
                        </span>
                      </div>
                      {item.errorMessage && (
                        <div className="text-[10.5px] text-rose-300 leading-snug">
                          {item.errorCode ? `[${item.errorCode}] ` : ''}
                          {item.errorMessage}
                        </div>
                      )}
                      <div className="text-[10px] font-mono-num text-[#778196]">
                        提交 {shortHash(item.commitId, 8)} · 重试 {item.attempts} 次
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        </aside>

        {/* Right Main Area: 3 Primary Daily Actions + Pending Checklist + Shelves */}
        <section className="flex-1 min-w-0 overflow-y-auto p-5 space-y-5">
          {!selectedCopy ? (
            <div className="h-full flex items-center justify-center text-[#7D879B] text-[13px]">
              请从左侧选择一个本地工作副本
            </div>
          ) : (
            <>
              {/* Top Copy Header + 3 Daily Primary Actions */}
              <div className="rounded-2xl bg-[#141820] border border-[#252D3D] p-4 space-y-3.5">
                <div className="flex flex-wrap items-start justify-between gap-3">
                  <div className="min-w-0 space-y-1">
                    <div className="flex items-center gap-2 flex-wrap">
                      <h2 className="text-[16px] font-semibold text-[#F3F6FB]">
                        {selectedCopy.assetName}
                      </h2>
                      <span
                        className={`px-2 py-0.5 rounded-md border text-[11px] font-semibold ${
                          (COPY_STATUS_META[selectedCopy.status] ?? COPY_STATUS_META.synced)
                            .className
                        }`}
                      >
                        {(COPY_STATUS_META[selectedCopy.status] ?? COPY_STATUS_META.synced).label}
                      </span>
                      <span className="px-2 py-0.5 rounded-md bg-[#1A2438] text-[#9BC0FF] text-[11px] font-mono-num">
                        {selectedCopy.branchName} @{' '}
                        {selectedCopy.baseVersionLabel ?? shortHash(selectedCopy.baseCommitId, 7)}
                      </span>
                    </div>
                    <div className="text-[11.5px] font-mono-num text-[#8792A7] break-all">
                      {selectedCopy.localDir}
                      {!selectedCopy.managed && (
                        <span className="ml-2 inline-flex items-center gap-1 text-[#A4B0C4]">
                          <Lock className="w-3 h-3" />
                          只读绑定目录（不可释放）
                        </span>
                      )}
                    </div>
                  </div>

                  {/* 3 Daily Primary Actions */}
                  <div className="flex flex-wrap items-center gap-2">
                    <button
                      type="button"
                      disabled={!workspaceWrite || !nasReachable || busyAction !== null}
                      onClick={() => void handleFetchLatest()}
                      title={
                        !workspaceWrite
                          ? 'NAS 网页模式仅支持只读浏览与下载'
                          : !nasReachable
                            ? 'NAS 离线时无法获取最新'
                            : '拉取目标分支最新归档内容到本地工作副本'
                      }
                      className="h-8.5 px-3.5 rounded-lg bg-[#1C273D] hover:bg-[#253554] disabled:opacity-40 disabled:cursor-not-allowed border border-[#355080] text-[12px] font-semibold text-[#A9CAFF] flex items-center gap-1.5 transition cursor-pointer"
                    >
                      {busyAction === 'fetch' ? (
                        <Loader2 className="w-3.5 h-3.5 animate-spin" />
                      ) : (
                        <CloudDownload className="w-3.5 h-3.5 text-[#5E9BFF]" />
                      )}
                      <span>获取最新</span>
                    </button>

                    <button
                      type="submit"
                      form="workspace-partial-commit-form"
                      disabled={!workspaceWrite || submitting || selectedPaths.length === 0}
                      title={
                        !workspaceWrite
                          ? 'NAS 网页模式不支持提交本地工作区修改'
                          : selectedPaths.length === 0
                            ? '请先在下方的变更清单中勾选要提交的文件'
                            : '仅提交勾选文件（未勾选文件沿用基线版本）'
                      }
                      className="h-8.5 px-3.5 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-40 disabled:cursor-not-allowed text-[12px] font-semibold text-white flex items-center gap-1.5 transition cursor-pointer"
                    >
                      {submitting ? (
                        <Loader2 className="w-3.5 h-3.5 animate-spin" />
                      ) : (
                        <Send className="w-3.5 h-3.5" />
                      )}
                      <span>提交修改 ({selectedPaths.length})</span>
                    </button>

                    <button
                      type="button"
                      disabled={!workspaceWrite || !selectedCopy.managed}
                      onClick={() => setReleaseOpen(true)}
                      title={
                        !workspaceWrite
                          ? 'NAS 网页模式不支持释放本地空间'
                          : !selectedCopy.managed
                            ? '只读绑定的原始工程目录禁止释放本地空间'
                            : '打开安全预检，确认 NAS 可独立恢复后释放受管副本占用'
                      }
                      className="h-8.5 px-3.5 rounded-lg bg-[#261E14] hover:bg-[#332719] disabled:opacity-35 disabled:cursor-not-allowed border border-amber-500/40 text-[12px] font-semibold text-amber-200 flex items-center gap-1.5 transition cursor-pointer"
                    >
                      <HardDrive className="w-3.5 h-3.5 text-amber-400" />
                      <span>释放本地空间</span>
                    </button>
                  </div>
                </div>
              </div>

              {/* Pending Changes Checklist & Partial Commit Form */}
              <form
                id="workspace-partial-commit-form"
                onSubmit={handleSubmitPartialCommit}
                className="rounded-2xl bg-[#141820] border border-[#242B3A] overflow-hidden"
              >
                <div className="px-4 py-3 bg-[#171C26] border-b border-[#222938] flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <Layers className="w-4 h-4 text-amber-400" />
                    <span className="text-[13px] font-semibold text-[#EFF3FA]">
                      待提交修改清单 ({pendingFiles.length})
                    </span>
                  </div>
                  <div className="flex items-center gap-1.5">
                    <button
                      type="button"
                      disabled={pendingFiles.length === 0}
                      onClick={() => setSelectedPaths(pendingFiles.map((f) => f.relPath))}
                      className="px-2 py-1 rounded bg-[#1E2431] hover:bg-[#273042] disabled:opacity-40 text-[11px] text-[#C8D1E2] cursor-pointer"
                    >
                      全选
                    </button>
                    <button
                      type="button"
                      disabled={selectedPaths.length === 0}
                      onClick={() => setSelectedPaths([])}
                      className="px-2 py-1 rounded bg-[#1E2431] hover:bg-[#273042] disabled:opacity-40 text-[11px] text-[#C8D1E2] cursor-pointer"
                    >
                      清空
                    </button>
                    <button
                      type="button"
                      disabled={!workspaceWrite || selectedPaths.length === 0 || busyAction !== null}
                      onClick={() => void handleShelfSelected()}
                      className="px-2.5 py-1 rounded bg-[#1A2438] hover:bg-[#24324E] disabled:opacity-40 border border-[#324770] text-[11px] text-[#A4C6FF] flex items-center gap-1 cursor-pointer"
                    >
                      <Archive className="w-3 h-3" />
                      <span>暂存所选</span>
                    </button>
                    <button
                      type="button"
                      disabled={!workspaceWrite || selectedPaths.length === 0 || busyAction !== null}
                      onClick={() => void handleRevertSelected()}
                      className="px-2.5 py-1 rounded bg-[#241B1A] hover:bg-[#312321] disabled:opacity-40 border border-rose-500/30 text-[11px] text-rose-200 flex items-center gap-1 cursor-pointer"
                    >
                      <RotateCcw className="w-3 h-3" />
                      <span>撤销所选</span>
                    </button>
                  </div>
                </div>

                {/* Partial Commit Baseline Synthesis Reminder */}
                <div className="px-4 py-2 bg-[#111722] border-b border-[#1E2534] text-[11.5px] text-[#9EB2D6] flex items-center gap-2">
                  <Info className="w-3.5 h-3.5 text-[#5E9BFF] shrink-0" />
                  <span>
                    未勾选的文件将继续沿用基线版本，不会丢失或偷偷覆盖；缺失文件需明确勾选后才会在新版本中标记移除。
                  </span>
                </div>

                {pendingFiles.length === 0 ? (
                  <div className="py-10 text-center text-[12.5px] text-[#7D879B]">
                    当前工作副本与基线内容完全一致，无待提交修改。
                  </div>
                ) : (
                  <div className="divide-y divide-[#1D2330] max-h-64 overflow-y-auto">
                    {pendingFiles.map((file: WorkspaceFileEntry) => {
                      const checked = selectedPaths.includes(file.relPath);
                      const statusMeta = FILE_STATUS_LABEL[file.status];
                      const roleMeta = FILE_ROLE_META[file.role] ?? FILE_ROLE_META.other;
                      return (
                        <label
                          key={file.relPath}
                          className="px-4 py-2.5 flex items-center justify-between gap-3 hover:bg-[#181D27] cursor-pointer"
                        >
                          <div className="flex items-center gap-2.5 min-w-0">
                            <input
                              type="checkbox"
                              checked={checked}
                              disabled={!workspaceWrite}
                              onChange={() => togglePath(file.relPath)}
                              className="w-3.5 h-3.5 accent-[#4F8CFF] cursor-pointer shrink-0"
                            />
                            <span
                              className={`px-1.5 py-0.5 rounded border text-[10px] font-semibold shrink-0 ${statusMeta.badgeClass}`}
                            >
                              {statusMeta.label}
                            </span>
                            <span
                              className={`px-1.5 py-0.5 rounded border text-[9.5px] font-mono-num font-semibold shrink-0 ${roleMeta.pillClass}`}
                            >
                              {roleMeta.code}
                            </span>
                            <span
                              className="font-mono-num text-[12px] text-[#E6ECF7] truncate"
                              title={file.relPath}
                            >
                              {file.relPath}
                            </span>
                          </div>
                          <div className="flex items-center gap-3 shrink-0 font-mono-num text-[11px] text-[#7D879B]">
                            <span>{formatBytes(file.observedSize ?? file.baseSize)}</span>
                            <span className="hidden sm:inline">
                              {shortHash(file.baseHash, 6)} → {shortHash(file.observedHash, 6)}
                            </span>
                          </div>
                        </label>
                      );
                    })}
                  </div>
                )}

                {/* Commit Controls */}
                <div className="p-3.5 bg-[#11141B] border-t border-[#222836] flex flex-wrap items-center gap-2.5">
                  <input
                    type="text"
                    value={targetBranch}
                    disabled={!workspaceWrite}
                    onChange={(e) => setTargetBranch(e.target.value)}
                    placeholder="目标分支"
                    className="w-40 h-8.5 px-2.5 rounded-lg bg-[#0E1117] border border-[#2A3242] font-mono-num text-[12px] text-white focus:outline-none focus:border-[#4F8CFF]"
                  />
                  <input
                    type="text"
                    value={commitMessage}
                    disabled={!workspaceWrite}
                    onChange={(e) => setCommitMessage(e.target.value)}
                    placeholder="输入本次提交说明（例如：微调发片刚体与高光贴图，保留原 BL 基线）..."
                    className="flex-1 min-w-[200px] h-8.5 px-3 rounded-lg bg-[#0E1117] border border-[#2A3242] text-[12px] text-white placeholder:text-[#636C7E] focus:outline-none focus:border-[#4F8CFF]"
                  />
                  <button
                    type="submit"
                    disabled={!workspaceWrite || submitting || selectedPaths.length === 0}
                    className="h-8.5 px-4 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-40 disabled:cursor-not-allowed text-[12px] font-semibold text-white flex items-center gap-1.5 transition cursor-pointer shrink-0"
                  >
                    {submitting ? (
                      <Loader2 className="w-3.5 h-3.5 animate-spin" />
                    ) : (
                      <Send className="w-3.5 h-3.5" />
                    )}
                    <span>提交所选修改</span>
                  </button>
                </div>
              </form>

              {/* Shelves List */}
              <div className="rounded-2xl bg-[#141820] border border-[#242B3A] p-4 space-y-2.5">
                <div className="flex items-center justify-between">
                  <div className="flex items-center gap-2 text-[13px] font-semibold text-[#EFF3FA]">
                    <Archive className="w-4 h-4 text-purple-400" />
                    <span>暂存区 Shelves ({copyShelves.length})</span>
                  </div>
                  <span className="text-[11px] text-[#7D879B]">
                    暂存默认仅保存在本机 CAS，独立于发布分支
                  </span>
                </div>

                {copyShelves.length === 0 ? (
                  <div className="text-[12px] text-[#737D91]">当前副本暂无暂存草稿</div>
                ) : (
                  <div className="space-y-2">
                    {copyShelves.map((shelf) => (
                      <div
                        key={shelf.id}
                        className="rounded-xl bg-[#0F1218] border border-[#232A38] p-3 flex flex-wrap items-center justify-between gap-2.5"
                      >
                        <div className="min-w-0 space-y-0.5">
                          <div className="flex items-center gap-2 flex-wrap">
                            <span className="text-[12.5px] font-semibold text-[#EDF1F8]">
                              {shelf.name}
                            </span>
                            {!shelf.syncedToNas && (
                              <span className="px-1.5 py-0.2 rounded bg-amber-500/15 border border-amber-400/35 text-amber-200 text-[10px]">
                                仅本机未同步
                              </span>
                            )}
                          </div>
                          <div className="text-[11px] text-[#8792A7]">
                            {shelf.message || '无备注'} · {shelf.fileCount} 文件 ·{' '}
                            {formatBytes(shelf.totalBytes)} · {formatRelativeTime(shelf.createdAt)}
                          </div>
                        </div>
                        <button
                          type="button"
                          disabled={!workspaceWrite}
                          onClick={() => void onApplyShelf(shelf.id)}
                          className="h-7.5 px-3 rounded-lg bg-[#20293C] hover:bg-[#29354E] disabled:opacity-40 border border-[#34466B] text-[11.5px] font-medium text-[#B2CEFF] cursor-pointer"
                        >
                          取回暂存
                        </button>
                      </div>
                    ))}
                  </div>
                )}
              </div>

              {!nasReachable && (
                <div className="p-3 rounded-xl bg-amber-500/10 border border-amber-500/30 text-[12px] text-amber-200 flex items-center gap-2">
                  <AlertTriangle className="w-4 h-4 text-amber-400 shrink-0" />
                  <span>
                    当前处于离线状态：本地修改提交会安全写入本地仓库与待推队列（Outbox），待 NAS 恢复在线后按父节点顺序自动推送；离线期间暂停释放空间与远端覆盖。
                  </span>
                </div>
              )}
            </>
          )}
        </section>
      </div>

      {/* Release Space Preflight Modal */}
      {releaseOpen && (
        <Suspense fallback={null}>
          <ReleaseSpaceModal
            open={releaseOpen}
            onClose={() => setReleaseOpen(false)}
            copy={selectedCopy}
            workspaceWrite={workspaceWrite}
            nasReachable={nasReachable}
            onRequestPlan={onRequestPlan}
            onApplyPlan={onApplyPlan}
          />
        </Suspense>
      )}
    </div>
  );
}
