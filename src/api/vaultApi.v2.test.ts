import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  buildCommitFileDownloadUrl,
  buildDownloadContentUrl,
  buildRawFileUrl,
  fetchBlobArrayBuffer,
  getActiveDataSource,
  getApiBaseUrl,
  getLocalDesktopApiBaseUrl,
  hasPersistedDataSourceChoice,
  HeadMovedError,
  initDesktopLocalApiBaseUrl,
  isTauriRuntime,
  isUsingRemoteNasSource,
  resetDesktopLocalApiBaseUrlForTests,
  setActiveDataSource,
  setRemoteSourceConfig,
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
    setActiveDataSource('local');
    setRemoteSourceConfig('', '');
    resetDesktopLocalApiBaseUrlForTests();
    delete window.__TAURI_INTERNALS__;
  });

  it.each(['web', 'nas'])('does not fall back to server previews on %s', async (mode) => {
    if (mode === 'nas') {
      window.__TAURI_INTERNALS__ = { invoke: vi.fn() };
      setRemoteSourceConfig('https://vault.example', '');
      setActiveDataSource('nas');
    }
    vi.stubGlobal('Worker', undefined);
    await expect(vaultApi.getPreview3d('commit')).rejects.toThrow(/本机/);
    await expect(vaultApi.generateThumbnails()).rejects.toThrow(/本机/);
    await expect(vaultApi.previewAudioPairings('commit')).rejects.toThrow(/本机/);
    await expect(vaultApi.getAudioInfo('commit','wav')).rejects.toThrow(/本机/);
    expect(fetchMock).not.toHaveBeenCalled();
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

  it('normalizes scanner-pmx shared-buffer preview-3d payload & vertexDiff.mask cleanly', async () => {
    // Native desktop still supports the Rust payload. Browsers never request it.
    const invoke = vi.fn().mockResolvedValueOnce(
      mockJsonResponse({
        primary: {
          modelName: 'Anchorage_Body_v1.pmx',
          vertexCount: 3,
          faceCount: 1,
          positions: [0, 0, 0, 1, 0, 0, 0, 1, 0],
          normals: [0, 0, 1, 0, 0, 1, 0, 0, 1],
          uvs: [0, 0, 1, 0, 0, 1],
          submeshes: [
            {
              materialIndex: 0,
              name: 'Body_Skin',
              diffuse: [0.95, 0.85, 0.78, 1],
              indices: [0, 1, 2],
            },
          ],
          skeleton: [{ boneIndex: 0, name: 'センター', parentIndex: -1, start: [0, 0, 0], end: [0, 8, 0] }],
          rigidBodies: [],
        },
        vertexDiff: {
          topologyMatched: true,
          coveragePct: 100,
          weightChangedCount: 1,
          positionChangedCount: 1,
          mask: [0, 1, 2],
        },
      }),
    );

    window.__TAURI_INTERNALS__ = { invoke: async (...args) => (await invoke(...args)).json() };
    const preview = await vaultApi.getPreview3d('c-100', { compareCommitId: 'c-099' });
    expect(fetchMock).not.toHaveBeenCalled();
    expect(preview.primary.fileName).toBe('Anchorage_Body_v1.pmx');
    expect(preview.primary.submeshes[0].materialName).toBe('Body_Skin');
    expect(preview.primary.submeshes[0].positions).toEqual([0, 0, 0, 1, 0, 0, 0, 1, 0]);
    expect(preview.primary.bones[0]).toEqual({
      name: 'センター',
      parentPos: [0, 0, 0],
      pos: [0, 8, 0],
    });
    expect(preview.vertexDiff?.topologyMatched).toBe(true);
    expect(preview.vertexDiff?.changedVertexCount).toBe(2);
    expect(preview.vertexDiff?.vertexMask).toEqual([0, 1, 2]);
  });

  it('calls /api/v2/categories and PUT /api/v2/assets/:id/categories contracts cleanly (#108)', async () => {
    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({
        id: 'cat-1',
        parentId: null,
        name: '舞台精选',
        kind: 'custom',
        color: '#f59e0b',
        icon: 'folder',
        sortOrder: 0,
        assetCount: 0,
      }, 201),
    );
    const created = await vaultApi.createCategory({ name: '舞台精选', color: '#f59e0b' });
    expect(created.id).toBe('cat-1');
    expect(fetchMock.mock.calls[0][0]).toBe('/api/v2/categories');

    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({
        assetId: 'asset-ac',
        categoryIds: ['cat-1', 'cat-2'],
        assetKind: '精修素体',
      }),
    );
    const assigned = await vaultApi.setAssetCategories('asset-ac', {
      categoryIds: ['cat-1', 'cat-2'],
      assetKind: '精修素体',
    });
    expect(assigned.categoryIds).toEqual(['cat-1', 'cat-2']);
    expect(assigned.assetKind).toBe('精修素体');
    expect(fetchMock.mock.calls[1][0]).toBe('/api/v2/assets/asset-ac/categories');
    expect(fetchMock.mock.calls[1][1]?.method).toBe('PUT');
  });

  it('keeps /api/blobs/... URLs clean in buildRawFileUrl and handles async NAS push & thumbnail slot upload (#158/#160)', async () => {
    expect(buildRawFileUrl('/api/blobs/deadbeef')).toBe('/api/blobs/deadbeef');
    expect(buildRawFileUrl('F:\\blender\\cover.png')).toBe(
      '/api/files/raw?path=F%3A%5Cblender%5Ccover.png',
    );
    setStoredWebApiToken('tok-1');
    expect(buildRawFileUrl('/api/blobs/deadbeef')).toBe('/api/blobs/deadbeef?token=tok-1');

    fetchMock.mockResolvedValueOnce(mockJsonResponse({ jobId: 'job-push-42' }, 202));
    const started = await vaultApi.startPushVersionToNas('ver-1', 'http://192.168.1.10:17420');
    expect(started.jobId).toBe('job-push-42');
    expect(fetchMock.mock.calls[0][0]).toBe('/api/sync/push-async');

    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({
        id: 'job-push-42',
        kind: 'nas_push',
        status: 'running',
        progress: 0.64,
        stage: 'uploading',
        message: '正在并发上传缺失块',
        result: { uploadedItems: 16, totalItems: 25, skippedItems: 12 },
      }),
    );
    const job = await vaultApi.getJob('job-push-42');
    expect(job.progress).toBe(64);
    expect(job.result?.uploadedItems).toBe(16);

    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({
        variantId: 'var-1',
        slot: 1,
        thumbnailPath: '/data/vault/cache/thumbnails/var-1_2.png',
        previewImages: ['/api/blobs/a', '/data/vault/cache/thumbnails/var-1_2.png'],
        sizeBytes: 4,
      }),
    );
    const blob = new Blob([new Uint8Array([137, 80, 78, 71])], { type: 'image/png' });
    const uploaded = await vaultApi.uploadVariantThumbnail('var-1', blob, 1);
    expect(uploaded.slot).toBe(1);
    expect(fetchMock.mock.calls[2][0]).toBe('/api/variants/var-1/thumbnail?slot=1');
    expect(fetchMock.mock.calls[2][1]?.method).toBe('PUT');
  });

  it('routes desktop Tauri client between local invoke and remote NAS HTTP API seamlessly (#196)', async () => {
    const invokeMock = vi.fn().mockImplementation(async (cmd: string) => {
      if (cmd === 'get_library_tree') {
        return {
          characters: [],
          stats: {
            totalCharacters: 0,
            totalVariants: 0,
            totalVersions: 0,
            totalBlobs: 0,
            totalLogicalBytes: 0,
            totalStoredBytes: 0,
            savedBytes: 0,
            dedupRatio: 0,
          },
        };
      }
      if (cmd === 'get_settings') {
        return {
          workspaceRoot: 'F:\\blender',
          vaultRoot: 'F:\\vault',
          blenderPath: '',
          pmxEditorPath: '',
          mdPath: '',
          pythonPath: '',
          autoSafetyBackup: true,
          autoGenerateThumbnails: true,
          remoteVaultUrl: 'http://nas.example.local:17420',
          remoteApiToken: 'secret-tok',
          autoPushToNas: false,
        };
      }
      return {};
    });

    window.__TAURI_INTERNALS__ = { invoke: invokeMock };
    expect(isTauriRuntime()).toBe(true);
    expect(getActiveDataSource()).toBe('local');
    expect(isUsingRemoteNasSource()).toBe(false);

    // Local mode goes through Tauri invoke
    await vaultApi.getLibrary();
    expect(invokeMock).toHaveBeenCalledWith('get_library_tree', undefined);
    expect(fetchMock).not.toHaveBeenCalled();

    // Switch to NAS mode: all API calls & media/blob URLs route through local desktop proxy
    setRemoteSourceConfig(
      'http://nas.example.local:17420/',
      'secret-tok',
      'cf-id.access',
      'cf-secret-1',
    );
    setActiveDataSource('nas');
    expect(getActiveDataSource()).toBe('nas');
    expect(isUsingRemoteNasSource()).toBe(true);
    expect(getApiBaseUrl()).toBe('http://127.0.0.1:17420/api/v2/remote-proxy');
    expect(buildRawFileUrl('/api/blobs/abc123')).toBe(
      'http://127.0.0.1:17420/api/v2/remote-proxy/api/blobs/abc123?token=secret-tok',
    );
    expect(buildCommitFileDownloadUrl('c-1', 'f-wav')).toBe(
      'http://127.0.0.1:17420/api/v2/remote-proxy/api/v2/commits/c-1/files/f-wav/content?token=secret-tok',
    );

    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({
        characters: [],
        stats: {
          totalCharacters: 1,
          totalVariants: 223,
          totalVersions: 223,
          totalBlobs: 500,
          totalLogicalBytes: 1000,
          totalStoredBytes: 500,
          savedBytes: 500,
          dedupRatio: 0.5,
        },
      }),
    );

    const nasLib = await vaultApi.getLibrary();
    expect(nasLib.stats.totalVariants).toBe(223);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    const [reqUrl, reqInit] = fetchMock.mock.calls[0];
    expect(reqUrl).toBe('http://127.0.0.1:17420/api/v2/remote-proxy/api/library');
    const headers = reqInit?.headers as Record<string, string>;
    expect(headers['X-Vault-Token']).toBe('secret-tok');
    expect(headers['CF-Access-Client-Id']).toBe('cf-id.access');
    expect(headers['CF-Access-Client-Secret']).toBe('cf-secret-1');

    // testNasConnection still invokes Tauri IPC directly in desktop NAS mode (no hairpin/stale proxy)
    invokeMock.mockResolvedValueOnce({ ok: true, latencyMs: 7, remoteStats: null, error: null });
    const testRes = await vaultApi.testNasConnection(
      'http://nas-new.example.local:17420',
      'new-tok',
      'new-cf-id',
      'new-cf-sec',
    );
    expect(testRes.ok).toBe(true);
    expect(invokeMock).toHaveBeenCalledWith('test_nas_connection', {
      remoteUrl: 'http://nas-new.example.local:17420',
      apiToken: 'new-tok',
      cfAccessClientId: 'new-cf-id',
      cfAccessClientSecret: 'new-cf-sec',
    });

    // Local settings helper still reads local PC settings directly via Tauri invoke
    const localCfg = await vaultApi.getLocalSettingsDirect();
    expect(invokeMock).toHaveBeenCalledWith('get_settings', undefined);
    expect(localCfg?.remoteVaultUrl).toBe('http://nas.example.local:17420');

    // Switch back to local mode: Tauri invoke resumes
    const invokeCallsBeforeLocal = invokeMock.mock.calls.length;
    setActiveDataSource('local');
    expect(isUsingRemoteNasSource()).toBe(false);
    await vaultApi.getLibrary();
    expect(invokeMock).toHaveBeenCalledTimes(invokeCallsBeforeLocal + 1);
  });

  it('calls /api/v2/references CRUD & raw image upload endpoints cleanly (#203)', async () => {
    setStoredWebApiToken('ref-token');

    // 1. GET /api/v2/references with query params
    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({
        references: [
          {
            assetId: 'ref-1',
            variantId: null,
            title: '安克雷奇三视图',
            characterName: '安克雷奇',
            refType: 'turnaround',
            tags: ['三视图'],
            notes: '正面参考',
            categoryIds: ['cat-1'],
            activeVersionId: 'ver-1',
            activeVersionLabel: 'v1.0',
            versionCount: 1,
            imageCount: 1,
            totalBytes: 1024,
            coverUrl: '/api/blobs/hash001',
            previewImages: ['/api/blobs/hash001'],
            images: [
              {
                fileId: 'f-1',
                relPath: 'front.png',
                fileName: 'front.png',
                blake3Hash: 'hash001',
                rawSize: 1024,
                width: 1024,
                height: 1024,
                format: 'png',
                url: '/api/blobs/hash001',
              },
            ],
            createdAt: '2026-12-16T00:00:00Z',
            updatedAt: '2026-12-16T00:00:00Z',
          },
        ],
        total: 1,
        characters: ['安克雷奇'],
        refTypes: ['turnaround'],
        allTags: ['三视图'],
      }),
    );
    const listed = await vaultApi.listReferences({ character: '安克雷奇', refType: 'turnaround' });
    expect(listed.total).toBe(1);
    expect(listed.references[0].coverUrl).toBe('/api/blobs/hash001?token=ref-token');
    expect(listed.references[0].images[0].url).toBe('/api/blobs/hash001?token=ref-token');
    expect(String(fetchMock.mock.calls[0][0])).toContain('/api/v2/references?');
    expect(String(fetchMock.mock.calls[0][0])).toContain('refType=turnaround');

    // 2. POST /api/v2/references
    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({ assetId: 'ref-2', title: '新三视图', images: [] }, 201),
    );
    const created = await vaultApi.createReference({
      title: '新三视图',
      characterName: '纳西莫夫',
      refType: 'turnaround',
      tags: ['赛车服'],
    });
    expect(created.assetId).toBe('ref-2');
    expect(fetchMock.mock.calls[1][0]).toBe('/api/v2/references');
    expect(fetchMock.mock.calls[1][1]?.method).toBe('POST');

    // 3. POST /api/v2/references/:id/images raw bytes upload
    fetchMock.mockResolvedValueOnce(
      mockJsonResponse(
        {
          assetId: 'ref-2',
          title: '新三视图',
          imageCount: 1,
          images: [
            {
              fileId: 'f-img-1',
              relPath: 'front.png',
              fileName: 'front.png',
              blake3Hash: 'hash999',
              rawSize: 4,
              format: 'png',
              url: '/api/blobs/hash999',
            },
          ],
        },
        201,
      ),
    );
    const imgBlob = new Blob([new Uint8Array([137, 80, 78, 71])], { type: 'image/png' });
    const uploaded = await vaultApi.uploadReferenceImage('ref-2', imgBlob, 'front.png');
    expect(uploaded.imageCount).toBe(1);
    expect(uploaded.images[0].url).toBe('/api/blobs/hash999?token=ref-token');
    expect(fetchMock.mock.calls[2][0]).toBe('/api/v2/references/ref-2/images?fileName=front.png');
    expect(fetchMock.mock.calls[2][1]?.method).toBe('POST');
    expect((fetchMock.mock.calls[2][1]?.headers as Record<string, string>)['X-Vault-Token']).toBe(
      'ref-token',
    );

    // 4. PATCH /api/v2/references/:id & DELETE /api/v2/references/:id/images/:fileId
    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({ assetId: 'ref-2', title: '纳西莫夫正侧背三视图', images: [] }),
    );
    const patched = await vaultApi.updateReference('ref-2', { title: '纳西莫夫正侧背三视图' });
    expect(patched.title).toBe('纳西莫夫正侧背三视图');
    expect(fetchMock.mock.calls[3][0]).toBe('/api/v2/references/ref-2');
    expect(fetchMock.mock.calls[3][1]?.method).toBe('PATCH');

    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({ assetId: 'ref-2', title: '纳西莫夫正侧背三视图', imageCount: 0, images: [] }),
    );
    const afterDelete = await vaultApi.deleteReferenceImage('ref-2', 'f-img-1');
    expect(afterDelete.imageCount).toBe(0);
    expect(fetchMock.mock.calls[4][0]).toBe('/api/v2/references/ref-2/images/f-img-1');
    expect(fetchMock.mock.calls[4][1]?.method).toBe('DELETE');
  });

  it('calls Reference Version Management & skin filter API contracts cleanly (#234)', async () => {
    setStoredWebApiToken('ver-tok');

    // 1. listReferences with skin query param + skinsByCharacter parsing
    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({
        references: [
          {
            assetId: 'ref-skin-1',
            title: '安克雷奇睡衣三视图',
            characterName: '安克雷奇',
            skinName: '睡衣',
            refType: 'turnaround',
            tags: [],
            notes: '',
            categoryIds: [],
            activeVersionId: 'v-2',
            activeVersionLabel: 'v2',
            versionCount: 2,
            imageCount: 1,
            totalBytes: 512,
            images: [],
          },
        ],
        total: 1,
        characters: ['安克雷奇'],
        skins: ['睡衣'],
        skinsByCharacter: { 安克雷奇: ['睡衣'] },
        refTypes: ['turnaround'],
        allTags: [],
      }),
    );
    const listed = await vaultApi.listReferences({ character: '安克雷奇', skin: '睡衣' });
    expect(listed.skins).toEqual(['睡衣']);
    expect(listed.skinsByCharacter).toEqual({ 安克雷奇: ['睡衣'] });
    expect(listed.references[0].skinName).toBe('睡衣');
    expect(String(fetchMock.mock.calls[0][0])).toContain('skin=%E7%9D%A1%E8%A1%A3');

    // 2. uploadReferenceImage with replaceExisting & versionLabel options
    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({ assetId: 'ref-skin-1', activeVersionLabel: 'v3', versionCount: 3, images: [] }, 201),
    );
    const blob = new Blob([new Uint8Array([1, 2, 3])], { type: 'image/png' });
    const replaced = await vaultApi.uploadReferenceImage('ref-skin-1', blob, {
      fileName: 'front.png',
      versionLabel: 'v3',
      message: '修正正面轮廓',
      replaceExisting: true,
    });
    expect(replaced.activeVersionLabel).toBe('v3');
    expect(String(fetchMock.mock.calls[1][0])).toContain('replaceExisting=true');
    expect(String(fetchMock.mock.calls[1][0])).toContain('versionLabel=v3');

    // 3. listReferenceVersions
    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({
        assetId: 'ref-skin-1',
        variantId: null,
        title: '安克雷奇睡衣三视图',
        characterName: '安克雷奇',
        skinName: '睡衣',
        activeVersionId: 'v-3',
        activeVersionLabel: 'v3',
        versions: [
          {
            versionId: 'v-3',
            versionLabel: 'v3',
            message: '修正正面轮廓',
            isCurrent: true,
            isRelease: false,
            imageCount: 1,
            totalBytes: 512,
            createdAt: '2026-12-17T00:00:00Z',
            coverUrl: '/api/blobs/h3',
            fileNames: ['front.png'],
          },
        ],
      }),
    );
    const verList = await vaultApi.listReferenceVersions('ref-skin-1');
    expect(verList.versions).toHaveLength(1);
    expect(verList.versions[0].coverUrl).toBe('/api/blobs/h3?token=ver-tok');
    expect(fetchMock.mock.calls[2][0]).toBe('/api/v2/references/ref-skin-1/versions');

    // 4. getReferenceVersion
    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({
        assetId: 'ref-skin-1',
        versionId: 'v-1',
        versionLabel: 'v1',
        message: '初稿',
        isCurrent: false,
        isRelease: false,
        imageCount: 1,
        totalBytes: 400,
        createdAt: '2026-12-16T00:00:00Z',
        images: [
          {
            fileId: 'f-old',
            relPath: 'front.png',
            fileName: 'front.png',
            blake3Hash: 'hashold',
            rawSize: 400,
            format: 'png',
            url: '/api/blobs/hashold',
          },
        ],
      }),
    );
    const verDetail = await vaultApi.getReferenceVersion('ref-skin-1', 'v-1');
    expect(verDetail.versionLabel).toBe('v1');
    expect(verDetail.images[0].url).toBe('/api/blobs/hashold?token=ver-tok');
    expect(fetchMock.mock.calls[3][0]).toBe('/api/v2/references/ref-skin-1/versions/v-1');

    // 5. createReferenceVersion, updateReferenceVersion, restoreReferenceVersion
    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({ assetId: 'ref-skin-1', activeVersionLabel: 'v4', versionCount: 4, images: [] }, 201),
    );
    const snap = await vaultApi.createReferenceVersion('ref-skin-1', {
      versionLabel: 'v4',
      message: '定稿快照',
      isRelease: true,
    });
    expect(snap.activeVersionLabel).toBe('v4');
    expect(fetchMock.mock.calls[4][0]).toBe('/api/v2/references/ref-skin-1/versions');
    expect(fetchMock.mock.calls[4][1]?.method).toBe('POST');

    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({ assetId: 'ref-skin-1', versionId: 'v-1', versionLabel: 'v1', isRelease: true, images: [] }),
    );
    const updatedVer = await vaultApi.updateReferenceVersion('ref-skin-1', 'v-1', {
      isRelease: true,
      message: '初稿存档',
    });
    expect(updatedVer.isRelease).toBe(true);
    expect(fetchMock.mock.calls[5][0]).toBe('/api/v2/references/ref-skin-1/versions/v-1');
    expect(fetchMock.mock.calls[5][1]?.method).toBe('PATCH');

    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({ assetId: 'ref-skin-1', activeVersionLabel: 'v5', versionCount: 5, images: [] }),
    );
    const restored = await vaultApi.restoreReferenceVersion('ref-skin-1', 'v-1', {
      message: '恢复自版本 v1',
    });
    expect(restored.activeVersionLabel).toBe('v5');
    expect(fetchMock.mock.calls[6][0]).toBe('/api/v2/references/ref-skin-1/versions/v-1/restore');
    expect(fetchMock.mock.calls[6][1]?.method).toBe('POST');
  });

  it('calls markShadowSynced, headless getCommitPreviewSources, generateCommitPreviewGlb, and auth-safe fetchBlobArrayBuffer', async () => {
    setStoredWebApiToken('glb-tok');

    // 1. markShadowSynced
    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({
        id: 'comp-sh-1',
        assetId: 'asset-pmx',
        branchName: 'pmx/main',
        baseAssetId: 'asset-bl',
        baseBranchName: 'main',
        composeMode: 'file_overlay',
        branchRole: 'export_shadow',
        autoSync: false,
        driftStatus: 'up_to_date',
        lastSyncedBaseCommitId: 'c-bl-2',
        lastSyncedBaseLabel: 'v2.0',
        slots: [],
      }),
    );
    const synced = await vaultApi.markShadowSynced('comp-sh-1', {
      sourceCommitId: 'c-bl-2',
      message: '已重导 PMX 并对齐',
    });
    expect(synced.branchRole).toBe('export_shadow');
    expect(synced.driftStatus).toBe('up_to_date');
    expect(fetchMock.mock.calls[0][0]).toBe('/api/v2/branch-compositions/comp-sh-1/mark-synced');
    expect(fetchMock.mock.calls[0][1]?.method).toBe('POST');

    // 2. getCommitPreviewSources (headless-safe!)
    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({
        commitId: 'c-bl-2',
        assetId: 'asset-bl',
        branchName: 'main',
        versionLabel: 'v2.0',
        canGenerateGlbOnServer: false,
        pmxFiles: [],
        blendFiles: [
          {
            fileId: 'f-bl-1',
            relPath: 'model.blend',
            fileName: 'model.blend',
            blake3Hash: 'b'.repeat(64),
            rawSize: 1024,
            isPrimary: true,
            availableInVault: true,
            glbPreview: {
              sourceBlake3Hash: 'b'.repeat(64),
              glbBlake3Hash: 'c'.repeat(64),
              glbUrl: `/api/blobs/${'c'.repeat(64)}`,
              vertexCount: 42000,
              faceCount: 38000,
              fileSize: 3145728,
              generator: 'blender-4.2-preview-v2',
              createdAt: '2026-12-25T00:00:00Z',
              availableInVault: true,
            },
          },
        ],
        linkedShadows: [],
        upstreamSource: null,
      }),
    );
    const sources = await vaultApi.getCommitPreviewSources('c-bl-2');
    expect(sources.canGenerateGlbOnServer).toBe(false);
    expect(sources.blendFiles[0].glbPreview?.glbUrl).toBe(
      `/api/blobs/${'c'.repeat(64)}?token=glb-tok`,
    );
    expect(fetchMock.mock.calls[1][0]).toBe('/api/v2/commits/c-bl-2/preview-sources');

    // 3. generateCommitPreviewGlb
    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({
        commitId: 'c-bl-2',
        fileId: 'f-bl-1',
        fileName: 'model.blend',
        generated: true,
        cached: false,
        preview: {
          sourceBlake3Hash: 'b'.repeat(64),
          glbBlake3Hash: 'c'.repeat(64),
          glbUrl: `/api/blobs/${'c'.repeat(64)}`,
          vertexCount: 42000,
          faceCount: 38000,
          fileSize: 3145728,
          generator: 'blender-4.2-preview-v2',
          createdAt: '2026-12-25T00:00:00Z',
          availableInVault: true,
        },
      }),
    );
    const gen = await vaultApi.generateCommitPreviewGlb('c-bl-2', { fileId: 'f-bl-1' });
    expect(gen.generated).toBe(true);
    expect(fetchMock.mock.calls[2][0]).toBe('/api/v2/commits/c-bl-2/preview-glb');
    expect(fetchMock.mock.calls[2][1]?.method).toBe('POST');

    // 4. fetchBlobArrayBuffer sends Bearer Authorization & X-Vault-Token
    const glbBytes = new Uint8Array([0x67, 0x6c, 0x54, 0x46]);
    fetchMock.mockResolvedValueOnce(
      new Response(glbBytes, {
        status: 200,
        headers: { 'Content-Type': 'model/gltf-binary', 'Content-Length': '4' },
      }),
    );
    const buf = await fetchBlobArrayBuffer('c'.repeat(64));
    expect(new Uint8Array(buf)).toEqual(glbBytes);
    expect(fetchMock.mock.calls[3][0]).toBe(`/api/blobs/${'c'.repeat(64)}`);
    const headers = fetchMock.mock.calls[3][1]?.headers as Record<string, string>;
    expect(headers['Authorization']).toBe('Bearer glb-tok');
    expect(headers['X-Vault-Token']).toBe('glb-tok');
  });

  it('supports dynamic part slots registry, assembly recipes, exact restore & verifyCommitAssembly', async () => {
    // 1. Capabilities parse the 4 new flags
    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({
        apiVersion: 2,
        storageLayouts: ['whole_blob'],
        supportsBranchGraph: true,
        supportsMerge: true,
        supportsRangeDownload: true,
        supportsZip64: true,
        supportsCustomPartSlots: true,
        supportsAssemblyRecipes: true,
        supportsExactPmxRestore: true,
        supportsCompositionSync: true,
      }),
    );
    const caps = await vaultApi.getCapabilities();
    expect(caps.supportsCustomPartSlots).toBe(true);
    expect(caps.supportsAssemblyRecipes).toBe(true);
    expect(caps.supportsExactPmxRestore).toBe(true);
    expect(caps.supportsCompositionSync).toBe(true);

    // 2. getPartSlots falls back to 11 built-in defaults including head on 404
    fetchMock.mockResolvedValueOnce(new Response('Not Found', { status: 404 }));
    const fallbackSlots = await vaultApi.getPartSlots();
    expect(fallbackSlots.slots).toHaveLength(11);
    expect(fallbackSlots.slots.find((s) => s.key === 'head')?.label).toBe('头/脸');

    // 3. getPartSlots + savePartSlots hit /api/v2/parts/slots
    const earsSlot = {
      key: 'ears',
      label: '兽耳',
      role: 'multi' as const,
      keywords: ['ear', '兽耳'],
      defaultDrawOrder: 65,
      builtin: false,
    };
    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({
        slots: [...fallbackSlots.slots, earsSlot],
        defaults: fallbackSlots.defaults,
      }),
    );
    const saved = await vaultApi.savePartSlots([...fallbackSlots.slots, earsSlot]);
    expect(fetchMock.mock.calls[2][0]).toBe('/api/v2/parts/slots');
    expect(fetchMock.mock.calls[2][1]?.method).toBe('PUT');
    expect(saved.slots.find((s) => s.key === 'ears')?.label).toBe('兽耳');

    // 4. buildAssembly sends AssemblyRecipeV1 & normalizes exactRestoreVerified + consistencyReport
    const recipe = {
      schemaVersion: 1,
      mode: 'exact_restore' as const,
      baseSlot: 'body',
      strictExactRestore: true,
      blender: {
        armatureMergePolicy: 'merge_incremental_bones' as const,
        hideBaseObjects: ['Base_Underwear'],
        boneRemapMap: {},
        preservePhysicsHelpers: true,
      },
      pmx: {
        materialDrawOrder: ['slot:body', 'slot:head', 'slot:hair'],
        modelInfo: { preserveFromBase: true },
        texturePolicy: 'preserve_aliases' as const,
        displayFramePolicy: 'merge_by_name' as const,
        extraAssetPaths: ['hair_flow.png'],
      },
      slots: {},
    };
    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({
        jobId: 'job-exact-1',
        status: 'succeeded',
        targetFormat: 'pmx',
        verificationReport: {
          ok: true,
          engine: 'scanner-pmx-exact-v1',
          vertexCount: 12000,
          boneCount: 180,
          materialCount: 14,
          exactRestoreAttempted: true,
          exactRestoreVerified: true,
          sourceBlake3: 'a'.repeat(64),
          outputBlake3: 'a'.repeat(64),
          consistencyReport: {
            schemaVersion: 1,
            passed: true,
            engine: 'blender-consistency-v1',
            meshes: [],
            driversChecked: 12,
            brokenDrivers: [],
            shapeKeyErrors: [],
            poseChecks: [],
            missingObjects: [],
            missingImages: [],
            missingLibraries: [],
            warnings: [],
            errors: [],
          },
        },
      }),
    );
    const built = await vaultApi.buildAssembly({
      targetFormat: 'pmx',
      recipe,
    });
    expect(JSON.parse(String(fetchMock.mock.calls[3][1]?.body)).recipe).toEqual(recipe);
    expect(built.verificationReport?.exactRestoreVerified).toBe(true);
    expect(built.verificationReport?.consistencyReport?.driversChecked).toBe(12);

    // 5. verifyCommitAssembly hits POST /api/v2/commits/:id/verify-assembly
    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({
        schemaVersion: 1,
        passed: true,
        engine: 'blender-consistency-v1',
        meshes: [],
        driversChecked: 8,
        brokenDrivers: [],
        shapeKeyErrors: [],
        poseChecks: [{ boneName: 'Arm_L', angleDeg: 30, passed: true, nanVertices: 0, restRadius: 1, posedRadius: 1.1 }],
        missingObjects: [],
        missingImages: [],
        missingLibraries: [],
        warnings: [],
        errors: [],
      }),
    );
    const report = await vaultApi.verifyCommitAssembly('c-asm-1', {
      checkDrivers: true,
      poseTestBones: ['Arm_L'],
    });
    expect(fetchMock.mock.calls[4][0]).toBe('/api/v2/commits/c-asm-1/verify-assembly');
    expect(fetchMock.mock.calls[4][1]?.method).toBe('POST');
    expect(report.passed).toBe(true);
    expect(report.poseChecks[0].boneName).toBe('Arm_L');

    // 6. upsertBranchComposition & executeBranchSync pass recipe / overrideRecipe through intact
    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({
        id: 'comp-r1',
        assetId: 'asset-a',
        branchName: 'outfit/exact',
        baseAssetId: 'asset-a',
        baseBranchName: 'main',
        composeMode: 'pmx_assemble',
        autoSync: false,
        preserveLocalOverlays: true,
        recipe,
        driftStatus: 'up_to_date',
        outdatedSlots: [],
        lastSyncStatus: 'idle',
        lastSyncMessage: '',
        slots: [],
      }),
    );
    const upserted = await vaultApi.upsertBranchComposition('asset-a', {
      branchName: 'outfit/exact',
      baseBranchName: 'main',
      composeMode: 'pmx_assemble',
      slots: [],
      recipe,
    });
    expect(JSON.parse(String(fetchMock.mock.calls[5][1]?.body)).recipe).toEqual(recipe);
    expect(upserted.recipe?.mode).toBe('exact_restore');

    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({
        compositionId: 'comp-r1',
        branchName: 'outfit/exact',
        status: 'synced',
        warnings: [],
        message: 'ok',
        exactRestoreAttempted: true,
        exactRestoreVerified: true,
      }),
    );
    const syncRes = await vaultApi.executeBranchSync('comp-r1', { overrideRecipe: recipe });
    expect(JSON.parse(String(fetchMock.mock.calls[6][1]?.body)).overrideRecipe).toEqual(recipe);
    expect(syncRes.exactRestoreVerified).toBe(true);
  });

  it('adopts validated dynamic loopback port from Tauri IPC and routes remote-proxy calls through it', async () => {
    const invokeMock = vi.fn(async (cmd: string) => {
      if (cmd === 'get_local_api_base_url') return 'http://127.0.0.1:54321/';
      return {};
    });
    window.__TAURI_INTERNALS__ = {
      invoke: invokeMock as unknown as NonNullable<Window['__TAURI_INTERNALS__']>['invoke'],
    };

    const first = await initDesktopLocalApiBaseUrl();
    const second = await initDesktopLocalApiBaseUrl();
    expect(first).toBe('http://127.0.0.1:54321');
    expect(second).toBe('http://127.0.0.1:54321');
    expect(getLocalDesktopApiBaseUrl()).toBe('http://127.0.0.1:54321');
    expect(invokeMock).toHaveBeenCalledTimes(1);

    setRemoteSourceConfig('https://nas.example.com', 'tok-123');
    setActiveDataSource('nas');
    expect(getApiBaseUrl()).toBe('http://127.0.0.1:54321/api/v2/remote-proxy');

    fetchMock.mockResolvedValueOnce(
      mockJsonResponse({ characters: [], stats: { totalCharacters: 0 } }),
    );
    await vaultApi.getLibrary();
    expect(fetchMock.mock.calls[0][0]).toBe(
      'http://127.0.0.1:54321/api/v2/remote-proxy/api/library',
    );
  });

  it.each([
    'http://evil.example.com:54321',
    'https://127.0.0.1:54321',
    'http://127.0.0.1:0',
    'http://127.0.0.1:70000',
    'not-a-url',
  ])('rejects invalid dynamic local API base URL %s and falls back to 17420', async (badUrl) => {
    window.__TAURI_INTERNALS__ = {
      invoke: vi.fn(async () => badUrl) as unknown as NonNullable<
        Window['__TAURI_INTERNALS__']
      >['invoke'],
    };

    const resolved = await initDesktopLocalApiBaseUrl();
    expect(resolved).toBe('http://127.0.0.1:17420');
    expect(getLocalDesktopApiBaseUrl()).toBe('http://127.0.0.1:17420');
  });

  it('falls back to 17420 when get_local_api_base_url IPC rejects', async () => {
    window.__TAURI_INTERNALS__ = {
      invoke: vi.fn(async () => {
        throw new Error('command not found');
      }),
    };

    const resolved = await initDesktopLocalApiBaseUrl();
    expect(resolved).toBe('http://127.0.0.1:17420');
    expect(getLocalDesktopApiBaseUrl()).toBe('http://127.0.0.1:17420');
  });

  it('tracks whether data source choice has been persisted in localStorage', () => {
    window.localStorage.removeItem('mmd_vault_data_source');
    expect(hasPersistedDataSourceChoice()).toBe(false);

    setActiveDataSource('nas');
    expect(hasPersistedDataSourceChoice()).toBe(true);

    setActiveDataSource('local');
    expect(hasPersistedDataSourceChoice()).toBe(true);

    window.localStorage.removeItem('mmd_vault_data_source');
    expect(hasPersistedDataSourceChoice()).toBe(false);
  });
});
