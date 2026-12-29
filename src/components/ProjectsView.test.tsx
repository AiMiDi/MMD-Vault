import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ProjectsView } from './ProjectsView';
import { TopHeader } from './TopHeader';
import type { LiveTransferStatus } from '../types/collab';
import type { LibraryTreeResponse } from '../types/models';
import type {
  PackUploadProjectResult,
  ProjectDependencyReport,
  ProjectDetail,
  ProjectRestoreApplyResult,
  ProjectRestorePreview,
  ProjectSummary,
} from '../types/projects';

const SAMPLE_LIBRARY: LibraryTreeResponse = {
  characters: [
    {
      id: 'char-anch',
      name: '安克雷奇',
      sortOrder: 0,
      notes: null,
      coverPath: null,
      createdAt: '2026-12-28T08:00:00Z',
      updatedAt: '2026-12-29T08:00:00Z',
      skins: [
        {
          id: 'skin-pajama',
          characterId: 'char-anch',
          name: '睡衣',
          description: null,
          sortOrder: 0,
          variants: [
            {
              id: 'var-anch-pajama',
              assetId: 'asset-anch-pajama',
              characterId: 'char-anch',
              characterName: '安克雷奇',
              skinId: 'skin-pajama',
              skinName: '睡衣',
              name: '安克雷奇-睡衣-v1',
              workDir: 'F:\\blender\\anchorage\\pajama',
              activeVersionId: 'commit-v1',
              currentVersionLabel: 'v1.0',
              isRelease: false,
              versionCount: 2,
              savePointsCount: 0,
              hasSavePoints: false,
              thumbnailPath: null,
              tags: [],
              pmxStats: null,
              availability: 'archived',
              fileCounts: { pmx: 1, blend: 1, texture: 8, md: 0, vmd: 0, thumbnail: 1, other: 0 },
              latestMessage: 'init',
              createdAt: '2026-12-28T08:00:00Z',
              updatedAt: '2026-12-29T08:00:00Z',
            },
          ],
        },
      ],
    },
  ],
  stats: {
    totalCharacters: 1,
    totalVariants: 1,
    totalVersions: 2,
    totalBlobs: 10,
    totalLogicalBytes: 102400,
    totalStoredBytes: 51200,
    savedBytes: 51200,
    dedupRatio: 0.5,
  },
};

const SAMPLE_PROJECT_SUMMARY: ProjectSummary = {
  slug: 'ep01-mv',
  name: 'EP01 极乐净土 MV',
  projectType: 'mmd_video',
  status: 'in_progress',
  description: '双人舞蹈 MV 工程',
  tags: ['MV', '4K'],
  localDir: 'F:\\Projects\\EP01',
  coverPath: '',
  currentRevisionId: 'rev-proj-1',
  currentRevisionNo: 1,
  contentHash: 'aaaa1111222233334444555566667777',
  fileCount: 3,
  totalBytes: 32768,
  referenceCount: 1,
  sourceNode: 'studio-win',
  metadata: {},
  createdAt: '2026-12-28T08:00:00Z',
  updatedAt: '2026-12-29T08:00:00Z',
};

const SAMPLE_PROJECT_DETAIL: ProjectDetail = {
  project: SAMPLE_PROJECT_SUMMARY,
  files: [
    {
      relPath: 'scene/main.pmm',
      blake3Hash: '11112222333344445555666677778888',
      rawSize: 16384,
      fileRole: 'pmm',
      isExecutable: false,
    },
    {
      relPath: 'render/lookdev.blend',
      blake3Hash: '9999aaaabbbbccccddddeeeeffff0000',
      rawSize: 12288,
      fileRole: 'blend',
      isExecutable: false,
    },
    {
      relPath: 'motion/dance.vmd',
      blake3Hash: 'abcd1234abcd1234abcd1234abcd1234',
      rawSize: 4096,
      fileRole: 'vmd',
      isExecutable: false,
    },
  ],
  revisions: [
    {
      id: 'rev-proj-1',
      projectSlug: 'ep01-mv',
      revisionNo: 1,
      contentHash: 'aaaa1111222233334444555566667777',
      changelog: '初始工程快照',
      sourceNode: 'studio-win',
      fileCount: 3,
      totalBytes: 32768,
      changedFilesJson: '{"added":["scene/main.pmm"],"modified":[],"removed":[]}',
      createdAt: '2026-12-29T08:00:00Z',
    },
  ],
  references: [
    {
      id: 'ref-pmx-1',
      projectSlug: 'ep01-mv',
      refKind: 'pmx',
      roleLabel: '主角',
      targetType: 'asset',
      targetId: 'asset-anch-pajama',
      targetCommitId: 'commit-v1',
      targetBranch: 'main',
      displayName: '安克雷奇-睡衣',
      notes: '主舞模型',
      required: true,
      createdAt: '2026-12-28T08:00:00Z',
      updatedAt: '2026-12-29T08:00:00Z',
    },
  ],
};

const SAMPLE_DEPS_REPORT: ProjectDependencyReport = {
  projectSlug: 'ep01-mv',
  totalRefs: 5,
  okCount: 1,
  outdatedCount: 1,
  missingCount: 1,
  notHydratedCount: 1,
  externalCount: 1,
  items: [
    {
      refId: 'ref-pmx-1',
      refKind: 'pmx',
      roleLabel: '主角',
      targetType: 'asset',
      targetId: 'asset-anch-pajama',
      targetCommitId: 'commit-v1',
      targetBranch: 'main',
      displayName: '安克雷奇-睡衣',
      required: true,
      status: 'outdated',
      message: '发现更新提交 commit-v2',
      resolvedName: '安克雷奇-睡衣-v1',
      latestCommitId: 'commit-v2',
      latestRevisionNo: null,
      missingBlobCount: 0,
    },
  ],
};

function makeJsonResponse(data: unknown, status = 200): Response {
  return new Response(JSON.stringify(data), {
    status,
    headers: { 'Content-Type': 'application/json' },
  });
}

describe('ProjectsView', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    vi.clearAllMocks();
  });

  afterEach(() => {
    globalThis.fetch = originalFetch;
    delete (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  });

  it('TopHeader renders 工程 tab right after 工作区 and switches activeView to projects', async () => {
    const user = userEvent.setup();
    const onChangeView = vi.fn();

    render(
      <TopHeader
        activeView="library"
        onChangeView={onChangeView}
        v2Enabled={true}
        stats={SAMPLE_LIBRARY.stats}
        scanning={false}
        onScanWorkspace={vi.fn()}
        onOpenSettings={vi.fn()}
        onOpenSnapshot={vi.fn()}
        canCreateSnapshot={false}
      />,
    );

    const nav = screen.getByRole('navigation', { name: '主视图切换' });
    const buttons = within(nav).getAllByRole('button');
    const labels = buttons.map((b) => b.textContent?.trim());
    const wsIdx = labels.findIndex((t) => t?.startsWith('工作区'));
    const projIdx = labels.findIndex((t) => t === '工程');
    expect(wsIdx).toBeGreaterThanOrEqual(0);
    expect(projIdx).toBe(wsIdx + 1);

    await user.click(buttons[projIdx]);
    expect(onChangeView).toHaveBeenCalledWith('projects');
  });

  it('creates a project with custom projectType, adds extensible references, locates variant, and shows dependency health report', async () => {
    const user = userEvent.setup();
    const onNotify = vi.fn();
    const onJumpToVariant = vi.fn();

    let currentDetail: ProjectDetail = SAMPLE_PROJECT_DETAIL;
    let projectList: ProjectSummary[] = [SAMPLE_PROJECT_SUMMARY];

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = (init?.method ?? 'GET').toUpperCase();

      if (url.includes('/api/v2/tools')) {
        return makeJsonResponse({ bundles: [], total: 0 });
      }
      if (url.includes('/api/v2/references')) {
        return makeJsonResponse({ references: [], total: 0 });
      }
      if (url.endsWith('/api/v2/projects') && method === 'POST') {
        const body = JSON.parse(String(init?.body ?? '{}')) as Record<string, unknown>;
        const createdSummary: ProjectSummary = {
          ...SAMPLE_PROJECT_SUMMARY,
          slug: String(body.slug),
          name: String(body.name),
          projectType: String(body.projectType ?? 'general'),
          status: String(body.status ?? 'in_progress'),
          localDir: String(body.localDir ?? ''),
          tags: Array.isArray(body.tags) ? (body.tags as string[]) : [],
          description: String(body.description ?? ''),
          currentRevisionNo: 0,
          fileCount: 0,
          totalBytes: 0,
          referenceCount: 0,
        };
        const createdDetail: ProjectDetail = {
          project: createdSummary,
          files: [],
          revisions: [],
          references: [],
        };
        projectList = [createdSummary, ...projectList];
        currentDetail = createdDetail;
        return makeJsonResponse(createdDetail);
      }
      if (url.includes('/api/v2/projects/ep01-mv/references') && method === 'POST') {
        const body = JSON.parse(String(init?.body ?? '{}')) as Record<string, unknown>;
        const refId = `ref-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
        const createdRef = {
          id: refId,
          projectSlug: 'ep01-mv',
          refKind: String(body.refKind),
          roleLabel: String(body.roleLabel ?? ''),
          targetType: String(body.targetType ?? 'asset'),
          targetId: String(body.targetId ?? ''),
          targetCommitId: String(body.targetCommitId ?? ''),
          targetBranch: String(body.targetBranch ?? ''),
          displayName: String(body.displayName ?? ''),
          notes: String(body.notes ?? ''),
          required: Boolean(body.required ?? true),
          createdAt: '2026-12-29T09:00:00Z',
          updatedAt: '2026-12-29T09:00:00Z',
        };
        currentDetail = {
          ...currentDetail,
          project: {
            ...currentDetail.project,
            referenceCount: currentDetail.references.length + 1,
          },
          references: [...currentDetail.references, createdRef],
        };
        return makeJsonResponse({ ok: true, reference: createdRef, project: currentDetail });
      }
      if (url.includes('/api/v2/projects/ep01-mv/dependencies')) {
        return makeJsonResponse(SAMPLE_DEPS_REPORT);
      }
      if (url.includes('/api/v2/projects/ep01-mv')) {
        return makeJsonResponse(currentDetail);
      }
      if (url.includes('/api/v2/projects')) {
        return makeJsonResponse({ projects: projectList, total: projectList.length });
      }
      return makeJsonResponse({}, 404);
    }) as typeof fetch;

    render(
      <ProjectsView
        library={SAMPLE_LIBRARY}
        isDockerServer={false}
        onNotify={onNotify}
        onJumpToVariant={onJumpToVariant}
      />,
    );

    // Wait for initial load & check existing reference locate button
    expect(await screen.findByText('EP01 极乐净土 MV')).toBeInTheDocument();
    await user.click(await screen.findByTestId('project-ref-locate-ref-pmx-1'));
    expect(onJumpToVariant).toHaveBeenCalledWith('var-anch-pajama', 'commit-v1');

    // Run dependency check and verify report badges + row status
    await user.click(screen.getByTestId('project-check-deps-btn'));
    const report = await screen.findByTestId('project-deps-report');
    expect(report).toHaveTextContent('全部就绪 1');
    expect(report).toHaveTextContent('有新版 1');
    expect(report).toHaveTextContent('未缓存 1');
    expect(report).toHaveTextContent('缺失 1');
    expect(report).toHaveTextContent('外部 1');
    expect(screen.getByTestId('project-ref-row-ref-pmx-1')).toHaveTextContent('有新版');
    expect(screen.getByTestId('project-ref-row-ref-pmx-1')).toHaveTextContent('发现更新提交 commit-v2');

    // Add extensible blend, vmd, and custom refKind references
    for (const item of [
      { kind: 'blend', targetType: 'asset', targetId: 'asset-anch-pajama', display: '渲染母工程' },
      { kind: 'vmd', targetType: 'external', targetId: 'D:\\Motion\\dance.vmd', display: '主舞动作' },
      { kind: 'custom_lut', targetType: 'external', targetId: 'D:\\LUT\\cinema.cube', display: '胶片调色 LUT' },
    ]) {
      await user.click(screen.getByTestId('project-add-ref-btn'));
      fireEvent.change(screen.getByTestId('project-ref-kind-input'), { target: { value: item.kind } });
      await user.selectOptions(screen.getByTestId('project-ref-target-type-select'), item.targetType);
      fireEvent.change(screen.getByTestId('project-ref-target-id-input'), { target: { value: item.targetId } });
      fireEvent.change(screen.getByTestId('project-ref-display-input'), { target: { value: item.display } });
      await user.click(screen.getByTestId('project-save-ref-btn'));
      expect(await screen.findByText(item.display)).toBeInTheDocument();
    }

    // Verify file manifest role badges
    const filesSection = screen.getByTestId('project-files-section');
    expect(within(filesSection).getByText('PMM')).toBeInTheDocument();
    expect(within(filesSection).getByText('BLEND')).toBeInTheDocument();
    expect(within(filesSection).getByText('VMD')).toBeInTheDocument();

    // Create a new project with a custom projectType
    await user.click(screen.getByTestId('projects-new-btn'));
    fireEvent.change(screen.getByTestId('project-create-slug'), { target: { value: 'custom-shot-02' } });
    fireEvent.change(screen.getByTestId('project-create-name'), { target: { value: '定制合成镜头 02' } });
    fireEvent.change(screen.getByTestId('project-create-type'), { target: { value: 'ue5_cinematic' } });
    fireEvent.change(screen.getByTestId('project-create-tags'), { target: { value: 'UE5, 60fps' } });
    await user.click(screen.getByTestId('project-create-submit-btn'));

    expect(await screen.findByTestId('project-card-custom-shot-02')).toHaveTextContent('ue5_cinematic');
    expect(onNotify).toHaveBeenCalledWith('success', '已创建工程 定制合成镜头 02', 'custom-shot-02');
  });

  it('handles desktop pack/upload, restore preview/apply, live cancel button, and TASK_CANCELLED string rejection as info toast', async () => {
    const user = userEvent.setup();
    const onNotify = vi.fn();

    const packOkResult: PackUploadProjectResult = {
      ok: true,
      localProject: {
        ...SAMPLE_PROJECT_DETAIL,
        project: {
          ...SAMPLE_PROJECT_SUMMARY,
          currentRevisionNo: 2,
          fileCount: 4,
          totalBytes: 40960,
        },
      },
      remoteSynced: true,
      uploadedBlobs: 1,
      skippedBlobs: 3,
      uploadedBytes: 8192,
      previousRevisionNo: 1,
      isUpdate: true,
      packedBatchCount: 1,
      packedArchiveBytes: 4096,
      message: '已生成工程快照 r2 并同步至 NAS',
    };

    const previewResult: ProjectRestorePreview = {
      slug: 'ep01-mv',
      revisionNo: 2,
      targetDir: 'F:\\Projects\\EP01',
      targetExists: true,
      toAddCount: 1,
      toAddBytes: 4096,
      toUpdateCount: 1,
      toUpdateBytes: 12288,
      unchangedCount: 2,
      localOnlyCount: 0,
      sampleAdd: ['audio/bgm.wav'],
      sampleUpdate: ['scene/main.pmm'],
      sampleLocalOnly: [],
      sourceUsed: 'nas',
    };

    const applyResult: ProjectRestoreApplyResult = {
      ok: true,
      slug: 'ep01-mv',
      revisionNo: 2,
      targetDir: 'F:\\Projects\\EP01',
      addedFiles: 1,
      updatedFiles: 1,
      unchangedFiles: 2,
      removedFiles: 0,
      downloadedBlobs: 2,
      downloadedBytes: 16384,
      backupDir: 'F:\\Projects\\EP01\\.mv-project-backup-20261229',
      message: '工程已安全恢复',
    };

    let rejectNextPackWithCancel = false;
    const invokeMock = vi.fn(async (cmd: string) => {
      if (cmd === 'pack_and_upload_project_v2') {
        if (rejectNextPackWithCancel) {
          return Promise.reject('TASK_CANCELLED: 已取消工程快照上传');
        }
        return packOkResult;
      }
      if (cmd === 'preview_project_restore_v2') return previewResult;
      if (cmd === 'apply_project_restore_v2') return applyResult;
      if (cmd === 'list_references_v2') return { references: [], total: 0 };
      if (cmd === 'cancel_transfer_task') {
        return { ok: true, cancelled: true, taskId: 'proj-task-1' };
      }
      throw new Error(`Unexpected IPC command: ${cmd}`);
    });
    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke: invokeMock,
    };

    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes('/api/v2/tools')) return makeJsonResponse({ bundles: [], total: 0 });
      if (url.includes('/api/v2/references')) return makeJsonResponse({ references: [], total: 0 });
      if (url.includes('/api/v2/projects/ep01-mv')) {
        // Simulate NAS copy still holding remote-only reference even after packAndUploadProject returns stale local refs
        if (url.includes('revisionNo=2')) {
          return makeJsonResponse({
            ...SAMPLE_PROJECT_DETAIL,
            project: { ...SAMPLE_PROJECT_SUMMARY, currentRevisionNo: 2, fileCount: 4, totalBytes: 40960 },
            references: [
              ...SAMPLE_PROJECT_DETAIL.references,
              {
                id: 'ref-nas-only',
                projectSlug: 'ep01-mv',
                refKind: 'audio',
                roleLabel: 'BGM',
                targetType: 'external',
                targetId: 'nas://audio/bgm.wav',
                targetCommitId: '',
                targetBranch: '',
                displayName: 'NAS 远端音乐引用',
                notes: '',
                required: true,
                createdAt: '2026-12-29T09:00:00Z',
                updatedAt: '2026-12-29T09:00:00Z',
              },
            ],
          });
        }
        return makeJsonResponse(SAMPLE_PROJECT_DETAIL);
      }
      if (url.includes('/api/v2/projects')) {
        return makeJsonResponse({ projects: [SAMPLE_PROJECT_SUMMARY], total: 1 });
      }
      return makeJsonResponse({}, 404);
    }) as typeof fetch;
    globalThis.fetch = fetchMock;

    const liveTransfers: LiveTransferStatus = {
      uploadBytesPerSec: 1024 * 1024,
      downloadBytesPerSec: 0,
      activeCount: 1,
      serverTime: '2026-12-29T10:00:00Z',
      tasks: [
        {
          id: 'proj-task-1',
          kind: 'project_upload',
          title: '打包工程快照 ep01-mv',
          direction: 'upload',
          status: 'running',
          stage: '上传分块',
          message: '2/4',
          progress: 0.5,
          transferredBytes: 16384,
          totalBytes: 32768,
          uploadBytesPerSec: 1024 * 1024,
          downloadBytesPerSec: 0,
          startedAt: '2026-12-29T09:59:55Z',
          updatedAt: '2026-12-29T10:00:00Z',
          cancellable: true,
          jobId: null,
        },
      ],
    };

    render(
      <ProjectsView
        library={SAMPLE_LIBRARY}
        isDockerServer={false}
        liveTransfers={liveTransfers}
        onNotify={onNotify}
      />,
    );

    // Live banner cancel button
    expect(await screen.findByTestId('projects-live-progress-banner')).toHaveTextContent('50%');
    await user.click(screen.getByTestId('projects-cancel-task-btn'));
    await waitFor(() => {
      expect(invokeMock).toHaveBeenCalledWith('cancel_transfer_task', { taskId: 'proj-task-1' });
    });

    // Pack and upload snapshot succeeds -> r2, and re-fetches active NAS copy so remote-only refs stay visible
    await user.type(screen.getByTestId('project-pack-changelog-input'), '新增音频轨');
    await user.click(screen.getByTestId('project-pack-upload-btn'));
    expect(await screen.findByTestId('project-pack-result')).toHaveTextContent(
      '已生成工程快照 r2 并同步至 NAS',
    );
    expect(await screen.findByText('NAS 远端音乐引用')).toBeInTheDocument();
    expect(invokeMock).toHaveBeenCalledWith('pack_and_upload_project_v2', {
      request: expect.objectContaining({
        slug: 'ep01-mv',
        sourceDir: 'F:\\Projects\\EP01',
        changelog: '新增音频轨',
        pushToNas: true,
      }),
    });

    // Preview & apply restore (verifying byte counts + sample lists)
    await user.click(screen.getByTestId('project-restore-preview-btn'));
    const previewCard = await screen.findByTestId('project-restore-preview');
    expect(previewCard).toHaveTextContent('新增 1');
    expect(previewCard).toHaveTextContent('4.00 KB');
    expect(previewCard).toHaveTextContent('12.0 KB');
    expect(previewCard).toHaveTextContent('audio/bgm.wav');
    expect(previewCard).toHaveTextContent('scene/main.pmm');
    await user.click(screen.getByTestId('project-restore-apply-btn'));
    expect(await screen.findByTestId('project-restore-result')).toHaveTextContent('工程已安全恢复');

    // Raw string cancellation from Tauri IPC -> info toast (NOT error)
    onNotify.mockClear();
    rejectNextPackWithCancel = true;
    await user.click(screen.getByTestId('project-pack-upload-btn'));
    await waitFor(() => {
      expect(onNotify).toHaveBeenCalledWith(
        'info',
        '已取消工程快照上传',
        expect.any(String),
      );
    });
    expect(onNotify.mock.calls.some(([kind]) => kind === 'error')).toBe(false);
  });

  it('ignores stale pack/upload responses after switching projects and clears depReport when removing a reference', async () => {
    const user = userEvent.setup();
    const onNotify = vi.fn();

    const secondSummary: ProjectSummary = {
      ...SAMPLE_PROJECT_SUMMARY,
      slug: 'ep02-scene',
      name: 'EP02 灯光渲染场景',
      localDir: 'F:\\Projects\\EP02',
      currentRevisionNo: 1,
      referenceCount: 0,
    };
    const secondDetail: ProjectDetail = {
      project: secondSummary,
      files: [],
      revisions: [],
      references: [],
    };

    let resolvePack!: (val: PackUploadProjectResult) => void;
    const invokeMock = vi.fn(async (cmd: string) => {
      if (cmd === 'list_references_v2') return { references: [], total: 0 };
      if (cmd === 'pack_and_upload_project_v2') {
        return new Promise<PackUploadProjectResult>((resolve) => {
          resolvePack = resolve;
        });
      }
      throw new Error(`Unexpected IPC command: ${cmd}`);
    });
    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke: invokeMock,
    };

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = (init?.method ?? 'GET').toUpperCase();
      if (url.includes('/api/v2/tools')) return makeJsonResponse({ bundles: [], total: 0 });
      if (url.includes('/api/v2/references')) return makeJsonResponse({ references: [], total: 0 });
      if (url.includes('/api/v2/projects/ep01-mv/references/ref-pmx-1') && method === 'DELETE') {
        return makeJsonResponse({ ok: true, slug: 'ep01-mv', refId: 'ref-pmx-1' });
      }
      if (url.includes('/api/v2/projects/ep01-mv/dependencies')) {
        return makeJsonResponse(SAMPLE_DEPS_REPORT);
      }
      if (url.includes('/api/v2/projects/ep01-mv')) return makeJsonResponse(SAMPLE_PROJECT_DETAIL);
      if (url.includes('/api/v2/projects/ep02-scene')) return makeJsonResponse(secondDetail);
      if (url.includes('/api/v2/projects')) {
        return makeJsonResponse({ projects: [SAMPLE_PROJECT_SUMMARY, secondSummary], total: 2 });
      }
      return makeJsonResponse({}, 404);
    }) as typeof fetch;

    render(<ProjectsView library={SAMPLE_LIBRARY} isDockerServer={false} onNotify={onNotify} />);

    await screen.findByTestId('project-ref-row-ref-pmx-1');
    await user.click(screen.getByTestId('project-check-deps-btn'));
    expect(await screen.findByTestId('project-deps-report')).toBeInTheDocument();

    // Deleting a reference clears depReport so stale counts never linger
    await user.click(screen.getByTestId('project-ref-remove-ref-pmx-1'));
    await waitFor(() => {
      expect(screen.queryByTestId('project-deps-report')).not.toBeInTheDocument();
    });

    // Start in-flight pack/upload on ep01-mv, then switch to ep02-scene before it resolves
    await user.click(screen.getByTestId('project-pack-upload-btn'));
    await user.click(screen.getByTestId('project-card-ep02-scene'));
    expect(await screen.findByRole('heading', { name: 'EP02 灯光渲染场景' })).toBeInTheDocument();

    // Resolve stale ep01-mv upload; must NOT overwrite ep02-scene or leave pack button disabled
    resolvePack({
      ok: true,
      localProject: {
        ...SAMPLE_PROJECT_DETAIL,
        project: { ...SAMPLE_PROJECT_SUMMARY, currentRevisionNo: 2 },
      },
      remoteSynced: false,
      uploadedBlobs: 1,
      skippedBlobs: 2,
      uploadedBytes: 4096,
      message: 'STALE_EP01_RESULT',
    });

    await waitFor(() => {
      expect(screen.getByTestId('project-pack-upload-btn')).not.toBeDisabled();
    });
    expect(screen.getByRole('heading', { name: 'EP02 灯光渲染场景' })).toBeInTheDocument();
    expect(screen.queryByTestId('project-pack-result')).not.toBeInTheDocument();
  });

  it('shows Docker read-only banner and hides local pack/restore forms when isDockerServer=true', async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes('/api/v2/tools')) return makeJsonResponse({ bundles: [], total: 0 });
      if (url.includes('/api/v2/references')) return makeJsonResponse({ references: [], total: 0 });
      if (url.includes('/api/v2/projects/ep01-mv')) {
        // Simulate NAS copy still holding remote-only reference even after packAndUploadProject returns stale local refs
        if (url.includes('revisionNo=2')) {
          return makeJsonResponse({
            ...SAMPLE_PROJECT_DETAIL,
            project: { ...SAMPLE_PROJECT_SUMMARY, currentRevisionNo: 2, fileCount: 4, totalBytes: 40960 },
            references: [
              ...SAMPLE_PROJECT_DETAIL.references,
              {
                id: 'ref-nas-only',
                projectSlug: 'ep01-mv',
                refKind: 'audio',
                roleLabel: 'BGM',
                targetType: 'external',
                targetId: 'nas://audio/bgm.wav',
                targetCommitId: '',
                targetBranch: '',
                displayName: 'NAS 远端音乐引用',
                notes: '',
                required: true,
                createdAt: '2026-12-29T09:00:00Z',
                updatedAt: '2026-12-29T09:00:00Z',
              },
            ],
          });
        }
        return makeJsonResponse(SAMPLE_PROJECT_DETAIL);
      }
      if (url.includes('/api/v2/projects')) {
        return makeJsonResponse({ projects: [SAMPLE_PROJECT_SUMMARY], total: 1 });
      }
      return makeJsonResponse({}, 404);
    }) as typeof fetch;
    globalThis.fetch = fetchMock;

    render(<ProjectsView library={SAMPLE_LIBRARY} isDockerServer={true} />);

    expect(await screen.findByTestId('projects-docker-banner')).toBeInTheDocument();
    expect(screen.queryByTestId('project-pack-upload-btn')).not.toBeInTheDocument();
    expect(screen.queryByTestId('project-restore-apply-btn')).not.toBeInTheDocument();
    expect(screen.queryByTestId('projects-scope-local')).not.toBeInTheDocument();
    // References & dependency check still available on server
    expect(screen.getByTestId('project-check-deps-btn')).toBeInTheDocument();
    expect(screen.getByTestId('project-add-ref-btn')).toBeInTheDocument();
  });
});
