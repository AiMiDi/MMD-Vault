import { useEffect, useState } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  Cloud,
  Database,
  Eye,
  EyeOff,
  HardDrive,
  Loader2,
  PlugZap,
  Settings,
  ShieldCheck,
} from 'lucide-react';
import type {
  AppSettings,
  NasTestResponse,
  VaultStats,
  VaultVerifyResponse,
} from '../../types/models';
import { formatBytes, formatDedupPercent } from '../../utils/format';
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
  onSave: (settings: AppSettings) => Promise<void>;
  onVerifyVault: () => Promise<void>;
  onTestNas: (remoteUrl: string, apiToken?: string) => Promise<void>;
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
  onSave,
  onVerifyVault,
  onTestNas,
}: SettingsModalProps) {
  const [form, setForm] = useState<AppSettings>(settings);
  const [showToken, setShowToken] = useState(false);

  useEffect(() => {
    if (open) {
      setForm(settings);
      setShowToken(false);
    }
  }, [open, settings]);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    await onSave(form);
  };

  return (
    <ModalShell
      open={open}
      onClose={onClose}
      title="仓库与软件设置"
      subtitle="配置工作区目录、去重仓库（支持本地磁盘与 NAS 共享路径）及外部 3D 软件"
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
            disabled={saving}
            className="h-8.5 px-4 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-50 text-[12.5px] font-semibold text-white flex items-center gap-1.5 transition cursor-pointer"
          >
            {saving && <Loader2 className="w-3.5 h-3.5 animate-spin" />}
            <span>{saving ? '保存中...' : '保存设置'}</span>
          </button>
        </>
      }
    >
      <form id="settings-form" onSubmit={handleSubmit} className="space-y-5">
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
              disabled={verifying}
              className="h-7.5 px-3 rounded-lg bg-[#1B2332] hover:bg-[#242F44] disabled:opacity-50 border border-[#32405A] text-[12px] font-medium text-[#B7D0FF] flex items-center gap-1.5 transition cursor-pointer"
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
              value={form.workspaceRoot}
              onChange={(e) => setForm({ ...form, workspaceRoot: e.target.value })}
              className="w-full h-9 px-3 rounded-lg bg-[#0F1218] border border-[#2A3140] font-mono-num text-[12.5px] text-white focus:outline-none focus:border-[#4F8CFF]"
            />
          </div>

          <div className="space-y-1.5">
            <label className="block text-[12px] font-medium text-[#C5CEDE]">
              去重仓库目录 (vaultRoot)
            </label>
            <input
              type="text"
              value={form.vaultRoot}
              onChange={(e) => setForm({ ...form, vaultRoot: e.target.value })}
              className="w-full h-9 px-3 rounded-lg bg-[#0F1218] border border-[#2A3140] font-mono-num text-[12.5px] text-white focus:outline-none focus:border-[#4F8CFF]"
            />
            <p className="text-[11px] text-[#7D879B]">
              支持本地高速磁盘或 NAS 共享目录（例如{' '}
              <code className="font-mono-num text-[#9EB7E5]">\\NAS\3DAssets\model-vault</code> 或{' '}
              <code className="font-mono-num text-[#9EB7E5]">Z:\model-vault</code>），仓库目录可整体迁移。
            </p>
          </div>
        </div>

        {/* ARM64 NAS Remote History Vault Section */}
        <div className="rounded-xl bg-[#0F131A] border border-[#253147] p-4 space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <Cloud className="w-4 h-4 text-[#5E9BFF]" />
              <span className="text-[13px] font-semibold text-[#EFF3FA]">
                NAS 远程历史仓库 (ARM64 Docker 联动)
              </span>
            </div>
            <button
              type="button"
              onClick={() =>
                void onTestNas(form.remoteVaultUrl ?? '', form.remoteApiToken ?? '')
              }
              disabled={testingNas || !(form.remoteVaultUrl ?? '').trim()}
              className="h-7.5 px-3 rounded-lg bg-[#1B2538] hover:bg-[#24324D] disabled:opacity-45 border border-[#32466B] text-[12px] font-medium text-[#B7D0FF] flex items-center gap-1.5 transition cursor-pointer"
            >
              {testingNas ? (
                <Loader2 className="w-3.5 h-3.5 animate-spin" />
              ) : (
                <PlugZap className="w-3.5 h-3.5 text-[#5E9BFF]" />
              )}
              <span>{testingNas ? '正在测试连接...' : '测试 NAS 连接'}</span>
            </button>
          </div>

          <p className="text-[11.5px] text-[#8E99AD] leading-relaxed">
            推荐工作流：本地 <code className="font-mono-num text-[#B5C6E4]">F:\blender</code>{' '}
            高速编辑，历史版本通过 BLAKE3 增量去重同步至 NAS（未改动贴图与模型块零重复上传）。留空则保持纯本地模式。
          </p>

          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <div className="space-y-1">
              <label className="block text-[12px] font-medium text-[#C5CEDE]">
                NAS 服务地址
              </label>
              <input
                type="text"
                value={form.remoteVaultUrl ?? ''}
                onChange={(e) => setForm({ ...form, remoteVaultUrl: e.target.value })}
                placeholder="http://192.168.1.100:17420"
                className="w-full h-9 px-3 rounded-lg bg-[#141923] border border-[#2A3346] font-mono-num text-[12px] text-white placeholder:text-[#5F697D] focus:outline-none focus:border-[#4F8CFF]"
              />
            </div>

            <div className="space-y-1">
              <label className="block text-[12px] font-medium text-[#C5CEDE]">
                访问令牌 (可选)
              </label>
              <div className="relative">
                <input
                  type={showToken ? 'text' : 'password'}
                  value={form.remoteApiToken ?? ''}
                  onChange={(e) => setForm({ ...form, remoteApiToken: e.target.value })}
                  placeholder="对应 NAS 的 MODEL_VAULT_API_TOKEN"
                  className="w-full h-9 pl-3 pr-9 rounded-lg bg-[#141923] border border-[#2A3346] font-mono-num text-[12px] text-white placeholder:text-[#5F697D] focus:outline-none focus:border-[#4F8CFF]"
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
              onChange={(e) => setForm({ ...form, autoPushToNas: e.target.checked })}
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
        </div>

        {/* External Software Paths */}
        <div className="space-y-3 pt-1">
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
                onChange={(e) => setForm({ ...form, blenderPath: e.target.value })}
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
                onChange={(e) => setForm({ ...form, pmxEditorPath: e.target.value })}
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
                onChange={(e) => setForm({ ...form, mdPath: e.target.value })}
                placeholder="C:\Program Files\Marvelous Designer\MarvelousDesigner.exe"
                className="w-full h-9 px-3 rounded-lg bg-[#0F1218] border border-[#2A3140] font-mono-num text-[12px] text-white focus:outline-none focus:border-[#4F8CFF]"
              />
            </div>
          </div>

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
              onChange={(e) => setForm({ ...form, autoSafetyBackup: e.target.checked })}
              className="w-4 h-4 accent-emerald-400 cursor-pointer"
            />
          </label>
        </div>
      </form>
    </ModalShell>
  );
}
