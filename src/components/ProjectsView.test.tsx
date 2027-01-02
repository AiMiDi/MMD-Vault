import { Profiler } from 'react';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ProjectsView } from './ProjectsView';
import { ProjectVersionTimeline } from './ProjectVersionTimeline';
import { TopHeader } from './TopHeader';
import type { LiveTransferStatus } from '../types/collab';
import type { LibraryTreeResponse } from '../types/models';
import type {
  PackUploadProjectResult,
  ProjectDependencyReport,
  ProjectDetail,
  ProjectRestoreApplyResult,
  ProjectRestorePreview,
  ProjectRevisionDiff,
  ProjectSummary,
  PruneProjectRevisionsResult,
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
    const invokeMock = vi.fn(async (cmd: string, _args?: unknown) => {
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

  it('renders version timeline with branches/tags/release/changedFiles, switches branches, creates/deletes refs, toggles release, edits metadata, compares diffs, rolls back, prunes, and views historical snapshot refs', async () => {
    const user = userEvent.setup();
    const onNotify = vi.fn();

    const makeVersionedDetail = (): ProjectDetail => ({
      project: {
        ...SAMPLE_PROJECT_SUMMARY,
        activeBranch: 'main',
        currentRevisionNo: 2,
        currentRevisionId: 'rev-proj-2',
      },
      files: SAMPLE_PROJECT_DETAIL.files,
      revisions: [
        {
          id: 'rev-proj-3',
          projectSlug: 'ep01-mv',
          revisionNo: 3,
          parentRevisionId: 'rev-proj-2',
          branchName: 'feat/lighting',
          versionLabel: 'v1.1-lit',
          isRelease: false,
          branches: ['feat/lighting'],
          tags: [],
          contentHash: 'cccc3333',
          changelog: '调整三点布光',
          sourceNode: 'laptop-win',
          fileCount: 4,
          totalBytes: 40960,
          changedFilesJson: '{"added":["light/rig.blend"],"modified":["scene/main.pmm"],"removed":[]}',
          createdAt: '2026-12-29T10:00:00Z',
        },
        {
          id: 'rev-proj-2',
          projectSlug: 'ep01-mv',
          revisionNo: 2,
          parentRevisionId: 'rev-proj-1',
          branchName: 'main',
          versionLabel: 'v1.0',
          isRelease: true,
          branches: ['main'],
          tags: ['release-1.0'],
          contentHash: 'bbbb2222',
          changelog: '主干完成版',
          sourceNode: 'studio-win',
          fileCount: 3,
          totalBytes: 32768,
          changedFilesJson: '{"added":["audio/bgm.wav"],"modified":["render/lookdev.blend"],"removed":["tmp.txt"]}',
          createdAt: '2026-12-29T09:00:00Z',
        },
        {
          id: 'rev-proj-1',
          projectSlug: 'ep01-mv',
          revisionNo: 1,
          parentRevisionId: null,
          branchName: 'main',
          versionLabel: 'v0.1',
          isRelease: false,
          branches: [],
          tags: [],
          contentHash: 'aaaa1111',
          changelog: '初始草稿',
          sourceNode: 'studio-win',
          fileCount: 2,
          totalBytes: 16384,
          changedFilesJson: '{"added":["scene/main.pmm"],"modified":[],"removed":[]}',
          createdAt: '2026-12-29T08:00:00Z',
        },
      ],
      references: SAMPLE_PROJECT_DETAIL.references,
      refs: [
        {
          id: 'pref-main',
          projectSlug: 'ep01-mv',
          kind: 'branch',
          name: 'main',
          targetRevisionId: 'rev-proj-2',
          targetRevisionNo: 2,
          isProtected: true,
          createdAt: '2026-12-29T08:00:00Z',
          updatedAt: '2026-12-29T09:00:00Z',
        },
        {
          id: 'pref-feat',
          projectSlug: 'ep01-mv',
          kind: 'branch',
          name: 'feat/lighting',
          targetRevisionId: 'rev-proj-3',
          targetRevisionNo: 3,
          isProtected: false,
          createdAt: '2026-12-29T10:00:00Z',
          updatedAt: '2026-12-29T10:00:00Z',
        },
        {
          id: 'pref-tag',
          projectSlug: 'ep01-mv',
          kind: 'tag',
          name: 'release-1.0',
          targetRevisionId: 'rev-proj-2',
          targetRevisionNo: 2,
          isProtected: false,
          createdAt: '2026-12-29T09:00:00Z',
          updatedAt: '2026-12-29T09:00:00Z',
        },
      ],
    });

    let state = makeVersionedDetail();
    const diffPayload: ProjectRevisionDiff = {
      projectSlug: 'ep01-mv',
      fromRevisionNo: 1,
      toRevisionNo: 2,
      fromBranch: 'main',
      toBranch: 'main',
      fromLabel: 'v0.1',
      toLabel: 'v1.0',
      addedFiles: [
        {
          relPath: 'audio/bgm.wav',
          fileRole: 'audio',
          oldHash: null,
          newHash: 'h-new',
          oldSize: null,
          newSize: 8192,
          sizeDelta: 8192,
        },
      ],
      modifiedFiles: [
        {
          relPath: 'render/lookdev.blend',
          fileRole: 'blend',
          oldHash: 'h-1',
          newHash: 'h-2',
          oldSize: 10240,
          newSize: 12288,
          sizeDelta: 2048,
        },
      ],
      removedFiles: [
        {
          relPath: 'tmp.txt',
          fileRole: 'other',
          oldHash: 'h-del',
          newHash: null,
          oldSize: 1024,
          newSize: null,
          sizeDelta: -1024,
        },
      ],
      unchangedCount: 1,
      totalSizeDelta: 9216,
      refDiffs: [
        {
          key: 'ref-pmx-1',
          refKind: 'pmx',
          displayName: '安克雷奇-睡衣',
          roleLabel: '主角',
          change: 'modified',
          oldTarget: 'asset-anch-pajama',
          newTarget: 'asset-anch-pajama',
          oldCommit: 'commit-v1',
          newCommit: 'commit-v2',
          oldBranch: 'main',
          newBranch: 'main',
        },
      ],
    };

    const prunePayload: PruneProjectRevisionsResult = {
      ok: true,
      slug: 'ep01-mv',
      deletedRevisionNos: [1],
      skippedProtected: ['r2(main,tag:release-1.0,release)', 'r3(feat/lighting)'],
      freedBlobCandidates: 2,
    };

    const calls: Array<{ method: string; url: string; body?: unknown }> = [];
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = (init?.method ?? 'GET').toUpperCase();
      const body = init?.body ? JSON.parse(String(init.body)) : undefined;
      calls.push({ method, url, body });

      if (url.includes('/api/v2/tools')) return makeJsonResponse({ bundles: [], total: 0 });
      if (url.includes('/api/v2/references')) return makeJsonResponse({ references: [], total: 0 });

      if (url.includes('/api/v2/projects/ep01-mv/compare')) {
        return makeJsonResponse(diffPayload);
      }
      if (url.includes('/api/v2/projects/ep01-mv/switch-branch') && method === 'POST') {
        const b = String((body as { branchName: string }).branchName);
        const targetRef = state.refs?.find((r) => r.kind === 'branch' && r.name === b);
        state = {
          ...state,
          project: {
            ...state.project,
            activeBranch: b,
            currentRevisionNo: targetRef?.targetRevisionNo ?? state.project.currentRevisionNo,
          },
        };
        return makeJsonResponse(state);
      }
      if (url.includes('/api/v2/projects/ep01-mv/refs') && method === 'POST') {
        const req = body as { kind: 'branch' | 'tag'; name: string; targetRevisionNo: number };
        const newRef = {
          id: `pref-${req.kind}-${req.name}`,
          projectSlug: 'ep01-mv',
          kind: req.kind,
          name: req.name,
          targetRevisionId: `rev-proj-${req.targetRevisionNo}`,
          targetRevisionNo: req.targetRevisionNo,
          isProtected: false,
          createdAt: '2026-12-29T11:00:00Z',
          updatedAt: '2026-12-29T11:00:00Z',
        };
        state = {
          ...state,
          refs: [...(state.refs ?? []), newRef],
          revisions: state.revisions.map((r) =>
            r.revisionNo === req.targetRevisionNo
              ? {
                  ...r,
                  branches:
                    req.kind === 'branch'
                      ? [...(r.branches ?? []), req.name]
                      : r.branches,
                  tags: req.kind === 'tag' ? [...(r.tags ?? []), req.name] : r.tags,
                }
              : r,
          ),
        };
        return makeJsonResponse(state);
      }
      if (url.includes('/api/v2/projects/ep01-mv/refs?') && method === 'DELETE') {
        const u = new URL(url, 'http://localhost');
        const kind = u.searchParams.get('kind');
        const name = u.searchParams.get('name');
        state = {
          ...state,
          refs: (state.refs ?? []).filter((r) => !(r.kind === kind && r.name === name)),
          revisions: state.revisions.map((r) => ({
            ...r,
            branches: kind === 'branch' ? (r.branches ?? []).filter((b) => b !== name) : r.branches,
            tags: kind === 'tag' ? (r.tags ?? []).filter((t) => t !== name) : r.tags,
          })),
        };
        return makeJsonResponse(state);
      }
      if (url.match(/\/api\/v2\/projects\/ep01-mv\/revisions\/\d+$/) && method === 'PATCH') {
        const revNo = Number(url.split('/').pop());
        const patch = body as { versionLabel?: string; changelog?: string; isRelease?: boolean };
        state = {
          ...state,
          revisions: state.revisions.map((r) =>
            r.revisionNo === revNo
              ? {
                  ...r,
                  versionLabel: patch.versionLabel ?? r.versionLabel,
                  changelog: patch.changelog ?? r.changelog,
                  isRelease: patch.isRelease ?? r.isRelease,
                }
              : r,
          ),
        };
        return makeJsonResponse(state);
      }
      if (url.includes('/api/v2/projects/ep01-mv/rollback') && method === 'POST') {
        const req = body as { targetRevisionNo: number; restoreReferences?: boolean };
        const rolledRev = {
          id: 'rev-proj-4',
          projectSlug: 'ep01-mv',
          revisionNo: 4,
          parentRevisionId: state.project.currentRevisionId,
          branchName: state.project.activeBranch || 'main',
          versionLabel: '',
          isRelease: false,
          branches: [state.project.activeBranch || 'main'],
          tags: [],
          contentHash: 'dddd4444',
          changelog: `回滚至 r${req.targetRevisionNo}`,
          sourceNode: 'studio-win',
          fileCount: 2,
          totalBytes: 16384,
          changedFilesJson: '{"added":[],"modified":["scene/main.pmm"],"removed":[]}',
          createdAt: '2026-12-29T12:00:00Z',
        };
        state = {
          ...state,
          project: {
            ...state.project,
            currentRevisionNo: 4,
            currentRevisionId: 'rev-proj-4',
          },
          revisions: [rolledRev, ...state.revisions],
        };
        return makeJsonResponse(state);
      }
      if (url.includes('/api/v2/projects/ep01-mv/prune') && method === 'POST') {
        state = {
          ...state,
          revisions: state.revisions.filter((r) => r.revisionNo !== 1),
        };
        return makeJsonResponse(prunePayload);
      }
      if (url.includes('/api/v2/projects/ep01-mv?revisionNo=1')) {
        return makeJsonResponse({
          ...state,
          viewedRevisionNo: 1,
          viewedReferences: [
            {
              id: 'ref-old-v1',
              projectSlug: 'ep01-mv',
              refKind: 'pmx',
              roleLabel: '主角',
              targetType: 'asset',
              targetId: 'asset-anch-pajama',
              targetCommitId: 'commit-v0',
              targetBranch: 'main',
              displayName: '旧版快照引用-r1',
              notes: '',
              required: true,
              createdAt: '2026-12-29T08:00:00Z',
              updatedAt: '2026-12-29T08:00:00Z',
            },
          ],
        });
      }
      if (url.includes('/api/v2/projects/ep01-mv')) {
        return makeJsonResponse(state);
      }
      if (url.includes('/api/v2/projects')) {
        return makeJsonResponse({ projects: [state.project], total: 1 });
      }
      return makeJsonResponse({}, 404);
    }) as typeof fetch;

    render(<ProjectsView library={SAMPLE_LIBRARY} isDockerServer={false} onNotify={onNotify} />);

    // Timeline renders branches, tags, release badge, changedFilesJson counts, and accurate nextRevNo (r4 > r3!)
    const timeline = await screen.findByTestId('project-version-timeline');
    expect(within(timeline).getByTestId('project-rev-row-2')).toHaveTextContent('正式版');
    expect(within(timeline).getByTestId('project-rev-row-2')).toHaveTextContent('release-1.0');
    expect(within(timeline).getByTestId('project-rev-row-2')).toHaveTextContent('+1');
    expect(within(timeline).getByTestId('project-rev-row-2')).toHaveTextContent('~1');
    expect(within(timeline).getByTestId('project-rev-row-2')).toHaveTextContent('-1');
    expect(screen.getByTestId('project-pack-upload-btn')).toHaveTextContent('→ r4');

    // View historical revision r1 -> amber banner + historical snapshot references badge + toggle
    await user.click(within(screen.getByTestId('project-rev-row-1')).getByText('初始草稿'));
    expect(await screen.findByTestId('project-historical-banner')).toHaveTextContent('r1');
    expect(await screen.findByTestId('project-refs-mode-badge')).toHaveTextContent('历史快照引用 r1');
    expect(await screen.findByText('旧版快照引用-r1')).toBeInTheDocument();
    await user.click(screen.getByTestId('project-refs-toggle-current'));
    expect(screen.getByTestId('project-refs-mode-badge')).toHaveTextContent('当前工程引用');
    await user.click(screen.getByTestId('project-return-head-btn'));
    await waitFor(() => {
      expect(screen.queryByTestId('project-historical-banner')).not.toBeInTheDocument();
    });

    // Switch branch via header select
    await user.selectOptions(screen.getByTestId('project-branch-select'), 'feat/lighting');
    await waitFor(() => {
      expect(screen.getByTestId('project-active-branch-badge')).toHaveTextContent('feat/lighting');
    });

    // Switch back to main so feat/lighting becomes deletable later
    await user.selectOptions(screen.getByTestId('project-branch-select'), 'main');
    await waitFor(() => {
      expect(screen.getByTestId('project-active-branch-badge')).toHaveTextContent('main');
    });

    // Create a branch & tag on r2, then delete tag release-1.0 and branch feat/lighting
    await user.click(screen.getByTestId('project-rev-branch-2'));
    await user.type(screen.getByTestId('project-inline-branch-input'), 'exp/color');
    await user.click(screen.getByTestId('project-inline-branch-submit-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('project-branch-filter-exp/color')).toBeInTheDocument();
    });

    await user.click(screen.getByTestId('project-rev-tag-2'));
    await user.type(screen.getByTestId('project-inline-tag-input'), 'qa-pass');
    await user.click(screen.getByTestId('project-inline-tag-submit-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('project-ref-delete-tag-qa-pass')).toBeInTheDocument();
    });

    await user.click(screen.getByTestId('project-ref-delete-tag-qa-pass'));
    await waitFor(() => {
      expect(screen.queryByTestId('project-ref-delete-tag-qa-pass')).not.toBeInTheDocument();
    });
    expect(screen.queryByTestId('project-ref-delete-branch-main')).not.toBeInTheDocument();
    await user.click(screen.getByTestId('project-ref-delete-branch-exp/color'));
    await waitFor(() => {
      expect(screen.queryByTestId('project-ref-delete-branch-exp/color')).not.toBeInTheDocument();
    });

    // Toggle release star & edit revision metadata on r3
    await user.click(screen.getByTestId('project-rev-release-3'));
    await waitFor(() => {
      expect(screen.getByTestId('project-rev-row-3')).toHaveTextContent('正式版');
    });
    await user.click(screen.getByTestId('project-rev-edit-3'));
    fireEvent.change(screen.getByTestId('project-inline-edit-label'), { target: { value: 'v1.2-final' } });
    fireEvent.change(screen.getByTestId('project-inline-edit-changelog'), { target: { value: '最终灯光' } });
    await user.click(screen.getByTestId('project-inline-edit-save-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('project-rev-row-3')).toHaveTextContent('v1.2-final');
      expect(screen.getByTestId('project-rev-row-3')).toHaveTextContent('最终灯光');
    });

    // Compare r1 and r2 -> renders both file diffs and reference diffs
    await user.click(screen.getByTestId('project-rev-compare-1'));
    await user.click(screen.getByTestId('project-rev-compare-2'));
    await user.click(screen.getByTestId('project-compare-run-btn'));
    const diffPanel = await screen.findByTestId('project-diff-panel');
    expect(diffPanel).toHaveTextContent('+新增 1');
    expect(diffPanel).toHaveTextContent('~修改 1');
    expect(diffPanel).toHaveTextContent('-删除 1');
    expect(diffPanel).toHaveTextContent('未变 1');
    expect(diffPanel).toHaveTextContent('audio/bgm.wav');
    expect(diffPanel).toHaveTextContent('render/lookdev.blend');
    expect(diffPanel).toHaveTextContent('tmp.txt');
    expect(diffPanel).toHaveTextContent('安克雷奇-睡衣');
    expect(diffPanel).toHaveTextContent('commit-v1');
    expect(diffPanel).toHaveTextContent('commit-v2');

    // Rollback to r1 (restoreReferences defaults checked)
    await user.click(screen.getByTestId('project-rev-rollback-1'));
    expect(screen.getByTestId('project-inline-rollback-refs-checkbox')).toBeChecked();
    await user.click(screen.getByTestId('project-inline-rollback-confirm-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('project-rev-row-4')).toHaveTextContent('回滚至 r1');
    });
    const rollbackCall = calls.find((c) => c.url.includes('/rollback') && c.method === 'POST');
    expect(rollbackCall?.body).toEqual(
      expect.objectContaining({ targetRevisionNo: 1, branchName: 'main', restoreReferences: true }),
    );

    // Prune old history
    await user.click(screen.getByTestId('project-prune-toggle-btn'));
    fireEvent.change(screen.getByTestId('project-prune-keep-input'), { target: { value: '2' } });
    await user.click(screen.getByTestId('project-prune-confirm-btn'));
    expect(await screen.findByTestId('project-prune-result')).toHaveTextContent('已清理 1 个修订');
    expect(screen.getByTestId('project-prune-result')).toHaveTextContent('跳过受保护 2 项');
    expect(screen.getByTestId('project-prune-result')).toHaveTextContent('可回收对象 2 个');
  });

  it('passes branchName, versionLabel, and isRelease when packing and uploading a snapshot', async () => {
    const user = userEvent.setup();
    const invokeMock = vi.fn(async (cmd: string, _args?: unknown) => {
      if (cmd === 'list_references_v2') return { references: [], total: 0 };
      if (cmd === 'pack_and_upload_project_v2') {
        return {
          ok: true,
          localProject: {
            ...SAMPLE_PROJECT_DETAIL,
            project: {
              ...SAMPLE_PROJECT_SUMMARY,
              activeBranch: 'exp/render',
              currentRevisionNo: 2,
            },
          },
          remoteSynced: true,
          uploadedBlobs: 1,
          skippedBlobs: 2,
          uploadedBytes: 4096,
          message: 'ok',
        } satisfies PackUploadProjectResult;
      }
      throw new Error(`Unexpected IPC command: ${cmd}`);
    });
    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke: invokeMock,
    };

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes('/api/v2/tools')) return makeJsonResponse({ bundles: [], total: 0 });
      if (url.includes('/api/v2/references')) return makeJsonResponse({ references: [], total: 0 });
      if (url.includes('/api/v2/projects/ep01-mv')) return makeJsonResponse(SAMPLE_PROJECT_DETAIL);
      if (url.includes('/api/v2/projects')) {
        return makeJsonResponse({ projects: [SAMPLE_PROJECT_SUMMARY], total: 1 });
      }
      return makeJsonResponse({}, 404);
    }) as typeof fetch;

    render(<ProjectsView library={SAMPLE_LIBRARY} isDockerServer={false} />);

    const branchInput = await screen.findByTestId('project-pack-branch-input');
    fireEvent.change(branchInput, { target: { value: 'exp/render' } });
    fireEvent.change(screen.getByTestId('project-pack-label-input'), { target: { value: 'v1.0-rough' } });
    await user.click(screen.getByTestId('project-pack-release-checkbox'));
    await user.click(screen.getByTestId('project-pack-upload-btn'));

    await waitFor(() => {
      expect(invokeMock).toHaveBeenCalledWith('pack_and_upload_project_v2', {
        request: expect.objectContaining({
          slug: 'ep01-mv',
          branchName: 'exp/render',
          versionLabel: 'v1.0-rough',
          isRelease: true,
        }),
      });
    });
  });

  it('omits isRelease when unchecked during packAndUploadProject so no-op re-sync cannot clear release flag', async () => {
    const user = userEvent.setup();
    const invokeMock = vi.fn(async (cmd: string, _args?: unknown) => {
      if (cmd === 'list_references_v2') return { references: [], total: 0 };
      if (cmd === 'pack_and_upload_project_v2') {
        return {
          ok: true,
          localProject: SAMPLE_PROJECT_DETAIL,
          remoteSynced: false,
          uploadedBlobs: 0,
          skippedBlobs: 3,
          uploadedBytes: 0,
          message: 'unchanged',
        } satisfies PackUploadProjectResult;
      }
      throw new Error(`Unexpected IPC command: ${cmd}`);
    });
    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke: invokeMock,
    };

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes('/api/v2/tools')) return makeJsonResponse({ bundles: [], total: 0 });
      if (url.includes('/api/v2/references')) return makeJsonResponse({ references: [], total: 0 });
      if (url.includes('/api/v2/projects/ep01-mv')) return makeJsonResponse(SAMPLE_PROJECT_DETAIL);
      if (url.includes('/api/v2/projects')) {
        return makeJsonResponse({ projects: [SAMPLE_PROJECT_SUMMARY], total: 1 });
      }
      return makeJsonResponse({}, 404);
    }) as typeof fetch;

    render(<ProjectsView library={SAMPLE_LIBRARY} isDockerServer={false} />);
    await screen.findByTestId('project-pack-upload-btn');
    await user.click(screen.getByTestId('project-pack-upload-btn'));

    await waitFor(() => {
      expect(invokeMock).toHaveBeenCalledWith(
        'pack_and_upload_project_v2',
        expect.objectContaining({
          request: expect.objectContaining({ slug: 'ep01-mv' }),
        }),
      );
    });
    const call = invokeMock.mock.calls.find(([cmd]) => cmd === 'pack_and_upload_project_v2');
    expect(call).toBeDefined();
    const req = (call![1] as { request: Record<string, unknown> }).request;
    expect(req.isRelease).toBeUndefined();
  });

  it('excludes deleted branches with commits from branch switcher and hides switch button on timeline filter', async () => {
    const user = userEvent.setup();

    let state: ProjectDetail = {
      project: {
        ...SAMPLE_PROJECT_SUMMARY,
        activeBranch: 'main',
        currentRevisionNo: 2,
        currentRevisionId: 'rev-2',
      },
      files: SAMPLE_PROJECT_DETAIL.files,
      revisions: [
        {
          id: 'rev-3',
          projectSlug: 'ep01-mv',
          revisionNo: 3,
          parentRevisionId: 'rev-2',
          branchName: 'feat/lighting',
          versionLabel: '',
          isRelease: false,
          branches: ['feat/lighting'],
          tags: [],
          contentHash: 'cccc',
          changelog: '灯光分支提交',
          sourceNode: 'win',
          fileCount: 3,
          totalBytes: 1024,
          changedFilesJson: '{}',
          createdAt: '2026-12-29T10:00:00Z',
        },
        {
          id: 'rev-2',
          projectSlug: 'ep01-mv',
          revisionNo: 2,
          parentRevisionId: null,
          branchName: 'main',
          versionLabel: '',
          isRelease: false,
          branches: ['main'],
          tags: [],
          contentHash: 'bbbb',
          changelog: '主干提交',
          sourceNode: 'win',
          fileCount: 3,
          totalBytes: 1024,
          changedFilesJson: '{}',
          createdAt: '2026-12-29T09:00:00Z',
        },
      ],
      references: [],
      refs: [
        {
          id: 'r-main',
          projectSlug: 'ep01-mv',
          kind: 'branch',
          name: 'main',
          targetRevisionId: 'rev-2',
          targetRevisionNo: 2,
          isProtected: true,
          createdAt: '2026-12-29T09:00:00Z',
          updatedAt: '2026-12-29T09:00:00Z',
        },
        {
          id: 'r-feat',
          projectSlug: 'ep01-mv',
          kind: 'branch',
          name: 'feat/lighting',
          targetRevisionId: 'rev-3',
          targetRevisionNo: 3,
          isProtected: false,
          createdAt: '2026-12-29T10:00:00Z',
          updatedAt: '2026-12-29T10:00:00Z',
        },
      ],
    };

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = (init?.method ?? 'GET').toUpperCase();
      if (url.includes('/api/v2/tools')) return makeJsonResponse({ bundles: [], total: 0 });
      if (url.includes('/api/v2/references')) return makeJsonResponse({ references: [], total: 0 });
      if (url.includes('/api/v2/projects/ep01-mv/refs?') && method === 'DELETE') {
        state = {
          ...state,
          refs: (state.refs ?? []).filter((r) => r.name !== 'feat/lighting'),
          revisions: state.revisions.map((rev) => ({
            ...rev,
            branches: (rev.branches ?? []).filter((b) => b !== 'feat/lighting'),
          })),
        };
        return makeJsonResponse(state);
      }
      if (url.includes('/api/v2/projects/ep01-mv')) return makeJsonResponse(state);
      if (url.includes('/api/v2/projects')) {
        return makeJsonResponse({ projects: [state.project], total: 1 });
      }
      return makeJsonResponse({}, 404);
    }) as typeof fetch;

    render(<ProjectsView library={SAMPLE_LIBRARY} isDockerServer={false} />);

    // Before delete: feat/lighting is live in header select and shows switch button when filtered
    expect(await screen.findByTestId('project-branch-select')).toHaveTextContent('feat/lighting');
    await user.click(screen.getByTestId('project-branch-filter-feat/lighting'));
    expect(screen.getByTestId('project-timeline-switch-branch-btn')).toHaveTextContent(
      '切换至 feat/lighting',
    );

    // Delete feat/lighting while it still owns historical revision r3
    await user.click(screen.getByTestId('project-ref-delete-branch-feat/lighting'));
    await waitFor(() => {
      expect(screen.queryByTestId('project-timeline-switch-branch-btn')).not.toBeInTheDocument();
    });
    // Only main remains live, so branch switcher select hides
    expect(screen.queryByTestId('project-branch-select')).not.toBeInTheDocument();
    // Historical commit r3 is still viewable via its filter pill
    expect(screen.getByTestId('project-rev-row-3')).toBeInTheDocument();
  });

  it('clears historical banner and restore preview when pruning the currently viewed historical revision', async () => {
    const user = userEvent.setup();
    const invokeMock = vi.fn(async (cmd: string) => {
      if (cmd === 'list_references_v2') return { references: [], total: 0 };
      if (cmd === 'preview_project_restore_v2') {
        return {
          slug: 'ep01-mv',
          revisionNo: 1,
          targetDir: 'F:\\Projects\\EP01',
          targetExists: true,
          toAddCount: 1,
          toAddBytes: 1024,
          toUpdateCount: 0,
          toUpdateBytes: 0,
          unchangedCount: 1,
          localOnlyCount: 0,
          sampleAdd: ['old.txt'],
          sampleUpdate: [],
          sampleLocalOnly: [],
          sourceUsed: 'nas',
        } satisfies ProjectRestorePreview;
      }
      throw new Error(`Unexpected IPC command: ${cmd}`);
    });
    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke: invokeMock,
    };

    let state: ProjectDetail = {
      project: {
        ...SAMPLE_PROJECT_SUMMARY,
        activeBranch: 'main',
        currentRevisionNo: 2,
        currentRevisionId: 'rev-2',
      },
      files: SAMPLE_PROJECT_DETAIL.files,
      revisions: [
        {
          id: 'rev-2',
          projectSlug: 'ep01-mv',
          revisionNo: 2,
          parentRevisionId: 'rev-1',
          branchName: 'main',
          versionLabel: 'v2',
          isRelease: false,
          branches: ['main'],
          tags: [],
          contentHash: 'bbbb',
          changelog: '最新版本',
          sourceNode: 'win',
          fileCount: 3,
          totalBytes: 32768,
          changedFilesJson: '{}',
          createdAt: '2026-12-29T09:00:00Z',
        },
        {
          id: 'rev-1',
          projectSlug: 'ep01-mv',
          revisionNo: 1,
          parentRevisionId: null,
          branchName: 'main',
          versionLabel: 'v1',
          isRelease: false,
          branches: [],
          tags: [],
          contentHash: 'aaaa',
          changelog: '即将被清理的旧版',
          sourceNode: 'win',
          fileCount: 1,
          totalBytes: 1024,
          changedFilesJson: '{}',
          createdAt: '2026-12-29T08:00:00Z',
        },
      ],
      references: [],
      refs: [
        {
          id: 'r-main',
          projectSlug: 'ep01-mv',
          kind: 'branch',
          name: 'main',
          targetRevisionId: 'rev-2',
          targetRevisionNo: 2,
          isProtected: true,
          createdAt: '2026-12-29T09:00:00Z',
          updatedAt: '2026-12-29T09:00:00Z',
        },
      ],
    };

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = (init?.method ?? 'GET').toUpperCase();
      if (url.includes('/api/v2/tools')) return makeJsonResponse({ bundles: [], total: 0 });
      if (url.includes('/api/v2/references')) return makeJsonResponse({ references: [], total: 0 });
      if (url.includes('/api/v2/projects/ep01-mv/prune') && method === 'POST') {
        state = {
          ...state,
          revisions: state.revisions.filter((r) => r.revisionNo !== 1),
        };
        return makeJsonResponse({
          ok: true,
          slug: 'ep01-mv',
          deletedRevisionNos: [1],
          skippedProtected: ['r2(main)'],
          freedBlobCandidates: 1,
        } satisfies PruneProjectRevisionsResult);
      }
      if (url.includes('/api/v2/projects/ep01-mv?revisionNo=1')) {
        return makeJsonResponse({ ...state, viewedRevisionNo: 1 });
      }
      if (url.includes('/api/v2/projects/ep01-mv')) return makeJsonResponse(state);
      if (url.includes('/api/v2/projects')) {
        return makeJsonResponse({ projects: [state.project], total: 1 });
      }
      return makeJsonResponse({}, 404);
    }) as typeof fetch;

    render(<ProjectsView library={SAMPLE_LIBRARY} isDockerServer={false} />);

    // View historical revision r1 and generate a restore preview for it
    await user.click(await screen.findByText('即将被清理的旧版'));
    expect(await screen.findByTestId('project-historical-banner')).toHaveTextContent('r1');
    await user.click(screen.getByTestId('project-restore-preview-btn'));
    expect(await screen.findByTestId('project-restore-preview')).toHaveTextContent('old.txt');

    // Prune keeping only 1 revision per branch -> deletes r1, clears banner and restore preview
    await user.click(screen.getByTestId('project-prune-toggle-btn'));
    fireEvent.change(screen.getByTestId('project-prune-keep-input'), { target: { value: '1' } });
    await user.click(screen.getByTestId('project-prune-confirm-btn'));

    await waitFor(() => {
      expect(screen.queryByTestId('project-historical-banner')).not.toBeInTheDocument();
      expect(screen.queryByTestId('project-restore-preview')).not.toBeInTheDocument();
    });
  });

  it('preserves historical files and snapshot references when adding a reference during historical view and hides live dep badges in snapshot mode', async () => {
    const user = userEvent.setup();

    const headDetail: ProjectDetail = {
      project: {
        ...SAMPLE_PROJECT_SUMMARY,
        activeBranch: 'main',
        currentRevisionNo: 2,
        currentRevisionId: 'rev-2',
      },
      files: [
        {
          relPath: 'head-only.blend',
          blake3Hash: 'headhash',
          rawSize: 4096,
          fileRole: 'blend',
          isExecutable: false,
        },
      ],
      revisions: [
        {
          id: 'rev-2',
          projectSlug: 'ep01-mv',
          revisionNo: 2,
          parentRevisionId: 'rev-1',
          branchName: 'main',
          versionLabel: 'v2',
          isRelease: false,
          branches: ['main'],
          tags: [],
          contentHash: 'bbbb',
          changelog: 'HEAD 版本',
          sourceNode: 'win',
          fileCount: 1,
          totalBytes: 4096,
          changedFilesJson: '{}',
          createdAt: '2026-12-29T09:00:00Z',
        },
        {
          id: 'rev-1',
          projectSlug: 'ep01-mv',
          revisionNo: 1,
          parentRevisionId: null,
          branchName: 'main',
          versionLabel: 'v1',
          isRelease: false,
          branches: [],
          tags: [],
          contentHash: 'aaaa',
          changelog: '历史快照版本',
          sourceNode: 'win',
          fileCount: 1,
          totalBytes: 2048,
          changedFilesJson: '{}',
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
          targetCommitId: 'commit-v2',
          targetBranch: 'main',
          displayName: 'HEAD 实时引用',
          notes: '',
          required: true,
          createdAt: '2026-12-29T09:00:00Z',
          updatedAt: '2026-12-29T09:00:00Z',
        },
      ],
      refs: [
        {
          id: 'r-main',
          projectSlug: 'ep01-mv',
          kind: 'branch',
          name: 'main',
          targetRevisionId: 'rev-2',
          targetRevisionNo: 2,
          isProtected: true,
          createdAt: '2026-12-29T09:00:00Z',
          updatedAt: '2026-12-29T09:00:00Z',
        },
      ],
    };

    const histDetail: ProjectDetail = {
      ...headDetail,
      files: [
        {
          relPath: 'history-only.pmm',
          blake3Hash: 'histhash',
          rawSize: 2048,
          fileRole: 'pmm',
          isExecutable: false,
        },
      ],
      viewedRevisionNo: 1,
      viewedReferences: [
        {
          id: 'ref-pmx-1',
          projectSlug: 'ep01-mv',
          refKind: 'pmx',
          roleLabel: '主角',
          targetType: 'asset',
          targetId: 'asset-anch-pajama',
          targetCommitId: 'commit-v1',
          targetBranch: 'main',
          displayName: '历史快照专属引用',
          notes: '',
          required: true,
          createdAt: '2026-12-29T08:00:00Z',
          updatedAt: '2026-12-29T08:00:00Z',
        },
      ],
    };

    let currentHead = headDetail;
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = (init?.method ?? 'GET').toUpperCase();
      if (url.includes('/api/v2/tools')) return makeJsonResponse({ bundles: [], total: 0 });
      if (url.includes('/api/v2/references')) return makeJsonResponse({ references: [], total: 0 });
      if (url.includes('/api/v2/projects/ep01-mv/dependencies')) {
        return makeJsonResponse(SAMPLE_DEPS_REPORT);
      }
      if (url.includes('/api/v2/projects/ep01-mv/references') && method === 'POST') {
        const createdRef = {
          id: 'ref-new-live',
          projectSlug: 'ep01-mv',
          refKind: 'vmd',
          roleLabel: '动作',
          targetType: 'external',
          targetId: 'D:\\new.vmd',
          targetCommitId: '',
          targetBranch: '',
          displayName: '新添加实时引用',
          notes: '',
          required: true,
          createdAt: '2026-12-29T10:00:00Z',
          updatedAt: '2026-12-29T10:00:00Z',
        };
        currentHead = {
          ...currentHead,
          references: [...currentHead.references, createdRef],
        };
        return makeJsonResponse({
          ok: true,
          reference: createdRef,
          project: currentHead,
        });
      }
      if (url.includes('/api/v2/projects/ep01-mv?revisionNo=1')) {
        return makeJsonResponse(histDetail);
      }
      if (url.includes('/api/v2/projects/ep01-mv')) return makeJsonResponse(currentHead);
      if (url.includes('/api/v2/projects')) {
        return makeJsonResponse({ projects: [currentHead.project], total: 1 });
      }
      return makeJsonResponse({}, 404);
    }) as typeof fetch;

    render(<ProjectsView library={SAMPLE_LIBRARY} isDockerServer={false} />);

    // Run dependency check on HEAD so depByRefId has an entry for ref-pmx-1
    await screen.findByTestId('project-check-deps-btn');
    await user.click(screen.getByTestId('project-check-deps-btn'));
    expect(await screen.findByTestId('project-deps-report')).toBeInTheDocument();

    // Switch to historical revision r1: live dep badge must NOT overlay snapshot row
    await user.click(screen.getByText('历史快照版本'));
    expect(await screen.findByText('history-only.pmm')).toBeInTheDocument();
    expect(screen.getByTestId('project-ref-row-ref-pmx-1')).toHaveTextContent('快照记录');
    expect(screen.getByTestId('project-ref-row-ref-pmx-1')).not.toHaveTextContent('发现更新提交 commit-v2');

    // Add a live reference while viewing r1 -> switches table to current refs, keeps historical files intact
    await user.click(screen.getByTestId('project-add-ref-btn'));
    fireEvent.change(screen.getByTestId('project-ref-kind-input'), { target: { value: 'vmd' } });
    fireEvent.change(screen.getByTestId('project-ref-display-input'), { target: { value: '新添加实时引用' } });
    await user.click(screen.getByTestId('project-save-ref-btn'));

    expect(await screen.findByText('新添加实时引用')).toBeInTheDocument();
    // Historical file manifest stays on r1 (NOT overwritten with head-only.blend!)
    expect(screen.getByText('history-only.pmm')).toBeInTheDocument();
    expect(screen.queryByText('head-only.blend')).not.toBeInTheDocument();
    // Toggling back to snapshot r1 still shows original snapshot reference
    await user.click(screen.getByTestId('project-refs-toggle-snapshot'));
    expect(screen.getByText('历史快照专属引用')).toBeInTheDocument();
  });

  it('paginates large file lists, supports memoized search including hash, resets on filter/project/revision changes, and guards >5000 file lists', async () => {
    const user = userEvent.setup();

    const files350 = Array.from({ length: 350 }, (_, idx) => ({
      relPath: `assets/item_${String(idx).padStart(4, '0')}.${idx % 2 === 0 ? 'png' : 'uasset'}`,
      blake3Hash: idx === 349 ? 'deadbeefcafebabe0000111122223333' : `hash${String(idx).padStart(8, '0')}`,
      rawSize: 1024 + idx,
      fileRole: idx % 2 === 0 ? 'image' : 'other',
      isExecutable: false,
    }));

    const detail350: ProjectDetail = {
      project: {
        ...SAMPLE_PROJECT_SUMMARY,
        slug: 'proj-350',
        name: '350 文件工程',
        fileCount: 350,
        currentRevisionNo: 2,
      },
      files: files350,
      revisions: [
        {
          id: 'rev-350-2',
          projectSlug: 'proj-350',
          revisionNo: 2,
          contentHash: 'cccc',
          changelog: '最新版本',
          sourceNode: 'win',
          fileCount: 350,
          totalBytes: 400000,
          changedFilesJson: JSON.stringify({
            added: ['a.png', 'b.png'],
            modified: ['c.uasset'],
            removed: [],
            addedCount: 5000,
            modifiedCount: 2500,
            removedCount: 120,
            truncated: true,
          }),
          createdAt: '2026-12-29T09:00:00Z',
        },
        {
          id: 'rev-350-1',
          projectSlug: 'proj-350',
          revisionNo: 1,
          contentHash: 'bbbb',
          changelog: '旧版快照',
          sourceNode: 'win',
          fileCount: 350,
          totalBytes: 400000,
          changedFilesJson: '{bad json',
          createdAt: '2026-12-29T08:00:00Z',
        },
      ],
      references: [],
    };

    const files5005 = Array.from({ length: 5005 }, (_, idx) => ({
      relPath: `huge/tex_${idx}.png`,
      blake3Hash: `b${idx}`,
      rawSize: 512,
      fileRole: 'image',
      isExecutable: false,
    }));

    const detailHuge: ProjectDetail = {
      project: {
        ...SAMPLE_PROJECT_SUMMARY,
        slug: 'proj-huge',
        name: '超大工程 5005',
        fileCount: 5005,
        currentRevisionNo: 1,
      },
      files: files5005,
      revisions: [],
      references: [],
    };

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes('/api/v2/tools')) return makeJsonResponse({ bundles: [], total: 0 });
      if (url.includes('/api/v2/references')) return makeJsonResponse({ references: [], total: 0 });
      if (url.includes('/api/v2/projects/proj-huge')) return makeJsonResponse(detailHuge);
      if (url.includes('/api/v2/projects/proj-350?revisionNo=1')) {
        return makeJsonResponse({ ...detail350, viewedRevisionNo: 1 });
      }
      if (url.includes('/api/v2/projects/proj-350')) return makeJsonResponse(detail350);
      if (url.includes('/api/v2/projects')) {
        return makeJsonResponse({
          projects: [detail350.project, detailHuge.project],
          total: 2,
        });
      }
      return makeJsonResponse({}, 404);
    }) as typeof fetch;

    render(<ProjectsView library={SAMPLE_LIBRARY} isDockerServer={false} />);

    // Initially capped at 200 rows with pagination bar
    const pagination = await screen.findByTestId('project-files-pagination');
    expect(pagination).toHaveTextContent('已显示 200 / 350 个文件');
    expect(screen.getAllByTestId('project-file-row')).toHaveLength(200);
    expect(screen.getByTestId('project-files-load-more')).toHaveTextContent('再加载 150 项');
    expect(screen.getByTestId('project-files-show-all')).toHaveTextContent('显示全部 (350)');

    // Truncated changedFilesJson shows exact counts + sample hint; malformed JSON does not crash
    expect(screen.getByTestId('project-rev-row-2')).toHaveTextContent('+5000');
    expect(screen.getByTestId('project-rev-row-2')).toHaveTextContent('~2500');
    expect(screen.getByTestId('project-rev-row-2')).toHaveTextContent('-120');
    expect(screen.getByTestId('project-rev-changed-truncated-2')).toHaveTextContent(
      '仅展示前 3 项变更示例',
    );
    expect(screen.getByTestId('project-rev-row-1')).toBeInTheDocument();

    // Load more reveals all 350 rows and hides pagination footer
    await user.click(screen.getByTestId('project-files-load-more'));
    expect(screen.getAllByTestId('project-file-row')).toHaveLength(350);
    expect(screen.queryByTestId('project-files-pagination')).not.toBeInTheDocument();

    // Filtering resets visible limit back to 200 (searching "assets/" matches all 350)
    const searchInput = screen.getByTestId('project-file-filter-input');
    await user.type(searchInput, 'assets/');
    expect(screen.getAllByTestId('project-file-row')).toHaveLength(200);
    expect(screen.getByTestId('project-files-pagination')).toHaveTextContent('已显示 200 / 350 个文件');

    // Hash search finds the 350th item via precomputed search index
    fireEvent.change(searchInput, { target: { value: 'DEADBEEF' } });
    expect(screen.getAllByTestId('project-file-row')).toHaveLength(1);
    expect(screen.getByText('assets/item_0349.uasset')).toBeInTheDocument();

    // Clear filter -> still capped at 200; expand to 350, then switch revision -> resets to 200
    fireEvent.change(searchInput, { target: { value: '' } });
    await user.click(screen.getByTestId('project-files-show-all'));
    expect(screen.getAllByTestId('project-file-row')).toHaveLength(350);
    await user.click(screen.getByText('旧版快照'));
    await waitFor(() => {
      expect(screen.getAllByTestId('project-file-row')).toHaveLength(200);
    });

    // Huge project (>5000 files) hides show-all button and shows batch +2000 & filter hint
    await user.click(screen.getByTestId('project-card-proj-huge'));
    const hugePagination = await screen.findByTestId('project-files-pagination');
    expect(hugePagination).toHaveTextContent('已显示 200 / 5005 个文件');
    expect(hugePagination).toHaveTextContent('建议输入关键词过滤，或分批加载');
    expect(screen.queryByTestId('project-files-show-all')).not.toBeInTheDocument();
    expect(screen.getByTestId('project-files-load-more')).toHaveTextContent('再加载 500 项');
    expect(screen.getByTestId('project-files-load-more-large')).toHaveTextContent('再加载 2000 项');
    expect(screen.getAllByTestId('project-file-row')).toHaveLength(200);
  });

  it('caps diff buckets to 200 rows each and expands cleanly in +500 steps', async () => {
    const user = userEvent.setup();

    const makeDiffItems = (prefix: string, count: number, role: string, delta: number) =>
      Array.from({ length: count }, (_, idx) => ({
        relPath: `${prefix}/file_${String(idx).padStart(4, '0')}.dat`,
        fileRole: role,
        oldHash: delta <= 0 ? `old-${idx}` : null,
        newHash: delta >= 0 ? `new-${idx}` : null,
        oldSize: delta <= 0 ? 1024 : null,
        newSize: delta >= 0 ? 1024 : null,
        sizeDelta: delta,
      }));

    const bigDiff: ProjectRevisionDiff = {
      projectSlug: 'ep01-mv',
      fromRevisionNo: 1,
      toRevisionNo: 2,
      fromBranch: 'main',
      toBranch: 'main',
      fromLabel: 'v1',
      toLabel: 'v2',
      addedFiles: makeDiffItems('add', 800, 'image', 1024),
      modifiedFiles: makeDiffItems('mod', 250, 'blend', 0),
      removedFiles: makeDiffItems('rem', 210, 'other', -1024),
      unchangedCount: 10,
      totalSizeDelta: 800 * 1024 - 210 * 1024,
      refDiffs: [],
    };

    const detailWithRevs: ProjectDetail = {
      project: { ...SAMPLE_PROJECT_SUMMARY, currentRevisionNo: 2, activeBranch: 'main' },
      files: [],
      revisions: [
        {
          id: 'r2',
          projectSlug: 'ep01-mv',
          revisionNo: 2,
          branchName: 'main',
          contentHash: 'h2',
          changelog: '大变更',
          sourceNode: 'win',
          fileCount: 1000,
          totalBytes: 1024000,
          changedFilesJson: JSON.stringify({
            added: ['add/file_0000.dat'],
            modified: [],
            removed: [],
            addedCount: 800,
            modifiedCount: 250,
            removedCount: 210,
            truncated: true,
          }),
          createdAt: '2026-12-29T09:00:00Z',
        },
        {
          id: 'r1',
          projectSlug: 'ep01-mv',
          revisionNo: 1,
          branchName: 'main',
          contentHash: 'h1',
          changelog: '初始',
          sourceNode: 'win',
          fileCount: 500,
          totalBytes: 512000,
          changedFilesJson: '{}',
          createdAt: '2026-12-29T08:00:00Z',
        },
      ],
      references: [],
    };

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes('/api/v2/tools')) return makeJsonResponse({ bundles: [], total: 0 });
      if (url.includes('/api/v2/references')) return makeJsonResponse({ references: [], total: 0 });
      if (url.includes('/api/v2/projects/ep01-mv/compare')) return makeJsonResponse(bigDiff);
      if (url.includes('/api/v2/projects/ep01-mv')) return makeJsonResponse(detailWithRevs);
      if (url.includes('/api/v2/projects')) {
        return makeJsonResponse({ projects: [detailWithRevs.project], total: 1 });
      }
      return makeJsonResponse({}, 404);
    }) as typeof fetch;

    render(<ProjectsView library={SAMPLE_LIBRARY} isDockerServer={false} />);

    await user.click(await screen.findByTestId('project-rev-compare-1'));
    await user.click(screen.getByTestId('project-rev-compare-2'));
    await user.click(screen.getByTestId('project-compare-run-btn'));

    const diffPanel = await screen.findByTestId('project-diff-panel');
    expect(within(diffPanel).getAllByTestId('diff-file-row-added')).toHaveLength(200);
    expect(within(diffPanel).getAllByTestId('diff-file-row-modified')).toHaveLength(200);
    expect(within(diffPanel).getAllByTestId('diff-file-row-removed')).toHaveLength(200);

    // Added bucket expands 200 -> 700 -> 800 with distinct accessible names per bucket
    const addMoreBtn = within(diffPanel).getByRole('button', {
      name: '新增：展开更多 (+500) · 剩余 600 项',
    });
    expect(addMoreBtn).toHaveAttribute('data-testid', 'diff-bucket-load-more-added');
    expect(addMoreBtn).toHaveTextContent('新增 · 展开更多 (+500) · 剩余 600 项');
    expect(
      within(diffPanel).getByRole('button', { name: '修改：展开更多 (+50) · 剩余 50 项' }),
    ).toHaveTextContent('修改 · 展开更多 (+50) · 剩余 50 项');
    expect(
      within(diffPanel).getByRole('button', { name: '删除：展开更多 (+10) · 剩余 10 项' }),
    ).toHaveTextContent('删除 · 展开更多 (+10) · 剩余 10 项');

    await user.click(addMoreBtn);
    expect(within(diffPanel).getAllByTestId('diff-file-row-added')).toHaveLength(700);
    expect(within(diffPanel).getByTestId('diff-bucket-load-more-added')).toHaveAttribute(
      'aria-label',
      '新增：展开更多 (+100) · 剩余 100 项',
    );
    expect(within(diffPanel).getByTestId('diff-bucket-load-more-added')).toHaveTextContent(
      '新增 · 展开更多 (+100) · 剩余 100 项',
    );
    await user.click(within(diffPanel).getByTestId('diff-bucket-load-more-added'));
    expect(within(diffPanel).getAllByTestId('diff-file-row-added')).toHaveLength(800);
    expect(within(diffPanel).queryByTestId('diff-bucket-load-more-added')).not.toBeInTheDocument();

    // Modified and removed buckets expand independently
    await user.click(within(diffPanel).getByTestId('diff-bucket-load-more-modified'));
    expect(within(diffPanel).getAllByTestId('diff-file-row-modified')).toHaveLength(250);
    expect(within(diffPanel).queryByTestId('diff-bucket-load-more-modified')).not.toBeInTheDocument();

    await user.click(within(diffPanel).getByTestId('diff-bucket-load-more-removed'));
    expect(within(diffPanel).getAllByTestId('diff-file-row-removed')).toHaveLength(210);
    expect(within(diffPanel).queryByTestId('diff-bucket-load-more-removed')).not.toBeInTheDocument();
  });

  it('resets diff bucket limits synchronously on the first commit when switching diffResult or projectSlug', async () => {
    const user = userEvent.setup();

    const makeDiff = (prefix: string, count: number): ProjectRevisionDiff => ({
      projectSlug: 'proj-a',
      fromRevisionNo: 1,
      toRevisionNo: 2,
      fromBranch: 'main',
      toBranch: 'main',
      fromLabel: 'v1',
      toLabel: 'v2',
      addedFiles: Array.from({ length: count }, (_, idx) => ({
        relPath: `${prefix}/f_${idx}.dat`,
        fileRole: 'other',
        oldHash: null,
        newHash: `h-${idx}`,
        oldSize: null,
        newSize: 128,
        sizeDelta: 128,
      })),
      modifiedFiles: [],
      removedFiles: [],
      unchangedCount: 0,
      totalSizeDelta: count * 128,
      refDiffs: [],
    });

    const diffA = makeDiff('a', 320);
    const diffB = makeDiff('b', 330);
    const diffC = { ...makeDiff('c', 310), projectSlug: 'proj-b' };
    const noop = () => {};

    let trackCommits = false;
    const committedAddedCounts: number[] = [];
    const onRender = () => {
      if (!trackCommits) return;
      committedAddedCounts.push(
        document.querySelectorAll('[data-testid="diff-file-row-added"]').length,
      );
    };

    const { rerender } = render(
      <Profiler id="timeline" onRender={onRender}>
        <ProjectVersionTimeline
          projectSlug="proj-a"
          activeBranch="main"
          currentRevisionNo={2}
          revisions={[]}
          refs={[]}
          isDockerServer={false}
          diffResult={diffA}
          diffLoading={false}
          diffError={null}
          onSelectRevision={noop}
          onSwitchBranch={noop}
          onCreateRef={noop}
          onDeleteRef={noop}
          onUpdateRevision={noop}
          onCompare={noop}
          onClearCompare={noop}
          onRollback={noop}
          onPrune={noop}
        />
      </Profiler>,
    );

    expect(screen.getAllByTestId('diff-file-row-added')).toHaveLength(200);
    await user.click(screen.getByTestId('diff-bucket-load-more-added'));
    expect(screen.getAllByTestId('diff-file-row-added')).toHaveLength(320);

    // Swap diffResult directly without clearing first: every commit must stay at 200
    committedAddedCounts.length = 0;
    trackCommits = true;
    rerender(
      <Profiler id="timeline" onRender={onRender}>
        <ProjectVersionTimeline
          projectSlug="proj-a"
          activeBranch="main"
          currentRevisionNo={2}
          revisions={[]}
          refs={[]}
          isDockerServer={false}
          diffResult={diffB}
          diffLoading={false}
          diffError={null}
          onSelectRevision={noop}
          onSwitchBranch={noop}
          onCreateRef={noop}
          onDeleteRef={noop}
          onUpdateRevision={noop}
          onCompare={noop}
          onClearCompare={noop}
          onRollback={noop}
          onPrune={noop}
        />
      </Profiler>,
    );
    expect(committedAddedCounts).toEqual([200]);

    // Expand diffB, then switch projectSlug even while keeping the same diffResult reference
    trackCommits = false;
    await user.click(screen.getByTestId('diff-bucket-load-more-added'));
    expect(screen.getAllByTestId('diff-file-row-added')).toHaveLength(330);

    committedAddedCounts.length = 0;
    trackCommits = true;
    rerender(
      <Profiler id="timeline" onRender={onRender}>
        <ProjectVersionTimeline
          projectSlug="proj-b"
          activeBranch="main"
          currentRevisionNo={2}
          revisions={[]}
          refs={[]}
          isDockerServer={false}
          diffResult={diffB}
          diffLoading={false}
          diffError={null}
          onSelectRevision={noop}
          onSwitchBranch={noop}
          onCreateRef={noop}
          onDeleteRef={noop}
          onUpdateRevision={noop}
          onCompare={noop}
          onClearCompare={noop}
          onRollback={noop}
          onPrune={noop}
        />
      </Profiler>,
    );
    expect(committedAddedCounts.length).toBeGreaterThan(0);
    expect(committedAddedCounts.every((c) => c === 200)).toBe(true);

    // Ensure swapping to a new diffResult on proj-b also keeps initial commit at 200
    committedAddedCounts.length = 0;
    rerender(
      <Profiler id="timeline" onRender={onRender}>
        <ProjectVersionTimeline
          projectSlug="proj-b"
          activeBranch="main"
          currentRevisionNo={2}
          revisions={[]}
          refs={[]}
          isDockerServer={false}
          diffResult={diffC}
          diffLoading={false}
          diffError={null}
          onSelectRevision={noop}
          onSwitchBranch={noop}
          onCreateRef={noop}
          onDeleteRef={noop}
          onUpdateRevision={noop}
          onCompare={noop}
          onClearCompare={noop}
          onRollback={noop}
          onPrune={noop}
        />
      </Profiler>,
    );
    expect(committedAddedCounts).toEqual([200]);
  });

  it('resets visible file limit synchronously on the first commit when switching revisions via detail swap', async () => {
    const user = userEvent.setup();

    const makeFiles = (prefix: string, count: number) =>
      Array.from({ length: count }, (_, idx) => ({
        relPath: `${prefix}/item_${idx}.png`,
        blake3Hash: `${prefix}-${idx}`,
        rawSize: 256,
        fileRole: 'image',
        isExecutable: false,
      }));

    const detailRev2: ProjectDetail = {
      project: {
        ...SAMPLE_PROJECT_SUMMARY,
        slug: 'proj-sync',
        name: '同步重置工程',
        activeBranch: 'main',
        currentRevisionNo: 2,
        fileCount: 320,
      },
      files: makeFiles('r2', 320),
      revisions: [
        {
          id: 'rev-sync-2',
          projectSlug: 'proj-sync',
          revisionNo: 2,
          branchName: 'main',
          contentHash: 'h2',
          changelog: '主干修订',
          sourceNode: 'win',
          fileCount: 320,
          totalBytes: 320 * 256,
          changedFilesJson: '{}',
          createdAt: '2026-12-29T09:00:00Z',
        },
        {
          id: 'rev-sync-1',
          projectSlug: 'proj-sync',
          revisionNo: 1,
          branchName: 'feat/alt',
          contentHash: 'h1',
          changelog: '分支修订',
          sourceNode: 'win',
          fileCount: 310,
          totalBytes: 310 * 256,
          changedFilesJson: '{}',
          createdAt: '2026-12-29T08:00:00Z',
        },
      ],
      references: [],
      refs: [
        {
          id: 'b-main',
          projectSlug: 'proj-sync',
          kind: 'branch',
          name: 'main',
          targetRevisionId: 'rev-sync-2',
          targetRevisionNo: 2,
          isProtected: true,
          createdAt: '2026-12-29T08:00:00Z',
          updatedAt: '2026-12-29T09:00:00Z',
        },
        {
          id: 'b-alt',
          projectSlug: 'proj-sync',
          kind: 'branch',
          name: 'feat/alt',
          targetRevisionId: 'rev-sync-1',
          targetRevisionNo: 1,
          isProtected: false,
          createdAt: '2026-12-29T08:00:00Z',
          updatedAt: '2026-12-29T08:00:00Z',
        },
      ],
    };

    const detailRev1: ProjectDetail = {
      ...detailRev2,
      project: {
        ...detailRev2.project,
        activeBranch: 'feat/alt',
        currentRevisionNo: 1,
        fileCount: 310,
      },
      files: makeFiles('r1', 310),
    };

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = (init?.method ?? 'GET').toUpperCase();
      if (url.includes('/api/v2/tools')) return makeJsonResponse({ bundles: [], total: 0 });
      if (url.includes('/api/v2/references')) return makeJsonResponse({ references: [], total: 0 });
      if (url.includes('/api/v2/projects/proj-sync/switch-branch') && method === 'POST') {
        return makeJsonResponse(detailRev1);
      }
      if (url.includes('/api/v2/projects/proj-sync')) {
        return makeJsonResponse(detailRev2);
      }
      if (url.includes('/api/v2/projects')) {
        return makeJsonResponse({ projects: [detailRev2.project], total: 1 });
      }
      return makeJsonResponse({}, 404);
    }) as typeof fetch;

    let trackCommits = false;
    const committedFileRowCounts: number[] = [];
    const onRender = () => {
      if (!trackCommits) return;
      const count = document.querySelectorAll('[data-testid="project-file-row"]').length;
      if (count > 0) committedFileRowCounts.push(count);
    };

    render(
      <Profiler id="projects-view" onRender={onRender}>
        <ProjectsView library={SAMPLE_LIBRARY} isDockerServer={false} />
      </Profiler>,
    );

    expect(await screen.findAllByTestId('project-file-row')).toHaveLength(200);
    await user.click(screen.getByTestId('project-files-show-all'));
    expect(screen.getAllByTestId('project-file-row')).toHaveLength(320);

    // Filter to feat/alt branch and switch branch: no commit should ever mount >200 rows of r1
    await user.click(screen.getByTestId('project-branch-filter-feat/alt'));
    committedFileRowCounts.length = 0;
    trackCommits = true;
    await user.click(screen.getByTestId('project-timeline-switch-branch-btn'));

    await waitFor(() => {
      expect(screen.getByText('r1/item_0.png')).toBeInTheDocument();
    });
    expect(screen.getAllByTestId('project-file-row')).toHaveLength(200);
    // Every commit after the switch renders 200 rows (never mounting 310 rows transiently)
    const r1CommitCounts = committedFileRowCounts.filter((c) => c !== 320);
    expect(r1CommitCounts.length).toBeGreaterThan(0);
    expect(r1CommitCounts.every((c) => c <= 200)).toBe(true);
  });
});
