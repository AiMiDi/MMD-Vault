import { useCallback, useEffect, useRef, useState } from 'react';
import {
  AlertTriangle,
  ArrowUpCircle,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  ExternalLink,
  HardDrive,
  Loader2,
  RefreshCw,
  RotateCcw,
  ShieldCheck,
  Sparkles,
} from 'lucide-react';
import { collabApi } from '../../api/collabApi';
import type {
  DesktopUpdateCheckResult,
  DesktopUpdateProgress,
  DesktopUpdateSourcePreference,
  DesktopUpdateStage,
} from '../../types/collab';
import { formatBytes } from '../../utils/format';
import { ModalShell } from './ModalShell';

interface DesktopUpdateModalProps {
  open: boolean;
  onClose: () => void;
  initialInfo?: DesktopUpdateCheckResult | null;
  onUpdateInfo?: (info: DesktopUpdateCheckResult) => void;
  onNotify?: (kind: 'success' | 'error' | 'info', title: string, detail?: string) => void;
}

const ACTIVE_STAGES = new Set<DesktopUpdateStage>([
  'checking',
  'downloading',
  'verifying',
  'extracting',
  'installing',
  'restarting',
]);

const STAGE_LABELS: Record<DesktopUpdateStage, string> = {
  idle: '等待操作',
  checking: '正在检查更新',
  downloading: '正在下载安装包',
  verifying: '正在校验 SHA-256',
  extracting: '正在解压便携包',
  installing: '正在启动原地替换',
  restarting: '升级程序已接管，即将自动关闭并重启…',
  error: '升级失败',
};

const SOURCE_OPTIONS: Array<{ key: DesktopUpdateSourcePreference; label: string }> = [
  { key: 'auto', label: '自动（优先 NAS 镜像，回退 GitHub）' },
  { key: 'github', label: 'GitHub Releases' },
  { key: 'nas', label: '仅 NAS 本地镜像' },
];

function installModeMeta(mode: string): { label: string; cls: string } {
  switch (mode) {
    case 'installed_nsis':
      return {
        label: 'NSIS 安装版',
        cls: 'bg-sky-500/15 border-sky-400/40 text-sky-200',
      };
    case 'portable':
      return {
        label: '便携版',
        cls: 'bg-emerald-500/15 border-emerald-400/40 text-emerald-200',
      };
    case 'installed_system':
      return {
        label: '系统安装版',
        cls: 'bg-indigo-500/15 border-indigo-400/40 text-indigo-200',
      };
    case 'dev':
      return {
        label: '开发调试版',
        cls: 'bg-amber-500/15 border-amber-400/40 text-amber-200',
      };
    default:
      return {
        label: mode || '未知模式',
        cls: 'bg-slate-500/15 border-slate-400/35 text-slate-200',
      };
  }
}

function formatPublishedAt(raw?: string | null): string {
  if (!raw) return '—';
  const d = new Date(raw);
  if (Number.isNaN(d.getTime())) return raw;
  return d.toLocaleString('zh-CN', { hour12: false });
}

export function DesktopUpdateModal({
  open,
  onClose,
  initialInfo = null,
  onUpdateInfo,
  onNotify,
}: DesktopUpdateModalProps) {
  const [preferSource, setPreferSource] = useState<DesktopUpdateSourcePreference>('auto');
  const [checking, setChecking] = useState(false);
  const [checkError, setCheckError] = useState<string | null>(null);
  const [info, setInfo] = useState<DesktopUpdateCheckResult | null>(initialInfo);
  const [progress, setProgress] = useState<DesktopUpdateProgress | null>(null);
  const [starting, setStarting] = useState(false);
  const [notesExpanded, setNotesExpanded] = useState(false);

  const pollTimerRef = useRef<number | null>(null);
  const onUpdateInfoRef = useRef(onUpdateInfo);
  onUpdateInfoRef.current = onUpdateInfo;
  const onNotifyRef = useRef(onNotify);
  onNotifyRef.current = onNotify;
  const prevOpenRef = useRef(false);

  const stopPolling = useCallback(() => {
    if (pollTimerRef.current !== null) {
      window.clearInterval(pollTimerRef.current);
      pollTimerRef.current = null;
    }
  }, []);

  const pollStatusOnce = useCallback(async () => {
    try {
      const next = await collabApi.getDesktopUpdateStatus();
      setProgress(next);
      if (!ACTIVE_STAGES.has(next.stage)) {
        stopPolling();
        if (next.stage === 'error' && next.error) {
          onNotifyRef.current?.('error', '桌面端原地升级失败', next.error);
        }
      }
    } catch {
      // Stop polling if IPC becomes unavailable (e.g. app closing for restart)
      stopPolling();
    }
  }, [stopPolling]);

  const startPolling = useCallback(() => {
    if (pollTimerRef.current !== null) return;
    pollTimerRef.current = window.setInterval(() => {
      void pollStatusOnce();
    }, 350);
  }, [pollStatusOnce]);

  const runCheck = useCallback(
    async (source: DesktopUpdateSourcePreference) => {
      setChecking(true);
      setCheckError(null);
      try {
        const res = await collabApi.checkDesktopUpdate(source);
        setInfo(res);
        onUpdateInfoRef.current?.(res);
        if (res.error) {
          setCheckError(res.error);
        }
      } catch (err) {
        setCheckError(err instanceof Error ? err.message : String(err));
      } finally {
        setChecking(false);
      }
    },
    [],
  );

  useEffect(() => {
    const justOpened = open && !prevOpenRef.current;
    prevOpenRef.current = open;
    if (!open) {
      stopPolling();
      return;
    }
    if (justOpened) {
      if (initialInfo) {
        setInfo(initialInfo);
      }
      setNotesExpanded(false);
      setCheckError(null);
      void runCheck(preferSource);
      void collabApi
        .getDesktopUpdateStatus()
        .then((st) => {
          setProgress(st);
          if (ACTIVE_STAGES.has(st.stage)) {
            startPolling();
          }
        })
        .catch(() => undefined);
    }
    return () => {
      stopPolling();
    };
  }, [open]); // eslint-disable-line react-hooks/exhaustive-deps

  const handleSourceChange = (next: DesktopUpdateSourcePreference) => {
    setPreferSource(next);
    void runCheck(next);
  };

  const handleStartUpgrade = async (allowSameVersionReinstall = false) => {
    if (starting) return;
    setStarting(true);
    setCheckError(null);
    try {
      const next = await collabApi.startDesktopSelfUpdate({
        preferSource,
        allowSameVersionReinstall,
      });
      setProgress(next);
      if (ACTIVE_STAGES.has(next.stage)) {
        startPolling();
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setCheckError(msg);
      onNotifyRef.current?.('error', '无法启动原地升级', msg);
    } finally {
      setStarting(false);
    }
  };

  const isUpdating = Boolean(progress && ACTIVE_STAGES.has(progress.stage));
  const isBusy = checking || starting || isUpdating;
  const modeMeta = installModeMeta(info?.installMode ?? '');
  const selectedAsset = info?.selectedAsset ?? null;
  const hasRemoteCheckFailure = Boolean(
    info?.error?.trim() && !selectedAsset && !info.latestCommit && !info.latestVersion,
  );
  const pct =
    progress?.percent != null
      ? Math.max(0, Math.min(100, progress.percent))
      : progress?.totalBytes && progress.totalBytes > 0
        ? Math.max(0, Math.min(100, (progress.downloadedBytes / progress.totalBytes) * 100))
        : null;
  const releasePageUrl =
    info?.releasePageUrl || 'https://github.com/AiMiDi/MMD-Vault/releases/tag/desktop-latest';

  return (
    <ModalShell
      open={open}
      onClose={() => {
        if (!isUpdating) onClose();
      }}
      title="桌面客户端原地升级"
      subtitle="自动校验 SHA-256 并平滑替换当前 Windows 客户端（NSIS 安装版 / 便携版）"
      icon={
        <div className="w-8 h-8 rounded-lg bg-emerald-500/15 border border-emerald-400/35 flex items-center justify-center">
          <ArrowUpCircle className="w-4 h-4 text-emerald-300" />
        </div>
      }
      maxWidthClass="max-w-xl"
      footer={
        <div className="w-full flex flex-wrap items-center justify-between gap-2">
          <a
            href={releasePageUrl}
            target="_blank"
            rel="noopener noreferrer"
            data-testid="desktop-update-manual-link"
            className="text-[11.5px] text-[#8FB7FF] hover:text-white inline-flex items-center gap-1 transition"
          >
            <ExternalLink className="w-3.5 h-3.5" />
            <span>前往 GitHub Releases 手动下载</span>
          </a>

          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              data-testid="desktop-update-recheck-btn"
              disabled={isBusy}
              onClick={() => void runCheck(preferSource)}
              className="h-8.5 px-3 rounded-lg bg-[#1D222E] hover:bg-[#252C3B] disabled:opacity-45 text-[12px] text-[#CBD3E1] inline-flex items-center gap-1.5 transition cursor-pointer"
            >
              <RefreshCw className={`w-3.5 h-3.5 ${checking ? 'animate-spin' : ''}`} />
              <span>重新检查</span>
            </button>

            {info?.canSelfUpdate && !info.updateAvailable && selectedAsset && (
              <button
                type="button"
                data-testid="desktop-update-reinstall-btn"
                disabled={isBusy}
                onClick={() => void handleStartUpgrade(true)}
                className="h-8.5 px-3 rounded-lg bg-[#1B2538] hover:bg-[#24324D] disabled:opacity-45 border border-[#32466B] text-[12px] font-medium text-[#B7D0FF] inline-flex items-center gap-1.5 transition cursor-pointer"
              >
                <RotateCcw className="w-3.5 h-3.5" />
                <span>强制原地重装</span>
              </button>
            )}

            <button
              type="button"
              data-testid="desktop-update-start-btn"
              disabled={!info?.canSelfUpdate || !info.updateAvailable || !selectedAsset || isBusy}
              onClick={() => void handleStartUpgrade(false)}
              className="h-8.5 px-4 rounded-lg bg-emerald-600 hover:bg-emerald-500 disabled:opacity-45 disabled:cursor-not-allowed text-[12.5px] font-semibold text-white inline-flex items-center gap-1.5 transition cursor-pointer"
            >
              {starting || isUpdating ? (
                <Loader2 className="w-3.5 h-3.5 animate-spin" />
              ) : (
                <ArrowUpCircle className="w-3.5 h-3.5" />
              )}
              <span>立即原地升级并重启</span>
            </button>
          </div>
        </div>
      }
    >
      <div className="space-y-4">
        {/* Current Client Status Card */}
        <div
          data-testid="desktop-update-current-card"
          className="rounded-xl bg-[#0F131A] border border-[#252D3D] p-3.5 space-y-2"
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2 text-[12.5px] font-semibold text-[#EFF3FA]">
              <HardDrive className="w-4 h-4 text-[#5E9BFF]" />
              <span>当前客户端状态</span>
            </div>
            {info && (
              <span
                data-testid="desktop-update-install-mode-badge"
                className={`px-2 py-0.5 rounded-full border text-[10.5px] font-medium ${modeMeta.cls}`}
              >
                {modeMeta.label}
              </span>
            )}
          </div>

          {info ? (
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2 text-[11.5px]">
              <div className="space-y-0.5">
                <div className="text-[#7E899E]">版本 / 构建提交</div>
                <div className="font-mono-num text-[#E6ECF7]">
                  v{info.currentVersion}{' '}
                  <span className="text-[#8AB4FF]">({info.currentCommit || 'unknown'})</span>
                </div>
              </div>
              <div className="space-y-0.5">
                <div className="text-[#7E899E]">构建时间</div>
                <div className="font-mono-num text-[#C5CEDE]">
                  {formatPublishedAt(info.currentBuildTime)}
                </div>
              </div>
              <div className="sm:col-span-2 space-y-0.5 min-w-0">
                <div className="text-[#7E899E]">当前可执行文件</div>
                <div
                  title={info.exePath}
                  className="font-mono-num text-[11px] text-[#9EAAC2] truncate"
                >
                  {info.exePath}
                </div>
              </div>
            </div>
          ) : (
            <div className="text-[12px] text-[#8E99AD] flex items-center gap-2 py-1">
              <Loader2 className="w-3.5 h-3.5 animate-spin text-[#5E9BFF]" />
              <span>正在读取当前客户端版本信息…</span>
            </div>
          )}
        </div>

        {/* Update Source Selector */}
        <label className="block space-y-1.5">
          <span className="text-[11.5px] font-medium text-[#C5CEDE]">更新来源</span>
          <select
            data-testid="desktop-update-source-select"
            value={preferSource}
            disabled={isBusy}
            onChange={(e) => handleSourceChange(e.target.value as DesktopUpdateSourcePreference)}
            className="w-full h-9 px-3 rounded-lg bg-[#0F1218] border border-[#2A3140] text-[12.5px] text-white disabled:opacity-50 focus:outline-none focus:border-[#4F8CFF]"
          >
            {SOURCE_OPTIONS.map((opt) => (
              <option key={opt.key} value={opt.key}>
                {opt.label}
              </option>
            ))}
          </select>
        </label>

        {/* Cannot Self-Update Warning */}
        {info && !info.canSelfUpdate && (
          <div
            data-testid="desktop-update-cannot-update"
            className="rounded-xl bg-amber-500/12 border border-amber-400/40 px-3.5 py-2.5 text-[12px] text-amber-100 flex items-start gap-2"
          >
            <AlertTriangle className="w-4 h-4 text-amber-300 shrink-0 mt-0.5" />
            <span>
              {info.cannotUpdateReason || '当前安装形态不支持自动原地升级，请通过手动下载更新。'}
            </span>
          </div>
        )}

        {/* Check Error */}
        {checkError && (
          <div
            data-testid="desktop-update-error"
            className="rounded-xl bg-rose-500/12 border border-rose-400/35 px-3.5 py-2.5 text-[12px] text-rose-200 flex items-start gap-2"
          >
            <AlertTriangle className="w-4 h-4 text-rose-300 shrink-0 mt-0.5" />
            <span>{checkError}</span>
          </div>
        )}

        {/* Latest Release Card */}
        {info && (
          <div
            data-testid="desktop-update-latest-card"
            className={`rounded-xl border p-3.5 space-y-2.5 ${
              hasRemoteCheckFailure
                ? 'bg-rose-500/8 border-rose-400/35'
                : 'bg-[#0F131A] border-[#253147]'
            }`}
          >
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div
                className={`flex items-center gap-2 text-[12.5px] font-semibold ${
                  hasRemoteCheckFailure ? 'text-rose-100' : 'text-[#EFF3FA]'
                }`}
              >
                {hasRemoteCheckFailure ? (
                  <AlertTriangle className="w-4 h-4 text-amber-300 shrink-0" />
                ) : info.updateAvailable ? (
                  <Sparkles className="w-4 h-4 text-emerald-300" />
                ) : (
                  <CheckCircle2 className="w-4 h-4 text-[#5E9BFF]" />
                )}
                <span data-testid="desktop-update-status-label">
                  {hasRemoteCheckFailure
                    ? '检查更新失败（无法获取远端版本）'
                    : info.updateAvailable
                      ? '发现可用新版本'
                      : '当前已是最新版本'}
                </span>
              </div>
              <div className="flex items-center gap-1.5">
                {info.latestTag && (
                  <span className="px-2 py-0.5 rounded bg-[#1A2438] border border-[#2F4368] font-mono-num text-[10.5px] text-[#AFCBFF]">
                    {info.latestTag}
                  </span>
                )}
                {selectedAsset && (
                  <span
                    data-testid="desktop-update-asset-source-badge"
                    className={`px-2 py-0.5 rounded border text-[10.5px] font-medium ${
                      selectedAsset.source === 'nas'
                        ? 'bg-emerald-500/15 border-emerald-400/40 text-emerald-200'
                        : 'bg-sky-500/15 border-sky-400/40 text-sky-200'
                    }`}
                  >
                    {selectedAsset.source === 'nas' ? 'NAS 缓存' : 'GitHub'}
                  </span>
                )}
              </div>
            </div>

            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2 text-[11.5px]">
              <div className="space-y-0.5">
                <div className="text-[#7E899E]">目标版本 / 提交</div>
                <div className="font-mono-num text-[#E6ECF7]">
                  {info.latestVersion ? `v${info.latestVersion}` : '—'}{' '}
                  {info.latestCommit && (
                    <span className="text-emerald-300">({info.latestCommit})</span>
                  )}
                </div>
              </div>
              <div className="space-y-0.5">
                <div className="text-[#7E899E]">发布时间</div>
                <div className="font-mono-num text-[#C5CEDE]">
                  {formatPublishedAt(info.publishedAt)}
                </div>
              </div>
            </div>

            {selectedAsset ? (
              <div className="rounded-lg bg-[#141A26] border border-[#243045] px-3 py-2 space-y-1">
                <div className="flex flex-wrap items-center justify-between gap-2 text-[11.5px]">
                  <span className="font-mono-num text-[#DCE6F8] truncate">
                    {selectedAsset.name}
                  </span>
                  <span className="font-mono-num text-[#98A7C2] shrink-0">
                    {formatBytes(selectedAsset.sizeBytes)}
                  </span>
                </div>
                <div className="flex items-start gap-1.5 text-[11px]">
                  {selectedAsset.sha256 ? (
                    <>
                      <ShieldCheck className="w-3.5 h-3.5 text-emerald-400 shrink-0 mt-0.5" />
                      <span className="text-emerald-200/90 break-all">
                        已匹配 {info.checksumVerifiedSource || 'SHA256SUMS / release-meta.json'}：
                        <code className="font-mono-num ml-1 text-emerald-100">
                          {selectedAsset.sha256.slice(0, 16)}…
                        </code>
                      </span>
                    </>
                  ) : (
                    <>
                      <AlertTriangle className="w-3.5 h-3.5 text-amber-300 shrink-0 mt-0.5" />
                      <span className="text-amber-200/90">
                        未找到 SHA-256 校验值，出于安全策略将阻止自动原地升级。
                      </span>
                    </>
                  )}
                </div>
              </div>
            ) : hasRemoteCheckFailure ? (
              <div
                data-testid="desktop-update-failure-hint"
                className="text-[11.5px] text-amber-200/90"
              >
                请稍后重试，或点击左下角「前往 GitHub Releases 手动下载」。
              </div>
            ) : (
              <div className="text-[11.5px] text-[#8E99AD]">
                当前更新源未匹配到适用于 {modeMeta.label} 的安装/升级包。
              </div>
            )}

            {info.releaseNotes && (
              <div className="space-y-1">
                <button
                  type="button"
                  onClick={() => setNotesExpanded((v) => !v)}
                  className="text-[11.5px] text-[#9EB7E5] hover:text-white inline-flex items-center gap-1 cursor-pointer"
                >
                  {notesExpanded ? (
                    <ChevronDown className="w-3.5 h-3.5" />
                  ) : (
                    <ChevronRight className="w-3.5 h-3.5" />
                  )}
                  <span>查看更新说明</span>
                </button>
                {notesExpanded && (
                  <pre className="max-h-40 overflow-y-auto p-2.5 rounded-lg bg-[#0B0E14] border border-[#222938] text-[11px] text-[#C5D0E4] whitespace-pre-wrap leading-relaxed font-sans">
                    {info.releaseNotes}
                  </pre>
                )}
              </div>
            )}
          </div>
        )}

        {/* Live Progress Panel */}
        {progress && progress.stage !== 'idle' && (
          <div
            data-testid="desktop-update-progress-panel"
            className={`rounded-xl border p-3.5 space-y-2 ${
              progress.stage === 'error'
                ? 'bg-rose-500/12 border-rose-400/40 text-rose-100'
                : progress.stage === 'restarting'
                  ? 'bg-emerald-500/15 border-emerald-400/45 text-emerald-100'
                  : 'bg-[#111927] border-[#2C426B] text-[#DCE9FF]'
            }`}
          >
            <div className="flex items-center justify-between gap-2 text-[12px] font-medium">
              <div className="flex items-center gap-2 min-w-0">
                {progress.stage === 'error' ? (
                  <AlertTriangle className="w-4 h-4 text-rose-300 shrink-0" />
                ) : progress.stage === 'restarting' ? (
                  <CheckCircle2 className="w-4 h-4 text-emerald-300 shrink-0" />
                ) : (
                  <Loader2 className="w-4 h-4 text-[#6EA8FF] animate-spin shrink-0" />
                )}
                <span data-testid="desktop-update-stage-label" className="truncate">
                  {STAGE_LABELS[progress.stage] || progress.stage}
                </span>
              </div>
              {pct !== null && progress.stage === 'downloading' && (
                <span className="font-mono-num text-[11.5px] shrink-0">{pct.toFixed(0)}%</span>
              )}
            </div>

            {progress.message && (
              <div className="text-[11px] opacity-85 break-words">{progress.message}</div>
            )}

            {progress.stage === 'downloading' && (
              <div className="space-y-1">
                <div className="h-2 rounded-full bg-[#0B0F17] overflow-hidden">
                  <div
                    className="h-full bg-[#4F8CFF] transition-all duration-150"
                    style={{ width: `${pct ?? 0}%` }}
                  />
                </div>
                <div className="text-[10.5px] font-mono-num text-[#9DB7E5] flex items-center justify-between">
                  <span>{formatBytes(progress.downloadedBytes)}</span>
                  <span>
                    {progress.totalBytes ? formatBytes(progress.totalBytes) : '计算总大小…'}
                  </span>
                </div>
              </div>
            )}
          </div>
        )}
      </div>
    </ModalShell>
  );
}
