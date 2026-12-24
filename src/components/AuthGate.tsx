import { useState } from 'react';
import {
  AlertCircle,
  Eye,
  EyeOff,
  KeyRound,
  Loader2,
  Lock,
  ShieldCheck,
  UserRound,
} from 'lucide-react';
import type { AuthLoginRequest, AuthSetupRequest, AuthStatusResponse } from '../types/models';

interface AuthGateProps {
  status: AuthStatusResponse;
  notice?: string | null;
  onSetup: (req: AuthSetupRequest) => Promise<void>;
  onLogin: (req: AuthLoginRequest) => Promise<void>;
}

export function AuthGate({ status, notice, onSetup, onLogin }: AuthGateProps) {
  const isSetup = status.needsSetup;
  const defaultTab: 'password' | 'token' =
    !isSetup && !status.hasPasswordAccount && status.hasApiToken ? 'token' : 'password';

  const [loginTab, setLoginTab] = useState<'password' | 'token'>(defaultTab);
  const [username, setUsername] = useState(isSetup ? 'admin' : '');
  const [password, setPassword] = useState('');
  const [confirmPassword, setConfirmPassword] = useState('');
  const [apiToken, setApiToken] = useState('');
  const [rememberMe, setRememberMe] = useState(true);
  const [showPassword, setShowPassword] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState('');

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (submitting) return;
    setError('');

    if (isSetup) {
      const cleanUser = username.trim();
      if (!cleanUser) {
        setError('请输入管理员用户名');
        return;
      }
      if (password.length < 8) {
        setError('管理员密码至少需要 8 位字符');
        return;
      }
      if (password !== confirmPassword) {
        setError('两次输入的密码不一致');
        return;
      }
      if (status.setupRequiresApiToken && !apiToken.trim()) {
        setError('当前容器已启用 MODEL_VAULT_API_TOKEN，请填写该 Token 完成首次核验');
        return;
      }
      setSubmitting(true);
      try {
        await onSetup({
          username: cleanUser,
          password,
          apiToken: apiToken.trim() || undefined,
          rememberMe,
        });
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
      } finally {
        setSubmitting(false);
      }
      return;
    }

    if (loginTab === 'token') {
      if (!apiToken.trim()) {
        setError('请输入 API Token');
        return;
      }
      setSubmitting(true);
      try {
        await onLogin({ apiToken: apiToken.trim(), rememberMe });
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
      } finally {
        setSubmitting(false);
      }
      return;
    }

    if (!username.trim() || !password) {
      setError('请输入用户名和密码');
      return;
    }
    setSubmitting(true);
    try {
      await onLogin({
        username: username.trim(),
        password,
        rememberMe,
      });
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div
      data-testid="auth-gate"
      className="min-h-screen w-screen bg-[#0D1016] text-[#ECEEF2] flex items-center justify-center p-4"
    >
      <div className="w-full max-w-md rounded-2xl bg-[#141822] border border-[#262E3F] shadow-[0_24px_60px_rgba(0,0,0,0.55)] overflow-hidden">
        {/* Header */}
        <div className="px-6 pt-6 pb-5 border-b border-[#222938] bg-gradient-to-b from-[#1A2131] to-[#141822]">
          <div className="flex items-center gap-3">
            <div className="w-10 h-10 rounded-xl bg-gradient-to-br from-[#273C63] to-[#161E2E] border border-[#4F8CFF]/45 flex items-center justify-center shadow-[0_0_20px_rgba(79,140,255,0.2)]">
              {isSetup ? (
                <ShieldCheck className="w-5 h-5 text-[#7CB2FF]" />
              ) : (
                <Lock className="w-5 h-5 text-[#7CB2FF]" />
              )}
            </div>
            <div>
              <h1 className="text-[16px] font-semibold text-[#F4F7FC] tracking-tight">
                {isSetup ? '首次安全初始化 · Model Vault' : '登录 Model Vault'}
              </h1>
              <p className="text-[12px] text-[#8E9BB4] mt-0.5">
                {isSetup
                  ? '请先创建管理员账号密码，保护你的 3D 模型与参考图库'
                  : '认证通过后将签发 HttpOnly 安全会话 Cookie'}
              </p>
            </div>
          </div>
        </div>

        {/* Body */}
        <form onSubmit={handleSubmit} className="p-6 space-y-4">
          {notice && (
            <div
              role="status"
              className="rounded-xl bg-amber-500/12 border border-amber-400/35 px-3.5 py-2.5 text-[12px] text-amber-200 flex items-start gap-2"
            >
              <AlertCircle className="w-4 h-4 shrink-0 mt-0.5 text-amber-300" />
              <span>{notice}</span>
            </div>
          )}

          {isSetup && (
            <div className="rounded-xl bg-[#111724] border border-[#293855] px-3.5 py-2.5 text-[11.5px] text-[#A9BEDF] leading-relaxed">
              建议在内网完成管理员初始化后再开放公网 IPv6 访问。忘记密码时，可通过容器环境变量{' '}
              <code className="font-mono text-[#D6E4FF]">MODEL_VAULT_AUTH_PASSWORD</code> 临时重置。
            </div>
          )}

          {!isSetup && status.hasPasswordAccount && status.hasApiToken && (
            <div className="grid grid-cols-2 gap-1 p-1 rounded-xl bg-[#0D1017] border border-[#232A39]">
              <button
                type="button"
                onClick={() => {
                  setLoginTab('password');
                  setError('');
                }}
                className={`h-8 rounded-lg text-[12px] font-medium transition cursor-pointer ${
                  loginTab === 'password'
                    ? 'bg-[#22314C] text-[#A8C9FF] shadow-[inset_0_0_0_1px_rgba(79,140,255,0.45)]'
                    : 'text-[#8D98AE] hover:text-white'
                }`}
              >
                账号密码登录
              </button>
              <button
                type="button"
                onClick={() => {
                  setLoginTab('token');
                  setError('');
                }}
                className={`h-8 rounded-lg text-[12px] font-medium transition cursor-pointer ${
                  loginTab === 'token'
                    ? 'bg-[#22314C] text-[#A8C9FF] shadow-[inset_0_0_0_1px_rgba(79,140,255,0.45)]'
                    : 'text-[#8D98AE] hover:text-white'
                }`}
              >
                API Token 登录
              </button>
            </div>
          )}

          {(isSetup || loginTab === 'password') && (
            <>
              <label className="block space-y-1.5">
                <span className="text-[12px] font-medium text-[#C5D0E4]">管理员用户名</span>
                <div className="relative">
                  <UserRound className="w-4 h-4 text-[#6E7B94] absolute left-3 top-1/2 -translate-y-1/2 pointer-events-none" />
                  <input
                    type="text"
                    autoComplete="username"
                    autoFocus
                    value={username}
                    onChange={(e) => setUsername(e.target.value)}
                    placeholder="例如：admin"
                    aria-label="管理员用户名"
                    data-testid="auth-username-input"
                    className="w-full h-10 pl-9.5 pr-3 rounded-xl bg-[#0D1016] border border-[#293245] text-[13px] text-white placeholder:text-[#5F6B82] focus:outline-none focus:border-[#4F8CFF]"
                  />
                </div>
              </label>

              <label className="block space-y-1.5">
                <span className="text-[12px] font-medium text-[#C5D0E4]">
                  {isSetup ? '设置强密码（至少 8 位）' : '登录密码'}
                </span>
                <div className="relative">
                  <Lock className="w-4 h-4 text-[#6E7B94] absolute left-3 top-1/2 -translate-y-1/2 pointer-events-none" />
                  <input
                    type={showPassword ? 'text' : 'password'}
                    autoComplete={isSetup ? 'new-password' : 'current-password'}
                    value={password}
                    onChange={(e) => setPassword(e.target.value)}
                    placeholder={isSetup ? '建议包含大小写字母、数字与符号' : '输入管理员密码'}
                    aria-label={isSetup ? '设置管理员密码' : '登录密码'}
                    data-testid="auth-password-input"
                    className="w-full h-10 pl-9.5 pr-10 rounded-xl bg-[#0D1016] border border-[#293245] text-[13px] text-white placeholder:text-[#5F6B82] focus:outline-none focus:border-[#4F8CFF]"
                  />
                  <button
                    type="button"
                    onClick={() => setShowPassword((v) => !v)}
                    aria-label={showPassword ? '隐藏密码' : '显示密码'}
                    className="absolute right-2.5 top-1/2 -translate-y-1/2 p-1 text-[#7D89A0] hover:text-white cursor-pointer"
                  >
                    {showPassword ? <EyeOff className="w-4 h-4" /> : <Eye className="w-4 h-4" />}
                  </button>
                </div>
              </label>
            </>
          )}

          {isSetup && (
            <label className="block space-y-1.5">
              <span className="text-[12px] font-medium text-[#C5D0E4]">确认密码</span>
              <div className="relative">
                <Lock className="w-4 h-4 text-[#6E7B94] absolute left-3 top-1/2 -translate-y-1/2 pointer-events-none" />
                <input
                  type={showPassword ? 'text' : 'password'}
                  autoComplete="new-password"
                  value={confirmPassword}
                  onChange={(e) => setConfirmPassword(e.target.value)}
                  placeholder="再次输入管理员密码"
                  aria-label="确认管理员密码"
                  data-testid="auth-confirm-password-input"
                  className="w-full h-10 pl-9.5 pr-3 rounded-xl bg-[#0D1016] border border-[#293245] text-[13px] text-white placeholder:text-[#5F6B82] focus:outline-none focus:border-[#4F8CFF]"
                />
              </div>
            </label>
          )}

          {((isSetup && status.setupRequiresApiToken) || (!isSetup && loginTab === 'token')) && (
            <label className="block space-y-1.5">
              <span className="text-[12px] font-medium text-[#C5D0E4]">
                {isSetup ? '当前容器 API Token 核验' : 'API Token'}
              </span>
              <div className="relative">
                <KeyRound className="w-4 h-4 text-[#6E7B94] absolute left-3 top-1/2 -translate-y-1/2 pointer-events-none" />
                <input
                  type="password"
                  autoComplete="off"
                  value={apiToken}
                  onChange={(e) => setApiToken(e.target.value)}
                  placeholder={
                    isSetup
                      ? '输入 docker 环境变量中的 MODEL_VAULT_API_TOKEN'
                      : '输入 MODEL_VAULT_API_TOKEN 或 mv_... 动态令牌'
                  }
                  aria-label="API Token"
                  data-testid="auth-token-input"
                  className="w-full h-10 pl-9.5 pr-3 rounded-xl bg-[#0D1016] border border-[#293245] text-[13px] text-white placeholder:text-[#5F6B82] focus:outline-none focus:border-[#4F8CFF]"
                />
              </div>
            </label>
          )}

          <label className="flex items-center gap-2 text-[12px] text-[#9BA6BC] cursor-pointer select-none">
            <input
              type="checkbox"
              checked={rememberMe}
              onChange={(e) => setRememberMe(e.target.checked)}
              className="accent-[#4F8CFF] cursor-pointer"
            />
            <span>在此设备保持登录（30 天免重复输入）</span>
          </label>

          {error && (
            <div
              role="alert"
              data-testid="auth-error-alert"
              className="rounded-xl bg-rose-500/12 border border-rose-500/40 px-3.5 py-2.5 text-[12px] text-rose-200 flex items-start gap-2"
            >
              <AlertCircle className="w-4 h-4 shrink-0 mt-0.5 text-rose-300" />
              <span>{error}</span>
            </div>
          )}

          <button
            type="submit"
            disabled={submitting}
            data-testid="auth-submit-btn"
            className="w-full h-10 rounded-xl bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-50 text-white text-[13px] font-semibold flex items-center justify-center gap-2 shadow-[0_6px_22px_rgba(79,140,255,0.3)] transition cursor-pointer"
          >
            {submitting ? (
              <Loader2 className="w-4 h-4 animate-spin" />
            ) : isSetup ? (
              <ShieldCheck className="w-4 h-4" />
            ) : (
              <Lock className="w-4 h-4" />
            )}
            <span>
              {submitting
                ? '正在验证…'
                : isSetup
                  ? '完成初始化并进入仓库'
                  : '安全登录'}
            </span>
          </button>
        </form>
      </div>
    </div>
  );
}
