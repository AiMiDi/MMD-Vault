import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { SkillsCollabView } from './SkillsCollabView';
import {
  collabApi,
  formatCommitSyncError,
  isBinarySkillFile,
  isImageSkillFile,
  normalizeMirrorUploadMode,
} from '../api/collabApi';
import { ApiHttpError } from '../api/vaultApi';
import type {
  EdgeMirrorConfig,
  EdgeMirrorStatus,
  SkillBudgetSummary,
  SkillDetail,
  SkillLesson,
  SkillLessonCandidate,
  SkillSummary,
} from '../types/collab';

vi.mock('../api/collabApi', async () => {
  const actual = await vi.importActual<typeof import('../api/collabApi')>('../api/collabApi');
  return {
    ...actual,
    collabApi: {
      listSkills: vi.fn(),
      getSkill: vi.fn(),
      readSkillFile: vi.fn(),
      readSkillFileBlob: vi.fn(),
      upsertSkill: vi.fn(),
      deleteSkill: vi.fn(),
      getSkillsManifest: vi.fn(),
      searchLessons: vi.fn(),
      recordLesson: vi.fn(),
      listLessonCandidates: vi.fn(),
      reviewLessonCandidate: vi.fn(),
      getSkillBudget: vi.fn(),
      listPlaceholders: vi.fn(),
      cancelPlaceholder: vi.fn(),
      getMirrorConfig: vi.fn(),
      saveMirrorConfig: vi.fn(),
      getMirrorStatus: vi.fn(),
      triggerMirrorSync: vi.fn(),
      hydrateCommit: vi.fn(),
      evictMirrorCache: vi.fn(),
      getClientReleases: vi.fn(),
      runNasSpeedtest: vi.fn(),
      listMcpTools: vi.fn(),
    },
  };
});

const mockedApi = vi.mocked(collabApi);

const SAMPLE_SKILL: SkillSummary = {
  slug: 'blender-hair-qa',
  name: '头发验收',
  description: '核对二次元发型轮廓与分束',
  scope: 'blender-workspace',
  currentRevisionId: 'rev-1',
  currentRevisionNo: 2,
  contentHash: 'abc123def4567890',
  fileCount: 2,
  totalBytes: 4200,
  tags: ['hair', 'qa'],
  frontmatter: {},
  sourceNode: 'studio-win',
  matchType: 'fts+like',
  createdAt: '2026-12-28T08:00:00Z',
  updatedAt: '2026-12-28T09:00:00Z',
};

const SAMPLE_DETAIL: SkillDetail = {
  skill: SAMPLE_SKILL,
  skillMd: '# 头发验收\n检查发片分层与高光走向。',
  files: [
    {
      relPath: 'SKILL.md',
      blake3Hash: 'h1',
      rawSize: 1200,
      mimeType: 'text/markdown',
      isText: true,
      isExecutable: false,
    },
    {
      relPath: 'references/checklist.md',
      blake3Hash: 'h2',
      rawSize: 3000,
      mimeType: 'text/markdown',
      isText: true,
      isExecutable: false,
    },
    {
      relPath: 'assets/branch-early-edges.png',
      blake3Hash: 'h3pnghash123456',
      rawSize: 48120,
      mimeType: 'image/png',
      isText: false,
      isExecutable: false,
    },
    {
      relPath: 'assets/diagram.svg',
      blake3Hash: 'h4svghash',
      rawSize: 2048,
      mimeType: 'image/svg+xml',
      isText: true,
      isExecutable: false,
    },
    {
      relPath: 'knowledge/rig_kb.sqlite3',
      blake3Hash: 'h5sqliteblake3hash987654',
      rawSize: 131072,
      mimeType: 'application/octet-stream',
      isText: false,
      isExecutable: false,
    },
  ],
  revisions: [
    {
      id: 'rev-1',
      skillSlug: 'blender-hair-qa',
      revisionNo: 2,
      contentHash: 'abc123def4567890',
      changelog: '补充侧视图检查项',
      sourceNode: 'studio-win',
      fileCount: 2,
      totalBytes: 4200,
      createdAt: '2026-12-28T09:00:00Z',
    },
  ],
};

const SAMPLE_LESSON: SkillLesson = {
  id: 'les-1',
  scope: 'global',
  tier: 'memory',
  slug: 'pmx-j-offset',
  title: 'PMX J 点错位排查',
  problem: '发尾物理启动即弹跳',
  errorSignature: 'JOINT_OFFSET_MISMATCH',
  solution: '对齐父子刚体世界坐标后再导出',
  tags: ['pmx', 'physics'],
  targetPath: '',
  contentHash: 'lhash',
  sourceNode: 'studio-win',
  hitCount: 3,
  status: 'active',
  matchType: 'fts',
  createdAt: '2026-12-28T09:00:00Z',
  updatedAt: '2026-12-28T09:00:00Z',
};

const SAMPLE_CANDIDATE: SkillLessonCandidate = {
  id: 'cand-1',
  scope: 'global',
  signalType: 'manual',
  recommendedTier: 'rule',
  confidence: 0.9,
  fingerprint: 'fp-1',
  title: '禁止修改 Cargo.lock',
  problemSummary: '新增 fts5 feature 会导致 --locked 失败',
  errorSignature: 'lock file needs update',
  resolutionSummary: 'rusqlite bundled 已默认启用 FTS5',
  tags: ['rust'],
  draftMarkdown: '',
  evidence: {},
  status: 'pending',
  occurrenceCount: 2,
  sourceNode: 'studio-win',
  createdAt: '2026-12-28T09:00:00Z',
  updatedAt: '2026-12-28T09:00:00Z',
};

const SAMPLE_BUDGET: SkillBudgetSummary = {
  scope: 'global',
  fileByteLimit: 24000,
  aggregateTokenLimit: 20000,
  warnRatio: 0.8,
  totalBytes: 18000,
  totalEstimatedTokens: 16500,
  warn: true,
  overBudget: false,
  items: [
    {
      kind: 'skill',
      slug: 'blender-hair-qa',
      title: '头发验收',
      bytes: 4200,
      estimatedTokens: 2100,
      overFileLimit: false,
    },
  ],
};

const SAMPLE_MIRROR_CONFIG: EdgeMirrorConfig = {
  nodeId: 'node-win',
  nodeName: 'studio-win',
  mode: 'edge_mirror',
  enabled: true,
  remoteUrl: 'http://192.168.31.77:17420',
  remoteToken: '',
  remoteTokenSet: true,
  remoteTokenMask: '****99ab',
  syncIntervalMins: 15,
  maxCacheBytes: 20 * 1024 ** 3,
  autoHydrateOnDemand: true,
  syncSkills: true,
  syncThumbnails: true,
  syncGlbPreviews: true,
  pinnedAssetIds: ['asset-taiho'],
  pinnedBranches: [],
};

const SAMPLE_MIRROR_STATUS: EdgeMirrorStatus = {
  nodeId: 'node-win',
  nodeName: 'studio-win',
  mode: 'edge_mirror',
  enabled: true,
  running: false,
  remoteUrl: 'http://192.168.31.77:17420',
  syncIntervalMins: 15,
  pendingPlaceholders: 1,
  remoteStubs: 2,
  cachedBlobs: 12,
  cacheBytes: 5 * 1024 ** 3,
  maxCacheBytes: 20 * 1024 ** 3,
  pinnedCount: 1,
  skillSyncSummary: { totalSkills: 29, lastPushed: 1, lastPulled: 2 },
  recentLog: [
    {
      timestamp: '2026-12-28T09:00:00Z',
      level: 'info',
      message: '增量同步完成',
    },
  ],
};

describe('SkillsCollabView', () => {
  const createObjectUrlMock = vi.fn();
  const revokeObjectUrlMock = vi.fn();

  beforeEach(() => {
    vi.clearAllMocks();
    let seq = 0;
    createObjectUrlMock.mockImplementation(() => `blob:mock-url-${++seq}`);
    Object.defineProperty(URL, 'createObjectURL', {
      configurable: true,
      writable: true,
      value: createObjectUrlMock,
    });
    Object.defineProperty(URL, 'revokeObjectURL', {
      configurable: true,
      writable: true,
      value: revokeObjectUrlMock,
    });
    mockedApi.listSkills.mockResolvedValue({ skills: [SAMPLE_SKILL], total: 1 });
    mockedApi.getSkill.mockResolvedValue(SAMPLE_DETAIL);
    mockedApi.readSkillFile.mockResolvedValue({
      content: '# Checklist\n- 检查发根贴合',
      contentType: 'text/markdown',
      etag: '"h2"',
      revisionNo: 2,
    });
    mockedApi.readSkillFileBlob.mockResolvedValue({
      blob: new Blob([new Uint8Array([137, 80, 78, 71])], { type: 'image/png' }),
      contentType: 'image/png',
    });
    mockedApi.searchLessons.mockResolvedValue({ lessons: [SAMPLE_LESSON], total: 1 });
    mockedApi.listLessonCandidates.mockResolvedValue({ candidates: [SAMPLE_CANDIDATE], total: 1 });
    mockedApi.reviewLessonCandidate.mockResolvedValue({
      candidate: { ...SAMPLE_CANDIDATE, status: 'approved_rule' },
      lesson: SAMPLE_LESSON,
    });
    mockedApi.getSkillBudget.mockResolvedValue(SAMPLE_BUDGET);
    mockedApi.getMirrorConfig.mockResolvedValue(SAMPLE_MIRROR_CONFIG);
    mockedApi.saveMirrorConfig.mockImplementation(async (cfg) => ({
      ...SAMPLE_MIRROR_CONFIG,
      ...cfg,
    }));
    mockedApi.getMirrorStatus.mockResolvedValue(SAMPLE_MIRROR_STATUS);
    mockedApi.listPlaceholders.mockResolvedValue([
      {
        commitId: 'ph-1',
        assetId: 'asset-taiho',
        variantId: 'var-1',
        characterName: '大凤',
        skinName: '素体',
        variantName: '主线',
        branchName: 'main',
        versionLabel: 'v5',
        syncState: 'uploading',
        originNodeId: 'node-win',
        originNodeName: 'studio-win',
        uploadedFiles: 2,
        totalFiles: 4,
        uploadedBytes: 500,
        totalBytes: 1000,
        syncUpdatedAt: '2026-12-28T09:00:00Z',
        createdAt: '2026-12-28T08:59:00Z',
      },
    ]);
    mockedApi.triggerMirrorSync.mockResolvedValue({
      pulledCommits: 2,
      pushedCommits: 1,
      pulledSkills: 3,
      pushedSkills: 0,
    });
  });

  it('loads skill list, detail, and reads secondary file on click', async () => {
    const user = userEvent.setup();
    render(<SkillsCollabView />);

    expect(await screen.findByText('头发验收')).toBeInTheDocument();
    await waitFor(() => {
      expect(mockedApi.getSkill).toHaveBeenCalledWith('blender-hair-qa');
    });
    expect(await screen.findByText(/检查发片分层与高光走向/)).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: /references\/checklist\.md/ }));
    expect(mockedApi.readSkillFile).toHaveBeenCalledWith('blender-hair-qa', 'references/checklist.md');
    expect(await screen.findByText(/检查发根贴合/)).toBeInTheDocument();
  });

  it('displays CJK token budget warning and approves lesson candidate', async () => {
    const user = userEvent.setup();
    render(<SkillsCollabView initialTab="lessons" />);

    const budgetCard = await screen.findByTestId('lesson-budget-card');
    expect(budgetCard).toHaveTextContent('16,500 / 20,000 tokens');

    expect(await screen.findByText('禁止修改 Cargo.lock')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: '批准入库' }));
    expect(mockedApi.reviewLessonCandidate).toHaveBeenCalledWith('cand-1', {
      action: 'approve',
      targetTier: 'rule',
    });
  });

  it('generates URL MCP configs for all clients and probes live tool catalog', async () => {
    const user = userEvent.setup();
    mockedApi.listMcpTools.mockResolvedValue({
      sessionId: 'sess-1234567890',
      endpoint: 'http://localhost:3000/mcp',
      tools: [{ name: 'skills_list', description: 'List skills' }],
    });

    render(<SkillsCollabView initialTab="mcp" />);

    expect(screen.getByTestId('mcp-endpoint-url')).toHaveTextContent('/mcp');
    expect(screen.getByTestId('copy-mcp-antigravity')).toBeInTheDocument();
    expect(screen.getByTestId('copy-mcp-claude-json')).toBeInTheDocument();
    expect(screen.getByTestId('copy-mcp-cursor')).toBeInTheDocument();
    expect(screen.getByTestId('copy-mcp-codex')).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: /探测 \/mcp 工具目录/ }));
    await waitFor(() => {
      expect(mockedApi.listMcpTools).toHaveBeenCalled();
    });
    expect(await screen.findByText(/已连接真实 MCP 服务：返回 1 个工具/)).toBeInTheDocument();
  });

  it('saves mirror config, triggers sync, and displays placeholder queue', async () => {
    const user = userEvent.setup();
    render(<SkillsCollabView initialTab="mirror" />);

    expect(await screen.findByTestId('placeholder-item-ph-1')).toHaveTextContent('上传中 50%');
    expect(screen.getByText(/已保存 \*\*\*\*99ab/)).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: '保存镜像配置' }));
    await waitFor(() => {
      expect(mockedApi.saveMirrorConfig).toHaveBeenCalled();
    });
    const savedArg = mockedApi.saveMirrorConfig.mock.calls[0][0];
    expect(savedArg.nodeName).toBe('studio-win');
    expect(savedArg.remoteToken).toBeUndefined();

    await user.click(screen.getByRole('button', { name: '立即双向同步' }));
    await waitFor(() => {
      expect(mockedApi.triggerMirrorSync).toHaveBeenCalledWith({
        direction: 'both',
        includeSkills: true,
        hydratePinned: true,
      });
    });
  });

  it('normalizes legacy CLI uploadMode placeholder_then_sync to placeholder_first', async () => {
    expect(normalizeMirrorUploadMode('placeholder_then_sync')).toBe('placeholder_first');
    expect(normalizeMirrorUploadMode('placeholder_first')).toBe('placeholder_first');
    expect(normalizeMirrorUploadMode('direct')).toBe('direct');

    mockedApi.getMirrorConfig.mockResolvedValueOnce({
      ...SAMPLE_MIRROR_CONFIG,
      uploadMode: 'placeholder_then_sync' as unknown as EdgeMirrorConfig['uploadMode'],
    });

    render(<SkillsCollabView initialTab="mirror" />);

    const select = await screen.findByLabelText('上传模式');
    expect(select).toHaveValue('placeholder_first');
  });

  it('formats REMOTE_STUB_NOT_HYDRATED and COMMIT_INCOMPLETE errors cleanly', () => {
    const stubErr = new ApiHttpError('stub', 409, 'REMOTE_STUB_NOT_HYDRATED', {
      originNodeName: 'nas-primary',
    });
    expect(formatCommitSyncError(stubErr)).toContain('按需拉取本体 (Hydrate)');
    expect(formatCommitSyncError(stubErr)).toContain('nas-primary');

    const incompleteErr = new ApiHttpError('incomplete', 409, 'COMMIT_INCOMPLETE', {
      uploadedFiles: 2,
      totalFiles: 5,
      originNodeName: 'studio-win',
    });
    expect(formatCommitSyncError(incompleteErr)).toContain('2/5');
    expect(formatCommitSyncError(incompleteErr)).toContain('studio-win');
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('classifies image and binary skill files accurately', () => {
    expect(isImageSkillFile({ relPath: 'assets/branch-early-edges.PNG' })).toBe(true);
    expect(isImageSkillFile({ relPath: 'assets/icon', mimeType: 'image/webp; charset=binary' })).toBe(true);
    expect(isImageSkillFile({ relPath: 'assets/diagram.svg', mimeType: 'text/plain' })).toBe(true);
    expect(isImageSkillFile({ relPath: 'knowledge/rig_kb.sqlite3', mimeType: 'application/octet-stream' })).toBe(false);

    expect(isBinarySkillFile({ relPath: 'assets/branch-early-edges.png', isText: false })).toBe(false);
    expect(isBinarySkillFile({ relPath: 'knowledge/rig_kb.sqlite3', isText: false })).toBe(true);
    expect(isBinarySkillFile({ relPath: 'models/char.GLB', isText: true })).toBe(true);
    expect(isBinarySkillFile({ relPath: 'references/checklist.md', isText: true })).toBe(false);
  });

  it('renders image preview via blob URL, revokes on switch/unmount, and opens lightbox', async () => {
    const user = userEvent.setup();
    const { unmount } = render(<SkillsCollabView />);

    expect(await screen.findByText('头发验收')).toBeInTheDocument();
    await user.click(await screen.findByRole('button', { name: /assets\/branch-early-edges\.png/ }));

    expect(mockedApi.readSkillFileBlob).toHaveBeenCalledWith(
      'blender-hair-qa',
      'assets/branch-early-edges.png',
    );
    expect(mockedApi.readSkillFile).not.toHaveBeenCalled();

    const img = await screen.findByRole('img', { name: 'assets/branch-early-edges.png' });
    expect(img).toHaveAttribute('src', 'blob:mock-url-1');
    expect(screen.queryByRole('button', { name: '复制内容' })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: '查看大图' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '下载文件' })).toBeInTheDocument();

    Object.defineProperty(img, 'naturalWidth', { configurable: true, value: 1280 });
    Object.defineProperty(img, 'naturalHeight', { configurable: true, value: 720 });
    fireEvent.load(img);
    expect(await screen.findByTestId('skill-image-dimensions')).toHaveTextContent('1280 × 720 px');

    // Double-click opens ModelPreviewLightbox
    await user.dblClick(img);
    expect(await screen.findByTestId('model-preview-lightbox')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: '关闭大图预览' }));
    await waitFor(() => {
      expect(screen.queryByTestId('model-preview-lightbox')).not.toBeInTheDocument();
    });

    // Button click also opens ModelPreviewLightbox
    await user.click(screen.getByRole('button', { name: '查看大图' }));
    expect(await screen.findByTestId('model-preview-lightbox')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: '关闭大图预览' }));

    // Switching to another file revokes the previous object URL
    await user.click(screen.getByRole('button', { name: /references\/checklist\.md/ }));
    expect(revokeObjectUrlMock).toHaveBeenCalledWith('blob:mock-url-1');
    expect(await screen.findByText(/检查发根贴合/)).toBeInTheDocument();

    // Opening image again and unmounting revokes the new object URL
    await user.click(screen.getByRole('button', { name: /assets\/branch-early-edges\.png/ }));
    const img2 = await screen.findByRole('img', { name: 'assets/branch-early-edges.png' });
    expect(img2).toHaveAttribute('src', 'blob:mock-url-2');
    unmount();
    expect(revokeObjectUrlMock).toHaveBeenCalledWith('blob:mock-url-2');
  });

  it('renders binary summary card with download button instead of raw text for sqlite3', async () => {
    const user = userEvent.setup();
    const clickSpy = vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => {});
    mockedApi.readSkillFileBlob.mockResolvedValueOnce({
      blob: new Blob([new Uint8Array([83, 81, 76, 105, 116, 101])], {
        type: 'application/octet-stream',
      }),
      contentType: 'application/octet-stream',
    });

    render(<SkillsCollabView />);

    await user.click(await screen.findByRole('button', { name: /knowledge\/rig_kb\.sqlite3/ }));

    expect(mockedApi.readSkillFile).not.toHaveBeenCalled();
    expect(mockedApi.readSkillFileBlob).not.toHaveBeenCalled();

    const card = await screen.findByTestId('skill-binary-card');
    expect(card).toHaveTextContent('rig_kb.sqlite3');
    expect(card).toHaveTextContent('application/octet-stream');
    expect(card).toHaveTextContent('128 KB');
    expect(card).toHaveTextContent('h5sqliteblake3hash987654');

    const downloadButtons = screen.getAllByRole('button', { name: '下载文件' });
    await user.click(downloadButtons[downloadButtons.length - 1]);
    await waitFor(() => {
      expect(mockedApi.readSkillFileBlob).toHaveBeenCalledWith(
        'blender-hair-qa',
        'knowledge/rig_kb.sqlite3',
      );
      expect(clickSpy).toHaveBeenCalledTimes(1);
    });
  });

  it('supports preview/source toggle for svg files', async () => {
    const user = userEvent.setup();
    mockedApi.readSkillFileBlob.mockResolvedValueOnce({
      blob: new Blob(['<svg xmlns="http://www.w3.org/2000/svg"></svg>'], {
        type: 'image/svg+xml',
      }),
      contentType: 'image/svg+xml',
    });
    mockedApi.readSkillFile.mockResolvedValueOnce({
      content: '<svg xmlns="http://www.w3.org/2000/svg"><circle r="5" /></svg>',
      contentType: 'image/svg+xml',
      etag: '"h4"',
      revisionNo: 2,
    });

    render(<SkillsCollabView />);

    await user.click(await screen.findByRole('button', { name: /assets\/diagram\.svg/ }));
    expect(await screen.findByRole('img', { name: 'assets/diagram.svg' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '图片预览' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '源码' })).toBeInTheDocument();
    expect(mockedApi.readSkillFile).not.toHaveBeenCalled();

    await user.click(screen.getByRole('button', { name: '源码' }));
    await waitFor(() => {
      expect(mockedApi.readSkillFile).toHaveBeenCalledWith('blender-hair-qa', 'assets/diagram.svg');
    });
    expect(await screen.findByText(/<circle r="5" \/>/)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '复制内容' })).toBeInTheDocument();
  });

  it('keeps svg image preview intact when source fetch fails', async () => {
    const user = userEvent.setup();
    mockedApi.readSkillFileBlob.mockResolvedValueOnce({
      blob: new Blob(['<svg xmlns="http://www.w3.org/2000/svg"></svg>'], {
        type: 'application/octet-stream',
      }),
      contentType: 'application/octet-stream',
    });
    mockedApi.readSkillFile.mockRejectedValueOnce(new Error('source read failed'));

    render(<SkillsCollabView />);

    await user.click(await screen.findByRole('button', { name: /assets\/diagram\.svg/ }));
    expect(await screen.findByRole('img', { name: 'assets/diagram.svg' })).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: '源码' }));
    expect(await screen.findByText(/无法加载源码：source read failed/)).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: '图片预览' }));
    expect(await screen.findByRole('img', { name: 'assets/diagram.svg' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '下载文件' })).toBeEnabled();
  });

  it('clears stuck fileLoading when entering edit mode and revokes blob URL when deleting the last skill', async () => {
    const user = userEvent.setup();
    let resolvePendingFile!: (val: { blob: Blob; contentType: string }) => void;
    mockedApi.readSkillFileBlob.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolvePendingFile = resolve;
        }),
    );

    render(<SkillsCollabView />);

    await user.click(await screen.findByRole('button', { name: /assets\/branch-early-edges\.png/ }));
    expect(await screen.findByText('读取文件中…')).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: '编辑 SKILL.md' }));
    await user.click(screen.getByRole('button', { name: '取消' }));
    expect(screen.queryByText('读取文件中…')).not.toBeInTheDocument();

    // Resolve stale in-flight request — must not create an orphaned object URL
    resolvePendingFile({
      blob: new Blob([new Uint8Array([1, 2, 3])], { type: 'image/png' }),
      contentType: 'image/png',
    });

    // Now open image normally and delete the last remaining skill
    mockedApi.readSkillFileBlob.mockResolvedValueOnce({
      blob: new Blob([new Uint8Array([137, 80, 78, 71])], { type: 'image/png' }),
      contentType: 'image/png',
    });
    mockedApi.deleteSkill.mockResolvedValueOnce({
      deleted: true,
      slug: 'blender-hair-qa',
      deletedAt: '2026-12-29T00:00:00Z',
    });
    mockedApi.listSkills.mockResolvedValueOnce({ skills: [], total: 0 });

    await user.click(await screen.findByRole('button', { name: /assets\/branch-early-edges\.png/ }));
    expect(await screen.findByRole('img', { name: 'assets/branch-early-edges.png' })).toHaveAttribute(
      'src',
      'blob:mock-url-1',
    );
    await user.click(screen.getByRole('button', { name: '删除' }));
    await waitFor(() => {
      expect(revokeObjectUrlMock).toHaveBeenCalledWith('blob:mock-url-1');
    });
  });

  it('keeps lightbox zoom intact when parent re-renders', async () => {
    const user = userEvent.setup();
    const { rerender } = render(<SkillsCollabView />);

    await user.click(await screen.findByRole('button', { name: /assets\/branch-early-edges\.png/ }));
    const img = await screen.findByRole('img', { name: 'assets/branch-early-edges.png' });
    await user.dblClick(img);
    expect(await screen.findByTestId('model-preview-lightbox')).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: '放大' }));
    expect(screen.getByRole('button', { name: '复位缩放' })).toHaveTextContent('125%');

    rerender(<SkillsCollabView onNotify={() => {}} />);
    expect(screen.getByRole('button', { name: '复位缩放' })).toHaveTextContent('125%');
  });

  it('runs NAS speedtest in mirror tab, displays metrics, applies recommended mode, and opens client download', async () => {
    const user = userEvent.setup();
    const onOpenClientDownload = vi.fn();
    mockedApi.runNasSpeedtest.mockResolvedValue({
      ok: true,
      targetUrl: 'http://192.168.31.77:17420',
      latencySupported: true,
      bandwidthSupported: true,
      minMs: 1.2,
      avgMs: 2.5,
      maxMs: 4.1,
      jitterMs: 0.7,
      samplesMs: [1.2, 2.0, 2.5, 2.7, 4.1],
      downloadBytes: 4194304,
      downloadElapsedMs: 36,
      downloadMbps: 932.1,
      downloadMbytesPerSec: 111.1,
      uploadBytes: 2097152,
      uploadElapsedMs: 21,
      uploadMbps: 798.9,
      uploadMbytesPerSec: 95.2,
      networkTier: 'lan',
      recommendedUploadMode: 'direct',
    });

    render(
      <SkillsCollabView
        initialTab="mirror"
        onOpenClientDownload={onOpenClientDownload}
      />,
    );

    await screen.findByTestId('mirror-speedtest-card');
    expect(screen.getByTestId('mirror-cf-id-input')).toBeInTheDocument();
    expect(screen.getByTestId('mirror-cf-secret-input')).toBeInTheDocument();

    await user.click(screen.getByTestId('mirror-client-download-btn'));
    expect(onOpenClientDownload).toHaveBeenCalledTimes(1);

    await user.click(screen.getByTestId('mirror-run-speedtest-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('speedtest-result-card')).toBeInTheDocument();
    });
    expect(screen.getByTestId('speedtest-tier-badge')).toHaveTextContent('局域网极速');
    expect(screen.getByText(/111\.10 MB\/s/)).toBeInTheDocument();
    expect(screen.getByText(/95\.20 MB\/s/)).toBeInTheDocument();

    await user.click(screen.getByTestId('speedtest-apply-recommended-btn'));
    expect(screen.getByTestId('speedtest-apply-recommended-btn')).toHaveTextContent('已使用推荐模式');
  });
});
