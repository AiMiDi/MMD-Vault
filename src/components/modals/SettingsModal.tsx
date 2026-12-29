import { useEffect, useRef, useState } from 'react';
import {
  AlertTriangle,
  ArrowUpCircle,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Cloud,
  Database,
  Eye,
  EyeOff,
  Gauge,
  HardDrive,
  Link2,
  Loader2,
  PlugZap,
  RefreshCw,
  Server,
  Settings,
  ShieldAlert,
  ShieldCheck,
  WifiOff,
} from 'lucide-react';
import { collabApi, runBrowserDirectSpeedtest } from '../../api/collabApi';
import { isTauriRuntime } from '../../api/vaultApi';
import type { MirrorUploadMode, NasSpeedtestResult } from '../../types/collab';
import type {
  AppSettings,
  NasTestResponse,
  VaultStats,
  VaultVerifyResponse,
} from '../../types/models';
import { formatBytes, formatDedupPercent } from '../../utils/format';
import { parseRemoteConnectInput } from '../../utils/remoteConnect';
import { NasSpeedtestResultCard } from '../NasSpeedtestResultCard';
import { ModalShell } from './ModalShell';

interface SettingsModalProps {
  open: boolean;
  onClose: () => void;
  settings: AppSettings;
  stats: VaultStats;
  saving: boolean;
  verifying: boolean;
  verifyResult: VaultVerifyResponse | null;
  testingNas: boolean;
  nasTestResult: NasTestResponse | null;
  offlineMode?: boolean;
  settingsLoaded?: boolean;
  loadingSettings?: boolean;
  loadError?: string | null;
  isNasServer?: boolean;
  onReconnect?: () => Promise<void> | void;
  onSave: (settings: AppSettings) => Promise<void>;
  onVerifyVault: () => Promise<void>;
  onTestNas: (
    remoteUrl: string,
    apiToken?: string,
    cfAccessClientId?: string,
    cfAccessClientSecret?: string,
  ) => Promise<void>;
  onApplyRecommendedUploadMode?: (mode: MirrorUploadMode) => Promise<void> | void;
  allowRemoteSaveWhenNasMode?: boolean;
  localRemoteConfigOverride?: {
    url: string;
    token: string;
    cfAccessClientId?: string;
    cfAccessClientSecret?: string;
  };
  onSaveRemoteDirect?: (remote: {
    remoteVaultUrl: string;
    remoteApiToken: string;
    cfAccessClientId: string;
    cfAccessClientSecret: string;
    vaultRoot?: string;
    workspaceRoot?: string;
  }) => Promise<void>;
  onSaveRemoteAndReconnect?: (remote: {
    remoteVaultUrl: string;
    remoteApiToken: string;
    cfAccessClientId: string;
    cfAccessClientSecret: string;
    vaultRoot?: string;
    workspaceRoot?: string;
  }) => Promise<void>;
  onOpenDesktopUpdate?: () => void;
  desktopUpdateAvailable?: boolean;
}

export function SettingsModal({
  open,
  onClose,
  settings,
  stats,
  saving,
  verifying,
  verifyResult,
  testingNas,
  nasTestResult,
  offlineMode = false,
  settingsLoaded = true,
  loadingSettings = false,
  loadError = null,
  isNasServer = false,
  onReconnect,
  onSave,
  onVerifyVault,
  onTestNas,
  onApplyRecommendedUploadMode,
  allowRemoteSaveWhenNasMode = false,
  localRemoteConfigOverride,
  onSaveRemoteDirect,
  onSaveRemoteAndReconnect,
  onOpenDesktopUpdate,
  desktopUpdateAvailable = false,
}: SettingsModalProps) {
  const [form, setForm] = useState<AppSettings>(settings);
  const [showToken, setShowToken] = useState(false);
  const [importInput, setImportInput] = useState('');
  const [importFeedback, setImportFeedback] = useState<{
    kind: 'success' | 'error';
    message: string;
  } | null>(null);
  const [cfExpanded, setCfExpanded] = useState(false);
  const [speedtesting, setSpeedtesting] = useState(false);
  const [speedtestResult, setSpeedtestResult] = useState<NasSpeedtestResult | null>(null);
  const [savingRemoteDirect, setSavingRemoteDirect] = useState(false);
  const [savingAndReconnecting, setSavingAndReconnecting] = useState(false);
  const prevOpenRef = useRef(false);
  const userEditedRef = useRef(false);
  const remoteEditedRef = useRef(false);
  const workspaceRootDirtyRef = useRef(false);
  const vaultRootDirtyRef = useRef(false);

  const cfClientId = form.extra?.cfAccessClientId ?? '';
  const cfClientSecret = form.extra?.cfAccessClientSecret ?? '';
  const hasCfAccess = Boolean(cfClientId.trim() || cfClientSecret.trim());
  const preferredUploadMode =
    (form.extra?.preferredUploadMode as MirrorUploadMode | undefined) ?? undefined;

  const isDesktopNasMode = isNasServer && allowRemoteSaveWhenNasMode;
  const isDesktopLocalMode = isTauriRuntime() && !isNasServer;
  const isDockerServerWeb = isNasServer && !allowRemoteSaveWhenNasMode;
  const showRemoteNasSection = !isNasServer || allowRemoteSaveWhenNasMode;
  const nasRemoteUnreachable =
    isDesktopNasMode &&
    (offlineMode || !settingsLoaded || Boolean(loadError));
  const localPathsEditable =
    !isDesktopNasMode &&
    (isDesktopLocalMode || (!offlineMode && settingsLoaded && !loadingSettings));

  const saveBlocked = nasRemoteUnreachable
    ? saving || savingRemoteDirect || savingAndReconnecting || !onSaveRemoteDirect
    : isDesktopLocalMode
      ? saving || loadingSettings
      : saving || offlineMode || !settingsLoaded || loadingSettings || Boolean(loadError);

  const buildInitialFormState = (): AppSettings => {
    const useOverride =
      allowRemoteSaveWhenNasMode &&
      Boolean(localRemoteConfigOverride) &&
      (isNasServer || !(settings.remoteVaultUrl ?? '').trim());
    const nextExtra = {
      ...(settings.extra ?? {}),
      ...(useOverride
        ? {
            cfAccessClientId: localRemoteConfigOverride?.cfAccessClientId ?? '',
            cfAccessClientSecret: localRemoteConfigOverride?.cfAccessClientSecret ?? '',
          }
        : {}),
    };
    return {
      ...settings,
      ...(useOverride
        ? {
            remoteVaultUrl: localRemoteConfigOverride?.url ?? '',
            remoteApiToken: localRemoteConfigOverride?.token ?? '',
          }
        : {}),
      extra: nextExtra,
    };
  };

  useEffect(() => {
    const justOpened = open && !prevOpenRef.current;
    prevOpenRef.current = open;
    if (!open) return;

    if (justOpened) {
      userEditedRef.current = false;
      remoteEditedRef.current = false;
      workspaceRootDirtyRef.current = false;
      vaultRootDirtyRef.current = false;
      setShowToken(false);
      setImportInput('');
      setImportFeedback(null);
      setSpeedtestResult(null);
    }

    if (justOpened || !userEditedRef.current) {
      const nextForm = buildInitialFormState();
      setForm(nextForm);
      if (justOpened) {
        const idVal = nextForm.extra?.cfAccessClientId ?? '';
        const secVal = nextForm.extra?.cfAccessClientSecret ?? '';
        setCfExpanded(Boolean(idVal.trim() || secVal.trim()));
      }
    }
  }, [open, settings, settingsLoaded, allowRemoteSaveWhenNasMode, isNasServer, localRemoteConfigOverride]); // eslint-disable-line react-hooks/exhaustive-deps

  const handleImportConnectCode = () => {
    const parsed = parseRemoteConnectInput(importInput);
    if (!parsed.ok) {
      setImportFeedback({ kind: 'error', message: parsed.error });
      return;
    }
    const { url, token, cfAccessClientId, cfAccessClientSecret } = parsed.profile;
    userEditedRef.current = true;
    remoteEditedRef.current = true;
    setForm((prev) => ({
      ...prev,
      remoteVaultUrl: url,
      ...(token !== undefined ? { remoteApiToken: token } : {}),
      extra: {
        ...(prev.extra ?? {}),
        ...(cfAccessClientId !== undefined ? { cfAccessClientId } : {}),
        ...(cfAccessClientSecret !== undefined ? { cfAccessClientSecret } : {}),
      },
    }));
    if (cfAccessClientId || cfAccessClientSecret) {
      setCfExpanded(true);
    }
    const parts = ['已填入 NAS 地址'];
    if (token) parts.push('API Token');
    if (cfAccessClientId || cfAccessClientSecret) parts.push('CF Access Headers');
    setImportFeedback({
      kind: 'success',
      message: `${parts.join('、')}。点击「测试 NAS 连接」或「保存设置」生效。`,
    });
  };

  const handleRunSpeedtest = async () => {
    const remoteUrl = (form.remoteVaultUrl ?? '').trim();
    if (!remoteUrl || speedtesting) return;
    setSpeedtesting(true);
    setSpeedtestResult(null);
    try {
      const payload = {
        remoteUrl,
        ...(form.remoteApiToken?.trim() ? { apiToken: form.remoteApiToken.trim() } : {}),
        ...(cfClientId.trim() ? { cfAccessClientId: cfClientId.trim() } : {}),
        ...(cfClientSecret.trim() ? { cfAccessClientSecret: cfClientSecret.trim() } : {}),
      };
      let res: NasSpeedtestResult;
      if (isTauriRuntime()) {
        res = await collabApi.runNasSpeedtest(payload);
      } else {
        try {
          res = await collabApi.runNasSpeedtest(payload);
        } catch {
          res = await runBrowserDirectSpeedtest({
            baseUrl: remoteUrl,
            token: form.remoteApiToken?.trim() || undefined,
            cfAccessClientId: cfClientId.trim() || undefined,
            cfAccessClientSecret: cfClientSecret.trim() || undefined,
          });
        }
      }
      setSpeedtestResult(res);
    } catch (err) {
      setSpeedtestResult({
        ok: false,
        targetUrl: remoteUrl,
        minMs: 0,
        avgMs: 0,
        maxMs: 0,
        jitterMs: 0,
        samplesMs: [],
        networkTier: 'remote_slow',
        recommendedUploadMode: 'placeholder_first',
        error: err instanceof Error ? err.message : '测速失败',
      });
    } finally {
      setSpeedtesting(false);
    }
  };

  const handleApplyUploadMode = async (mode: MirrorUploadMode) => {
    userEditedRef.current = true;
    setForm((prev) => ({
      ...prev,
      extra: {
        ...(prev.extra ?? {}),
        preferredUploadMode: mode,
      },
    }));
    if (onApplyRecommendedUploadMode) {
      await onApplyRecommendedUploadMode(mode);
    }
  };

  const buildRemoteDirectPayload = () => ({
    remoteVaultUrl: (form.remoteVaultUrl ?? '').trim(),
    remoteApiToken: (form.remoteApiToken ?? '').trim(),
    cfAccessClientId: cfClientId.trim(),
    cfAccessClientSecret: cfClientSecret.trim(),
    ...(!isDesktopNasMode && vaultRootDirtyRef.current
      ? { vaultRoot: form.vaultRoot.trim() }
      : {}),
    ...(!isDesktopNasMode && workspaceRootDirtyRef.current
      ? { workspaceRoot: form.workspaceRoot.trim() }
      : {}),
  });

  const handleSaveRemoteDirectClick = async () => {
    if (!onSaveRemoteDirect || savingRemoteDirect) return;
    setSavingRemoteDirect(true);
    try {
      await onSaveRemoteDirect(buildRemoteDirectPayload());
      remoteEditedRef.current = false;
    } finally {
      setSavingRemoteDirect(false);
    }
  };

  const handleSaveRemoteAndReconnectClick = async () => {
    const handler = onSaveRemoteAndReconnect ?? onSaveRemoteDirect;
    if (!handler || savingAndReconnecting) return;
    setSavingAndReconnecting(true);
    try {
      await handler(buildRemoteDirectPayload());
      remoteEditedRef.current = false;
    } finally {
      setSavingAndReconnecting(false);
    }
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (saveBlocked) return;
    if (nasRemoteUnreachable && onSaveRemoteDirect) {
      await handleSaveRemoteDirectClick();
      return;
    }
    if (isDesktopNasMode) {
      if (remoteEditedRef.current && onSaveRemoteDirect) {
        await onSaveRemoteDirect(buildRemoteDirectPayload());
        remoteEditedRef.current = false;
      }
      const cleanExtra = { ...(form.extra ?? {}) };
      delete cleanExtra.cfAccessClientId;
      delete cleanExtra.cfAccessClientSecret;
      const sanitized: AppSettings = {
        ...form,
        remoteVaultUrl: '',
        remoteApiToken: '',
        extra: cleanExtra,
      };
      await onSave(sanitized);
      return;
    }
    await onSave(form);
  };

  return (
    <ModalShell
      open={open}
      onClose={onClose}
      title="仓库与软件设置"
      subtitle={
        isDockerServerWeb
          ? '查看 NAS 服务端容器挂载、仓库健康度与去重统计'
          : '配置工作区目录、去重仓库（支持本地磁盘与 NAS 共享路径）及外部 3D 软件'
      }
      icon={
        <div className="w-8 h-8 rounded-lg bg-[#4F8CFF]/15 border border-[#4F8CFF]/35 flex items-center justify-center">
          <Settings className="w-4 h-4 text-[#5E9BFF]" />
        </div>
      }
      maxWidthClass="max-w-2xl"
      footer={
        <>
          <button
            type="button"
            onClick={onClose}
            disabled={saving}
            className="h-8.5 px-3.5 rounded-lg bg-[#1D222E] hover:bg-[#252C3B] text-[12.5px] text-[#CBD3E1] transition cursor-pointer"
          >
            取消
          </button>
          <button
            type="submit"
            form="settings-form"
            disabled={saveBlocked}
            title={
              nasRemoteUnreachable
                ? '将远端 NAS 连接配置保存到本机桌面端'
                : isDesktopLocalMode
                  ? '通过本机桌面端 IPC 保存配置'
                  : offlineMode
                    ? '当前后端离线，已锁定保存以防覆盖真实配置'
                    : !settingsLoaded || loadError
                      ? '尚未读取到最新服务端配置，暂不允许保存'
                      : '保存配置更改'
            }
            className="h-8.5 px-4 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-45 disabled:cursor-not-allowed text-[12.5px] font-semibold text-white flex items-center gap-1.5 transition cursor-pointer"
          >
            {saving && <Loader2 className="w-3.5 h-3.5 animate-spin" />}
            <span>{saving ? '保存中...' : '保存设置'}</span>
          </button>
        </>
      }
    >
      <form id="settings-form" onSubmit={handleSubmit} className="space-y-5">
        {/* Offline / Unloaded Safety Warning (#145) */}
        {(offlineMode || !settingsLoaded || loadingSettings || Boolean(loadError)) && (
          <div
            data-testid="settings-offline-warning"
            className="rounded-xl bg-amber-500/12 border border-amber-500/40 px-3.5 py-3 flex items-start justify-between gap-3 text-[12px] text-amber-100"
          >
            <div className="flex items-start gap-2.5 min-w-0">
              {loadingSettings ? (
                <Loader2 className="w-4 h-4 text-amber-400 animate-spin shrink-0 mt-0.5" />
              ) : (
                <WifiOff className="w-4 h-4 text-amber-400 shrink-0 mt-0.5" />
              )}
              <div className="space-y-0.5 leading-snug">
                {loadingSettings ? (
                  <span>正在从服务端拉取最新仓库设置，拉取完成前已暂时锁定远端保存…</span>
                ) : nasRemoteUnreachable ? (
                  <>
                    <div className="font-semibold text-amber-200">
                      NAS 远端服务暂未连通（或鉴权未通过），仍可直接修改并保存本机远端连接配置
                    </div>
                    <div className="text-[11.5px] text-amber-100/85">
                      点击「保存设置」或「保存并重新连接 NAS」将配置保存到本机桌面端，不会覆盖远端 NAS 数据。
                    </div>
                  </>
                ) : isDesktopLocalMode && offlineMode ? (
                  <>
                    <div className="font-semibold text-amber-200">
                      本机 HTTP 服务暂未连通，仍可通过桌面端 IPC 直接修改并保存本机配置
                    </div>
                    <div className="text-[11.5px] text-amber-100/85">
                      点击「保存设置」将直接写入本机桌面端 SQLite 配置，无需等待本机 HTTP 端口启动。
                    </div>
                  </>
                ) : offlineMode ? (
                  <>
                    <div className="font-semibold text-amber-200">
                      后端服务当前未连接（可能正在重启），已禁止保存设置
                    </div>
                    <div className="text-[11.5px] text-amber-100/85">
                      为避免在离线状态下误将演示或空白路径写入真实服务器，请等待服务恢复并重新连接后再修改配置。
                    </div>
                  </>
                ) : (
                  <>
                    <div className="font-semibold text-amber-200">
                      尚未获取到最新服务端配置，已锁定保存
                    </div>
                    {loadError && (
                      <div className="text-[11.5px] text-amber-100/85">{loadError}</div>
                    )}
                  </>
                )}
              </div>
            </div>
            {onReconnect && !loadingSettings && (
              <button
                type="button"
                onClick={() => void onReconnect()}
                className="h-7 px-2.5 rounded-lg bg-amber-500/25 hover:bg-amber-500/35 border border-amber-400/40 text-amber-100 text-[11.5px] font-medium flex items-center gap-1 shrink-0 cursor-pointer"
              >
                <RefreshCw className="w-3 h-3" />
                <span>重新连接</span>
              </button>
            )}
          </div>
        )}

        {/* Vault Health & Dedup Overview */}
        <div className="rounded-xl bg-[#0F131A] border border-[#252D3D] p-4 space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <Database className="w-4 h-4 text-emerald-400" />
              <span className="text-[13px] font-semibold text-[#EFF3FA]">
                BLAKE3 + Zstd 去重仓库健康状态
              </span>
            </div>
            <button
              type="button"
              onClick={onVerifyVault}
              disabled={verifying || offlineMode}
              className="h-7.5 px-3 rounded-lg bg-[#1B2332] hover:bg-[#242F44] disabled:opacity-45 disabled:cursor-not-allowed border border-[#32405A] text-[12px] font-medium text-[#B7D0FF] flex items-center gap-1.5 transition cursor-pointer"
            >
              {verifying ? (
                <Loader2 className="w-3.5 h-3.5 animate-spin" />
              ) : (
                <ShieldCheck className="w-3.5 h-3.5 text-emerald-400" />
              )}
              <span>{verifying ? '正在校验哈希...' : '校验仓库完整性'}</span>
            </button>
          </div>

          <div className="grid grid-cols-2 sm:grid-cols-4 gap-2.5">
            <div className="rounded-lg bg-[#151A23] border border-[#222938] p-2.5">
              <div className="text-[10.5px] text-[#7E899E]">去重节省率</div>
              <div className="font-mono-num text-[16px] font-bold text-emerald-400 mt-0.5">
                {formatDedupPercent(stats.dedupRatio)}
              </div>
            </div>
            <div className="rounded-lg bg-[#151A23] border border-[#222938] p-2.5">
              <div className="text-[10.5px] text-[#7E899E]">已节省空间</div>
              <div className="font-mono-num text-[15px] font-semibold text-[#ECF0F8] mt-0.5">
                {formatBytes(stats.savedBytes)}
              </div>
            </div>
            <div className="rounded-lg bg-[#151A23] border border-[#222938] p-2.5">
              <div className="text-[10.5px] text-[#7E899E]">实际磁盘占用</div>
              <div className="font-mono-num text-[15px] font-semibold text-[#ECF0F8] mt-0.5">
                {formatBytes(stats.totalStoredBytes)}
              </div>
            </div>
            <div className="rounded-lg bg-[#151A23] border border-[#222938] p-2.5">
              <div className="text-[10.5px] text-[#7E899E]">唯一对象块</div>
              <div className="font-mono-num text-[15px] font-semibold text-[#ECF0F8] mt-0.5">
                {stats.totalBlobs}
              </div>
            </div>
          </div>

          {verifyResult && (
            <div
              className={`rounded-lg px-3 py-2 text-[12px] flex items-start gap-2 border ${
                verifyResult.ok
                  ? 'bg-emerald-500/10 border-emerald-500/30 text-emerald-200'
                  : 'bg-rose-500/10 border-rose-500/35 text-rose-200'
              }`}
            >
              {verifyResult.ok ? (
                <CheckCircle2 className="w-4 h-4 text-emerald-400 shrink-0 mt-0.5" />
              ) : (
                <AlertTriangle className="w-4 h-4 text-rose-400 shrink-0 mt-0.5" />
              )}
              <div className="leading-snug">
                {verifyResult.ok ? (
                  <span>
                    完整性校验通过：已重新核验 <strong className="font-mono-num">{verifyResult.checkedBlobs}</strong> 个对象块，无损坏或缺失
                    {verifyResult.unreferencedBlobs > 0
                      ? `（存在 ${verifyResult.unreferencedBlobs} 个未引用对象块）`
                      : ''}
                    。
                  </span>
                ) : (
                  <span>
                    发现异常：损坏 {verifyResult.corruptedBlobs.length} 个，缺失{' '}
                    {verifyResult.missingBlobs.length} 个（共检查 {verifyResult.checkedBlobs} 个对象块）。
                  </span>
                )}
              </div>
            </div>
          )}
        </div>

        {/* Workspace & NAS Vault Paths */}
        {isDockerServerWeb ? (
          <div
            data-testid="settings-docker-server-dirs"
            className="rounded-xl bg-[#0F131A] border border-[#252D3D] p-4 space-y-2.5"
          >
            <div className="text-[12px] font-semibold text-[#C8D4EA] flex items-center gap-1.5">
              <HardDrive className="w-3.5 h-3.5 text-[#5E9BFF]" />
              <span>服务端存储目录（容器挂载 · 只读）</span>
            </div>
            <div className="space-y-1.5">
              <div className="flex flex-wrap items-center justify-between gap-2 px-3 py-2 rounded-lg bg-[#141923] border border-[#232B3B]">
                <span className="text-[11.5px] text-[#96A2B8]">去重仓库目录 (vaultRoot)</span>
                <code className="font-mono-num text-[12px] text-[#ECF1FA] break-all">
                  {form.vaultRoot || '/data/vault'}
                </code>
              </div>
              <div className="flex flex-wrap items-center justify-between gap-2 px-3 py-2 rounded-lg bg-[#141923] border border-[#232B3B]">
                <span className="text-[11.5px] text-[#96A2B8]">工作区根目录 (workspaceRoot)</span>
                <code className="font-mono-num text-[12px] text-[#ECF1FA] break-all">
                  {form.workspaceRoot || '/data/models'}
                </code>
              </div>
            </div>
            <p className="text-[11px] text-[#7D879B]">
              由 Docker Compose 挂载配置决定；如需变更请修改容器卷映射并重启服务端。
            </p>
          </div>
        ) : (
          <div className="space-y-3">
            <div className="text-[12px] font-semibold uppercase tracking-wider text-[#7A859A] flex items-center gap-1.5">
              <HardDrive className="w-3.5 h-3.5" />
              <span>目录与存储位置</span>
            </div>

            <div className="space-y-1.5">
              <label className="block text-[12px] font-medium text-[#C5CEDE]">
                工作区根目录 (workspaceRoot)
              </label>
              <input
                type="text"
                autoComplete="off"
                value={form.workspaceRoot}
                readOnly={isDesktopNasMode}
                disabled={!isDesktopNasMode && !localPathsEditable}
                onChange={(e) => {
                  userEditedRef.current = true;
                  workspaceRootDirtyRef.current = true;
                  setForm({ ...form, workspaceRoot: e.target.value });
                }}
                placeholder={isNasServer ? '/data/models' : 'F:\\blender'}
                className="w-full h-9 px-3 rounded-lg bg-[#0F1218] border border-[#2A3140] font-mono-num text-[12.5px] text-white disabled:opacity-50 read-only:opacity-75 focus:outline-none focus:border-[#4F8CFF]"
              />
            </div>

            <div className="space-y-1.5">
              <label className="block text-[12px] font-medium text-[#C5CEDE]">
                去重仓库目录 (vaultRoot)
              </label>
              <input
                type="text"
                autoComplete="off"
                value={form.vaultRoot}
                readOnly={isDesktopNasMode}
                disabled={!isDesktopNasMode && !localPathsEditable}
                onChange={(e) => {
                  userEditedRef.current = true;
                  vaultRootDirtyRef.current = true;
                  setForm({ ...form, vaultRoot: e.target.value });
                }}
                placeholder={isNasServer ? '/data/vault' : 'F:\\blender\\.model-vault'}
                className="w-full h-9 px-3 rounded-lg bg-[#0F1218] border border-[#2A3140] font-mono-num text-[12.5px] text-white disabled:opacity-50 read-only:opacity-75 focus:outline-none focus:border-[#4F8CFF]"
              />
              {isDesktopNasMode ? (
                <p
                  data-testid="settings-nas-paths-readonly-note"
                  className="text-[11px] text-[#9AB3E0]"
                >
                  当前正在浏览 NAS 远端库，此处显示的是 NAS 容器路径（只读，避免误写入本机配置）。如需修改本机镜像缓存或工作区目录，请前往「技能与协作 → 多地镜像与定时同步 → 本机镜像映射目录」。
                </p>
              ) : (
                <p className="text-[11px] text-[#7D879B]">
                  支持本地高速磁盘或 NAS 共享目录（例如{' '}
                  <code className="font-mono-num text-[#9EB7E5]">\\NAS\3DAssets\model-vault</code> 或{' '}
                  <code className="font-mono-num text-[#9EB7E5]">Z:\model-vault</code>），仓库目录可整体迁移。
                </p>
              )}
            </div>
          </div>
        )}

        {/* ARM64 NAS Remote History Vault Section */}
        <div className="rounded-xl bg-[#0F131A] border border-[#253147] p-4 space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              {isNasServer ? (
                <Server className="w-4 h-4 text-[#5E9BFF]" />
              ) : (
                <Cloud className="w-4 h-4 text-[#5E9BFF]" />
              )}
              <span className="text-[13px] font-semibold text-[#EFF3FA]">
                NAS 远程历史仓库 (ARM64 Docker 联动)
              </span>
            </div>
            {showRemoteNasSection && (
              <div className="flex flex-wrap items-center gap-1.5">
                <button
                  type="button"
                  onClick={() =>
                    void onTestNas(
                      form.remoteVaultUrl ?? '',
                      form.remoteApiToken ?? '',
                      cfClientId.trim() || undefined,
                      cfClientSecret.trim() || undefined,
                    )
                  }
                  disabled={
                    (offlineMode && !allowRemoteSaveWhenNasMode) ||
                    testingNas ||
                    !(form.remoteVaultUrl ?? '').trim()
                  }
                  className="h-7.5 px-3 rounded-lg bg-[#1B2538] hover:bg-[#24324D] disabled:opacity-45 disabled:cursor-not-allowed border border-[#32466B] text-[12px] font-medium text-[#B7D0FF] flex items-center gap-1.5 transition cursor-pointer"
                >
                  {testingNas ? (
                    <Loader2 className="w-3.5 h-3.5 animate-spin" />
                  ) : (
                    <PlugZap className="w-3.5 h-3.5 text-[#5E9BFF]" />
                  )}
                  <span>{testingNas ? '正在测试连接...' : '测试 NAS 连接'}</span>
                </button>
                <button
                  type="button"
                  data-testid="settings-speedtest-btn"
                  onClick={() => void handleRunSpeedtest()}
                  disabled={speedtesting || !(form.remoteVaultUrl ?? '').trim()}
                  className="h-7.5 px-3 rounded-lg bg-[#1A293A] hover:bg-[#23374F] disabled:opacity-45 disabled:cursor-not-allowed border border-[#315072] text-[12px] font-medium text-[#9DD3FF] flex items-center gap-1.5 transition cursor-pointer"
                >
                  {speedtesting ? (
                    <Loader2 className="w-3.5 h-3.5 animate-spin" />
                  ) : (
                    <Gauge className="w-3.5 h-3.5 text-[#5AB8FF]" />
                  )}
                  <span>{speedtesting ? '测速中...' : '测试延迟与带宽'}</span>
                </button>
              </div>
            )}
          </div>

          {!showRemoteNasSection ? (
            <div
              data-testid="settings-nas-server-notice"
              className="rounded-lg bg-[#152033] border border-[#2C436B] px-3 py-2.5 text-[12px] text-[#B7D0FF] flex items-start gap-2"
            >
              <Server className="w-4 h-4 text-[#6EA5FF] shrink-0 mt-0.5" />
              <span>
                当前已是 NAS 服务端，无需填本机地址；该项仅供 Windows 桌面客户端连接本机使用。
              </span>
            </div>
          ) : (
            <>
              {isNasServer && allowRemoteSaveWhenNasMode && (
                <div
                  data-testid="settings-desktop-nas-mode-notice"
                  className="rounded-lg bg-[#152033] border border-[#2C436B] px-3 py-2 text-[11.5px] text-[#B7D0FF] flex items-start gap-2"
                >
                  <Server className="w-4 h-4 text-[#6EA5FF] shrink-0 mt-0.5" />
                  <span>
                    当前正在浏览 NAS 远端库；下方配置保存在本机桌面客户端，可用于测速、导入新连接码或修改连接地址。
                  </span>
                </div>
              )}
              <p className="text-[11.5px] text-[#8E99AD] leading-relaxed">
                推荐工作流：本地工作目录高速编辑，历史版本通过 BLAKE3 增量去重同步至 NAS（未改动贴图与模型块零重复上传）。留空则保持纯本地模式。
              </p>

              {/* 1-Click Remote Connect Code Import */}
              <div className="rounded-lg bg-[#131926] border border-[#25324B] p-2.5 space-y-2">
                <div className="text-[11.5px] font-medium text-[#C5D6F5] flex items-center gap-1.5">
                  <Link2 className="w-3.5 h-3.5 text-[#5E9BFF]" />
                  <span>导入连接码（支持 mmdvault://connect、JSON 或 URL）</span>
                </div>
                <div className="flex flex-wrap sm:flex-nowrap items-center gap-2">
                  <input
                    type="text"
                    value={importInput}
                    onChange={(e) => {
                      setImportInput(e.target.value);
                      if (importFeedback) setImportFeedback(null);
                    }}
                    placeholder="粘贴 mmdvault://connect?v=1&data=... 或 https://..."
                    data-testid="settings-import-connect-input"
                    className="flex-1 min-w-0 h-8 px-2.5 rounded-lg bg-[#0D1119] border border-[#283349] font-mono-num text-[11.5px] text-white placeholder:text-[#5F697D] focus:outline-none focus:border-[#4F8CFF]"
                  />
                  <button
                    type="button"
                    data-testid="settings-import-connect-btn"
                    onClick={handleImportConnectCode}
                    disabled={!importInput.trim()}
                    className="h-8 px-3 rounded-lg bg-[#24395C] hover:bg-[#2E4873] disabled:opacity-45 text-[11.5px] font-medium text-[#CBE0FF] shrink-0 cursor-pointer"
                  >
                    导入连接码
                  </button>
                </div>
                {importFeedback && (
                  <div
                    data-testid="settings-import-feedback"
                    className={`text-[11px] ${
                      importFeedback.kind === 'success' ? 'text-emerald-300' : 'text-rose-300'
                    }`}
                  >
                    {importFeedback.message}
                  </div>
                )}
              </div>

              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                <div className="space-y-1">
                  <label className="block text-[12px] font-medium text-[#C5CEDE]">
                    NAS 服务地址
                  </label>
                  <input
                    type="text"
                    autoComplete="off"
                    value={form.remoteVaultUrl ?? ''}
                    disabled={!allowRemoteSaveWhenNasMode && (offlineMode || !settingsLoaded || loadingSettings)}
                    onChange={(e) => {
                      userEditedRef.current = true;
                      remoteEditedRef.current = true;
                      setForm({ ...form, remoteVaultUrl: e.target.value });
                    }}
                    placeholder="http://192.168.1.100:17420"
                    className="w-full h-9 px-3 rounded-lg bg-[#141923] border border-[#2A3346] font-mono-num text-[12px] text-white disabled:opacity-50 placeholder:text-[#5F697D] focus:outline-none focus:border-[#4F8CFF]"
                  />
                </div>

                <div className="space-y-1">
                  <label className="block text-[12px] font-medium text-[#C5CEDE]">
                    访问令牌 (可选)
                  </label>
                  <div className="relative">
                    <input
                      type={showToken ? 'text' : 'password'}
                      autoComplete="new-password"
                      value={form.remoteApiToken ?? ''}
                      disabled={!allowRemoteSaveWhenNasMode && (offlineMode || !settingsLoaded || loadingSettings)}
                      onChange={(e) => {
                        userEditedRef.current = true;
                        remoteEditedRef.current = true;
                        setForm({ ...form, remoteApiToken: e.target.value });
                      }}
                      placeholder="对应 NAS 的 MODEL_VAULT_API_TOKEN"
                      className="w-full h-9 pl-3 pr-9 rounded-lg bg-[#141923] border border-[#2A3346] font-mono-num text-[12px] text-white disabled:opacity-50 placeholder:text-[#5F697D] focus:outline-none focus:border-[#4F8CFF]"
                    />
                    <button
                      type="button"
                      onClick={() => setShowToken((v) => !v)}
                      title={showToken ? '隐藏令牌' : '显示令牌'}
                      className="absolute right-2 top-1/2 -translate-y-1/2 p-1 text-[#7D879B] hover:text-white cursor-pointer"
                    >
                      {showToken ? <EyeOff className="w-3.5 h-3.5" /> : <Eye className="w-3.5 h-3.5" />}
                    </button>
                  </div>
                </div>
              </div>

              {/* Optional Collapsible Cloudflare Access Service Token */}
              <div className="space-y-2">
                <button
                  type="button"
                  onClick={() => setCfExpanded((v) => !v)}
                  data-testid="settings-cf-access-toggle"
                  className="text-[11.5px] text-[#9EB7E5] hover:text-white inline-flex items-center gap-1 cursor-pointer"
                >
                  {cfExpanded ? (
                    <ChevronDown className="w-3.5 h-3.5" />
                  ) : (
                    <ChevronRight className="w-3.5 h-3.5" />
                  )}
                  <span>
                    Cloudflare Access Service Token（可选）
                    {hasCfAccess && <span className="ml-1.5 text-emerald-300">已配置</span>}
                  </span>
                </button>
                {cfExpanded && (
                  <div className="space-y-2 pl-2.5 border-l border-[#2D3E5E]">
                    <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                      <label className="space-y-1">
                        <span className="block text-[11px] text-[#9AA9C4]">
                          CF-Access-Client-Id
                        </span>
                        <input
                          type="text"
                          autoComplete="off"
                          value={cfClientId}
                          onChange={(e) => {
                            userEditedRef.current = true;
                            remoteEditedRef.current = true;
                            setForm((prev) => ({
                              ...prev,
                              extra: { ...(prev.extra ?? {}), cfAccessClientId: e.target.value },
                            }));
                          }}
                          placeholder="xxxxx.access"
                          data-testid="settings-cf-id-input"
                          className="w-full h-8.5 px-2.5 rounded-lg bg-[#141923] border border-[#2A3346] font-mono-num text-[11.5px] text-white"
                        />
                      </label>
                      <label className="space-y-1">
                        <span className="block text-[11px] text-[#9AA9C4]">
                          CF-Access-Client-Secret
                        </span>
                        <input
                          type="password"
                          autoComplete="new-password"
                          value={cfClientSecret}
                          onChange={(e) => {
                            userEditedRef.current = true;
                            remoteEditedRef.current = true;
                            setForm((prev) => ({
                              ...prev,
                              extra: { ...(prev.extra ?? {}), cfAccessClientSecret: e.target.value },
                            }));
                          }}
                          placeholder="Service Token Secret"
                          data-testid="settings-cf-secret-input"
                          className="w-full h-8.5 px-2.5 rounded-lg bg-[#141923] border border-[#2A3346] font-mono-num text-[11.5px] text-white"
                        />
                      </label>
                    </div>
                    <div className="text-[11px] text-amber-200/85 flex items-start gap-1.5 leading-snug">
                      <ShieldAlert className="w-3.5 h-3.5 shrink-0 mt-0.5 text-amber-300" />
                      <span>
                        使用 Cloudflare Access 时，建议优先开启「Edge 镜像缓存模式」（Rust 后端会携带 Service Token 拉取缩略图与对象块，离线及 WebView 预览均可无缝工作）。
                      </span>
                    </div>
                  </div>
                )}
              </div>

              {onSaveRemoteDirect && allowRemoteSaveWhenNasMode && (
                <div className="flex flex-wrap justify-end gap-2">
                  <button
                    type="button"
                    disabled={savingRemoteDirect || savingAndReconnecting}
                    onClick={() => void handleSaveRemoteDirectClick()}
                    data-testid="settings-save-remote-direct-btn"
                    className="h-7.5 px-3 rounded-lg bg-emerald-500/20 hover:bg-emerald-500/30 disabled:opacity-45 border border-emerald-400/45 text-[11.5px] font-medium text-emerald-200 inline-flex items-center gap-1.5 cursor-pointer"
                  >
                    {savingRemoteDirect && <Loader2 className="w-3.5 h-3.5 animate-spin" />}
                    <span>仅保存远端 NAS 连接配置到本机</span>
                  </button>
                  <button
                    type="button"
                    disabled={savingRemoteDirect || savingAndReconnecting || !(form.remoteVaultUrl ?? '').trim()}
                    onClick={() => void handleSaveRemoteAndReconnectClick()}
                    data-testid="settings-save-and-reconnect-btn"
                    className="h-7.5 px-3 rounded-lg bg-[#24437A] hover:bg-[#2E5496] disabled:opacity-45 border border-[#4572BF] text-[11.5px] font-medium text-[#E0ECFF] inline-flex items-center gap-1.5 cursor-pointer"
                  >
                    {savingAndReconnecting ? (
                      <Loader2 className="w-3.5 h-3.5 animate-spin" />
                    ) : (
                      <RefreshCw className="w-3.5 h-3.5" />
                    )}
                    <span>保存并重新连接 NAS</span>
                  </button>
                </div>
              )}

              <label className="flex items-center justify-between px-3 py-2.5 rounded-lg bg-[#141923] border border-[#242C3D] cursor-pointer">
                <div>
                  <div className="text-[12px] font-medium text-[#E6ECF7]">
                    创建快照后自动推送到 NAS
                  </div>
                  <div className="text-[11px] text-[#7D879B]">
                    在「新建版本」弹窗默认勾选同步至 NAS，仅上传新增与修改的去重块
                  </div>
                </div>
                <input
                  type="checkbox"
                  checked={Boolean(form.autoPushToNas)}
                  disabled={offlineMode || !settingsLoaded || loadingSettings}
                  onChange={(e) => {
                    userEditedRef.current = true;
                    setForm({ ...form, autoPushToNas: e.target.checked });
                  }}
                  className="w-4 h-4 accent-[#4F8CFF] cursor-pointer"
                />
              </label>

              {nasTestResult && (
                <div
                  className={`rounded-lg px-3 py-2 text-[12px] flex items-start gap-2 border ${
                    nasTestResult.ok
                      ? 'bg-emerald-500/10 border-emerald-500/30 text-emerald-200'
                      : 'bg-rose-500/10 border-rose-500/35 text-rose-200'
                  }`}
                >
                  {nasTestResult.ok ? (
                    <CheckCircle2 className="w-4 h-4 text-emerald-400 shrink-0 mt-0.5" />
                  ) : (
                    <AlertTriangle className="w-4 h-4 text-rose-400 shrink-0 mt-0.5" />
                  )}
                  <div className="leading-snug space-y-0.5">
                    {nasTestResult.ok ? (
                      <>
                        <div>
                          NAS 连接正常 · 延迟{' '}
                          <strong className="font-mono-num">{nasTestResult.latencyMs} ms</strong>
                        </div>
                        {nasTestResult.remoteStats && (
                          <div className="text-[11px] font-mono-num text-emerald-100/85">
                            远端去重节省 {formatDedupPercent(nasTestResult.remoteStats.dedupRatio)} (
                            {formatBytes(nasTestResult.remoteStats.savedBytes)}) · 实占{' '}
                            {formatBytes(nasTestResult.remoteStats.totalStoredBytes)} ·{' '}
                            {nasTestResult.remoteStats.totalVersions} 版本 /{' '}
                            {nasTestResult.remoteStats.totalBlobs} 对象块
                          </div>
                        )}
                      </>
                    ) : (
                      <span>连接失败：{nasTestResult.error || '无法访问目标 NAS 地址'}</span>
                    )}
                  </div>
                </div>
              )}

              {speedtestResult && (
                <NasSpeedtestResultCard
                  result={speedtestResult}
                  currentUploadMode={preferredUploadMode}
                  applyButtonLabel="应用推荐同步模式"
                  onApplyRecommended={(mode) => void handleApplyUploadMode(mode)}
                />
              )}
            </>
          )}
        </div>

        {/* Desktop Client In-Place Self-Upgrade Card */}
        {isTauriRuntime() && onOpenDesktopUpdate && (
          <div
            data-testid="settings-desktop-update-card"
            className="rounded-xl bg-[#0F131A] border border-[#253147] p-3.5 flex flex-wrap items-center justify-between gap-3"
          >
            <div className="flex items-start gap-2.5 min-w-0">
              <div className="w-8 h-8 rounded-lg bg-emerald-500/15 border border-emerald-400/35 flex items-center justify-center shrink-0">
                <ArrowUpCircle className="w-4 h-4 text-emerald-300" />
              </div>
              <div className="space-y-0.5 min-w-0">
                <div className="text-[12.5px] font-semibold text-[#EFF3FA] flex items-center gap-2">
                  <span>桌面客户端原地升级</span>
                  {desktopUpdateAvailable && (
                    <span className="px-1.5 py-0.2 rounded-full bg-emerald-500/20 border border-emerald-400/40 text-[10px] font-medium text-emerald-200">
                      有新版本
                    </span>
                  )}
                </div>
                <div className="text-[11px] text-[#8E99AD]">
                  自动从 NAS 缓存或 GitHub Releases 校验 SHA-256 并平滑替换重启
                </div>
              </div>
            </div>
            <button
              type="button"
              data-testid="settings-open-desktop-update-btn"
              onClick={onOpenDesktopUpdate}
              className="h-8 px-3 rounded-lg bg-emerald-600/25 hover:bg-emerald-600/35 border border-emerald-400/45 text-[12px] font-medium text-emerald-100 inline-flex items-center gap-1.5 shrink-0 cursor-pointer"
            >
              <ArrowUpCircle className="w-3.5 h-3.5" />
              <span>{desktopUpdateAvailable ? '立即查看并升级' : '检查客户端更新'}</span>
            </button>
          </div>
        )}

        {/* External Software Paths */}
        <div className="space-y-3 pt-1">
          {isDockerServerWeb ? (
            <p
              data-testid="settings-docker-software-note"
              className="text-[11.5px] text-[#8A96AC]"
            >
              Blender / PmxEditor / MD 等本地软件路径请在各电脑的 Windows 桌面客户端中配置。
            </p>
          ) : (
            <>
              <div className="text-[12px] font-semibold uppercase tracking-wider text-[#7A859A]">
                外部 3D 软件可执行路径
              </div>

              <div className="grid grid-cols-1 gap-3">
                <div className="space-y-1">
                  <label className="block text-[12px] font-medium text-[#C5CEDE]">
                    Blender 可执行文件 (blenderPath)
                  </label>
                  <input
                    type="text"
                    value={form.blenderPath}
                    onChange={(e) => {
                      userEditedRef.current = true;
                      setForm({ ...form, blenderPath: e.target.value });
                    }}
                    placeholder="C:\Program Files\Blender Foundation\Blender 4.3\blender.exe"
                    className="w-full h-9 px-3 rounded-lg bg-[#0F1218] border border-[#2A3140] font-mono-num text-[12px] text-white focus:outline-none focus:border-[#4F8CFF]"
                  />
                </div>

                <div className="space-y-1">
                  <label className="block text-[12px] font-medium text-[#C5CEDE]">
                    PmxEditor 可执行文件 (pmxEditorPath)
                  </label>
                  <input
                    type="text"
                    value={form.pmxEditorPath}
                    onChange={(e) => {
                      userEditedRef.current = true;
                      setForm({ ...form, pmxEditorPath: e.target.value });
                    }}
                    placeholder="F:\blender\PmxEditor\PmxEditor_x64.exe"
                    className="w-full h-9 px-3 rounded-lg bg-[#0F1218] border border-[#2A3140] font-mono-num text-[12px] text-white focus:outline-none focus:border-[#4F8CFF]"
                  />
                </div>

                <div className="space-y-1">
                  <label className="block text-[12px] font-medium text-[#C5CEDE]">
                    Marvelous Designer 可执行文件 (mdPath)
                  </label>
                  <input
                    type="text"
                    value={form.mdPath}
                    onChange={(e) => {
                      userEditedRef.current = true;
                      setForm({ ...form, mdPath: e.target.value });
                    }}
                    placeholder="C:\Program Files\Marvelous Designer\MarvelousDesigner.exe"
                    className="w-full h-9 px-3 rounded-lg bg-[#0F1218] border border-[#2A3140] font-mono-num text-[12px] text-white focus:outline-none focus:border-[#4F8CFF]"
                  />
                </div>
              </div>
            </>
          )}

          <label className="flex items-center justify-between p-3 rounded-xl bg-[#10141C] border border-[#242B39] cursor-pointer">
            <div>
              <div className="text-[12.5px] font-medium text-[#E8EDF7]">
                默认开启恢复前自动备份快照
              </div>
              <div className="text-[11px] text-[#7D879B]">
                执行版本恢复时默认勾选安全备份，防止未保存的修改丢失
              </div>
            </div>
            <input
              type="checkbox"
              checked={form.autoSafetyBackup}
              onChange={(e) => {
                userEditedRef.current = true;
                setForm({ ...form, autoSafetyBackup: e.target.checked });
              }}
              className="w-4 h-4 accent-emerald-400 cursor-pointer"
            />
          </label>
        </div>
      </form>
    </ModalShell>
  );
}
