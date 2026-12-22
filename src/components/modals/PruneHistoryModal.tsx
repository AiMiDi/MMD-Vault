import { useCallback, useEffect, useMemo, useState } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  GitBranch,
  History,
  Loader2,
  Lock,
  ShieldCheck,
  Star,
  Trash2,
} from 'lucide-react';
import type {
  DeleteVersionsReport,
  DeleteVersionsRequest,
  ProtectedVersionInfo,
} from '../../types/models';
import { formatBytes, formatExactTime, formatRelativeTime } from '../../utils/format';
import { ModalShell } from './ModalShell';

export interface PruneHistoryVersionItem {
  id: string;
  versionLabel: string;
  branchName: string;
  message: string;
  isRelease: boolean;
  isCurrent?: boolean;
  fileCount: number;
  rawSize: number;
  createdAt: string;
  branches?: string[];
  tags?: string[];
}

interface PruneHistoryModalProps {
  open: boolean;
  onClose: () => void;
  assetId: string;
  assetTitle: string;
  versions: PruneHistoryVersionItem[];
  anchorVersionId?: string | null;
  onDeleteVersions: (
    assetId: string,
    req: DeleteVersionsRequest,
  ) => Promise<DeleteVersionsReport | null>;
  onCompleted?: (report: DeleteVersionsReport) => Promise<void> | void;
}

export function PruneHistoryModal({
  open,
  onClose,
  assetId,
  assetTitle,
  versions,
  anchorVersionId = null,
  onDeleteVersions,
  onCompleted,
}: PruneHistoryModalProps) {
  const [branchFilter, setBranchFilter] = useState<string>('ALL');
  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [allScanReport, setAllScanReport] = useState<DeleteVersionsReport | null>(null);
  const [scanningAll, setScanningAll] = useState(false);
  const [previewReport, setPreviewReport] = useState<DeleteVersionsReport | null>(null);
  const [previewing, setPreviewing] = useState(false);
  const [executing, setExecuting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [doneReport, setDoneReport] = useState<DeleteVersionsReport | null>(null);

  const branches = useMemo(() => {
    const set = new Set<string>();
    for (const v of versions) set.add(v.branchName || 'main');
    return Array.from(set);
  }, [versions]);

  const visibleVersions = useMemo(
    () =>
      branchFilter === 'ALL'
        ? versions
        : versions.filter((v) => (v.branchName || 'main') === branchFilter),
    [versions, branchFilter],
  );

  // Initial dry-run scan over all versions to obtain server-verified protection reasons
  const scanAllProtections = useCallback(async () => {
    if (!open || !assetId || versions.length === 0) return;
    setScanningAll(true);
    setError(null);
    setDoneReport(null);
    setSelectedIds([]);
    setPreviewReport(null);
    try {
      const report = await onDeleteVersions(assetId, {
        versionIds: versions.map((v) => v.id),
        dryRun: true,
        runGc: true,
      });
      setAllScanReport(report);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      setAllScanReport(null);
    } finally {
      setScanningAll(false);
    }
  }, [open, assetId, versions, onDeleteVersions]);

  useEffect(() => {
    if (open) {
      setBranchFilter('ALL');
      void scanAllProtections();
    }
  }, [open, scanAllProtections]);

  const protectedById = useMemo(() => {
    const map = new Map<string, ProtectedVersionInfo>();
    if (allScanReport) {
      for (const p of allScanReport.protected) {
        map.set(p.versionId, p);
      }
    }
    return map;
  }, [allScanReport]);

  const deletableIdSet = useMemo(() => {
    if (!allScanReport) return new Set<string>();
    return new Set(allScanReport.deletable.map((d) => d.versionId));
  }, [allScanReport]);

  const soloBytesById = useMemo(() => {
    const map = new Map<string, number>();
    if (allScanReport) {
      for (const d of allScanReport.deletable) {
        map.set(d.versionId, d.exclusiveBytes);
      }
    }
    return map;
  }, [allScanReport]);

  // Live dry-run preview whenever the user changes the selected subset
  useEffect(() => {
    if (!open || !assetId || selectedIds.length === 0) {
      setPreviewReport(null);
      return;
    }
    let cancelled = false;
    setPreviewing(true);
    setError(null);
    void onDeleteVersions(assetId, {
      versionIds: selectedIds,
      dryRun: true,
      runGc: true,
    })
      .then((res) => {
        if (!cancelled) setPreviewReport(res);
      })
      .catch((err) => {
        if (!cancelled) {
          setError(err instanceof Error ? err.message : String(err));
          setPreviewReport(null);
        }
      })
      .finally(() => {
        if (!cancelled) setPreviewing(false);
      });
    return () => {
      cancelled = true;
    };
  }, [open, assetId, selectedIds, onDeleteVersions]);

  const toggleSelect = (id: string) => {
    if (!deletableIdSet.has(id) || executing || doneReport) return;
    setSelectedIds((prev) =>
      prev.includes(id) ? prev.filter((item) => item !== id) : [...prev, id],
    );
  };

  const selectOlderThanAnchor = () => {
    if (executing || doneReport) return;
    const anchorIdx = anchorVersionId
      ? visibleVersions.findIndex((v) => v.id === anchorVersionId)
      : 0;
    const startIdx = anchorIdx >= 0 ? anchorIdx + 1 : 1;
    const ids = visibleVersions
      .slice(startIdx)
      .filter((v) => deletableIdSet.has(v.id))
      .map((v) => v.id);
    setSelectedIds(ids);
  };

  const selectKeepLatestN = (keepCount: number) => {
    if (executing || doneReport) return;
    const ids = visibleVersions
      .slice(keepCount)
      .filter((v) => deletableIdSet.has(v.id))
      .map((v) => v.id);
    setSelectedIds(ids);
  };

  const handleConfirmDelete = async () => {
    if (!assetId || selectedIds.length === 0 || executing || doneReport) return;
    setExecuting(true);
    setError(null);
    try {
      const report = await onDeleteVersions(assetId, {
        versionIds: selectedIds,
        dryRun: false,
        skipProtected: false,
        runGc: true,
      });
      if (report) {
        setDoneReport(report);
        setSelectedIds([]);
        await onCompleted?.(report);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setExecuting(false);
    }
  };

  const canConfirm =
    !scanningAll &&
    !previewing &&
    !executing &&
    !doneReport &&
    selectedIds.length > 0 &&
    (previewReport ? previewReport.deletable.length > 0 && previewReport.protected.length === 0 : true);

  return (
    <ModalShell
      open={open}
      onClose={onClose}
      title={`清理旧历史版本 · ${assetTitle}`}
      subtitle="勾选不再需要的旧版本以释放仓库空间；受保护版本与被其他版本/资产共享的数据块会自动保留"
      icon={
        <div className="w-8 h-8 rounded-lg bg-rose-500/15 border border-rose-500/35 flex items-center justify-center">
          <History className="w-4 h-4 text-rose-300" />
        </div>
      }
      maxWidthClass="max-w-3xl"
      footer={
        <>
          <button
            type="button"
            onClick={onClose}
            disabled={executing}
            className="h-8.5 px-3.5 rounded-lg bg-[#1D222E] hover:bg-[#252C3B] text-[12.5px] text-[#CBD3E1] transition cursor-pointer"
          >
            {doneReport ? '完成并关闭' : '取消'}
          </button>
          {!doneReport && (
            <button
              type="button"
              data-testid="prune-history-confirm-btn"
              onClick={() => void handleConfirmDelete()}
              disabled={!canConfirm}
              className="h-8.5 px-4 rounded-lg bg-rose-500 hover:bg-rose-400 disabled:opacity-40 disabled:cursor-not-allowed text-[12.5px] font-semibold text-white flex items-center gap-1.5 transition cursor-pointer"
            >
              {executing ? (
                <Loader2 className="w-3.5 h-3.5 animate-spin" />
              ) : (
                <Trash2 className="w-3.5 h-3.5" />
              )}
              <span>
                {executing
                  ? '正在删除并回收空间...'
                  : selectedIds.length === 0
                    ? '请先勾选旧版本'
                    : `永久删除 ${selectedIds.length} 个旧版本${
                        previewReport
                          ? `（预计释放 ${formatBytes(previewReport.estimatedReclaimableBytes)}）`
                          : ''
                      }`}
              </span>
            </button>
          )}
        </>
      }
    >
      <div data-testid="prune-history-modal" className="space-y-4">
        {/* Safety Rules Notice */}
        <div className="p-3 rounded-xl bg-[#10151F] border border-[#253147] text-[11.5px] text-[#B6C2D8] flex items-start gap-2.5 leading-relaxed">
          <ShieldCheck className="w-4 h-4 text-emerald-400 shrink-0 mt-0.5" />
          <div>
            <strong>引用保护规则</strong>：分支 HEAD、标签、正式版、当前活跃版本、工作区基线、本地暂存、待推队列、搭配/依赖/演出轨道锁定的版本均自动锁定不可删；
            被其他版本或角色共享的贴图、模型与分块将完整保留。此操作仅清理仓库历史对象，<strong>不会删除本机已下载的独立副本目录</strong>。
          </div>
        </div>

        {error && (
          <div className="p-3 rounded-xl bg-rose-500/12 border border-rose-500/35 text-[12px] text-rose-200 flex items-start gap-2">
            <AlertTriangle className="w-4 h-4 text-rose-400 shrink-0 mt-0.5" />
            <span>{error}</span>
          </div>
        )}

        {doneReport && (
          <div
            data-testid="prune-history-done-banner"
            className="p-3.5 rounded-xl bg-emerald-500/12 border border-emerald-500/35 text-[12px] text-emerald-200 flex items-start gap-2.5"
          >
            <CheckCircle2 className="w-4 h-4 text-emerald-400 shrink-0 mt-0.5" />
            <div className="space-y-1">
              <div>
                已永久删除 <strong>{doneReport.deletedVersionIds.length}</strong> 个历史版本，
                实际释放物理空间{' '}
                <strong className="font-mono-num">{formatBytes(doneReport.reclaimedBytes)}</strong>
                （回收 {doneReport.removedBlobs} 个对象 / {doneReport.removedChunks} 个分块）。
              </div>
              <div className="text-[11px] text-emerald-100/80">
                保留剩余版本 {doneReport.remainingVersions} 个
                {doneReport.sharedProtectedFiles > 0 || doneReport.sharedProtectedChunks > 0
                  ? ` · 已保护 ${doneReport.sharedProtectedFiles} 个共享文件与 ${doneReport.sharedProtectedChunks} 个共享分块`
                  : ''}
                {doneReport.reparentedCommits.length > 0
                  ? ` · 自动重接 ${doneReport.reparentedCommits.length} 个后续提交父节点`
                  : ''}
                。
              </div>
            </div>
          </div>
        )}

        {/* Quick-select & Branch Filter Bar */}
        {!doneReport && (
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-1.5">
              {branches.length > 1 && (
                <label className="flex items-center gap-1.5 bg-[#10131A] border border-[#262D3B] rounded-lg px-2 h-7 text-[11.5px] text-[#C8D1E2]">
                  <GitBranch className="w-3 h-3 text-[#5E9BFF]" />
                  <select
                    value={branchFilter}
                    onChange={(e) => setBranchFilter(e.target.value)}
                    aria-label="按分支筛选待清理历史"
                    className="bg-transparent focus:outline-none cursor-pointer"
                  >
                    <option value="ALL" className="bg-[#161A22]">
                      全部分支 ({versions.length})
                    </option>
                    {branches.map((b) => (
                      <option key={b} value={b} className="bg-[#161A22]">
                        {b}
                      </option>
                    ))}
                  </select>
                </label>
              )}

              <button
                type="button"
                disabled={scanningAll || executing}
                onClick={selectOlderThanAnchor}
                className="h-7 px-2.5 rounded-lg bg-[#1A2334] hover:bg-[#23314A] border border-[#2F4368] text-[11px] text-[#A8C6FF] cursor-pointer"
              >
                选中早于当前所选的旧版本
              </button>
              <button
                type="button"
                disabled={scanningAll || executing}
                onClick={() => selectKeepLatestN(3)}
                className="h-7 px-2.5 rounded-lg bg-[#171C26] hover:bg-[#222938] border border-[#293142] text-[11px] text-[#CBD3E1] cursor-pointer"
              >
                保留最近 3 个
              </button>
              <button
                type="button"
                disabled={scanningAll || executing}
                onClick={() => selectKeepLatestN(5)}
                className="h-7 px-2.5 rounded-lg bg-[#171C26] hover:bg-[#222938] border border-[#293142] text-[11px] text-[#CBD3E1] cursor-pointer"
              >
                保留最近 5 个
              </button>
              {selectedIds.length > 0 && (
                <button
                  type="button"
                  disabled={executing}
                  onClick={() => setSelectedIds([])}
                  className="h-7 px-2 rounded-lg bg-white/8 hover:bg-white/14 text-[11px] text-[#CBD3E1] cursor-pointer"
                >
                  清空勾选
                </button>
              )}
            </div>

            <div className="text-[11px] text-[#838EA3] font-mono-num">
              可清理 {deletableIdSet.size} / 总计 {versions.length} 个版本
            </div>
          </div>
        )}

        {/* Live Reclamation Preview Summary */}
        {!doneReport && selectedIds.length > 0 && (
          <div
            data-testid="prune-history-preview-summary"
            className="grid grid-cols-2 sm:grid-cols-4 gap-2"
          >
            <div className="rounded-lg bg-[#10141B] border border-[#232A38] p-2.5">
              <div className="text-[10.5px] text-[#7D879B]">已选待删版本</div>
              <div className="font-mono-num text-[15px] font-bold text-rose-300 mt-0.5">
                {selectedIds.length} 个
              </div>
            </div>
            <div className="rounded-lg bg-[#10141B] border border-[#232A38] p-2.5">
              <div className="text-[10.5px] text-[#7D879B]">预计释放物理空间</div>
              <div className="font-mono-num text-[15px] font-bold text-emerald-300 mt-0.5">
                {previewing ? '计算中...' : formatBytes(previewReport?.estimatedReclaimableBytes ?? 0)}
              </div>
            </div>
            <div className="rounded-lg bg-[#10141B] border border-[#232A38] p-2.5">
              <div className="text-[10.5px] text-[#7D879B]">共享保护对象</div>
              <div className="font-mono-num text-[14px] font-semibold text-[#A8C6FF] mt-0.5">
                {previewing
                  ? '...'
                  : `${previewReport?.sharedProtectedFiles ?? 0} 文件 / ${previewReport?.sharedProtectedChunks ?? 0} 块`}
              </div>
            </div>
            <div className="rounded-lg bg-[#10141B] border border-[#232A38] p-2.5">
              <div className="text-[10.5px] text-[#7D879B]">DAG 父节点重接</div>
              <div className="font-mono-num text-[14px] font-semibold text-[#DCE2EE] mt-0.5">
                {previewing ? '...' : `${previewReport?.reparentedCommits.length ?? 0} 个提交`}
              </div>
            </div>
          </div>
        )}

        {/* Version Selection List */}
        {!doneReport && (
          <div className="rounded-xl overflow-hidden border border-[#242B39] bg-[#0E1117]">
            {scanningAll ? (
              <div className="py-10 flex flex-col items-center justify-center gap-2 text-[#8892A6]">
                <Loader2 className="w-5 h-5 animate-spin text-[#5E9BFF]" />
                <span className="text-[12px]">正在核验全部版本的分支、标签与跨资产引用保护...</span>
              </div>
            ) : (
              <div className="max-h-72 overflow-y-auto divide-y divide-[#1A1F29]">
                {visibleVersions.map((ver) => {
                  const prot = protectedById.get(ver.id);
                  const isDeletable = deletableIdSet.has(ver.id);
                  const checked = selectedIds.includes(ver.id);
                  const soloBytes = soloBytesById.get(ver.id) ?? 0;

                  return (
                    <label
                      key={ver.id}
                      data-testid={`prune-ver-row-${ver.id}`}
                      className={`flex items-start gap-2.5 px-3 py-2.5 transition ${
                        isDeletable
                          ? checked
                            ? 'bg-rose-500/10 cursor-pointer'
                            : 'hover:bg-[#141922] cursor-pointer'
                          : 'bg-[#0C0F15] opacity-75 cursor-not-allowed'
                      }`}
                    >
                      <input
                        type="checkbox"
                        checked={checked}
                        disabled={!isDeletable || executing}
                        onChange={() => toggleSelect(ver.id)}
                        className="mt-1 w-3.5 h-3.5 accent-rose-500 cursor-pointer disabled:cursor-not-allowed"
                      />
                      <div className="flex-1 min-w-0 space-y-1">
                        <div className="flex items-center justify-between gap-2">
                          <div className="flex items-center gap-1.5 flex-wrap min-w-0">
                            <span className="font-mono-num text-[12.5px] font-semibold text-[#F1F4FA]">
                              {ver.versionLabel}
                            </span>
                            <span className="px-1.5 py-0.2 rounded bg-[#182438] border border-[#2C4166] text-[#9CC2FF] text-[10px] font-mono-num">
                              {ver.branchName || 'main'}
                            </span>
                            {ver.isRelease && (
                              <span className="inline-flex items-center gap-0.5 px-1.5 py-0.2 rounded bg-[#F5B942]/18 border border-[#F5B942]/40 text-[#FFD57A] text-[9.5px] font-semibold">
                                <Star className="w-2.5 h-2.5 fill-[#F5B942] text-[#F5B942]" />
                                正式版
                              </span>
                            )}
                            {prot && (
                              <span className="inline-flex items-center gap-1 px-1.5 py-0.2 rounded bg-amber-500/15 border border-amber-400/35 text-amber-200 text-[10px]">
                                <Lock className="w-2.5 h-2.5" />
                                <span>受保护</span>
                              </span>
                            )}
                          </div>
                          <span
                            className="text-[10.5px] text-[#7D879B] shrink-0 font-mono-num"
                            title={formatExactTime(ver.createdAt)}
                          >
                            {formatRelativeTime(ver.createdAt)}
                          </span>
                        </div>

                        <div className="text-[11.5px] text-[#BDC6D6] truncate">
                          {ver.message || '（无版本备注）'}
                        </div>

                        <div className="flex flex-wrap items-center justify-between gap-2 text-[10.5px] font-mono-num text-[#7B8599]">
                          <span>
                            {ver.fileCount} 文件 · 逻辑 {formatBytes(ver.rawSize)}
                            {isDeletable && soloBytes > 0
                              ? ` · 独占 ${formatBytes(soloBytes)}`
                              : ''}
                          </span>
                          {prot && (
                            <span className="font-sans text-amber-300/90 text-[10.5px]">
                              保护原因：{prot.reasons.join('、')}
                            </span>
                          )}
                        </div>
                      </div>
                    </label>
                  );
                })}
              </div>
            )}
          </div>
        )}
      </div>
    </ModalShell>
  );
}
