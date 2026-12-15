import { useCallback, useEffect, useState } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  CloudOff,
  HardDrive,
  Loader2,
  ShieldAlert,
  ShieldCheck,
  Trash2,
} from 'lucide-react';
import type {
  WorkingCopyStatus,
  WorkspaceActionPlanRequest,
  WorkspaceActionPlanResponse,
  WorkspaceApplyPlanResponse,
} from '../../types/models';
import { FILE_ROLE_META, formatBytes, shortHash } from '../../utils/format';
import { ModalShell } from './ModalShell';

interface ReleaseSpaceModalProps {
  open: boolean;
  onClose: () => void;
  copy: WorkingCopyStatus | null;
  workspaceWrite: boolean;
  nasReachable: boolean;
  onRequestPlan: (req: WorkspaceActionPlanRequest) => Promise<WorkspaceActionPlanResponse>;
  onApplyPlan: (planId: string) => Promise<WorkspaceApplyPlanResponse>;
}

export function ReleaseSpaceModal({
  open,
  onClose,
  copy,
  workspaceWrite,
  nasReachable,
  onRequestPlan,
  onApplyPlan,
}: ReleaseSpaceModalProps) {
  const [plan, setPlan] = useState<WorkspaceActionPlanResponse | null>(null);
  const [planning, setPlanning] = useState(false);
  const [planError, setPlanError] = useState<string | null>(null);
  const [applying, setApplying] = useState(false);
  const [result, setResult] = useState<WorkspaceApplyPlanResponse | null>(null);

  const loadPreflight = useCallback(async () => {
    if (!open || !copy) return;
    setPlanning(true);
    setPlanError(null);
    setResult(null);
    try {
      const res = await onRequestPlan({ copyId: copy.id, action: 'release' });
      setPlan(res);
    } catch (err) {
      setPlan(null);
      setPlanError(err instanceof Error ? err.message : String(err));
    } finally {
      setPlanning(false);
    }
  }, [open, copy, onRequestPlan]);

  useEffect(() => {
    void loadPreflight();
  }, [loadPreflight]);

  const effectiveNasReachable = nasReachable && (plan ? plan.nasReachable : true);
  const canConfirm =
    workspaceWrite &&
    Boolean(copy?.managed) &&
    effectiveNasReachable &&
    Boolean(plan?.canExecute) &&
    !planning &&
    !applying &&
    !result;

  const handleConfirm = async () => {
    if (!canConfirm || !plan) return;
    setApplying(true);
    setPlanError(null);
    try {
      const res = await onApplyPlan(plan.planId);
      setResult(res);
    } catch (err) {
      setPlanError(err instanceof Error ? err.message : String(err));
    } finally {
      setApplying(false);
    }
  };

  const extraBlocks: string[] = [];
  if (!workspaceWrite) {
    extraBlocks.push('当前为只读网页环境，本地工作区空间释放仅在桌面端开放');
  }
  if (copy && !copy.managed) {
    extraBlocks.push('当前目录为只读绑定的用户原工程，禁止释放本地空间');
  }
  if (!effectiveNasReachable) {
    extraBlocks.push('NAS 远程仓库不可达，无法核验精确基线版本可独立恢复，已禁用释放');
  }

  const allBlockingReasons = Array.from(
    new Set([...extraBlocks, ...(plan?.blockingReasons ?? [])]),
  );

  return (
    <ModalShell
      open={open && Boolean(copy)}
      onClose={onClose}
      title={`释放本地空间 · ${copy?.assetName ?? ''}`}
      subtitle={
        copy
          ? `${copy.localDir} · 基线 ${copy.baseVersionLabel ?? shortHash(copy.baseCommitId, 8)}`
          : undefined
      }
      icon={
        <div className="w-8 h-8 rounded-lg bg-amber-500/15 border border-amber-500/35 flex items-center justify-center">
          <HardDrive className="w-4 h-4 text-amber-400" />
        </div>
      }
      maxWidthClass="max-w-3xl"
      footer={
        <>
          <button
            type="button"
            onClick={onClose}
            disabled={applying}
            className="h-8.5 px-3.5 rounded-lg bg-[#1D222E] hover:bg-[#252C3B] text-[12.5px] text-[#CBD3E1] transition cursor-pointer"
          >
            关闭
          </button>
          <button
            type="button"
            onClick={() => void handleConfirm()}
            disabled={!canConfirm}
            className="h-8.5 px-4 rounded-lg bg-amber-500 hover:bg-amber-400 disabled:opacity-40 disabled:cursor-not-allowed text-[12.5px] font-semibold text-[#11141A] flex items-center gap-1.5 transition cursor-pointer"
          >
            {applying ? (
              <Loader2 className="w-3.5 h-3.5 animate-spin" />
            ) : (
              <Trash2 className="w-3.5 h-3.5" />
            )}
            <span>
              {applying
                ? '正在核验并释放受管文件...'
                : result
                  ? '已完成释放'
                  : plan?.canExecute && canConfirm
                    ? `确认释放 (${formatBytes(plan.netBytesToFree)})`
                    : '未通过安全预检，无法释放'}
            </span>
          </button>
        </>
      }
    >
      <div className="space-y-4">
        {/* Safety Rules Callout */}
        <div className="p-3 rounded-xl bg-[#10151F] border border-[#253147] text-[11.5px] text-[#B6C2D8] flex items-start gap-2.5 leading-relaxed">
          <ShieldCheck className="w-4 h-4 text-emerald-400 shrink-0 mt-0.5" />
          <div>
            仅逐个移除清单内已确认可从 NAS 独立恢复的受管副本文件（严禁递归清空工作根目录）。
            <strong className="text-[#E6ECF7]">
              不删除 NAS 历史版本，不连带清理本地对象缓存
            </strong>
            ，日后可随时一键重新取回。
          </div>
        </div>

        {/* Blocking Reasons */}
        {allBlockingReasons.length > 0 && (
          <div
            data-testid="release-blocking-alert"
            className="p-3.5 rounded-xl bg-rose-500/12 border border-rose-500/40 space-y-1.5"
          >
            <div className="text-[12px] font-semibold text-rose-200 flex items-center gap-1.5">
              {!effectiveNasReachable ? (
                <CloudOff className="w-4 h-4 text-rose-400" />
              ) : (
                <ShieldAlert className="w-4 h-4 text-rose-400" />
              )}
              <span>安全护栏已阻止空间释放</span>
            </div>
            <ul className="list-disc pl-5 text-[11.5px] text-rose-100/90 space-y-0.5">
              {allBlockingReasons.map((reason) => (
                <li key={reason}>{reason}</li>
              ))}
            </ul>
          </div>
        )}

        {planError && (
          <div className="p-3 rounded-xl bg-rose-500/12 border border-rose-500/35 text-[12px] text-rose-200 flex items-start gap-2">
            <AlertTriangle className="w-4 h-4 text-rose-400 shrink-0 mt-0.5" />
            <span>预检失败：{planError}</span>
          </div>
        )}

        {result && (
          <div
            data-testid="release-done-banner"
            className="p-3 rounded-xl bg-emerald-500/12 border border-emerald-500/35 text-[12px] text-emerald-200 flex items-center gap-2"
          >
            <CheckCircle2 className="w-4 h-4 text-emerald-400 shrink-0" />
            <span>
              已安全释放 <strong>{result.appliedFiles}</strong> 个受管文件（跳过{' '}
              {result.skippedFiles} 个），实际净释放磁盘{' '}
              <strong className="font-mono-num">{formatBytes(result.netBytesFreed)}</strong>。
            </span>
          </div>
        )}

        {/* Preflight Summary & File Table */}
        {planning ? (
          <div className="py-10 flex flex-col items-center justify-center gap-2 text-[#8892A6]">
            <Loader2 className="w-5 h-5 animate-spin text-amber-400" />
            <span className="text-[12px]">正在向 NAS 核验基线版本完整性与本地文件哈希...</span>
          </div>
        ) : (
          plan && (
            <div className="space-y-3" data-testid="release-preflight-table">
              <div className="grid grid-cols-2 sm:grid-cols-4 gap-2">
                <div className="rounded-lg bg-[#10141B] border border-[#232A38] p-2.5">
                  <div className="text-[10.5px] text-[#7D879B]">预计净释放</div>
                  <div className="font-mono-num text-[15px] font-bold text-amber-300 mt-0.5">
                    {formatBytes(plan.netBytesToFree)}
                  </div>
                </div>
                <div className="rounded-lg bg-[#10141B] border border-[#232A38] p-2.5">
                  <div className="text-[10.5px] text-[#7D879B]">可释放文件</div>
                  <div className="font-mono-num text-[15px] font-semibold text-emerald-300 mt-0.5">
                    {plan.eligibleFiles}
                  </div>
                </div>
                <div className="rounded-lg bg-[#10141B] border border-[#232A38] p-2.5">
                  <div className="text-[10.5px] text-[#7D879B]">跳过保留文件</div>
                  <div className="font-mono-num text-[15px] font-semibold text-[#C8D1E2] mt-0.5">
                    {plan.skippedFiles}
                  </div>
                </div>
                <div className="rounded-lg bg-[#10141B] border border-[#232A38] p-2.5">
                  <div className="text-[10.5px] text-[#7D879B]">NAS 基线核验</div>
                  <div
                    className={`text-[12.5px] font-semibold mt-1 ${
                      plan.nasCommitVerified ? 'text-emerald-300' : 'text-rose-300'
                    }`}
                  >
                    {plan.nasCommitVerified ? '已核验可独立恢复' : '未通过核验'}
                  </div>
                </div>
              </div>

              <div className="rounded-xl overflow-hidden border border-[#242B39] bg-[#0E1117]">
                <div className="max-h-60 overflow-y-auto">
                  <table className="w-full text-left border-collapse text-[11.5px]">
                    <thead className="sticky top-0 bg-[#151A23] border-b border-[#222937] text-[10.5px] text-[#8D97AA]">
                      <tr>
                        <th className="py-2 px-3 font-semibold">相对路径</th>
                        <th className="py-2 px-2 font-semibold">BLAKE3</th>
                        <th className="py-2 px-2 font-semibold">大小</th>
                        <th className="py-2 px-2 font-semibold">NAS 核验</th>
                        <th className="py-2 px-3 font-semibold">结果 / 跳过原因</th>
                      </tr>
                    </thead>
                    <tbody className="divide-y divide-[#1A1F29]">
                      {plan.entries.map((entry) => {
                        const meta = FILE_ROLE_META[entry.role] ?? FILE_ROLE_META.other;
                        return (
                          <tr key={entry.relPath} className="hover:bg-[#141922]">
                            <td className="py-2 px-3">
                              <div className="flex items-center gap-1.5 min-w-0">
                                <span
                                  className={`px-1 py-0.2 rounded border text-[9px] font-mono-num font-semibold shrink-0 ${meta.pillClass}`}
                                >
                                  {meta.code}
                                </span>
                                <span
                                  className="font-mono-num text-[#DCE2EE] truncate max-w-[240px]"
                                  title={entry.relPath}
                                >
                                  {entry.relPath}
                                </span>
                              </div>
                            </td>
                            <td className="py-2 px-2 font-mono-num text-[#8792A7]">
                              {shortHash(entry.blake3Hash, 7)}
                            </td>
                            <td className="py-2 px-2 font-mono-num text-[#AEB8CA]">
                              {formatBytes(entry.rawSize)}
                            </td>
                            <td className="py-2 px-2">
                              {entry.nasVerified ? (
                                <span className="text-emerald-300">已核验</span>
                              ) : (
                                <span className="text-[#7E899E]">未归档</span>
                              )}
                            </td>
                            <td className="py-2 px-3">
                              {entry.eligible ? (
                                <span className="px-1.5 py-0.5 rounded bg-amber-500/15 text-amber-200 text-[10.5px]">
                                  将释放
                                </span>
                              ) : (
                                <span className="text-rose-300/90 text-[11px]">
                                  跳过：{entry.skipReason || '受保护文件'}
                                </span>
                              )}
                            </td>
                          </tr>
                        );
                      })}
                    </tbody>
                  </table>
                </div>
              </div>
            </div>
          )
        )}
      </div>
    </ModalShell>
  );
}
