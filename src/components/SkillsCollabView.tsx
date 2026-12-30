import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties } from 'react';
import {
  AlertTriangle,
  BookOpen,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Clock,
  CloudCog,
  Copy,
  Database,
  Download,
  FileCode2,
  FileText,
  FolderOpen,
  Gauge,
  HardDrive,
  History,
  Image as ImageIcon,
  Link2,
  Loader2,
  Maximize2,
  MonitorDown,
  Pin,
  Plus,
  RefreshCw,
  Save,
  Search,
  Server,
  Sparkles,
  Star,
  Trash2,
  Wrench,
  X,
  XCircle,
} from 'lucide-react';
import {
  collabApi,
  formatCfAccessError,
  getCollabBaseOrigin,
  isBinarySkillFile,
  isImageSkillFile,
  normalizeMirrorUploadMode,
  runBrowserDirectSpeedtest,
} from '../api/collabApi';
import { ModelPreviewLightbox } from './ModelPreviewLightbox';
import { NasSpeedtestResultCard } from './NasSpeedtestResultCard';
import { ToolsAlignPanel } from './ToolsAlignPanel';
import {
  ApiHttpError,
  getActiveAuthToken,
  getActiveDataSource,
  getLocalDesktopApiBaseUrl,
  isTauriRuntime,
  vaultApi,
} from '../api/vaultApi';
import type {
  EdgeMirrorConfig,
  EdgeMirrorMode,
  EdgeMirrorStatus,
  KnownMirrorNode,
  LiveTransferStatus,
  McpToolDescriptor,
  MirrorEvictResult,
  MirrorPinTarget,
  MirrorSyncMode,
  MirrorUploadMode,
  NasSpeedtestResult,
  PlaceholderCommitSummary,
  SkillBudgetSummary,
  SkillCliTarget,
  SkillDetail,
  SkillLesson,
  SkillLessonCandidate,
  SkillLessonTier,
  SkillRatingOutcome,
  SkillSummary,
  SkillSyncTarget,
  SkillUpdatesSummary,
} from '../types/collab';
import type { HealthInfo } from '../types/models';
import { copyTextToClipboard } from '../utils/aiRef';
import { formatBytes, formatRelativeTime, shortHash } from '../utils/format';

export type CollabSubTab = 'skills' | 'lessons' | 'mcp' | 'mirror' | 'tools';

export interface SkillsCollabViewProps {
  initialTab?: CollabSubTab;
  onNotify?: (kind: 'success' | 'error' | 'info', title: string, detail?: string) => void;
  onOpenClientDownload?: () => void;
  onLocalConfigSaved?: () => Promise<void> | void;
  onLibraryDataChanged?: () => void;
  liveTransfers?: LiveTransferStatus | null;
  isDockerServer?: boolean;
}

const DEFAULT_CLI_TARGETS: Array<{ key: SkillCliTarget; label: string; dir: string }> = [
  { key: 'antigravity', label: 'Antigravity', dir: '.agents/skills' },
  { key: 'claude', label: 'Claude', dir: '.claude/skills' },
  { key: 'codex', label: 'Codex', dir: '.codex/skills' },
  { key: 'cursor', label: 'Cursor', dir: '.cursor/skills' },
  { key: 'custom', label: '自定义目录', dir: './my-skills' },
];

const SYNC_INTERVAL_OPTIONS = [5, 15, 30, 60] as const;

const FROZEN_MCP_TOOLS: McpToolDescriptor[] = [
  { name: 'skills_list', description: '搜索并列出 NAS SQLite 中的技能（支持 FTS5 + 中文混合检索）' },
  { name: 'skills_get', description: '获取指定技能的 SKILL.md 正文、文件列表与修订历史' },
  { name: 'skills_read_file', description: '读取技能包内指定相对路径文件（references/、scripts/ 等）' },
  { name: 'skills_upsert', description: '新增或更新技能并生成新修订版本（支持乐观并发检查）' },
  { name: 'skills_manifest', description: '获取技能包内容哈希与文件清单，用于多端增量同步' },
  { name: 'search_lessons', description: '按问题/报错签名混合检索历史经验（自动递增 hitCount）' },
  { name: 'record_lesson', description: '记录经验：memory 直入库，rule/skill 自动进入待审核候选队列' },
  { name: 'list_lesson_candidates', description: '列出待审核或已处理的经验候选条目' },
  { name: 'review_lesson_candidate', description: '批准或忽略经验候选（可指定目标层级）' },
  { name: 'list_repo_rules_budget', description: '统计技能与规则的字节数与 CJK 感知 Token 预算' },
  { name: 'vault_health', description: '查询模型仓库服务健康度与运行模式' },
  { name: 'vault_list_assets', description: '列出角色/皮肤/服装资产清单' },
  { name: 'vault_get_asset_graph', description: '获取资产分支 DAG 与提交同步状态' },
  { name: 'vault_get_commit_manifest', description: '获取提交文件清单与 BLAKE3 校验信息' },
  { name: 'vault_resolve_ref', description: '解析 mv://... AI 引用到具体资产/版本/文件' },
  { name: 'vault_search_parts', description: '按槽位/关键词检索已索引的模型部件' },
  { name: 'vault_list_references', description: '检索角色设定图与三视图参考库' },
  { name: 'vault_list_placeholders', description: '查看正在上传中的占位快照队列' },
  { name: 'mirror_status', description: '查看多地边缘镜像节点状态与缓存占用' },
  { name: 'mirror_trigger_sync', description: '手动触发双向元数据/技能/固定资产同步' },
];

function errMessage(err: unknown): string {
  const cfMsg = formatCfAccessError(err);
  if (cfMsg) return cfMsg;
  if (typeof err === 'string' && err.trim()) return err.trim();
  if (err instanceof ApiHttpError) return err.message;
  if (err instanceof Error) return err.message;
  return '操作失败，请稍后重试';
}

const CHECKERBOARD_STYLE: CSSProperties = {
  backgroundColor: '#12151C',
  backgroundImage:
    'linear-gradient(45deg, #1B202B 25%, transparent 25%), linear-gradient(-45deg, #1B202B 25%, transparent 25%), linear-gradient(45deg, transparent 75%, #1B202B 75%), linear-gradient(-45deg, transparent 75%, #1B202B 75%)',
  backgroundSize: '20px 20px',
  backgroundPosition: '0 0, 0 10px, 10px -10px, -10px 0px',
};

function isSvgSkillFile(relPath: string, mimeType?: string): boolean {
  const mime = (mimeType || '').split(';')[0].trim().toLowerCase();
  if (mime === 'image/svg+xml') return true;
  return relPath.split('?')[0].split('#')[0].toLowerCase().endsWith('.svg');
}

function getBasename(relPath: string): string {
  const idx = Math.max(relPath.lastIndexOf('/'), relPath.lastIndexOf('\\'));
  return idx >= 0 ? relPath.slice(idx + 1) : relPath;
}

function triggerBlobDownload(blob: Blob, filename: string): void {
  const url = URL.createObjectURL(blob);
  const link = document.createElement('a');
  link.href = url;
  link.download = filename;
  link.style.display = 'none';
  document.body.appendChild(link);
  link.click();
  link.remove();
  window.setTimeout(() => {
    URL.revokeObjectURL(url);
  }, 10000);
}

function tierBadge(tier: SkillLessonTier) {
  if (tier === 'rule') {
    return {
      label: 'Rule 规则',
      cls: 'bg-amber-500/15 border-amber-400/40 text-amber-200',
    };
  }
  if (tier === 'skill') {
    return {
      label: 'Skill 技能',
      cls: 'bg-violet-500/15 border-violet-400/40 text-violet-200',
    };
  }
  return {
    label: 'Memory 记忆',
    cls: 'bg-sky-500/15 border-sky-400/40 text-sky-200',
  };
}

function matchTypeBadge(matchType?: string) {
  if (!matchType) return null;
  const label =
    matchType === 'fts+like' ? 'FTS+CJK' : matchType === 'like' ? 'CJK 模糊' : 'FTS5';
  return (
    <span className="px-1.5 py-0.2 rounded bg-emerald-500/12 border border-emerald-400/30 text-emerald-300 text-[9.5px] font-mono-num">
      {label}
    </span>
  );
}

function ratingOutcomeMeta(outcome: string): { label: string; cls: string } {
  switch (outcome) {
    case 'partial':
      return {
        label: '部分有效',
        cls: 'bg-sky-500/15 border-sky-400/35 text-sky-200',
      };
    case 'failed':
      return {
        label: '有错误',
        cls: 'bg-rose-500/15 border-rose-400/35 text-rose-200',
      };
    case 'outdated':
      return {
        label: '已过时',
        cls: 'bg-amber-500/15 border-amber-400/35 text-amber-200',
      };
    default:
      return {
        label: '顺手可用',
        cls: 'bg-emerald-500/15 border-emerald-400/35 text-emerald-200',
      };
  }
}

function mirrorRoleMeta(mode: string): { label: string; cls: string } {
  if (mode === 'primary') {
    return {
      label: '主服务端',
      cls: 'bg-[#1C2D47] border-[#335382] text-[#B8D5FF]',
    };
  }
  if (mode === 'edge_mirror' || mode === 'edge') {
    return {
      label: '边缘镜像',
      cls: 'bg-violet-500/15 border-violet-400/35 text-violet-200',
    };
  }
  return {
    label: '独立节点',
    cls: 'bg-slate-500/15 border-slate-400/30 text-slate-200',
  };
}

export function parsePinTargets(config: EdgeMirrorConfig): MirrorPinTarget[] {
  const items: MirrorPinTarget[] = [];
  const seen = new Set<string>();
  const add = (item: MirrorPinTarget) => {
    const assetId = item.assetId.trim();
    if (!assetId) return;
    const branchName = item.branchName?.trim() || undefined;
    const key = `${assetId}::${branchName ?? ''}`;
    if (seen.has(key)) return;
    seen.add(key);
    items.push(branchName ? { ...item, assetId, branchName } : { ...item, assetId });
  };
  if (Array.isArray(config.pinnedTargets)) {
    for (const entry of config.pinnedTargets) {
      if (entry && typeof entry.assetId === 'string') add(entry);
    }
  }
  for (const id of config.pinnedAssetIds ?? []) {
    if (id.trim()) add({ assetId: id.trim() });
  }
  for (const entry of config.pinnedBranches ?? []) {
    const idx = entry.indexOf(':');
    if (idx > 0) {
      add({
        assetId: entry.slice(0, idx).trim(),
        branchName: entry.slice(idx + 1).trim(),
      });
    } else if (entry.trim()) {
      add({ assetId: entry.trim() });
    }
  }
  return items;
}

function defaultMirrorConfig(): EdgeMirrorConfig {
  return {
    nodeId: '',
    nodeName: 'local-workstation',
    mode: 'standalone',
    enabled: false,
    remoteUrl: '',
    remoteToken: '',
    remoteTokenSet: false,
    remoteTokenMask: '',
    syncIntervalMins: 15,
    maxCacheBytes: 20 * 1024 * 1024 * 1024,
    autoHydrateOnDemand: true,
    syncSkills: true,
    syncThumbnails: true,
    syncGlbPreviews: true,
    syncReferences: true,
    pinnedAssetIds: [],
    pinnedBranches: [],
    uploadMode: 'placeholder_first',
    syncMode: 'manual',
    skillSyncTargets: DEFAULT_CLI_TARGETS.slice(0, 4).map((t) => ({
      client: t.key,
      dir: t.dir,
      enabled: t.key === 'antigravity',
    })),
    pinnedTargets: [],
  };
}

function CopyButton({
  text,
  label = '复制',
  onCopied,
  testId,
}: {
  text: string;
  label?: string;
  onCopied?: () => void;
  testId?: string;
}) {
  const [copied, setCopied] = useState(false);

  const handleCopy = async () => {
    const ok = await copyTextToClipboard(text);
    if (ok) {
      setCopied(true);
      onCopied?.();
      window.setTimeout(() => setCopied(false), 1600);
    }
  };

  return (
    <button
      type="button"
      data-testid={testId}
      onClick={() => void handleCopy()}
      className="h-6 px-2 rounded-md bg-[#1A2232] hover:bg-[#243047] border border-[#2F3D57] text-[10.5px] font-medium text-[#C8D8F5] inline-flex items-center gap-1 transition cursor-pointer shrink-0"
    >
      {copied ? (
        <>
          <Check className="w-3 h-3 text-emerald-400" />
          <span className="text-emerald-300">已复制</span>
        </>
      ) : (
        <>
          <Copy className="w-3 h-3" />
          <span>{label}</span>
        </>
      )}
    </button>
  );
}

export function SkillsCollabView({
  initialTab = 'skills',
  onNotify,
  onOpenClientDownload,
  onLocalConfigSaved,
  onLibraryDataChanged,
  liveTransfers = null,
  isDockerServer: isDockerServerProp,
}: SkillsCollabViewProps) {
  const [subTab, setSubTab] = useState<CollabSubTab>(initialTab);

  // ---------- Tab 1: Skill Hub ----------
  const [skills, setSkills] = useState<SkillSummary[]>([]);
  const [skillsLoading, setSkillsLoading] = useState(false);
  const [skillsError, setSkillsError] = useState<string | null>(null);
  const [skillQuery, setSkillQuery] = useState('');
  const [skillScope, setSkillScope] = useState('');
  const [selectedSlug, setSelectedSlug] = useState<string | null>(null);
  const selectedSlugRef = useRef<string | null>(null);
  selectedSlugRef.current = selectedSlug;
  const [selectedDetail, setSelectedDetail] = useState<SkillDetail | null>(null);
  const [detailLoading, setDetailLoading] = useState(false);
  const [activeFilePath, setActiveFilePath] = useState<string>('SKILL.md');
  const [activeFileContent, setActiveFileContent] = useState<string>('');
  const [fileLoading, setFileLoading] = useState(false);
  const [fileError, setFileError] = useState<string | null>(null);
  const [fileBlobUrl, setFileBlobUrl] = useState<string | null>(null);
  const [fileBlobMime, setFileBlobMime] = useState<string>('');
  const [imageDimensions, setImageDimensions] = useState<{ width: number; height: number } | null>(
    null,
  );
  const [imageDecodeFailed, setImageDecodeFailed] = useState(false);
  const [svgViewMode, setSvgViewMode] = useState<'preview' | 'source'>('preview');
  const [svgSourceLoaded, setSvgSourceLoaded] = useState(false);
  const [svgSourceError, setSvgSourceError] = useState<string | null>(null);
  const [fileDownloading, setFileDownloading] = useState(false);
  const [lightboxOpen, setLightboxOpen] = useState(false);
  const fileBlobUrlRef = useRef<string | null>(null);
  const fileReqSeqRef = useRef(0);
  const [cliTarget, setCliTarget] = useState<SkillCliTarget>('antigravity');
  const [customCliDir, setCustomCliDir] = useState('./my-skills');

  const [editorMode, setEditorMode] = useState<'none' | 'create' | 'edit'>('none');
  const [editSlug, setEditSlug] = useState('');
  const [editName, setEditName] = useState('');
  const [editDescription, setEditDescription] = useState('');
  const [editScope, setEditScope] = useState('global');
  const [editChangelog, setEditChangelog] = useState('');
  const [editSkillMd, setEditSkillMd] = useState('');
  const [savingSkill, setSavingSkill] = useState(false);

  const [skillUpdates, setSkillUpdates] = useState<SkillUpdatesSummary | null>(null);
  const [updatesExpanded, setUpdatesExpanded] = useState(true);
  const [updatesShowAll, setUpdatesShowAll] = useState(false);

  const [rateScore, setRateScore] = useState(5);
  const [rateOutcome, setRateOutcome] = useState<SkillRatingOutcome>('success');
  const [rateFeedback, setRateFeedback] = useState('');
  const [rateSuggestedChanges, setRateSuggestedChanges] = useState('');
  const [submittingRating, setSubmittingRating] = useState(false);

  const [iterateOpen, setIterateOpen] = useState(false);
  const [iterateChangelog, setIterateChangelog] = useState('');
  const [iterateSkillMd, setIterateSkillMd] = useState('');
  const [submittingIterate, setSubmittingIterate] = useState(false);

  // ---------- Tab 2: Lessons (Auto-Skill) ----------
  const [lessons, setLessons] = useState<SkillLesson[]>([]);
  const [candidates, setCandidates] = useState<SkillLessonCandidate[]>([]);
  const [budget, setBudget] = useState<SkillBudgetSummary | null>(null);
  const [lessonsLoading, setLessonsLoading] = useState(false);
  const [lessonsError, setLessonsError] = useState<string | null>(null);
  const [lessonQuery, setLessonQuery] = useState('');
  const [lessonTierFilter, setLessonTierFilter] = useState<SkillLessonTier | ''>('');
  const [showBudgetDetails, setShowBudgetDetails] = useState(false);

  const [recTitle, setRecTitle] = useState('');
  const [recProblem, setRecProblem] = useState('');
  const [recSolution, setRecSolution] = useState('');
  const [recErrorSig, setRecErrorSig] = useState('');
  const [recTags, setRecTags] = useState('');
  const [recScope, setRecScope] = useState('global');
  const [recTier, setRecTier] = useState<SkillLessonTier>('memory');
  const [recordingLesson, setRecordingLesson] = useState(false);
  const [reviewingId, setReviewingId] = useState<string | null>(null);

  // ---------- Tab 3: URL MCP ----------
  const [mcpTokenPreview, setMcpTokenPreview] = useState(() => getActiveAuthToken() || '');
  const [mcpProbing, setMcpProbing] = useState(false);
  const [mcpProbeError, setMcpProbeError] = useState<string | null>(null);
  const [mcpLiveTools, setMcpLiveTools] = useState<McpToolDescriptor[] | null>(null);
  const [mcpSessionId, setMcpSessionId] = useState<string | null>(null);

  // ---------- Tab 4: Multi-site Mirror & Placeholders ----------
  const [mirrorConfig, setMirrorConfig] = useState<EdgeMirrorConfig>(defaultMirrorConfig);
  const [mirrorStatus, setMirrorStatus] = useState<EdgeMirrorStatus | null>(null);
  const [mirrorStatusChecked, setMirrorStatusChecked] = useState(false);
  const [placeholders, setPlaceholders] = useState<PlaceholderCommitSummary[]>([]);
  const [mirrorLoading, setMirrorLoading] = useState(false);
  const [mirrorError, setMirrorError] = useState<string | null>(null);
  const [mirrorErrorIsCfAccess, setMirrorErrorIsCfAccess] = useState(false);
  const [savingMirror, setSavingMirror] = useState(false);
  const [syncingMirror, setSyncingMirror] = useState(false);
  const [evictingMirror, setEvictingMirror] = useState(false);
  const [removingNodeId, setRemovingNodeId] = useState<string | null>(null);
  const [lastEvictResult, setLastEvictResult] = useState<MirrorEvictResult | null>(null);
  const [cancelingCommitId, setCancelingCommitId] = useState<string | null>(null);
  const [localVaultRootInput, setLocalVaultRootInput] = useState('');
  const [localWorkspaceRootInput, setLocalWorkspaceRootInput] = useState('');
  const [localBlenderPathInput, setLocalBlenderPathInput] = useState('');
  const [localPmxPathInput, setLocalPmxPathInput] = useState('');
  const [localMdPathInput, setLocalMdPathInput] = useState('');
  const [localPythonPathInput, setLocalPythonPathInput] = useState('');
  const [localAutoSafetyBackup, setLocalAutoSafetyBackup] = useState(true);
  const [localAutoGenerateThumbnails, setLocalAutoGenerateThumbnails] = useState(true);
  const [detectingSoftware, setDetectingSoftware] = useState(false);
  const [savingLocalPaths, setSavingLocalPaths] = useState(false);
  const [localPathsDirty, setLocalPathsDirty] = useState(false);
  const localPathsDirtyRef = useRef(false);
  const mirrorConfigDirtyRef = useRef(false);
  const [tokenInput, setTokenInput] = useState('');
  const [clearToken, setClearToken] = useState(false);
  const [cfClientIdInput, setCfClientIdInput] = useState('');
  const [cfSecretInput, setCfSecretInput] = useState('');
  const [clearCfSecret, setClearCfSecret] = useState(false);
  const [speedtestingMirror, setSpeedtestingMirror] = useState(false);
  const [mirrorSpeedtestResult, setMirrorSpeedtestResult] = useState<NasSpeedtestResult | null>(
    null,
  );
  const [healthInfo, setHealthInfo] = useState<HealthInfo | null>(null);
  const [showDockerAdvanced, setShowDockerAdvanced] = useState(false);
  const [uploadMode, setUploadMode] = useState<MirrorUploadMode>('placeholder_first');
  const [syncMode, setSyncMode] = useState<MirrorSyncMode>('manual');
  const [maxCacheGb, setMaxCacheGb] = useState('20');
  const [pinTargets, setPinTargets] = useState<MirrorPinTarget[]>([]);
  const [newPinAssetId, setNewPinAssetId] = useState('');
  const [newPinBranch, setNewPinBranch] = useState('');
  const [skillSyncTargets, setSkillSyncTargets] = useState<SkillSyncTarget[]>(
    DEFAULT_CLI_TARGETS.slice(0, 4).map((t) => ({
      client: t.key,
      dir: t.dir,
      enabled: t.key === 'antigravity',
    })),
  );

  const onNotifyRef = useRef(onNotify);
  onNotifyRef.current = onNotify;

  const notify = useCallback(
    (kind: 'success' | 'error' | 'info', title: string, detail?: string) => {
      onNotifyRef.current?.(kind, title, detail);
    },
    [],
  );

  const revokeActiveBlobUrl = useCallback(() => {
    if (fileBlobUrlRef.current) {
      URL.revokeObjectURL(fileBlobUrlRef.current);
      fileBlobUrlRef.current = null;
    }
    setFileBlobUrl(null);
    setFileBlobMime('');
    setImageDimensions(null);
    setImageDecodeFailed(false);
  }, []);

  useEffect(() => {
    return () => {
      fileReqSeqRef.current += 1;
      if (fileBlobUrlRef.current) {
        URL.revokeObjectURL(fileBlobUrlRef.current);
        fileBlobUrlRef.current = null;
      }
    };
  }, []);

  useEffect(() => {
    if (subTab !== 'skills' || editorMode !== 'none') {
      fileReqSeqRef.current += 1;
      setFileLoading(false);
      setSvgSourceError(null);
      revokeActiveBlobUrl();
      setLightboxOpen(false);
    }
  }, [subTab, editorMode, revokeActiveBlobUrl]);

  // ---------- Skill Hub Loaders ----------
  const loadSkillUpdates = useCallback(
    async (scope = skillScope) => {
      try {
        const res = await collabApi.listSkillUpdates({ scope: scope || undefined, limit: 10 });
        setSkillUpdates(res);
      } catch {
        // Non-fatal on older servers without /api/v2/skills/updates
      }
    },
    [skillScope],
  );

  const loadSkills = useCallback(async (q = skillQuery, scope = skillScope) => {
    setSkillsLoading(true);
    setSkillsError(null);
    void loadSkillUpdates(scope);
    try {
      const res = await collabApi.listSkills({ q, scope: scope || undefined });
      setSkills(res.skills);
      setSelectedSlug((prev) => {
        if (prev && res.skills.some((s) => s.slug === prev)) return prev;
        return res.skills[0]?.slug ?? null;
      });
    } catch (err) {
      setSkillsError(errMessage(err));
    } finally {
      setSkillsLoading(false);
    }
  }, [skillQuery, skillScope, loadSkillUpdates]);

  const loadSkillDetail = useCallback(async (slug: string) => {
    fileReqSeqRef.current += 1;
    setFileLoading(false);
    revokeActiveBlobUrl();
    setFileError(null);
    setSvgViewMode('preview');
    setSvgSourceLoaded(false);
    setSvgSourceError(null);
    setLightboxOpen(false);
    setIterateOpen(false);
    setRateScore(5);
    setRateOutcome('success');
    setRateFeedback('');
    setRateSuggestedChanges('');
    setDetailLoading(true);
    try {
      const detail = await collabApi.getSkill(slug);
      setSelectedDetail(detail);
      setActiveFilePath('SKILL.md');
      setActiveFileContent(detail.skillMd);
    } catch (err) {
      notify('error', `加载技能 ${slug} 失败`, errMessage(err));
    } finally {
      setDetailLoading(false);
    }
  }, [notify, revokeActiveBlobUrl]);

  useEffect(() => {
    if (subTab === 'skills') {
      void loadSkills();
    }
  }, [subTab]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    if (subTab === 'skills' && selectedSlug && editorMode === 'none') {
      void loadSkillDetail(selectedSlug);
    }
  }, [subTab, selectedSlug, editorMode, loadSkillDetail]);

  const activeFileEntry = useMemo(() => {
    if (!selectedDetail) return null;
    return selectedDetail.files.find((f) => f.relPath === activeFilePath) ?? null;
  }, [selectedDetail, activeFilePath]);

  const isActiveImage = useMemo(
    () =>
      isImageSkillFile({
        relPath: activeFilePath,
        mimeType: activeFileEntry?.mimeType,
      }),
    [activeFilePath, activeFileEntry?.mimeType],
  );

  const isActiveSvg = useMemo(
    () => isSvgSkillFile(activeFilePath, fileBlobMime || activeFileEntry?.mimeType),
    [activeFilePath, fileBlobMime, activeFileEntry?.mimeType],
  );

  const isActiveBinary = useMemo(
    () =>
      isBinarySkillFile({
        relPath: activeFilePath,
        mimeType: activeFileEntry?.mimeType,
        isText: activeFileEntry?.isText,
      }),
    [activeFilePath, activeFileEntry?.mimeType, activeFileEntry?.isText],
  );

  const lightboxImages = useMemo(
    () => (fileBlobUrl ? [fileBlobUrl] : []),
    [fileBlobUrl],
  );

  const handleOpenSkillFile = async (relPath: string) => {
    if (!selectedDetail) return;
    const reqId = ++fileReqSeqRef.current;
    const slug = selectedDetail.skill.slug;
    const entry = selectedDetail.files.find((f) => f.relPath === relPath);

    revokeActiveBlobUrl();
    setLightboxOpen(false);
    setFileError(null);
    setSvgViewMode('preview');
    setSvgSourceLoaded(false);
    setSvgSourceError(null);
    setActiveFilePath(relPath);

    if (relPath === 'SKILL.md') {
      setFileLoading(false);
      setActiveFileContent(selectedDetail.skillMd);
      return;
    }

    const fileMeta = { relPath, mimeType: entry?.mimeType, isText: entry?.isText };

    if (isBinarySkillFile(fileMeta)) {
      setFileLoading(false);
      setActiveFileContent('');
      return;
    }

    if (isImageSkillFile(fileMeta)) {
      setActiveFileContent('');
      setFileLoading(true);
      try {
        const res = await collabApi.readSkillFileBlob(slug, relPath);
        if (reqId !== fileReqSeqRef.current) return;
        const rawResMime = (res.contentType || '').split(';')[0].trim();
        const rawEntryMime = (entry?.mimeType || '').split(';')[0].trim();
        const responseMime =
          rawResMime && rawResMime !== 'application/octet-stream'
            ? rawResMime
            : rawEntryMime && rawEntryMime !== 'application/octet-stream'
              ? rawEntryMime
              : rawResMime;
        const desiredMime = isSvgSkillFile(relPath, responseMime)
          ? 'image/svg+xml'
          : responseMime && responseMime !== 'application/octet-stream'
            ? responseMime
            : res.blob.type || 'image/*';
        const displayBlob =
          res.blob.type && res.blob.type === desiredMime
            ? res.blob
            : desiredMime && desiredMime !== 'image/*'
              ? new Blob([res.blob], { type: desiredMime })
              : res.blob;
        const url = URL.createObjectURL(displayBlob);
        if (reqId !== fileReqSeqRef.current) {
          URL.revokeObjectURL(url);
          return;
        }
        fileBlobUrlRef.current = url;
        setFileBlobUrl(url);
        setFileBlobMime(displayBlob.type || responseMime || entry?.mimeType || '');
      } catch (err) {
        if (reqId !== fileReqSeqRef.current) return;
        setFileError(errMessage(err));
      } finally {
        if (reqId === fileReqSeqRef.current) {
          setFileLoading(false);
        }
      }
      return;
    }

    setFileLoading(true);
    try {
      const res = await collabApi.readSkillFile(slug, relPath);
      if (reqId !== fileReqSeqRef.current) return;
      setActiveFileContent(res.content);
    } catch (err) {
      if (reqId !== fileReqSeqRef.current) return;
      setFileError(errMessage(err));
      setActiveFileContent(`// 无法读取文件：${errMessage(err)}`);
    } finally {
      if (reqId === fileReqSeqRef.current) {
        setFileLoading(false);
      }
    }
  };

  const handleToggleSvgMode = async (mode: 'preview' | 'source') => {
    setSvgViewMode(mode);
    if (mode !== 'source' || svgSourceLoaded || !selectedDetail) return;
    const reqId = fileReqSeqRef.current;
    const slug = selectedDetail.skill.slug;
    const relPath = activeFilePath;
    setFileLoading(true);
    setSvgSourceError(null);
    try {
      const res = await collabApi.readSkillFile(slug, relPath);
      if (reqId !== fileReqSeqRef.current) return;
      setActiveFileContent(res.content);
      setSvgSourceLoaded(true);
    } catch (err) {
      if (reqId !== fileReqSeqRef.current) return;
      setSvgSourceError(errMessage(err));
    } finally {
      if (reqId === fileReqSeqRef.current) {
        setFileLoading(false);
      }
    }
  };

  const handleDownloadActiveFile = async () => {
    if (!selectedDetail) return;
    const slug = selectedDetail.skill.slug;
    const relPath = activeFilePath;
    const filename = getBasename(relPath);

    if (isActiveImage && fileBlobUrl && !fileError) {
      const link = document.createElement('a');
      link.href = fileBlobUrl;
      link.download = filename;
      link.style.display = 'none';
      document.body.appendChild(link);
      link.click();
      link.remove();
      return;
    }

    if (!isActiveImage && !isActiveBinary) {
      if (fileError) return;
      const mime = activeFileEntry?.mimeType || 'text/plain;charset=utf-8';
      triggerBlobDownload(new Blob([activeFileContent], { type: mime }), filename);
      return;
    }

    setFileDownloading(true);
    try {
      const res = await collabApi.readSkillFileBlob(slug, relPath);
      triggerBlobDownload(res.blob, filename);
    } catch (err) {
      notify('error', `下载文件 ${filename} 失败`, errMessage(err));
    } finally {
      setFileDownloading(false);
    }
  };

  const handleStartCreateSkill = () => {
    setEditorMode('create');
    setEditSlug('');
    setEditName('');
    setEditDescription('');
    setEditScope('global');
    setEditChangelog('初始版本');
    setEditSkillMd('---\nname: 新技能\ndescription: 简要描述适用场景\ntags: []\n---\n\n# 技能说明\n\n在此编写工作流程与约束。\n');
  };

  const handleStartEditSkill = () => {
    if (!selectedDetail) return;
    setEditorMode('edit');
    setEditSlug(selectedDetail.skill.slug);
    setEditName(selectedDetail.skill.name);
    setEditDescription(selectedDetail.skill.description);
    setEditScope(selectedDetail.skill.scope);
    setEditChangelog('');
    setEditSkillMd(selectedDetail.skillMd);
  };

  const handleSaveSkill = async (e: React.FormEvent) => {
    e.preventDefault();
    const slug = editSlug.trim().toLowerCase();
    if (!slug) {
      notify('error', '请填写技能 slug（小写字母、数字和连字符）');
      return;
    }
    setSavingSkill(true);
    try {
      const saved = await collabApi.upsertSkill(slug, {
        scope: editScope.trim() || 'global',
        name: editName.trim() || undefined,
        description: editDescription.trim() || undefined,
        changelog: editChangelog.trim() || (editorMode === 'create' ? '创建技能' : '更新 SKILL.md'),
        expectedRevisionNo:
          editorMode === 'edit' && selectedDetail
            ? selectedDetail.skill.currentRevisionNo
            : undefined,
        skillMd: editSkillMd,
      });
      setEditorMode('none');
      setSelectedSlug(saved.skill.slug);
      setSelectedDetail(saved);
      setActiveFilePath('SKILL.md');
      setActiveFileContent(saved.skillMd);
      notify('success', `技能 ${saved.skill.slug} 已保存`, `修订 r${saved.skill.currentRevisionNo}`);
      await loadSkills();
    } catch (err) {
      notify('error', '保存技能失败', errMessage(err));
    } finally {
      setSavingSkill(false);
    }
  };

  const handleDeleteSkill = async (slug: string) => {
    try {
      await collabApi.deleteSkill(slug);
      fileReqSeqRef.current += 1;
      setFileLoading(false);
      setFileError(null);
      setSvgSourceError(null);
      setLightboxOpen(false);
      revokeActiveBlobUrl();
      notify('success', `已软删除技能 ${slug}`);
      setSelectedDetail(null);
      setSelectedSlug(null);
      await loadSkills();
    } catch (err) {
      notify('error', '删除技能失败', errMessage(err));
    }
  };

  const handleSubmitSkillRating = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!selectedDetail || submittingRating) return;
    setSubmittingRating(true);
    try {
      const slug = selectedDetail.skill.slug;
      const res = await collabApi.rateSkill(slug, {
        revisionNo: selectedDetail.skill.currentRevisionNo,
        score: rateScore,
        outcome: rateOutcome,
        raterKind: 'human',
        feedback: rateFeedback.trim() || undefined,
        suggestedChanges: rateSuggestedChanges.trim() || undefined,
      });
      setSelectedDetail((prev) => {
        if (!prev || prev.skill.slug !== slug) return prev;
        return {
          ...prev,
          skill: res.skill ?? prev.skill,
          recentRatings: [res.rating, ...(prev.recentRatings ?? [])].slice(0, 20),
        };
      });
      setRateFeedback('');
      setRateSuggestedChanges('');
      notify('success', '评分已提交', `${slug} · ${res.rating.score} 分`);
      void loadSkills();
    } catch (err) {
      notify('error', '提交评分失败', errMessage(err));
    } finally {
      setSubmittingRating(false);
    }
  };

  const handleToggleIterateDrawer = () => {
    if (!selectedDetail) return;
    if (iterateOpen) {
      setIterateOpen(false);
      return;
    }
    setIterateChangelog('');
    setIterateSkillMd(selectedDetail.skillMd);
    setIterateOpen(true);
  };

  const handleSubmitIterateSkill = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!selectedDetail || submittingIterate) return;
    const changelog = iterateChangelog.trim();
    if (!changelog) {
      notify('error', '请填写本次迭代备注 (changelog)');
      return;
    }
    setSubmittingIterate(true);
    try {
      const slug = selectedDetail.skill.slug;
      const updated = await collabApi.iterateSkill(slug, {
        expectedRevisionNo: selectedDetail.skill.currentRevisionNo,
        changelog,
        skillMdBody: iterateSkillMd,
        sourceNode: 'web-ui',
      });
      if (selectedSlugRef.current === slug) {
        setSelectedDetail(updated);
        if (activeFilePath === 'SKILL.md') {
          setActiveFileContent(updated.skillMd);
        }
        setIterateOpen(false);
        setIterateChangelog('');
      }
      notify(
        'success',
        `技能 ${slug} 已迭代至 r${updated.skill.currentRevisionNo}`,
        changelog,
      );
      await loadSkills();
    } catch (err) {
      notify('error', '提交技能迭代失败', errMessage(err));
    } finally {
      setSubmittingIterate(false);
    }
  };

  // ---------- Lessons Loaders ----------
  const loadLessonsTab = useCallback(async (q = lessonQuery, tier = lessonTierFilter) => {
    setLessonsLoading(true);
    setLessonsError(null);
    try {
      const [lessonRes, candRes, budgetRes] = await Promise.all([
        collabApi.searchLessons({ q, tier }),
        collabApi.listLessonCandidates({ status: 'pending' }),
        collabApi.getSkillBudget(),
      ]);
      setLessons(lessonRes.lessons);
      setCandidates(candRes.candidates);
      setBudget(budgetRes);
    } catch (err) {
      setLessonsError(errMessage(err));
    } finally {
      setLessonsLoading(false);
    }
  }, [lessonQuery, lessonTierFilter]);

  useEffect(() => {
    if (subTab === 'lessons') {
      void loadLessonsTab();
    }
  }, [subTab]); // eslint-disable-line react-hooks/exhaustive-deps

  const handleRecordLesson = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!recTitle.trim() || !recProblem.trim() || !recSolution.trim()) {
      notify('error', '请填写标题、问题描述和解决方案');
      return;
    }
    setRecordingLesson(true);
    try {
      const tags = recTags
        .split(/[,，\s]+/)
        .map((s) => s.trim())
        .filter(Boolean);
      const res = await collabApi.recordLesson({
        title: recTitle.trim(),
        problem: recProblem.trim(),
        solution: recSolution.trim(),
        errorSignature: recErrorSig.trim() || undefined,
        tags: tags.length > 0 ? tags : undefined,
        scope: recScope.trim() || 'global',
        tier: recTier,
      });
      setRecTitle('');
      setRecProblem('');
      setRecSolution('');
      setRecErrorSig('');
      setRecTags('');
      if (res.writtenDirectly) {
        notify('success', '经验已写入 memory 知识库');
      } else {
        notify('info', '已提交至待审核候选队列', 'rule / skill 层级需人工批准后入库');
      }
      await loadLessonsTab();
    } catch (err) {
      notify('error', '记录经验失败', errMessage(err));
    } finally {
      setRecordingLesson(false);
    }
  };

  const handleReviewCandidate = async (
    candidate: SkillLessonCandidate,
    action: 'approve' | 'reject',
    targetTier?: SkillLessonTier,
  ) => {
    setReviewingId(candidate.id);
    try {
      await collabApi.reviewLessonCandidate(candidate.id, {
        action,
        targetTier: action === 'approve' ? targetTier ?? candidate.recommendedTier : undefined,
      });
      notify(
        'success',
        action === 'approve' ? `已批准入库：${candidate.title}` : `已忽略候选：${candidate.title}`,
      );
      await loadLessonsTab();
    } catch (err) {
      notify('error', '审核操作失败', errMessage(err));
    } finally {
      setReviewingId(null);
    }
  };

  // ---------- MCP Live Probe ----------
  const localMcpEndpoint = `${getLocalDesktopApiBaseUrl()}/mcp`;
  const localEdgeMcpJson = useMemo(
    () =>
      JSON.stringify(
        {
          mcpServers: {
            'model-vault-local-edge': {
              url: localMcpEndpoint,
            },
          },
        },
        null,
        2,
      ),
    [localMcpEndpoint],
  );
  const mcpEndpoint = `${getCollabBaseOrigin()}/mcp`;
  const mcpApiAlias = `${getCollabBaseOrigin()}/api/mcp`;
  const tokenDisplay = mcpTokenPreview.trim() || '<YOUR_VAULT_TOKEN>';
  const mcpToolsToShow = mcpLiveTools ?? FROZEN_MCP_TOOLS;

  const mcpConfigs = useMemo(() => {
    const authHeader = `Bearer ${tokenDisplay}`;
    const antigravityJson = JSON.stringify(
      {
        mcpServers: {
          'model-vault': {
            url: mcpEndpoint,
            headers: {
              Authorization: authHeader,
            },
          },
        },
      },
      null,
      2,
    );
    const claudeDesktopJson = JSON.stringify(
      {
        mcpServers: {
          'model-vault': {
            type: 'http',
            url: mcpEndpoint,
            headers: {
              Authorization: authHeader,
              'X-Vault-Token': tokenDisplay,
            },
          },
        },
      },
      null,
      2,
    );
    const claudeCli = `claude mcp add --transport http model-vault "${mcpEndpoint}" --header "Authorization: ${authHeader}"`;
    const cursorJson = JSON.stringify(
      {
        mcpServers: {
          'model-vault': {
            url: mcpEndpoint,
            headers: {
              Authorization: authHeader,
            },
          },
        },
      },
      null,
      2,
    );
    const codexToml = `[mcp_servers.model_vault]\nurl = "${mcpEndpoint}"\nbearer_token_env_var = "MODEL_VAULT_API_TOKEN"`;
    const genericCurl = `curl -sS -X POST "${mcpEndpoint}" \\\n  -H "Content-Type: application/json" \\\n  -H "Accept: application/json, text/event-stream" \\\n  -H "Authorization: ${authHeader}" \\\n  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}'`;
    return {
      antigravityJson,
      claudeDesktopJson,
      claudeCli,
      cursorJson,
      codexToml,
      genericCurl,
    };
  }, [mcpEndpoint, tokenDisplay]);

  const handleProbeMcp = async () => {
    setMcpProbing(true);
    setMcpProbeError(null);
    try {
      const res = await collabApi.listMcpTools();
      setMcpLiveTools(res.tools);
      setMcpSessionId(res.sessionId);
      notify('success', `MCP 连接成功，共发现 ${res.tools.length} 个工具`);
    } catch (err) {
      setMcpProbeError(errMessage(err));
    } finally {
      setMcpProbing(false);
    }
  };

  // ---------- Mirror Loaders ----------
  const applyConfigToForm = (cfg: EdgeMirrorConfig) => {
    const normalizedUploadMode = normalizeMirrorUploadMode(cfg.uploadMode);
    const resolvedRemoteUrl =
      (cfg.remoteUrl ?? '').trim() || (cfg.effectiveRemoteUrl ?? '').trim();
    setMirrorConfig({
      ...cfg,
      syncReferences:
        typeof cfg.syncReferences === 'boolean' ? cfg.syncReferences : true,
      remoteUrl: resolvedRemoteUrl,
      uploadMode: normalizedUploadMode,
    });
    setUploadMode(normalizedUploadMode);
    const resolvedSyncMode: MirrorSyncMode =
      cfg.syncMode ?? (cfg.syncIntervalMins > 0 ? 'scheduled' : 'manual');
    setSyncMode(resolvedSyncMode);
    setMaxCacheGb(String(Math.max(1, Math.round((cfg.maxCacheBytes || 20 * 1024 ** 3) / 1024 ** 3))));
    setPinTargets(parsePinTargets(cfg));
    if (Array.isArray(cfg.skillSyncTargets) && cfg.skillSyncTargets.length > 0) {
      setSkillSyncTargets(cfg.skillSyncTargets);
    }
    setTokenInput('');
    setClearToken(false);
    setCfClientIdInput(cfg.cfAccessClientId ?? '');
    setCfSecretInput('');
    setClearCfSecret(false);
  };

  const loadMirrorTab = useCallback(async (opts?: { forceResetForms?: boolean }) => {
    setMirrorLoading(true);
    setMirrorError(null);
    setMirrorErrorIsCfAccess(false);
    try {
      const [cfgRes, statusRes, phRes] = await Promise.allSettled([
        collabApi.getMirrorConfig(),
        collabApi.getMirrorStatus(),
        collabApi.listPlaceholders(),
      ]);

      const errors: string[] = [];
      let hasCfError = false;
      const recordErr = (reason: unknown) => {
        if (formatCfAccessError(reason)) hasCfError = true;
        errors.push(errMessage(reason));
      };

      if (cfgRes.status === 'fulfilled') {
        if (opts?.forceResetForms || !mirrorConfigDirtyRef.current) {
          applyConfigToForm(cfgRes.value);
          mirrorConfigDirtyRef.current = false;
        }
      } else {
        recordErr(cfgRes.reason);
      }

      let resolvedVaultRoot = '';
      let resolvedWorkspaceRoot = '';
      let envFromStatus = null;
      if (statusRes.status === 'fulfilled') {
        setMirrorStatus(statusRes.value);
        setMirrorStatusChecked(true);
        if (
          statusRes.value.runtimeMode === 'docker' &&
          typeof vaultApi.getHealth === 'function'
        ) {
          void vaultApi
            .getHealth()
            .then((h) => setHealthInfo(h))
            .catch(() => undefined);
        }
        envFromStatus = statusRes.value.localEnv ?? null;
        resolvedVaultRoot = (envFromStatus?.vaultRoot ?? statusRes.value.vaultRoot ?? '').trim();
        resolvedWorkspaceRoot = (
          envFromStatus?.workspaceRoot ??
          statusRes.value.workspaceRoot ??
          ''
        ).trim();
      } else {
        recordErr(statusRes.reason);
      }

      const fallbackSettings =
        !envFromStatus || !resolvedVaultRoot || !resolvedWorkspaceRoot
          ? isTauriRuntime()
            ? await vaultApi.getLocalSettingsDirect().catch(() => null)
            : await vaultApi.getSettings().catch(() => null)
          : null;

      if (fallbackSettings) {
        if (!resolvedVaultRoot) resolvedVaultRoot = (fallbackSettings.vaultRoot ?? '').trim();
        if (!resolvedWorkspaceRoot) {
          resolvedWorkspaceRoot = (fallbackSettings.workspaceRoot ?? '').trim();
        }
      }

      if (opts?.forceResetForms || !localPathsDirtyRef.current) {
        setLocalVaultRootInput(resolvedVaultRoot);
        setLocalWorkspaceRootInput(resolvedWorkspaceRoot);
        setLocalBlenderPathInput(
          (envFromStatus?.blenderPath ?? fallbackSettings?.blenderPath ?? '').trim(),
        );
        setLocalPmxPathInput(
          (envFromStatus?.pmxEditorPath ?? fallbackSettings?.pmxEditorPath ?? '').trim(),
        );
        setLocalMdPathInput((envFromStatus?.mdPath ?? fallbackSettings?.mdPath ?? '').trim());
        setLocalPythonPathInput(
          (envFromStatus?.pythonPath ?? fallbackSettings?.pythonPath ?? '').trim(),
        );
        setLocalAutoSafetyBackup(
          envFromStatus ? envFromStatus.autoSafetyBackup : fallbackSettings?.autoSafetyBackup !== false,
        );
        setLocalAutoGenerateThumbnails(
          envFromStatus
            ? envFromStatus.autoGenerateThumbnails
            : fallbackSettings?.autoGenerateThumbnails !== false,
        );
        localPathsDirtyRef.current = false;
        setLocalPathsDirty(false);
      }

      if (phRes.status === 'fulfilled') {
        setPlaceholders(phRes.value);
      } else {
        recordErr(phRes.reason);
      }

      if (errors.length > 0) {
        setMirrorError(Array.from(new Set(errors)).join('；'));
        setMirrorErrorIsCfAccess(hasCfError);
      }
    } catch (err) {
      setMirrorError(errMessage(err));
      setMirrorErrorIsCfAccess(Boolean(formatCfAccessError(err)));
    } finally {
      setMirrorLoading(false);
    }
  }, []);

  const handleDetectSoftware = async () => {
    if (detectingSoftware) return;
    setDetectingSoftware(true);
    try {
      const detected = await collabApi.detectLocalSoftwarePaths();
      const filled: string[] = [];
      let changed = false;

      if (detected.blenderPath && !localBlenderPathInput.trim()) {
        setLocalBlenderPathInput(detected.blenderPath);
        filled.push('Blender');
        changed = true;
      }
      if (detected.pmxEditorPath && !localPmxPathInput.trim()) {
        setLocalPmxPathInput(detected.pmxEditorPath);
        filled.push('PmxEditor');
        changed = true;
      }
      if (detected.mdPath && !localMdPathInput.trim()) {
        setLocalMdPathInput(detected.mdPath);
        filled.push('Marvelous Designer');
        changed = true;
      }
      if (detected.pythonPath && !localPythonPathInput.trim()) {
        setLocalPythonPathInput(detected.pythonPath);
        filled.push('Python');
        changed = true;
      }

      if (changed) {
        localPathsDirtyRef.current = true;
        setLocalPathsDirty(true);
        notify(
          'success',
          `已自动填入 ${filled.join('、')}`,
          '请点击「保存本机目录与软件设置」生效。',
        );
      } else {
        const foundAny = [
          detected.blenderPath && 'Blender',
          detected.pmxEditorPath && 'PmxEditor',
          detected.mdPath && 'Marvelous Designer',
          detected.pythonPath && 'Python',
        ].filter(Boolean);
        notify(
          'info',
          foundAny.length > 0 ? '探测到的软件均已配置' : '未探测到新软件',
          foundAny.length > 0
            ? `已检测到：${foundAny.join('、')}（未覆盖现有路径）`
            : '请手动输入 Blender / PmxEditor / MD / Python 可执行文件路径。',
        );
      }
    } catch (err) {
      notify('error', '自动探测本机软件失败', errMessage(err));
    } finally {
      setDetectingSoftware(false);
    }
  };

  const handleSaveLocalPaths = async () => {
    const nextVaultRoot = localVaultRootInput.trim();
    const nextWorkspaceRoot = localWorkspaceRootInput.trim();
    if (!nextVaultRoot || !nextWorkspaceRoot) {
      notify('error', '请填写完整的本地镜像缓存目录与本地工作区目录');
      return;
    }
    const patch = {
      vaultRoot: nextVaultRoot,
      workspaceRoot: nextWorkspaceRoot,
      blenderPath: localBlenderPathInput.trim(),
      pmxEditorPath: localPmxPathInput.trim(),
      mdPath: localMdPathInput.trim(),
      pythonPath: localPythonPathInput.trim(),
      autoSafetyBackup: localAutoSafetyBackup,
      autoGenerateThumbnails: localAutoGenerateThumbnails,
    };
    setSavingLocalPaths(true);
    try {
      if (isTauriRuntime()) {
        await vaultApi.updateLocalSettingsDirect(patch);
      } else {
        const current = await vaultApi.getSettings();
        await vaultApi.updateSettings({
          ...current,
          ...patch,
        });
      }
      localPathsDirtyRef.current = false;
      setLocalPathsDirty(false);
      notify(
        'success',
        '本机目录与软件设置已保存',
        '路径与软件配置已持久化到本机，重启桌面端后依然生效。',
      );
      await loadMirrorTab({ forceResetForms: false });
      await onLocalConfigSaved?.();
    } catch (err) {
      notify('error', '保存本机目录与软件设置失败', errMessage(err));
    } finally {
      setSavingLocalPaths(false);
    }
  };

  useEffect(() => {
    if (subTab === 'mirror') {
      void loadMirrorTab();
    }
  }, [subTab]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    const needsStatus =
      subTab === 'tools' || (subTab === 'mcp' && isDockerServerProp === undefined);
    if (!needsStatus || mirrorStatusChecked) return;
    let alive = true;
    void collabApi
      .getMirrorStatus()
      .then((status) => {
        if (alive) setMirrorStatus(status);
      })
      .catch(() => undefined)
      .finally(() => {
        if (alive) setMirrorStatusChecked(true);
      });
    return () => {
      alive = false;
    };
  }, [subTab, mirrorStatusChecked, isDockerServerProp]);

  const handleAddPinTarget = () => {
    const assetId = newPinAssetId.trim();
    if (!assetId) return;
    const branchName = newPinBranch.trim() || undefined;
    const alreadyExists = pinTargets.some(
      (p) => p.assetId === assetId && (p.branchName || '') === (branchName || ''),
    );
    if (!alreadyExists) {
      mirrorConfigDirtyRef.current = true;
      setPinTargets((prev) => {
        if (
          prev.some((p) => p.assetId === assetId && (p.branchName || '') === (branchName || ''))
        ) {
          return prev;
        }
        return [...prev, { assetId, branchName }];
      });
    }
    setNewPinAssetId('');
    setNewPinBranch('');
  };

  const handleSaveDockerNodeName = async (e?: React.FormEvent): Promise<boolean> => {
    e?.preventDefault();
    setSavingMirror(true);
    try {
      const nextNodeName = mirrorConfig.nodeName.trim() || 'vault-node';
      const updated = await collabApi.saveMirrorConfig({ nodeName: nextNodeName });
      mirrorConfigDirtyRef.current = false;
      applyConfigToForm(updated);
      notify('success', '节点名称已保存');
      const status = await collabApi.getMirrorStatus();
      setMirrorStatus(status);
      await onLocalConfigSaved?.();
      return true;
    } catch (err) {
      notify('error', '保存节点名称失败', errMessage(err));
      return false;
    } finally {
      setSavingMirror(false);
    }
  };

  const handleRemoveKnownNode = async (node: KnownMirrorNode) => {
    if (node.isSelf || removingNodeId) return;
    setRemovingNodeId(node.nodeId);
    try {
      await collabApi.removeKnownMirrorNode(node.nodeId);
      notify('success', `已移除节点 ${node.nodeName}`);
      const status = await collabApi.getMirrorStatus();
      setMirrorStatus(status);
    } catch (err) {
      notify('error', `移除节点 ${node.nodeName} 失败`, errMessage(err));
    } finally {
      setRemovingNodeId(null);
    }
  };

  const handleSaveMirrorConfig = async (e?: React.FormEvent): Promise<boolean> => {
    if (mirrorStatus?.runtimeMode === 'docker') {
      return handleSaveDockerNodeName(e);
    }
    e?.preventDefault();
    setSavingMirror(true);
    try {
      const gbNum = Number(maxCacheGb);
      const maxCacheBytes =
        Number.isFinite(gbNum) && gbNum > 0
          ? Math.round(gbNum * 1024 * 1024 * 1024)
          : mirrorConfig.maxCacheBytes;
      const pinnedAssetIds = Array.from(
        new Set(pinTargets.filter((p) => !p.branchName).map((p) => p.assetId)),
      );
      const pinnedBranches = Array.from(
        new Set(
          pinTargets
            .filter((p) => Boolean(p.branchName))
            .map((p) => `${p.assetId}:${p.branchName}`),
        ),
      );
      const intervalMins =
        syncMode === 'scheduled' ? mirrorConfig.syncIntervalMins || 15 : 0;

      const payload: Partial<EdgeMirrorConfig> = {
        nodeId: mirrorConfig.nodeId || undefined,
        nodeName: mirrorConfig.nodeName.trim() || 'vault-node',
        mode: mirrorConfig.mode,
        enabled: mirrorConfig.enabled,
        remoteUrl: mirrorConfig.remoteUrl.trim(),
        ...(tokenInput.trim() ? { remoteToken: tokenInput.trim() } : {}),
        ...(clearToken ? { clearRemoteToken: true } : {}),
        cfAccessClientId: cfClientIdInput.trim(),
        ...(cfSecretInput.trim() ? { cfAccessClientSecret: cfSecretInput.trim() } : {}),
        ...(clearCfSecret ? { clearCfAccessSecret: true } : {}),
        syncIntervalMins: intervalMins,
        maxCacheBytes,
        autoHydrateOnDemand: mirrorConfig.autoHydrateOnDemand,
        syncSkills: mirrorConfig.syncSkills,
        syncThumbnails: mirrorConfig.syncThumbnails,
        syncGlbPreviews: mirrorConfig.syncGlbPreviews,
        syncReferences: mirrorConfig.syncReferences,
        pinnedAssetIds,
        pinnedBranches,
        uploadMode,
        syncMode,
        skillSyncTargets,
        pinnedTargets: pinTargets,
      };
      const updated = await collabApi.saveMirrorConfig(payload);
      mirrorConfigDirtyRef.current = false;
      applyConfigToForm(updated);
      notify('success', '镜像与同步配置已保存');
      const status = await collabApi.getMirrorStatus();
      setMirrorStatus(status);
      await onLocalConfigSaved?.();
      return true;
    } catch (err) {
      notify('error', '保存镜像配置失败', errMessage(err));
      return false;
    } finally {
      setSavingMirror(false);
    }
  };

  const handleRunMirrorSpeedtest = async () => {
    if (speedtestingMirror) return;
    setSpeedtestingMirror(true);
    setMirrorSpeedtestResult(null);
    const trimmedRemote = mirrorConfig.remoteUrl.trim();
    const useEdgeBackend =
      mirrorStatus?.runtimeMode !== 'docker' &&
      (isTauriRuntime() || (Boolean(trimmedRemote) && mirrorConfig.mode !== 'primary'));
    try {
      let res: NasSpeedtestResult;
      if (useEdgeBackend) {
        if (isTauriRuntime()) {
          res = await collabApi.runNasSpeedtest({
            ...(trimmedRemote ? { remoteUrl: trimmedRemote } : {}),
            ...(tokenInput.trim() ? { apiToken: tokenInput.trim() } : {}),
            ...(cfClientIdInput.trim() ? { cfAccessClientId: cfClientIdInput.trim() } : {}),
            ...(cfSecretInput.trim() ? { cfAccessClientSecret: cfSecretInput.trim() } : {}),
          });
        } else {
          try {
            res = await collabApi.runNasSpeedtest({
              remoteUrl: trimmedRemote,
              ...(tokenInput.trim() ? { apiToken: tokenInput.trim() } : {}),
              ...(cfClientIdInput.trim() ? { cfAccessClientId: cfClientIdInput.trim() } : {}),
              ...(cfSecretInput.trim() ? { cfAccessClientSecret: cfSecretInput.trim() } : {}),
            });
          } catch {
            res = await runBrowserDirectSpeedtest({
              baseUrl: trimmedRemote,
              token: tokenInput.trim() || undefined,
              cfAccessClientId: cfClientIdInput.trim() || undefined,
              cfAccessClientSecret: cfSecretInput.trim() || undefined,
            });
          }
        }
      } else {
        res = await runBrowserDirectSpeedtest();
      }
      setMirrorSpeedtestResult(res);
      if (res.ok) {
        notify(
          'success',
          `测速完成：平均延迟 ${res.avgMs.toFixed(1)} ms`,
          res.downloadMbytesPerSec != null && res.uploadMbytesPerSec != null
            ? `下载 ${res.downloadMbytesPerSec.toFixed(2)} MB/s · 上传 ${res.uploadMbytesPerSec.toFixed(2)} MB/s`
            : res.note || undefined,
        );
      } else {
        notify('error', '测速失败', res.error || undefined);
      }
    } catch (err) {
      const msg = errMessage(err);
      setMirrorSpeedtestResult({
        ok: false,
        targetUrl: trimmedRemote || getCollabBaseOrigin(),
        minMs: 0,
        avgMs: 0,
        maxMs: 0,
        jitterMs: 0,
        samplesMs: [],
        networkTier: 'remote_slow',
        recommendedUploadMode: 'placeholder_first',
        error: msg,
      });
      notify('error', '测速失败', msg);
    } finally {
      setSpeedtestingMirror(false);
    }
  };

  const handleApplySpeedtestRecommendation = (mode: MirrorUploadMode) => {
    setUploadMode(mode);
    mirrorConfigDirtyRef.current = true;
    notify(
      'success',
      '已采纳推荐同步模式',
      mode === 'direct'
        ? '已切换为「直接同步」，请点击「保存镜像配置」生效'
        : '已切换为「先在 NAS 建占位快照再后台同步」，请点击「保存镜像配置」生效',
    );
  };

  const handleTriggerSync = async (kind: 'both' | 'skills') => {
    setSyncingMirror(true);
    try {
      if (mirrorConfigDirtyRef.current) {
        const savedOk = await handleSaveMirrorConfig();
        if (!savedOk) return;
      }
      const res = await collabApi.triggerMirrorSync(
        kind === 'skills'
          ? { direction: 'both', includeSkills: true, hydratePinned: false }
          : { direction: 'both', includeSkills: mirrorConfig.syncSkills, hydratePinned: true },
      );
      const materializedNote =
        res.materializedSkills && res.materializedSkills > 0
          ? ` · 已落盘 ${res.materializedSkills} 个技能到本机 AI 目录`
          : '';
      const baseDetail =
        res.message ||
        `拉取提交 ${res.pulledCommits ?? 0} · 推送提交 ${res.pushedCommits ?? 0} · 技能 ↑${res.pushedSkills ?? 0}/↓${res.pulledSkills ?? 0}`;
      notify(
        'success',
        kind === 'skills' ? '技能同步已完成' : '双向同步已完成',
        `${baseDetail}${materializedNote}`,
      );
      if (kind !== 'skills') {
        onLibraryDataChanged?.();
      }
      await loadMirrorTab();
    } catch (err) {
      notify('error', '触发同步失败', errMessage(err));
    } finally {
      setSyncingMirror(false);
    }
  };

  const handleEvictCache = async (dryRun: boolean) => {
    setEvictingMirror(true);
    try {
      const res = await collabApi.evictMirrorCache({ dryRun });
      setLastEvictResult(res);
      notify(
        dryRun ? 'info' : 'success',
        dryRun ? '缓存清理预览完成' : '未固定缓存已释放',
        `对象 ${res.evictedBlobs} · 分块 ${res.evictedChunks} · 释放 ${formatBytes(res.freedBytes)}`,
      );
      if (!dryRun) {
        onLibraryDataChanged?.();
        await loadMirrorTab();
      }
    } catch (err) {
      notify('error', '释放缓存失败', errMessage(err));
    } finally {
      setEvictingMirror(false);
    }
  };

  const handleCancelPlaceholder = async (commitId: string) => {
    setCancelingCommitId(commitId);
    try {
      await collabApi.cancelPlaceholder(commitId);
      notify('success', '已取消占位提交');
      onLibraryDataChanged?.();
      const [ph, status] = await Promise.all([
        collabApi.listPlaceholders(),
        collabApi.getMirrorStatus(),
      ]);
      setPlaceholders(ph);
      setMirrorStatus(status);
    } catch (err) {
      notify('error', '取消占位失败', errMessage(err));
    } finally {
      setCancelingCommitId(null);
    }
  };

  const cliCommand = useMemo(() => {
    const dirArg =
      cliTarget === 'custom' && customCliDir.trim()
        ? ` --dir "${customCliDir.trim()}"`
        : '';
    const slugArg = selectedDetail ? ` --slug ${selectedDetail.skill.slug}` : '';
    return `python mvault.py skills pull --target ${cliTarget}${dirArg}${slugArg}`;
  }, [cliTarget, customCliDir, selectedDetail]);

  const budgetPercent = budget
    ? Math.min(100, Math.round((budget.totalEstimatedTokens / Math.max(1, budget.aggregateTokenLimit)) * 100))
    : 0;
  const cachePercent =
    mirrorStatus && mirrorStatus.maxCacheBytes > 0
      ? Math.min(100, Math.round((mirrorStatus.cacheBytes / mirrorStatus.maxCacheBytes) * 100))
      : 0;
  const isDockerServer = isDockerServerProp ?? mirrorStatus?.runtimeMode === 'docker';
  const dockerOrigin = getCollabBaseOrigin();
  const dockerPlatformLabel = healthInfo
    ? [
        healthInfo.version ? `v${healthInfo.version}` : null,
        [healthInfo.platform || 'Linux', healthInfo.arch ? healthInfo.arch.toUpperCase() : 'ARM64']
          .filter(Boolean)
          .join(' '),
      ]
        .filter(Boolean)
        .join(' · ')
    : 'Docker ARM64 / Linux';
  const dockerNodeName =
    mirrorStatus?.nodeName || mirrorConfig.nodeName || 'vault-node';
  const dockerVaultRoot =
    mirrorStatus?.vaultRoot || localVaultRootInput || '/data/vault';
  const dockerWorkspaceRoot =
    mirrorStatus?.workspaceRoot || localWorkspaceRootInput || '/data/models';
  const dockerRoleLabel =
    (mirrorStatus?.mode || mirrorConfig.mode) === 'primary'
      ? '主服务端 · primary'
      : `主服务端 · ${mirrorStatus?.mode || mirrorConfig.mode || 'primary'}`;
  const dockerNodes: KnownMirrorNode[] =
    mirrorStatus?.knownNodes && mirrorStatus.knownNodes.length > 0
      ? mirrorStatus.knownNodes
      : [
          {
            nodeId: mirrorStatus?.nodeId || mirrorConfig.nodeId || 'self',
            nodeName: dockerNodeName,
            mode: mirrorStatus?.mode || mirrorConfig.mode || 'primary',
            platform: healthInfo?.platform || 'linux',
            arch: healthInfo?.arch || undefined,
            version: healthInfo?.version || undefined,
            lastSeenAt: mirrorStatus?.lastSyncAt || '',
            lastSyncAt: mirrorStatus?.lastSyncAt ?? null,
            lastAction: null,
            cacheBytes: mirrorStatus?.cacheBytes ?? null,
            pendingPlaceholders: mirrorStatus?.pendingPlaceholders ?? placeholders.length,
            online: true,
            isSelf: true,
          },
        ];

  return (
    <div
      data-testid="skills-collab-view"
      className="flex-1 min-h-0 flex flex-col bg-[#0F1115] text-[#ECEEF2] overflow-hidden"
    >
      {/* Sub-navigation bar */}
      <div className="shrink-0 px-5 py-3 border-b border-[#222834] bg-[#14171D] flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-2.5 min-w-0">
          <div className="w-8 h-8 rounded-lg bg-[#1D2840] border border-[#3B82F6]/35 flex items-center justify-center shrink-0">
            <Sparkles className="w-4 h-4 text-[#6EA8FF]" />
          </div>
          <div className="min-w-0">
            <h1 className="text-[14.5px] font-semibold tracking-tight text-[#F3F6FB]">
              技能与协作中心
            </h1>
            <p className="text-[11px] text-[#7E8799]">
              NAS SQL 技能库 · Auto-Skill 经验沉淀 · URL MCP 接入 · 多地边缘镜像
            </p>
          </div>
        </div>

        <div
          role="tablist"
          aria-label="技能与协作子视图"
          className="flex flex-wrap items-center gap-1 max-w-full bg-[#0F1115] p-1 rounded-lg border border-[#242B38]"
        >
          {(
            [
              { key: 'skills', label: '技能库', icon: BookOpen },
              { key: 'lessons', label: '经验库', icon: Sparkles },
              { key: 'mcp', label: 'URL MCP 接入', icon: Link2 },
              { key: 'mirror', label: '多地镜像与定时同步', icon: CloudCog },
              { key: 'tools', label: '工具与插件对齐', icon: Wrench },
            ] as const
          ).map(({ key, label, icon: Icon }) => {
            const active = subTab === key;
            return (
              <button
                key={key}
                type="button"
                role="tab"
                data-testid={`collab-tab-${key}`}
                aria-selected={active}
                onClick={() => setSubTab(key)}
                className={`px-3 py-1.5 rounded-md text-[12px] font-medium flex items-center gap-1.5 whitespace-nowrap shrink-0 transition cursor-pointer ${
                  active
                    ? 'bg-[#253046] text-[#9CC0FF] shadow-[inset_0_0_0_1px_rgba(79,140,255,0.4)]'
                    : 'text-[#8F98A8] hover:text-white hover:bg-[#191D26]'
                }`}
              >
                <Icon className="w-3.5 h-3.5 shrink-0" />
                <span>{label}</span>
                {key === 'lessons' && candidates.length > 0 && (
                  <span className="px-1.5 py-0.2 rounded-full bg-amber-500/25 text-amber-200 text-[10px] font-mono-num">
                    {candidates.length}
                  </span>
                )}
                {key === 'mirror' && placeholders.length > 0 && (
                  <span className="px-1.5 py-0.2 rounded-full bg-sky-500/25 text-sky-200 text-[10px] font-mono-num">
                    {placeholders.length}
                  </span>
                )}
              </button>
            );
          })}
        </div>
      </div>

      {/* Main Content */}
      <div className="flex-1 min-h-0 overflow-hidden flex flex-col">
        {/* ==================== SUBTAB 1: SKILLS HUB ==================== */}
        {subTab === 'skills' && (
          <div className="flex-1 min-h-0 flex flex-col overflow-hidden">
            {skillUpdates &&
              (skillUpdates.updates.length > 0 || skillUpdates.lowScoreSkills.length > 0) && (
                <div
                  data-testid="skills-recent-updates"
                  className="shrink-0 px-4 py-2 border-b border-[#222834] bg-[#11151D] space-y-2"
                >
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex flex-wrap items-center gap-2 min-w-0">
                      <button
                        type="button"
                        onClick={() => setUpdatesExpanded((v) => !v)}
                        className="inline-flex items-center gap-1.5 text-[11.5px] font-semibold text-[#DCE6F8] hover:text-white cursor-pointer shrink-0"
                      >
                        {updatesExpanded ? (
                          <ChevronDown className="w-3.5 h-3.5 text-[#7FA6E8]" />
                        ) : (
                          <ChevronRight className="w-3.5 h-3.5 text-[#7FA6E8]" />
                        )}
                        <span>近期技能更新 ({skillUpdates.updates.length})</span>
                      </button>

                      {skillUpdates.lowScoreSkills.length > 0 && (
                        <span
                          data-testid="skills-low-score-badge"
                          className="px-2 py-0.5 rounded-full bg-amber-500/15 border border-amber-400/40 text-[10.5px] font-medium text-amber-200 shrink-0"
                        >
                          待迭代 ({skillUpdates.lowScoreSkills.length})
                        </span>
                      )}

                      <div className="flex flex-wrap items-center gap-1">
                        {skillUpdates.lowScoreSkills.map((item) => (
                          <button
                            key={item.slug}
                            type="button"
                            data-testid={`low-score-chip-${item.slug}`}
                            onClick={() => {
                              setEditorMode('none');
                              setSelectedSlug(item.slug);
                            }}
                            className="h-5 px-2 rounded-full bg-amber-500/10 hover:bg-amber-500/20 border border-amber-400/35 text-[10px] font-mono-num text-amber-100 inline-flex items-center gap-1 cursor-pointer transition"
                          >
                            <span>{item.slug}</span>
                            {item.ratingCount > 0 && (
                              <span className="inline-flex items-center gap-0.5 text-amber-300">
                                <Star className="w-2.5 h-2.5 fill-amber-300" />
                                {item.avgScore.toFixed(1)}
                              </span>
                            )}
                          </button>
                        ))}
                      </div>
                    </div>

                    {updatesExpanded && skillUpdates.updates.length > 5 && (
                      <button
                        type="button"
                        onClick={() => setUpdatesShowAll((v) => !v)}
                        className="text-[11px] text-[#8FB7FF] hover:text-white cursor-pointer shrink-0"
                      >
                        {updatesShowAll ? '收起' : `查看全部 (${skillUpdates.updates.length})`}
                      </button>
                    )}
                  </div>

                  {updatesExpanded && skillUpdates.updates.length > 0 && (
                    <div className="flex flex-col gap-1 max-h-[140px] overflow-y-auto">
                      {(updatesShowAll
                        ? skillUpdates.updates
                        : skillUpdates.updates.slice(0, 5)
                      ).map((u) => (
                        <button
                          key={`${u.slug}-r${u.revisionNo}`}
                          type="button"
                          data-testid={`skill-update-row-${u.slug}`}
                          onClick={() => {
                            setEditorMode('none');
                            setSelectedSlug(u.slug);
                          }}
                          className="w-full text-left px-2.5 py-1 rounded-lg bg-[#0D1118] hover:bg-[#172030] border border-[#1E2636] flex flex-wrap items-center justify-between gap-2 text-[11px] cursor-pointer transition"
                        >
                          <div className="flex flex-wrap items-center gap-2 min-w-0">
                            <span className="font-mono-num font-semibold text-[#A9C9FF] shrink-0">
                              {u.slug}
                            </span>
                            <span className="px-1.5 py-0.2 rounded bg-[#182234] border border-[#2D3D5A] font-mono-num text-[10px] text-[#CFE0FF] shrink-0">
                              {u.previousRevisionNo != null
                                ? `r${u.previousRevisionNo}→r${u.revisionNo}`
                                : `r${u.revisionNo}`}
                            </span>
                            {u.changedFilesSummary && (
                              <span className="text-[#8FA0BE] truncate max-w-[280px]">
                                {u.changedFilesSummary}
                              </span>
                            )}
                            {u.changelog && (
                              <span className="text-[#CBD5E8] truncate max-w-[300px]">
                                {u.changelog}
                              </span>
                            )}
                            {u.needsIteration && (
                              <span className="px-1.5 py-0.2 rounded bg-amber-500/15 border border-amber-400/35 text-[9.5px] font-medium text-amber-200 shrink-0">
                                待迭代
                              </span>
                            )}
                          </div>
                          <div className="flex items-center gap-2 shrink-0 text-[10px] font-mono-num text-[#7E8AA0]">
                            {u.ratingCount > 0 && (
                              <span className="inline-flex items-center gap-0.5 text-amber-200">
                                <Star className="w-2.5 h-2.5 fill-amber-300 text-amber-300" />
                                {u.avgScore.toFixed(1)}
                              </span>
                            )}
                            <span>{formatRelativeTime(u.updatedAt)}</span>
                          </div>
                        </button>
                      ))}
                    </div>
                  )}
                </div>
              )}

            <div className="flex-1 min-h-0 grid grid-cols-1 lg:grid-cols-[340px_minmax(0,1fr)] overflow-hidden">
            {/* Left List */}
            <div className="min-w-0 border-r border-[#222834] flex flex-col min-h-0 bg-[#12151B]">
              <div className="p-3 border-b border-[#202632] space-y-2">
                <form
                  onSubmit={(e) => {
                    e.preventDefault();
                    void loadSkills(skillQuery, skillScope);
                  }}
                  className="flex items-center gap-1.5"
                >
                  <div className="relative flex-1">
                    <Search className="w-3.5 h-3.5 text-[#727B8E] absolute left-2.5 top-1/2 -translate-y-1/2" />
                    <input
                      type="text"
                      value={skillQuery}
                      onChange={(e) => setSkillQuery(e.target.value)}
                      placeholder="FTS5 / 中文搜索技能…"
                      aria-label="搜索技能"
                      className="w-full h-8 pl-8 pr-2 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white placeholder:text-[#667085] focus:outline-none focus:border-[#4F8CFF]"
                    />
                  </div>
                  <button
                    type="submit"
                    className="h-8 px-2.5 rounded-lg bg-[#1F293B] hover:bg-[#28354C] border border-[#32425E] text-[11.5px] font-medium text-[#CFE0FF] cursor-pointer"
                  >
                    搜索
                  </button>
                </form>

                <div className="flex items-center gap-1.5">
                  <select
                    value={skillScope}
                    aria-label="作用域筛选"
                    onChange={(e) => {
                      const next = e.target.value;
                      setSkillScope(next);
                      void loadSkills(skillQuery, next);
                    }}
                    className="flex-1 h-7 px-2 rounded-lg bg-[#0E1116] border border-[#262D3B] text-[11.5px] text-[#CBD5E8] focus:outline-none focus:border-[#4F8CFF]"
                  >
                    <option value="">全部作用域</option>
                    <option value="global">global（全局）</option>
                    <option value="blender-workspace">blender-workspace</option>
                    <option value="project">project</option>
                  </select>
                  <button
                    type="button"
                    onClick={() => void loadSkills(skillQuery, skillScope)}
                    title="刷新技能列表"
                    className="h-7 w-7 rounded-lg bg-[#171C26] hover:bg-[#222938] border border-[#2A3346] flex items-center justify-center text-[#9BA5B8] hover:text-white cursor-pointer"
                  >
                    <RefreshCw className={`w-3.5 h-3.5 ${skillsLoading ? 'animate-spin' : ''}`} />
                  </button>
                  <button
                    type="button"
                    onClick={handleStartCreateSkill}
                    className="h-7 px-2.5 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] text-[11.5px] font-semibold text-white inline-flex items-center gap-1 cursor-pointer"
                  >
                    <Plus className="w-3.5 h-3.5" />
                    <span>新建</span>
                  </button>
                </div>
              </div>

              <div className="flex-1 overflow-y-auto p-2.5 space-y-1.5">
                {skillsError && (
                  <div className="p-2.5 rounded-lg bg-rose-500/12 border border-rose-400/35 text-[11.5px] text-rose-200">
                    {skillsError}
                  </div>
                )}
                {skillsLoading && skills.length === 0 ? (
                  <div className="py-10 flex flex-col items-center gap-2 text-[#7D869A] text-[12px]">
                    <Loader2 className="w-4 h-4 animate-spin text-[#5E9BFF]" />
                    <span>正在加载技能库…</span>
                  </div>
                ) : skills.length === 0 ? (
                  <div className="py-10 text-center text-[12px] text-[#788296]">
                    暂无匹配的技能，点击「新建」或通过 CLI 推送。
                  </div>
                ) : (
                  skills.map((skill) => {
                    const active = selectedSlug === skill.slug && editorMode === 'none';
                    return (
                      <button
                        key={skill.slug}
                        type="button"
                        onClick={() => {
                          setEditorMode('none');
                          setSelectedSlug(skill.slug);
                        }}
                        className={`w-full text-left p-2.5 rounded-xl border transition cursor-pointer ${
                          active
                            ? 'bg-[#1B2436] border-[#4F8CFF]/60'
                            : 'bg-[#101319] border-[#212734] hover:border-[#323C52] hover:bg-[#151A23]'
                        }`}
                      >
                        <div className="flex items-start justify-between gap-2">
                          <div className="min-w-0">
                            <div className="text-[12.5px] font-semibold text-[#F0F4FA] truncate">
                              {skill.name || skill.slug}
                            </div>
                            <div className="text-[10.5px] font-mono-num text-[#7E8AA0] truncate">
                              {skill.slug}
                            </div>
                          </div>
                          <span className="flex items-center gap-1 shrink-0">
                            {skill.needsIteration && (
                              <span className="px-1.5 py-0.2 rounded bg-amber-500/15 border border-amber-400/35 text-[9.5px] font-medium text-amber-200">
                                待迭代
                              </span>
                            )}
                            {(skill.ratingCount ?? 0) > 0 && (
                              <span className="px-1.5 py-0.2 rounded bg-[#182234] border border-[#2D3D5A] text-[9.5px] font-mono-num text-amber-200 inline-flex items-center gap-0.5">
                                <Star className="w-2.5 h-2.5 fill-amber-300 text-amber-300" />
                                {(skill.avgScore ?? 0).toFixed(1)} ({skill.ratingCount})
                              </span>
                            )}
                            <span className="px-1.5 py-0.2 rounded bg-[#182234] border border-[#2D3D5A] text-[10px] font-mono-num text-[#9AC0FF]">
                              r{skill.currentRevisionNo}
                            </span>
                          </span>
                        </div>
                        {skill.description && (
                          <p className="text-[11px] text-[#9BA6BC] mt-1 line-clamp-2 leading-snug">
                            {skill.description}
                          </p>
                        )}
                        <div className="mt-1.5 flex items-center justify-between gap-1 text-[10px] font-mono-num text-[#747F94]">
                          <span>
                            {skill.scope} · {skill.fileCount} 文件 · {formatBytes(skill.totalBytes)}
                          </span>
                          <span className="flex items-center gap-1">
                            {matchTypeBadge(skill.matchType)}
                            <span>{formatRelativeTime(skill.updatedAt)}</span>
                          </span>
                        </div>
                      </button>
                    );
                  })
                )}
              </div>
            </div>

            {/* Right Detail / Editor Pane */}
            <div className="min-w-0 min-h-0 overflow-y-auto p-5 space-y-4">
              {editorMode !== 'none' ? (
                <form
                  onSubmit={(e) => void handleSaveSkill(e)}
                  className="max-w-4xl space-y-3 rounded-xl bg-[#14171D] border border-[#262E3E] p-4"
                >
                  <div className="flex items-center justify-between">
                    <h2 className="text-[14px] font-semibold text-white">
                      {editorMode === 'create' ? '新建技能' : `编辑技能：${editSlug}`}
                    </h2>
                    <button
                      type="button"
                      onClick={() => setEditorMode('none')}
                      className="p-1 rounded hover:bg-[#232A38] text-[#8E98AD] hover:text-white cursor-pointer"
                    >
                      <X className="w-4 h-4" />
                    </button>
                  </div>

                  <div className="grid grid-cols-1 md:grid-cols-3 gap-2.5">
                    <label className="space-y-1 text-[11px] text-[#9BA6BC]">
                      <span>Slug 标识</span>
                      <input
                        type="text"
                        value={editSlug}
                        disabled={editorMode === 'edit'}
                        onChange={(e) => setEditSlug(e.target.value)}
                        placeholder="e.g. blender-hair-qa"
                        className="w-full h-8 px-2.5 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white disabled:opacity-60 font-mono-num"
                      />
                    </label>
                    <label className="space-y-1 text-[11px] text-[#9BA6BC]">
                      <span>显示名称</span>
                      <input
                        type="text"
                        value={editName}
                        onChange={(e) => setEditName(e.target.value)}
                        placeholder="技能标题"
                        className="w-full h-8 px-2.5 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white"
                      />
                    </label>
                    <label className="space-y-1 text-[11px] text-[#9BA6BC]">
                      <span>作用域 Scope</span>
                      <input
                        type="text"
                        value={editScope}
                        onChange={(e) => setEditScope(e.target.value)}
                        placeholder="global / blender-workspace"
                        className="w-full h-8 px-2.5 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white font-mono-num"
                      />
                    </label>
                  </div>

                  <div className="grid grid-cols-1 md:grid-cols-2 gap-2.5">
                    <label className="space-y-1 text-[11px] text-[#9BA6BC]">
                      <span>描述</span>
                      <input
                        type="text"
                        value={editDescription}
                        onChange={(e) => setEditDescription(e.target.value)}
                        placeholder="一句话描述触发条件与用途"
                        className="w-full h-8 px-2.5 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white"
                      />
                    </label>
                    <label className="space-y-1 text-[11px] text-[#9BA6BC]">
                      <span>修订备注 Changelog</span>
                      <input
                        type="text"
                        value={editChangelog}
                        onChange={(e) => setEditChangelog(e.target.value)}
                        placeholder="本次变更说明"
                        className="w-full h-8 px-2.5 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white"
                      />
                    </label>
                  </div>

                  <label className="block space-y-1 text-[11px] text-[#9BA6BC]">
                    <span>SKILL.md 正文</span>
                    <textarea
                      value={editSkillMd}
                      onChange={(e) => setEditSkillMd(e.target.value)}
                      rows={16}
                      className="w-full p-3 rounded-lg bg-[#0D1015] border border-[#283040] text-[12px] font-mono-num text-[#E2E8F4] leading-relaxed focus:outline-none focus:border-[#4F8CFF]"
                    />
                  </label>

                  <div className="flex justify-end gap-2">
                    <button
                      type="button"
                      onClick={() => setEditorMode('none')}
                      className="h-8 px-3 rounded-lg bg-[#1A202D] text-[12px] text-[#B4BECE] hover:text-white cursor-pointer"
                    >
                      取消
                    </button>
                    <button
                      type="submit"
                      disabled={savingSkill}
                      className="h-8 px-4 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-50 text-[12px] font-semibold text-white inline-flex items-center gap-1.5 cursor-pointer"
                    >
                      {savingSkill ? (
                        <Loader2 className="w-3.5 h-3.5 animate-spin" />
                      ) : (
                        <Save className="w-3.5 h-3.5" />
                      )}
                      <span>保存修订</span>
                    </button>
                  </div>
                </form>
              ) : detailLoading ? (
                <div className="py-16 flex flex-col items-center gap-2 text-[#7D869A] text-[12px]">
                  <Loader2 className="w-5 h-5 animate-spin text-[#5E9BFF]" />
                  <span>正在加载技能详情…</span>
                </div>
              ) : !selectedDetail ? (
                <div className="py-16 text-center text-[12.5px] text-[#788296]">
                  从左侧选择一个技能查看 SKILL.md、文件树、修订历史与 CLI 同步命令。
                </div>
              ) : (
                <div className="space-y-4 max-w-5xl">
                  {/* Skill Header */}
                  <div className="rounded-xl bg-[#14171D] border border-[#242B38] p-4 flex flex-wrap items-start justify-between gap-3">
                    <div className="space-y-1 min-w-0">
                      <div className="flex items-center gap-2 flex-wrap">
                        <h2 className="text-[16px] font-semibold text-white">
                          {selectedDetail.skill.name || selectedDetail.skill.slug}
                        </h2>
                        <span className="px-2 py-0.5 rounded bg-[#182234] border border-[#2D3D5A] text-[10.5px] font-mono-num text-[#9AC0FF]">
                          r{selectedDetail.skill.currentRevisionNo}
                        </span>
                        <span className="px-2 py-0.5 rounded bg-[#181E28] border border-[#2B3344] text-[10.5px] font-mono-num text-[#B5C1D6]">
                          {selectedDetail.skill.scope}
                        </span>
                      </div>
                      <div className="text-[11px] font-mono-num text-[#7E899E]">
                        {selectedDetail.skill.slug} · {shortHash(selectedDetail.skill.contentHash, 10)} ·{' '}
                        {selectedDetail.skill.fileCount} 文件 · {formatBytes(selectedDetail.skill.totalBytes)}
                      </div>
                      {selectedDetail.skill.description && (
                        <p className="text-[12px] text-[#C5CEE0] pt-0.5">
                          {selectedDetail.skill.description}
                        </p>
                      )}
                      {selectedDetail.skill.tags.length > 0 && (
                        <div className="flex flex-wrap gap-1 pt-1">
                          {selectedDetail.skill.tags.map((tag) => (
                            <span
                              key={tag}
                              className="px-1.5 py-0.5 rounded bg-violet-500/12 border border-violet-400/30 text-violet-200 text-[10px]"
                            >
                              #{tag}
                            </span>
                          ))}
                        </div>
                      )}
                    </div>

                    <div className="flex flex-wrap items-center gap-1.5 shrink-0">
                      <button
                        type="button"
                        data-testid="skill-iterate-toggle-btn"
                        onClick={handleToggleIterateDrawer}
                        className={`h-8 px-3 rounded-lg border text-[12px] font-medium cursor-pointer ${
                          iterateOpen
                            ? 'bg-[#24437A] border-[#4F8CFF]/70 text-white'
                            : 'bg-[#1A2942] hover:bg-[#23375A] border-[#355A8E] text-[#CFE0FF]'
                        }`}
                      >
                        迭代修订 SKILL.md
                      </button>
                      <button
                        type="button"
                        onClick={handleStartEditSkill}
                        className="h-8 px-3 rounded-lg bg-[#1C2536] hover:bg-[#253149] border border-[#30415E] text-[12px] font-medium text-[#D0E0FF] cursor-pointer"
                      >
                        编辑 SKILL.md
                      </button>
                      <button
                        type="button"
                        onClick={() => void handleDeleteSkill(selectedDetail.skill.slug)}
                        className="h-8 px-2.5 rounded-lg bg-rose-500/12 hover:bg-rose-500/22 border border-rose-400/35 text-[12px] text-rose-200 inline-flex items-center gap-1 cursor-pointer"
                      >
                        <Trash2 className="w-3.5 h-3.5" />
                        <span>删除</span>
                      </button>
                    </div>
                  </div>

                  {/* Quick Iterate Drawer */}
                  {iterateOpen && (
                    <form
                      data-testid="skill-iterate-drawer"
                      onSubmit={(e) => void handleSubmitIterateSkill(e)}
                      className="rounded-xl bg-[#101826] border border-[#355A8E] p-3.5 space-y-2.5"
                    >
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div className="text-[12.5px] font-semibold text-white">
                          快速迭代修订（r{selectedDetail.skill.currentRevisionNo} → 新修订）
                        </div>
                        <span className="text-[10.5px] text-[#9EB7E5]">
                          仅更新 SKILL.md，其余伴随文件完整保留
                        </span>
                      </div>
                      <input
                        type="text"
                        autoComplete="off"
                        data-testid="skill-iterate-changelog-input"
                        value={iterateChangelog}
                        onChange={(e) => setIterateChangelog(e.target.value)}
                        placeholder="填写迭代备注（必填，例如：补充 Blender 5.x API 兼容说明）"
                        className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#2A3447] text-[12px] text-white"
                      />
                      <textarea
                        data-testid="skill-iterate-md-input"
                        value={iterateSkillMd}
                        onChange={(e) => setIterateSkillMd(e.target.value)}
                        rows={10}
                        className="w-full p-2.5 rounded-lg bg-[#0B0E13] border border-[#2A3447] text-[12px] font-mono-num text-[#E2E8F4] leading-relaxed focus:outline-none focus:border-[#4F8CFF]"
                      />
                      <div className="flex items-center justify-end gap-2">
                        <button
                          type="button"
                          onClick={() => setIterateOpen(false)}
                          className="h-8 px-3 rounded-lg bg-[#1A202D] text-[12px] text-[#B4BECE] hover:text-white cursor-pointer"
                        >
                          取消
                        </button>
                        <button
                          type="submit"
                          data-testid="skill-iterate-submit-btn"
                          disabled={submittingIterate || !iterateChangelog.trim()}
                          className="h-8 px-3.5 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-50 text-[12px] font-semibold text-white inline-flex items-center gap-1.5 cursor-pointer"
                        >
                          {submittingIterate ? (
                            <Loader2 className="w-3.5 h-3.5 animate-spin" />
                          ) : (
                            <Save className="w-3.5 h-3.5" />
                          )}
                          <span>发布新修订</span>
                        </button>
                      </div>
                    </form>
                  )}

                  {/* CLI Multi-Client Pull Command */}
                  <div className="rounded-xl bg-[#14171D] border border-[#242B38] p-3 space-y-2">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <span className="text-[11.5px] font-semibold text-[#C8D4EA] flex items-center gap-1.5">
                        <FolderOpen className="w-3.5 h-3.5 text-[#5E9BFF]" />
                        <span>多客户端 CLI 同步命令</span>
                      </span>
                      <div className="flex flex-wrap items-center gap-1">
                        {DEFAULT_CLI_TARGETS.map((t) => (
                          <button
                            key={t.key}
                            type="button"
                            onClick={() => setCliTarget(t.key)}
                            className={`px-2 py-0.5 rounded text-[10.5px] border transition cursor-pointer ${
                              cliTarget === t.key
                                ? 'bg-[#253046] border-[#4F8CFF]/50 text-[#9CC0FF]'
                                : 'bg-[#0F1218] border-[#262E3D] text-[#8F99AD] hover:text-white'
                            }`}
                          >
                            {t.label}
                          </button>
                        ))}
                      </div>
                    </div>
                    {cliTarget === 'custom' && (
                      <input
                        type="text"
                        value={customCliDir}
                        onChange={(e) => setCustomCliDir(e.target.value)}
                        placeholder="输入自定义目标目录"
                        className="w-full h-7 px-2.5 rounded-lg bg-[#0E1116] border border-[#283040] text-[11px] font-mono-num text-[#DCE3F0]"
                      />
                    )}
                    <div className="flex items-center gap-2 bg-[#0D1015] border border-[#222938] rounded-lg px-3 py-2">
                      <code className="flex-1 min-w-0 text-[11.5px] font-mono-num text-[#9FD0FF] truncate">
                        {cliCommand}
                      </code>
                      <CopyButton text={cliCommand} label="复制命令" />
                    </div>
                  </div>

                  {/* File Tree + Content Viewer */}
                  <div className="grid grid-cols-1 xl:grid-cols-[240px_minmax(0,1fr)] gap-3">
                    <div className="min-w-0 rounded-xl bg-[#14171D] border border-[#242B38] p-2.5 space-y-1">
                      <div className="px-1.5 py-1 text-[10.5px] font-semibold uppercase tracking-wider text-[#727C92]">
                        文件清单 ({selectedDetail.files.length})
                      </div>
                      {selectedDetail.files.map((f) => {
                        const isActive = activeFilePath === f.relPath;
                        const isMd = f.relPath.toLowerCase().endsWith('.md');
                        const isImg = isImageSkillFile(f);
                        const isBin = isBinarySkillFile(f);
                        return (
                          <button
                            key={f.relPath}
                            type="button"
                            onClick={() => void handleOpenSkillFile(f.relPath)}
                            className={`w-full text-left px-2 py-1.5 rounded-lg flex items-center justify-between gap-1.5 text-[11.5px] transition cursor-pointer ${
                              isActive
                                ? 'bg-[#22304A] text-[#A8C9FF]'
                                : 'text-[#BCC7DC] hover:bg-[#1A202D]'
                            }`}
                          >
                            <span className="flex items-center gap-1.5 min-w-0">
                              {isImg ? (
                                <ImageIcon className="w-3.5 h-3.5 shrink-0 text-sky-400" />
                              ) : isBin ? (
                                <Database className="w-3.5 h-3.5 shrink-0 text-amber-400" />
                              ) : isMd ? (
                                <FileText className="w-3.5 h-3.5 shrink-0 text-[#6FA8FF]" />
                              ) : (
                                <FileCode2 className="w-3.5 h-3.5 shrink-0 text-emerald-400" />
                              )}
                              <span className="truncate font-mono-num">{f.relPath}</span>
                            </span>
                            <span className="text-[9.5px] font-mono-num text-[#6F7B90] shrink-0">
                              {formatBytes(f.rawSize)}
                            </span>
                          </button>
                        );
                      })}
                    </div>

                    <div className="min-w-0 rounded-xl bg-[#0D1015] border border-[#242B38] overflow-hidden flex flex-col">
                      <div className="px-3 py-2 bg-[#14171D] border-b border-[#222834] flex items-center justify-between gap-2">
                        <span className="text-[11.5px] font-mono-num text-[#DCE4F2] truncate">
                          {activeFilePath}
                        </span>
                        <div className="flex items-center gap-1.5 shrink-0">
                          {isActiveImage && isActiveSvg && (
                            <div
                              role="group"
                              aria-label="SVG 预览模式"
                              className="flex items-center rounded-md bg-[#0F1218] border border-[#2B3549] p-0.5"
                            >
                              <button
                                type="button"
                                onClick={() => void handleToggleSvgMode('preview')}
                                className={`h-5 px-2 rounded text-[10.5px] font-medium transition cursor-pointer ${
                                  svgViewMode === 'preview'
                                    ? 'bg-[#253046] text-[#9CC0FF]'
                                    : 'text-[#8F99AD] hover:text-white'
                                }`}
                              >
                                图片预览
                              </button>
                              <button
                                type="button"
                                onClick={() => void handleToggleSvgMode('source')}
                                className={`h-5 px-2 rounded text-[10.5px] font-medium transition cursor-pointer ${
                                  svgViewMode === 'source'
                                    ? 'bg-[#253046] text-[#9CC0FF]'
                                    : 'text-[#8F99AD] hover:text-white'
                                }`}
                              >
                                源码
                              </button>
                            </div>
                          )}

                          {isActiveImage && svgViewMode === 'preview' ? (
                            <>
                              <button
                                type="button"
                                disabled={!fileBlobUrl || fileLoading || imageDecodeFailed}
                                onClick={() => setLightboxOpen(true)}
                                className="h-6 px-2 rounded-md bg-[#1A2232] hover:bg-[#243047] disabled:opacity-50 border border-[#2F3D57] text-[10.5px] font-medium text-[#C8D8F5] inline-flex items-center gap-1 transition cursor-pointer"
                              >
                                <Maximize2 className="w-3 h-3" />
                                <span>查看大图</span>
                              </button>
                              <button
                                type="button"
                                disabled={fileLoading || fileDownloading || Boolean(fileError)}
                                onClick={() => void handleDownloadActiveFile()}
                                className="h-6 px-2 rounded-md bg-[#1A2232] hover:bg-[#243047] disabled:opacity-50 border border-[#2F3D57] text-[10.5px] font-medium text-[#C8D8F5] inline-flex items-center gap-1 transition cursor-pointer"
                              >
                                {fileDownloading ? (
                                  <Loader2 className="w-3 h-3 animate-spin" />
                                ) : (
                                  <Download className="w-3 h-3" />
                                )}
                                <span>下载文件</span>
                              </button>
                            </>
                          ) : isActiveBinary ? (
                            <button
                              type="button"
                              disabled={fileDownloading}
                              onClick={() => void handleDownloadActiveFile()}
                              className="h-6 px-2 rounded-md bg-[#1A2232] hover:bg-[#243047] disabled:opacity-50 border border-[#2F3D57] text-[10.5px] font-medium text-[#C8D8F5] inline-flex items-center gap-1 transition cursor-pointer"
                            >
                              {fileDownloading ? (
                                <Loader2 className="w-3 h-3 animate-spin" />
                              ) : (
                                <Download className="w-3 h-3" />
                              )}
                              <span>下载文件</span>
                            </button>
                          ) : (
                            <>
                              <CopyButton text={activeFileContent} label="复制内容" />
                              <button
                                type="button"
                                disabled={
                                  fileLoading ||
                                  fileDownloading ||
                                  Boolean(isActiveImage ? svgSourceError : fileError)
                                }
                                onClick={() => void handleDownloadActiveFile()}
                                className="h-6 px-2 rounded-md bg-[#1A2232] hover:bg-[#243047] disabled:opacity-50 border border-[#2F3D57] text-[10.5px] font-medium text-[#C8D8F5] inline-flex items-center gap-1 transition cursor-pointer"
                              >
                                <Download className="w-3 h-3" />
                                <span>下载</span>
                              </button>
                            </>
                          )}
                        </div>
                      </div>

                      {fileLoading ? (
                        <div className="p-8 flex items-center justify-center gap-2 text-[12px] text-[#7D879B]">
                          <Loader2 className="w-4 h-4 animate-spin text-[#5E9BFF]" />
                          <span>读取文件中…</span>
                        </div>
                      ) : isActiveImage && svgViewMode === 'preview' ? (
                        fileError || imageDecodeFailed ? (
                          <div className="p-8 flex flex-col items-center justify-center gap-2 text-[12px] text-rose-200">
                            <AlertTriangle className="w-5 h-5 text-rose-300" />
                            <span>
                              {fileError ? `无法加载图片：${fileError}` : '图片解码失败，请尝试下载后查看。'}
                            </span>
                          </div>
                        ) : fileBlobUrl ? (
                          <div className="flex flex-col">
                            <div
                              style={CHECKERBOARD_STYLE}
                              className="p-4 flex items-center justify-center min-h-[260px] max-h-[420px] overflow-auto"
                            >
                              <img
                                src={fileBlobUrl}
                                alt={activeFilePath}
                                onDoubleClick={() => setLightboxOpen(true)}
                                onLoad={(e) => {
                                  const img = e.currentTarget;
                                  if (img.naturalWidth > 0 && img.naturalHeight > 0) {
                                    setImageDimensions({
                                      width: img.naturalWidth,
                                      height: img.naturalHeight,
                                    });
                                  }
                                }}
                                onError={() => setImageDecodeFailed(true)}
                                title="双击查看大图"
                                className="max-w-full max-h-[388px] object-contain rounded shadow-lg cursor-zoom-in select-none"
                              />
                            </div>
                            <div className="px-3 py-1.5 bg-[#11151C] border-t border-[#202632] flex flex-wrap items-center justify-between gap-2 text-[10.5px] font-mono-num text-[#8C98AF]">
                              <div className="flex flex-wrap items-center gap-2.5">
                                {imageDimensions && (
                                  <span data-testid="skill-image-dimensions" className="text-[#C8D8F5]">
                                    {imageDimensions.width} × {imageDimensions.height} px
                                  </span>
                                )}
                                {activeFileEntry && <span>{formatBytes(activeFileEntry.rawSize)}</span>}
                                {(fileBlobMime || activeFileEntry?.mimeType) && (
                                  <span>{fileBlobMime || activeFileEntry?.mimeType}</span>
                                )}
                              </div>
                              <span className="text-[#6F7B90]">双击图片可全屏缩放查看</span>
                            </div>
                          </div>
                        ) : null
                      ) : isActiveBinary ? (
                        <div
                          data-testid="skill-binary-card"
                          className="p-8 flex flex-col items-center justify-center text-center gap-4 min-h-[240px]"
                        >
                          <div className="w-12 h-12 rounded-xl bg-amber-500/12 border border-amber-400/35 flex items-center justify-center">
                            <Database className="w-6 h-6 text-amber-300" />
                          </div>
                          <div className="space-y-1 max-w-md">
                            <div className="text-[14px] font-semibold text-[#F0F4FA] break-all">
                              {getBasename(activeFilePath)}
                            </div>
                            <p className="text-[11.5px] text-[#8E9AB0]">
                              二进制文件不支持文本预览，请下载后使用对应工具打开。
                            </p>
                          </div>
                          <div className="w-full max-w-md rounded-lg bg-[#12161E] border border-[#232A38] px-3.5 py-2.5 grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1.5 text-left text-[11px]">
                            <span className="text-[#78849A]">MIME 类型</span>
                            <span className="font-mono-num text-[#DCE4F2] break-all">
                              {activeFileEntry?.mimeType || 'application/octet-stream'}
                            </span>
                            <span className="text-[#78849A]">文件大小</span>
                            <span className="font-mono-num text-[#DCE4F2]">
                              {activeFileEntry ? formatBytes(activeFileEntry.rawSize) : '未知'}
                            </span>
                            <span className="text-[#78849A]">BLAKE3</span>
                            <span className="font-mono-num text-[#9CC0FF] break-all">
                              {activeFileEntry?.blake3Hash || '—'}
                            </span>
                          </div>
                          <button
                            type="button"
                            disabled={fileDownloading}
                            onClick={() => void handleDownloadActiveFile()}
                            className="h-8.5 px-4 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-50 text-[12px] font-semibold text-white inline-flex items-center gap-1.5 transition cursor-pointer"
                          >
                            {fileDownloading ? (
                              <Loader2 className="w-3.5 h-3.5 animate-spin" />
                            ) : (
                              <Download className="w-3.5 h-3.5" />
                            )}
                            <span>下载文件</span>
                          </button>
                        </div>
                      ) : isActiveImage && svgSourceError ? (
                        <div className="p-8 flex flex-col items-center justify-center gap-2 text-[12px] text-rose-200">
                          <AlertTriangle className="w-5 h-5 text-rose-300" />
                          <span>无法加载源码：{svgSourceError}</span>
                        </div>
                      ) : (
                        <pre className="p-3.5 text-[11.5px] font-mono-num text-[#D5DFEF] whitespace-pre-wrap break-words leading-relaxed max-h-[420px] overflow-y-auto">
                          {activeFileContent || '（空文件）'}
                        </pre>
                      )}
                    </div>
                  </div>

                  {/* Quality Rating & Feedback Panel */}
                  <div
                    data-testid="skill-rating-panel"
                    className="rounded-xl bg-[#14171D] border border-[#242B38] p-3.5 space-y-3"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex items-center gap-2 text-[12px] font-semibold text-[#E8EEF8]">
                        <Star className="w-3.5 h-3.5 text-amber-300 fill-amber-300" />
                        <span>技能质量评分与反馈</span>
                      </div>
                      <div className="flex flex-wrap items-center gap-2 text-[11px] font-mono-num text-[#9EB0CE]">
                        <span>
                          最新 r{selectedDetail.skill.currentRevisionNo} 均分{' '}
                          {(selectedDetail.skill.latestRevisionRatingCount ?? 0) > 0
                            ? (selectedDetail.skill.latestRevisionAvgScore ?? 0).toFixed(1)
                            : '—'}
                        </span>
                        <span>·</span>
                        <span>
                          总均分{' '}
                          {(selectedDetail.skill.ratingCount ?? 0) > 0
                            ? (selectedDetail.skill.avgScore ?? 0).toFixed(1)
                            : '—'}
                        </span>
                        <span>·</span>
                        <span>共 {selectedDetail.skill.ratingCount ?? 0} 条评分</span>
                      </div>
                    </div>

                    {selectedDetail.skill.needsIteration && (
                      <div className="p-2.5 rounded-lg bg-amber-500/12 border border-amber-400/40 text-[11.5px] text-amber-100 flex items-start gap-2">
                        <AlertTriangle className="w-3.5 h-3.5 text-amber-300 shrink-0 mt-0.5" />
                        <span>
                          当前版本评分偏低或存在「有错误 / 已过时」反馈，建议点击上方「迭代修订 SKILL.md」发布新版本。
                        </span>
                      </div>
                    )}

                    <form
                      onSubmit={(e) => void handleSubmitSkillRating(e)}
                      className="rounded-lg bg-[#0F1218] border border-[#212836] p-3 space-y-2.5"
                    >
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div className="flex items-center gap-1" role="group" aria-label="评分星级">
                          {[1, 2, 3, 4, 5].map((star) => (
                            <button
                              key={star}
                              type="button"
                              data-testid={`skill-rate-star-${star}`}
                              aria-label={`${star} 星`}
                              onClick={() => setRateScore(star)}
                              className="p-1 rounded hover:bg-[#1C2434] cursor-pointer"
                            >
                              <Star
                                className={`w-4 h-4 ${
                                  star <= rateScore
                                    ? 'text-amber-300 fill-amber-300'
                                    : 'text-[#556178]'
                                }`}
                              />
                            </button>
                          ))}
                          <span className="ml-1 text-[11px] font-mono-num text-[#DCE6F8]">
                            {rateScore} / 5
                          </span>
                        </div>
                        <select
                          aria-label="使用结果"
                          data-testid="skill-rate-outcome-select"
                          value={rateOutcome}
                          onChange={(e) => setRateOutcome(e.target.value as SkillRatingOutcome)}
                          className="h-7.5 px-2 rounded-lg bg-[#0B0E13] border border-[#2A3447] text-[11.5px] text-white"
                        >
                          <option value="success">顺手可用 (success)</option>
                          <option value="partial">部分有效 (partial)</option>
                          <option value="failed">有错误 (failed)</option>
                          <option value="outdated">已过时 (outdated)</option>
                        </select>
                      </div>

                      <div className="grid grid-cols-1 md:grid-cols-2 gap-2">
                        <input
                          type="text"
                          autoComplete="off"
                          data-testid="skill-rate-feedback-input"
                          value={rateFeedback}
                          onChange={(e) => setRateFeedback(e.target.value)}
                          placeholder="实际使用反馈（可选）"
                          className="h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#2A3447] text-[11.5px] text-white"
                        />
                        <input
                          type="text"
                          autoComplete="off"
                          data-testid="skill-rate-suggested-input"
                          value={rateSuggestedChanges}
                          onChange={(e) => setRateSuggestedChanges(e.target.value)}
                          placeholder="建议改进内容（可选）"
                          className="h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#2A3447] text-[11.5px] text-white"
                        />
                      </div>

                      <div className="flex justify-end">
                        <button
                          type="submit"
                          data-testid="skill-rate-submit-btn"
                          disabled={submittingRating}
                          className="h-7.5 px-3 rounded-lg bg-[#24437A] hover:bg-[#2E5496] disabled:opacity-50 border border-[#4572BF] text-[11.5px] font-medium text-[#E0ECFF] inline-flex items-center gap-1.5 cursor-pointer"
                        >
                          {submittingRating && <Loader2 className="w-3 h-3 animate-spin" />}
                          <span>提交评分</span>
                        </button>
                      </div>
                    </form>

                    {(selectedDetail.recentRatings?.length ?? 0) > 0 && (
                      <div className="space-y-1.5 max-h-[220px] overflow-y-auto">
                        {selectedDetail.recentRatings!.map((rating) => {
                          const om = ratingOutcomeMeta(rating.outcome);
                          return (
                            <div
                              key={rating.id}
                              className="px-3 py-2 rounded-lg bg-[#0F1218] border border-[#212836] space-y-1 text-[11px]"
                            >
                              <div className="flex flex-wrap items-center justify-between gap-2">
                                <div className="flex flex-wrap items-center gap-1.5">
                                  <span
                                    className={`px-1.5 py-0.2 rounded border text-[9.5px] font-medium ${
                                      rating.raterKind === 'human'
                                        ? 'bg-emerald-500/12 border-emerald-400/35 text-emerald-200'
                                        : 'bg-sky-500/12 border-sky-400/35 text-sky-200'
                                    }`}
                                  >
                                    {rating.raterKind === 'human' ? '人工' : 'AI'}
                                    {rating.raterName ? ` · ${rating.raterName}` : ''}
                                  </span>
                                  <span className="inline-flex items-center gap-0.5 font-mono-num text-amber-200">
                                    <Star className="w-3 h-3 fill-amber-300 text-amber-300" />
                                    {rating.score}
                                  </span>
                                  <span className={`px-1.5 py-0.2 rounded border text-[9.5px] ${om.cls}`}>
                                    {om.label}
                                  </span>
                                  <span className="font-mono-num text-[10px] text-[#8E9BB2]">
                                    r{rating.revisionNo}
                                  </span>
                                </div>
                                <span className="font-mono-num text-[10px] text-[#778296]">
                                  {formatRelativeTime(rating.createdAt)}
                                </span>
                              </div>
                              {rating.feedback && (
                                <div className="text-[#CBD5E8] break-words">{rating.feedback}</div>
                              )}
                              {rating.suggestedChanges && (
                                <div className="text-[#9AB5E2] break-words">
                                  建议：{rating.suggestedChanges}
                                </div>
                              )}
                            </div>
                          );
                        })}
                      </div>
                    )}
                  </div>

                  {/* Revision History */}
                  <div className="rounded-xl bg-[#14171D] border border-[#242B38] p-3.5 space-y-2">
                    <div className="text-[11.5px] font-semibold text-[#C8D4EA] flex items-center gap-1.5">
                      <History className="w-3.5 h-3.5 text-[#5E9BFF]" />
                      <span>修订历史 ({selectedDetail.revisions.length})</span>
                    </div>
                    <div className="space-y-1.5">
                      {selectedDetail.revisions.map((rev) => (
                        <div
                          key={rev.id}
                          className="px-3 py-2 rounded-lg bg-[#0F1218] border border-[#212836] flex flex-wrap items-center justify-between gap-2 text-[11.5px]"
                        >
                          <div className="flex items-center gap-2 min-w-0">
                            <span className="px-1.5 py-0.2 rounded bg-[#182234] text-[#9AC0FF] font-mono-num text-[10.5px]">
                              r{rev.revisionNo}
                            </span>
                            <span className="text-[#DCE3F0] truncate">
                              {rev.changelog || '（无变更备注）'}
                            </span>
                          </div>
                          <div className="text-[10.5px] font-mono-num text-[#778296] shrink-0">
                            {rev.sourceNode ? `${rev.sourceNode} · ` : ''}
                            {rev.fileCount} 文件 · {formatBytes(rev.totalBytes)} ·{' '}
                            {formatRelativeTime(rev.createdAt)}
                          </div>
                        </div>
                      ))}
                    </div>
                  </div>
                </div>
              )}
            </div>
            </div>
          </div>
        )}

        {/* ==================== SUBTAB 2: LESSONS (AUTO-SKILL) ==================== */}
        {subTab === 'lessons' && (
          <div className="flex-1 min-h-0 overflow-y-auto p-5 space-y-4">
            <div className="max-w-6xl mx-auto space-y-4">
              {/* Token Budget Bar */}
              {budget && (
                <div
                  data-testid="lesson-budget-card"
                  className={`rounded-xl border p-4 space-y-2.5 ${
                    budget.overBudget
                      ? 'bg-rose-500/10 border-rose-400/45'
                      : budget.warn
                        ? 'bg-amber-500/10 border-amber-400/40'
                        : 'bg-[#14171D] border-[#242B38]'
                  }`}
                >
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex flex-wrap items-center gap-2">
                      {budget.overBudget || budget.warn ? (
                        <AlertTriangle
                          className={`w-4 h-4 ${budget.overBudget ? 'text-rose-300' : 'text-amber-300'}`}
                        />
                      ) : (
                        <CheckCircle2 className="w-4 h-4 text-emerald-400" />
                      )}
                      <span className="text-[12.5px] font-semibold text-white">
                        常驻上下文预算
                      </span>
                      <span className="text-[11px] font-mono-num text-[#8A96AC]">
                        单文件上限 {Math.round(budget.fileByteLimit / 1000)} KB · 总量上限{' '}
                        {budget.aggregateTokenLimit.toLocaleString()} tokens
                      </span>
                      {(budget.onDemandTotalTokens ?? 0) > 0 && (
                        <span
                          data-testid="lesson-budget-ondemand-summary"
                          className="text-[11px] font-mono-num text-[#7E899E]"
                        >
                          · 按需技能正文总计 {budget.onDemandTotalTokens!.toLocaleString()} tokens
                        </span>
                      )}
                    </div>
                    <div className="flex items-center gap-2">
                      <span className="text-[12px] font-mono-num text-[#DCE4F2]">
                        {budget.totalEstimatedTokens.toLocaleString()} /{' '}
                        {budget.aggregateTokenLimit.toLocaleString()} tokens ({budgetPercent}%)
                      </span>
                      {budget.items.length > 0 && (
                        <button
                          type="button"
                          onClick={() => setShowBudgetDetails((v) => !v)}
                          className="text-[11px] text-[#8CB8FF] hover:underline cursor-pointer"
                        >
                          {showBudgetDetails ? '收起明细' : '查看明细'}
                        </button>
                      )}
                    </div>
                  </div>
                  <div className="h-2.5 rounded-full bg-[#0D1015] border border-[#222938] overflow-hidden">
                    <div
                      className={`h-full transition-all ${
                        budget.overBudget
                          ? 'bg-rose-500'
                          : budget.warn
                            ? 'bg-amber-400'
                            : 'bg-emerald-400'
                      }`}
                      style={{ width: `${budgetPercent}%` }}
                    />
                  </div>
                  {showBudgetDetails && (
                    <div className="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-1.5 pt-1">
                      {budget.items.map((item) => {
                        const displayBytes =
                          (item.onDemandBytes ?? 0) > 0 ? item.onDemandBytes! : item.bytes;
                        return (
                          <div
                            key={`${item.kind}-${item.slug}`}
                            className={`px-2.5 py-1.5 rounded-lg border text-[11px] flex items-center justify-between gap-2 ${
                              item.overFileLimit
                                ? 'bg-rose-500/12 border-rose-400/40 text-rose-200'
                                : 'bg-[#0F1218] border-[#222938] text-[#C5CFE0]'
                            }`}
                          >
                            <div className="min-w-0 flex items-center gap-1.5">
                              <span className="truncate">{item.title || item.slug}</span>
                              {item.overFileLimit && (
                                <span className="px-1 py-0.2 rounded bg-rose-500/25 border border-rose-400/40 text-[9.5px] font-medium text-rose-100 shrink-0">
                                  超 {Math.round(budget.fileByteLimit / 1000)} KB
                                </span>
                              )}
                            </div>
                            <span className="font-mono-num shrink-0 text-[10px]">
                              常驻 {item.estimatedTokens.toLocaleString()}t
                              {(item.onDemandTokens ?? 0) > 0
                                ? ` / 按需 ${item.onDemandTokens!.toLocaleString()}t`
                                : ''}{' '}
                              · {formatBytes(displayBytes)}
                            </span>
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>
              )}

              {lessonsError && (
                <div className="p-3 rounded-xl bg-rose-500/12 border border-rose-400/35 text-[12px] text-rose-200">
                  {lessonsError}
                </div>
              )}

              <div className="grid grid-cols-1 xl:grid-cols-[minmax(0,1fr)_360px] gap-4">
                <div className="min-w-0 space-y-4">
                  {/* Pending Candidates Queue */}
                  <div className="rounded-xl bg-[#14171D] border border-[#242B38] p-4 space-y-3">
                    <div className="flex items-center justify-between">
                      <h2 className="text-[13px] font-semibold text-white flex items-center gap-2">
                        <Clock className="w-4 h-4 text-amber-300" />
                        <span>待审核候选 ({candidates.length})</span>
                      </h2>
                      <button
                        type="button"
                        onClick={() => void loadLessonsTab()}
                        className="h-7 px-2 rounded-lg bg-[#1A202D] hover:bg-[#232C3E] text-[11px] text-[#AEB9CE] hover:text-white inline-flex items-center gap-1 cursor-pointer"
                      >
                        <RefreshCw className={`w-3 h-3 ${lessonsLoading ? 'animate-spin' : ''}`} />
                        <span>刷新</span>
                      </button>
                    </div>
                    {candidates.length === 0 ? (
                      <div className="text-[12px] text-[#788296] py-2">
                        暂无待审核的 rule / skill 候选经验。
                      </div>
                    ) : (
                      <div className="space-y-2.5">
                        {candidates.map((cand) => {
                          const badge = tierBadge(cand.recommendedTier);
                          const busy = reviewingId === cand.id;
                          return (
                            <div
                              key={cand.id}
                              data-testid={`lesson-candidate-${cand.id}`}
                              className="p-3 rounded-xl bg-[#0F1218] border border-amber-400/30 space-y-2"
                            >
                              <div className="flex flex-wrap items-start justify-between gap-2">
                                <div className="space-y-0.5 min-w-0">
                                  <div className="flex items-center gap-1.5 flex-wrap">
                                    <span className="text-[12.5px] font-semibold text-white">
                                      {cand.title}
                                    </span>
                                    <span
                                      className={`px-1.5 py-0.2 rounded border text-[9.5px] font-medium ${badge.cls}`}
                                    >
                                      建议 {badge.label}
                                    </span>
                                    <span className="text-[10px] font-mono-num text-[#808BA2]">
                                      出现 {cand.occurrenceCount} 次 · 置信{' '}
                                      {Math.round(cand.confidence * 100)}%
                                    </span>
                                  </div>
                                  <p className="text-[11.5px] text-[#B6C2D8]">
                                    问题：{cand.problemSummary}
                                  </p>
                                  <p className="text-[11.5px] text-emerald-200/90">
                                    方案：{cand.resolutionSummary}
                                  </p>
                                </div>
                                <div className="flex items-center gap-1.5 shrink-0">
                                  <button
                                    type="button"
                                    disabled={busy}
                                    onClick={() =>
                                      void handleReviewCandidate(
                                        cand,
                                        'approve',
                                        cand.recommendedTier,
                                      )
                                    }
                                    className="h-7 px-2.5 rounded-lg bg-emerald-600 hover:bg-emerald-500 disabled:opacity-50 text-[11px] font-semibold text-white inline-flex items-center gap-1 cursor-pointer"
                                  >
                                    {busy ? (
                                      <Loader2 className="w-3 h-3 animate-spin" />
                                    ) : (
                                      <CheckCircle2 className="w-3 h-3" />
                                    )}
                                    <span>批准入库</span>
                                  </button>
                                  <button
                                    type="button"
                                    disabled={busy}
                                    onClick={() => void handleReviewCandidate(cand, 'reject')}
                                    className="h-7 px-2.5 rounded-lg bg-[#1C222E] hover:bg-rose-500/20 border border-[#2D3648] hover:border-rose-400/40 text-[11px] text-[#B6C2D8] hover:text-rose-200 inline-flex items-center gap-1 cursor-pointer"
                                  >
                                    <XCircle className="w-3 h-3" />
                                    <span>忽略</span>
                                  </button>
                                </div>
                              </div>
                            </div>
                          );
                        })}
                      </div>
                    )}
                  </div>

                  {/* Hybrid Search & Active Lessons */}
                  <div className="rounded-xl bg-[#14171D] border border-[#242B38] p-4 space-y-3">
                    <form
                      onSubmit={(e) => {
                        e.preventDefault();
                        void loadLessonsTab(lessonQuery, lessonTierFilter);
                      }}
                      className="flex flex-wrap items-center gap-2"
                    >
                      <div className="relative flex-1 min-w-[200px]">
                        <Search className="w-3.5 h-3.5 text-[#727B8E] absolute left-2.5 top-1/2 -translate-y-1/2" />
                        <input
                          type="text"
                          value={lessonQuery}
                          onChange={(e) => setLessonQuery(e.target.value)}
                          placeholder="混合检索经验、报错签名、中文关键词…"
                          aria-label="搜索经验"
                          className="w-full h-8 pl-8 pr-2 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white placeholder:text-[#667085] focus:outline-none focus:border-[#4F8CFF]"
                        />
                      </div>
                      <select
                        value={lessonTierFilter}
                        aria-label="经验层级筛选"
                        onChange={(e) => {
                          const next = e.target.value as SkillLessonTier | '';
                          setLessonTierFilter(next);
                          void loadLessonsTab(lessonQuery, next);
                        }}
                        className="h-8 px-2.5 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-[#CBD5E8]"
                      >
                        <option value="">全部层级</option>
                        <option value="memory">memory</option>
                        <option value="rule">rule</option>
                        <option value="skill">skill</option>
                      </select>
                      <button
                        type="submit"
                        className="h-8 px-3 rounded-lg bg-[#202B3F] hover:bg-[#2A3852] border border-[#344666] text-[12px] font-medium text-[#CFE0FF] cursor-pointer"
                      >
                        检索
                      </button>
                    </form>

                    {lessons.length === 0 ? (
                      <div className="py-6 text-center text-[12px] text-[#788296]">
                        暂无匹配经验。
                      </div>
                    ) : (
                      <div className="space-y-2">
                        {lessons.map((lesson) => {
                          const badge = tierBadge(lesson.tier);
                          return (
                            <div
                              key={lesson.id}
                              className="p-3 rounded-xl bg-[#0F1218] border border-[#212836] space-y-1.5"
                            >
                              <div className="flex flex-wrap items-center justify-between gap-2">
                                <div className="flex items-center gap-1.5 flex-wrap">
                                  <span className="text-[12.5px] font-semibold text-white">
                                    {lesson.title}
                                  </span>
                                  <span
                                    className={`px-1.5 py-0.2 rounded border text-[9.5px] ${badge.cls}`}
                                  >
                                    {badge.label}
                                  </span>
                                  {matchTypeBadge(lesson.matchType)}
                                </div>
                                <span className="text-[10px] font-mono-num text-[#778296]">
                                  命中 {lesson.hitCount} · {lesson.scope}
                                </span>
                              </div>
                              <p className="text-[11.5px] text-[#AEBAD0]">问题：{lesson.problem}</p>
                              {lesson.errorSignature && (
                                <code className="block px-2 py-1 rounded bg-[#141821] text-[10.5px] font-mono-num text-amber-200/90 break-all">
                                  {lesson.errorSignature}
                                </code>
                              )}
                              <p className="text-[11.5px] text-emerald-200/90">
                                方案：{lesson.solution}
                              </p>
                              {lesson.tags.length > 0 && (
                                <div className="flex flex-wrap gap-1 pt-0.5">
                                  {lesson.tags.map((t) => (
                                    <span
                                      key={t}
                                      className="px-1.5 py-0.2 rounded bg-[#182030] text-[#98ACD0] text-[9.5px]"
                                    >
                                      #{t}
                                    </span>
                                  ))}
                                </div>
                              )}
                            </div>
                          );
                        })}
                      </div>
                    )}
                  </div>
                </div>

                {/* Record Lesson Form */}
                <form
                  onSubmit={(e) => void handleRecordLesson(e)}
                  className="min-w-0 rounded-xl bg-[#14171D] border border-[#242B38] p-4 space-y-3 h-fit"
                >
                  <h2 className="text-[13px] font-semibold text-white flex items-center gap-1.5">
                    <Plus className="w-4 h-4 text-[#5E9BFF]" />
                    <span>记录经验</span>
                  </h2>
                  <p className="text-[11px] text-[#808BA2] leading-snug">
                    后端自动脱敏敏感密钥；<code className="text-sky-300">memory</code> 直入库，
                    <code className="text-amber-300">rule</code> /{' '}
                    <code className="text-violet-300">skill</code> 进入待审核队列。
                  </p>
                  <label className="block space-y-1 text-[11px] text-[#9BA6BC]">
                    <span>标题</span>
                    <input
                      type="text"
                      value={recTitle}
                      onChange={(e) => setRecTitle(e.target.value)}
                      placeholder="例：PMX 刚体 J 点错位排查"
                      className="w-full h-8 px-2.5 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white"
                    />
                  </label>
                  <div className="grid grid-cols-2 gap-2">
                    <label className="space-y-1 text-[11px] text-[#9BA6BC]">
                      <span>层级 Tier</span>
                      <select
                        value={recTier}
                        aria-label="经验层级"
                        onChange={(e) => setRecTier(e.target.value as SkillLessonTier)}
                        className="w-full h-8 px-2 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white"
                      >
                        <option value="memory">memory（直入库）</option>
                        <option value="rule">rule（待审核）</option>
                        <option value="skill">skill（待审核）</option>
                      </select>
                    </label>
                    <label className="space-y-1 text-[11px] text-[#9BA6BC]">
                      <span>作用域 Scope</span>
                      <input
                        type="text"
                        value={recScope}
                        onChange={(e) => setRecScope(e.target.value)}
                        className="w-full h-8 px-2.5 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white font-mono-num"
                      />
                    </label>
                  </div>
                  <label className="block space-y-1 text-[11px] text-[#9BA6BC]">
                    <span>问题描述</span>
                    <textarea
                      value={recProblem}
                      onChange={(e) => setRecProblem(e.target.value)}
                      rows={3}
                      placeholder="什么情况下触发、现象是什么"
                      className="w-full p-2.5 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white"
                    />
                  </label>
                  <label className="block space-y-1 text-[11px] text-[#9BA6BC]">
                    <span>报错签名（可选）</span>
                    <input
                      type="text"
                      value={recErrorSig}
                      onChange={(e) => setRecErrorSig(e.target.value)}
                      placeholder="错误码或关键日志片段"
                      className="w-full h-8 px-2.5 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white font-mono-num"
                    />
                  </label>
                  <label className="block space-y-1 text-[11px] text-[#9BA6BC]">
                    <span>解决方案</span>
                    <textarea
                      value={recSolution}
                      onChange={(e) => setRecSolution(e.target.value)}
                      rows={3}
                      placeholder="已验证有效的修复步骤"
                      className="w-full p-2.5 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white"
                    />
                  </label>
                  <label className="block space-y-1 text-[11px] text-[#9BA6BC]">
                    <span>标签（逗号分隔）</span>
                    <input
                      type="text"
                      value={recTags}
                      onChange={(e) => setRecTags(e.target.value)}
                      placeholder="pmx, physics, blender"
                      className="w-full h-8 px-2.5 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white"
                    />
                  </label>
                  <button
                    type="submit"
                    disabled={recordingLesson}
                    className="w-full h-8.5 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-50 text-[12px] font-semibold text-white inline-flex items-center justify-center gap-1.5 cursor-pointer"
                  >
                    {recordingLesson ? (
                      <Loader2 className="w-3.5 h-3.5 animate-spin" />
                    ) : (
                      <Save className="w-3.5 h-3.5" />
                    )}
                    <span>提交经验</span>
                  </button>
                </form>
              </div>
            </div>
          </div>
        )}

        {/* ==================== SUBTAB 3: URL MCP ACCESS ==================== */}
        {subTab === 'mcp' && (
          <div className="flex-1 min-h-0 overflow-y-auto p-5">
            <div className="max-w-5xl mx-auto space-y-4">
              {/* Local Desktop Edge-Cache Accelerated MCP Card */}
              {!isDockerServer && (
                <div
                  data-testid="mcp-local-accel-card"
                  className="rounded-xl bg-[#0F1B18] border border-emerald-500/35 p-4 space-y-3"
                >
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div>
                      <h2 className="text-[14px] font-semibold text-emerald-200 flex items-center gap-2">
                        <Gauge className="w-4 h-4 text-emerald-400 shrink-0" />
                        <span>本机边缘缓存加速端点（推荐本机 AI 使用）</span>
                      </h2>
                      <p className="text-[11.5px] text-emerald-100/75 mt-0.5 leading-relaxed">
                        读操作优先命中本机 SQLite/CAS 缓存（~1 ms 零公网延迟），本机未命中自动回源主
                        NAS；经验记录/技能评分/技能迭代等写操作在边缘镜像模式下自动写穿主
                        NAS，避免多机冲突。
                      </p>
                    </div>
                    <span className="px-2 py-0.5 rounded-full bg-emerald-500/15 border border-emerald-400/35 text-[10.5px] font-medium text-emerald-200 whitespace-nowrap shrink-0">
                      免 Token · 仅限本机回环
                    </span>
                  </div>

                  <div className="p-2.5 rounded-lg bg-[#0A1210] border border-emerald-500/25 flex items-center justify-between gap-2">
                    <code
                      data-testid="mcp-local-endpoint-url"
                      className="text-[12px] font-mono-num text-emerald-300 truncate"
                    >
                      {localMcpEndpoint}
                    </code>
                    <CopyButton
                      text={localMcpEndpoint}
                      onCopied={() => notify('success', '已复制本机边缘加速 MCP 地址')}
                    />
                  </div>

                  <div className="rounded-lg bg-[#0A1210] border border-emerald-500/20 overflow-hidden">
                    <div className="px-3 py-1.5 border-b border-emerald-500/20 flex items-center justify-between gap-2">
                      <span className="text-[11.5px] font-medium text-emerald-100/90">
                        本机 AI 配置片段（JSON，无需 Bearer Token）
                      </span>
                      <CopyButton
                        text={localEdgeMcpJson}
                        testId="copy-mcp-local-edge"
                        onCopied={() => notify('success', '已复制本机边缘加速 MCP 配置')}
                      />
                    </div>
                    <pre className="p-3 text-[11px] font-mono-num text-emerald-200/90 overflow-x-auto leading-relaxed">
                      {localEdgeMcpJson}
                    </pre>
                  </div>
                </div>
              )}

              {/* Live Endpoint & Auth Card */}
              <div className="rounded-xl bg-[#14171D] border border-[#242B38] p-4 space-y-3">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div>
                    <h2 className="text-[14px] font-semibold text-white flex items-center gap-2">
                      <Link2 className="w-4 h-4 text-[#5E9BFF]" />
                      <span>远端 NAS 直连端点（Streamable HTTP URL MCP）</span>
                    </h2>
                    <p className="text-[11.5px] text-[#808BA2] mt-0.5">
                      适用于无桌面客户端 / Headless 环境，让各 AI 客户端直接通过 HTTPS / 局域网 URL 访问主 NAS 技能库与模型库。
                    </p>
                  </div>
                  <button
                    type="button"
                    onClick={() => void handleProbeMcp()}
                    disabled={mcpProbing}
                    className="h-8 px-3 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-50 text-[12px] font-semibold text-white inline-flex items-center gap-1.5 cursor-pointer"
                  >
                    {mcpProbing ? (
                      <Loader2 className="w-3.5 h-3.5 animate-spin" />
                    ) : (
                      <RefreshCw className="w-3.5 h-3.5" />
                    )}
                    <span>探测 /mcp 工具目录</span>
                  </button>
                </div>

                <div className="grid grid-cols-1 md:grid-cols-2 gap-2.5">
                  <div className="p-2.5 rounded-lg bg-[#0D1015] border border-[#222938] space-y-1">
                    <div className="text-[10px] text-[#7D879B]">标准端点（推荐）</div>
                    <div className="flex items-center justify-between gap-2">
                      <code
                        data-testid="mcp-endpoint-url"
                        className="text-[12px] font-mono-num text-[#9FD0FF] truncate"
                      >
                        {mcpEndpoint}
                      </code>
                      <CopyButton text={mcpEndpoint} />
                    </div>
                  </div>
                  <div className="p-2.5 rounded-lg bg-[#0D1015] border border-[#222938] space-y-1">
                    <div className="text-[10px] text-[#7D879B]">兼容别名（/api 反代场景）</div>
                    <div className="flex items-center justify-between gap-2">
                      <code className="text-[12px] font-mono-num text-[#B5C6E4] truncate">
                        {mcpApiAlias}
                      </code>
                      <CopyButton text={mcpApiAlias} />
                    </div>
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-2 pt-1">
                  <label className="flex-1 min-w-[240px] space-y-1 text-[11px] text-[#9BA6BC]">
                    <span>配置模板 Token 占位（仅在本地浏览器生成配置，不会上传）</span>
                    <input
                      type="password"
                      autoComplete="new-password"
                      value={mcpTokenPreview}
                      onChange={(e) => setMcpTokenPreview(e.target.value)}
                      placeholder="留空则显示 <YOUR_VAULT_TOKEN>"
                      className="w-full h-8 px-2.5 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] font-mono-num text-white"
                    />
                  </label>
                  <div className="text-[11px] text-[#8A96AC] pt-4">
                    支持 <code className="text-[#CBD6EC]">Authorization: Bearer</code> ·{' '}
                    <code className="text-[#CBD6EC]">X-Vault-Token</code> ·{' '}
                    <code className="text-[#CBD6EC]">?token=</code>
                  </div>
                </div>

                {mcpProbeError && (
                  <div className="p-2.5 rounded-lg bg-rose-500/12 border border-rose-400/35 text-[11.5px] text-rose-200">
                    探测失败：{mcpProbeError}
                  </div>
                )}
                {mcpLiveTools && (
                  <div className="p-2.5 rounded-lg bg-emerald-500/12 border border-emerald-400/35 text-[11.5px] text-emerald-200">
                    已连接真实 MCP 服务：返回 {mcpLiveTools.length} 个工具
                    {mcpSessionId ? ` · Session ${shortHash(mcpSessionId, 8)}` : ''}
                  </div>
                )}
              </div>

              {/* Client Config Snippets */}
              <div className="grid grid-cols-1 lg:grid-cols-2 gap-3">
                {[
                  { id: 'antigravity', title: 'Antigravity', code: mcpConfigs.antigravityJson },
                  { id: 'claude-json', title: 'Claude Desktop / Claude Code (JSON)', code: mcpConfigs.claudeDesktopJson },
                  { id: 'claude-cli', title: 'Claude Code CLI 一键添加', code: mcpConfigs.claudeCli },
                  { id: 'cursor', title: 'Cursor', code: mcpConfigs.cursorJson },
                  { id: 'codex', title: 'Codex (TOML)', code: mcpConfigs.codexToml },
                  { id: 'generic', title: '通用 Streamable HTTP MCP 客户端 (curl)', code: mcpConfigs.genericCurl },
                ].map((item) => (
                  <div
                    key={item.id}
                    className="rounded-xl bg-[#14171D] border border-[#242B38] overflow-hidden flex flex-col"
                  >
                    <div className="px-3 py-2 border-b border-[#212734] flex items-center justify-between gap-2">
                      <span className="text-[12px] font-semibold text-[#E4ECF8]">{item.title}</span>
                      <CopyButton
                        text={item.code}
                        testId={`copy-mcp-${item.id}`}
                        onCopied={() => notify('success', `已复制 ${item.title} 配置`)}
                      />
                    </div>
                    <pre className="p-3 text-[11px] font-mono-num text-[#BBD0F5] bg-[#0D1015] overflow-x-auto leading-relaxed flex-1">
                      {item.code}
                    </pre>
                  </div>
                ))}
              </div>

              {/* Exposed Resources & Tools */}
              <div className="rounded-xl bg-[#14171D] border border-[#242B38] p-4 space-y-3">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <h3 className="text-[13px] font-semibold text-white">
                    暴露的 MCP 工具 ({mcpToolsToShow.length}) 与 Resources
                  </h3>
                  <span className="px-2 py-0.5 rounded bg-violet-500/15 border border-violet-400/35 text-violet-200 text-[10.5px] font-mono-num">
                    skill://&lt;slug&gt;/SKILL.md
                  </span>
                </div>
                <div className="grid grid-cols-1 md:grid-cols-2 gap-2">
                  {mcpToolsToShow.map((tool) => (
                    <div
                      key={tool.name}
                      className="p-2.5 rounded-lg bg-[#0F1218] border border-[#212836] space-y-0.5"
                    >
                      <div className="text-[11.5px] font-mono-num font-semibold text-[#9CC0FF]">
                        {tool.name}
                      </div>
                      <div className="text-[11px] text-[#8E9AB0] leading-snug">
                        {tool.description}
                      </div>
                    </div>
                  ))}
                </div>
              </div>
            </div>
          </div>
        )}

        {/* ==================== SUBTAB 4: EDGE MIRROR & SCHEDULED SYNC ==================== */}
        {subTab === 'mirror' && (
          <div className="flex-1 min-h-0 overflow-y-auto p-5">
            <div className="max-w-6xl mx-auto space-y-4">
              {isTauriRuntime() && getActiveDataSource() === 'nas' && (
                <div
                  data-testid="mirror-local-scope-pill"
                  className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full bg-sky-500/12 border border-sky-400/35 text-[11px] font-medium text-sky-200"
                >
                  <HardDrive className="w-3 h-3 text-sky-300" />
                  <span>边缘镜像配置与目录始终作用于本机桌面端（127.0.0.1）</span>
                </div>
              )}

              {isDockerServer && (
                <div
                  data-testid="mirror-docker-banner"
                  className="p-3.5 rounded-xl bg-sky-500/10 border border-sky-400/35 text-[12px] text-sky-100 flex flex-wrap items-center justify-between gap-3 leading-relaxed"
                >
                  <div className="flex items-start gap-2.5 min-w-0 flex-1">
                    <CloudCog className="w-4 h-4 text-sky-300 shrink-0 mt-0.5" />
                    <span>
                      当前页面是 NAS 主服务端（Docker），负责集中托管模型仓库、SQL 技能库与多端边缘节点同步。如需在其他电脑建立本地缓存，请下载 Windows 桌面客户端。
                    </span>
                  </div>
                  {!isTauriRuntime() && onOpenClientDownload && (
                    <button
                      type="button"
                      data-testid="mirror-client-download-btn"
                      onClick={onOpenClientDownload}
                      className="h-8 px-3 rounded-lg bg-[#172844] hover:bg-[#20365B] border border-[#355A8E] text-[12px] font-medium text-[#C5DCFF] inline-flex items-center gap-1.5 shrink-0 cursor-pointer"
                    >
                      <MonitorDown className="w-3.5 h-3.5" />
                      <span>下载 Windows 桌面客户端</span>
                    </button>
                  )}
                </div>
              )}

              {mirrorError && (
                <div
                  data-testid="mirror-error-banner"
                  className={`p-3 rounded-xl border text-[12px] flex items-start gap-2 overflow-hidden ${
                    mirrorErrorIsCfAccess
                      ? 'bg-amber-500/12 border-amber-400/40 text-amber-100'
                      : 'bg-rose-500/12 border-rose-400/35 text-rose-200'
                  }`}
                >
                  <AlertTriangle
                    className={`w-4 h-4 shrink-0 mt-0.5 ${
                      mirrorErrorIsCfAccess ? 'text-amber-300' : 'text-rose-300'
                    }`}
                  />
                  <div className="min-w-0 flex-1 space-y-0.5 leading-snug">
                    {mirrorErrorIsCfAccess && (
                      <div className="font-semibold text-amber-200">
                        检测到 Cloudflare Access 拦截（CF_ACCESS_REQUIRED）
                      </div>
                    )}
                    <div className="break-all [overflow-wrap:anywhere]">{mirrorError}</div>
                  </div>
                </div>
              )}

              {/* Live Mirror Sync / Hydrate Progress Banner */}
              {(liveTransfers?.tasks ?? [])
                .filter(
                  (t) =>
                    t.status === 'running' &&
                    (t.kind === 'mirror_sync' || t.kind === 'mirror_hydrate'),
                )
                .map((task) => {
                  const pct =
                    task.progress >= 0
                      ? Math.max(0, Math.min(100, Math.round(task.progress * 100)))
                      : null;
                  return (
                    <div
                      key={task.id}
                      data-testid="mirror-live-progress-banner"
                      className="p-3 rounded-xl bg-[#111D30] border border-[#355A8E] space-y-1.5 text-[12px] text-[#DCEBFF]"
                    >
                      <div className="flex items-center justify-between gap-2">
                        <div className="flex items-center gap-2 min-w-0">
                          <Loader2 className="w-3.5 h-3.5 animate-spin text-[#6EA8FF] shrink-0" />
                          <span className="font-semibold truncate">{task.title}</span>
                          <span className="text-[11px] text-[#9EB7E5] truncate">
                            {task.stage}
                            {task.message ? ` · ${task.message}` : ''}
                          </span>
                        </div>
                        <span className="font-mono-num text-[11px] text-[#9DD3FF] shrink-0">
                          {pct !== null ? `${pct}%` : '进行中'}
                        </span>
                      </div>
                      <div className="h-1.5 rounded-full bg-[#0C121D] overflow-hidden">
                        <div
                          className={`h-full bg-[#4F8CFF] transition-all duration-200 ${
                            pct === null ? 'w-2/5 animate-pulse' : ''
                          }`}
                          style={pct !== null ? { width: `${pct}%` } : undefined}
                        />
                      </div>
                    </div>
                  );
                })}

              {isDockerServer ? (
                <>
                  {/* Compact NAS Docker Server Overview Card */}
                  <div
                    data-testid="mirror-docker-server-card"
                    className="rounded-xl bg-[#14171D] border border-[#2A364B] p-4 space-y-4"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-3">
                      <div className="flex items-center gap-3 min-w-0">
                        <div className="w-9 h-9 rounded-lg bg-[#1A2942] border border-[#355A8E] flex items-center justify-center shrink-0">
                          <Server className="w-4.5 h-4.5 text-[#75B2FF]" />
                        </div>
                        <div className="min-w-0 space-y-1">
                          <div className="flex flex-wrap items-center gap-2">
                            <span className="text-[14px] font-semibold text-white truncate">
                              {dockerNodeName}
                            </span>
                            <span className="px-2 py-0.5 rounded-full bg-[#1C2D47] border border-[#335382] text-[10.5px] font-medium text-[#B8D5FF]">
                              {dockerRoleLabel}
                            </span>
                            <span className="px-2 py-0.5 rounded-full bg-sky-500/12 border border-sky-400/35 text-[10.5px] font-medium text-sky-200">
                              Docker
                            </span>
                            <span className="inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full bg-emerald-500/12 border border-emerald-400/35 text-[10.5px] font-medium text-emerald-200">
                              <span
                                className={`w-1.5 h-1.5 rounded-full ${
                                  mirrorStatus?.running
                                    ? 'bg-sky-400 animate-pulse'
                                    : 'bg-emerald-400'
                                }`}
                              />
                              <span>{mirrorStatus?.running ? '同步中' : '在线'}</span>
                            </span>
                          </div>
                          <div className="flex flex-wrap items-center gap-2 text-[11px] font-mono-num text-[#8794AC]">
                            <span>{dockerPlatformLabel}</span>
                            {mirrorStatus?.lastSyncAt && (
                              <span>· 最近活动 {formatRelativeTime(mirrorStatus.lastSyncAt)}</span>
                            )}
                            {mirrorStatus?.localEnv && (
                              <span
                                className={`px-1.5 py-0.2 rounded border text-[10px] font-sans ${
                                  mirrorStatus.localEnv.pythonExists
                                    ? 'bg-emerald-500/10 border-emerald-400/30 text-emerald-200'
                                    : 'bg-slate-500/12 border-slate-400/25 text-slate-300'
                                }`}
                              >
                                {mirrorStatus.localEnv.pythonExists
                                  ? 'Python 已就绪'
                                  : 'Python 未检测'}
                              </span>
                            )}
                          </div>
                        </div>
                      </div>
                      <button
                        type="button"
                        onClick={() => void loadMirrorTab()}
                        className="h-8 px-3 rounded-lg bg-[#1A202D] hover:bg-[#232C3E] border border-[#2D3648] text-[11.5px] text-[#C5D2E8] hover:text-white inline-flex items-center gap-1.5 cursor-pointer shrink-0"
                      >
                        <RefreshCw className={`w-3.5 h-3.5 ${mirrorLoading ? 'animate-spin' : ''}`} />
                        <span>刷新状态</span>
                      </button>
                    </div>

                    {/* Container Mounts & Scale */}
                    <div className="grid grid-cols-1 lg:grid-cols-[minmax(0,1.15fr)_minmax(0,1fr)] gap-3">
                      <div className="min-w-0 rounded-lg bg-[#0F1218] border border-[#222938] p-3 space-y-2">
                        <div className="text-[10.5px] font-semibold uppercase tracking-wider text-[#7A869E]">
                          容器存储挂载
                        </div>
                        <div className="space-y-1.5">
                          <div className="flex items-center justify-between gap-2 px-2.5 py-1.5 rounded-md bg-[#141923] border border-[#222A3A]">
                            <span className="text-[11px] text-[#94A1B8] shrink-0">仓库目录</span>
                            <div className="flex items-center gap-2 min-w-0">
                              <code className="text-[11.5px] font-mono-num text-[#E4ECF8] truncate">
                                {dockerVaultRoot}
                              </code>
                              <span
                                className={`px-1.5 py-0.2 rounded border text-[9.5px] shrink-0 ${
                                  mirrorStatus?.localEnv?.vaultRootExists === false
                                    ? 'bg-amber-500/15 border-amber-400/35 text-amber-200'
                                    : 'bg-emerald-500/15 border-emerald-400/35 text-emerald-200'
                                }`}
                              >
                                {mirrorStatus?.localEnv?.vaultRootExists === false ? '未就绪' : '已就绪'}
                              </span>
                            </div>
                          </div>
                          <div className="flex items-center justify-between gap-2 px-2.5 py-1.5 rounded-md bg-[#141923] border border-[#222A3A]">
                            <span className="text-[11px] text-[#94A1B8] shrink-0">模型目录</span>
                            <div className="flex items-center gap-2 min-w-0">
                              <code className="text-[11.5px] font-mono-num text-[#E4ECF8] truncate">
                                {dockerWorkspaceRoot}
                              </code>
                              <span
                                className={`px-1.5 py-0.2 rounded border text-[9.5px] shrink-0 ${
                                  mirrorStatus?.localEnv?.workspaceRootExists === false
                                    ? 'bg-amber-500/15 border-amber-400/35 text-amber-200'
                                    : 'bg-emerald-500/15 border-emerald-400/35 text-emerald-200'
                                }`}
                              >
                                {mirrorStatus?.localEnv?.workspaceRootExists === false ? '未就绪' : '已就绪'}
                              </span>
                            </div>
                          </div>
                        </div>
                      </div>

                      <div className="min-w-0 grid grid-cols-2 sm:grid-cols-4 lg:grid-cols-2 gap-2">
                        <div className="rounded-lg bg-[#0F1218] border border-[#222938] px-3 py-2">
                          <div className="text-[10.5px] text-[#7F899E]">已托管对象块</div>
                          <div className="font-mono-num text-[17px] font-semibold text-white mt-0.5">
                            {mirrorStatus?.cachedBlobs ?? 0}
                          </div>
                        </div>
                        <div className="rounded-lg bg-[#0F1218] border border-[#222938] px-3 py-2">
                          <div className="text-[10.5px] text-[#7F899E]">实占容量</div>
                          <div className="font-mono-num text-[17px] font-semibold text-[#9DD3FF] mt-0.5">
                            {formatBytes(mirrorStatus?.cacheBytes ?? 0)}
                          </div>
                        </div>
                        <div className="rounded-lg bg-[#0F1218] border border-[#222938] px-3 py-2">
                          <div className="text-[10.5px] text-[#7F899E]">SQL 技能库总数</div>
                          <div className="font-mono-num text-[17px] font-semibold text-emerald-300 mt-0.5">
                            {mirrorStatus?.skillSyncSummary?.totalSkills ?? 0}
                          </div>
                        </div>
                        <div className="rounded-lg bg-[#0F1218] border border-[#222938] px-3 py-2">
                          <div className="text-[10.5px] text-[#7F899E]">待完成占位上传</div>
                          <div className="font-mono-num text-[17px] font-semibold text-amber-300 mt-0.5">
                            {mirrorStatus?.pendingPlaceholders ?? placeholders.length}
                          </div>
                        </div>
                      </div>
                    </div>

                    {/* Server Access Address Chips */}
                    <div className="flex flex-wrap items-center gap-2 pt-1 border-t border-[#202735]">
                      <span className="text-[11px] text-[#8A96AC] shrink-0">服务端接入地址：</span>
                      <div className="inline-flex items-center gap-2 px-2.5 py-1 rounded-lg bg-[#0F1218] border border-[#242D3E] max-w-full">
                        <span className="text-[10.5px] text-[#7B879E] shrink-0">服务</span>
                        <code className="text-[11.5px] font-mono-num text-[#DCE4F2] truncate">
                          {dockerOrigin}
                        </code>
                        <CopyButton
                          text={dockerOrigin}
                          label="复制"
                          onCopied={() => notify('success', '已复制服务地址')}
                        />
                      </div>
                      <div className="inline-flex items-center gap-2 px-2.5 py-1 rounded-lg bg-[#0F1218] border border-[#242D3E] max-w-full">
                        <span className="text-[10.5px] text-[#7B879E] shrink-0">URL MCP</span>
                        <code className="text-[11.5px] font-mono-num text-[#9FD0FF] truncate">
                          {`${dockerOrigin}/mcp`}
                        </code>
                        <CopyButton
                          text={`${dockerOrigin}/mcp`}
                          label="复制"
                          onCopied={() => notify('success', '已复制 URL MCP 地址')}
                        />
                      </div>
                    </div>

                    {/* Collapsed Advanced: Node Name Only */}
                    <div className="pt-1 border-t border-[#202735]">
                      <button
                        type="button"
                        data-testid="mirror-docker-advanced-toggle"
                        onClick={() => setShowDockerAdvanced((v) => !v)}
                        className="inline-flex items-center gap-1 text-[11px] text-[#8EA5CE] hover:text-white cursor-pointer"
                      >
                        {showDockerAdvanced ? (
                          <ChevronDown className="w-3.5 h-3.5" />
                        ) : (
                          <ChevronRight className="w-3.5 h-3.5" />
                        )}
                        <span>高级：服务端节点标识</span>
                      </button>
                      {showDockerAdvanced && (
                        <form
                          onSubmit={(e) => void handleSaveDockerNodeName(e)}
                          className="mt-2.5 flex flex-wrap items-end gap-2.5 max-w-md"
                        >
                          <label className="flex-1 min-w-[200px] space-y-1 text-[11px] text-[#9BA6BC]">
                            <span>节点名称 (nodeName)</span>
                            <input
                              type="text"
                              autoComplete="off"
                              data-testid="mirror-docker-nodename-input"
                              value={mirrorConfig.nodeName}
                              onChange={(e) => {
                                mirrorConfigDirtyRef.current = true;
                                setMirrorConfig((prev) => ({ ...prev, nodeName: e.target.value }));
                              }}
                              placeholder="vault-node"
                              className="w-full h-8 px-2.5 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white font-mono-num focus:outline-none focus:border-[#4F8CFF]"
                            />
                          </label>
                          <button
                            type="submit"
                            disabled={savingMirror}
                            className="h-8 px-3 rounded-lg bg-[#24437A] hover:bg-[#2E5496] disabled:opacity-50 border border-[#4572BF] text-[11.5px] font-medium text-[#E0ECFF] inline-flex items-center gap-1.5 cursor-pointer"
                          >
                            {savingMirror ? (
                              <Loader2 className="w-3.5 h-3.5 animate-spin" />
                            ) : (
                              <Save className="w-3.5 h-3.5" />
                            )}
                            <span>保存节点名</span>
                          </button>
                        </form>
                      )}
                    </div>
                  </div>

                  {/* Cluster Known Nodes Overview Card */}
                  <div
                    data-testid="mirror-docker-nodes-card"
                    className="min-w-0 overflow-hidden rounded-xl bg-[#14171D] border border-[#242B38] p-4 space-y-3"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex items-center gap-2">
                        <HardDrive className="w-4 h-4 text-emerald-300" />
                        <h2 className="text-[13px] font-semibold text-white">
                          集群全部节点 ({dockerNodes.length})
                        </h2>
                      </div>
                      <button
                        type="button"
                        onClick={() => void loadMirrorTab()}
                        className="h-7 px-2 rounded-lg bg-[#1A202D] hover:bg-[#232C3E] text-[11px] text-[#AEB9CE] hover:text-white inline-flex items-center gap-1 cursor-pointer"
                      >
                        <RefreshCw className={`w-3 h-3 ${mirrorLoading ? 'animate-spin' : ''}`} />
                        <span>刷新节点</span>
                      </button>
                    </div>

                    <div className="space-y-2">
                      {dockerNodes.map((node) => {
                        const role = mirrorRoleMeta(node.mode);
                        const envParts = [
                          [node.platform, node.arch].filter(Boolean).join(' '),
                          node.version || null,
                        ].filter(Boolean);
                        return (
                          <div
                            key={node.nodeId}
                            data-testid={`mirror-node-row-${node.nodeId}`}
                            className="min-w-0 overflow-hidden rounded-lg bg-[#0F1218] border border-[#222938] px-3 py-2.5 flex flex-wrap items-center justify-between gap-3"
                          >
                            <div className="min-w-0 space-y-1 flex-1">
                              <div className="flex flex-wrap items-center gap-2">
                                <span
                                  className={`w-2 h-2 rounded-full shrink-0 ${
                                    node.online ? 'bg-emerald-400' : 'bg-slate-500'
                                  }`}
                                />
                                <span className="max-w-full text-[12.5px] font-semibold text-white truncate">
                                  {node.nodeName}
                                </span>
                                <span
                                  className={`px-1.5 py-0.2 rounded-full border text-[10px] font-medium ${role.cls}`}
                                >
                                  {role.label}
                                </span>
                                {node.isSelf && (
                                  <span className="px-1.5 py-0.2 rounded-full bg-sky-500/15 border border-sky-400/35 text-[10px] font-medium text-sky-200">
                                    本机
                                  </span>
                                )}
                                <span
                                  className={`px-1.5 py-0.2 rounded-full border text-[10px] font-medium ${
                                    node.online
                                      ? 'bg-emerald-500/12 border-emerald-400/35 text-emerald-200'
                                      : 'bg-slate-500/12 border-slate-400/30 text-slate-300'
                                  }`}
                                >
                                  {node.online ? '在线' : '离线'}
                                </span>
                              </div>

                              <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] font-mono-num text-[#8794AC]">
                                {envParts.length > 0 && <span>{envParts.join(' · ')}</span>}
                                {node.cacheBytes != null && (
                                  <span>缓存 {formatBytes(node.cacheBytes)}</span>
                                )}
                                {node.pendingPlaceholders != null && node.pendingPlaceholders > 0 && (
                                  <span className="text-amber-300">
                                    待上传 {node.pendingPlaceholders}
                                  </span>
                                )}
                                {node.lastSeenAt && (
                                  <span>活跃 {formatRelativeTime(node.lastSeenAt)}</span>
                                )}
                                {node.lastSyncAt && (
                                  <span>同步 {formatRelativeTime(node.lastSyncAt)}</span>
                                )}
                                {node.lastAction && (
                                  <span className="min-w-0 max-w-full font-sans text-[#A6B4CD] break-all [overflow-wrap:anywhere]">
                                    {node.lastAction}
                                  </span>
                                )}
                              </div>
                            </div>

                            {!node.isSelf && (
                              <button
                                type="button"
                                data-testid={`mirror-node-remove-${node.nodeId}`}
                                disabled={removingNodeId === node.nodeId}
                                onClick={() => void handleRemoveKnownNode(node)}
                                title={`移除节点 ${node.nodeName}`}
                                aria-label={`移除节点 ${node.nodeName}`}
                                className="h-7 w-7 rounded-lg bg-rose-500/12 hover:bg-rose-500/25 border border-rose-400/30 disabled:opacity-45 text-rose-200 inline-flex items-center justify-center cursor-pointer shrink-0 transition"
                              >
                                {removingNodeId === node.nodeId ? (
                                  <Loader2 className="w-3.5 h-3.5 animate-spin" />
                                ) : (
                                  <Trash2 className="w-3.5 h-3.5" />
                                )}
                              </button>
                            )}
                          </div>
                        );
                      })}
                    </div>
                  </div>

                  {/* NAS Latency & Bandwidth Speedtest Card */}
                  <div
                    data-testid="mirror-speedtest-card"
                    className="rounded-xl bg-[#14171D] border border-[#242B38] p-4 space-y-3"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex items-center gap-2">
                        <Gauge className="w-4 h-4 text-[#5AB8FF]" />
                        <div>
                          <h2 className="text-[13px] font-semibold text-white">NAS 延迟与带宽检测</h2>
                          <p className="text-[11px] text-[#7E899E]">
                            直接从当前浏览器探测本 NAS 节点的延迟与上下行吞吐
                          </p>
                        </div>
                      </div>
                      <button
                        type="button"
                        data-testid="mirror-run-speedtest-btn"
                        disabled={speedtestingMirror}
                        onClick={() => void handleRunMirrorSpeedtest()}
                        className="h-8 px-3.5 rounded-lg bg-[#1D324D] hover:bg-[#264266] disabled:opacity-50 border border-[#355A8A] text-[12px] font-medium text-[#B9DBFF] inline-flex items-center gap-1.5 cursor-pointer"
                      >
                        {speedtestingMirror ? (
                          <Loader2 className="w-3.5 h-3.5 animate-spin" />
                        ) : (
                          <Gauge className="w-3.5 h-3.5 text-[#5AB8FF]" />
                        )}
                        <span>{speedtestingMirror ? '正在测速…' : '立即测速'}</span>
                      </button>
                    </div>

                    {mirrorSpeedtestResult && (
                      <NasSpeedtestResultCard result={mirrorSpeedtestResult} />
                    )}
                  </div>

                  {/* Placeholder Upload Queue & Recent Logs */}
                  <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
                    <div className="min-w-0 overflow-hidden rounded-xl bg-[#14171D] border border-[#242B38] p-4 space-y-2.5">
                      <div className="flex items-center justify-between">
                        <h2 className="text-[13px] font-semibold text-white">
                          占位上传队列 ({placeholders.length})
                        </h2>
                        <button
                          type="button"
                          onClick={() => void loadMirrorTab()}
                          className="h-7 px-2 rounded-lg bg-[#1A202D] hover:bg-[#232C3E] text-[11px] text-[#AEB9CE] hover:text-white inline-flex items-center gap-1 cursor-pointer"
                        >
                          <RefreshCw className={`w-3 h-3 ${mirrorLoading ? 'animate-spin' : ''}`} />
                          <span>刷新</span>
                        </button>
                      </div>
                      {placeholders.length === 0 ? (
                        <div className="text-[12px] text-[#788296] py-3">
                          当前无待上传占位提交。
                        </div>
                      ) : (
                        <div className="space-y-2">
                          {placeholders.map((ph) => {
                            const pct =
                              ph.totalBytes > 0
                                ? Math.min(100, Math.round((ph.uploadedBytes / ph.totalBytes) * 100))
                                : ph.totalFiles > 0
                                  ? Math.min(100, Math.round((ph.uploadedFiles / ph.totalFiles) * 100))
                                  : 0;
                            return (
                              <div
                                key={ph.commitId}
                                data-testid={`placeholder-item-${ph.commitId}`}
                                className="min-w-0 overflow-hidden p-3 rounded-xl bg-[#0F1218] border border-amber-400/30 space-y-1.5"
                              >
                                <div className="flex items-start justify-between gap-2">
                                  <div className="min-w-0 flex-1">
                                    <div className="text-[12px] font-semibold text-white truncate">
                                      {ph.characterName} / {ph.variantName} · {ph.versionLabel}
                                    </div>
                                    <div className="text-[10.5px] font-mono-num text-[#8792A8] truncate">
                                      {ph.branchName} · 来源 {ph.originNodeName || ph.originNodeId}
                                    </div>
                                  </div>
                                  <button
                                    type="button"
                                    disabled={cancelingCommitId === ph.commitId}
                                    onClick={() => void handleCancelPlaceholder(ph.commitId)}
                                    className="h-6 px-2 rounded bg-rose-500/15 hover:bg-rose-500/25 border border-rose-400/35 text-[10.5px] text-rose-200 cursor-pointer shrink-0"
                                  >
                                    取消占位
                                  </button>
                                </div>
                                <div className="flex flex-wrap items-center justify-between gap-x-2 gap-y-0.5 text-[10.5px] font-mono-num text-amber-200">
                                  <span>
                                    {ph.syncState === 'uploading' ? `上传中 ${pct}%` : '待上传占位'} (
                                    {ph.uploadedFiles}/{ph.totalFiles})
                                  </span>
                                  <span>
                                    {formatBytes(ph.uploadedBytes)} / {formatBytes(ph.totalBytes)}
                                  </span>
                                </div>
                                <div className="h-1.5 rounded-full bg-[#191F2C] overflow-hidden">
                                  <div
                                    className={`h-full ${
                                      ph.syncState === 'uploading'
                                        ? 'bg-sky-400 animate-pulse'
                                        : 'bg-amber-400'
                                    }`}
                                    style={{ width: `${pct}%` }}
                                  />
                                </div>
                              </div>
                            );
                          })}
                        </div>
                      )}
                    </div>

                    <div className="min-w-0 overflow-hidden rounded-xl bg-[#14171D] border border-[#242B38] p-4 space-y-2">
                      <h2 className="text-[13px] font-semibold text-white">最近同步日志</h2>
                      {!mirrorStatus?.recentLog?.length ? (
                        <div className="text-[12px] text-[#788296] py-2">暂无同步日志。</div>
                      ) : (
                        <div className="max-h-[260px] overflow-y-auto space-y-1.5">
                          {mirrorStatus.recentLog.map((entry, idx) => (
                            <div
                              key={`${entry.timestamp}-${idx}`}
                              className="px-2.5 py-1.5 rounded-lg bg-[#0F1218] border border-[#202735] text-[11px] flex items-start gap-2"
                            >
                              <span
                                className={`shrink-0 font-mono-num text-[10px] ${
                                  entry.level === 'error'
                                    ? 'text-rose-300'
                                    : entry.level === 'warn'
                                      ? 'text-amber-300'
                                      : 'text-emerald-300'
                                }`}
                              >
                                {entry.level.toUpperCase()}
                              </span>
                              <span className="flex-1 min-w-0 text-[#CBD5E8] break-all [overflow-wrap:anywhere]">
                                {entry.message}
                              </span>
                              <span className="text-[10px] font-mono-num text-[#6E788E] shrink-0">
                                {formatRelativeTime(entry.timestamp)}
                              </span>
                            </div>
                          ))}
                        </div>
                      )}
                    </div>
                  </div>
                </>
              ) : (
                <>
              {/* Local Working Directory & Software Environment Card */}
              <div
                data-testid="mirror-local-storage-card"
                className="min-w-0 overflow-hidden rounded-xl bg-[#14171D] border border-[#2A364B] p-4 space-y-3.5"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <FolderOpen className="w-4 h-4 text-[#6EA8FF]" />
                    <div>
                      <h2 className="text-[13px] font-semibold text-white">
                        {mirrorStatus?.runtimeMode === 'docker'
                          ? '本机镜像映射目录'
                          : '本机工作目录与软件环境'}
                      </h2>
                      <p className="text-[11px] text-[#7E899E]">
                        {mirrorStatus?.runtimeMode === 'docker'
                          ? '展示当前 NAS 容器内的数据挂载目录与工作区路径（只读）'
                          : '配置本机镜像缓存、工作区目录及外部 3D 软件位置，更改后持久化保存，重启桌面端依然生效'}
                      </p>
                    </div>
                  </div>
                  {mirrorStatus?.runtimeMode !== 'docker' && (
                    <div className="flex flex-wrap items-center gap-2">
                      <button
                        type="button"
                        data-testid="mirror-detect-software-btn"
                        disabled={detectingSoftware || savingLocalPaths}
                        onClick={() => void handleDetectSoftware()}
                        className="h-8 px-3 rounded-lg bg-[#1A2438] hover:bg-[#23314C] border border-[#32466B] disabled:opacity-50 text-[12px] font-medium text-[#BFD7FF] inline-flex items-center gap-1.5 cursor-pointer"
                      >
                        {detectingSoftware ? (
                          <Loader2 className="w-3.5 h-3.5 animate-spin" />
                        ) : (
                          <Sparkles className="w-3.5 h-3.5 text-[#6EA8FF]" />
                        )}
                        <span>{detectingSoftware ? '探测中…' : '自动探测本机软件'}</span>
                      </button>
                      <button
                        type="button"
                        data-testid="mirror-save-local-paths-btn"
                        disabled={savingLocalPaths}
                        onClick={() => void handleSaveLocalPaths()}
                        className="h-8 px-3.5 rounded-lg bg-[#24437A] hover:bg-[#2E5496] border border-[#4572BF] disabled:opacity-50 text-[12px] font-medium text-[#E0ECFF] inline-flex items-center gap-1.5 cursor-pointer"
                      >
                        {savingLocalPaths ? (
                          <Loader2 className="w-3.5 h-3.5 animate-spin" />
                        ) : (
                          <Save className="w-3.5 h-3.5" />
                        )}
                        <span>{savingLocalPaths ? '保存中…' : '保存本机目录与软件设置'}</span>
                      </button>
                    </div>
                  )}
                </div>

                <div className="grid grid-cols-1 md:grid-cols-2 items-end gap-3">
                  <label className="min-w-0 space-y-1 text-[11px] text-[#9BA6BC]">
                    <span className="flex items-center justify-between gap-2">
                      <span>镜像缓存仓库目录 (vaultRoot) · SQLite + 缩略图 + GLB</span>
                      {mirrorStatus?.localEnv && (
                        <span
                          className={`px-1.5 py-0.2 rounded border text-[9.5px] shrink-0 ${
                            mirrorStatus.localEnv.vaultRootExists
                              ? 'bg-emerald-500/15 border-emerald-400/35 text-emerald-200'
                              : 'bg-amber-500/15 border-amber-400/35 text-amber-200'
                          }`}
                        >
                          {mirrorStatus.localEnv.vaultRootExists ? '已就绪' : '将自动创建'}
                        </span>
                      )}
                    </span>
                    <input
                      type="text"
                      autoComplete="off"
                      data-testid="mirror-vault-root-input"
                      value={localVaultRootInput}
                      readOnly={mirrorStatus?.runtimeMode === 'docker'}
                      onChange={(e) => {
                        setLocalVaultRootInput(e.target.value);
                        localPathsDirtyRef.current = true;
                        setLocalPathsDirty(true);
                      }}
                      placeholder="例如：D:\MMD-Vault\.vault"
                      className="w-full h-8.5 px-2.5 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white font-mono-num read-only:opacity-75 focus:outline-none focus:border-[#4F8CFF]"
                    />
                  </label>
                  <label className="min-w-0 space-y-1 text-[11px] text-[#9BA6BC]">
                    <span className="flex items-center justify-between gap-2">
                      <span>工作区根目录 (workspaceRoot) · 模型工程 + 自动落盘技能</span>
                      {mirrorStatus?.localEnv && (
                        <span
                          className={`px-1.5 py-0.2 rounded border text-[9.5px] shrink-0 ${
                            mirrorStatus.localEnv.workspaceRootExists
                              ? 'bg-emerald-500/15 border-emerald-400/35 text-emerald-200'
                              : 'bg-amber-500/15 border-amber-400/35 text-amber-200'
                          }`}
                        >
                          {mirrorStatus.localEnv.workspaceRootExists ? '已就绪' : '将自动创建'}
                        </span>
                      )}
                    </span>
                    <input
                      type="text"
                      autoComplete="off"
                      data-testid="mirror-workspace-root-input"
                      value={localWorkspaceRootInput}
                      readOnly={mirrorStatus?.runtimeMode === 'docker'}
                      onChange={(e) => {
                        setLocalWorkspaceRootInput(e.target.value);
                        localPathsDirtyRef.current = true;
                        setLocalPathsDirty(true);
                      }}
                      placeholder="例如：D:\MMD-Workspace"
                      className="w-full h-8.5 px-2.5 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white font-mono-num read-only:opacity-75 focus:outline-none focus:border-[#4F8CFF]"
                    />
                  </label>
                </div>

                {mirrorStatus?.runtimeMode !== 'docker' && (
                  <>
                    <div className="pt-2 border-t border-[#222B3C] grid grid-cols-1 md:grid-cols-2 items-end gap-3">
                      {(
                        [
                          {
                            testId: 'mirror-blender-path-input',
                            label: 'Blender 路径 (blenderPath)',
                            value: localBlenderPathInput,
                            setValue: setLocalBlenderPathInput,
                            exists: mirrorStatus?.localEnv?.blenderExists,
                            placeholder: 'C:\\Program Files\\Blender Foundation\\Blender 4.3\\blender.exe',
                          },
                          {
                            testId: 'mirror-pmx-path-input',
                            label: 'PmxEditor 路径 (pmxEditorPath)',
                            value: localPmxPathInput,
                            setValue: setLocalPmxPathInput,
                            exists: mirrorStatus?.localEnv?.pmxEditorExists,
                            placeholder: 'D:\\Tools\\PmxEditor\\PmxEditor_x64.exe',
                          },
                          {
                            testId: 'mirror-md-path-input',
                            label: 'Marvelous Designer 路径 (mdPath)',
                            value: localMdPathInput,
                            setValue: setLocalMdPathInput,
                            exists: mirrorStatus?.localEnv?.mdExists,
                            placeholder: 'C:\\Program Files\\Marvelous Designer\\MarvelousDesigner.exe',
                          },
                          {
                            testId: 'mirror-python-path-input',
                            label: 'Python 路径 (pythonPath)',
                            value: localPythonPathInput,
                            setValue: setLocalPythonPathInput,
                            exists: mirrorStatus?.localEnv?.pythonExists,
                            placeholder: 'C:\\Users\\...\\Python311\\python.exe',
                          },
                        ] as const
                      ).map((field) => {
                        const configured = field.value.trim().length > 0;
                        const badgeText = !configured
                          ? '未配置'
                          : field.exists === true
                            ? '已找到'
                            : field.exists === false
                              ? '路径不存在'
                              : '已填写';
                        const badgeCls = !configured
                          ? 'bg-slate-500/15 border-slate-400/30 text-slate-300'
                          : field.exists === true
                            ? 'bg-emerald-500/15 border-emerald-400/35 text-emerald-200'
                            : field.exists === false
                              ? 'bg-rose-500/15 border-rose-400/35 text-rose-200'
                              : 'bg-sky-500/15 border-sky-400/35 text-sky-200';
                        return (
                          <label key={field.testId} className="min-w-0 space-y-1 text-[11px] text-[#9BA6BC]">
                            <span className="flex items-center justify-between gap-2">
                              <span>{field.label}</span>
                              <span
                                className={`px-1.5 py-0.2 rounded border text-[9.5px] shrink-0 ${badgeCls}`}
                              >
                                {badgeText}
                              </span>
                            </span>
                            <input
                              type="text"
                              data-testid={field.testId}
                              value={field.value}
                              onChange={(e) => {
                                field.setValue(e.target.value);
                                localPathsDirtyRef.current = true;
                                setLocalPathsDirty(true);
                              }}
                              placeholder={field.placeholder}
                              className="w-full h-8 px-2.5 rounded-lg bg-[#0E1116] border border-[#283040] text-[11.5px] text-white font-mono-num focus:outline-none focus:border-[#4F8CFF]"
                            />
                          </label>
                        );
                      })}
                    </div>

                    <div className="flex flex-wrap items-center gap-5 pt-1 text-[11.5px] text-[#CBD6EC]">
                      <label className="inline-flex items-center gap-2 cursor-pointer">
                        <input
                          type="checkbox"
                          data-testid="mirror-auto-safety-backup-toggle"
                          checked={localAutoSafetyBackup}
                          onChange={(e) => {
                            setLocalAutoSafetyBackup(e.target.checked);
                            localPathsDirtyRef.current = true;
                            setLocalPathsDirty(true);
                          }}
                          className="accent-emerald-400"
                        />
                        <span>自动安全备份 (autoSafetyBackup)</span>
                      </label>
                      <label className="inline-flex items-center gap-2 cursor-pointer">
                        <input
                          type="checkbox"
                          data-testid="mirror-auto-thumbnails-toggle"
                          checked={localAutoGenerateThumbnails}
                          onChange={(e) => {
                            setLocalAutoGenerateThumbnails(e.target.checked);
                            localPathsDirtyRef.current = true;
                            setLocalPathsDirty(true);
                          }}
                          className="accent-[#4F8CFF]"
                        />
                        <span>自动生成缩略图 (autoGenerateThumbnails)</span>
                      </label>
                    </div>
                  </>
                )}

                {(mirrorStatus?.skillTargetDirs?.length ?? 0) > 0 && (
                  <div className="flex flex-wrap items-center gap-1.5 text-[11px] text-[#97A6C2]">
                    <span className="shrink-0">自动落盘 AI 技能目录：</span>
                    {mirrorStatus!.skillTargetDirs!.map((dir) => (
                      <code
                        key={dir}
                        className="max-w-full px-2 py-0.5 rounded bg-[#0F131C] border border-[#273247] font-mono-num text-[10.5px] text-[#AFC8F5] break-all [overflow-wrap:anywhere]"
                      >
                        {dir}
                      </code>
                    ))}
                  </div>
                )}

                {localPathsDirty && mirrorStatus?.runtimeMode !== 'docker' && (
                  <div className="text-[11px] text-amber-200/90">
                    有未保存的目录或软件配置修改，请点击右上角「保存本机目录与软件设置」。
                  </div>
                )}
              </div>

              {/* Status Cards */}
              <div className="grid grid-cols-2 lg:grid-cols-4 gap-3">
                <div className="rounded-xl bg-[#14171D] border border-[#242B38] p-3.5 space-y-1">
                  <div className="text-[11px] text-[#7F899E]">当前节点状态</div>
                  <div className="text-[14px] font-semibold text-white flex items-center gap-1.5">
                    <span
                      className={`w-2 h-2 rounded-full ${
                        mirrorStatus?.running
                          ? 'bg-sky-400 animate-pulse'
                          : mirrorStatus?.enabled
                            ? 'bg-emerald-400'
                            : 'bg-slate-500'
                      }`}
                    />
                    <span className="truncate">
                      {mirrorStatus?.nodeName || mirrorConfig.nodeName || '未命名节点'}
                    </span>
                  </div>
                  <div className="text-[10.5px] font-mono-num text-[#7E899E]">
                    {mirrorStatus?.lastSyncAt
                      ? `上次同步 ${formatRelativeTime(mirrorStatus.lastSyncAt)}`
                      : '尚未同步'}
                  </div>
                </div>

                <div className="rounded-xl bg-[#14171D] border border-[#242B38] p-3.5 space-y-1">
                  <div className="text-[11px] text-[#7F899E]">待上传占位提交</div>
                  <div className="text-[20px] font-mono-num font-semibold text-amber-300">
                    {mirrorStatus?.pendingPlaceholders ?? placeholders.length}
                  </div>
                  <div className="text-[10.5px] text-[#7E899E]">占位快照保护中</div>
                </div>

                <div className="rounded-xl bg-[#14171D] border border-[#242B38] p-3.5 space-y-1">
                  <div className="text-[11px] text-[#7F899E]">远端元数据（Stub）</div>
                  <div className="text-[20px] font-mono-num font-semibold text-violet-300">
                    {mirrorStatus?.remoteStubs ?? 0}
                  </div>
                  <div className="text-[10.5px] text-[#7E899E]">
                    已固定 {mirrorStatus?.pinnedCount ?? pinTargets.length} 项
                  </div>
                </div>

                <div className="rounded-xl bg-[#14171D] border border-[#242B38] p-3.5 space-y-1.5">
                  <div className="flex items-center justify-between text-[11px] text-[#7F899E]">
                    <span>缓存占用</span>
                    <span className="font-mono-num">{cachePercent}%</span>
                  </div>
                  <div className="text-[13px] font-mono-num font-semibold text-white">
                    {formatBytes(mirrorStatus?.cacheBytes ?? 0)} /{' '}
                    {formatBytes(mirrorStatus?.maxCacheBytes ?? mirrorConfig.maxCacheBytes)}
                  </div>
                  <div className="h-1.5 rounded-full bg-[#0D1015] overflow-hidden">
                    <div
                      className={`h-full ${
                        cachePercent >= 90 ? 'bg-rose-400' : cachePercent >= 75 ? 'bg-amber-400' : 'bg-[#4F8CFF]'
                      }`}
                      style={{ width: `${cachePercent}%` }}
                    />
                  </div>
                </div>
              </div>

              {/* Quick Sync Action Bar */}
              <div className="rounded-xl bg-[#14171D] border border-[#242B38] p-3.5 flex flex-wrap items-center justify-between gap-2">
                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    disabled={syncingMirror}
                    onClick={() => void handleTriggerSync('both')}
                    className="h-8.5 px-3.5 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-50 text-[12px] font-semibold text-white inline-flex items-center gap-1.5 cursor-pointer"
                  >
                    <RefreshCw className={`w-3.5 h-3.5 ${syncingMirror ? 'animate-spin' : ''}`} />
                    <span>立即双向同步</span>
                  </button>
                  <button
                    type="button"
                    disabled={syncingMirror}
                    onClick={() => void handleTriggerSync('skills')}
                    className="h-8.5 px-3 rounded-lg bg-[#1D283D] hover:bg-[#273652] border border-[#324669] disabled:opacity-50 text-[12px] font-medium text-[#CFE0FF] inline-flex items-center gap-1.5 cursor-pointer"
                  >
                    <BookOpen className="w-3.5 h-3.5" />
                    <span>仅同步技能</span>
                  </button>
                </div>
                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    disabled={evictingMirror}
                    onClick={() => void handleEvictCache(true)}
                    className="h-8.5 px-3 rounded-lg bg-[#1A202D] hover:bg-[#232B3D] border border-[#2F394D] text-[12px] text-[#C8D4EA] cursor-pointer"
                  >
                    Dry-Run 预览
                  </button>
                  <button
                    type="button"
                    disabled={evictingMirror}
                    onClick={() => void handleEvictCache(false)}
                    className="h-8.5 px-3 rounded-lg bg-amber-500/15 hover:bg-amber-500/25 border border-amber-400/40 disabled:opacity-50 text-[12px] font-medium text-amber-200 inline-flex items-center gap-1.5 cursor-pointer"
                  >
                    <HardDrive className="w-3.5 h-3.5" />
                    <span>释放未固定缓存</span>
                  </button>
                  {!isTauriRuntime() && onOpenClientDownload && (
                    <button
                      type="button"
                      data-testid="mirror-client-download-btn"
                      onClick={onOpenClientDownload}
                      className="h-8.5 px-3 rounded-lg bg-[#172338] hover:bg-[#20304C] border border-[#304973] text-[12px] font-medium text-[#B7D2FF] inline-flex items-center gap-1.5 cursor-pointer"
                    >
                      <MonitorDown className="w-3.5 h-3.5" />
                      <span>下载 Windows 桌面客户端</span>
                    </button>
                  )}
                </div>
              </div>

              {/* NAS Latency & Bandwidth Speedtest Card */}
              <div
                data-testid="mirror-speedtest-card"
                className="rounded-xl bg-[#14171D] border border-[#242B38] p-4 space-y-3"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <Gauge className="w-4 h-4 text-[#5AB8FF]" />
                    <div>
                      <h2 className="text-[13px] font-semibold text-white">NAS 延迟与带宽检测</h2>
                      <p className="text-[11px] text-[#7E899E]">
                        {mirrorConfig.mode !== 'primary' && mirrorConfig.remoteUrl.trim()
                          ? '通过本节点探测远端 NAS 的 RTT 抖动与上下行吞吐（零磁盘开销）'
                          : '直接从当前浏览器探测本 NAS 节点的延迟与上下行吞吐'}
                      </p>
                    </div>
                  </div>
                  <button
                    type="button"
                    data-testid="mirror-run-speedtest-btn"
                    disabled={speedtestingMirror}
                    onClick={() => void handleRunMirrorSpeedtest()}
                    className="h-8 px-3.5 rounded-lg bg-[#1D324D] hover:bg-[#264266] disabled:opacity-50 border border-[#355A8A] text-[12px] font-medium text-[#B9DBFF] inline-flex items-center gap-1.5 cursor-pointer"
                  >
                    {speedtestingMirror ? (
                      <Loader2 className="w-3.5 h-3.5 animate-spin" />
                    ) : (
                      <Gauge className="w-3.5 h-3.5 text-[#5AB8FF]" />
                    )}
                    <span>{speedtestingMirror ? '正在测速…' : '立即测速'}</span>
                  </button>
                </div>

                {mirrorSpeedtestResult && (
                  <NasSpeedtestResultCard
                    result={mirrorSpeedtestResult}
                    currentUploadMode={uploadMode}
                    applyButtonLabel="采纳推荐配置"
                    onApplyRecommended={handleApplySpeedtestRecommendation}
                  />
                )}
              </div>

              {lastEvictResult && (
                <div className="p-3 rounded-xl bg-[#10151E] border border-[#2B374C] text-[11.5px] font-mono-num text-[#BBD0F5]">
                  {lastEvictResult.dryRun ? '[预览] ' : '[已执行] '}
                  清理对象 {lastEvictResult.evictedBlobs} · 分块 {lastEvictResult.evictedChunks} · 降级为元数据{' '}
                  {lastEvictResult.demotedCommits} 个提交 · 释放 {formatBytes(lastEvictResult.freedBytes)} · 剩余{' '}
                  {formatBytes(lastEvictResult.remainingCacheBytes)}
                </div>
              )}

              <div
                data-testid="mirror-config-logs-grid"
                className="grid grid-cols-1 xl:grid-cols-[minmax(0,1.2fr)_minmax(0,1fr)] gap-4"
              >
                {/* Config Form */}
                <form
                  data-testid="mirror-config-form"
                  onSubmit={(e) => void handleSaveMirrorConfig(e)}
                  className="min-w-0 rounded-xl bg-[#14171D] border border-[#242B38] p-4 space-y-3.5"
                >
                  <div className="flex items-center justify-between">
                    <h2 className="text-[13px] font-semibold text-white flex items-center gap-1.5">
                      <Database className="w-4 h-4 text-[#5E9BFF]" />
                      <span>节点与同步策略配置</span>
                    </h2>
                    <label className="flex items-center gap-2 text-[12px] text-[#DCE4F2] cursor-pointer">
                      <input
                        type="checkbox"
                        checked={mirrorConfig.enabled}
                        onChange={(e) => {
                          mirrorConfigDirtyRef.current = true;
                          setMirrorConfig((prev) => ({ ...prev, enabled: e.target.checked }));
                        }}
                        className="accent-[#4F8CFF]"
                      />
                      <span>启用镜像同步</span>
                    </label>
                  </div>

                  <div className="grid grid-cols-1 md:grid-cols-2 gap-2.5">
                    <label className="min-w-0 space-y-1 text-[11px] text-[#9BA6BC]">
                      <span>节点名称 (nodeName)</span>
                      <input
                        type="text"
                        autoComplete="off"
                        value={mirrorConfig.nodeName}
                        onChange={(e) => {
                          mirrorConfigDirtyRef.current = true;
                          setMirrorConfig((prev) => ({ ...prev, nodeName: e.target.value }));
                        }}
                        placeholder="例：studio-win / home-nas"
                        className="w-full h-8 px-2.5 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white"
                      />
                    </label>
                    <label className="min-w-0 space-y-1 text-[11px] text-[#9BA6BC]">
                      <span>节点角色 (mode)</span>
                      <select
                        value={mirrorConfig.mode}
                        onChange={(e) => {
                          mirrorConfigDirtyRef.current = true;
                          setMirrorConfig((prev) => ({
                            ...prev,
                            mode: e.target.value as EdgeMirrorMode,
                          }));
                        }}
                        className="w-full h-8 px-2 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white"
                      >
                        <option value="standalone">standalone（独立节点）</option>
                        <option value="primary">primary（主 NAS）</option>
                        <option value="edge_mirror">edge_mirror（边缘镜像）</option>
                      </select>
                    </label>
                  </div>

                  <div className="grid grid-cols-1 md:grid-cols-2 items-end gap-2.5">
                    <label className="min-w-0 space-y-1 text-[11px] text-[#9BA6BC]">
                      <span>远端 NAS URL</span>
                      <input
                        type="text"
                        autoComplete="off"
                        value={mirrorConfig.remoteUrl}
                        onChange={(e) => {
                          mirrorConfigDirtyRef.current = true;
                          setMirrorConfig((prev) => ({ ...prev, remoteUrl: e.target.value }));
                        }}
                        placeholder="http://192.168.31.77:17420"
                        className="w-full h-8 px-2.5 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white font-mono-num"
                      />
                    </label>
                    <label className="min-w-0 space-y-1 text-[11px] text-[#9BA6BC]">
                      <span>
                        远端 Token{' '}
                        {mirrorConfig.remoteTokenSet && !clearToken ? (
                          <span className="text-emerald-300 font-mono-num">
                            （已保存 {mirrorConfig.remoteTokenMask || '****'}）
                          </span>
                        ) : !clearToken &&
                          (mirrorConfig.remoteSessionActive ||
                            mirrorConfig.inheritedRemoteTokenSet) ? (
                          <span
                            data-testid="mirror-inherited-auth-badge"
                            className="text-emerald-300 font-medium"
                          >
                            （已继承本机 NAS 登录态 / API Token）
                          </span>
                        ) : null}
                      </span>
                      <input
                        type="password"
                        autoComplete="new-password"
                        value={tokenInput}
                        disabled={clearToken}
                        onChange={(e) => {
                          mirrorConfigDirtyRef.current = true;
                          setTokenInput(e.target.value);
                        }}
                        placeholder="留空则保持现有 Token 不变"
                        className="w-full h-8 px-2.5 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white disabled:opacity-50"
                      />
                    </label>
                  </div>

                  {mirrorConfig.remoteTokenSet && (
                    <label className="inline-flex items-center gap-1.5 text-[11px] text-[#9BA6BC] cursor-pointer">
                      <input
                        type="checkbox"
                        checked={clearToken}
                        onChange={(e) => {
                          mirrorConfigDirtyRef.current = true;
                          setClearToken(e.target.checked);
                        }}
                        className="accent-rose-400"
                      />
                      <span>清除已保存的远端 Token</span>
                    </label>
                  )}

                  {/* Optional Cloudflare Access Service Token */}
                  <div className="grid grid-cols-1 md:grid-cols-2 items-end gap-2.5">
                    <label className="min-w-0 space-y-1 text-[11px] text-[#9BA6BC]">
                      <span>CF-Access-Client-Id（可选）</span>
                      <input
                        type="text"
                        autoComplete="off"
                        value={cfClientIdInput}
                        onChange={(e) => {
                          mirrorConfigDirtyRef.current = true;
                          setCfClientIdInput(e.target.value);
                        }}
                        placeholder="Cloudflare Zero Trust Client ID"
                        data-testid="mirror-cf-id-input"
                        className="w-full h-8 px-2.5 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white font-mono-num"
                      />
                    </label>
                    <label className="min-w-0 space-y-1 text-[11px] text-[#9BA6BC]">
                      <span>
                        CF-Access-Client-Secret（可选）{' '}
                        {mirrorConfig.hasCfAccessSecret && !clearCfSecret && (
                          <span className="text-emerald-300 font-mono-num">
                            （已保存 {mirrorConfig.cfAccessClientSecretMask || '****'}）
                          </span>
                        )}
                      </span>
                      <input
                        type="password"
                        autoComplete="new-password"
                        value={cfSecretInput}
                        disabled={clearCfSecret}
                        onChange={(e) => {
                          mirrorConfigDirtyRef.current = true;
                          setCfSecretInput(e.target.value);
                        }}
                        placeholder="留空则保持现有 Secret 不变"
                        data-testid="mirror-cf-secret-input"
                        className="w-full h-8 px-2.5 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white disabled:opacity-50"
                      />
                    </label>
                  </div>
                  {mirrorConfig.hasCfAccessSecret && (
                    <label className="inline-flex items-center gap-1.5 text-[11px] text-[#9BA6BC] cursor-pointer">
                      <input
                        type="checkbox"
                        checked={clearCfSecret}
                        onChange={(e) => {
                          mirrorConfigDirtyRef.current = true;
                          setClearCfSecret(e.target.checked);
                        }}
                        className="accent-rose-400"
                      />
                      <span>清除已保存的 CF Access Secret</span>
                    </label>
                  )}

                  <div className="grid grid-cols-1 md:grid-cols-2 gap-2.5">
                    <label className="min-w-0 space-y-1 text-[11px] text-[#9BA6BC]">
                      <span>上传模式</span>
                      <select
                        value={uploadMode}
                        onChange={(e) => {
                          mirrorConfigDirtyRef.current = true;
                          setUploadMode(e.target.value as MirrorUploadMode);
                        }}
                        className="w-full h-8 px-2 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white"
                      >
                        <option value="placeholder_first">先在 NAS 建占位快照再后台同步</option>
                        <option value="direct">直接同步</option>
                      </select>
                    </label>
                    <label className="min-w-0 space-y-1 text-[11px] text-[#9BA6BC]">
                      <span>缓存上限 (GB)</span>
                      <input
                        type="number"
                        min={1}
                        step={1}
                        value={maxCacheGb}
                        onChange={(e) => {
                          mirrorConfigDirtyRef.current = true;
                          setMaxCacheGb(e.target.value);
                        }}
                        className="w-full h-8 px-2.5 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white font-mono-num"
                      />
                    </label>
                  </div>

                  <div className="grid grid-cols-1 md:grid-cols-2 gap-2.5">
                    <label className="min-w-0 space-y-1 text-[11px] text-[#9BA6BC]">
                      <span>同步方式</span>
                      <select
                        value={syncMode}
                        onChange={(e) => {
                          mirrorConfigDirtyRef.current = true;
                          setSyncMode(e.target.value as MirrorSyncMode);
                        }}
                        className="w-full h-8 px-2 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white"
                      >
                        <option value="manual">按需手动</option>
                        <option value="scheduled">定时同步</option>
                      </select>
                    </label>
                    <label className="min-w-0 space-y-1 text-[11px] text-[#9BA6BC]">
                      <span>定时间隔</span>
                      <select
                        value={
                          SYNC_INTERVAL_OPTIONS.includes(
                            mirrorConfig.syncIntervalMins as (typeof SYNC_INTERVAL_OPTIONS)[number],
                          )
                            ? mirrorConfig.syncIntervalMins
                            : 15
                        }
                        disabled={syncMode !== 'scheduled'}
                        onChange={(e) => {
                          mirrorConfigDirtyRef.current = true;
                          setMirrorConfig((prev) => ({
                            ...prev,
                            syncIntervalMins: Number(e.target.value),
                          }));
                        }}
                        className="w-full h-8 px-2 rounded-lg bg-[#0E1116] border border-[#283040] text-[12px] text-white disabled:opacity-50"
                      >
                        {SYNC_INTERVAL_OPTIONS.map((m) => (
                          <option key={m} value={m}>
                            每 {m} 分钟
                          </option>
                        ))}
                      </select>
                    </label>
                  </div>

                  <div className="flex flex-wrap items-center gap-4 text-[11.5px] text-[#CBD6EC]">
                    <label className="flex items-center gap-1.5 cursor-pointer">
                      <input
                        type="checkbox"
                        checked={mirrorConfig.autoHydrateOnDemand}
                        onChange={(e) => {
                          mirrorConfigDirtyRef.current = true;
                          setMirrorConfig((prev) => ({
                            ...prev,
                            autoHydrateOnDemand: e.target.checked,
                          }));
                        }}
                        className="accent-[#4F8CFF]"
                      />
                      <span>下载/预览时自动按需拉取本体</span>
                    </label>
                    <label className="flex items-center gap-1.5 cursor-pointer">
                      <input
                        type="checkbox"
                        checked={mirrorConfig.syncSkills}
                        onChange={(e) => {
                          mirrorConfigDirtyRef.current = true;
                          setMirrorConfig((prev) => ({ ...prev, syncSkills: e.target.checked }));
                        }}
                        className="accent-[#4F8CFF]"
                      />
                      <span>自动同步技能库</span>
                    </label>
                    <label className="flex items-center gap-1.5 cursor-pointer">
                      <input
                        type="checkbox"
                        checked={mirrorConfig.syncThumbnails}
                        onChange={(e) => {
                          mirrorConfigDirtyRef.current = true;
                          setMirrorConfig((prev) => ({
                            ...prev,
                            syncThumbnails: e.target.checked,
                          }));
                        }}
                        className="accent-[#4F8CFF]"
                      />
                      <span>同步缩略图</span>
                    </label>
                    <label className="flex items-center gap-1.5 cursor-pointer">
                      <input
                        type="checkbox"
                        checked={mirrorConfig.syncGlbPreviews}
                        onChange={(e) => {
                          mirrorConfigDirtyRef.current = true;
                          setMirrorConfig((prev) => ({
                            ...prev,
                            syncGlbPreviews: e.target.checked,
                          }));
                        }}
                        className="accent-[#4F8CFF]"
                      />
                      <span>同步 GLB 预览</span>
                    </label>
                    <label className="flex items-center gap-1.5 cursor-pointer">
                      <input
                        type="checkbox"
                        data-testid="mirror-sync-references-toggle"
                        checked={mirrorConfig.syncReferences}
                        onChange={(e) => {
                          mirrorConfigDirtyRef.current = true;
                          setMirrorConfig((prev) => ({
                            ...prev,
                            syncReferences: e.target.checked,
                          }));
                        }}
                        className="accent-[#4F8CFF]"
                      />
                      <span>缓存参考图到本地</span>
                    </label>
                  </div>

                  {mirrorConfig.syncSkills && (
                    <div className="p-2.5 rounded-lg bg-[#0F1218] border border-[#222938] space-y-1.5">
                      <div className="text-[11px] font-medium text-[#B7C4DC]">
                        目标 AI 技能目录
                      </div>
                      <div className="flex flex-wrap gap-2">
                        {skillSyncTargets.map((t, idx) => (
                          <label
                            key={t.client}
                            className="inline-flex items-center gap-1.5 px-2 py-1 rounded bg-[#151A24] border border-[#273144] text-[11px] text-[#CFD8EA] cursor-pointer"
                          >
                            <input
                              type="checkbox"
                              checked={t.enabled}
                              onChange={() => {
                                mirrorConfigDirtyRef.current = true;
                                setSkillSyncTargets((prev) =>
                                  prev.map((item, i) =>
                                    i === idx ? { ...item, enabled: !item.enabled } : item,
                                  ),
                                );
                              }}
                              className="accent-[#4F8CFF]"
                            />
                            <span className="font-mono-num">{t.client}</span>
                          </label>
                        ))}
                      </div>
                    </div>
                  )}

                  {/* Pinned Targets */}
                  <div className="p-2.5 rounded-lg bg-[#0F1218] border border-[#222938] space-y-2">
                    <div className="text-[11px] font-medium text-[#B7C4DC] flex items-center gap-1.5">
                      <Pin className="w-3.5 h-3.5 text-amber-300" />
                      <span>固定清单（pinnedTargets，LRU 永不淘汰）</span>
                    </div>
                    <div className="flex flex-wrap gap-1.5">
                      <input
                        type="text"
                        value={newPinAssetId}
                        onChange={(e) => setNewPinAssetId(e.target.value)}
                        placeholder="资产 ID（如 asset-taiho）"
                        className="flex-1 min-w-[140px] h-7 px-2 rounded bg-[#141821] border border-[#283142] text-[11px] text-white font-mono-num"
                      />
                      <input
                        type="text"
                        value={newPinBranch}
                        onChange={(e) => setNewPinBranch(e.target.value)}
                        placeholder="分支（可选，如 main）"
                        className="w-36 h-7 px-2 rounded bg-[#141821] border border-[#283142] text-[11px] text-white font-mono-num"
                      />
                      <button
                        type="button"
                        onClick={handleAddPinTarget}
                        className="h-7 px-2.5 rounded bg-[#202C42] hover:bg-[#2A3A57] text-[11px] text-[#CFE0FF] cursor-pointer"
                      >
                        添加固定
                      </button>
                    </div>
                    {pinTargets.length > 0 && (
                      <div className="flex flex-wrap gap-1.5">
                        {pinTargets.map((p, idx) => (
                          <span
                            key={`${p.assetId}-${p.branchName ?? ''}-${idx}`}
                            className="inline-flex items-center gap-1 px-2 py-0.5 rounded bg-amber-500/12 border border-amber-400/35 text-[10.5px] font-mono-num text-amber-200"
                          >
                            <span>
                              {p.assetId}
                              {p.branchName ? `:${p.branchName}` : ''}
                            </span>
                            <button
                              type="button"
                              onClick={() => {
                                mirrorConfigDirtyRef.current = true;
                                setPinTargets((prev) => prev.filter((_, i) => i !== idx));
                              }}
                              className="hover:text-white cursor-pointer"
                            >
                              <X className="w-3 h-3" />
                            </button>
                          </span>
                        ))}
                      </div>
                    )}
                  </div>

                  <div className="flex justify-end">
                    <button
                      type="submit"
                      disabled={savingMirror}
                      className="h-8.5 px-4 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-50 text-[12px] font-semibold text-white inline-flex items-center gap-1.5 cursor-pointer"
                    >
                      {savingMirror ? (
                        <Loader2 className="w-3.5 h-3.5 animate-spin" />
                      ) : (
                        <Save className="w-3.5 h-3.5" />
                      )}
                      <span>保存镜像配置</span>
                    </button>
                  </div>
                </form>

                {/* Right Column: Placeholder Upload Queue & Recent Logs */}
                <div data-testid="mirror-right-column" className="min-w-0 space-y-4">
                  <div className="min-w-0 overflow-hidden rounded-xl bg-[#14171D] border border-[#242B38] p-4 space-y-2.5">
                    <div className="flex items-center justify-between">
                      <h2 className="text-[13px] font-semibold text-white">
                        占位上传队列 ({placeholders.length})
                      </h2>
                      <button
                        type="button"
                        onClick={() => void loadMirrorTab()}
                        className="h-7 px-2 rounded-lg bg-[#1A202D] hover:bg-[#232C3E] text-[11px] text-[#AEB9CE] hover:text-white inline-flex items-center gap-1 cursor-pointer"
                      >
                        <RefreshCw className={`w-3 h-3 ${mirrorLoading ? 'animate-spin' : ''}`} />
                        <span>刷新</span>
                      </button>
                    </div>
                    {placeholders.length === 0 ? (
                      <div className="text-[12px] text-[#788296] py-3">
                        当前无待上传占位提交。
                      </div>
                    ) : (
                      <div className="space-y-2">
                        {placeholders.map((ph) => {
                          const pct =
                            ph.totalBytes > 0
                              ? Math.min(100, Math.round((ph.uploadedBytes / ph.totalBytes) * 100))
                              : ph.totalFiles > 0
                                ? Math.min(100, Math.round((ph.uploadedFiles / ph.totalFiles) * 100))
                                : 0;
                          return (
                            <div
                              key={ph.commitId}
                              data-testid={`placeholder-item-${ph.commitId}`}
                              className="min-w-0 overflow-hidden p-3 rounded-xl bg-[#0F1218] border border-amber-400/30 space-y-1.5"
                            >
                              <div className="flex items-start justify-between gap-2">
                                <div className="min-w-0 flex-1">
                                  <div className="text-[12px] font-semibold text-white truncate">
                                    {ph.characterName} / {ph.variantName} · {ph.versionLabel}
                                  </div>
                                  <div className="text-[10.5px] font-mono-num text-[#8792A8] truncate">
                                    {ph.branchName} · 来源 {ph.originNodeName || ph.originNodeId}
                                  </div>
                                </div>
                                <button
                                  type="button"
                                  disabled={cancelingCommitId === ph.commitId}
                                  onClick={() => void handleCancelPlaceholder(ph.commitId)}
                                  className="h-6 px-2 rounded bg-rose-500/15 hover:bg-rose-500/25 border border-rose-400/35 text-[10.5px] text-rose-200 cursor-pointer shrink-0"
                                >
                                  取消占位
                                </button>
                              </div>
                              <div className="flex flex-wrap items-center justify-between gap-x-2 gap-y-0.5 text-[10.5px] font-mono-num text-amber-200">
                                <span>
                                  {ph.syncState === 'uploading' ? `上传中 ${pct}%` : '待上传占位'} (
                                  {ph.uploadedFiles}/{ph.totalFiles})
                                </span>
                                <span>
                                  {formatBytes(ph.uploadedBytes)} / {formatBytes(ph.totalBytes)}
                                </span>
                              </div>
                              <div className="h-1.5 rounded-full bg-[#191F2C] overflow-hidden">
                                <div
                                  className={`h-full ${
                                    ph.syncState === 'uploading'
                                      ? 'bg-sky-400 animate-pulse'
                                      : 'bg-amber-400'
                                  }`}
                                  style={{ width: `${pct}%` }}
                                />
                              </div>
                            </div>
                          );
                        })}
                      </div>
                    )}
                  </div>

                  <div
                    data-testid="mirror-recent-log-card"
                    className="min-w-0 overflow-hidden rounded-xl bg-[#14171D] border border-[#242B38] p-4 space-y-2"
                  >
                    <h2 className="text-[13px] font-semibold text-white">最近同步日志</h2>
                    {!mirrorStatus?.recentLog?.length ? (
                      <div className="text-[12px] text-[#788296] py-2">暂无同步日志。</div>
                    ) : (
                      <div className="max-h-[260px] overflow-y-auto space-y-1.5">
                        {mirrorStatus.recentLog.map((entry, idx) => (
                          <div
                            key={`${entry.timestamp}-${idx}`}
                            className="px-2.5 py-1.5 rounded-lg bg-[#0F1218] border border-[#202735] text-[11px] flex items-start gap-2"
                          >
                            <span
                              className={`shrink-0 font-mono-num text-[10px] ${
                                entry.level === 'error'
                                  ? 'text-rose-300'
                                  : entry.level === 'warn'
                                    ? 'text-amber-300'
                                    : 'text-emerald-300'
                              }`}
                            >
                              {entry.level.toUpperCase()}
                            </span>
                            <span className="flex-1 min-w-0 text-[#CBD5E8] break-all [overflow-wrap:anywhere]">
                              {entry.message}
                            </span>
                            <span className="text-[10px] font-mono-num text-[#6E788E] shrink-0">
                              {formatRelativeTime(entry.timestamp)}
                            </span>
                          </div>
                        ))}
                      </div>
                    )}
                  </div>
                </div>
              </div>
                </>
              )}
            </div>
          </div>
        )}

        {/* ==================== SUBTAB 5: PE & BLENDER TOOLS ALIGN ==================== */}
        {subTab === 'tools' &&
          (mirrorStatusChecked ? (
            <ToolsAlignPanel
              isDockerServer={
                mirrorStatus ? mirrorStatus.runtimeMode === 'docker' : !isTauriRuntime()
              }
              liveTransfers={liveTransfers}
              onNotify={notify}
              onLocalConfigSaved={onLocalConfigSaved}
            />
          ) : (
            <div className="flex-1 flex items-center justify-center gap-2 text-[12px] text-[#7D879B]">
              <Loader2 className="w-4 h-4 animate-spin text-[#5E9BFF]" />
              <span>正在检查运行模式…</span>
            </div>
          ))}
      </div>
      <ModelPreviewLightbox
        open={lightboxOpen && Boolean(fileBlobUrl)}
        title={activeFilePath}
        subtitle={
          [
            selectedDetail?.skill.name || selectedDetail?.skill.slug,
            imageDimensions ? `${imageDimensions.width} × ${imageDimensions.height}` : null,
            activeFileEntry ? formatBytes(activeFileEntry.rawSize) : null,
            fileBlobMime || activeFileEntry?.mimeType || null,
          ]
            .filter(Boolean)
            .join(' · ') || undefined
        }
        images={lightboxImages}
        initialIndex={0}
        onClose={() => setLightboxOpen(false)}
      />
    </div>
  );
}

export default SkillsCollabView;
