import { useEffect, useState } from 'react';
import {
  Check,
  Copy,
  KeyRound,
  Link2,
  Loader2,
  LogOut,
  RefreshCw,
  Shield,
  ShieldAlert,
  Trash2,
} from 'lucide-react';
import { ModalShell } from './ModalShell';
import { getLocalDesktopApiBaseUrl } from '../../api/vaultApi';
import { copyTextToClipboard } from '../../utils/aiRef';
import { encodeRemoteConnectCode } from '../../utils/remoteConnect';
import type {
  AuthChangePasswordRequest,
  AuthRotateApiTokenResponse,
  AuthStatusResponse,
} from '../../types/models';

interface AccountSecurityModalProps {
  open: boolean;
  onClose: () => void;
  status: AuthStatusResponse | null;
  onChangePassword: (req: AuthChangePasswordRequest) => Promise<boolean>;
  onRotateApiToken: () => Promise<AuthRotateApiTokenResponse | null>;
  onRevokeApiToken: () => Promise<boolean>;
  onRevokeOtherSessions: () => Promise<boolean>;
  onLogout: () => Promise<void>;
}

export function AccountSecurityModal({
  open,
  onClose,
  status,
  onChangePassword,
  onRotateApiToken,
  onRevokeApiToken,
  onRevokeOtherSessions,
  onLogout,
}: AccountSecurityModalProps) {
  const [newUsername, setNewUsername] = useState(status?.username ?? 'admin');
  const [currentPassword, setCurrentPassword] = useState('');
  const [newPassword, setNewPassword] = useState('');
  const [confirmPassword, setConfirmPassword] = useState('');
  const [savingPassword, setSavingPassword] = useState(false);
  const [passwordError, setPasswordError] = useState('');

  const [rotatingToken, setRotatingToken] = useState(false);
  const [revokingToken, setRevokingToken] = useState(false);
  const [revokingSessions, setRevokingSessions] = useState(false);
  const [loggingOut, setLoggingOut] = useState(false);
  const [freshToken, setFreshToken] = useState<string | null>(null);
  const [copiedToken, setCopiedToken] = useState(false);
  const [copiedConnectCode, setCopiedConnectCode] = useState(false);

  useEffect(() => {
    if (open) {
      setNewUsername(status?.username ?? 'admin');
      setCurrentPassword('');
      setNewPassword('');
      setConfirmPassword('');
      setPasswordError('');
      setFreshToken(null);
      setCopiedToken(false);
      setCopiedConnectCode(false);
    }
  }, [open, status?.username]);

  const hasPassword = Boolean(status?.hasPasswordAccount);

  const handlePasswordSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (savingPassword) return;
    setPasswordError('');
    if (hasPassword && !currentPassword) {
      setPasswordError('请输入当前密码');
      return;
    }
    if (newPassword.length < 8) {
      setPasswordError('新密码至少需要 8 位字符');
      return;
    }
    if (newPassword !== confirmPassword) {
      setPasswordError('两次输入的新密码不一致');
      return;
    }
    setSavingPassword(true);
    try {
      const ok = await onChangePassword({
        currentPassword: hasPassword ? currentPassword : undefined,
        newPassword,
        newUsername: newUsername.trim() || undefined,
      });
      if (ok) {
        setCurrentPassword('');
        setNewPassword('');
        setConfirmPassword('');
      }
    } catch (err) {
      setPasswordError(err instanceof Error ? err.message : String(err));
    } finally {
      setSavingPassword(false);
    }
  };

  const handleRotate = async () => {
    if (rotatingToken) return;
    setRotatingToken(true);
    try {
      const res = await onRotateApiToken();
      if (res?.token) {
        setFreshToken(res.token);
        setCopiedToken(false);
      }
    } finally {
      setRotatingToken(false);
    }
  };

  const handleCopyFreshToken = async () => {
    if (!freshToken) return;
    const ok = await copyTextToClipboard(freshToken);
    if (ok) {
      setCopiedToken(true);
      window.setTimeout(() => setCopiedToken(false), 2000);
    }
  };

  const handleCopyConnectCode = async () => {
    if (!freshToken) return;
    const origin =
      typeof window !== 'undefined' && window.location?.origin
        ? window.location.origin
        : getLocalDesktopApiBaseUrl();
    try {
      const code = encodeRemoteConnectCode({ url: origin, token: freshToken });
      const ok = await copyTextToClipboard(code);
      if (ok) {
        setCopiedConnectCode(true);
        window.setTimeout(() => setCopiedConnectCode(false), 2000);
      }
    } catch {
      // ignore invalid origin
    }
  };

  return (
    <ModalShell
      open={open}
      onClose={onClose}
      title="账号与公网访问安全"
      maxWidthClass="max-w-xl"
    >
      <div
        data-testid="account-security-modal"
        className="space-y-5 text-[12.5px] text-[#CBD4E6]"
      >
        {/* Status summary */}
        <div className="rounded-xl bg-[#0F131C] border border-[#242D40] p-3.5 flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-2.5">
            <Shield className="w-5 h-5 text-emerald-400 shrink-0" />
            <div>
              <div className="text-[13px] font-semibold text-[#F0F4FB]">
                {status?.username ? `当前管理员：${status.username}` : '管理员安全配置'}
              </div>
              <div className="text-[11.5px] text-[#8A97B0] mt-0.5">
                {status?.authMethod === 'lan_bypass'
                  ? status.hasPasswordAccount
                    ? `内网直连免登 · 外网/反代强制登录已就绪 · 活跃外网会话 ${status.activeSessions} 个`
                    : '内网直连免登 · 尚未设置外网管理员密码（开放 IPv6 反代前请先在下方设置）'
                  : status?.authRequired
                    ? `登录保护已启用 · 活跃会话 ${status.activeSessions} 个 · 模式 ${status.mode}`
                    : '当前为本机免密模式（设置密码后将启用登录保护）'}
              </div>
            </div>
          </div>

          {status?.authRequired && (
            <div className="flex items-center gap-2">
              <button
                type="button"
                disabled={revokingSessions}
                onClick={async () => {
                  setRevokingSessions(true);
                  try {
                    await onRevokeOtherSessions();
                  } finally {
                    setRevokingSessions(false);
                  }
                }}
                className="h-8 px-2.5 rounded-lg bg-[#1A2130] hover:bg-[#232D42] border border-[#2D384F] text-[11.5px] text-[#C8D3E8] cursor-pointer"
              >
                下线其他设备
              </button>
              {status.authMethod !== 'lan_bypass' && (
                <button
                  type="button"
                  data-testid="auth-logout-btn"
                  disabled={loggingOut}
                  onClick={async () => {
                    setLoggingOut(true);
                    try {
                      await onLogout();
                      onClose();
                    } finally {
                      setLoggingOut(false);
                    }
                  }}
                  className="h-8 px-2.5 rounded-lg bg-rose-500/15 hover:bg-rose-500/25 border border-rose-500/40 text-[11.5px] text-rose-200 flex items-center gap-1 cursor-pointer"
                >
                  <LogOut className="w-3.5 h-3.5" />
                  <span>退出登录</span>
                </button>
              )}
            </div>
          )}
        </div>

        {/* Password Update / Setup */}
        <form onSubmit={handlePasswordSubmit} className="space-y-3">
          <div className="text-[13px] font-semibold text-[#EDF2FA] flex items-center gap-1.5">
            <ShieldAlert className="w-4 h-4 text-[#5E9BFF]" />
            <span>{hasPassword ? '修改管理员账号 / 密码' : '启用管理员密码登录'}</span>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <label className="block space-y-1">
              <span className="text-[11.5px] text-[#8E9BB4]">管理员用户名</span>
              <input
                type="text"
                value={newUsername}
                onChange={(e) => setNewUsername(e.target.value)}
                aria-label="安全设置用户名"
                className="w-full h-8.5 px-3 rounded-lg bg-[#0D1016] border border-[#283145] text-[12.5px] text-white focus:outline-none focus:border-[#4F8CFF]"
              />
            </label>
            {hasPassword && (
              <label className="block space-y-1">
                <span className="text-[11.5px] text-[#8E9BB4]">当前密码</span>
                <input
                  type="password"
                  value={currentPassword}
                  onChange={(e) => setCurrentPassword(e.target.value)}
                  aria-label="当前密码"
                  data-testid="security-current-password-input"
                  className="w-full h-8.5 px-3 rounded-lg bg-[#0D1016] border border-[#283145] text-[12.5px] text-white focus:outline-none focus:border-[#4F8CFF]"
                />
              </label>
            )}
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <label className="block space-y-1">
              <span className="text-[11.5px] text-[#8E9BB4]">新密码（至少 8 位）</span>
              <input
                type="password"
                value={newPassword}
                onChange={(e) => setNewPassword(e.target.value)}
                aria-label="新密码"
                data-testid="security-new-password-input"
                className="w-full h-8.5 px-3 rounded-lg bg-[#0D1016] border border-[#283145] text-[12.5px] text-white focus:outline-none focus:border-[#4F8CFF]"
              />
            </label>
            <label className="block space-y-1">
              <span className="text-[11.5px] text-[#8E9BB4]">确认新密码</span>
              <input
                type="password"
                value={confirmPassword}
                onChange={(e) => setConfirmPassword(e.target.value)}
                aria-label="确认新密码"
                data-testid="security-confirm-password-input"
                className="w-full h-8.5 px-3 rounded-lg bg-[#0D1016] border border-[#283145] text-[12.5px] text-white focus:outline-none focus:border-[#4F8CFF]"
              />
            </label>
          </div>

          {passwordError && (
            <div
              role="alert"
              className="rounded-lg bg-rose-500/12 border border-rose-500/40 px-3 py-2 text-[11.5px] text-rose-200"
            >
              {passwordError}
            </div>
          )}

          <div className="flex justify-end">
            <button
              type="submit"
              disabled={savingPassword}
              data-testid="security-save-password-btn"
              className="h-8.5 px-3.5 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-50 text-white text-[12px] font-semibold flex items-center gap-1.5 cursor-pointer"
            >
              {savingPassword && <Loader2 className="w-3.5 h-3.5 animate-spin" />}
              <span>{hasPassword ? '更新密码并下线其他设备' : '保存密码并开启登录保护'}</span>
            </button>
          </div>
        </form>

        {/* API Token Management for PC Sync & MCP */}
        <div className="pt-4 border-t border-[#222938] space-y-3">
          <div className="flex items-center justify-between gap-2">
            <div className="text-[13px] font-semibold text-[#EDF2FA] flex items-center gap-1.5">
              <KeyRound className="w-4 h-4 text-amber-300" />
              <span>API Token（PC 桌面同步 / MCP 专用）</span>
            </div>
            <div className="flex items-center gap-1.5">
              <button
                type="button"
                disabled={rotatingToken}
                data-testid="security-rotate-token-btn"
                onClick={() => void handleRotate()}
                className="h-8 px-2.5 rounded-lg bg-[#1E2B44] hover:bg-[#273858] border border-[#385282] text-[11.5px] font-medium text-[#A8CAFF] flex items-center gap-1.5 cursor-pointer"
              >
                {rotatingToken ? (
                  <Loader2 className="w-3.5 h-3.5 animate-spin" />
                ) : (
                  <RefreshCw className="w-3.5 h-3.5" />
                )}
                <span>{status?.hasDbApiToken ? '轮换 API Token' : '生成 API Token'}</span>
              </button>
              {status?.hasDbApiToken && (
                <button
                  type="button"
                  disabled={revokingToken}
                  onClick={async () => {
                    setRevokingToken(true);
                    try {
                      await onRevokeApiToken();
                      setFreshToken(null);
                    } finally {
                      setRevokingToken(false);
                    }
                  }}
                  className="h-8 px-2.5 rounded-lg bg-rose-500/12 hover:bg-rose-500/22 border border-rose-500/35 text-[11.5px] text-rose-200 flex items-center gap-1 cursor-pointer"
                >
                  <Trash2 className="w-3.5 h-3.5" />
                  <span>撤销</span>
                </button>
              )}
            </div>
          </div>

          <p className="text-[11.5px] text-[#8B97AF] leading-relaxed">
            网页浏览使用 HttpOnly Cookie 自动鉴权；PC 客户端「NAS 远程历史仓库」与 MCP 工具可使用此 Token
            通过 <code className="font-mono text-[#CBD6EC]">X-Vault-Token</code> 请求头认证。
            {status?.hasEnvApiToken && (
              <span className="text-amber-200/90 ml-1">
                （当前容器同时配置了环境变量 MODEL_VAULT_API_TOKEN，两者均可鉴权）
              </span>
            )}
          </p>

          {status?.hasDbApiToken && !freshToken && (
            <div className="rounded-lg bg-[#0E121A] border border-[#252E42] px-3 py-2 text-[11.5px] text-[#B8C4DA] font-mono">
              已启用动态 API Token：{status.dbApiTokenPrefix}••••••••（点击「轮换」可重新签发）
            </div>
          )}

          {freshToken && (
            <div
              data-testid="security-fresh-token-box"
              className="rounded-xl bg-emerald-500/10 border border-emerald-400/40 p-3 space-y-2"
            >
              <div className="text-[11.5px] font-medium text-emerald-200">
                新 API Token 已生成（仅展示这一次，请立即复制到 PC 客户端或 MCP 配置）：
              </div>
              <div className="flex items-center gap-2">
                <code className="flex-1 min-w-0 truncate rounded-lg bg-[#0A0D13] border border-emerald-400/30 px-2.5 py-1.5 font-mono text-[11.5px] text-emerald-100 select-all">
                  {freshToken}
                </code>
                <button
                  type="button"
                  onClick={() => void handleCopyFreshToken()}
                  className="h-8 px-2.5 rounded-lg bg-emerald-500/20 hover:bg-emerald-500/30 border border-emerald-400/45 text-[11.5px] text-emerald-100 flex items-center gap-1 cursor-pointer shrink-0"
                >
                  {copiedToken ? <Check className="w-3.5 h-3.5" /> : <Copy className="w-3.5 h-3.5" />}
                  <span>{copiedToken ? '已复制' : '复制'}</span>
                </button>
                <button
                  type="button"
                  data-testid="security-copy-connect-code-btn"
                  onClick={() => void handleCopyConnectCode()}
                  className="h-8 px-2.5 rounded-lg bg-[#203252] hover:bg-[#294068] border border-[#4F8CFF]/50 text-[11.5px] text-[#C6DCFF] flex items-center gap-1 cursor-pointer shrink-0"
                >
                  {copiedConnectCode ? (
                    <Check className="w-3.5 h-3.5 text-emerald-300" />
                  ) : (
                    <Link2 className="w-3.5 h-3.5" />
                  )}
                  <span>{copiedConnectCode ? '已复制连接码' : '复制远程连接码'}</span>
                </button>
              </div>
            </div>
          )}
        </div>
      </div>
    </ModalShell>
  );
}
