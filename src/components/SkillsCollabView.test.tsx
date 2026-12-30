import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { parsePinTargets, SkillsCollabView } from './SkillsCollabView';
import {
  collabApi,
  formatCommitSyncError,
  isBinarySkillFile,
  isImageSkillFile,
  normalizeMirrorUploadMode,
} from '../api/collabApi';
import {
  ApiHttpError,
  getLocalDesktopApiBaseUrl,
  setActiveDataSource,
  setRemoteSourceConfig,
  vaultApi,
} from '../api/vaultApi';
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
      listSkillUpdates: vi.fn(),
      listSkillRatings: vi.fn(),
      rateSkill: vi.fn(),
      iterateSkill: vi.fn(),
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
      removeKnownMirrorNode: vi.fn(),
      getClientReleases: vi.fn(),
      runNasSpeedtest: vi.fn(),
      detectLocalSoftwarePaths: vi.fn(),
      getLiveTransferStatus: vi.fn(),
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
  syncReferences: true,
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
    mockedApi.listSkillUpdates.mockResolvedValue({
      updates: [],
      lowScoreSkills: [],
      totalSkills: 1,
      ratedSkills: 0,
      needsIterationCount: 0,
    });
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
    mockedApi.getSkillBudget.mockResolvedValueOnce({
      ...SAMPLE_BUDGET,
      onDemandTotalBytes: 28000,
      onDemandTotalTokens: 12345,
      items: [
        {
          kind: 'skill',
          slug: 'blender-hair-qa',
          title: '头发验收',
          bytes: 120,
          estimatedTokens: 60,
          onDemandBytes: 28000,
          onDemandTokens: 12345,
          overFileLimit: true,
        },
      ],
    });
    render(<SkillsCollabView initialTab="lessons" />);

    const budgetCard = await screen.findByTestId('lesson-budget-card');
    expect(budgetCard).toHaveTextContent('常驻上下文预算');
    expect(budgetCard).toHaveTextContent('16,500 / 20,000 tokens');
    expect(screen.getByTestId('lesson-budget-ondemand-summary')).toHaveTextContent(
      '按需技能正文总计 12,345 tokens',
    );
    await user.click(screen.getByRole('button', { name: '查看明细' }));
    expect(budgetCard).toHaveTextContent('常驻 60t / 按需 12,345t');
    expect(budgetCard).toHaveTextContent('超 24 KB');
    expect(screen.getByRole('tablist', { name: '技能与协作子视图' })).toHaveClass('flex-wrap');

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

  it('shows local edge-cache MCP acceleration card in desktop/local mode and hides it on Docker server', () => {
    const { rerender } = render(<SkillsCollabView initialTab="mcp" isDockerServer={false} />);

    const card = screen.getByTestId('mcp-local-accel-card');
    expect(card).toHaveTextContent('本机边缘缓存加速端点');
    expect(card).toHaveTextContent('model-vault-local-edge');
    expect(screen.getByTestId('mcp-local-endpoint-url')).toHaveTextContent('http://127.0.0.1:');
    expect(screen.getByTestId('mcp-local-endpoint-url')).toHaveTextContent('/mcp');
    expect(screen.getByTestId('copy-mcp-local-edge')).toBeInTheDocument();

    rerender(<SkillsCollabView initialTab="mcp" isDockerServer={true} />);
    expect(screen.queryByTestId('mcp-local-accel-card')).not.toBeInTheDocument();
    expect(screen.getByTestId('mcp-endpoint-url')).toHaveTextContent('/mcp');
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

  it('uses direct Tauri IPC for all 6 local mirror operations even when dataSource === nas and routes non-mirror calls via remote-proxy', async () => {
    const actualCollab = await vi.importActual<typeof import('../api/collabApi')>('../api/collabApi');
    const fetchSpy = vi.spyOn(globalThis, 'fetch').mockImplementation(async () => {
      return new Response(JSON.stringify({ placeholders: [] }), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      });
    });
    const invokeMock = vi.fn().mockImplementation(async (cmd: string) => {
      if (cmd === 'get_mirror_config_v2' || cmd === 'save_mirror_config_v2') {
        return SAMPLE_MIRROR_CONFIG;
      }
      if (cmd === 'get_mirror_status_v2') {
        return SAMPLE_MIRROR_STATUS;
      }
      return { ok: true };
    });

    window.__TAURI_INTERNALS__ = { invoke: invokeMock };
    setRemoteSourceConfig('https://remote-nas.example.com', 'tok-123', 'cf-id', 'cf-sec');
    setActiveDataSource('nas');

    try {
      expect(getLocalDesktopApiBaseUrl()).toBe('http://127.0.0.1:17420');
      await actualCollab.collabApi.getMirrorConfig();
      await actualCollab.collabApi.saveMirrorConfig({ nodeName: 'win-node', uploadMode: 'direct' });
      await actualCollab.collabApi.getMirrorStatus();
      await actualCollab.collabApi.triggerMirrorSync({ direction: 'both' });
      await actualCollab.collabApi.hydrateCommit('commit-1');
      await actualCollab.collabApi.evictMirrorCache({ dryRun: true });
      await actualCollab.collabApi.listPlaceholders();

      expect(invokeMock).toHaveBeenCalledWith('get_mirror_config_v2', undefined);
      expect(invokeMock).toHaveBeenCalledWith('save_mirror_config_v2', {
        request: { nodeName: 'win-node', uploadMode: 'direct' },
      });
      expect(invokeMock).toHaveBeenCalledWith('get_mirror_status_v2', undefined);
      expect(invokeMock).toHaveBeenCalledWith('trigger_mirror_sync_v2', {
        request: { direction: 'both' },
      });
      expect(invokeMock).toHaveBeenCalledWith('hydrate_mirror_commit_v2', {
        commitId: 'commit-1',
      });
      expect(invokeMock).toHaveBeenCalledWith('evict_mirror_cache_v2', {
        request: { dryRun: true },
      });

      const urls = fetchSpy.mock.calls.map((c) => String(c[0]));
      expect(urls).toEqual([
        'http://127.0.0.1:17420/api/v2/remote-proxy/api/v2/sync/placeholders',
      ]);
      expect(actualCollab.getCollabBaseOrigin()).toBe('https://remote-nas.example.com');
    } finally {
      setActiveDataSource('local');
      delete (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
    }
  });

  it('displays local mapped storage card, saves via updateLocalSettingsDirect, hides download button in Tauri, and reports materializedSkills', async () => {
    const user = userEvent.setup();
    const onNotify = vi.fn();
    const updateLocalSpy = vi
      .spyOn(vaultApi, 'updateLocalSettingsDirect')
      .mockResolvedValue({
        workspaceRoot: 'E:\\NewWork',
        vaultRoot: 'E:\\NewVault',
        blenderPath: '',
        pmxEditorPath: '',
        mdPath: '',
        pythonPath: '',
        autoSafetyBackup: true,
        autoGenerateThumbnails: true,
        remoteVaultUrl: 'https://nas.example.com',
        remoteApiToken: '',
        autoPushToNas: false,
        extra: {},
      });

    window.__TAURI_INTERNALS__ = { invoke: vi.fn().mockResolvedValue({}) };
    setRemoteSourceConfig('https://nas.example.com', 'tok-123');
    setActiveDataSource('nas');

    mockedApi.getMirrorStatus.mockResolvedValue({
      ...SAMPLE_MIRROR_STATUS,
      runtimeMode: 'desktop',
      vaultRoot: 'D:\\MMD-Cache\\.vault',
      workspaceRoot: 'D:\\MMD-Work',
      skillTargetDirs: ['D:\\MMD-Work\\.agents\\skills', 'D:\\MMD-Work\\.codex\\skills'],
    });
    mockedApi.triggerMirrorSync.mockResolvedValueOnce({
      pulledCommits: 1,
      pushedCommits: 0,
      pulledSkills: 2,
      pushedSkills: 0,
      materializedSkills: 2,
      materializedDirs: ['D:\\MMD-Work\\.agents\\skills'],
    });

    try {
      render(
        <SkillsCollabView
          initialTab="mirror"
          onNotify={onNotify}
          onOpenClientDownload={() => undefined}
        />,
      );

      expect(await screen.findByTestId('mirror-local-scope-pill')).toBeInTheDocument();
      expect(screen.queryByTestId('mirror-client-download-btn')).not.toBeInTheDocument();
      expect(screen.getByTestId('mirror-vault-root-input')).toHaveValue('D:\\MMD-Cache\\.vault');
      expect(screen.getByTestId('mirror-workspace-root-input')).toHaveValue('D:\\MMD-Work');
      expect(screen.getByText('D:\\MMD-Work\\.agents\\skills')).toBeInTheDocument();
      expect(screen.getByText('D:\\MMD-Work\\.codex\\skills')).toBeInTheDocument();

      await user.clear(screen.getByTestId('mirror-vault-root-input'));
      await user.type(screen.getByTestId('mirror-vault-root-input'), 'E:\\NewVault');
      await user.clear(screen.getByTestId('mirror-workspace-root-input'));
      await user.type(screen.getByTestId('mirror-workspace-root-input'), 'E:\\NewWork');
      await user.click(screen.getByTestId('mirror-save-local-paths-btn'));

      await waitFor(() => {
        expect(updateLocalSpy).toHaveBeenCalledWith(
          expect.objectContaining({
            vaultRoot: 'E:\\NewVault',
            workspaceRoot: 'E:\\NewWork',
          }),
        );
      });

      await user.click(screen.getByRole('button', { name: '立即双向同步' }));
      await waitFor(() => {
        expect(onNotify).toHaveBeenCalledWith(
          'success',
          '双向同步已完成',
          expect.stringContaining('已落盘 2 个技能到本机 AI 目录'),
        );
      });
    } finally {
      setActiveDataSource('local');
      delete (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
    }
  });

  it('renders clean Docker server overview card when runtimeMode === docker, hides edge-only controls, and surfaces CF_ACCESS_REQUIRED cleanly', async () => {
    const user = userEvent.setup();
    mockedApi.getMirrorStatus.mockResolvedValue({
      ...SAMPLE_MIRROR_STATUS,
      runtimeMode: 'docker',
      mode: 'primary',
      vaultRoot: '/data/vault',
      workspaceRoot: '/data/models',
    });
    mockedApi.listPlaceholders.mockRejectedValueOnce(
      new ApiHttpError(
        '被 Cloudflare Access 拦截，请填写 CF-Access-Client-Id / CF-Access-Client-Secret',
        401,
        'CF_ACCESS_REQUIRED',
      ),
    );

    render(<SkillsCollabView initialTab="mirror" onOpenClientDownload={() => undefined} />);

    expect(await screen.findByTestId('mirror-docker-banner')).toHaveTextContent(
      '当前页面是 NAS 主服务端（Docker）',
    );
    const serverCard = screen.getByTestId('mirror-docker-server-card');
    expect(serverCard).toHaveTextContent('/data/vault');
    expect(serverCard).toHaveTextContent('/data/models');
    expect(serverCard).toHaveTextContent('12');
    expect(serverCard).toHaveTextContent('29');
    expect(serverCard).toHaveTextContent('/mcp');
    expect(screen.getByTestId('mirror-speedtest-card')).toBeInTheDocument();
    expect(screen.getByText(/占位上传队列/)).toBeInTheDocument();
    expect(screen.getByTestId('mirror-client-download-btn')).toBeInTheDocument();

    // Edge-only inputs & controls must be hidden in Docker server mode
    expect(screen.queryByTestId('mirror-local-storage-card')).not.toBeInTheDocument();
    expect(screen.queryByTestId('mirror-vault-root-input')).not.toBeInTheDocument();
    expect(screen.queryByTestId('mirror-workspace-root-input')).not.toBeInTheDocument();
    expect(screen.queryByTestId('mirror-save-local-paths-btn')).not.toBeInTheDocument();
    expect(screen.queryByText(/远端 NAS URL/)).not.toBeInTheDocument();
    expect(screen.queryByText(/Blender 路径/)).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /释放未固定缓存/ })).not.toBeInTheDocument();
    expect(screen.queryByText('目标 AI 技能目录')).not.toBeInTheDocument();

    // Advanced nodeName input is collapsed by default and can be toggled open
    expect(screen.queryByTestId('mirror-docker-nodename-input')).not.toBeInTheDocument();
    await user.click(screen.getByTestId('mirror-docker-advanced-toggle'));
    expect(screen.getByTestId('mirror-docker-nodename-input')).toBeInTheDocument();

    const errBanner = await screen.findByTestId('mirror-error-banner');
    expect(errBanner).toHaveTextContent('CF_ACCESS_REQUIRED');
    expect(errBanner).toHaveTextContent('CF-Access-Client-Id');
  });

  it('displays localEnv status badges, auto-detects missing software paths without overwriting existing ones, saves full local config, and displays live mirror progress banner', async () => {
    const user = userEvent.setup();
    const updateLocalSpy = vi
      .spyOn(vaultApi, 'updateLocalSettingsDirect')
      .mockResolvedValue({
        workspaceRoot: 'D:\\MMD-Work',
        vaultRoot: 'D:\\MMD-Cache\\.vault',
        blenderPath: 'C:\\Blender\\blender.exe',
        pmxEditorPath: 'D:\\Tools\\PmxEditor_x64.exe',
        mdPath: 'C:\\MD\\MarvelousDesigner.exe',
        pythonPath: 'C:\\Python311\\python.exe',
        autoSafetyBackup: false,
        autoGenerateThumbnails: true,
        remoteVaultUrl: '',
        remoteApiToken: '',
        autoPushToNas: false,
        extra: {},
      });

    window.__TAURI_INTERNALS__ = { invoke: vi.fn().mockResolvedValue({}) };
    mockedApi.getMirrorStatus.mockResolvedValue({
      ...SAMPLE_MIRROR_STATUS,
      runtimeMode: 'desktop',
      vaultRoot: 'D:\\MMD-Cache\\.vault',
      workspaceRoot: 'D:\\MMD-Work',
      localEnv: {
        vaultRoot: 'D:\\MMD-Cache\\.vault',
        vaultRootExists: true,
        workspaceRoot: 'D:\\MMD-Work',
        workspaceRootExists: false,
        blenderPath: 'C:\\Blender\\blender.exe',
        blenderExists: true,
        pmxEditorPath: '',
        pmxEditorExists: false,
        mdPath: '',
        mdExists: false,
        pythonPath: '',
        pythonExists: false,
        autoSafetyBackup: true,
        autoGenerateThumbnails: true,
      },
    });
    mockedApi.detectLocalSoftwarePaths.mockResolvedValueOnce({
      blenderPath: 'C:\\OtherBlender\\blender.exe',
      pmxEditorPath: 'D:\\Tools\\PmxEditor_x64.exe',
      mdPath: 'C:\\MD\\MarvelousDesigner.exe',
      pythonPath: 'C:\\Python311\\python.exe',
    });

    try {
      render(
        <SkillsCollabView
          initialTab="mirror"
          liveTransfers={{
            uploadBytesPerSec: 0,
            downloadBytesPerSec: 2 * 1024 * 1024,
            activeCount: 1,
            serverTime: '2026-12-29T07:45:00Z',
            tasks: [
              {
                id: 'sync-1',
                kind: 'mirror_sync',
                title: '边缘镜像双向同步',
                direction: 'sync',
                status: 'running',
                stage: 'pulling',
                message: '正在同步技能',
                progress: 0.6,
                transferredBytes: 1024,
                totalBytes: 2048,
                uploadBytesPerSec: 0,
                downloadBytesPerSec: 2 * 1024 * 1024,
                etaSeconds: 2,
                completedItems: 6,
                totalItems: 10,
                startedAt: '2026-12-29T07:44:55Z',
                updatedAt: '2026-12-29T07:45:00Z',
                cancellable: false,
                jobId: null,
              },
            ],
          }}
        />,
      );

      expect(await screen.findByTestId('mirror-live-progress-banner')).toHaveTextContent('60%');
      expect(screen.getByTestId('mirror-blender-path-input')).toHaveValue('C:\\Blender\\blender.exe');
      expect(screen.getByText('将自动创建')).toBeInTheDocument();

      await user.click(screen.getByTestId('mirror-detect-software-btn'));
      await waitFor(() => {
        expect(mockedApi.detectLocalSoftwarePaths).toHaveBeenCalledTimes(1);
      });
      // Existing Blender path must NOT be overwritten
      expect(screen.getByTestId('mirror-blender-path-input')).toHaveValue('C:\\Blender\\blender.exe');
      expect(screen.getByTestId('mirror-pmx-path-input')).toHaveValue('D:\\Tools\\PmxEditor_x64.exe');
      expect(screen.getByTestId('mirror-md-path-input')).toHaveValue('C:\\MD\\MarvelousDesigner.exe');
      expect(screen.getByTestId('mirror-python-path-input')).toHaveValue('C:\\Python311\\python.exe');

      await user.click(screen.getByTestId('mirror-auto-safety-backup-toggle'));
      await user.click(screen.getByTestId('mirror-save-local-paths-btn'));

      await waitFor(() => {
        expect(updateLocalSpy).toHaveBeenCalledWith({
          vaultRoot: 'D:\\MMD-Cache\\.vault',
          workspaceRoot: 'D:\\MMD-Work',
          blenderPath: 'C:\\Blender\\blender.exe',
          pmxEditorPath: 'D:\\Tools\\PmxEditor_x64.exe',
          mdPath: 'C:\\MD\\MarvelousDesigner.exe',
          pythonPath: 'C:\\Python311\\python.exe',
          autoSafetyBackup: false,
          autoGenerateThumbnails: true,
        });
      });
    } finally {
      delete (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
    }
  });

  it('shows inherited auth badge, prefills effectiveRemoteUrl, and auto-saves dirty mirror config before sync', async () => {
    const user = userEvent.setup();
    const callOrder: string[] = [];
    const onLocalConfigSaved = vi.fn();

    mockedApi.getMirrorConfig.mockResolvedValueOnce({
      ...SAMPLE_MIRROR_CONFIG,
      remoteUrl: '',
      remoteTokenSet: false,
      effectiveRemoteUrl: 'https://inherited-nas.example.com',
      inheritedRemoteTokenSet: true,
      remoteSessionActive: true,
    });
    mockedApi.saveMirrorConfig.mockImplementationOnce(async (cfg) => {
      callOrder.push('save');
      return {
        ...SAMPLE_MIRROR_CONFIG,
        ...cfg,
      };
    });
    mockedApi.triggerMirrorSync.mockImplementationOnce(async () => {
      callOrder.push('sync');
      return {
        pulledCommits: 1,
        pushedCommits: 0,
        pulledSkills: 1,
        pushedSkills: 0,
      };
    });

    render(
      <SkillsCollabView
        initialTab="mirror"
        onLocalConfigSaved={onLocalConfigSaved}
      />,
    );

    expect(await screen.findByTestId('mirror-inherited-auth-badge')).toHaveTextContent(
      '已继承本机 NAS 登录态 / API Token',
    );
    const urlInput = screen.getByPlaceholderText('http://192.168.31.77:17420');
    expect(urlInput).toHaveValue('https://inherited-nas.example.com');

    await user.clear(urlInput);
    await user.type(urlInput, 'https://updated-nas.example.com');
    await user.click(screen.getByRole('button', { name: '立即双向同步' }));

    await waitFor(() => {
      expect(mockedApi.saveMirrorConfig).toHaveBeenCalledTimes(1);
      expect(mockedApi.triggerMirrorSync).toHaveBeenCalledTimes(1);
    });
    expect(callOrder).toEqual(['save', 'sync']);
    expect(mockedApi.saveMirrorConfig).toHaveBeenCalledWith(
      expect.objectContaining({
        remoteUrl: 'https://updated-nas.example.com',
      }),
    );
    expect(onLocalConfigSaved).toHaveBeenCalledTimes(1);
  });

  it('parsePinTargets unions pinnedTargets, pinnedAssetIds, and pinnedBranches without dropping Library-pinned assets', () => {
    const merged = parsePinTargets({
      ...SAMPLE_MIRROR_CONFIG,
      pinnedTargets: [{ assetId: 'asset-a', branchName: 'main', label: 'A' }],
      pinnedAssetIds: ['asset-library-pinned', 'asset-a'],
      pinnedBranches: ['asset-b:dev', 'asset-a:main'],
    });

    expect(merged).toEqual([
      { assetId: 'asset-a', branchName: 'main', label: 'A' },
      { assetId: 'asset-library-pinned' },
      { assetId: 'asset-a' },
      { assetId: 'asset-b', branchName: 'dev' },
    ]);
  });

  it('sends only nodeName when saving Docker server node name even if remoteUrl has non-URL value', async () => {
    const user = userEvent.setup();
    mockedApi.getMirrorConfig.mockResolvedValueOnce({
      ...SAMPLE_MIRROR_CONFIG,
      mode: 'primary',
      nodeName: 'old-nas',
      remoteUrl: 'aimidi',
    });
    mockedApi.getMirrorStatus.mockResolvedValue({
      ...SAMPLE_MIRROR_STATUS,
      runtimeMode: 'docker',
      mode: 'primary',
      nodeName: 'old-nas',
      vaultRoot: '/data/vault',
      workspaceRoot: '/data/models',
    });
    mockedApi.saveMirrorConfig.mockResolvedValueOnce({
      ...SAMPLE_MIRROR_CONFIG,
      mode: 'primary',
      nodeName: 'nas',
      remoteUrl: '',
    });

    render(<SkillsCollabView initialTab="mirror" />);

    await screen.findByTestId('mirror-docker-server-card');
    await user.click(screen.getByTestId('mirror-docker-advanced-toggle'));
    const input = screen.getByTestId('mirror-docker-nodename-input');
    expect(input).toHaveAttribute('autocomplete', 'off');
    await user.clear(input);
    await user.type(input, 'nas');
    await user.click(screen.getByRole('button', { name: '保存节点名' }));

    await waitFor(() => {
      expect(mockedApi.saveMirrorConfig).toHaveBeenCalledTimes(1);
    });
    const savedArg = mockedApi.saveMirrorConfig.mock.calls[0][0];
    expect(savedArg).toEqual({ nodeName: 'nas' });
    expect('remoteUrl' in savedArg).toBe(false);
  });

  it('renders Docker knownNodes overview card with self and edge PCs and removes non-self node', async () => {
    const user = userEvent.setup();
    const initialNodes = [
      {
        nodeId: 'node-nas',
        nodeName: 'nas',
        mode: 'primary',
        platform: 'linux',
        arch: 'aarch64',
        version: '0.1.0 (500238d)',
        lastSeenAt: '2026-12-29T09:50:00Z',
        lastSyncAt: '2026-12-29T09:49:00Z',
        lastAction: '主服务端运行中',
        cacheBytes: 5 * 1024 ** 3,
        pendingPlaceholders: 0,
        online: true,
        isSelf: true,
      },
      {
        nodeId: 'node-he',
        nodeName: 'he',
        mode: 'edge_mirror',
        platform: 'windows',
        arch: 'x86_64',
        version: '0.1.0 (500238d)',
        lastSeenAt: '2026-12-29T09:48:00Z',
        lastSyncAt: '2026-12-29T09:45:00Z',
        lastAction: '双向同步完成',
        cacheBytes: 2 * 1024 ** 3,
        pendingPlaceholders: 1,
        online: true,
        isSelf: false,
      },
      {
        nodeId: 'node-co',
        nodeName: 'co',
        mode: 'edge_mirror',
        platform: 'windows',
        arch: 'x86_64',
        version: '0.1.0 (3f98512)',
        lastSeenAt: '2026-12-28T09:00:00Z',
        lastSyncAt: '2026-12-28T08:50:00Z',
        lastAction: '技能同步完成',
        cacheBytes: 512 * 1024 ** 2,
        pendingPlaceholders: 0,
        online: false,
        isSelf: false,
      },
    ];

    mockedApi.getMirrorStatus
      .mockResolvedValueOnce({
        ...SAMPLE_MIRROR_STATUS,
        runtimeMode: 'docker',
        mode: 'primary',
        nodeId: 'node-nas',
        nodeName: 'nas',
        vaultRoot: '/data/vault',
        workspaceRoot: '/data/models',
        knownNodes: initialNodes,
      })
      .mockResolvedValueOnce({
        ...SAMPLE_MIRROR_STATUS,
        runtimeMode: 'docker',
        mode: 'primary',
        nodeId: 'node-nas',
        nodeName: 'nas',
        vaultRoot: '/data/vault',
        workspaceRoot: '/data/models',
        knownNodes: initialNodes.slice(0, 2),
      });
    mockedApi.removeKnownMirrorNode.mockResolvedValueOnce({ ok: true, nodeId: 'node-co' });

    render(<SkillsCollabView initialTab="mirror" />);

    const nodesCard = await screen.findByTestId('mirror-docker-nodes-card');
    expect(nodesCard).toHaveTextContent('集群全部节点 (3)');

    const nasRow = screen.getByTestId('mirror-node-row-node-nas');
    expect(nasRow).toHaveTextContent('nas');
    expect(nasRow).toHaveTextContent('主服务端');
    expect(nasRow).toHaveTextContent('本机');
    expect(nasRow).toHaveTextContent('在线');
    expect(nasRow).toHaveTextContent('linux aarch64 · 0.1.0 (500238d)');
    expect(screen.queryByTestId('mirror-node-remove-node-nas')).not.toBeInTheDocument();

    const heRow = screen.getByTestId('mirror-node-row-node-he');
    expect(heRow).toHaveTextContent('he');
    expect(heRow).toHaveTextContent('边缘镜像');
    expect(heRow).toHaveTextContent('在线');
    expect(heRow).toHaveTextContent('待上传 1');
    expect(heRow).toHaveTextContent('双向同步完成');
    expect(screen.getByTestId('mirror-node-remove-node-he')).toBeInTheDocument();

    const coRow = screen.getByTestId('mirror-node-row-node-co');
    expect(coRow).toHaveTextContent('co');
    expect(coRow).toHaveTextContent('离线');

    await user.click(screen.getByTestId('mirror-node-remove-node-co'));
    await waitFor(() => {
      expect(mockedApi.removeKnownMirrorNode).toHaveBeenCalledWith('node-co');
    });
    expect(await screen.findByTestId('mirror-docker-nodes-card')).toHaveTextContent(
      '集群全部节点 (2)',
    );
    expect(screen.queryByTestId('mirror-node-row-node-co')).not.toBeInTheDocument();
  });

  it('renders recent updates strip, low-score badge, and submits skill rating & feedback', async () => {
    const user = userEvent.setup();
    const ratedSkill: SkillSummary = {
      ...SAMPLE_SKILL,
      avgScore: 2.5,
      ratingCount: 2,
      latestRevisionAvgScore: 2.5,
      latestRevisionRatingCount: 2,
      needsIteration: true,
    };
    mockedApi.listSkills.mockResolvedValue({ skills: [ratedSkill], total: 1 });
    mockedApi.getSkill.mockResolvedValue({
      ...SAMPLE_DETAIL,
      skill: ratedSkill,
      recentRatings: [
        {
          id: 'rate-0',
          skillSlug: 'blender-hair-qa',
          revisionNo: 2,
          score: 2,
          outcome: 'outdated',
          raterKind: 'ai',
          raterName: 'codex',
          feedback: 'Blender 5.x 参数名变更',
          suggestedChanges: '更新脚本参数说明',
          createdAt: '2026-12-29T09:00:00Z',
        },
      ],
    });
    mockedApi.listSkillUpdates.mockResolvedValue({
      updates: [
        {
          slug: 'blender-hair-qa',
          name: '头发验收',
          scope: 'blender-workspace',
          revisionNo: 2,
          previousRevisionNo: 1,
          changelog: '补充侧视图检查项',
          changedFilesSummary: '修改 SKILL.md (+0 ~1 -0)',
          addedFiles: [],
          modifiedFiles: ['SKILL.md'],
          removedFiles: [],
          sourceNode: 'studio-win',
          updatedAt: '2026-12-29T09:00:00Z',
          avgScore: 2.5,
          ratingCount: 2,
          needsIteration: true,
        },
      ],
      lowScoreSkills: [
        {
          slug: 'blender-hair-qa',
          name: '头发验收',
          scope: 'blender-workspace',
          revisionNo: 2,
          avgScore: 2.5,
          ratingCount: 2,
          latestOutcome: 'outdated',
          latestFeedback: 'Blender 5.x 参数名变更',
          suggestedChanges: '更新脚本参数说明',
          updatedAt: '2026-12-29T09:00:00Z',
        },
      ],
      totalSkills: 1,
      ratedSkills: 1,
      needsIterationCount: 1,
    });
    mockedApi.rateSkill.mockResolvedValueOnce({
      ok: true,
      rating: {
        id: 'rate-1',
        skillSlug: 'blender-hair-qa',
        revisionNo: 2,
        score: 4,
        outcome: 'partial',
        raterKind: 'human',
        raterName: 'demo',
        feedback: '步骤基本准确，细节待补',
        suggestedChanges: '补充侧光截图示例',
        createdAt: '2026-12-29T09:30:00Z',
      },
      skill: {
        ...ratedSkill,
        avgScore: 3.0,
        ratingCount: 3,
      },
    });

    render(<SkillsCollabView />);

    const strip = await screen.findByTestId('skills-recent-updates');
    expect(strip).toHaveTextContent('近期技能更新 (1)');
    expect(screen.getByTestId('skills-low-score-badge')).toHaveTextContent('待迭代 (1)');
    expect(screen.getByTestId('low-score-chip-blender-hair-qa')).toHaveTextContent('2.5');
    expect(screen.getByTestId('skill-update-row-blender-hair-qa')).toHaveTextContent('r1→r2');
    expect(screen.getByTestId('skill-update-row-blender-hair-qa')).toHaveTextContent(
      '修改 SKILL.md (+0 ~1 -0)',
    );

    const panel = await screen.findByTestId('skill-rating-panel');
    expect(panel).toHaveTextContent('Blender 5.x 参数名变更');
    expect(panel).toHaveTextContent('已过时');
    expect(panel).toHaveTextContent('AI · codex');

    await user.click(screen.getByTestId('skill-rate-star-4'));
    await user.selectOptions(screen.getByTestId('skill-rate-outcome-select'), 'partial');
    await user.type(screen.getByTestId('skill-rate-feedback-input'), '步骤基本准确，细节待补');
    await user.type(screen.getByTestId('skill-rate-suggested-input'), '补充侧光截图示例');
    await user.click(screen.getByTestId('skill-rate-submit-btn'));

    await waitFor(() => {
      expect(mockedApi.rateSkill).toHaveBeenCalledWith('blender-hair-qa', {
        revisionNo: 2,
        score: 4,
        outcome: 'partial',
        raterKind: 'human',
        feedback: '步骤基本准确，细节待补',
        suggestedChanges: '补充侧光截图示例',
      });
    });
    expect(await screen.findByText('步骤基本准确，细节待补')).toBeInTheDocument();
  });

  it('submits quick skill iteration via iterateSkill while preserving companion files', async () => {
    const user = userEvent.setup();
    mockedApi.iterateSkill.mockResolvedValueOnce({
      ...SAMPLE_DETAIL,
      skill: {
        ...SAMPLE_SKILL,
        currentRevisionNo: 3,
      },
      skillMd: '# 头发验收 v3\n已补充 Blender 5.x 参数说明。',
    });

    render(<SkillsCollabView />);

    await user.click(await screen.findByTestId('skill-iterate-toggle-btn'));
    expect(screen.getByTestId('skill-iterate-drawer')).toBeInTheDocument();
    await user.type(
      screen.getByTestId('skill-iterate-changelog-input'),
      '更新 Blender 5.x 参数说明',
    );
    const mdInput = screen.getByTestId('skill-iterate-md-input');
    await user.clear(mdInput);
    await user.type(mdInput, '# 头发验收 v3\n已补充 Blender 5.x 参数说明。');
    await user.click(screen.getByTestId('skill-iterate-submit-btn'));

    await waitFor(() => {
      expect(mockedApi.iterateSkill).toHaveBeenCalledWith('blender-hair-qa', {
        expectedRevisionNo: 2,
        changelog: '更新 Blender 5.x 参数说明',
        skillMdBody: '# 头发验收 v3\n已补充 Blender 5.x 参数说明。',
        sourceNode: 'web-ui',
      });
    });
    expect(await screen.findByText(/已补充 Blender 5\.x 参数说明/)).toBeInTheDocument();
    expect(screen.queryByTestId('skill-iterate-drawer')).not.toBeInTheDocument();
  });

  it('defaults syncReferences toggle to checked (even when omitted), marks dirty, and saves syncReferences: false', async () => {
    const user = userEvent.setup();
    const legacyConfig = { ...SAMPLE_MIRROR_CONFIG } as Partial<EdgeMirrorConfig>;
    delete legacyConfig.syncReferences;
    mockedApi.getMirrorConfig.mockResolvedValueOnce(legacyConfig as EdgeMirrorConfig);

    render(<SkillsCollabView initialTab="mirror" />);

    const toggle = await screen.findByTestId('mirror-sync-references-toggle');
    expect(toggle).toBeChecked();
    expect(screen.getByText('缓存参考图到本地')).toBeInTheDocument();

    await user.click(toggle);
    expect(toggle).not.toBeChecked();

    // Background refresh while dirty must NOT revert the unchecked toggle
    await user.click(screen.getByRole('button', { name: '刷新' }));
    await waitFor(() => {
      expect(mockedApi.getMirrorConfig).toHaveBeenCalledTimes(2);
    });
    expect(toggle).not.toBeChecked();

    await user.click(screen.getByRole('button', { name: '保存镜像配置' }));
    await waitFor(() => {
      expect(mockedApi.saveMirrorConfig).toHaveBeenCalledTimes(1);
    });
    expect(mockedApi.saveMirrorConfig.mock.calls[0][0]).toEqual(
      expect.objectContaining({
        syncReferences: false,
      }),
    );
  });

  it('prevents mirror config/logs grid collapse on long unbreakable URL log entries', async () => {
    const longUrlMessage =
      '请求失败：https://vault.990722337.xyz/api/v2/sync/catalog-delta?includeThumbnails=true&includeGlbPreviews=true';
    mockedApi.getMirrorStatus.mockResolvedValueOnce({
      ...SAMPLE_MIRROR_STATUS,
      recentLog: [
        {
          timestamp: '2026-12-30T02:50:00Z',
          level: 'error',
          message: longUrlMessage,
        },
      ],
    });

    render(<SkillsCollabView initialTab="mirror" />);

    const grid = await screen.findByTestId('mirror-config-logs-grid');
    expect(grid).toHaveClass('xl:grid-cols-[minmax(0,1.2fr)_minmax(0,1fr)]');
    expect(grid).not.toHaveClass('xl:grid-cols-[1.2fr_1fr]');

    const form = screen.getByTestId('mirror-config-form');
    const rightCol = screen.getByTestId('mirror-right-column');
    const logCard = screen.getByTestId('mirror-recent-log-card');
    expect(form).toHaveClass('min-w-0');
    expect(rightCol).toHaveClass('min-w-0');
    expect(logCard).toHaveClass('min-w-0', 'overflow-hidden');

    const logMsg = screen.getByText(longUrlMessage);
    expect(logMsg).toHaveClass('break-all', '[overflow-wrap:anywhere]');

    // Paired URL/Token and CF-Access rows align inputs at the bottom and shrink cleanly
    const urlRow = screen.getByPlaceholderText('http://192.168.31.77:17420').closest('div');
    const cfRow = screen.getByTestId('mirror-cf-id-input').closest('div');
    expect(urlRow).toHaveClass('items-end');
    expect(cfRow).toHaveClass('items-end');
    expect(screen.getByPlaceholderText('http://192.168.31.77:17420').closest('label')).toHaveClass(
      'min-w-0',
    );
    expect(screen.getByTestId('mirror-cf-id-input').closest('label')).toHaveClass('min-w-0');
  });

  it('hardens mirror error banner, placeholder items, localEnv grids, skillTargetDirs, and Docker knownNodes against overflow', async () => {
    const longErrUrl =
      '拉取目录失败：https://vault.990722337.xyz/api/v2/sync/catalog-delta?includeThumbnails=true&includeGlbPreviews=true&includeAllReferences=true';
    const longBranch = 'feature/extremely-long-branch-name-without-spaces-0123456789abcdef';
    const longSkillDir =
      'C:\\Users\\Administrator\\AppData\\Local\\Programs\\ModelVault\\workspaces\\very-long-folder-name\\.agents\\skills';
    const longAction =
      'synced:https://vault.990722337.xyz/api/v2/sync/catalog-delta?cursor=2026-12-30T03:00:00Z';

    mockedApi.listPlaceholders.mockResolvedValueOnce([
      {
        commitId: 'ph-long',
        assetId: 'asset-taiho',
        variantId: 'var-1',
        characterName: '大凤',
        skinName: '素体',
        variantName: '主线',
        branchName: longBranch,
        versionLabel: 'v5',
        syncState: 'uploading',
        originNodeId: '11111111-2222-3333-4444-555555555555',
        originNodeName: '',
        uploadedFiles: 2,
        totalFiles: 4,
        uploadedBytes: 500,
        totalBytes: 1000,
        syncUpdatedAt: '2026-12-28T09:00:00Z',
        createdAt: '2026-12-28T08:59:00Z',
      },
    ]);
    mockedApi.getMirrorStatus.mockResolvedValueOnce({
      ...SAMPLE_MIRROR_STATUS,
      runtimeMode: 'desktop',
      vaultRoot: 'D:\\MMD-Cache\\.vault',
      workspaceRoot: 'D:\\MMD-Work',
      skillTargetDirs: [longSkillDir],
    });
    mockedApi.getMirrorConfig.mockRejectedValueOnce(new Error(longErrUrl));

    const { unmount } = render(<SkillsCollabView initialTab="mirror" />);

    const errBanner = await screen.findByTestId('mirror-error-banner');
    expect(errBanner).toHaveClass('overflow-hidden');
    const errText = screen.getByText(longErrUrl);
    expect(errText).toHaveClass('break-all', '[overflow-wrap:anywhere]');
    expect(errText.parentElement).toHaveClass('min-w-0', 'flex-1');

    const phItem = screen.getByTestId('placeholder-item-ph-long');
    expect(phItem).toHaveClass('min-w-0', 'overflow-hidden');
    expect(phItem.closest('.rounded-xl.bg-\\[\\#14171D\\]')).toHaveClass(
      'min-w-0',
      'overflow-hidden',
    );
    const branchOriginLine = screen.getByText(
      `${longBranch} · 来源 11111111-2222-3333-4444-555555555555`,
    );
    expect(branchOriginLine).toHaveClass('truncate');
    expect(branchOriginLine.parentElement).toHaveClass('min-w-0', 'flex-1');
    expect(screen.getByText(/上传中 50%/).parentElement).toHaveClass('flex-wrap');

    const localCard = screen.getByTestId('mirror-local-storage-card');
    expect(localCard).toHaveClass('min-w-0', 'overflow-hidden');
    expect(screen.getByText(longSkillDir)).toHaveClass(
      'max-w-full',
      'break-all',
      '[overflow-wrap:anywhere]',
    );
    const vaultLabel = screen.getByTestId('mirror-vault-root-input').closest('label');
    const blenderLabel = screen.getByTestId('mirror-blender-path-input').closest('label');
    expect(vaultLabel).toHaveClass('min-w-0');
    expect(vaultLabel?.parentElement).toHaveClass('items-end');
    expect(blenderLabel).toHaveClass('min-w-0');
    expect(blenderLabel?.parentElement).toHaveClass('items-end');

    unmount();

    // Docker mode: knownNodes + placeholder card
    mockedApi.listPlaceholders.mockResolvedValueOnce([
      {
        commitId: 'ph-docker',
        assetId: 'asset-taiho',
        variantId: 'var-1',
        characterName: '大凤',
        skinName: '素体',
        variantName: '主线',
        branchName: longBranch,
        versionLabel: 'v6',
        syncState: 'placeholder',
        originNodeId: 'node-he',
        originNodeName: 'he-workstation-uuid-0123456789',
        uploadedFiles: 0,
        totalFiles: 2,
        uploadedBytes: 0,
        totalBytes: 2048,
        syncUpdatedAt: '2026-12-28T09:00:00Z',
        createdAt: '2026-12-28T08:59:00Z',
      },
    ]);
    mockedApi.getMirrorStatus.mockResolvedValueOnce({
      ...SAMPLE_MIRROR_STATUS,
      runtimeMode: 'docker',
      mode: 'primary',
      nodeId: 'node-nas',
      nodeName: 'nas',
      vaultRoot: '/data/vault',
      workspaceRoot: '/data/models',
      knownNodes: [
        {
          nodeId: 'node-he',
          nodeName: 'he-ultra-long-node-name-without-spaces-0123456789',
          mode: 'edge_mirror',
          lastSeenAt: '2026-12-30T03:00:00Z',
          lastAction: longAction,
          online: true,
          isSelf: false,
        },
      ],
    });

    render(<SkillsCollabView initialTab="mirror" />);

    const nodesCard = await screen.findByTestId('mirror-docker-nodes-card');
    expect(nodesCard).toHaveClass('min-w-0', 'overflow-hidden');
    const nodeRow = screen.getByTestId('mirror-node-row-node-he');
    expect(nodeRow).toHaveClass('min-w-0', 'overflow-hidden');
    expect(screen.getByText('he-ultra-long-node-name-without-spaces-0123456789')).toHaveClass(
      'max-w-full',
      'truncate',
    );
    expect(screen.getByText(longAction)).toHaveClass(
      'min-w-0',
      'max-w-full',
      'break-all',
      '[overflow-wrap:anywhere]',
    );

    const dockerPh = screen.getByTestId('placeholder-item-ph-docker');
    expect(dockerPh).toHaveClass('min-w-0', 'overflow-hidden');
    expect(dockerPh.closest('.rounded-xl.bg-\\[\\#14171D\\]')).toHaveClass(
      'min-w-0',
      'overflow-hidden',
    );
    expect(
      screen.getByText(`${longBranch} · 来源 he-workstation-uuid-0123456789`),
    ).toHaveClass('truncate');
    expect(screen.getByText(/待上传占位/).parentElement).toHaveClass('flex-wrap');
  });

  it('marks mirror config dirty on uploadMode, maxCacheGb, syncMode, syncIntervalMins, skillSyncTargets, and pinTargets edits/removals', async () => {
    const user = userEvent.setup();
    render(<SkillsCollabView initialTab="mirror" />);

    const uploadModeSelect = await screen.findByLabelText('上传模式');
    const maxCacheInput = screen.getByLabelText('缓存上限 (GB)');
    const syncModeSelect = screen.getByLabelText('同步方式');
    const syncIntervalSelect = screen.getByLabelText('定时间隔');

    await user.selectOptions(uploadModeSelect, 'direct');
    await user.clear(maxCacheInput);
    await user.type(maxCacheInput, '42');
    await user.selectOptions(syncModeSelect, 'scheduled');
    await user.selectOptions(syncIntervalSelect, '30');

    const claudeToggle = screen.getByText('claude').closest('label')?.querySelector('input');
    expect(claudeToggle).toBeTruthy();
    await user.click(claudeToggle!);

    await user.type(screen.getByPlaceholderText('资产 ID（如 asset-taiho）'), 'asset-bismarck');
    await user.type(screen.getByPlaceholderText('分支（可选，如 main）'), 'dev');
    await user.click(screen.getByRole('button', { name: '添加固定' }));
    expect(screen.getByText('asset-bismarck:dev')).toBeInTheDocument();

    // Refresh must preserve ALL unsaved edits
    await user.click(screen.getByRole('button', { name: '刷新' }));
    await waitFor(() => {
      expect(mockedApi.getMirrorConfig).toHaveBeenCalledTimes(2);
    });
    expect(uploadModeSelect).toHaveValue('direct');
    expect(maxCacheInput).toHaveValue(42);
    expect(syncModeSelect).toHaveValue('scheduled');
    expect(syncIntervalSelect).toHaveValue('30');
    expect(claudeToggle).toBeChecked();
    expect(screen.getByText('asset-bismarck:dev')).toBeInTheDocument();

    // Save, then verify removing a pin target alone marks dirty and survives refresh
    await user.click(screen.getByRole('button', { name: '保存镜像配置' }));
    await waitFor(() => {
      expect(mockedApi.saveMirrorConfig).toHaveBeenCalledTimes(1);
    });
    const removeBtn = screen.getByText('asset-taiho').parentElement?.querySelector('button');
    expect(removeBtn).toBeTruthy();
    await user.click(removeBtn!);
    expect(screen.queryByText('asset-taiho')).not.toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: '刷新' }));
    await waitFor(() => {
      expect(mockedApi.getMirrorConfig).toHaveBeenCalledTimes(3);
    });
    expect(screen.queryByText('asset-taiho')).not.toBeInTheDocument();
  });

  it('invokes onLibraryDataChanged after full mirror sync and non-dry-run cache evict, but not on skills-only sync', async () => {
    const user = userEvent.setup();
    const onLibraryDataChanged = vi.fn();
    mockedApi.evictMirrorCache.mockResolvedValue({
      dryRun: false,
      evictedBlobs: 2,
      evictedChunks: 4,
      demotedCommits: 1,
      freedBytes: 1024,
      remainingCacheBytes: 4096,
    });

    render(
      <SkillsCollabView
        initialTab="mirror"
        onLibraryDataChanged={onLibraryDataChanged}
      />,
    );

    await screen.findByRole('button', { name: '立即双向同步' });

    await user.click(screen.getByRole('button', { name: '仅同步技能' }));
    await waitFor(() => {
      expect(mockedApi.triggerMirrorSync).toHaveBeenCalledWith({
        direction: 'both',
        includeSkills: true,
        hydratePinned: false,
      });
    });
    expect(onLibraryDataChanged).not.toHaveBeenCalled();

    await user.click(screen.getByRole('button', { name: '立即双向同步' }));
    await waitFor(() => {
      expect(onLibraryDataChanged).toHaveBeenCalledTimes(1);
    });

    await user.click(screen.getByRole('button', { name: /释放未固定缓存/ }));
    await waitFor(() => {
      expect(mockedApi.evictMirrorCache).toHaveBeenCalledWith({ dryRun: false });
      expect(onLibraryDataChanged).toHaveBeenCalledTimes(2);
    });
  });
});
