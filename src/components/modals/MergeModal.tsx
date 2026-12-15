import { useCallback, useEffect, useMemo, useState } from 'react';
import {
  AlertTriangle,
  ArrowRight,
  CheckCircle2,
  GitMerge,
  Loader2,
} from 'lucide-react';
import type {
  AssetRef,
  MergeCommitRequest,
  MergePreviewResponse,
  MergeResolutionChoice,
} from '../../types/models';
import { FILE_ROLE_META, shortHash } from '../../utils/format';
import { ModalShell } from './ModalShell';

interface MergeModalProps {
  open: boolean;
  onClose: () => void;
  assetId: string;
  assetName: string;
  branchRefs: AssetRef[];
  defaultSourceBranch?: string;
  onPreviewMerge: (
    assetId: string,
    sourceRefOrCommit: string,
    targetBranch: string,
  ) => Promise<MergePreviewResponse>;
  onCommitMerge: (req: MergeCommitRequest) => Promise<void>;
}

export function MergeModal({
  open,
  onClose,
  assetId,
  assetName,
  branchRefs,
  defaultSourceBranch,
  onPreviewMerge,
  onCommitMerge,
}: MergeModalProps) {
  const [targetBranch, setTargetBranch] = useState('main');
  const [sourceBranch, setSourceBranch] = useState('');
  const [message, setMessage] = useState('');
  const [preview, setPreview] = useState<MergePreviewResponse | null>(null);
  const [previewLoading, setPreviewLoading] = useState(false);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [resolutions, setResolutions] = useState<Record<string, MergeResolutionChoice>>({});
  const [submitting, setSubmitting] = useState(false);

  const branchNames = useMemo(() => branchRefs.map((r) => r.name), [branchRefs]);

  useEffect(() => {
    if (!open) return;
    const defaultTarget = branchNames.includes('main') ? 'main' : branchNames[0] ?? 'main';
    const candidateSource =
      defaultSourceBranch && defaultSourceBranch !== defaultTarget
        ? defaultSourceBranch
        : branchNames.find((b) => b !== defaultTarget) ?? '';
    setTargetBranch(defaultTarget);
    setSourceBranch(candidateSource);
    setMessage('');
    setPreview(null);
    setPreviewError(null);
    setResolutions({});
  }, [open, branchNames.join(','), defaultSourceBranch]);

  const loadPreview = useCallback(async () => {
    if (!open || !sourceBranch || !targetBranch || sourceBranch === targetBranch) {
      setPreview(null);
      return;
    }
    setPreviewLoading(true);
    setPreviewError(null);
    try {
      const res = await onPreviewMerge(assetId, sourceBranch, targetBranch);
      setPreview(res);
      const initialResolutions: Record<string, MergeResolutionChoice> = {};
      for (const c of res.conflicts) {
        initialResolutions[c.relPath] = 'ours';
      }
      setResolutions(initialResolutions);
    } catch (err) {
      setPreview(null);
      setPreviewError(err instanceof Error ? err.message : String(err));
    } finally {
      setPreviewLoading(false);
    }
  }, [open, assetId, sourceBranch, targetBranch, onPreviewMerge]);

  useEffect(() => {
    void loadPreview();
  }, [loadPreview]);

  const unresolvedCount = preview
    ? preview.conflicts.filter((c) => !resolutions[c.relPath]).length
    : 0;

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!preview || unresolvedCount > 0) return;
    setSubmitting(true);
    try {
      await onCommitMerge({
        assetId,
        sourceRefOrCommit: sourceBranch,
        targetBranch,
        expectedTargetHeadId: preview.targetHeadId || null,
        resolutions: preview.conflicts.length > 0 ? resolutions : undefined,
        message: message.trim() || `合并分支 ${sourceBranch} 至 ${targetBranch}`,
      });
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <ModalShell
      open={open}
      onClose={onClose}
      title="三方合并分支"
      subtitle={`${assetName} · 基于共同祖先 (LCA) 生成双父合并提交，绝不按修改时间猜测`}
      icon={
        <div className="w-8 h-8 rounded-lg bg-purple-500/15 border border-purple-500/35 flex items-center justify-center">
          <GitMerge className="w-4 h-4 text-purple-300" />
        </div>
      }
      maxWidthClass="max-w-2xl"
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
            form="merge-branch-form"
            disabled={
              submitting ||
              previewLoading ||
              !preview ||
              sourceBranch === targetBranch ||
              unresolvedCount > 0
            }
            className="h-8.5 px-4 rounded-lg bg-purple-500 hover:bg-purple-400 disabled:opacity-45 disabled:cursor-not-allowed text-[12.5px] font-semibold text-white flex items-center gap-1.5 transition cursor-pointer"
          >
            {submitting && <Loader2 className="w-3.5 h-3.5 animate-spin" />}
            <span>{submitting ? '正在创建双父合并提交...' : '确认提交合并'}</span>
          </button>
        </>
      }
    >
      <form id="merge-branch-form" onSubmit={handleSubmit} className="space-y-4">
        {branchNames.length < 2 ? (
          <div className="p-4 rounded-xl bg-[#0F1218] border border-[#242B39] text-center text-[12.5px] text-[#8E98AC]">
            当前资产仅有 1 个分支，请先从历史版本创建一个实验分支后再执行合并。
          </div>
        ) : (
          <>
            {/* Branch Pair Picker */}
            <div className="p-3 rounded-xl bg-[#0F1218] border border-[#252C3A] flex flex-wrap sm:flex-nowrap items-center gap-2.5">
              <div className="flex-1 min-w-[160px]">
                <div className="text-[10.5px] text-[#7A8499] mb-1">来源分支 (theirs)</div>
                <select
                  value={sourceBranch}
                  onChange={(e) => setSourceBranch(e.target.value)}
                  className="w-full h-8.5 px-2.5 rounded-lg bg-[#171B24] border border-[#2C3446] font-mono-num text-[12px] text-white focus:outline-none focus:border-purple-400"
                >
                  {branchNames.map((b) => (
                    <option key={b} value={b} className="bg-[#171B24]">
                      {b}
                    </option>
                  ))}
                </select>
              </div>

              <ArrowRight className="w-4 h-4 text-purple-400 mt-4 shrink-0" />

              <div className="flex-1 min-w-[160px]">
                <div className="text-[10.5px] text-[#7A8499] mb-1">目标分支 (ours)</div>
                <select
                  value={targetBranch}
                  onChange={(e) => setTargetBranch(e.target.value)}
                  className="w-full h-8.5 px-2.5 rounded-lg bg-[#171B24] border border-[#2C3446] font-mono-num text-[12px] text-white focus:outline-none focus:border-purple-400"
                >
                  {branchNames.map((b) => (
                    <option key={b} value={b} className="bg-[#171B24]">
                      {b}
                    </option>
                  ))}
                </select>
              </div>
            </div>

            {sourceBranch === targetBranch && (
              <div className="p-3 rounded-xl bg-amber-500/10 border border-amber-500/30 text-[12px] text-amber-200">
                来源分支与目标分支不能相同，请选择两个不同的分支。
              </div>
            )}

            {previewError && (
              <div className="p-3 rounded-xl bg-rose-500/12 border border-rose-500/35 text-[12px] text-rose-200">
                合并预览失败：{previewError}
              </div>
            )}

            {previewLoading ? (
              <div className="py-10 flex flex-col items-center justify-center gap-2 text-[#8892A6]">
                <Loader2 className="w-5 h-5 animate-spin text-purple-400" />
                <span className="text-[12px]">正在定位共同祖先并执行三方文件比对...</span>
              </div>
            ) : (
              preview && (
                <div className="space-y-3.5">
                  {/* Auto-Merge vs Conflict Status */}
                  {preview.conflicts.length === 0 ? (
                    <div className="p-3 rounded-xl bg-emerald-500/10 border border-emerald-500/30 flex items-center gap-2 text-[12px] text-emerald-200">
                      <CheckCircle2 className="w-4 h-4 text-emerald-400 shrink-0" />
                      <span>
                        无文件冲突！可直接生成双父合并提交（自动合并 {preview.autoMergedFiles.length}{' '}
                        个文件变动）。
                      </span>
                    </div>
                  ) : (
                    <div className="space-y-2">
                      <div className="p-3 rounded-xl bg-amber-500/12 border border-amber-500/35 flex items-start gap-2 text-[12px] text-amber-100">
                        <AlertTriangle className="w-4 h-4 text-amber-400 shrink-0 mt-0.5" />
                        <span>
                          检测到 <strong>{preview.conflicts.length}</strong>{' '}
                          个双改冲突文件，请逐项明确选择保留策略：
                        </span>
                      </div>

                      <div className="rounded-xl bg-[#0F1218] border border-[#262D3B] divide-y divide-[#1D222E]">
                        {preview.conflicts.map((conflict) => {
                          const choice = resolutions[conflict.relPath] ?? 'ours';
                          const meta = FILE_ROLE_META[conflict.role] ?? FILE_ROLE_META.other;
                          return (
                            <div
                              key={conflict.relPath}
                              className="p-3 flex flex-col sm:flex-row sm:items-center justify-between gap-2.5"
                            >
                              <div className="min-w-0 space-y-0.5">
                                <div className="flex items-center gap-2 min-w-0">
                                  <span
                                    className={`px-1.5 py-0.2 rounded border text-[9.5px] font-mono-num font-semibold shrink-0 ${meta.pillClass}`}
                                  >
                                    {meta.code}
                                  </span>
                                  <span className="truncate font-mono-num text-[12px] text-[#EDF1F8]">
                                    {conflict.relPath}
                                  </span>
                                </div>
                                <div className="text-[10.5px] font-mono-num text-[#7E899E]">
                                  ours {shortHash(conflict.oursHash, 7)} vs theirs{' '}
                                  {shortHash(conflict.theirsHash, 7)}
                                </div>
                              </div>

                              <div className="flex items-center gap-1.5 shrink-0">
                                <button
                                  type="button"
                                  onClick={() =>
                                    setResolutions((prev) => ({
                                      ...prev,
                                      [conflict.relPath]: 'ours',
                                    }))
                                  }
                                  className={`px-2.5 py-1 rounded-lg border text-[11px] font-medium cursor-pointer transition ${
                                    choice === 'ours'
                                      ? 'bg-[#21304C] border-[#4F8CFF] text-[#9AC0FF]'
                                      : 'bg-[#151A23] border-[#293142] text-[#8E98AB]'
                                  }`}
                                >
                                  保留当前分支
                                </button>
                                <button
                                  type="button"
                                  onClick={() =>
                                    setResolutions((prev) => ({
                                      ...prev,
                                      [conflict.relPath]: 'theirs',
                                    }))
                                  }
                                  className={`px-2.5 py-1 rounded-lg border text-[11px] font-medium cursor-pointer transition ${
                                    choice === 'theirs'
                                      ? 'bg-purple-500/20 border-purple-400 text-purple-200'
                                      : 'bg-[#151A23] border-[#293142] text-[#8E98AB]'
                                  }`}
                                >
                                  采用来源分支
                                </button>
                              </div>
                            </div>
                          );
                        })}
                      </div>
                    </div>
                  )}

                  {/* Auto-merged Files List */}
                  {preview.autoMergedFiles.length > 0 && (
                    <div className="rounded-xl bg-[#0E1117] border border-[#232A38] overflow-hidden">
                      <div className="px-3 py-1.5 bg-[#151A23] border-b border-[#202736] text-[11px] font-medium text-[#AEB8CA]">
                        无冲突自动合并文件 ({preview.autoMergedFiles.length})
                      </div>
                      <div className="max-h-32 overflow-y-auto divide-y divide-[#1A1F29]">
                        {preview.autoMergedFiles.map((f) => (
                          <div
                            key={f.relPath}
                            className="px-3 py-1.5 flex items-center justify-between text-[11.5px]"
                          >
                            <span className="font-mono-num text-[#CBD3E1] truncate">
                              {f.relPath}
                            </span>
                            <span className="text-[10.5px] text-emerald-300 shrink-0 ml-2">
                              {f.source === 'theirs' ? `取自 ${sourceBranch}` : `保留 ${targetBranch}`}
                            </span>
                          </div>
                        ))}
                      </div>
                    </div>
                  )}

                  {/* Merge Commit Message */}
                  <div className="space-y-1.5">
                    <label className="block text-[12px] font-medium text-[#C5CEDE]">
                      合并提交说明
                    </label>
                    <input
                      type="text"
                      value={message}
                      onChange={(e) => setMessage(e.target.value)}
                      placeholder={`合并分支 ${sourceBranch} 至 ${targetBranch}`}
                      className="w-full h-9 px-3 rounded-lg bg-[#0F1218] border border-[#2A3140] text-[12.5px] text-white placeholder:text-[#636C7E] focus:outline-none focus:border-purple-400"
                    />
                  </div>
                </div>
              )
            )}
          </>
        )}
      </form>
    </ModalShell>
  );
}
