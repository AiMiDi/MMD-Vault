import { useEffect, useRef } from 'react';
import {
  ArrowUpCircle,
  BarChart3,
  Database,
  FolderGit2,
  HardDrive,
  Image as ImageIcon,
  Layers,
  MonitorDown,
  Music2,
  Plus,
  RefreshCw,
  Search,
  Server,
  ShieldCheck,
  Shirt,
  Sparkles,
  Wand2,
  X,
} from 'lucide-react';
import type { DataSourceMode } from '../api/vaultApi';
import type { LiveTransferStatus } from '../types/collab';
import type { AuthStatusResponse, QuickFilterKey, VaultStats } from '../types/models';
import { formatBytes, formatDedupPercent } from '../utils/format';
import { TransferStatusBar } from './TransferStatusBar';

export type MainViewKey =
  | 'library'
  | 'references'
  | 'parts'
  | 'media'
  | 'outfit'
  | 'workspace'
  | 'storage'
  | 'skills';

interface TopHeaderProps {
  activeView: MainViewKey;
  onChangeView: (view: MainViewKey) => void;
  workspacePendingCount?: number;
  referenceCount?: number;
  v2Enabled?: boolean;
  showDataSourceSwitcher?: boolean;
  dataSource?: DataSourceMode;
  remoteNasConfigured?: boolean;
  onChangeDataSource?: (mode: DataSourceMode) => void;
  searchQuery: string;
  onSearchChange: (value: string) => void;
  quickFilter: QuickFilterKey;
  onQuickFilterChange: (filter: QuickFilterKey) => void;
  stats: VaultStats;
  scanning: boolean;
  onScanWorkspace: () => void;
  onOpenSettings: () => void;
  onOpenSnapshot: () => void;
  canCreateSnapshot: boolean;
  authStatus?: AuthStatusResponse | null;
  onOpenAccountSecurity?: () => void;
  onOpenClientDownload?: () => void;
  desktopUpdateAvailable?: boolean;
  onOpenDesktopUpdate?: () => void;
  transfersEnabled?: boolean;
  onCancelJob?: (jobId: string) => Promise<void> | void;
  onLiveTransfersUpdate?: (status: LiveTransferStatus) => void;
}

const FILTER_CHIPS: Array<{ key: QuickFilterKey; label: string }> = [
  { key: 'all', label: '全部' },
  { key: 'hasPmx', label: '含 PMX' },
  { key: 'hasBlend', label: '含 Blend' },
  { key: 'missingCover', label: '待补图' },
  { key: 'releaseOnly', label: '仅正式版' },
  { key: 'hasSavePoints', label: '含 SavePoints' },
];

export function TopHeader({
  activeView,
  onChangeView,
  workspacePendingCount = 0,
  referenceCount = 0,
  v2Enabled = true,
  showDataSourceSwitcher = false,
  dataSource = 'local',
  remoteNasConfigured = false,
  onChangeDataSource,
  searchQuery,
  onSearchChange,
  quickFilter,
  onQuickFilterChange,
  stats,
  scanning,
  onScanWorkspace,
  onOpenSettings,
  onOpenSnapshot,
  canCreateSnapshot,
  authStatus,
  onOpenAccountSecurity,
  onOpenClientDownload,
  desktopUpdateAvailable = false,
  onOpenDesktopUpdate,
  transfersEnabled = false,
  onCancelJob,
  onLiveTransfersUpdate,
}: TopHeaderProps) {
  const searchInputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        searchInputRef.current?.focus();
        searchInputRef.current?.select();
      }
      if (e.key === 'Escape' && document.activeElement === searchInputRef.current) {
        if (searchQuery) {
          onSearchChange('');
        } else {
          searchInputRef.current?.blur();
        }
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [searchQuery, onSearchChange]);

  const dedupPct = formatDedupPercent(stats.dedupRatio);
  const savedLabel = formatBytes(stats.savedBytes);

  return (
    <header className="mv-header h-[60px] shrink-0 bg-[#14171D] border-b border-[#242934] px-3 flex items-center gap-2 select-none">
      {/* App Brand */}
      <div className="flex items-center gap-2.5 pr-2 shrink-0">
        <div className="w-8 h-8 rounded-lg bg-gradient-to-br from-[#23324D] to-[#151A24] border border-[#3B82F6]/35 flex items-center justify-center shadow-[0_0_16px_rgba(79,140,255,0.16)]">
          <svg
            viewBox="0 0 24 24"
            className="w-[18px] h-[18px]"
            fill="none"
            aria-hidden="true"
          >
            <path
              d="M12 2.75L20.25 7.4V16.6L12 21.25L3.75 16.6V7.4L12 2.75Z"
              stroke="#5E9BFF"
              strokeWidth="1.8"
              strokeLinejoin="round"
            />
            <path
              d="M12 12L20.25 7.4M12 12L3.75 7.4M12 12V21.25"
              stroke="#5E9BFF"
              strokeWidth="1.5"
              strokeLinejoin="round"
            />
            <circle cx="12" cy="12" r="2.1" fill="#F5B942" />
          </svg>
        </div>
        <div className="leading-tight">
          <div className="text-[14px] font-semibold tracking-tight text-[#F3F5F9]">
            MMD 资产库
          </div>
          <div className="text-[10px] text-[#7D8596] tracking-wide">
            {showDataSourceSwitcher && dataSource === 'nas'
              ? 'NAS 远端库'
              : 'MODEL VAULT'}
          </div>
        </div>
      </div>

      {/* Desktop Client 1-Click Data Source Switcher: 本地库 | NAS 库 (#196) */}
      {showDataSourceSwitcher && onChangeDataSource && (
        <div
          data-testid="data-source-switcher"
          className="flex items-center gap-0.5 bg-[#0F1115] p-1 rounded-lg border border-[#252C3A] shrink-0"
        >
          <button
            type="button"
            onClick={() => onChangeDataSource('local')}
            title="切换至本机本地仓库"
            className={`px-2 py-1 rounded-md text-[11px] font-medium flex items-center gap-1 whitespace-nowrap transition cursor-pointer ${
              dataSource === 'local'
                ? 'bg-[#253046] text-[#9CC0FF] shadow-[inset_0_0_0_1px_rgba(79,140,255,0.4)]'
                : 'text-[#8F98A8] hover:text-white hover:bg-[#191D26]'
            }`}
          >
            <HardDrive className="w-3 h-3 shrink-0" />
            <span>本地库</span>
          </button>
          <button
            type="button"
            onClick={() => onChangeDataSource('nas')}
            title={
              remoteNasConfigured
                ? '一键切换直连 NAS 远端历史仓库'
                : '尚未配置 NAS 地址，点击前往设置'
            }
            className={`px-2 py-1 rounded-md text-[11px] font-medium flex items-center gap-1 whitespace-nowrap transition cursor-pointer ${
              dataSource === 'nas'
                ? 'bg-emerald-500/20 text-emerald-300 shadow-[inset_0_0_0_1px_rgba(52,211,153,0.45)]'
                : 'text-[#8F98A8] hover:text-white hover:bg-[#191D26]'
            }`}
          >
            <Server className="w-3 h-3 shrink-0" />
            <span>NAS 库</span>
          </button>
        </div>
      )}

      {/* Primary View Switcher: 资产库 | 参考图 | 部件衣柜 | 动作音频 | 换装搭配 | 工作区 | 存储统计 */}
      <nav
        aria-label="主视图切换"
        className="flex items-center gap-0.5 bg-[#0F1115] p-1 rounded-lg border border-[#232833] shrink-0"
      >
        <button
          type="button"
          onClick={() => onChangeView('library')}
          className={`px-2 py-1 rounded-md text-[11.5px] font-medium flex items-center gap-1 whitespace-nowrap transition cursor-pointer ${
            activeView === 'library'
              ? 'bg-[#253046] text-[#9CC0FF] shadow-[inset_0_0_0_1px_rgba(79,140,255,0.4)]'
              : 'text-[#8F98A8] hover:text-white hover:bg-[#191D26]'
          }`}
        >
          <Layers className="w-3.5 h-3.5 shrink-0" />
          <span>资产库</span>
        </button>

        <button
          type="button"
          onClick={() => onChangeView('references')}
          disabled={!v2Enabled}
          title={v2Enabled ? '参考图与三视图库：角色设定、三视图水平镜像核对与双图对照' : '需要后端 /api/v2 支持'}
          className={`px-2 py-1 rounded-md text-[11.5px] font-medium flex items-center gap-1 whitespace-nowrap transition cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed ${
            activeView === 'references'
              ? 'bg-[#253046] text-[#9CC0FF] shadow-[inset_0_0_0_1px_rgba(79,140,255,0.4)]'
              : 'text-[#8F98A8] hover:text-white hover:bg-[#191D26]'
          }`}
        >
          <ImageIcon className="w-3.5 h-3.5 shrink-0" />
          <span>参考图</span>
          {referenceCount > 0 && (
            <span className="px-1 py-0.2 rounded-full bg-violet-500/25 text-violet-200 font-mono-num text-[10px]">
              {referenceCount}
            </span>
          )}
        </button>

        <button
          type="button"
          onClick={() => onChangeView('parts')}
          disabled={!v2Enabled}
          title={v2Enabled ? 'M4 部件衣柜：按槽位检索、人工纠偏分组与 L2 独立提取' : '需要后端 /api/v2 支持'}
          className={`px-2 py-1 rounded-md text-[11.5px] font-medium flex items-center gap-1 whitespace-nowrap transition cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed ${
            activeView === 'parts'
              ? 'bg-[#253046] text-[#9CC0FF] shadow-[inset_0_0_0_1px_rgba(79,140,255,0.4)]'
              : 'text-[#8F98A8] hover:text-white hover:bg-[#191D26]'
          }`}
        >
          <Shirt className="w-3.5 h-3.5 shrink-0" />
          <span>部件衣柜</span>
        </button>

        <button
          type="button"
          onClick={() => onChangeView('media')}
          disabled={!v2Enabled}
          title={v2Enabled ? 'M5 动作与音频工作室：多轨 VMD/WAV 配对、整数微秒对齐与波形预览' : '需要后端 /api/v2 支持'}
          className={`px-2 py-1 rounded-md text-[11.5px] font-medium flex items-center gap-1 whitespace-nowrap transition cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed ${
            activeView === 'media'
              ? 'bg-[#253046] text-[#9CC0FF] shadow-[inset_0_0_0_1px_rgba(79,140,255,0.4)]'
              : 'text-[#8F98A8] hover:text-white hover:bg-[#191D26]'
          }`}
        >
          <Music2 className="w-3.5 h-3.5 shrink-0" />
          <span>动作音频</span>
        </button>

        <button
          type="button"
          onClick={() => onChangeView('outfit')}
          disabled={!v2Enabled}
          title={v2Enabled ? 'M7-M9 换装搭配、兼容性校验、L2 原件包与 L3 装配台' : '需要后端 /api/v2 支持'}
          className={`px-2 py-1 rounded-md text-[11.5px] font-medium flex items-center gap-1 whitespace-nowrap transition cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed ${
            activeView === 'outfit'
              ? 'bg-[#253046] text-[#9CC0FF] shadow-[inset_0_0_0_1px_rgba(79,140,255,0.4)]'
              : 'text-[#8F98A8] hover:text-white hover:bg-[#191D26]'
          }`}
        >
          <Wand2 className="w-3.5 h-3.5 shrink-0" />
          <span>换装搭配</span>
        </button>

        <button
          type="button"
          onClick={() => onChangeView('workspace')}
          disabled={!v2Enabled}
          title={v2Enabled ? '切换至 M2W 个人工作区（待提交修改、暂存、释放本地空间）' : '需要后端 /api/v2 支持'}
          className={`px-2 py-1 rounded-md text-[11.5px] font-medium flex items-center gap-1 whitespace-nowrap transition cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed ${
            activeView === 'workspace'
              ? 'bg-[#253046] text-[#9CC0FF] shadow-[inset_0_0_0_1px_rgba(79,140,255,0.4)]'
              : 'text-[#8F98A8] hover:text-white hover:bg-[#191D26]'
          }`}
        >
          <FolderGit2 className="w-3.5 h-3.5 shrink-0" />
          <span>工作区</span>
          {workspacePendingCount > 0 && (
            <span className="px-1.5 py-0.2 rounded-full bg-amber-500/25 text-amber-300 font-mono-num text-[10px]">
              {workspacePendingCount}
            </span>
          )}
        </button>

        <button
          type="button"
          onClick={() => onChangeView('storage')}
          disabled={!v2Enabled}
          title={v2Enabled ? '查看 M3G 全局分块去重与跨角色存储统计' : '需要后端 /api/v2 支持'}
          className={`px-2 py-1 rounded-md text-[11.5px] font-medium flex items-center gap-1 whitespace-nowrap transition cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed ${
            activeView === 'storage'
              ? 'bg-[#253046] text-[#9CC0FF] shadow-[inset_0_0_0_1px_rgba(79,140,255,0.4)]'
              : 'text-[#8F98A8] hover:text-white hover:bg-[#191D26]'
          }`}
        >
          <BarChart3 className="w-3.5 h-3.5 shrink-0" />
          <span>存储统计</span>
        </button>

        <button
          type="button"
          onClick={() => onChangeView('skills')}
          title="技能与协作：NAS SQL 技能库、经验沉淀、URL MCP 接入与多地镜像同步"
          className={`px-2 py-1 rounded-md text-[11.5px] font-medium flex items-center gap-1 whitespace-nowrap transition cursor-pointer ${
            activeView === 'skills'
              ? 'bg-[#253046] text-[#9CC0FF] shadow-[inset_0_0_0_1px_rgba(79,140,255,0.4)]'
              : 'text-[#8F98A8] hover:text-white hover:bg-[#191D26]'
          }`}
        >
          <Sparkles className="w-3.5 h-3.5 shrink-0" />
          <span>技能与协作</span>
        </button>
      </nav>

      {/* Instant Search (only on Library view to keep header uncluttered) */}
      {activeView === 'library' && (
        <div className="relative flex-1 max-w-[310px] min-w-[130px]">
        <Search className="w-3.5 h-3.5 text-[#7A8294] absolute left-3 top-1/2 -translate-y-1/2 pointer-events-none" />
        <input
          ref={searchInputRef}
          type="text"
          value={searchQuery}
          onChange={(e) => onSearchChange(e.target.value)}
          placeholder="搜索模型、角色、标签…"
          className="w-full h-8 pl-8.5 pr-16 rounded-lg bg-[#0F1115] border border-[#282E3B] text-[12.5px] text-[#ECEEF2] placeholder:text-[#666E80] focus:outline-none focus:border-[#4F8CFF] focus:ring-2 focus:ring-[#4F8CFF]/20 transition"
        />
        {searchQuery ? (
          <button
            type="button"
            onClick={() => onSearchChange('')}
            title="清除搜索"
            className="absolute right-2 top-1/2 -translate-y-1/2 p-1 rounded text-[#858E9F] hover:text-white hover:bg-[#232834] transition"
          >
            <X className="w-3.5 h-3.5" />
          </button>
        ) : (
          <kbd className="absolute right-2 top-1/2 -translate-y-1/2 px-1.5 py-0.5 text-[10px] font-mono-num text-[#7E8799] bg-[#191D26] border border-[#2B3140] rounded">
            Ctrl+K
          </kbd>
        )}
        </div>
      )}

      {/* Quick Filter Chips */}
      {activeView === 'library' && (
        <select className="mv-filter" aria-label="快速筛选" value={quickFilter}
          onChange={e => onQuickFilterChange(e.target.value as QuickFilterKey)}>
          {FILTER_CHIPS.map(chip => <option key={chip.key} value={chip.key}>{chip.key === 'all' ? '全部类型' : chip.label}</option>)}
        </select>
      )}
      {activeView === 'library' && (
        <div className="mv-filter-chips hidden 2xl:flex items-center gap-1 bg-[#0F1115] p-1 rounded-lg border border-[#232833]">
          {FILTER_CHIPS.map((chip) => {
            const active = quickFilter === chip.key;
            return (
              <button
                key={chip.key}
                type="button"
                onClick={() => onQuickFilterChange(chip.key)}
                className={`px-2.5 py-1 rounded-md text-[11.5px] font-medium transition cursor-pointer ${
                  active
                    ? 'bg-[#253046] text-[#8AB4FF] shadow-[inset_0_0_0_1px_rgba(79,140,255,0.4)]'
                    : 'text-[#8F98A8] hover:text-[#E2E6EF] hover:bg-[#191D26]'
                }`}
              >
                {chip.label}
              </button>
            );
          })}
        </div>
      )}

      <div className="grow" />

      {/* Vault Deduplication Pill */}
      <button
        type="button"
        onClick={onOpenSettings}
        title="点击查看仓库去重健康状态与路径设置"
        className="hidden min-[1900px]:flex items-center gap-1.5 h-8 px-2.5 rounded-lg bg-[#171C24] hover:bg-[#1E2531] border border-[#283142] text-[11.5px] text-[#B8C2D4] transition cursor-pointer shrink-0"
      >
        <Database className="w-3.5 h-3.5 text-emerald-400" />
        <span className="font-mono-num">
          去重节省 <strong className="text-emerald-300 font-semibold">{dedupPct}</strong>
          <span className="mx-1 text-[#555E70]">·</span>
          <span className="text-[#DCE2EE]">{savedLabel}</span>
        </span>
      </button>

      {/* Scan Workspace */}
      {activeView === 'library' && <button
        type="button"
        onClick={onScanWorkspace}
        disabled={scanning}
        className="h-8 px-3 rounded-lg bg-[#1C212C] hover:bg-[#242B39] disabled:opacity-60 border border-[#2E3647] text-[12px] font-medium text-[#DCE2EE] flex items-center gap-1.5 transition cursor-pointer shrink-0"
      >
        <RefreshCw className={`w-3.5 h-3.5 text-[#8AB4FF] ${scanning ? 'animate-spin' : ''}`} />
        <span>{scanning ? '扫描中...' : '扫描工作区'}</span>
      </button>}

      {/* Primary Action: New Snapshot */}
      {canCreateSnapshot && <button
        type="button"
        onClick={onOpenSnapshot}
        disabled={!canCreateSnapshot}
        title={canCreateSnapshot ? '为当前选中模型创建新版本快照' : '请先在中间区域选择一个模型变体'}
        className="h-8 px-3.5 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] active:bg-[#3E7CF0] disabled:opacity-40 disabled:cursor-not-allowed text-[12px] font-semibold text-white flex items-center gap-1.5 shadow-[0_2px_10px_rgba(79,140,255,0.28)] transition cursor-pointer shrink-0"
      >
        <Plus className="w-3.5 h-3.5 stroke-[2.5]" />
        <span>新建版本</span>
      </button>}

      {/* Live Upload/Download Speed & Task Progress Center */}
      <TransferStatusBar
        enabled={transfersEnabled}
        onCancelJob={onCancelJob}
        onStatusUpdate={onLiveTransfersUpdate}
      />

      {/* Web Browser Mode: Windows Desktop Client Download Button */}
      {!showDataSourceSwitcher && onOpenClientDownload && (
        <button
          type="button"
          data-testid="header-client-download-btn"
          onClick={onOpenClientDownload}
          title="下载 Windows 桌面客户端并复制远程连接码"
          className="h-8 px-2.5 rounded-lg bg-[#172133] hover:bg-[#202F49] border border-[#2F466E] text-[11.5px] font-medium text-[#A9C9FF] flex items-center gap-1.5 transition cursor-pointer shrink-0 whitespace-nowrap"
        >
          <MonitorDown className="w-3.5 h-3.5 shrink-0" />
          <span>下载客户端</span>
        </button>
      )}

      {/* Desktop Tauri Mode: In-Place Self-Upgrade Button */}
      {showDataSourceSwitcher && onOpenDesktopUpdate && (
        <button
          type="button"
          data-testid="header-desktop-update-btn"
          onClick={onOpenDesktopUpdate}
          title={
            desktopUpdateAvailable
              ? '检测到桌面客户端新版本，点击原地升级并重启'
              : '检查桌面客户端更新或原地重装'
          }
          className={`h-8 px-2.5 rounded-lg border text-[11.5px] font-medium flex items-center gap-1.5 transition cursor-pointer shrink-0 whitespace-nowrap ${
            desktopUpdateAvailable
              ? 'bg-emerald-500/20 hover:bg-emerald-500/30 border-emerald-400/50 text-emerald-200 shadow-[0_0_12px_rgba(16,185,129,0.22)]'
              : 'bg-[#171C24] hover:bg-[#1E2531] border-[#283142] text-[#B8C2D4]'
          }`}
        >
          <ArrowUpCircle className="w-3.5 h-3.5 shrink-0" />
          <span>{desktopUpdateAvailable ? '有新版本 · 升级' : '检查更新'}</span>
        </button>
      )}

      {/* Account & Public Access Security Button */}
      {onOpenAccountSecurity && authStatus && (
        <button
          type="button"
          data-testid="header-account-security-btn"
          onClick={onOpenAccountSecurity}
          title={
            authStatus.authMethod === 'lan_bypass'
              ? authStatus.hasPasswordAccount
                ? '内网免登中（外网访问已受密码保护），点击管理账号与 Token'
                : '内网免登中，建议先设置外网管理员密码再开放 IPv6 访问'
              : authStatus.authRequired
                ? `账号与公网安全（已登录：${authStatus.username ?? '管理员'}）`
                : '账号与公网安全设置'
          }
          className={`h-8 px-2.5 rounded-lg border text-[11.5px] font-medium flex items-center gap-1.5 transition cursor-pointer shrink-0 ${
            authStatus.authMethod === 'lan_bypass' && !authStatus.hasPasswordAccount
              ? 'bg-amber-500/14 hover:bg-amber-500/22 border-amber-400/45 text-amber-200'
              : authStatus.authRequired
                ? 'bg-emerald-500/12 hover:bg-emerald-500/20 border-emerald-500/35 text-emerald-200'
                : 'bg-[#171C24] hover:bg-[#1E2531] border-[#283142] text-[#B8C2D4]'
          }`}
        >
          <ShieldCheck className="w-3.5 h-3.5 shrink-0" />
          <span className="hidden xl:inline">
            {authStatus.authMethod === 'lan_bypass'
              ? authStatus.hasPasswordAccount
                ? '内网免登'
                : '设外网密码'
              : authStatus.authRequired
                ? (authStatus.username ?? '已登录')
                : '安全'}
          </span>
        </button>
      )}
    </header>
  );
}
