import { useCallback, useEffect, useMemo, useState } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  Download,
  FileArchive,
  FileCode2,
  FolderKanban,
  GitCompareArrows,
  Loader2,
  PackageCheck,
  ShieldAlert,
} from 'lucide-react';
import { buildCommitFileDownloadUrl } from '../../api/vaultApi';
import type {
  CommitManifestFile,
  DownloadPlanRequest,
  DownloadPlanResponse,
  DownloadScope,
  ExecuteDownloadResponse,
  GraphCommitNode,
} from '../../types/models';
import { FILE_ROLE_META, formatBytes, shortHash } from '../../utils/format';
import type { MediaDownloadCategory } from '../MediaStudioView';
import { ModalShell } from './ModalShell';

interface DownloadModalProps {
  open: boolean;
  mediaCategory?: MediaDownloadCategory;
  onClose: () => void;
  assetId: string;
  assetName: string;
  commit: GraphCommitNode | null;
  allCommits: GraphCommitNode[];
  manifestFiles: CommitManifestFile[];
  manifestLoading: boolean;
  onRequestPlan: (req: DownloadPlanRequest) => Promise<DownloadPlanResponse>;
  onExecuteDownload: (planId: string) => Promise<ExecuteDownloadResponse>;
  onTriggerBrowserDownload?: (url: string, fileName?: string) => void;
}

const SCOPE_OPTIONS: Array<{
  key: DownloadScope;
  title: string;
  desc: string;
  icon: typeof Download;
}> = [
  {
    key: 'single',
    title: '单文件原件',
    desc: '原始字节流下载（支持 Range 断点续传）',
    icon: FileCode2,
  },
  {
    key: 'with_dependencies',
    title: '带依赖包 (ZIP)',
    desc: '主文件与引用贴图，保留相对路径',
    icon: FileArchive,
  },
  {
    key: 'full_project',
    title: '完整工程包 (ZIP)',
    desc: '该提交全部归档文件与校验清单',
    icon: FolderKanban,
  },
  {
    key: 'compare_ab',
    title: '版本对比 A/B 双目录',
    desc: '独立双目录封装，允许同名文件同时打开',
    icon: GitCompareArrows,
  },
  {
    key: 'release_package',
    title: '发布包 (ZIP)',
    desc: '干净配布包（PMX + 贴图 + 说明）',
    icon: PackageCheck,
  },
];

function triggerAnchorDownload(url: string, fileName?: string) {
  const a = document.createElement('a');
  a.href = url;
  if (fileName) a.download = fileName;
  a.rel = 'noopener';
  document.body.appendChild(a);
  a.click();
  document.body.removeChild(a);
}

export function DownloadModal({
  open,
  mediaCategory,
  onClose,
  assetId,
  assetName,
  commit,
  allCommits,
  manifestFiles,
  manifestLoading,
  onRequestPlan,
  onExecuteDownload,
  onTriggerBrowserDownload = triggerAnchorDownload,
}: DownloadModalProps) {
  const [scope, setScope] = useState<DownloadScope>('with_dependencies');
  const [selectedFileIds, setSelectedFileIds] = useState<string[]>([]);
  const [compareWithId, setCompareWithId] = useState<string>('');
  const [includeManifest, setIncludeManifest] = useState(true);

  const [plan, setPlan] = useState<DownloadPlanResponse | null>(null);
  const [planning, setPlanning] = useState(false);
  const [planError, setPlanError] = useState<string | null>(null);

  const [executing, setExecuting] = useState(false);
  const [downloadResult, setDownloadResult] = useState<ExecuteDownloadResponse | null>(null);

  const otherCommits = useMemo(
    () => allCommits.filter((c) => c.id !== commit?.id),
    [allCommits, commit?.id],
  );

  // Initialize defaults when opening
  useEffect(() => {
    if (!open || !commit) return;
    setScope(mediaCategory ? (mediaCategory.startsWith('single_') ? 'single' : 'full_project') : 'with_dependencies');
    setSelectedFileIds([]);
    setIncludeManifest(true);
    setPlan(null);
    setPlanError(null);
    setDownloadResult(null);
    setCompareWithId(otherCommits[0]?.id ?? '');
  }, [open, commit?.id, mediaCategory]);

  // Select primary file automatically when manifest loads
  useEffect(() => {
    if (!open || manifestFiles.length === 0) return;
    setSelectedFileIds((prev) => {
      if (prev.length > 0 && prev.every((id) => manifestFiles.some((f) => f.fileId === id))) {
        return prev;
      }
      if (mediaCategory === 'single_vmd' || mediaCategory === 'single_wav') {
        const extension = mediaCategory === 'single_vmd' ? /\.vmd$/i : /\.wav$/i;
        const first = manifestFiles.find(f => extension.test(f.relPath));
        return first ? [first.fileId] : [];
      }
      const primary = manifestFiles.find((f) => f.isPrimary) ?? manifestFiles[0];
      return primary ? [primary.fileId] : [];
    });
  }, [open, manifestFiles, mediaCategory]);

  const refreshPlan = useCallback(async () => {
    if (!open || !commit) return;
    if (scope === 'single' && selectedFileIds.length === 0) {
      setPlan(null);
      return;
    }
    if (scope === 'compare_ab' && !compareWithId) {
      setPlan(null);
      setPlanError('至少需要 2 个版本才能生成 A/B 对比双目录包');
      return;
    }

    setPlanning(true);
    setPlanError(null);
    setDownloadResult(null);
    try {
      const req: DownloadPlanRequest = {
        items: [
          {
            assetId,
            commitId: commit.id,
            ...(scope === 'single' ? { fileIds: selectedFileIds } : {}),
          },
        ],
        scope,
        ...(scope === 'compare_ab' ? { compareWithCommitId: compareWithId } : {}),
        format: scope === 'single' && selectedFileIds.length === 1 ? 'raw' : 'zip',
        includeManifest,
      };
      const res = await onRequestPlan(req);
      setPlan(res);
    } catch (err) {
      setPlan(null);
      setPlanError(err instanceof Error ? err.message : String(err));
    } finally {
      setPlanning(false);
    }
  }, [
    open,
    commit,
    assetId,
    scope,
    selectedFileIds,
    compareWithId,
    includeManifest,
    onRequestPlan,
  ]);

  useEffect(() => {
    if (!open || !commit) return;
    void refreshPlan();
  }, [refreshPlan, open, commit]);

  const hasCollisions = (plan?.collisions.length ?? 0) > 0;
  const hasMissingDeps = (plan?.missingDependencies.length ?? 0) > 0;

  const handleConfirmDownload = async () => {
    if (!commit || !plan || hasCollisions) return;

    // Single raw file direct Range-capable download
    if (scope === 'single' && selectedFileIds.length === 1 && plan.format === 'raw') {
      const file = manifestFiles.find((f) => f.fileId === selectedFileIds[0]);
      const url = buildCommitFileDownloadUrl(commit.id, selectedFileIds[0]);
      onTriggerBrowserDownload(url, file?.relPath.split('/').pop());
      setDownloadResult({
        downloadId: selectedFileIds[0],
        status: 'ready',
        fileName: file?.relPath.split('/').pop() ?? 'file',
        totalBytes: file?.rawSize ?? plan.totalBytes,
        blake3Hash: file?.blake3Hash ?? null,
        downloadUrl: url,
      });
      return;
    }

    setExecuting(true);
    setPlanError(null);
    try {
      const res = await onExecuteDownload(plan.planId);
      setDownloadResult(res);
      onTriggerBrowserDownload(res.downloadUrl, res.fileName);
    } catch (err) {
      setPlanError(err instanceof Error ? err.message : String(err));
    } finally {
      setExecuting(false);
    }
  };

  const toggleSingleFile = (fileId: string) => {
    setSelectedFileIds((prev) =>
      prev.includes(fileId)
        ? prev.length > 1
          ? prev.filter((id) => id !== fileId)
          : prev
        : [...prev, fileId],
    );
  };

  return (
    <ModalShell
      open={open && Boolean(commit)}
      onClose={onClose}
      title={`下载历史版本 ${commit?.versionLabel ?? ''}`}
      subtitle={`${assetName} · 离线安全下载（仅输出独立副本，不改动工作区或分支头）`}
      icon={
        <div className="w-8 h-8 rounded-lg bg-emerald-500/15 border border-emerald-500/35 flex items-center justify-center">
          <Download className="w-4 h-4 text-emerald-400" />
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
            关闭
          </button>
          <button
            type="button"
            onClick={() => void handleConfirmDownload()}
            disabled={executing || planning || !plan || hasCollisions}
            className="h-8.5 px-4 rounded-lg bg-emerald-500 hover:bg-emerald-400 disabled:opacity-45 disabled:cursor-not-allowed text-[12.5px] font-semibold text-[#0E1318] flex items-center gap-1.5 transition cursor-pointer"
          >
            {executing && <Loader2 className="w-3.5 h-3.5 animate-spin" />}
            <Download className="w-3.5 h-3.5" />
            <span>
              {executing
                ? '正在打包并生成 ZIP64...'
                : hasCollisions
                  ? '存在路径冲突，无法打包'
                  : hasMissingDeps
                    ? '仍下载（含缺失依赖提示）'
                    : '确认下载副本'}
            </span>
          </button>
        </>
      }
    >
      <div className="space-y-4">
        {/* Scope Mode Cards */}
        <div className="grid grid-cols-2 sm:grid-cols-5 gap-2">
          {SCOPE_OPTIONS.map((opt) => {
            const Icon = opt.icon;
            const active = scope === opt.key;
            const disabled = opt.key === 'compare_ab' && otherCommits.length === 0;
            return (
              <button
                key={opt.key}
                type="button"
                disabled={disabled}
                onClick={() => setScope(opt.key)}
                className={`p-2.5 rounded-xl border text-left transition cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed ${
                  active
                    ? 'bg-[#192638] border-[#4F8CFF] text-white'
                    : 'bg-[#0F1218] border-[#242B39] text-[#9BA5B8] hover:border-[#364054]'
                }`}
              >
                <Icon
                  className={`w-4 h-4 mb-1.5 ${active ? 'text-[#5E9BFF]' : 'text-[#7C869B]'}`}
                />
                <div className="text-[11.5px] font-semibold leading-snug">{opt.title}</div>
                <div className="text-[10px] opacity-75 mt-0.5 leading-snug">{opt.desc}</div>
              </button>
            );
          })}
        </div>

        {/* Scope-specific Options */}
        {scope === 'single' && (
          <div className="rounded-xl bg-[#0F1218] border border-[#242B39] p-3 space-y-2">
            <div className="text-[11.5px] font-medium text-[#CBD3E1]">
              选择要下载的原件文件（单选为原字节直下，多选自动封装 ZIP）
            </div>
            {manifestLoading ? (
              <div className="py-4 flex items-center gap-2 text-[12px] text-[#8892A6]">
                <Loader2 className="w-4 h-4 animate-spin" />
                <span>正在读取版本清单...</span>
              </div>
            ) : (
              <div className="max-h-36 overflow-y-auto divide-y divide-[#1A1F29]">
                {manifestFiles.map((file) => {
                  const checked = selectedFileIds.includes(file.fileId);
                  const roleMeta = FILE_ROLE_META[file.role];
                  return (
                    <label
                      key={file.fileId}
                      className="py-1.5 px-2 flex items-center justify-between gap-2 hover:bg-[#151A24] cursor-pointer"
                    >
                      <span className="flex items-center gap-2 min-w-0">
                        <input
                          type="checkbox"
                          checked={checked}
                          onChange={() => toggleSingleFile(file.fileId)}
                          className="accent-[#4F8CFF] cursor-pointer"
                        />
                        <span
                          className={`px-1.5 py-0.2 rounded border text-[9.5px] font-mono-num font-semibold shrink-0 ${roleMeta.pillClass}`}
                        >
                          {roleMeta.code}
                        </span>
                        <span className="truncate font-mono-num text-[11.5px] text-[#DCE2EE]">
                          {file.relPath}
                        </span>
                        {file.isPrimary && (
                          <span className="px-1 py-0.2 rounded bg-[#4F8CFF]/15 text-[#8AB4FF] text-[9.5px]">
                            主文件
                          </span>
                        )}
                      </span>
                      <span className="font-mono-num text-[11px] text-[#7D879B] shrink-0">
                        {formatBytes(file.rawSize)}
                      </span>
                    </label>
                  );
                })}
              </div>
            )}
          </div>
        )}

        {scope === 'compare_ab' && otherCommits.length > 0 && (
          <div className="rounded-xl bg-[#0F1218] border border-[#242B39] p-3 flex items-center gap-3">
            <span className="text-[12px] text-[#B8C2D4] shrink-0">对比目标版本 B：</span>
            <select
              value={compareWithId}
              onChange={(e) => setCompareWithId(e.target.value)}
              className="flex-1 h-8 px-2.5 rounded-lg bg-[#161B24] border border-[#2C3446] text-[12px] text-white focus:outline-none focus:border-[#4F8CFF]"
            >
              {otherCommits.map((c) => (
                <option key={c.id} value={c.id} className="bg-[#161B24]">
                  {c.versionLabel} ({c.branchName}) — {c.message.slice(0, 32)}
                </option>
              ))}
            </select>
          </div>
        )}

        {scope !== 'single' && (
          <label className="flex items-center justify-between px-3 py-2 rounded-lg bg-[#10141C] border border-[#232A38] cursor-pointer">
            <span className="text-[12px] text-[#CBD3E1]">
              在 ZIP 压缩包内附带 <code className="font-mono-num text-[#8AB4FF]">manifest.json</code> 校验清单
            </span>
            <input
              type="checkbox"
              checked={includeManifest}
              onChange={(e) => setIncludeManifest(e.target.checked)}
              className="accent-[#4F8CFF] cursor-pointer"
            />
          </label>
        )}

        {/* Plan Error */}
        {planError && (
          <div className="p-3 rounded-xl bg-rose-500/12 border border-rose-500/35 text-[12px] text-rose-200 flex items-start gap-2">
            <ShieldAlert className="w-4 h-4 text-rose-400 shrink-0 mt-0.5" />
            <span>{planError}</span>
          </div>
        )}

        {/* Frozen Download Plan Preview */}
        {planning ? (
          <div className="py-10 flex flex-col items-center justify-center gap-2 text-[#8892A6]">
            <Loader2 className="w-5 h-5 animate-spin text-emerald-400" />
            <span className="text-[12px]">正在校验归档完整性、依赖与路径碰撞...</span>
          </div>
        ) : (
          plan && (
            <div className="space-y-3" data-testid="download-plan-preview">
              {/* Collisions Blocker */}
              {hasCollisions && (
                <div
                  data-testid="download-collisions-alert"
                  className="p-3 rounded-xl bg-rose-500/12 border border-rose-500/40 space-y-1.5"
                >
                  <div className="text-[12px] font-semibold text-rose-200 flex items-center gap-1.5">
                    <ShieldAlert className="w-4 h-4 text-rose-400" />
                    <span>检测到路径碰撞 ({plan.collisions.length}) — 已阻止打包</span>
                  </div>
                  <ul className="text-[11.5px] font-mono-num text-rose-200/90 list-disc pl-5 space-y-0.5">
                    {plan.collisions.map((c) => (
                      <li key={c}>{c}</li>
                    ))}
                  </ul>
                </div>
              )}

              {/* Missing Dependencies Warning */}
              {hasMissingDeps && (
                <div
                  data-testid="download-missing-deps-alert"
                  className="p-3 rounded-xl bg-amber-500/12 border border-amber-500/40 space-y-1.5"
                >
                  <div className="text-[12px] font-semibold text-amber-200 flex items-center gap-1.5">
                    <AlertTriangle className="w-4 h-4 text-amber-400" />
                    <span>
                      存在 {plan.missingDependencies.length} 项缺失依赖（非完整可用包，仍可下载原件）
                    </span>
                  </div>
                  <ul className="text-[11.5px] font-mono-num text-amber-100/90 list-disc pl-5 space-y-0.5 max-h-24 overflow-y-auto">
                    {plan.missingDependencies.map((d) => (
                      <li key={d}>{d}</li>
                    ))}
                  </ul>
                </div>
              )}

              {/* Warnings */}
              {plan.warnings.length > 0 && (
                <div className="p-2.5 rounded-lg bg-[#171D28] border border-[#2B3548] text-[11.5px] text-[#AEBBD1]">
                  {plan.warnings.join('；')}
                </div>
              )}

              {/* Summary Strip + File List */}
              <div className="rounded-xl bg-[#0E1117] border border-[#242B39] overflow-hidden">
                <div className="px-3.5 py-2 bg-[#151A23] border-b border-[#222937] flex flex-wrap items-center justify-between gap-2 text-[11.5px]">
                  <span className="font-medium text-[#E5EBF7]">
                    计划预览：共 <strong className="font-mono-num">{plan.totalFiles}</strong> 个文件 ·{' '}
                    <strong className="font-mono-num">{formatBytes(plan.totalBytes)}</strong>
                  </span>
                  <span className="font-mono-num text-[10.5px] text-[#7E899E]">
                    格式：{plan.format === 'raw' ? '单文件原件 (Range 206)' : '不可变 ZIP64 (UTF-8)'}
                  </span>
                </div>
                <div className="max-h-44 overflow-y-auto divide-y divide-[#1A1F29]">
                  {plan.entries.map((entry, idx) => {
                    const meta = FILE_ROLE_META[entry.role] ?? FILE_ROLE_META.other;
                    return (
                      <div
                        key={`${entry.archivePath}-${idx}`}
                        className="px-3 py-1.5 flex items-center justify-between gap-2 text-[11.5px]"
                      >
                        <div className="flex items-center gap-2 min-w-0">
                          <span
                            className={`px-1.5 py-0.2 rounded border text-[9.5px] font-mono-num font-semibold shrink-0 ${meta.pillClass}`}
                          >
                            {meta.code}
                          </span>
                          <span
                            className="truncate font-mono-num text-[#CBD3E1]"
                            title={entry.archivePath}
                          >
                            {entry.archivePath}
                          </span>
                        </div>
                        <span className="font-mono-num text-[11px] text-[#7A8499] shrink-0">
                          {formatBytes(entry.rawSize)}
                        </span>
                      </div>
                    );
                  })}
                </div>
              </div>
            </div>
          )
        )}

        {/* Download Ready Banner */}
        {downloadResult && (
          <div
            data-testid="download-ready-banner"
            className="p-3 rounded-xl bg-emerald-500/12 border border-emerald-500/35 flex items-center justify-between gap-3"
          >
            <div className="flex items-start gap-2 min-w-0">
              <CheckCircle2 className="w-4 h-4 text-emerald-400 shrink-0 mt-0.5" />
              <div className="min-w-0">
                <div className="text-[12.5px] font-semibold text-emerald-200 truncate">
                  已触发下载：{downloadResult.fileName}
                </div>
                <div className="text-[11px] font-mono-num text-emerald-100/80">
                  {formatBytes(downloadResult.totalBytes)}
                  {downloadResult.blake3Hash
                    ? ` · BLAKE3 ${shortHash(downloadResult.blake3Hash, 12)}`
                    : ''}
                </div>
              </div>
            </div>
            <button
              type="button"
              onClick={() =>
                onTriggerBrowserDownload(downloadResult.downloadUrl, downloadResult.fileName)
              }
              className="shrink-0 h-7 px-2.5 rounded-lg bg-emerald-500/20 hover:bg-emerald-500/30 text-emerald-200 text-[11.5px] cursor-pointer"
            >
              重新下载
            </button>
          </div>
        )}
      </div>
    </ModalShell>
  );
}
