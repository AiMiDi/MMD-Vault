import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  resetDesktopLocalApiBaseUrlForTests,
  setActiveDataSource,
  setRemoteSourceConfig,
  setStoredWebApiToken,
  vaultApi,
} from '../vaultApi';

function mockJsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  });
}

describe('vaultApi.deleteVariant', () => {
  const fetchMock = vi.fn<typeof fetch>();

  beforeEach(() => {
    fetchMock.mockReset();
    vi.stubGlobal('fetch', fetchMock);
    setStoredWebApiToken('');
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    setStoredWebApiToken('');
    setActiveDataSource('local');
    setRemoteSourceConfig('', '');
    resetDesktopLocalApiBaseUrlForTests();
    delete window.__TAURI_INTERNALS__;
  });

  it('sends DELETE /api/variants/:id?force=true|false and normalizes response', async () => {
    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({
        deleted: true,
        variantId: 'var/special id',
        reclaimedBytes: 4096,
        removedBlobs: 3,
        removedChunks: 7,
      }),
    );

    const res = await vaultApi.deleteVariant('var/special id');
    expect(fetchMock).toHaveBeenCalledTimes(1);
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/variants/var%2Fspecial%20id?force=true');
    expect(init?.method).toBe('DELETE');
    expect(res).toEqual({
      deleted: true,
      variantId: 'var/special id',
      reclaimedBytes: 4096,
      removedBlobs: 3,
      removedChunks: 7,
    });

    fetchMock.mockResolvedValueOnce(mockJsonResponse({}));
    const fallbackRes = await vaultApi.deleteVariant('var-2', false);
    expect(fetchMock.mock.calls[1][0]).toBe('/api/variants/var-2?force=false');
    expect(fallbackRes).toEqual({
      deleted: true,
      variantId: 'var-2',
      reclaimedBytes: 0,
      removedBlobs: 0,
      removedChunks: 0,
    });
  });

  it('invokes Tauri delete_variant IPC in local desktop mode and preserves 409 blocker message over HTTP', async () => {
    const invokeMock = vi.fn().mockResolvedValueOnce({
      deleted: true,
      variantId: 'var-local',
      reclaimedBytes: 1024,
      removedBlobs: 1,
      removedChunks: 2,
    });
    window.__TAURI_INTERNALS__ = { invoke: invokeMock };

    const localRes = await vaultApi.deleteVariant('var-local', true);
    expect(invokeMock).toHaveBeenCalledWith('delete_variant', {
      variantId: 'var-local',
      force: true,
    });
    expect(localRes.reclaimedBytes).toBe(1024);
    expect(fetchMock).not.toHaveBeenCalled();

    delete window.__TAURI_INTERNALS__;
    fetchMock.mockResolvedValueOnce(
      mockJsonResponse(
        {
          errorCode: 'CONFLICT',
          message: '模型被换装搭配引用，禁止删除',
        },
        409,
      ),
    );
    await expect(vaultApi.deleteVariant('var-blocked', true)).rejects.toThrow(
      '模型被换装搭配引用，禁止删除',
    );
  });

  it('does NOT fall back to HTTP DELETE when Tauri local delete_variant rejects with a domain error', async () => {
    const blockerMsg = '无法删除模型：正被换装搭配「舞台组合A」引用 (409)';
    const invokeMock = vi.fn().mockRejectedValueOnce(blockerMsg);
    window.__TAURI_INTERNALS__ = { invoke: invokeMock };

    await expect(vaultApi.deleteVariant('var-blocked-local', true)).rejects.toThrow(blockerMsg);
    expect(invokeMock).toHaveBeenCalledTimes(1);
    expect(invokeMock).toHaveBeenCalledWith('delete_variant', {
      variantId: 'var-blocked-local',
      force: true,
    });
    expect(fetchMock).not.toHaveBeenCalled();

    invokeMock.mockRejectedValueOnce(new Error('冲突：存在活跃任务'));
    await expect(vaultApi.deleteVariant('var-busy-local', true)).rejects.toThrow(
      '冲突：存在活跃任务',
    );
    expect(invokeMock).toHaveBeenCalledTimes(2);
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it('falls back to local HTTP DELETE only when Tauri command is unregistered', async () => {
    const invokeMock = vi.fn().mockImplementation(async (cmd: string) => {
      if (cmd === 'get_local_api_base_url') return 'http://127.0.0.1:17420';
      throw 'Command delete_variant not found';
    });
    window.__TAURI_INTERNALS__ = { invoke: invokeMock };
    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({
        deleted: true,
        variantId: 'var-fallback',
        reclaimedBytes: 512,
        removedBlobs: 1,
        removedChunks: 1,
      }),
    );

    const res = await vaultApi.deleteVariant('var-fallback', true);
    expect(
      invokeMock.mock.calls.filter(([cmd]) => cmd === 'delete_variant'),
    ).toHaveLength(1);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(fetchMock.mock.calls[0][1]?.method).toBe('DELETE');
    expect(fetchMock.mock.calls[0][0]).toBe(
      'http://127.0.0.1:17420/api/variants/var-fallback?force=true',
    );
    expect(res.reclaimedBytes).toBe(512);
  });

  it('routes DELETE through remote proxy in Tauri NAS mode without invoking local delete_variant', async () => {
    const invokeMock = vi.fn().mockImplementation(async (cmd: string) => {
      if (cmd === 'get_local_api_base_url') return 'http://127.0.0.1:17420';
      throw new Error(`unexpected invoke: ${cmd}`);
    });
    window.__TAURI_INTERNALS__ = { invoke: invokeMock };
    setRemoteSourceConfig('http://192.168.31.77:17420', 'tok-test');
    setActiveDataSource('nas');
    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({
        deleted: true,
        variantId: 'var-nas',
        reclaimedBytes: 2048,
        removedBlobs: 2,
        removedChunks: 4,
      }),
    );

    const res = await vaultApi.deleteVariant('var-nas', true);
    expect(invokeMock).not.toHaveBeenCalledWith('delete_variant', expect.anything());
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(fetchMock.mock.calls[0][0]).toBe(
      'http://127.0.0.1:17420/api/v2/remote-proxy/api/variants/var-nas?force=true',
    );
    expect(fetchMock.mock.calls[0][1]?.method).toBe('DELETE');
    expect(res.deleted).toBe(true);
  });
});
