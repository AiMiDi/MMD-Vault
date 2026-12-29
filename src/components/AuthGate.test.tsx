import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { AuthGate } from './AuthGate';
import { AccountSecurityModal } from './modals/AccountSecurityModal';
import type { AuthStatusResponse } from '../types/models';

const baseStatus: AuthStatusResponse = {
  authRequired: true,
  authenticated: false,
  authMethod: 'none',
  needsSetup: false,
  setupRequiresApiToken: false,
  username: null,
  hasPasswordAccount: true,
  hasApiToken: true,
  hasEnvApiToken: false,
  hasDbApiToken: true,
  dbApiTokenPrefix: null,
  activeSessions: 0,
  mode: 'docker',
};

describe('AuthGate & AccountSecurityModal', () => {
  it('validates and completes first-time admin setup (including env API token check)', async () => {
    const onSetup = vi.fn().mockResolvedValue(undefined);
    const onLogin = vi.fn().mockResolvedValue(undefined);

    render(
      <AuthGate
        status={{
          ...baseStatus,
          needsSetup: true,
          setupRequiresApiToken: true,
          hasPasswordAccount: false,
          hasEnvApiToken: true,
        }}
        onSetup={onSetup}
        onLogin={onLogin}
      />,
    );

    fireEvent.change(screen.getByTestId('auth-username-input'), { target: { value: 'aimidi' } });
    fireEvent.change(screen.getByTestId('auth-password-input'), { target: { value: 'short' } });
    fireEvent.change(screen.getByTestId('auth-confirm-password-input'), {
      target: { value: 'short' },
    });
    fireEvent.click(screen.getByTestId('auth-submit-btn'));
    expect(screen.getByTestId('auth-error-alert')).toHaveTextContent('至少需要 8 位');
    expect(onSetup).not.toHaveBeenCalled();

    fireEvent.change(screen.getByTestId('auth-password-input'), {
      target: { value: 'StrongPass#2026' },
    });
    fireEvent.change(screen.getByTestId('auth-confirm-password-input'), {
      target: { value: 'StrongPass#2026' },
    });
    fireEvent.click(screen.getByTestId('auth-submit-btn'));
    expect(screen.getByTestId('auth-error-alert')).toHaveTextContent('MODEL_VAULT_API_TOKEN');
    expect(onSetup).not.toHaveBeenCalled();

    fireEvent.change(screen.getByTestId('auth-token-input'), {
      target: { value: 'env-init-secret' },
    });
    fireEvent.click(screen.getByTestId('auth-submit-btn'));

    await waitFor(() =>
      expect(onSetup).toHaveBeenCalledWith({
        username: 'aimidi',
        password: 'StrongPass#2026',
        apiToken: 'env-init-secret',
        rememberMe: true,
      }),
    );
  });

  it('supports password login, switching to API token login, and surfacing auth errors', async () => {
    const onLogin = vi
      .fn()
      .mockRejectedValueOnce(new Error('用户名或密码错误'))
      .mockResolvedValueOnce(undefined);

    render(<AuthGate status={baseStatus} onSetup={vi.fn()} onLogin={onLogin} />);

    fireEvent.change(screen.getByTestId('auth-username-input'), { target: { value: 'admin' } });
    fireEvent.change(screen.getByTestId('auth-password-input'), { target: { value: 'wrongpass' } });
    fireEvent.click(screen.getByTestId('auth-submit-btn'));

    await screen.findByText('用户名或密码错误');

    fireEvent.click(screen.getByRole('button', { name: 'API Token 登录' }));
    fireEvent.change(screen.getByTestId('auth-token-input'), {
      target: { value: 'mv_live_token_123456' },
    });
    fireEvent.click(screen.getByTestId('auth-submit-btn'));

    await waitFor(() =>
      expect(onLogin).toHaveBeenLastCalledWith({
        apiToken: 'mv_live_token_123456',
        rememberMe: true,
      }),
    );
  });

  it('allows changing password, rotating one-time API token, and logging out in AccountSecurityModal', async () => {
    const onChangePassword = vi.fn().mockResolvedValue(true);
    const onRotateApiToken = vi.fn().mockResolvedValue({
      token: 'mv_abcdef1234567890abcdef1234567890',
      prefix: 'mv_abcdef123',
      createdAt: '2026-12-24T00:00:00Z',
      hasEnvApiToken: false,
    });
    const onLogout = vi.fn().mockResolvedValue(undefined);
    const onClose = vi.fn();

    render(
      <AccountSecurityModal
        open={true}
        onClose={onClose}
        status={{
          ...baseStatus,
          authenticated: true,
          authMethod: 'session',
          username: 'admin',
          activeSessions: 2,
          dbApiTokenPrefix: 'mv_oldprefix',
        }}
        onChangePassword={onChangePassword}
        onRotateApiToken={onRotateApiToken}
        onRevokeApiToken={vi.fn().mockResolvedValue(true)}
        onRevokeOtherSessions={vi.fn().mockResolvedValue(true)}
        onLogout={onLogout}
      />,
    );

    fireEvent.change(screen.getByTestId('security-current-password-input'), {
      target: { value: 'OldPass#2026' },
    });
    fireEvent.change(screen.getByTestId('security-new-password-input'), {
      target: { value: 'NewPass#2026' },
    });
    fireEvent.change(screen.getByTestId('security-confirm-password-input'), {
      target: { value: 'NewPass#2026' },
    });
    fireEvent.click(screen.getByTestId('security-save-password-btn'));

    await waitFor(() =>
      expect(onChangePassword).toHaveBeenCalledWith({
        currentPassword: 'OldPass#2026',
        newPassword: 'NewPass#2026',
        newUsername: 'admin',
      }),
    );

    fireEvent.click(screen.getByTestId('security-rotate-token-btn'));
    const tokenBox = await screen.findByTestId('security-fresh-token-box');
    expect(tokenBox).toHaveTextContent('mv_abcdef1234567890abcdef1234567890');

    fireEvent.click(screen.getByTestId('auth-logout-btn'));
    await waitFor(() => expect(onLogout).toHaveBeenCalledTimes(1));
  });

  it('renders desktop NAS escape-hatch actions and CF_ACCESS_REQUIRED guidance on AuthGate', () => {
    const onOpenSettings = vi.fn();
    const onSwitchToLocal = vi.fn();

    render(
      <AuthGate
        status={baseStatus}
        desktopNasMode
        cfAccessBlocked
        remoteUrl="https://nas.example.com"
        onOpenSettings={onOpenSettings}
        onSwitchToLocal={onSwitchToLocal}
        onSetup={vi.fn()}
        onLogin={vi.fn()}
      />,
    );

    expect(screen.getByTestId('auth-cf-access-alert')).toHaveTextContent('CF_ACCESS_REQUIRED');
    expect(screen.getByTestId('auth-desktop-escape-hatch')).toHaveTextContent(
      'https://nas.example.com',
    );

    fireEvent.click(screen.getByTestId('auth-open-settings-btn'));
    expect(onOpenSettings).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByTestId('auth-switch-local-btn'));
    expect(onSwitchToLocal).toHaveBeenCalledTimes(1);
  });
});
