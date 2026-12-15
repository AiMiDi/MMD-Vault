import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  buildCommitFileDownloadUrl,
  buildDownloadContentUrl,
  HeadMovedError,
  setStoredWebApiToken,
  V1_FALLBACK_CAPABILITIES,
  vaultApi,
} from './vaultApi';

function mockJsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  });
}

describe('vaultApi v2 capabilities, concurrency & download contracts', () => {
  const fetchMock = vi.fn<typeof fetch>();

  beforeEach(() => {
    fetchMock.mockReset();
    vi.stubGlobal('fetch', fetchMock);
    setStoredWebApiToken('');
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    setStoredWebApiToken('');
  });

  it('gracefully degrades to v1 capabilities when /api/v2/capabilities returns 404', async () => {
    fetchMock.mockResolvedValueOnce(
      new Response('Not Found', { status: 404, headers: { 'Content-Type': 'text/plain' } }),
    );

    const caps = await vaultApi.getCapabilities();
    expect(caps).toEqual(V1_FALLBACK_CAPABILITIES);
    expect(caps.apiVersion).toBe(1);
    expect(caps.supportsBranchGraph).toBe(false);
    expect(caps.supportsRangeDownload).toBe(false);
  });

  it('parses v2 capabilities cleanly when supported', async () => {
    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({
        apiVersion: 2,
        storageLayouts: ['whole_blob'],
        supportsBranchGraph: true,
        supportsMerge: true,
        supportsRangeDownload: true,
        supportsZip64: true,
        canLaunchDesktopApps: false,
        mode: 'docker',
        platform: 'linux',
        arch: 'aarch64',
      }),
    );

    const caps = await vaultApi.getCapabilities();
    expect(caps.apiVersion).toBe(2);
    expect(caps.supportsBranchGraph).toBe(true);
    expect(caps.supportsZip64).toBe(true);
    expect(caps.canLaunchDesktopApps).toBe(false);
  });

  it('throws HeadMovedError on HTTP 409 HEAD_MOVED optimistic concurrency conflict', async () => {
    fetchMock.mockResolvedValueOnce(
      mockJsonResponse(
        {
          errorCode: 'HEAD_MOVED',
          message: '分支 main 已被其他客户端推进',
          expectedHeadId: 'commit-old-a',
          actualHeadId: 'commit-new-c',
        },
        409,
      ),
    );

    let caught: unknown;
    try {
      await vaultApi.createCommitV2('asset-shirt', {
        branchName: 'main',
        expectedHeadId: 'commit-old-a',
        idempotencyKey: 'idem-001',
        message: '尝试提交',
      });
    } catch (err) {
      caught = err;
    }

    expect(caught).toBeInstanceOf(HeadMovedError);
    const err = caught as HeadMovedError;
    expect(err.status).toBe(409);
    expect(err.errorCode).toBe('HEAD_MOVED');
    expect(err.expectedHeadId).toBe('commit-old-a');
    expect(err.actualHeadId).toBe('commit-new-c');
  });

  it('sends lightweight ref creation request pointing to historical fromCommitId', async () => {
    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({
        assetId: 'asset-shirt',
        kind: 'branch',
        name: '实验/发片优化',
        targetVersionId: 'commit-a',
        generation: 1,
        isProtected: false,
        createdAt: '2026-12-16T00:00:00Z',
        updatedAt: '2026-12-16T00:00:00Z',
      }),
    );

    const ref = await vaultApi.createRef('asset-shirt', {
      kind: 'branch',
      name: '实验/发片优化',
      fromCommitId: 'commit-a',
    });

    expect(fetchMock).toHaveBeenCalledTimes(1);
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/v2/assets/asset-shirt/refs');
    expect(init?.method).toBe('POST');
    expect(JSON.parse(String(init?.body))).toEqual({
      kind: 'branch',
      name: '实验/发片优化',
      fromCommitId: 'commit-a',
    });
    expect(ref.name).toBe('实验/发片优化');
    expect(ref.targetVersionId).toBe('commit-a');
  });

  it('builds single-file Range URL and download content URL with optional web token', () => {
    expect(buildCommitFileDownloadUrl('c-001', 'f-pmx')).toBe(
      '/api/v2/commits/c-001/files/f-pmx/content',
    );
    expect(buildDownloadContentUrl('dl-123')).toBe('/api/v2/downloads/dl-123/content');

    setStoredWebApiToken('nas-secret');
    expect(buildCommitFileDownloadUrl('c-001', 'f-pmx')).toBe(
      '/api/v2/commits/c-001/files/f-pmx/content?token=nas-secret',
    );
    expect(buildDownloadContentUrl('/api/v2/downloads/dl-123/content')).toBe(
      '/api/v2/downloads/dl-123/content?token=nas-secret',
    );
  });
});
