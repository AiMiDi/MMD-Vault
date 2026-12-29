import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ToolsAlignPanel } from './ToolsAlignPanel';
import { SkillsCollabView } from './SkillsCollabView';
import type {
  LiveTransferStatus,
  LocalToolDiscoveryResult,
  PackUploadToolResult,
  ToolAlignApplyResult,
  ToolAlignPreview,
  ToolBundleDetail,
  ToolBundleSummary,
} from '../types/collab';

const SAMPLE_DISCOVERY: LocalToolDiscoveryResult = {
  platform: 'windows',
  pmxEditor: {
    detected: true,
    exePath: 'D:\\Tools\\PmxEditor\\PmxEditor_x64.exe',
    rootDir: 'D:\\Tools\\PmxEditor',
    hasPluginDir: true,
    hasDataDir: true,
    hasPmxAgent: true,
    pluginCount: 14,
    estimatedFullFiles: 185,
    estimatedPluginFiles: 42,
  },
  blenderVersions: [
    {
      version: '5.3',
      baseDir: 'C:\\Users\\demo\\AppData\\Roaming\\Blender Foundation\\Blender\\5.3',
      addonsDir: 'C:\\Users\\demo\\AppData\\Roaming\\Blender Foundation\\Blender\\5.3\\scripts\\addons',
      addonsExists: true,
      addonItems: [
        {
          name: 'blender_mcp.py',
          relPath: 'scripts/addons/blender_mcp.py',
          isDir: false,
          kind: 'addon',
        },
      ],
      extensionsDir:
        'C:\\Users\\demo\\AppData\\Roaming\\Blender Foundation\\Blender\\5.3\\extensions\\user_default',
      extensionsExists: true,
      extensionItems: [
        {
          name: 'blender_mmd_tool',
          relPath: 'extensions/user_default/blender_mmd_tool',
          isDir: true,
          kind: 'extension',
        },
      ],
      configDir: 'C:\\Users\\demo\\AppData\\Roaming\\Blender Foundation\\Blender\\5.3\\config',
      hasUserpref: true,
      hasStartup: true,
    },
  ],
};

const SAMPLE_BUNDLE_PMX: ToolBundleSummary = {
  slug: 'pmxeditor-full',
  name: 'PmxEditor 完整套件',
  kind: 'pmxeditor_full',
  targetApp: 'pmxeditor',
  targetVersion: '0.2.7.3',
  description: '含 PmxAgent 与常用插件',
  currentRevisionId: 'rev-pmx-2',
  currentRevisionNo: 2,
  contentHash: 'abcdef1234567890abcdef1234567890',
  fileCount: 3,
  totalBytes: 24576,
  sourceNode: 'studio-win',
  defaultInstallSubdir: '',
  createdAt: '2026-12-28T08:00:00Z',
  updatedAt: '2026-12-29T08:00:00Z',
};

const SAMPLE_DETAIL_PMX: ToolBundleDetail = {
  bundle: SAMPLE_BUNDLE_PMX,
  files: [
    {
      relPath: 'PmxEditor_x64.exe',
      blake3Hash: '11111111222222223333333344444444',
      rawSize: 16384,
      isExecutable: true,
    },
    {
      relPath: '_plugin/User/PmxAgent.dll',
      blake3Hash: '55555555666666667777777788888888',
      rawSize: 4096,
      isExecutable: false,
    },
    {
      relPath: '_data/config.xml',
      blake3Hash: '99999999aaaaaaaabbbbbbbbcccccccc',
      rawSize: 4096,
      isExecutable: false,
    },
  ],
  revisions: [
    {
      id: 'rev-pmx-2',
      bundleSlug: 'pmxeditor-full',
      revisionNo: 2,
      contentHash: 'abcdef1234567890abcdef1234567890',
      changelog: '升级 PmxAgent 插件',
      sourceNode: 'studio-win',
      fileCount: 3,
      totalBytes: 24576,
      createdAt: '2026-12-29T08:00:00Z',
    },
    {
      id: 'rev-pmx-1',
      bundleSlug: 'pmxeditor-full',
      revisionNo: 1,
      contentHash: '00001111222233334444555566667777',
      changelog: '初始归档',
      sourceNode: 'studio-win',
      fileCount: 2,
      totalBytes: 20480,
      createdAt: '2026-12-28T08:00:00Z',
    },
  ],
};

const SAMPLE_PREVIEW: ToolAlignPreview = {
  slug: 'pmxeditor-full',
  revisionNo: 2,
  targetDir: 'D:\\Tools\\PmxEditor',
  targetExists: true,
  toAddCount: 1,
  toAddBytes: 4096,
  toUpdateCount: 1,
  toUpdateBytes: 16384,
  unchangedCount: 1,
  localOnlyCount: 2,
  sampleAdd: ['_plugin/User/PmxAgent.dll'],
  sampleUpdate: ['PmxEditor_x64.exe'],
  sampleLocalOnly: ['_plugin/User/LocalNote.txt', 'temp.log'],
  sourceUsed: 'nas',
};

const SAMPLE_APPLY: ToolAlignApplyResult = {
  ok: true,
  slug: 'pmxeditor-full',
  revisionNo: 2,
  targetDir: 'D:\\Tools\\PmxEditor',
  addedFiles: 1,
  updatedFiles: 1,
  unchangedFiles: 1,
  removedFiles: 0,
  downloadedBlobs: 2,
  downloadedBytes: 20480,
  backupDir: 'D:\\Tools\\PmxEditor\\.vault-backup-20261229',
  autoConfiguredExePath: 'D:\\Tools\\PmxEditor\\PmxEditor_x64.exe',
  message: 'PmxEditor 完整套件已对齐完成',
};

function makeJsonResponse(data: unknown, status = 200): Response {
  return new Response(JSON.stringify(data), {
    status,
    headers: { 'Content-Type': 'application/json' },
  });
}

describe('ToolsAlignPanel', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    vi.clearAllMocks();
  });

  afterEach(() => {
    globalThis.fetch = originalFetch;
    delete (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  });

  it('renders desktop discovery, packs selective Blender addons via IPC, previews diff, and applies align', async () => {
    const user = userEvent.setup();
    const onLocalConfigSaved = vi.fn();
    const onNotify = vi.fn();

    const blenderDetail: ToolBundleDetail = {
      bundle: {
        ...SAMPLE_BUNDLE_PMX,
        slug: 'blender-5-3-addons',
        name: 'Blender 5.3 插件与扩展',
        kind: 'blender_addons',
        targetApp: 'blender',
        targetVersion: '5.3',
        currentRevisionNo: 1,
        fileCount: 2,
        totalBytes: 8192,
      },
      files: [
        {
          relPath: 'extensions/user_default/blender_mmd_tool/__init__.py',
          blake3Hash: 'dddd1111222233334444555566667777',
          rawSize: 4096,
          isExecutable: false,
        },
        {
          relPath: 'config/userpref.blend',
          blake3Hash: 'eeee1111222233334444555566667777',
          rawSize: 4096,
          isExecutable: false,
        },
      ],
      revisions: [
        {
          id: 'rev-bl-1',
          bundleSlug: 'blender-5-3-addons',
          revisionNo: 1,
          contentHash: 'ffff1111222233334444555566667777',
          changelog: '仅同步 MMD 扩展与偏好设置',
          sourceNode: 'studio-win',
          fileCount: 2,
          totalBytes: 8192,
          createdAt: '2026-12-29T09:00:00Z',
        },
      ],
    };

    const packResult: PackUploadToolResult = {
      ok: true,
      localBundle: blenderDetail,
      remoteSynced: true,
      uploadedBlobs: 2,
      skippedBlobs: 0,
      uploadedBytes: 8192,
      message: 'Blender 5.3 插件与扩展已打包并同步至 NAS',
    };

    const invokeMock = vi.fn(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'discover_local_tool_sources_v2') return SAMPLE_DISCOVERY;
      if (cmd === 'pack_and_upload_tool_bundle_v2') return packResult;
      if (cmd === 'preview_tool_bundle_align_v2') return SAMPLE_PREVIEW;
      if (cmd === 'apply_tool_bundle_align_v2') return SAMPLE_APPLY;
      if (cmd === 'list_local_tool_bundles_v2') {
        return { bundles: [SAMPLE_BUNDLE_PMX], total: 1 };
      }
      throw new Error(`Unexpected IPC command: ${cmd} ${JSON.stringify(args)}`);
    });

    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke: invokeMock,
    };

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes('/api/v2/tools/pmxeditor-full')) {
        return makeJsonResponse(SAMPLE_DETAIL_PMX);
      }
      if (url.includes('/api/v2/tools/blender-5-3-addons')) {
        return makeJsonResponse(blenderDetail);
      }
      if (url.includes('/api/v2/tools')) {
        return makeJsonResponse({ bundles: [SAMPLE_BUNDLE_PMX], total: 1 });
      }
      return makeJsonResponse({}, 404);
    }) as typeof fetch;

    const liveTransfers: LiveTransferStatus = {
      uploadBytesPerSec: 1024,
      downloadBytesPerSec: 0,
      activeCount: 1,
      serverTime: '2026-12-29T09:00:00Z',
      tasks: [
        {
          id: 'task-tool-1',
          kind: 'tool_upload',
          title: '正在打包 PmxEditor',
          direction: 'upload',
          status: 'running',
          stage: '上传对象',
          message: '2/3 文件',
          progress: 0.65,
          transferredBytes: 16384,
          totalBytes: 24576,
          uploadBytesPerSec: 1024,
          downloadBytesPerSec: 0,
          startedAt: '2026-12-29T09:00:00Z',
          updatedAt: '2026-12-29T09:00:01Z',
          cancellable: false,
        },
      ],
    };

    render(
      <ToolsAlignPanel
        isDockerServer={false}
        liveTransfers={liveTransfers}
        onNotify={onNotify}
        onLocalConfigSaved={onLocalConfigSaved}
      />,
    );

    // Live progress strip visible
    expect(screen.getByTestId('tools-live-progress-banner')).toHaveTextContent('正在打包 PmxEditor');
    expect(screen.getByTestId('tools-live-progress-banner')).toHaveTextContent('65%');

    // PmxEditor discovery card
    const pmxCard = await screen.findByTestId('tools-pmxeditor-card');
    await waitFor(() => {
      expect(within(pmxCard).getByText(/_plugin: 14 个插件/)).toBeInTheDocument();
    });
    expect(within(pmxCard).getByText('PmxAgent')).toBeInTheDocument();
    expect(screen.getByTestId('tools-pmx-dir-input')).toHaveValue('D:\\Tools\\PmxEditor');

    // Blender 5.3 discovery card
    const blCard = screen.getByTestId('tools-blender-card');
    expect(within(blCard).getByText('blender_mcp.py')).toBeInTheDocument();
    expect(within(blCard).getByText('传统插件')).toBeInTheDocument();
    expect(within(blCard).getByText('blender_mmd_tool')).toBeInTheDocument();
    expect(within(blCard).getByText('4.2+/5.x 扩展')).toBeInTheDocument();
    expect(screen.getByTestId('tools-include-blender-config')).not.toBeChecked();
    expect(screen.getByTestId('tools-push-to-nas-checkbox')).toBeChecked();

    // Uncheck blender_mcp.py, opt in config, set changelog, pack & upload
    await user.click(within(blCard).getByLabelText(/blender_mcp\.py/));
    await user.click(screen.getByTestId('tools-include-blender-config'));
    await user.type(screen.getByTestId('tools-upload-changelog'), '仅同步 MMD 扩展');
    await user.click(screen.getByTestId('tools-pack-blender-btn'));

    await waitFor(() => {
      expect(invokeMock).toHaveBeenCalledWith('pack_and_upload_tool_bundle_v2', {
        request: {
          slug: 'blender-5-3-addons',
          name: 'Blender 5.3 插件与扩展',
          kind: 'blender_addons',
          targetApp: 'blender',
          targetVersion: '5.3',
          description: 'Blender 5.3 选中的插件与扩展',
          changelog: '仅同步 MMD 扩展',
          sourceDir: SAMPLE_DISCOVERY.blenderVersions[0].baseDir,
          selectedItems: ['extensions/user_default/blender_mmd_tool'],
          includeBlenderConfig: true,
          pushToNas: true,
        },
      });
    });

    expect(await screen.findByTestId('tools-upload-result')).toHaveTextContent(
      'Blender 5.3 插件与扩展已打包并同步至 NAS',
    );

    // Select PmxEditor bundle and check auto-suggested target dir
    await user.click(screen.getByTestId('tool-bundle-item-pmxeditor-full'));
    await waitFor(() => {
      expect(screen.getByTestId('tools-align-target-input')).toHaveValue('D:\\Tools\\PmxEditor');
    });

    // Toggle exactMirror to verify amber warning
    expect(screen.queryByTestId('tools-exact-mirror-warning')).not.toBeInTheDocument();
    await user.click(screen.getByTestId('tools-align-mirror-checkbox'));
    expect(screen.getByTestId('tools-exact-mirror-warning')).toBeInTheDocument();

    // Preview diff
    await user.click(screen.getByTestId('tools-preview-align-btn'));
    const previewCard = await screen.findByTestId('tools-align-preview');
    expect(previewCard).toHaveTextContent('新增 1');
    expect(previewCard).toHaveTextContent('更新 1');
    expect(previewCard).toHaveTextContent('已一致 1');
    expect(previewCard).toHaveTextContent('本机独有 2');
    expect(previewCard).toHaveTextContent('+ _plugin/User/PmxAgent.dll');
    expect(previewCard).toHaveTextContent('~ PmxEditor_x64.exe');
    expect(previewCard).toHaveTextContent('? _plugin/User/LocalNote.txt');

    expect(invokeMock).toHaveBeenCalledWith('preview_tool_bundle_align_v2', {
      request: {
        slug: 'pmxeditor-full',
        revisionNo: 2,
        targetDir: 'D:\\Tools\\PmxEditor',
        source: 'auto',
        exactMirror: true,
        backupBeforeOverwrite: true,
      },
    });

    // Apply align
    await user.click(screen.getByTestId('tools-apply-align-btn'));
    const applyCard = await screen.findByTestId('tools-align-result');
    expect(applyCard).toHaveTextContent('PmxEditor 完整套件已对齐完成');
    expect(applyCard).toHaveTextContent('D:\\Tools\\PmxEditor\\.vault-backup-20261229');
    expect(applyCard).toHaveTextContent('D:\\Tools\\PmxEditor\\PmxEditor_x64.exe');
    expect(onLocalConfigSaved).toHaveBeenCalledTimes(1);

    // Search file manifest
    await user.type(screen.getByTestId('tools-file-filter-input'), 'PmxAgent');
    expect(screen.getByText('_plugin/User/PmxAgent.dll')).toBeInTheDocument();
    expect(screen.queryByText('_data/config.xml')).not.toBeInTheDocument();
  });

  it('renders read-only Docker server view without local discovery or align controls', async () => {
    const user = userEvent.setup();
    let deletedSlug = '';
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (init?.method === 'DELETE' && url.includes('/api/v2/tools/pmxeditor-full')) {
        deletedSlug = 'pmxeditor-full';
        return makeJsonResponse({ ok: true, slug: 'pmxeditor-full' });
      }
      if (url.includes('/api/v2/tools/pmxeditor-full')) {
        return makeJsonResponse(SAMPLE_DETAIL_PMX);
      }
      if (url.includes('/api/v2/tools')) {
        return makeJsonResponse({
          bundles: deletedSlug ? [] : [SAMPLE_BUNDLE_PMX],
          total: deletedSlug ? 0 : 1,
        });
      }
      return makeJsonResponse({}, 404);
    });
    globalThis.fetch = fetchMock as typeof fetch;

    render(<ToolsAlignPanel isDockerServer />);

    expect(screen.getByTestId('tools-docker-banner')).toHaveTextContent(
      '当前为 NAS 主服务端（Docker）',
    );
    expect(screen.queryByTestId('tools-local-discovery')).not.toBeInTheDocument();
    expect(screen.queryByTestId('tools-align-box')).not.toBeInTheDocument();

    expect(await screen.findByText('_plugin/User/PmxAgent.dll')).toBeInTheDocument();
    expect(screen.getByTestId('tools-revision-select')).toHaveValue('2');

    // Never calls local discover endpoint
    expect(fetchMock.mock.calls.some(([u]) => String(u).includes('/local/discover'))).toBe(false);

    // Delete works on archived bundle
    await user.click(screen.getByTestId('tools-delete-bundle-btn'));
    await waitFor(() => {
      expect(deletedSlug).toBe('pmxeditor-full');
    });
  });

  it('wires 5th 工具与插件对齐 tab into SkillsCollabView and waits for runtimeMode check', async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes('/api/v2/mirror/status')) {
        return makeJsonResponse({
          nodeId: 'nas-1',
          nodeName: 'nas-main',
          mode: 'primary',
          enabled: true,
          running: false,
          remoteUrl: '',
          syncIntervalMins: 0,
          pendingPlaceholders: 0,
          remoteStubs: 0,
          cachedBlobs: 5,
          cacheBytes: 1024,
          maxCacheBytes: 10 * 1024 ** 3,
          pinnedCount: 0,
          runtimeMode: 'docker',
          skillSyncSummary: { totalSkills: 0, lastPushed: 0, lastPulled: 0 },
          recentLog: [],
        });
      }
      if (url.includes('/api/v2/tools/pmxeditor-full')) {
        return makeJsonResponse(SAMPLE_DETAIL_PMX);
      }
      if (url.includes('/api/v2/tools')) {
        return makeJsonResponse({ bundles: [SAMPLE_BUNDLE_PMX], total: 1 });
      }
      return makeJsonResponse({ skills: [], total: 0 });
    });
    globalThis.fetch = fetchMock as typeof fetch;

    render(<SkillsCollabView initialTab="tools" />);

    expect(screen.getByTestId('collab-tab-tools')).toHaveTextContent('工具与插件对齐');
    expect(await screen.findByTestId('tools-docker-banner')).toBeInTheDocument();
    expect(screen.queryByTestId('tools-local-discovery')).not.toBeInTheDocument();
    expect(fetchMock.mock.calls.some(([u]) => String(u).includes('/local/discover'))).toBe(false);
  });

  it('re-fetches detail when switching away and back after re-uploading the currently selected bundle, and resets includeBlenderConfig on version change', async () => {
    const user = userEvent.setup();
    const pmxDetailV3: ToolBundleDetail = {
      ...SAMPLE_DETAIL_PMX,
      bundle: {
        ...SAMPLE_BUNDLE_PMX,
        currentRevisionNo: 3,
      },
      revisions: [
        {
          id: 'rev-pmx-3',
          bundleSlug: 'pmxeditor-full',
          revisionNo: 3,
          contentHash: '99991234567890abcdef123456789012',
          changelog: '第三次打包',
          sourceNode: 'studio-win',
          fileCount: 3,
          totalBytes: 24576,
          createdAt: '2026-12-29T10:00:00Z',
        },
      ],
    };
    const blenderSummary: ToolBundleSummary = {
      ...SAMPLE_BUNDLE_PMX,
      slug: 'blender-5-3-addons',
      name: 'Blender 5.3 插件与扩展',
      kind: 'blender_addons',
      targetApp: 'blender',
      targetVersion: '5.3',
      currentRevisionNo: 1,
      fileCount: 1,
      totalBytes: 4096,
    };
    const blenderDetail: ToolBundleDetail = {
      bundle: blenderSummary,
      files: [
        {
          relPath: 'extensions/user_default/blender_mmd_tool/__init__.py',
          blake3Hash: 'aaaa1111222233334444555566667777',
          rawSize: 4096,
          isExecutable: false,
        },
      ],
      revisions: [
        {
          id: 'rev-bl-1',
          bundleSlug: 'blender-5-3-addons',
          revisionNo: 1,
          contentHash: 'bbbb1111222233334444555566667777',
          changelog: 'Blender 初始',
          sourceNode: 'studio-win',
          fileCount: 1,
          totalBytes: 4096,
          createdAt: '2026-12-29T09:00:00Z',
        },
      ],
    };
    const discoveryWithTwoVersions: LocalToolDiscoveryResult = {
      ...SAMPLE_DISCOVERY,
      blenderVersions: [
        SAMPLE_DISCOVERY.blenderVersions[0],
        {
          ...SAMPLE_DISCOVERY.blenderVersions[0],
          version: '4.2',
          baseDir: 'C:\\Users\\demo\\AppData\\Roaming\\Blender Foundation\\Blender\\4.2',
          hasUserpref: false,
          hasStartup: false,
        },
      ],
    };

    const invokeMock = vi.fn(async (cmd: string) => {
      if (cmd === 'discover_local_tool_sources_v2') return discoveryWithTwoVersions;
      if (cmd === 'pack_and_upload_tool_bundle_v2') {
        return {
          ok: true,
          localBundle: pmxDetailV3,
          remoteSynced: true,
          uploadedBlobs: 0,
          skippedBlobs: 3,
          uploadedBytes: 0,
          message: 'PmxEditor 已重新打包 r3',
        } satisfies PackUploadToolResult;
      }
      throw new Error(`Unexpected IPC command: ${cmd}`);
    });
    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke: invokeMock,
    };

    let pmxDetailFetchCount = 0;
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes('/api/v2/tools/pmxeditor-full')) {
        pmxDetailFetchCount += 1;
        return makeJsonResponse(pmxDetailFetchCount >= 2 ? pmxDetailV3 : SAMPLE_DETAIL_PMX);
      }
      if (url.includes('/api/v2/tools/blender-5-3-addons')) {
        return makeJsonResponse(blenderDetail);
      }
      if (url.includes('/api/v2/tools')) {
        return makeJsonResponse({ bundles: [SAMPLE_BUNDLE_PMX, blenderSummary], total: 2 });
      }
      return makeJsonResponse({}, 404);
    }) as typeof fetch;

    render(<ToolsAlignPanel isDockerServer={false} />);

    // Wait for initial auto-selection of pmxeditor-full
    expect(await screen.findByText(/升级 PmxAgent 插件/)).toBeInTheDocument();
    expect(pmxDetailFetchCount).toBe(1);

    // Check includeBlenderConfig on 5.3, then switch to 4.2 (no config files)
    const configCheckbox = screen.getByTestId('tools-include-blender-config');
    await user.click(configCheckbox);
    expect(configCheckbox).toBeChecked();
    await user.selectOptions(screen.getByTestId('tools-blender-version-select'), '4.2');
    expect(configCheckbox).not.toBeChecked();
    expect(configCheckbox).toBeDisabled();

    // Re-upload the ALREADY selected pmxeditor-full
    await user.click(screen.getByTestId('tools-pack-pmx-full-btn'));
    expect(await screen.findByText(/第三次打包/)).toBeInTheDocument();

    // Switch away to blender-5-3-addons, then switch back to pmxeditor-full
    await user.click(screen.getByTestId('tool-bundle-item-blender-5-3-addons'));
    expect(await screen.findByText(/Blender 初始/)).toBeInTheDocument();

    await user.click(screen.getByTestId('tool-bundle-item-pmxeditor-full'));
    await waitFor(() => {
      expect(pmxDetailFetchCount).toBe(2);
    });
    expect(await screen.findByText(/第三次打包/)).toBeInTheDocument();
    expect(screen.getByTestId('tools-align-box')).toHaveTextContent('r3');
  });

  it('fails safe to Docker read-only mode in browser when getMirrorStatus rejects', async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes('/api/v2/mirror/status')) {
        return makeJsonResponse({ message: 'temporary error' }, 500);
      }
      if (url.includes('/api/v2/tools/pmxeditor-full')) {
        return makeJsonResponse(SAMPLE_DETAIL_PMX);
      }
      if (url.includes('/api/v2/tools')) {
        return makeJsonResponse({ bundles: [SAMPLE_BUNDLE_PMX], total: 1 });
      }
      return makeJsonResponse({ skills: [], total: 0 });
    });
    globalThis.fetch = fetchMock as typeof fetch;

    render(<SkillsCollabView initialTab="tools" />);

    expect(await screen.findByTestId('tools-docker-banner')).toBeInTheDocument();
    expect(screen.queryByTestId('tools-local-discovery')).not.toBeInTheDocument();
    expect(fetchMock.mock.calls.some(([u]) => String(u).includes('/local/discover'))).toBe(false);
  });

  it('supports existing bundle update badges, inline update drawer with packed archive summary, and task cancellation', async () => {
    const user = userEvent.setup();
    const onNotify = vi.fn();

    const blenderExistingSummary: ToolBundleSummary = {
      ...SAMPLE_BUNDLE_PMX,
      slug: 'blender-5-3-addons',
      name: 'Blender 5.3 插件与扩展',
      kind: 'blender_addons',
      targetApp: 'blender',
      targetVersion: '5.3',
      currentRevisionNo: 2,
      fileCount: 2,
      totalBytes: 8192,
      metadata: {
        sourceDir: 'D:\\Custom\\Blender53',
        selectedItems: ['extensions/user_default/blender_mmd_tool'],
        includeBlenderConfig: true,
      },
    };
    const blenderExistingDetail: ToolBundleDetail = {
      bundle: blenderExistingSummary,
      files: [
        {
          relPath: 'extensions/user_default/blender_mmd_tool/__init__.py',
          blake3Hash: '11111111222222223333333344444444',
          rawSize: 4096,
          isExecutable: false,
        },
      ],
      revisions: [
        {
          id: 'rev-bl-2',
          bundleSlug: 'blender-5-3-addons',
          revisionNo: 2,
          contentHash: 'aaaa2222333344445555666677778888',
          changelog: 'r2',
          sourceNode: 'studio-win',
          fileCount: 2,
          totalBytes: 8192,
          createdAt: '2026-12-29T09:00:00Z',
        },
      ],
    };
    const blenderUpdatedDetail: ToolBundleDetail = {
      ...blenderExistingDetail,
      bundle: {
        ...blenderExistingSummary,
        currentRevisionNo: 3,
      },
    };

    const invokeMock = vi.fn(async (cmd: string) => {
      if (cmd === 'discover_local_tool_sources_v2') return SAMPLE_DISCOVERY;
      if (cmd === 'cancel_transfer_task') {
        return { ok: true, cancelled: true, taskId: 'task-tool-cancel-1' };
      }
      if (cmd === 'pack_and_upload_tool_bundle_v2') {
        return {
          ok: true,
          localBundle: blenderUpdatedDetail,
          remoteSynced: true,
          uploadedBlobs: 1,
          skippedBlobs: 1,
          uploadedBytes: 4096,
          previousRevisionNo: 2,
          isUpdate: true,
          packedBatchCount: 2,
          packedArchiveBytes: 3 * 1024 * 1024,
          message: '已压缩更新 Blender 5.3 插件与扩展至 r3',
        } satisfies PackUploadToolResult;
      }
      throw new Error(`Unexpected IPC command: ${cmd}`);
    });
    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke: invokeMock,
    };

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes('/api/v2/tools/pmxeditor-full')) {
        return makeJsonResponse(SAMPLE_DETAIL_PMX);
      }
      if (url.includes('/api/v2/tools/blender-5-3-addons')) {
        return makeJsonResponse(blenderExistingDetail);
      }
      if (url.includes('/api/v2/tools')) {
        return makeJsonResponse({
          bundles: [SAMPLE_BUNDLE_PMX, blenderExistingSummary],
          total: 2,
        });
      }
      return makeJsonResponse({}, 404);
    }) as typeof fetch;

    const liveTransfers: LiveTransferStatus = {
      uploadBytesPerSec: 2 * 1024 * 1024,
      downloadBytesPerSec: 0,
      activeCount: 1,
      serverTime: '2026-12-29T10:00:00Z',
      tasks: [
        {
          id: 'task-tool-cancel-1',
          kind: 'tool_upload',
          title: '压缩上传 Blender 插件包',
          direction: 'upload',
          status: 'running',
          stage: 'packing',
          message: '正在打包第 1/2 批',
          progress: 0.3,
          transferredBytes: 1024,
          totalBytes: 4096,
          uploadBytesPerSec: 2 * 1024 * 1024,
          downloadBytesPerSec: 0,
          startedAt: '2026-12-29T09:59:50Z',
          updatedAt: '2026-12-29T10:00:00Z',
          cancellable: true,
          jobId: null,
        },
      ],
    };

    render(
      <ToolsAlignPanel
        isDockerServer={false}
        liveTransfers={liveTransfers}
        onNotify={onNotify}
      />,
    );

    // Existing bundle badges & update button text
    expect(await screen.findByTestId('tools-pmx-full-existing-badge')).toHaveTextContent(
      '完整套件已入库 r2 · 可增量更新',
    );
    expect(screen.getByTestId('tools-pack-pmx-full-btn')).toHaveTextContent(
      '打包更新 PE 完整套件 (r2 → 新修订)',
    );
    expect(screen.getByTestId('tools-blender-existing-badge')).toHaveTextContent(
      '已入库 r2 · 可增量更新',
    );
    expect(screen.getByTestId('tools-pack-blender-btn')).toHaveTextContent(
      '打包更新选中插件 (r2 → 新修订)',
    );

    // Restore saved Blender selection
    await user.click(screen.getByTestId('tools-blender-load-saved-selection-btn'));
    expect(screen.getByTestId('tools-include-blender-config')).toBeChecked();

    // Cancel running cancellable task from live banner
    await user.click(screen.getByTestId('tools-cancel-task-btn'));
    await waitFor(() => {
      expect(invokeMock).toHaveBeenCalledWith('cancel_transfer_task', {
        taskId: 'task-tool-cancel-1',
      });
    });

    // Open inline update drawer on selected Blender bundle
    await user.click(screen.getByTestId('tool-bundle-item-blender-5-3-addons'));
    await user.click(await screen.findByTestId('tools-open-update-btn'));
    expect(screen.getByTestId('tools-update-drawer')).toBeInTheDocument();
    expect(screen.getByTestId('tools-update-source-input')).toHaveValue('D:\\Custom\\Blender53');

    await user.type(screen.getByTestId('tools-update-changelog-input'), '升级插件到新版');
    await user.click(screen.getByTestId('tools-submit-update-btn'));

    await waitFor(() => {
      expect(invokeMock).toHaveBeenCalledWith('pack_and_upload_tool_bundle_v2', {
        request: {
          slug: 'blender-5-3-addons',
          name: 'Blender 5.3 插件与扩展',
          kind: 'blender_addons',
          targetApp: 'blender',
          targetVersion: '5.3',
          description: '含 PmxAgent 与常用插件',
          changelog: '升级插件到新版',
          sourceDir: 'D:\\Custom\\Blender53',
          selectedItems: ['extensions/user_default/blender_mmd_tool'],
          includeBlenderConfig: true,
          pushToNas: true,
        },
      });
    });

    const uploadResult = await screen.findByTestId('tools-upload-result');
    expect(uploadResult).toHaveTextContent('更新 r2 → r3');
    expect(uploadResult).toHaveTextContent('压缩打包 2 批');
    expect(uploadResult).toHaveTextContent('压缩包 3.00 MB');
  });

  it('notifies info instead of error when pack/upload or align returns raw Tauri string cancellation', async () => {
    const user = userEvent.setup();
    const onNotify = vi.fn();

    const invokeMock = vi.fn(async (cmd: string) => {
      if (cmd === 'discover_local_tool_sources_v2') return SAMPLE_DISCOVERY;
      if (cmd === 'pack_and_upload_tool_bundle_v2') {
        return Promise.reject('已取消打包上传');
      }
      if (cmd === 'apply_tool_bundle_align_v2') {
        return Promise.reject('已取消工具对齐');
      }
      throw new Error(`Unexpected IPC command: ${cmd}`);
    });
    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke: invokeMock,
    };

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes('/api/v2/tools/pmxeditor-full')) {
        return makeJsonResponse(SAMPLE_DETAIL_PMX);
      }
      if (url.includes('/api/v2/tools')) {
        return makeJsonResponse({ bundles: [SAMPLE_BUNDLE_PMX], total: 1 });
      }
      return makeJsonResponse({}, 404);
    }) as typeof fetch;

    render(<ToolsAlignPanel isDockerServer={false} onNotify={onNotify} />);

    await screen.findByTestId('tools-pmxeditor-card');
    await user.click(screen.getByTestId('tools-pack-pmx-full-btn'));
    await waitFor(() => {
      expect(onNotify).toHaveBeenCalledWith(
        'info',
        '已取消打包上传',
        expect.any(String),
      );
    });

    await user.click(await screen.findByTestId('tools-apply-align-btn'));
    await waitFor(() => {
      expect(onNotify).toHaveBeenCalledWith(
        'info',
        '已取消工具对齐',
        expect.any(String),
      );
    });
    expect(onNotify.mock.calls.some(([kind]) => kind === 'error')).toBe(false);
  });

  it('recognizes Blender 5.3 from configured blenderPath before first launch and synthesizes align target dir', async () => {
    const user = userEvent.setup();
    const blenderBundleSummary: ToolBundleSummary = {
      ...SAMPLE_BUNDLE_PMX,
      slug: 'blender-5-3-addons',
      name: 'Blender 5.3 插件与扩展',
      kind: 'blender_addons',
      targetApp: 'blender',
      targetVersion: '5.3',
    };
    const blenderBundleDetail: ToolBundleDetail = {
      ...SAMPLE_DETAIL_PMX,
      bundle: blenderBundleSummary,
      revisions: [
        {
          id: 'rev-bl-1',
          bundleSlug: 'blender-5-3-addons',
          revisionNo: 1,
          contentHash: 'aaaa1111222233334444555566667777',
          changelog: 'init',
          sourceNode: 'studio-win',
          fileCount: 1,
          totalBytes: 1024,
          createdAt: '2026-12-29T09:00:00Z',
        },
      ],
    };

    const freshDiscovery: LocalToolDiscoveryResult = {
      platform: 'windows',
      pmxEditor: SAMPLE_DISCOVERY.pmxEditor,
      defaultBlenderConfigRoot: 'C:\\Users\\happyelements\\AppData\\Roaming\\Blender Foundation\\Blender',
      configuredBlenderExe: 'C:\\Program Files\\Blender Foundation\\Blender 5.3\\blender.exe',
      blenderVersions: [
        {
          version: '5.3',
          baseDir: 'C:\\Users\\happyelements\\AppData\\Roaming\\Blender Foundation\\Blender\\5.3',
          addonsDir:
            'C:\\Users\\happyelements\\AppData\\Roaming\\Blender Foundation\\Blender\\5.3\\scripts\\addons',
          addonsExists: false,
          addonItems: [],
          extensionsDir:
            'C:\\Users\\happyelements\\AppData\\Roaming\\Blender Foundation\\Blender\\5.3\\extensions\\user_default',
          extensionsExists: false,
          extensionItems: [],
          configDir:
            'C:\\Users\\happyelements\\AppData\\Roaming\\Blender Foundation\\Blender\\5.3\\config',
          hasUserpref: false,
          hasStartup: false,
          isPortable: false,
          configDirExists: false,
        },
      ],
    };

    const invokeMock = vi.fn(async (cmd: string) => {
      if (cmd === 'discover_local_tool_sources_v2') return freshDiscovery;
      throw new Error(`Unexpected IPC command: ${cmd}`);
    });
    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke: invokeMock,
    };

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes('/api/v2/tools/blender-5-3-addons')) {
        return makeJsonResponse(blenderBundleDetail);
      }
      if (url.includes('/api/v2/tools')) {
        return makeJsonResponse({ bundles: [blenderBundleSummary], total: 1 });
      }
      return makeJsonResponse({}, 404);
    }) as typeof fetch;

    const { unmount } = render(<ToolsAlignPanel isDockerServer={false} />);

    expect(await screen.findByTestId('tools-blender-pending-init-badge')).toHaveTextContent(
      '已从 blenderPath 识别 · 配置目录待初始化',
    );
    expect(screen.getByTestId('tools-blender-dir-input')).toHaveValue(
      'C:\\Users\\happyelements\\AppData\\Roaming\\Blender Foundation\\Blender\\5.3',
    );
    expect(
      screen.getByText('该版本尚未生成用户配置目录，可直接从下方「一键对齐到本机」自动创建并写入插件。'),
    ).toBeInTheDocument();

    await user.click(await screen.findByTestId('tool-bundle-item-blender-5-3-addons'));
    await waitFor(() => {
      expect(screen.getByTestId('tools-align-target-input')).toHaveValue(
        'C:\\Users\\happyelements\\AppData\\Roaming\\Blender Foundation\\Blender\\5.3',
      );
    });
    unmount();

    // Case 2: blenderVersions is empty, defaultBlenderConfigRoot still synthesizes ...\5.3
    const emptyVersionsDiscovery: LocalToolDiscoveryResult = {
      platform: 'windows',
      pmxEditor: SAMPLE_DISCOVERY.pmxEditor,
      defaultBlenderConfigRoot: 'C:\\Users\\happyelements\\AppData\\Roaming\\Blender Foundation\\Blender',
      blenderVersions: [],
    };
    invokeMock.mockResolvedValueOnce(emptyVersionsDiscovery);
    render(<ToolsAlignPanel isDockerServer={false} />);

    await waitFor(() => {
      expect(screen.getByTestId('tools-align-target-input')).toHaveValue(
        'C:\\Users\\happyelements\\AppData\\Roaming\\Blender Foundation\\Blender\\5.3',
      );
    });
    expect(screen.getByTestId('tools-blender-dir-input')).toHaveValue('');
    await user.type(screen.getByTestId('tools-blender-dir-input'), 'D:\\PortableBlender\\5.3');
    expect(screen.getByTestId('tools-blender-dir-input')).toHaveValue('D:\\PortableBlender\\5.3');
  });
});
