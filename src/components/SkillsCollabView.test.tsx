import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { SkillsCollabView } from './SkillsCollabView';
import { collabApi, formatCommitSyncError, normalizeMirrorUploadMode } from '../api/collabApi';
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
  beforeEach(() => {
    vi.clearAllMocks();
    mockedApi.listSkills.mockResolvedValue({ skills: [SAMPLE_SKILL], total: 1 });
    mockedApi.getSkill.mockResolvedValue(SAMPLE_DETAIL);
    mockedApi.readSkillFile.mockResolvedValue({
      content: '# Checklist\n- 检查发根贴合',
      contentType: 'text/markdown',
      etag: '"h2"',
      revisionNo: 2,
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
});
