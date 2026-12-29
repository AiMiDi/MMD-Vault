import { useCallback, useEffect, useMemo, useState } from 'react';
import {
  AlertTriangle,
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  Download,
  ExternalLink,
  Eye,
  EyeOff,
  FileArchive,
  FileCheck2,
  HardDrive,
  Link2,
  Loader2,
  MonitorDown,
  Package,
  RefreshCw,
  ShieldAlert,
} from 'lucide-react';
import {
  collabApi,
  resolveClientReleaseDownloadUrl,
} from '../../api/collabApi';
import type {
  ClientReleaseGithubAsset,
  ClientReleaseLocalFile,
  ClientReleasesResponse,
} from '../../types/collab';
import { copyTextToClipboard } from '../../utils/aiRef';
import { formatBytes } from '../../utils/format';
import { encodeRemoteConnectCode } from '../../utils/remoteConnect';
import { ModalShell } from './ModalShell';

export interface ClientDownloadModalProps {
  open: boolean;
  onClose: () => void;
  onNotify?: (kind: 'success' | 'error' | 'info', title: string, detail?: string) => void;
}

function classifyAssetBadge(name: string): { label: string; highlight: boolean } {
  const lower = name.toLowerCase();
  if (lower.endsWith('.exe')) return { label: 'NSIS 安装包 (推荐)', highlight: true };
  if (lower.endsWith('.msi')) return { label: 'MSI 安装包', highlight: false };
  if (lower.includes('portable') && lower.endsWith('.zip')) {
    return { label: '便携免安装版', highlight: false };
  }
  if (lower.includes('sha256') || lower.endsWith('.txt')) {
    return { label: '校验清单', highlight: false };
  }
  return { label: '发行附件', highlight: false };
}

function formatDateLabel(raw?: string | null): string {
  if (!raw) return '—';
  const d = new Date(raw);
  if (Number.isNaN(d.getTime())) return raw;
  return d.toLocaleDateString('zh-CN', {
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
  });
}

function sortReleaseFiles<T extends { name?: string; fileName?: string }>(items: T[]): T[] {
  const rank = (fileName: string) => {
    const lower = fileName.toLowerCase();
    if (lower.endsWith('.exe')) return 0;
    if (lower.endsWith('.msi')) return 1;
    if (lower.includes('portable') && lower.endsWith('.zip')) return 2;
    if (lower.includes('sha256')) return 3;
    return 4;
  };
  return [...items].sort((a, b) => rank(a.name ?? a.fileName ?? '') - rank(b.name ?? b.fileName ?? ''));
}

export function ClientDownloadModal({
  open,
  onClose,
  onNotify,
}: ClientDownloadModalProps) {
  const [data, setData] = useState<ClientReleasesResponse | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const [connectUrl, setConnectUrl] = useState('');
  const [connectToken, setConnectToken] = useState('');
  const [showToken, setShowToken] = useState(false);
  const [cfOpen, setCfOpen] = useState(false);
  const [cfClientId, setCfClientId] = useState('');
  const [cfClientSecret, setCfClientSecret] = useState('');
  const [copiedCode, setCopiedCode] = useState(false);
  const [codeError, setCodeError] = useState<string | null>(null);

  const loadReleases = useCallback(async (refresh = false) => {
    setLoading(true);
    setError(null);
    try {
      const res = await collabApi.getClientReleases(refresh);
      setData(res);
    } catch (err) {
      setError(err instanceof Error ? err.message : '获取客户端发行版本信息失败');
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    if (!open) return;
    setCopiedCode(false);
    setCodeError(null);
    setConnectUrl((prev) =>
      prev.trim()
        ? prev
        : typeof window !== 'undefined' && window.location?.origin
          ? window.location.origin
          : '',
    );
    void loadReleases(false);
  }, [open, loadReleases]);

  const sortedLocalFiles = useMemo<ClientReleaseLocalFile[]>(
    () => sortReleaseFiles(data?.localFiles ?? []),
    [data?.localFiles],
  );
  const sortedGithubAssets = useMemo<ClientReleaseGithubAsset[]>(
    () => sortReleaseFiles(data?.githubRelease?.assets ?? []),
    [data?.githubRelease?.assets],
  );

  const connectCodeResult = useMemo(() => {
    const trimmedUrl = connectUrl.trim();
    if (!trimmedUrl) return { code: '', error: null as string | null };
    try {
      const code = encodeRemoteConnectCode({
        url: trimmedUrl,
        token: connectToken.trim() || undefined,
        cfAccessClientId: cfClientId.trim() || undefined,
        cfAccessClientSecret: cfClientSecret.trim() || undefined,
      });
      return { code, error: null as string | null };
    } catch (err) {
      return {
        code: '',
        error: err instanceof Error ? err.message : '服务地址格式无效',
      };
    }
  }, [connectUrl, connectToken, cfClientId, cfClientSecret]);

  const handleCopyConnectCode = async () => {
    if (!connectCodeResult.code) {
      setCodeError(connectCodeResult.error || '请先输入有效的 http(s):// 服务地址');
      return;
    }
    setCodeError(null);
    const ok = await copyTextToClipboard(connectCodeResult.code);
    if (ok) {
      setCopiedCode(true);
      onNotify?.('success', '已复制远程连接码', '打开桌面客户端「设置 → 导入连接码」粘贴即可');
      window.setTimeout(() => setCopiedCode(false), 2200);
    } else {
      onNotify?.('error', '复制失败', '请手动选中连接码复制');
    }
  };

  const versionLabel = data?.githubRelease?.tagName || (data?.serverVersion ? `v${data.serverVersion}` : '最新');
  const publishedLabel = formatDateLabel(data?.githubRelease?.publishedAt);
  const fallbackReleasesUrl = data?.githubReleasesPageUrl || 'https://github.com/AiMiDi/MMD-Vault/releases';

  return (
    <ModalShell
      open={open}
      onClose={onClose}
      title="下载 Windows 桌面客户端"
      subtitle="下载桌面版连接当前 NAS 仓库，享受本地高速工作区、BLAKE3 增量去重与 Edge 镜像缓存"
      icon={
        <div className="w-8 h-8 rounded-lg bg-[#4F8CFF]/15 border border-[#4F8CFF]/35 flex items-center justify-center">
          <MonitorDown className="w-4 h-4 text-[#5E9BFF]" />
        </div>
      }
      maxWidthClass="max-w-3xl"
      footer={
        <>
          <a
            href={fallbackReleasesUrl}
            target="_blank"
            rel="noopener noreferrer"
            className="h-8.5 px-3 rounded-lg bg-[#1A2130] hover:bg-[#232D42] border border-[#2E3A54] text-[12px] text-[#BBD0F5] inline-flex items-center gap-1.5 mr-auto"
          >
            <ExternalLink className="w-3.5 h-3.5" />
            <span>前往 GitHub Releases</span>
          </a>
          <button
            type="button"
            onClick={onClose}
            className="h-8.5 px-4 rounded-lg bg-[#253046] hover:bg-[#31405E] text-[12.5px] font-medium text-white cursor-pointer"
          >
            关闭
          </button>
        </>
      }
    >
      <div data-testid="client-download-modal" className="space-y-4 text-[12.5px] text-[#CBD4E6]">
        {/* Release Header Bar */}
        <div className="rounded-xl bg-[#0F131C] border border-[#252E42] p-3.5 flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-3 min-w-0">
            <Package className="w-5 h-5 text-[#5E9BFF] shrink-0" />
            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-2">
                <span className="text-[13.5px] font-semibold text-white">
                  MMD Vault Manager (Windows x64)
                </span>
                <span className="px-2 py-0.5 rounded-full bg-[#4F8CFF]/18 border border-[#4F8CFF]/40 text-[#9CC0FF] font-mono-num text-[10.5px]">
                  {versionLabel}
                </span>
              </div>
              <div className="text-[11px] text-[#8391AB] mt-0.5">
                {data?.githubRelease?.publishedAt
                  ? `发布日期 ${publishedLabel} · 仓库 ${data.repo}`
                  : `服务端版本 ${data?.serverVersion ?? '—'} · ${data?.repo ?? 'AiMiDi/MMD-Vault'}`}
              </div>
            </div>
          </div>

          <button
            type="button"
            disabled={loading}
            onClick={() => void loadReleases(true)}
            data-testid="client-releases-refresh-btn"
            className="h-8 px-3 rounded-lg bg-[#1A2232] hover:bg-[#232E44] disabled:opacity-50 border border-[#2E3B56] text-[11.5px] text-[#C8D7F2] inline-flex items-center gap-1.5 cursor-pointer"
          >
            <RefreshCw className={`w-3.5 h-3.5 ${loading ? 'animate-spin' : ''}`} />
            <span>{loading ? '刷新中…' : '刷新版本'}</span>
          </button>
        </div>

        {error && (
          <div className="rounded-xl bg-rose-500/12 border border-rose-400/35 p-3 text-[12px] text-rose-200 flex items-start gap-2">
            <AlertTriangle className="w-4 h-4 shrink-0 mt-0.5 text-rose-400" />
            <div className="leading-snug">
              <div>读取发行列表失败：{error}</div>
              <div className="text-[11px] text-rose-200/80 mt-0.5">
                你仍可点击下方「前往 GitHub Releases」下载安装包，或直接复制下方的远程连接码。
              </div>
            </div>
          </div>
        )}

        {/* Section 1: Local NAS Hosted Installers (Prioritized) */}
        {sortedLocalFiles.length > 0 && (
          <div className="space-y-2" data-testid="local-releases-section">
            <div className="flex items-center gap-1.5 text-[12px] font-semibold text-emerald-300">
              <HardDrive className="w-4 h-4" />
              <span>NAS 本地托管直链（内网极速下载）</span>
            </div>
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
              {sortedLocalFiles.map((file) => {
                const badge = classifyAssetBadge(file.fileName);
                const href = resolveClientReleaseDownloadUrl(file.downloadUrl);
                return (
                  <a
                    key={file.fileName}
                    href={href}
                    download={file.fileName}
                    className={`rounded-xl border p-3 flex items-center justify-between gap-2.5 transition ${
                      badge.highlight
                        ? 'bg-emerald-500/10 hover:bg-emerald-500/18 border-emerald-400/45'
                        : 'bg-[#10151F] hover:bg-[#161E2C] border-[#263248]'
                    }`}
                  >
                    <div className="min-w-0 space-y-0.5">
                      <div className="flex items-center gap-1.5">
                        {file.fileName.toLowerCase().includes('sha256') ? (
                          <FileCheck2 className="w-3.5 h-3.5 text-sky-300 shrink-0" />
                        ) : (
                          <FileArchive className="w-3.5 h-3.5 text-emerald-300 shrink-0" />
                        )}
                        <span className="text-[12px] font-semibold text-white truncate">
                          {file.fileName}
                        </span>
                      </div>
                      <div className="text-[10.5px] text-[#8E9CB6] font-mono-num">
                        {badge.label} · {formatBytes(file.sizeBytes)}
                      </div>
                    </div>
                    <Download className="w-4 h-4 text-emerald-300 shrink-0" />
                  </a>
                );
              })}
            </div>
          </div>
        )}

        {/* Section 2: GitHub desktop-latest Release Assets */}
        <div className="space-y-2" data-testid="github-releases-section">
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-1.5 text-[12px] font-semibold text-[#D6E4FF]">
              <MonitorDown className="w-4 h-4 text-[#5E9BFF]" />
              <span>GitHub 最新发行版 ({data?.githubRelease?.tagName ?? 'desktop-latest'})</span>
            </div>
            {data?.cachedAt && (
              <span className="text-[10.5px] text-[#6F7D98] font-mono-num">
                缓存于 {formatDateLabel(data.cachedAt)}
              </span>
            )}
          </div>

          {loading && !data ? (
            <div className="rounded-xl bg-[#0F131B] border border-[#222B3C] p-6 flex items-center justify-center gap-2 text-[#8C9AB3]">
              <Loader2 className="w-4 h-4 animate-spin" />
              <span>正在检查最新 Windows 客户端版本…</span>
            </div>
          ) : sortedGithubAssets.length > 0 ? (
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
              {sortedGithubAssets.map((asset) => {
                const badge = classifyAssetBadge(asset.name);
                return (
                  <a
                    key={asset.name}
                    href={asset.downloadUrl}
                    target="_blank"
                    rel="noopener noreferrer"
                    className={`rounded-xl border p-3 flex items-center justify-between gap-2.5 transition ${
                      badge.highlight
                        ? 'bg-[#172642] hover:bg-[#1E3256] border-[#4F8CFF]/55'
                        : 'bg-[#10151F] hover:bg-[#161E2C] border-[#263248]'
                    }`}
                  >
                    <div className="min-w-0 space-y-0.5">
                      <div className="flex items-center gap-1.5">
                        {asset.name.toLowerCase().includes('sha256') ? (
                          <FileCheck2 className="w-3.5 h-3.5 text-sky-300 shrink-0" />
                        ) : (
                          <FileArchive className="w-3.5 h-3.5 text-[#78ADFF] shrink-0" />
                        )}
                        <span className="text-[12px] font-semibold text-white truncate">
                          {asset.name}
                        </span>
                      </div>
                      <div className="text-[10.5px] text-[#8E9CB6] font-mono-num">
                        {badge.label} · {formatBytes(asset.sizeBytes)}
                      </div>
                    </div>
                    <Download className="w-4 h-4 text-[#89B5FF] shrink-0" />
                  </a>
                );
              })}
            </div>
          ) : (
            <div
              data-testid="github-release-fallback"
              className="rounded-xl bg-amber-500/8 border border-amber-400/30 p-3 text-[11.5px] text-amber-100/90 flex flex-wrap items-center justify-between gap-2"
            >
              <div className="flex items-start gap-2 min-w-0">
                <AlertTriangle className="w-4 h-4 text-amber-400 shrink-0 mt-0.5" />
                <div className="leading-snug">
                  <div>
                    {data?.githubError
                      ? `暂无法从 GitHub 拉取版本信息：${data.githubError}`
                      : '当前未检测到 GitHub desktop-latest 发行附件。'}
                  </div>
                  <div className="text-[11px] text-amber-200/75 mt-0.5">
                    {sortedLocalFiles.length > 0
                      ? '请直接使用上方 NAS 本地托管安装包。'
                      : '可点击右侧链接直接前往 GitHub Releases 页面下载。'}
                  </div>
                </div>
              </div>
              <a
                href={fallbackReleasesUrl}
                target="_blank"
                rel="noopener noreferrer"
                className="h-7 px-2.5 rounded-lg bg-amber-500/20 hover:bg-amber-500/30 border border-amber-400/40 text-amber-100 inline-flex items-center gap-1 shrink-0"
              >
                <ExternalLink className="w-3 h-3" />
                <span>打开 Releases</span>
              </a>
            </div>
          )}
        </div>

        {/* Section 3: 1-Click Remote Connect Code */}
        <div
          data-testid="remote-connect-generator"
          className="rounded-xl bg-[#0F141F] border border-[#28354E] p-4 space-y-3"
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <Link2 className="w-4 h-4 text-[#5E9BFF]" />
              <span className="text-[13px] font-semibold text-white">
                远程电脑一键连接配置（复制连接码）
              </span>
            </div>
            <button
              type="button"
              data-testid="copy-remote-connect-code-btn"
              onClick={() => void handleCopyConnectCode()}
              disabled={!connectCodeResult.code}
              className="h-8 px-3 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-45 text-white text-[12px] font-semibold inline-flex items-center gap-1.5 cursor-pointer"
            >
              {copiedCode ? <Check className="w-3.5 h-3.5" /> : <Copy className="w-3.5 h-3.5" />}
              <span>{copiedCode ? '已复制连接码' : '复制连接码'}</span>
            </button>
          </div>

          <p className="text-[11.5px] text-[#8E9CB6] leading-relaxed">
            生成的 <code className="font-mono text-[#BFD6FF]">mmdvault://connect</code> 连接码包含站点地址及可选认证信息。
            在另一台电脑打开下载好的 Windows 客户端，进入「设置 → 导入连接码」粘贴即可自动完成配置。
          </p>

          <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
            <label className="space-y-1">
              <span className="text-[11px] text-[#98A7C2]">NAS 服务地址（自动填入当前站点）</span>
              <input
                type="text"
                value={connectUrl}
                onChange={(e) => setConnectUrl(e.target.value)}
                placeholder="https://vault.example.com"
                data-testid="connect-code-url-input"
                className="w-full h-8.5 px-2.5 rounded-lg bg-[#0A0E16] border border-[#283349] font-mono-num text-[12px] text-white focus:outline-none focus:border-[#4F8CFF]"
              />
            </label>

            <label className="space-y-1">
              <span className="text-[11px] text-[#98A7C2]">API Token（可选，推荐在账号安全页生成）</span>
              <div className="relative">
                <input
                  type={showToken ? 'text' : 'password'}
                  value={connectToken}
                  onChange={(e) => setConnectToken(e.target.value)}
                  placeholder="留空则仅打包地址"
                  data-testid="connect-code-token-input"
                  className="w-full h-8.5 pl-2.5 pr-8 rounded-lg bg-[#0A0E16] border border-[#283349] font-mono-num text-[12px] text-white focus:outline-none focus:border-[#4F8CFF]"
                />
                <button
                  type="button"
                  onClick={() => setShowToken((v) => !v)}
                  title={showToken ? '隐藏 Token' : '显示 Token'}
                  className="absolute right-2 top-1/2 -translate-y-1/2 text-[#7F8CA6] hover:text-white cursor-pointer"
                >
                  {showToken ? <EyeOff className="w-3.5 h-3.5" /> : <Eye className="w-3.5 h-3.5" />}
                </button>
              </div>
            </label>
          </div>

          <div className="space-y-2">
            <button
              type="button"
              onClick={() => setCfOpen((v) => !v)}
              className="text-[11.5px] text-[#9EB7E5] hover:text-white inline-flex items-center gap-1 cursor-pointer"
            >
              {cfOpen ? (
                <ChevronDown className="w-3.5 h-3.5" />
              ) : (
                <ChevronRight className="w-3.5 h-3.5" />
              )}
              <span>Cloudflare Access Service Token（可选，仅反代开启 Zero Trust 时需要）</span>
            </button>

            {cfOpen && (
              <div className="space-y-2 pl-2 border-l border-[#2B3B58]">
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
                  <input
                    type="text"
                    value={cfClientId}
                    onChange={(e) => setCfClientId(e.target.value)}
                    placeholder="CF-Access-Client-Id"
                    data-testid="connect-code-cf-id-input"
                    className="w-full h-8 px-2.5 rounded-lg bg-[#0A0E16] border border-[#283349] font-mono-num text-[11.5px] text-white"
                  />
                  <input
                    type="password"
                    value={cfClientSecret}
                    onChange={(e) => setCfClientSecret(e.target.value)}
                    placeholder="CF-Access-Client-Secret"
                    data-testid="connect-code-cf-secret-input"
                    className="w-full h-8 px-2.5 rounded-lg bg-[#0A0E16] border border-[#283349] font-mono-num text-[11.5px] text-white"
                  />
                </div>
                <div className="text-[11px] text-amber-200/85 flex items-start gap-1.5">
                  <ShieldAlert className="w-3.5 h-3.5 shrink-0 mt-0.5 text-amber-300" />
                  <span>
                    启用 Cloudflare Access 时，建议桌面端使用「Edge 镜像缓存模式」同步（由 Rust 后台携带 Service Token，缩略图与大文件均可离线正常加载）。
                  </span>
                </div>
              </div>
            )}
          </div>

          {(codeError || connectCodeResult.error) && (
            <div className="text-[11px] text-rose-300">
              {codeError || connectCodeResult.error}
            </div>
          )}

          {connectCodeResult.code && (
            <code
              data-testid="connect-code-preview"
              className="block w-full truncate rounded-lg bg-[#080B12] border border-[#1E283B] px-2.5 py-1.5 font-mono text-[10.5px] text-[#95B6F0] select-all"
            >
              {connectCodeResult.code}
            </code>
          )}
        </div>
      </div>
    </ModalShell>
  );
}
