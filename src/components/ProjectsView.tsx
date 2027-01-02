import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  ChevronRight,
  Clock,
  Download,
  ExternalLink,
  Eye,
  FolderKanban,
  FolderOpen,
  GitBranch,
  HardDrive,
  History,
  Link2,
  Loader2,
  Package,
  Pencil,
  Plus,
  RefreshCw,
  Search,
  Server,
  ShieldCheck,
  Trash2,
  Upload,
  X,
} from 'lucide-react';
import { collabApi, formatCfAccessError } from '../api/collabApi';
import { projectsApi, type ProjectScopeSource } from '../api/projectsApi';
import { ApiHttpError, vaultApi } from '../api/vaultApi';
import type { LiveTransferStatus, ToolBundleSummary } from '../types/collab';
import type {
  LibraryTreeResponse,
  ReferenceSetDto,
  VariantSummary,
} from '../types/models';
import type {
  CreateProjectRefInput,
  PackUploadProjectResult,
  ProjectDependencyReport,
  ProjectDetail,
  ProjectRefKind,
  ProjectRefTargetType,
  ProjectReferenceCheckItem,
  ProjectRestoreApplyResult,
  ProjectRestorePreview,
  ProjectRevisionDiff,
  ProjectStatus,
  ProjectSummary,
  PruneProjectRevisionsInput,
  PruneProjectRevisionsResult,
  RollbackProjectRevisionInput,
  UpdateProjectRevisionInput,
} from '../types/projects';
import { ProjectVersionTimeline } from './ProjectVersionTimeline';
import { formatBytes, formatRelativeTime, shortHash } from '../utils/format';

export interface ProjectsViewProps {
  library: LibraryTreeResponse;
  isDockerServer: boolean;
  liveTransfers?: LiveTransferStatus | null;
  onNotify?: (kind: 'success' | 'error' | 'info', title: string, detail?: string) => void;
  onJumpToVariant?: (variantId: string, commitId?: string | null) => void;
  onOpenFolder?: (localDir: string) => void;
}

const PROJECT_FILES_INITIAL_LIMIT = 200;
const PROJECT_FILES_LOAD_STEP = 500;
const PROJECT_FILES_LARGE_STEP = 2000;
const PROJECT_FILES_SHOW_ALL_CAP = 5000;

const PROJECT_STATUS_OPTIONS: Array<{ key: '' | ProjectStatus; label: string }> = [
  { key: '', label: '全部' },
  { key: 'planning', label: '规划中' },
  { key: 'in_progress', label: '制作中' },
  { key: 'rendering', label: '渲染中' },
  { key: 'completed', label: '已完结' },
  { key: 'archived', label: '已归档' },
];

const PROJECT_TYPE_PRESETS: Array<{ key: string; label: string }> = [
  { key: 'mmd_video', label: 'mmd_video' },
  { key: 'blender_scene', label: 'blender_scene' },
  { key: 'md_garment', label: 'md_garment' },
  { key: 'render_comp', label: 'render_comp' },
  { key: 'general', label: 'general' },
];

const REF_KIND_PRESETS = [
  'pmx',
  'blend',
  'vmd',
  'audio',
  'stage',
  'part',
  'reference',
  'tool_bundle',
  'external',
];

const REF_TARGET_TYPE_OPTIONS: Array<{ key: ProjectRefTargetType; label: string }> = [
  { key: 'asset', label: '仓库资产 (asset)' },
  { key: 'version', label: '指定版本 (version)' },
  { key: 'tool_bundle', label: '工具插件包 (tool_bundle)' },
  { key: 'reference_set', label: '参考图集 (reference_set)' },
  { key: 'external', label: '外部路径 / 自定义 (external)' },
];

function projectStatusMeta(status: string): { label: string; cls: string } {
  switch (status) {
    case 'planning':
      return {
        label: '规划中',
        cls: 'bg-slate-500/15 border-slate-400/35 text-slate-200',
      };
    case 'in_progress':
      return {
        label: '制作中',
        cls: 'bg-sky-500/15 border-sky-400/35 text-sky-200',
      };
    case 'rendering':
      return {
        label: '渲染中',
        cls: 'bg-amber-500/15 border-amber-400/35 text-amber-200',
      };
    case 'completed':
      return {
        label: '已完结',
        cls: 'bg-emerald-500/15 border-emerald-400/35 text-emerald-200',
      };
    case 'archived':
      return {
        label: '已归档',
        cls: 'bg-violet-500/15 border-violet-400/35 text-violet-200',
      };
    default:
      return {
        label: status || '未知',
        cls: 'bg-slate-500/15 border-slate-400/35 text-slate-200',
      };
  }
}

function depStatusMeta(status: string): { label: string; cls: string } {
  switch (status) {
    case 'ok':
      return {
        label: '一致',
        cls: 'bg-emerald-500/15 border-emerald-400/35 text-emerald-200',
      };
    case 'outdated':
      return {
        label: '有新版',
        cls: 'bg-amber-500/15 border-amber-400/35 text-amber-200',
      };
    case 'not_hydrated':
      return {
        label: '未缓存',
        cls: 'bg-sky-500/15 border-sky-400/35 text-sky-200',
      };
    case 'missing_metadata':
      return {
        label: '缺失',
        cls: 'bg-rose-500/15 border-rose-400/35 text-rose-200',
      };
    case 'external':
      return {
        label: '外部',
        cls: 'bg-slate-500/15 border-slate-400/35 text-slate-300',
      };
    default:
      return {
        label: status || '未检',
        cls: 'bg-slate-500/15 border-slate-400/35 text-slate-300',
      };
  }
}

function fileRoleMeta(role: string): { label: string; cls: string } {
  const key = (role || 'other').toLowerCase();
  switch (key) {
    case 'pmm':
    case 'emm':
      return { label: key.toUpperCase(), cls: 'bg-fuchsia-500/15 border-fuchsia-400/35 text-fuchsia-200' };
    case 'pmx':
    case 'pmd':
      return { label: key.toUpperCase(), cls: 'bg-sky-500/15 border-sky-400/35 text-sky-200' };
    case 'blend':
      return { label: 'BLEND', cls: 'bg-orange-500/15 border-orange-400/35 text-orange-200' };
    case 'zprj':
      return { label: 'ZPRJ', cls: 'bg-purple-500/15 border-purple-400/35 text-purple-200' };
    case 'vmd':
    case 'vpd':
      return { label: key.toUpperCase(), cls: 'bg-pink-500/15 border-pink-400/35 text-pink-200' };
    case 'audio':
      return { label: 'AUDIO', cls: 'bg-cyan-500/15 border-cyan-400/35 text-cyan-200' };
    case 'video':
      return { label: 'VIDEO', cls: 'bg-indigo-500/15 border-indigo-400/35 text-indigo-200' };
    case 'image':
      return { label: 'IMAGE', cls: 'bg-emerald-500/15 border-emerald-400/35 text-emerald-200' };
    case 'scene':
      return { label: 'SCENE', cls: 'bg-teal-500/15 border-teal-400/35 text-teal-200' };
    case 'script':
      return { label: 'SCRIPT', cls: 'bg-amber-500/15 border-amber-400/35 text-amber-200' };
    case 'doc':
      return { label: 'DOC', cls: 'bg-blue-500/15 border-blue-400/35 text-blue-200' };
    default:
      return { label: 'OTHER', cls: 'bg-slate-500/15 border-slate-400/30 text-slate-300' };
  }
}

function errMessage(err: unknown): string {
  const cfMsg = formatCfAccessError(err);
  if (cfMsg) return cfMsg;
  if (typeof err === 'string' && err.trim()) return err.trim();
  if (err instanceof ApiHttpError) return err.message;
  if (err instanceof Error) return err.message;
  return '操作失败，请稍后重试';
}

function isCancelledError(err: unknown): boolean {
  if (err instanceof ApiHttpError && err.errorCode === 'TASK_CANCELLED') {
    return true;
  }
  return /TASK_CANCELLED|已取消/.test(errMessage(err));
}

function parseTagsInput(raw: string): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const part of raw.split(/[,，]/)) {
    const t = part.trim();
    if (t && !seen.has(t)) {
      seen.add(t);
      out.push(t);
    }
  }
  return out;
}

export function ProjectsView({
  library,
  isDockerServer,
  liveTransfers = null,
  onNotify,
  onJumpToVariant,
  onOpenFolder,
}: ProjectsViewProps) {
  const onNotifyRef = useRef(onNotify);
  onNotifyRef.current = onNotify;

  const notify = useCallback(
    (kind: 'success' | 'error' | 'info', title: string, detail?: string) => {
      onNotifyRef.current?.(kind, title, detail);
    },
    [],
  );

  // ---------- Catalog & Filter State ----------
  const [scopeSource, setScopeSource] = useState<ProjectScopeSource>('active');
  const effectiveScope: ProjectScopeSource = isDockerServer ? 'active' : scopeSource;
  const [searchQuery, setSearchQuery] = useState('');
  const [statusFilter, setStatusFilter] = useState<'' | ProjectStatus>('');
  const [projects, setProjects] = useState<ProjectSummary[]>([]);
  const [projectsLoading, setProjectsLoading] = useState(false);
  const [projectsError, setProjectsError] = useState<string | null>(null);

  const [selectedSlug, setSelectedSlug] = useState<string | null>(null);
  const [selectedRevisionNo, setSelectedRevisionNo] = useState<number | undefined>(undefined);
  const [selectedDetail, setSelectedDetail] = useState<ProjectDetail | null>(null);
  const [detailLoading, setDetailLoading] = useState(false);
  const [detailError, setDetailError] = useState<string | null>(null);

  // ---------- Create Project Form ----------
  const [showCreateForm, setShowCreateForm] = useState(false);
  const [createSlug, setCreateSlug] = useState('');
  const [createName, setCreateName] = useState('');
  const [createType, setCreateType] = useState('mmd_video');
  const [createStatus, setCreateStatus] = useState<ProjectStatus>('in_progress');
  const [createLocalDir, setCreateLocalDir] = useState('');
  const [createTags, setCreateTags] = useState('');
  const [createDesc, setCreateDesc] = useState('');
  const [creatingProject, setCreatingProject] = useState(false);

  // ---------- Edit Project Metadata Form ----------
  const [showEditForm, setShowEditForm] = useState(false);
  const [editName, setEditName] = useState('');
  const [editType, setEditType] = useState('general');
  const [editStatus, setEditStatus] = useState<ProjectStatus>('in_progress');
  const [editLocalDir, setEditLocalDir] = useState('');
  const [editTags, setEditTags] = useState('');
  const [editDesc, setEditDesc] = useState('');
  const [savingMeta, setSavingMeta] = useState(false);
  const [confirmDeleteSlug, setConfirmDeleteSlug] = useState<string | null>(null);
  const [deletingSlug, setDeletingSlug] = useState<string | null>(null);

  // ---------- References & Dependencies ----------
  const [depReport, setDepReport] = useState<ProjectDependencyReport | null>(null);
  const [checkingDeps, setCheckingDeps] = useState(false);
  const [showAddRefForm, setShowAddRefForm] = useState(false);
  const [refKind, setRefKind] = useState('pmx');
  const [refTargetType, setRefTargetType] = useState<ProjectRefTargetType>('asset');
  const [refTargetId, setRefTargetId] = useState('');
  const [refTargetCommitId, setRefTargetCommitId] = useState('');
  const [refTargetBranch, setRefTargetBranch] = useState('');
  const [refRoleLabel, setRefRoleLabel] = useState('');
  const [refDisplayName, setRefDisplayName] = useState('');
  const [refNotes, setRefNotes] = useState('');
  const [refRequired, setRefRequired] = useState(true);
  const [savingRef, setSavingRef] = useState(false);
  const [removingRefId, setRemovingRefId] = useState<string | null>(null);

  // Non-fatal secondary pickers
  const [toolBundles, setToolBundles] = useState<ToolBundleSummary[]>([]);
  const [referenceSets, setReferenceSets] = useState<ReferenceSetDto[]>([]);

  // ---------- Snapshot Pack/Upload & Cross-Machine Restore ----------
  const [packSourceDir, setPackSourceDir] = useState('');
  const [packBranchName, setPackBranchName] = useState('main');
  const [packVersionLabel, setPackVersionLabel] = useState('');
  const [packIsRelease, setPackIsRelease] = useState(false);
  const [packChangelog, setPackChangelog] = useState('');
  const [packPushToNas, setPackPushToNas] = useState(true);
  const [packingUpload, setPackingUpload] = useState(false);
  const [lastPackResult, setLastPackResult] = useState<PackUploadProjectResult | null>(null);

  // ---------- Version Management (Branches, Tags, Diff, Rollback, Prune) ----------
  const [diffResult, setDiffResult] = useState<ProjectRevisionDiff | null>(null);
  const [diffLoading, setDiffLoading] = useState(false);
  const [diffError, setDiffError] = useState<string | null>(null);
  const [versionBusy, setVersionBusy] = useState(false);
  const [lastPruneResult, setLastPruneResult] = useState<PruneProjectRevisionsResult | null>(null);
  const [refViewMode, setRefViewMode] = useState<'snapshot' | 'current'>('snapshot');

  const [restoreTargetDir, setRestoreTargetDir] = useState('');
  const [restoreBackup, setRestoreBackup] = useState(true);
  const [restoreExactMirror, setRestoreExactMirror] = useState(false);
  const [previewingRestore, setPreviewingRestore] = useState(false);
  const [applyingRestore, setApplyingRestore] = useState(false);
  const [restorePreview, setRestorePreview] = useState<ProjectRestorePreview | null>(null);
  const [restoreResult, setRestoreResult] = useState<ProjectRestoreApplyResult | null>(null);
  const [cancellingTaskId, setCancellingTaskId] = useState<string | null>(null);

  // ---------- File List Filter & Pagination ----------
  const [fileFilter, setFileFilter] = useState('');
  const [fileLimitState, setFileLimitState] = useState<{ key: string; limit: number }>({
    key: '',
    limit: PROJECT_FILES_INITIAL_LIMIT,
  });

  // Sequence guards
  const listReqSeqRef = useRef(0);
  const detailReqSeqRef = useRef(0);
  const depsReqSeqRef = useRef(0);
  const restoreSeqRef = useRef(0);
  const packSeqRef = useRef(0);
  const metaSeqRef = useRef(0);
  const refSeqRef = useRef(0);
  const diffSeqRef = useRef(0);
  const versionSeqRef = useRef(0);
  const syncSectionRef = useRef<HTMLElement | null>(null);
  const skipDetailFetchKeyRef = useRef<string | null>(null);
  const selectedSlugRef = useRef<string | null>(null);
  selectedSlugRef.current = selectedSlug;
  const effectiveScopeRef = useRef<ProjectScopeSource>(effectiveScope);
  effectiveScopeRef.current = effectiveScope;
  const selectedRevisionNoRef = useRef<number | undefined>(undefined);
  selectedRevisionNoRef.current = selectedRevisionNo;

  // Flatten variants for smart reference picker & 1-click locate
  const allVariants = useMemo<VariantSummary[]>(() => {
    const out: VariantSummary[] = [];
    for (const ch of library?.characters ?? []) {
      for (const sk of ch.skins ?? []) {
        for (const v of sk.variants ?? []) {
          out.push(v);
        }
      }
    }
    return out;
  }, [library]);

  const variantMatchMap = useMemo(() => {
    const byId = new Map<string, VariantSummary>();
    for (const v of allVariants) {
      byId.set(v.id, v);
      if (v.assetId) byId.set(v.assetId, v);
    }
    return byId;
  }, [allVariants]);

  const depByRefId = useMemo(() => {
    const map = new Map<string, ProjectReferenceCheckItem>();
    for (const item of depReport?.items ?? []) {
      map.set(item.refId, item);
    }
    return map;
  }, [depReport]);

  const loadPickerCatalogs = useCallback(async () => {
    try {
      const toolRes = await collabApi.listToolBundles({
        scopeSource: effectiveScope === 'local' ? 'local' : 'active',
      });
      setToolBundles(toolRes.bundles ?? []);
    } catch {
      // Non-fatal secondary picker
    }
    try {
      const refRes = await vaultApi.listReferences();
      setReferenceSets(refRes.references ?? []);
    } catch {
      // Non-fatal secondary picker
    }
  }, [effectiveScope]);

  const loadProjects = useCallback(
    async (opts?: { preferredSlug?: string; keepDetail?: boolean }) => {
      const reqId = ++listReqSeqRef.current;
      setProjectsLoading(true);
      setProjectsError(null);
      try {
        const res = await projectsApi.listProjects({
          status: statusFilter || undefined,
          q: searchQuery.trim() || undefined,
          scopeSource: effectiveScope,
        });
        if (reqId !== listReqSeqRef.current) return;
        setProjects(res.projects);
        setSelectedSlug((prev) => {
          const candidate = opts?.preferredSlug ?? prev;
          if (candidate && res.projects.some((p) => p.slug === candidate)) {
            return candidate;
          }
          if (opts?.keepDetail && candidate) {
            return candidate;
          }
          return res.projects[0]?.slug ?? null;
        });
      } catch (err) {
        if (reqId !== listReqSeqRef.current) return;
        setProjectsError(errMessage(err));
      } finally {
        if (reqId === listReqSeqRef.current) {
          setProjectsLoading(false);
        }
      }
    },
    [statusFilter, searchQuery, effectiveScope],
  );

  const loadProjectDetail = useCallback(
    async (slug: string, revisionNo?: number) => {
      const reqId = ++detailReqSeqRef.current;
      setDetailLoading(true);
      setDetailError(null);
      try {
        const detail = await projectsApi.getProject(slug, {
          revisionNo,
          scopeSource: effectiveScope,
        });
        if (reqId !== detailReqSeqRef.current) return;
        setSelectedDetail(detail);
        const rev =
          revisionNo ??
          (detail.project.currentRevisionNo > 0
            ? detail.project.currentRevisionNo
            : undefined);
        setSelectedRevisionNo(rev);
      } catch (err) {
        if (reqId !== detailReqSeqRef.current) return;
        setDetailError(errMessage(err));
        setSelectedDetail(null);
      } finally {
        if (reqId === detailReqSeqRef.current) {
          setDetailLoading(false);
        }
      }
    },
    [effectiveScope],
  );

  useEffect(() => {
    void loadPickerCatalogs();
  }, [loadPickerCatalogs]);

  useEffect(() => {
    void loadProjects();
  }, [loadProjects]);

  useEffect(() => {
    const skipKey = skipDetailFetchKeyRef.current;
    skipDetailFetchKeyRef.current = null;
    if (!selectedSlug) {
      detailReqSeqRef.current += 1;
      setSelectedDetail(null);
      setDetailError(null);
      setSelectedRevisionNo(undefined);
      return;
    }
    if (skipKey === `${effectiveScope}:${selectedSlug}`) {
      return;
    }
    setSelectedDetail((prev) =>
      prev && prev.project.slug === selectedSlug ? prev : null,
    );
    setSelectedRevisionNo(undefined);
    void loadProjectDetail(selectedSlug, undefined);
    // Intentionally fetch latest revision only when slug or scopeSource changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selectedSlug, effectiveScope]);

  // Reset per-project transient state when switching projects or scope
  useEffect(() => {
    depsReqSeqRef.current += 1;
    restoreSeqRef.current += 1;
    packSeqRef.current += 1;
    metaSeqRef.current += 1;
    refSeqRef.current += 1;
    diffSeqRef.current += 1;
    versionSeqRef.current += 1;
    setDepReport(null);
    setCheckingDeps(false);
    setShowEditForm(false);
    setSavingMeta(false);
    setConfirmDeleteSlug(null);
    setShowAddRefForm(false);
    setSavingRef(false);
    setRemovingRefId(null);
    setPackingUpload(false);
    setPackVersionLabel('');
    setPackIsRelease(false);
    setLastPackResult(null);
    setRestorePreview(null);
    setRestoreResult(null);
    setPreviewingRestore(false);
    setApplyingRestore(false);
    setDiffResult(null);
    setDiffLoading(false);
    setDiffError(null);
    setVersionBusy(false);
    setLastPruneResult(null);
    setRefViewMode('snapshot');
    setFileFilter('');
    setFileLimitState({ key: '', limit: PROJECT_FILES_INITIAL_LIMIT });
  }, [selectedSlug, effectiveScope]);

  // Sync pack/restore dirs and branch when selected project changes
  const selectedProject = selectedDetail?.project ?? null;
  useEffect(() => {
    if (!selectedProject) {
      setPackSourceDir('');
      setRestoreTargetDir('');
      setPackBranchName('main');
      return;
    }
    setPackSourceDir(selectedProject.localDir || '');
    setRestoreTargetDir(selectedProject.localDir || '');
  }, [selectedProject?.slug, selectedProject?.localDir]);

  useEffect(() => {
    if (!selectedProject) return;
    setPackBranchName(selectedProject.activeBranch || 'main');
  }, [selectedProject?.slug, selectedProject?.activeBranch]);

  // ---------- Handlers ----------

  const handleCancelTask = async (taskId: string) => {
    if (!taskId || cancellingTaskId) return;
    setCancellingTaskId(taskId);
    try {
      await collabApi.cancelTransferTask(taskId);
      notify('info', '已发送取消请求', '任务正在中止，不会提交未完成的修订或覆盖目标目录');
    } catch (err) {
      notify('error', '取消任务失败', errMessage(err));
    } finally {
      setCancellingTaskId(null);
    }
  };

  const handleCreateProject = async () => {
    const slug = createSlug.trim().toLowerCase();
    const name = createName.trim();
    if (!slug) {
      notify('error', '请填写工程 Slug 标识');
      return;
    }
    if (!name) {
      notify('error', '请填写工程名称');
      return;
    }
    setCreatingProject(true);
    try {
      const detail = await projectsApi.saveProjectMeta(
        {
          slug,
          name,
          projectType: createType.trim() || 'general',
          status: createStatus,
          localDir: createLocalDir.trim() || undefined,
          tags: parseTagsInput(createTags),
          description: createDesc.trim() || undefined,
        },
        effectiveScope,
      );
      notify('success', `已创建工程 ${detail.project.name}`, detail.project.slug);
      setShowCreateForm(false);
      setCreateSlug('');
      setCreateName('');
      setCreateType('mmd_video');
      setCreateStatus('in_progress');
      setCreateLocalDir('');
      setCreateTags('');
      setCreateDesc('');

      const nextSlug = detail.project.slug;
      detailReqSeqRef.current += 1;
      skipDetailFetchKeyRef.current =
        selectedSlugRef.current !== nextSlug ? `${effectiveScope}:${nextSlug}` : null;
      selectedSlugRef.current = nextSlug;
      setSelectedSlug(nextSlug);
      setSelectedDetail(detail);
      setSelectedRevisionNo(
        detail.project.currentRevisionNo > 0 ? detail.project.currentRevisionNo : undefined,
      );
      setDetailError(null);
      await loadProjects({ preferredSlug: nextSlug, keepDetail: true });
    } catch (err) {
      notify('error', '创建工程失败', errMessage(err));
    } finally {
      setCreatingProject(false);
    }
  };

  const handleOpenEditForm = () => {
    if (!selectedProject) return;
    if (showEditForm) {
      setShowEditForm(false);
      return;
    }
    setEditName(selectedProject.name);
    setEditType(selectedProject.projectType || 'general');
    setEditStatus((selectedProject.status as ProjectStatus) || 'in_progress');
    setEditLocalDir(selectedProject.localDir || '');
    setEditTags((selectedProject.tags ?? []).join(', '));
    setEditDesc(selectedProject.description || '');
    setShowEditForm(true);
  };

  const handleSaveEditMeta = async () => {
    if (!selectedProject) return;
    const name = editName.trim();
    if (!name) {
      notify('error', '工程名称不能为空');
      return;
    }
    const slug = selectedProject.slug;
    const scope = effectiveScope;
    const reqId = ++metaSeqRef.current;
    setSavingMeta(true);
    try {
      const detail = await projectsApi.saveProjectMeta(
        {
          slug,
          name,
          projectType: editType.trim() || 'general',
          status: editStatus,
          localDir: editLocalDir.trim(),
          tags: parseTagsInput(editTags),
          description: editDesc.trim(),
        },
        scope,
      );
      if (
        reqId !== metaSeqRef.current ||
        selectedSlugRef.current !== slug ||
        effectiveScopeRef.current !== scope
      ) {
        return;
      }
      detailReqSeqRef.current += 1;
      setSelectedDetail((prev) =>
        applyDetailPreservingHistoricalView(prev, detail, slug, selectedRevisionNoRef.current),
      );
      setShowEditForm(false);
      notify('success', '已保存工程信息', detail.project.name);
      await loadProjects({ preferredSlug: detail.project.slug, keepDetail: true });
    } catch (err) {
      if (
        reqId !== metaSeqRef.current ||
        selectedSlugRef.current !== slug ||
        effectiveScopeRef.current !== scope
      ) {
        return;
      }
      notify('error', '保存工程信息失败', errMessage(err));
    } finally {
      if (
        reqId === metaSeqRef.current &&
        selectedSlugRef.current === slug &&
        effectiveScopeRef.current === scope
      ) {
        setSavingMeta(false);
      }
    }
  };

  const handleDeleteProject = async (slug: string) => {
    const scope = effectiveScope;
    setDeletingSlug(slug);
    try {
      await projectsApi.deleteProject(slug, scope);
      if (effectiveScopeRef.current !== scope) return;
      notify('success', `已删除工程 ${slug}`);
      setConfirmDeleteSlug(null);
      if (selectedSlugRef.current === slug) {
        setSelectedSlug(null);
        setSelectedDetail(null);
        setDepReport(null);
      }
      await loadProjects();
    } catch (err) {
      if (effectiveScopeRef.current !== scope) return;
      notify('error', `删除工程 ${slug} 失败`, errMessage(err));
    } finally {
      setDeletingSlug(null);
    }
  };

  const handleRevisionChange = (nextRev: number) => {
    if (!selectedSlug) return;
    restoreSeqRef.current += 1;
    setPreviewingRestore(false);
    setApplyingRestore(false);
    setSelectedRevisionNo(nextRev);
    setRefViewMode('snapshot');
    setRestorePreview(null);
    setRestoreResult(null);
    setFileLimitState({ key: '', limit: PROJECT_FILES_INITIAL_LIMIT });
    void loadProjectDetail(selectedSlug, nextRev);
  };

  const handleReturnToHead = () => {
    if (!selectedProject || selectedProject.currentRevisionNo <= 0) return;
    handleRevisionChange(selectedProject.currentRevisionNo);
  };

  const applyDetailPreservingHistoricalView = (
    prev: ProjectDetail | null,
    next: ProjectDetail,
    slug: string,
    viewedRevNo: number | undefined,
  ): ProjectDetail => {
    if (
      prev &&
      prev.project.slug === slug &&
      viewedRevNo !== undefined &&
      viewedRevNo !== prev.project.currentRevisionNo &&
      viewedRevNo !== next.project.currentRevisionNo &&
      (prev.viewedRevisionNo == null || prev.viewedRevisionNo === viewedRevNo) &&
      next.revisions.some((r) => r.revisionNo === viewedRevNo)
    ) {
      return {
        ...next,
        files: prev.files,
        viewedRevisionNo: prev.viewedRevisionNo ?? viewedRevNo,
        viewedReferences: prev.viewedReferences,
      };
    }
    return next;
  };

  const handleSwitchBranch = async (branchName: string): Promise<boolean> => {
    if (!selectedProject || !branchName.trim()) return false;
    const slug = selectedProject.slug;
    const scope = effectiveScope;
    const reqId = ++versionSeqRef.current;
    setVersionBusy(true);
    try {
      const detail = await projectsApi.switchBranch(slug, branchName.trim(), scope);
      if (
        reqId !== versionSeqRef.current ||
        selectedSlugRef.current !== slug ||
        effectiveScopeRef.current !== scope
      ) {
        return false;
      }
      diffSeqRef.current += 1;
      setDiffResult(null);
      setDiffLoading(false);
      setDiffError(null);
      setDepReport(null);
      setRestorePreview(null);
      setRestoreResult(null);
      setFileLimitState({ key: '', limit: PROJECT_FILES_INITIAL_LIMIT });
      detailReqSeqRef.current += 1;
      setSelectedDetail(detail);
      setSelectedRevisionNo(
        detail.project.currentRevisionNo > 0 ? detail.project.currentRevisionNo : undefined,
      );
      setPackBranchName(detail.project.activeBranch || branchName.trim());
      setRefViewMode('current');
      notify('success', `已切换分支至 ${detail.project.activeBranch || branchName.trim()}`);
      await loadProjects({ preferredSlug: slug, keepDetail: true });
      return true;
    } catch (err) {
      if (
        reqId !== versionSeqRef.current ||
        selectedSlugRef.current !== slug ||
        effectiveScopeRef.current !== scope
      ) {
        return false;
      }
      notify('error', `切换分支 ${branchName} 失败`, errMessage(err));
      return false;
    } finally {
      if (
        reqId === versionSeqRef.current &&
        selectedSlugRef.current === slug &&
        effectiveScopeRef.current === scope
      ) {
        setVersionBusy(false);
      }
    }
  };

  const handleCreateRef = async (input: CreateProjectRefInput): Promise<boolean> => {
    if (!selectedProject) return false;
    const slug = selectedProject.slug;
    const scope = effectiveScope;
    const reqId = ++versionSeqRef.current;
    setVersionBusy(true);
    try {
      const detail = await projectsApi.createRef(slug, input, scope);
      if (
        reqId !== versionSeqRef.current ||
        selectedSlugRef.current !== slug ||
        effectiveScopeRef.current !== scope
      ) {
        return false;
      }
      detailReqSeqRef.current += 1;
      const prevRev = selectedRevisionNoRef.current;
      setSelectedDetail((prev) =>
        applyDetailPreservingHistoricalView(prev, detail, slug, prevRev),
      );
      if (
        prevRev === undefined ||
        prevRev === selectedProject.currentRevisionNo ||
        !detail.revisions.some((r) => r.revisionNo === prevRev)
      ) {
        setSelectedRevisionNo(
          detail.project.currentRevisionNo > 0 ? detail.project.currentRevisionNo : undefined,
        );
      }
      notify(
        'success',
        input.kind === 'branch' ? `已创建分支 ${input.name}` : `已添加标签 ${input.name}`,
        `指向 r${input.targetRevisionNo}`,
      );
      await loadProjects({ preferredSlug: slug, keepDetail: true });
      return true;
    } catch (err) {
      if (
        reqId !== versionSeqRef.current ||
        selectedSlugRef.current !== slug ||
        effectiveScopeRef.current !== scope
      ) {
        return false;
      }
      notify('error', input.kind === 'branch' ? '创建分支失败' : '添加标签失败', errMessage(err));
      return false;
    } finally {
      if (
        reqId === versionSeqRef.current &&
        selectedSlugRef.current === slug &&
        effectiveScopeRef.current === scope
      ) {
        setVersionBusy(false);
      }
    }
  };

  const handleDeleteRef = async (kind: ProjectRefKind, name: string): Promise<boolean> => {
    if (!selectedProject) return false;
    const slug = selectedProject.slug;
    const scope = effectiveScope;
    const reqId = ++versionSeqRef.current;
    setVersionBusy(true);
    try {
      const detail = await projectsApi.deleteRef(slug, kind, name, scope);
      if (
        reqId !== versionSeqRef.current ||
        selectedSlugRef.current !== slug ||
        effectiveScopeRef.current !== scope
      ) {
        return false;
      }
      detailReqSeqRef.current += 1;
      setSelectedDetail((prev) =>
        applyDetailPreservingHistoricalView(prev, detail, slug, selectedRevisionNoRef.current),
      );
      notify('success', kind === 'branch' ? `已删除分支 ${name}` : `已删除标签 ${name}`);
      await loadProjects({ preferredSlug: slug, keepDetail: true });
      return true;
    } catch (err) {
      if (
        reqId !== versionSeqRef.current ||
        selectedSlugRef.current !== slug ||
        effectiveScopeRef.current !== scope
      ) {
        return false;
      }
      notify('error', kind === 'branch' ? '删除分支失败' : '删除标签失败', errMessage(err));
      return false;
    } finally {
      if (
        reqId === versionSeqRef.current &&
        selectedSlugRef.current === slug &&
        effectiveScopeRef.current === scope
      ) {
        setVersionBusy(false);
      }
    }
  };

  const handleUpdateRevision = async (
    revisionNo: number,
    input: UpdateProjectRevisionInput,
  ): Promise<boolean> => {
    if (!selectedProject) return false;
    const slug = selectedProject.slug;
    const scope = effectiveScope;
    const reqId = ++versionSeqRef.current;
    setVersionBusy(true);
    try {
      const detail = await projectsApi.updateRevision(slug, revisionNo, input, scope);
      if (
        reqId !== versionSeqRef.current ||
        selectedSlugRef.current !== slug ||
        effectiveScopeRef.current !== scope
      ) {
        return false;
      }
      detailReqSeqRef.current += 1;
      setSelectedDetail((prev) =>
        applyDetailPreservingHistoricalView(prev, detail, slug, selectedRevisionNoRef.current),
      );
      notify('success', `已更新修订 r${revisionNo}`);
      return true;
    } catch (err) {
      if (
        reqId !== versionSeqRef.current ||
        selectedSlugRef.current !== slug ||
        effectiveScopeRef.current !== scope
      ) {
        return false;
      }
      notify('error', `更新修订 r${revisionNo} 失败`, errMessage(err));
      return false;
    } finally {
      if (
        reqId === versionSeqRef.current &&
        selectedSlugRef.current === slug &&
        effectiveScopeRef.current === scope
      ) {
        setVersionBusy(false);
      }
    }
  };

  const handleCompareRevisions = async (
    fromRevisionNo: number,
    toRevisionNo: number,
  ): Promise<boolean> => {
    if (!selectedProject) return false;
    const slug = selectedProject.slug;
    const scope = effectiveScope;
    const reqId = ++diffSeqRef.current;
    setDiffLoading(true);
    setDiffError(null);
    try {
      const diff = await projectsApi.compareRevisions(
        slug,
        fromRevisionNo,
        toRevisionNo,
        scope,
      );
      if (
        reqId !== diffSeqRef.current ||
        selectedSlugRef.current !== slug ||
        effectiveScopeRef.current !== scope
      ) {
        return false;
      }
      setDiffResult(diff);
      return true;
    } catch (err) {
      if (
        reqId !== diffSeqRef.current ||
        selectedSlugRef.current !== slug ||
        effectiveScopeRef.current !== scope
      ) {
        return false;
      }
      setDiffResult(null);
      setDiffError(errMessage(err));
      notify('error', '对比修订差异失败', errMessage(err));
      return false;
    } finally {
      if (
        reqId === diffSeqRef.current &&
        selectedSlugRef.current === slug &&
        effectiveScopeRef.current === scope
      ) {
        setDiffLoading(false);
      }
    }
  };

  const handleClearCompare = () => {
    diffSeqRef.current += 1;
    setDiffResult(null);
    setDiffLoading(false);
    setDiffError(null);
  };

  const handleRollbackRevision = async (
    input: RollbackProjectRevisionInput,
  ): Promise<boolean> => {
    if (!selectedProject) return false;
    const slug = selectedProject.slug;
    const scope = effectiveScope;
    const reqId = ++versionSeqRef.current;
    setVersionBusy(true);
    try {
      const detail = await projectsApi.rollbackRevision(slug, input, scope);
      if (
        reqId !== versionSeqRef.current ||
        selectedSlugRef.current !== slug ||
        effectiveScopeRef.current !== scope
      ) {
        return false;
      }
      diffSeqRef.current += 1;
      setDiffResult(null);
      setDiffLoading(false);
      setDiffError(null);
      setDepReport(null);
      setRestorePreview(null);
      setRestoreResult(null);
      setFileLimitState({ key: '', limit: PROJECT_FILES_INITIAL_LIMIT });
      detailReqSeqRef.current += 1;
      setSelectedDetail(detail);
      setSelectedRevisionNo(
        detail.project.currentRevisionNo > 0 ? detail.project.currentRevisionNo : undefined,
      );
      setRefViewMode('current');
      notify(
        'success',
        `已回滚至 r${input.targetRevisionNo}`,
        `生成新修订 r${detail.project.currentRevisionNo}`,
      );
      await loadProjects({ preferredSlug: slug, keepDetail: true });
      return true;
    } catch (err) {
      if (
        reqId !== versionSeqRef.current ||
        selectedSlugRef.current !== slug ||
        effectiveScopeRef.current !== scope
      ) {
        return false;
      }
      notify('error', `回滚至 r${input.targetRevisionNo} 失败`, errMessage(err));
      return false;
    } finally {
      if (
        reqId === versionSeqRef.current &&
        selectedSlugRef.current === slug &&
        effectiveScopeRef.current === scope
      ) {
        setVersionBusy(false);
      }
    }
  };

  const handlePruneRevisions = async (
    input: PruneProjectRevisionsInput,
  ): Promise<boolean> => {
    if (!selectedProject) return false;
    const slug = selectedProject.slug;
    const scope = effectiveScope;
    const reqId = ++versionSeqRef.current;
    setVersionBusy(true);
    try {
      const res = await projectsApi.pruneRevisions(slug, input, scope);
      if (
        reqId !== versionSeqRef.current ||
        selectedSlugRef.current !== slug ||
        effectiveScopeRef.current !== scope
      ) {
        return false;
      }
      setLastPruneResult(res);
      diffSeqRef.current += 1;
      setDiffResult(null);
      setDiffLoading(false);
      setDiffError(null);
      notify(
        'success',
        '旧历史清理完成',
        `删除 ${res.deletedRevisionNos.length} 个修订 · 跳过受保护 ${res.skippedProtected.length} 项 · 可回收对象 ${res.freedBlobCandidates}`,
      );
      const currentViewed = selectedRevisionNoRef.current;
      const prunedCurrentViewed =
        currentViewed !== undefined && res.deletedRevisionNos.includes(currentViewed);
      const keepRev =
        currentViewed !== undefined && !prunedCurrentViewed
          ? currentViewed
          : undefined;
      if (prunedCurrentViewed) {
        restoreSeqRef.current += 1;
        setPreviewingRestore(false);
        setApplyingRestore(false);
        setRestorePreview(null);
        setRestoreResult(null);
        setRefViewMode('current');
      }
      await loadProjectDetail(slug, keepRev);
      if (
        reqId !== versionSeqRef.current ||
        selectedSlugRef.current !== slug ||
        effectiveScopeRef.current !== scope
      ) {
        return false;
      }
      await loadProjects({ preferredSlug: slug, keepDetail: true });
      return true;
    } catch (err) {
      if (
        reqId !== versionSeqRef.current ||
        selectedSlugRef.current !== slug ||
        effectiveScopeRef.current !== scope
      ) {
        return false;
      }
      notify('error', '清理旧历史失败', errMessage(err));
      return false;
    } finally {
      if (
        reqId === versionSeqRef.current &&
        selectedSlugRef.current === slug &&
        effectiveScopeRef.current === scope
      ) {
        setVersionBusy(false);
      }
    }
  };

  const handleRestoreToDisk = (revNo: number) => {
    if (selectedRevisionNoRef.current !== revNo) {
      handleRevisionChange(revNo);
    }
    syncSectionRef.current?.scrollIntoView?.({ behavior: 'smooth', block: 'start' });
  };

  const handleCheckDependencies = async () => {
    if (!selectedProject) return;
    const reqId = ++depsReqSeqRef.current;
    setCheckingDeps(true);
    try {
      const report = await projectsApi.checkProjectDependencies(
        selectedProject.slug,
        effectiveScope,
      );
      if (reqId !== depsReqSeqRef.current) return;
      setDepReport(report);
      if (report.missingCount > 0 || report.notHydratedCount > 0) {
        notify(
          'info',
          '依赖检查完成（存在待处理项）',
          `缺失 ${report.missingCount} · 未缓存 ${report.notHydratedCount} · 有新版 ${report.outdatedCount}`,
        );
      } else {
        notify('success', '依赖检查完成', `共 ${report.totalRefs} 项引用`);
      }
    } catch (err) {
      if (reqId !== depsReqSeqRef.current) return;
      notify('error', '检查依赖失败', errMessage(err));
    } finally {
      if (reqId === depsReqSeqRef.current) {
        setCheckingDeps(false);
      }
    }
  };

  const handleSmartPickTarget = (val: string) => {
    if (!val) return;
    if (refTargetType === 'asset' || refTargetType === 'version') {
      const v = allVariants.find((item) => (item.assetId || item.id) === val || item.id === val);
      if (v) {
        setRefTargetId(v.assetId || v.id);
        if (!refDisplayName.trim()) {
          setRefDisplayName(`${v.characterName} / ${v.name}`);
        }
        if (refTargetType === 'version' && v.activeVersionId) {
          setRefTargetCommitId(v.activeVersionId);
        }
      }
      return;
    }
    if (refTargetType === 'tool_bundle') {
      const b = toolBundles.find((item) => item.slug === val);
      if (b) {
        setRefTargetId(b.slug);
        setRefTargetCommitId(`r${b.currentRevisionNo}`);
        if (!refDisplayName.trim()) setRefDisplayName(b.name);
      }
      return;
    }
    if (refTargetType === 'reference_set') {
      const r = referenceSets.find((item) => item.assetId === val || item.variantId === val);
      if (r) {
        setRefTargetId(r.assetId);
        if (!refDisplayName.trim()) setRefDisplayName(r.title);
      }
    }
  };

  const handleAddReference = async () => {
    if (!selectedProject) return;
    const kind = refKind.trim();
    if (!kind) {
      notify('error', '请填写引用类型 (refKind)');
      return;
    }
    const slug = selectedProject.slug;
    const scope = effectiveScope;
    const reqId = ++refSeqRef.current;
    setSavingRef(true);
    try {
      const res = await projectsApi.upsertProjectReference(
        slug,
        {
          refKind: kind,
          targetType: refTargetType,
          targetId: refTargetId.trim(),
          targetCommitId: refTargetCommitId.trim(),
          targetBranch: refTargetBranch.trim(),
          roleLabel: refRoleLabel.trim(),
          displayName: refDisplayName.trim(),
          notes: refNotes.trim(),
          required: refRequired,
        },
        scope,
      );
      if (
        reqId !== refSeqRef.current ||
        selectedSlugRef.current !== slug ||
        effectiveScopeRef.current !== scope
      ) {
        return;
      }
      detailReqSeqRef.current += 1;
      setSelectedDetail((prev) =>
        applyDetailPreservingHistoricalView(prev, res.project, slug, selectedRevisionNoRef.current),
      );
      setRefViewMode('current');
      setDepReport(null);
      setShowAddRefForm(false);
      setRefTargetId('');
      setRefTargetCommitId('');
      setRefTargetBranch('');
      setRefRoleLabel('');
      setRefDisplayName('');
      setRefNotes('');
      setRefRequired(true);
      notify('success', '已添加引用', `${res.reference.refKind} · ${res.reference.displayName || res.reference.targetId || '自定义项'}`);
      await loadProjects({ preferredSlug: slug, keepDetail: true });
    } catch (err) {
      if (
        reqId !== refSeqRef.current ||
        selectedSlugRef.current !== slug ||
        effectiveScopeRef.current !== scope
      ) {
        return;
      }
      notify('error', '添加引用失败', errMessage(err));
    } finally {
      if (
        reqId === refSeqRef.current &&
        selectedSlugRef.current === slug &&
        effectiveScopeRef.current === scope
      ) {
        setSavingRef(false);
      }
    }
  };

  const handleDeleteReference = async (refId: string) => {
    if (!selectedProject) return;
    const slug = selectedProject.slug;
    const scope = effectiveScope;
    const reqId = ++refSeqRef.current;
    setRemovingRefId(refId);
    try {
      await projectsApi.deleteProjectReference(slug, refId, scope);
      if (
        reqId !== refSeqRef.current ||
        selectedSlugRef.current !== slug ||
        effectiveScopeRef.current !== scope
      ) {
        return;
      }
      detailReqSeqRef.current += 1;
      setSelectedDetail((prev) => {
        if (!prev || prev.project.slug !== slug) return prev;
        const nextRefs = prev.references.filter((r) => r.id !== refId);
        return {
          ...prev,
          project: {
            ...prev.project,
            referenceCount: nextRefs.length,
          },
          references: nextRefs,
        };
      });
      setDepReport(null);
      notify('success', '已移除引用');
      await loadProjects({ preferredSlug: slug, keepDetail: true });
    } catch (err) {
      if (
        reqId !== refSeqRef.current ||
        selectedSlugRef.current !== slug ||
        effectiveScopeRef.current !== scope
      ) {
        return;
      }
      notify('error', '移除引用失败', errMessage(err));
    } finally {
      if (
        reqId === refSeqRef.current &&
        selectedSlugRef.current === slug &&
        effectiveScopeRef.current === scope
      ) {
        setRemovingRefId(null);
      }
    }
  };

  const handlePackAndUpload = async () => {
    if (!selectedProject) return;
    const sourceDir = packSourceDir.trim();
    if (!sourceDir) {
      notify('error', '请填写工程源目录路径');
      return;
    }
    const slug = selectedProject.slug;
    const scope = effectiveScope;
    const reqId = ++packSeqRef.current;
    setPackingUpload(true);
    setLastPackResult(null);
    try {
      const result = await projectsApi.packAndUploadProject({
        slug,
        name: selectedProject.name,
        projectType: selectedProject.projectType,
        status: selectedProject.status,
        description: selectedProject.description,
        tags: selectedProject.tags,
        sourceDir,
        coverPath: selectedProject.coverPath || undefined,
        changelog: packChangelog.trim() || undefined,
        pushToNas: packPushToNas,
        branchName: packBranchName.trim() || undefined,
        versionLabel: packVersionLabel.trim() || undefined,
        isRelease: packIsRelease ? true : undefined,
      });
      if (
        reqId !== packSeqRef.current ||
        selectedSlugRef.current !== slug ||
        effectiveScopeRef.current !== scope
      ) {
        return;
      }
      setLastPackResult(result);
      setPackChangelog('');
      setPackVersionLabel('');
      setPackIsRelease(false);
      setRefViewMode('current');
      const revNo =
        result.localProject.project.currentRevisionNo > 0
          ? result.localProject.project.currentRevisionNo
          : undefined;
      if (scope === 'active' && result.remoteSynced) {
        // Re-fetch active NAS copy so remote-only references never disappear after pack/upload
        await loadProjectDetail(slug, revNo);
      } else {
        detailReqSeqRef.current += 1;
        setSelectedDetail(result.localProject);
        setSelectedRevisionNo(revNo);
      }
      if (
        reqId !== packSeqRef.current ||
        selectedSlugRef.current !== slug ||
        effectiveScopeRef.current !== scope
      ) {
        return;
      }
      if (result.remoteError) {
        notify('info', '已打包快照至本机，但同步 NAS 失败', result.remoteError);
      } else {
        notify(
          'success',
          `${result.localProject.project.name} 快照已保存`,
          result.message || `修订 r${result.localProject.project.currentRevisionNo}`,
        );
      }
      await loadProjects({ preferredSlug: slug, keepDetail: true });
    } catch (err) {
      if (
        reqId !== packSeqRef.current ||
        selectedSlugRef.current !== slug ||
        effectiveScopeRef.current !== scope
      ) {
        return;
      }
      if (isCancelledError(err)) {
        notify('info', '已取消工程快照上传', '已中止上传，未提交未完成的修订');
      } else {
        notify('error', '打包工程快照失败', errMessage(err));
      }
    } finally {
      if (
        reqId === packSeqRef.current &&
        selectedSlugRef.current === slug &&
        effectiveScopeRef.current === scope
      ) {
        setPackingUpload(false);
      }
    }
  };

  const handlePreviewRestore = async () => {
    if (!selectedProject) return;
    const targetDir = restoreTargetDir.trim();
    if (!targetDir) {
      notify('error', '请填写恢复目标目录路径');
      return;
    }
    const reqId = ++restoreSeqRef.current;
    setPreviewingRestore(true);
    setRestorePreview(null);
    setRestoreResult(null);
    try {
      const preview = await projectsApi.previewProjectRestore({
        slug: selectedProject.slug,
        revisionNo: selectedRevisionNo ?? (selectedProject.currentRevisionNo || undefined),
        targetDir,
        source: effectiveScope === 'local' ? 'local' : 'auto',
        exactMirror: restoreExactMirror,
        backupBeforeOverwrite: restoreBackup,
      });
      if (reqId !== restoreSeqRef.current) return;
      setRestorePreview(preview);
    } catch (err) {
      if (reqId !== restoreSeqRef.current) return;
      notify('error', '预览恢复差异失败', errMessage(err));
    } finally {
      if (reqId === restoreSeqRef.current) {
        setPreviewingRestore(false);
      }
    }
  };

  const handleApplyRestore = async () => {
    if (!selectedProject) return;
    const targetDir = restoreTargetDir.trim();
    if (!targetDir) {
      notify('error', '请填写恢复目标目录路径');
      return;
    }
    const reqId = ++restoreSeqRef.current;
    setApplyingRestore(true);
    setRestoreResult(null);
    try {
      const res = await projectsApi.applyProjectRestore({
        slug: selectedProject.slug,
        revisionNo: selectedRevisionNo ?? (selectedProject.currentRevisionNo || undefined),
        targetDir,
        source: effectiveScope === 'local' ? 'local' : 'auto',
        exactMirror: restoreExactMirror,
        backupBeforeOverwrite: restoreBackup,
      });
      if (reqId !== restoreSeqRef.current) return;
      setRestoreResult(res);
      setRestorePreview(null);
      notify(
        'success',
        '工程拉取恢复完成',
        res.message || `新增 ${res.addedFiles} · 更新 ${res.updatedFiles}`,
      );
    } catch (err) {
      if (reqId !== restoreSeqRef.current) return;
      if (isCancelledError(err)) {
        notify('info', '已取消工程恢复', '已中止恢复操作');
      } else {
        notify('error', '拉取恢复失败', errMessage(err));
      }
    } finally {
      if (reqId === restoreSeqRef.current) {
        setApplyingRestore(false);
      }
    }
  };

  // Running live tasks
  const runningProjectTasks = useMemo(
    () =>
      (liveTransfers?.tasks ?? []).filter(
        (t) =>
          t.status === 'running' &&
          (t.kind === 'project_upload' || t.kind === 'project_restore'),
      ),
    [liveTransfers],
  );
  const runningUploadTask = useMemo(
    () => runningProjectTasks.find((t) => t.kind === 'project_upload' && t.cancellable) ?? null,
    [runningProjectTasks],
  );
  const runningRestoreTask = useMemo(
    () => runningProjectTasks.find((t) => t.kind === 'project_restore' && t.cancellable) ?? null,
    [runningProjectTasks],
  );

  const selectedRevisionMeta = useMemo(() => {
    if (!selectedDetail) return null;
    const rev = selectedRevisionNo ?? selectedDetail.project.currentRevisionNo;
    return (
      selectedDetail.revisions.find((r) => r.revisionNo === rev) ??
      selectedDetail.revisions[0] ??
      null
    );
  }, [selectedDetail, selectedRevisionNo]);

  const activeRevisionKey =
    selectedRevisionMeta?.id ??
    selectedDetail?.viewedRevisionNo ??
    selectedRevisionNo ??
    null;

  const detailSlug = selectedDetail?.project.slug ?? '';
  const currentLimitKey = `${effectiveScope}\0${detailSlug}\0${activeRevisionKey ?? ''}\0${fileFilter}`;
  const effectiveVisibleFileLimit =
    fileLimitState.key === currentLimitKey
      ? fileLimitState.limit
      : PROJECT_FILES_INITIAL_LIMIT;

  const indexedFiles = useMemo(() => {
    const files = selectedDetail?.files ?? [];
    return files.map((file) => ({
      file,
      searchText: `${file.relPath}\n${file.fileRole}\n${file.blake3Hash}`.toLowerCase(),
    }));
  }, [selectedDetail?.files]);

  const filteredFiles = useMemo(() => {
    const q = fileFilter.trim().toLowerCase();
    if (!q) return selectedDetail?.files ?? [];
    const out: (typeof indexedFiles)[number]['file'][] = [];
    for (let i = 0; i < indexedFiles.length; i += 1) {
      if (indexedFiles[i].searchText.includes(q)) {
        out.push(indexedFiles[i].file);
      }
    }
    return out;
  }, [indexedFiles, selectedDetail?.files, fileFilter]);

  const visibleFiles = useMemo(
    () => filteredFiles.slice(0, effectiveVisibleFileLimit),
    [filteredFiles, effectiveVisibleFileLimit],
  );

  const nextRevNo = useMemo(() => {
    if (!selectedProject) return 1;
    const revNos = (selectedDetail?.revisions ?? []).map((r) => r.revisionNo);
    return Math.max(selectedProject.currentRevisionNo, ...revNos, 0) + 1;
  }, [selectedProject, selectedDetail?.revisions]);

  const activeBranch = selectedProject?.activeBranch || 'main';

  const liveBranches = useMemo(() => {
    const set = new Set<string>();
    if (selectedProject) {
      set.add(selectedProject.activeBranch || 'main');
    }
    for (const r of selectedDetail?.refs ?? []) {
      if (r.kind === 'branch' && r.name) set.add(r.name);
    }
    for (const rev of selectedDetail?.revisions ?? []) {
      for (const b of rev.branches ?? []) {
        if (b) set.add(b);
      }
    }
    return Array.from(set).sort((a, b) => {
      if (a === 'main') return -1;
      if (b === 'main') return 1;
      return a.localeCompare(b);
    });
  }, [selectedProject, selectedDetail?.refs, selectedDetail?.revisions]);

  const isViewingHistory = Boolean(
    selectedProject &&
      selectedRevisionNo !== undefined &&
      selectedProject.currentRevisionNo > 0 &&
      selectedRevisionNo !== selectedProject.currentRevisionNo,
  );

  const hasSnapshotRefs = Boolean(
    isViewingHistory && selectedDetail?.viewedReferences !== undefined,
  );

  const showSnapshotRefs = hasSnapshotRefs && refViewMode === 'snapshot';

  const displayedReferences = useMemo(() => {
    if (!selectedDetail) return [];
    if (showSnapshotRefs && selectedDetail.viewedReferences !== undefined) {
      return selectedDetail.viewedReferences;
    }
    return selectedDetail.references;
  }, [selectedDetail, showSnapshotRefs]);

  return (
    <div
      data-testid="projects-view"
      className="flex-1 min-h-0 flex overflow-hidden bg-[#0F1115]"
    >
      {/* Left Project Catalog */}
      <aside className="w-[330px] xl:w-[360px] shrink-0 border-r border-[#222834] bg-[#12151C] flex flex-col min-h-0">
        <div className="p-3.5 border-b border-[#222834] space-y-2.5">
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-2 min-w-0">
              <FolderKanban className="w-4 h-4 text-[#6EA8FF] shrink-0" />
              <h1 className="text-[14px] font-semibold text-white truncate">制作工程</h1>
              <span className="px-1.5 py-0.2 rounded bg-[#1B2332] border border-[#2D3A52] text-[10.5px] font-mono-num text-[#9EB7E5]">
                {projects.length}
              </span>
            </div>
            <div className="flex items-center gap-1.5 shrink-0">
              <button
                type="button"
                onClick={() => void loadProjects()}
                title="刷新工程列表"
                className="h-7 w-7 rounded-lg bg-[#1A202D] hover:bg-[#232C3E] border border-[#2C3548] text-[#B8C4DA] hover:text-white inline-flex items-center justify-center cursor-pointer"
              >
                <RefreshCw className={`w-3.5 h-3.5 ${projectsLoading ? 'animate-spin' : ''}`} />
              </button>
              <button
                type="button"
                data-testid="projects-new-btn"
                onClick={() => setShowCreateForm((v) => !v)}
                className="h-7 px-2.5 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] text-[11.5px] font-semibold text-white inline-flex items-center gap-1 cursor-pointer"
              >
                <Plus className="w-3.5 h-3.5" />
                <span>新建工程</span>
              </button>
            </div>
          </div>

          {/* Desktop data source toggle */}
          {!isDockerServer && (
            <div
              role="group"
              aria-label="工程数据源"
              className="flex items-center rounded-lg bg-[#0D1016] border border-[#252C3B] p-0.5"
            >
              <button
                type="button"
                data-testid="projects-scope-active"
                onClick={() => setScopeSource('active')}
                className={`flex-1 h-6.5 px-2 rounded-md text-[11px] font-medium transition cursor-pointer inline-flex items-center justify-center gap-1 ${
                  effectiveScope === 'active'
                    ? 'bg-[#253046] text-[#9CC0FF]'
                    : 'text-[#8C96AA] hover:text-white'
                }`}
              >
                <Server className="w-3 h-3" />
                <span>当前仓库/NAS</span>
              </button>
              <button
                type="button"
                data-testid="projects-scope-local"
                onClick={() => setScopeSource('local')}
                className={`flex-1 h-6.5 px-2 rounded-md text-[11px] font-medium transition cursor-pointer inline-flex items-center justify-center gap-1 ${
                  effectiveScope === 'local'
                    ? 'bg-[#253046] text-[#9CC0FF]'
                    : 'text-[#8C96AA] hover:text-white'
                }`}
              >
                <HardDrive className="w-3 h-3" />
                <span>仅本机缓存</span>
              </button>
            </div>
          )}

          {/* Search box */}
          <div className="relative">
            <Search className="w-3.5 h-3.5 text-[#727B8E] absolute left-2.5 top-1/2 -translate-y-1/2" />
            <input
              type="text"
              data-testid="projects-search-input"
              aria-label="搜索工程"
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              placeholder="搜索工程名、Slug 或说明…"
              className="w-full h-8 pl-8 pr-2.5 rounded-lg bg-[#0B0E13] border border-[#273041] text-[12px] text-white placeholder:text-[#667085] focus:outline-none focus:border-[#4F8CFF]"
            />
          </div>

          {/* Status Filter Chips */}
          <div className="flex flex-wrap gap-1">
            {PROJECT_STATUS_OPTIONS.map((opt) => {
              const active = statusFilter === opt.key;
              return (
                <button
                  key={opt.key || 'all'}
                  type="button"
                  onClick={() => setStatusFilter(opt.key)}
                  className={`h-6 px-2 rounded-full border text-[10.5px] font-medium transition cursor-pointer ${
                    active
                      ? 'bg-[#24324C] border-[#4F8CFF]/60 text-[#A8C9FF]'
                      : 'bg-[#0F1218] border-[#252D3D] text-[#8F99AD] hover:text-white hover:border-[#374259]'
                  }`}
                >
                  {opt.label}
                </button>
              );
            })}
          </div>
        </div>

        {/* Inline Create Project Form */}
        {showCreateForm && (
          <div
            data-testid="project-create-form"
            className="p-3 border-b border-[#253046] bg-[#141A26] space-y-2 text-[11.5px] overflow-y-auto max-h-[380px]"
          >
            <div className="flex items-center justify-between">
              <span className="font-semibold text-[#DCEBFF]">新建制作工程</span>
              <button
                type="button"
                aria-label="关闭新建表单"
                onClick={() => setShowCreateForm(false)}
                className="text-[#8E98AD] hover:text-white cursor-pointer"
              >
                <X className="w-3.5 h-3.5" />
              </button>
            </div>
            <label className="block space-y-0.5 text-[#9BA6BC]">
              <span>Slug 标识（小写字母/数字/._-）</span>
              <input
                type="text"
                autoComplete="off"
                data-testid="project-create-slug"
                value={createSlug}
                onChange={(e) => setCreateSlug(e.target.value)}
                placeholder="例如：mmd-demo-ep01"
                className="w-full h-7.5 px-2 rounded-md bg-[#0B0E13] border border-[#2C374C] text-white font-mono-num focus:outline-none focus:border-[#4F8CFF]"
              />
            </label>
            <label className="block space-y-0.5 text-[#9BA6BC]">
              <span>工程名称</span>
              <input
                type="text"
                data-testid="project-create-name"
                value={createName}
                onChange={(e) => setCreateName(e.target.value)}
                placeholder="例如：安克雷奇 EP01 极乐净土"
                className="w-full h-7.5 px-2 rounded-md bg-[#0B0E13] border border-[#2C374C] text-white focus:outline-none focus:border-[#4F8CFF]"
              />
            </label>
            <div className="space-y-1">
              <span className="text-[#9BA6BC] block">工程类型（可自定义）</span>
              <input
                type="text"
                data-testid="project-create-type"
                value={createType}
                onChange={(e) => setCreateType(e.target.value)}
                placeholder="mmd_video / blender_scene / 自定义类型"
                className="w-full h-7.5 px-2 rounded-md bg-[#0B0E13] border border-[#2C374C] text-white font-mono-num focus:outline-none focus:border-[#4F8CFF]"
              />
              <div className="flex flex-wrap gap-1">
                {PROJECT_TYPE_PRESETS.map((pt) => (
                  <button
                    key={pt.key}
                    type="button"
                    onClick={() => setCreateType(pt.key)}
                    className={`px-1.5 py-0.5 rounded border text-[10px] font-mono-num cursor-pointer ${
                      createType === pt.key
                        ? 'bg-[#24324C] border-[#4F8CFF]/60 text-[#A8C9FF]'
                        : 'bg-[#0F1218] border-[#252D3D] text-[#8F99AD] hover:text-white'
                    }`}
                  >
                    {pt.label}
                  </button>
                ))}
              </div>
            </div>
            <label className="block space-y-0.5 text-[#9BA6BC]">
              <span>状态</span>
              <select
                data-testid="project-create-status"
                value={createStatus}
                onChange={(e) => setCreateStatus(e.target.value as ProjectStatus)}
                className="w-full h-7.5 px-2 rounded-md bg-[#0B0E13] border border-[#2C374C] text-white focus:outline-none focus:border-[#4F8CFF]"
              >
                {PROJECT_STATUS_OPTIONS.filter((o) => o.key !== '').map((o) => (
                  <option key={o.key} value={o.key}>
                    {o.label}
                  </option>
                ))}
              </select>
            </label>
            <label className="block space-y-0.5 text-[#9BA6BC]">
              <span>本机工程目录（可选）</span>
              <input
                type="text"
                autoComplete="off"
                data-testid="project-create-localdir"
                value={createLocalDir}
                onChange={(e) => setCreateLocalDir(e.target.value)}
                placeholder="例如：F:\Projects\EP01"
                className="w-full h-7.5 px-2 rounded-md bg-[#0B0E13] border border-[#2C374C] text-white font-mono-num focus:outline-none focus:border-[#4F8CFF]"
              />
            </label>
            <label className="block space-y-0.5 text-[#9BA6BC]">
              <span>标签（逗号分隔，可选）</span>
              <input
                type="text"
                data-testid="project-create-tags"
                value={createTags}
                onChange={(e) => setCreateTags(e.target.value)}
                placeholder="例如：MV, 4K, 双人"
                className="w-full h-7.5 px-2 rounded-md bg-[#0B0E13] border border-[#2C374C] text-white focus:outline-none focus:border-[#4F8CFF]"
              />
            </label>
            <label className="block space-y-0.5 text-[#9BA6BC]">
              <span>说明（可选）</span>
              <textarea
                rows={2}
                data-testid="project-create-desc"
                value={createDesc}
                onChange={(e) => setCreateDesc(e.target.value)}
                placeholder="镜头构思、渲染参数或协作备注"
                className="w-full px-2 py-1.5 rounded-md bg-[#0B0E13] border border-[#2C374C] text-white focus:outline-none focus:border-[#4F8CFF] resize-none"
              />
            </label>
            <div className="flex justify-end gap-1.5 pt-1">
              <button
                type="button"
                onClick={() => setShowCreateForm(false)}
                className="h-7 px-2.5 rounded-md bg-[#1B2230] border border-[#2C3649] text-[#B8C4DA] cursor-pointer"
              >
                取消
              </button>
              <button
                type="button"
                data-testid="project-create-submit-btn"
                disabled={creatingProject}
                onClick={() => void handleCreateProject()}
                className="h-7 px-3 rounded-md bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-50 text-white font-semibold inline-flex items-center gap-1 cursor-pointer"
              >
                {creatingProject && <Loader2 className="w-3 h-3 animate-spin" />}
                <span>创建工程</span>
              </button>
            </div>
          </div>
        )}

        {/* Project Cards List */}
        <div className="flex-1 min-h-0 overflow-y-auto p-2.5 space-y-1.5">
          {projectsError && (
            <div className="p-2.5 rounded-lg bg-rose-500/12 border border-rose-400/35 text-[11.5px] text-rose-200">
              {projectsError}
            </div>
          )}
          {projectsLoading && projects.length === 0 ? (
            <div className="py-14 flex flex-col items-center gap-2 text-[#7D869A] text-[12px]">
              <Loader2 className="w-4 h-4 animate-spin text-[#5E9BFF]" />
              <span>正在加载工程…</span>
            </div>
          ) : projects.length === 0 ? (
            <div className="py-14 text-center text-[12px] text-[#788296] px-4 leading-relaxed">
              当前筛选下暂无制作工程。点击右上角「+ 新建工程」开始归档。
            </div>
          ) : (
            projects.map((p) => {
              const active = selectedSlug === p.slug;
              const stMeta = projectStatusMeta(p.status);
              return (
                <button
                  key={p.slug}
                  type="button"
                  data-testid={`project-card-${p.slug}`}
                  onClick={() => setSelectedSlug(p.slug)}
                  className={`w-full text-left p-2.5 rounded-xl border transition cursor-pointer ${
                    active
                      ? 'bg-[#1B2436] border-[#4F8CFF]/60'
                      : 'bg-[#0F1218] border-[#212734] hover:border-[#323C52] hover:bg-[#151A23]'
                  }`}
                >
                  <div className="flex items-start justify-between gap-2">
                    <div className="min-w-0">
                      <div className="text-[12.5px] font-semibold text-[#F0F4FA] truncate">
                        {p.name}
                      </div>
                      <div className="text-[10.5px] font-mono-num text-[#7E8AA0] truncate">
                        {p.slug}
                      </div>
                    </div>
                    <span className="px-1.5 py-0.2 rounded bg-[#182234] border border-[#2D3D5A] text-[10px] font-mono-num text-[#9AC0FF] shrink-0">
                      r{p.currentRevisionNo}
                    </span>
                  </div>
                  <div className="mt-1.5 flex flex-wrap items-center gap-1.5">
                    <span className="px-1.5 py-0.2 rounded bg-[#18202E] border border-[#2B374C] text-[9.5px] font-mono-num text-[#BFD2F2]">
                      {p.projectType || 'general'}
                    </span>
                    <span className={`px-1.5 py-0.2 rounded border text-[9.5px] ${stMeta.cls}`}>
                      {stMeta.label}
                    </span>
                    <span className="text-[10px] font-mono-num text-[#8793A9]">
                      {p.referenceCount} 个引用
                    </span>
                  </div>
                  <div className="mt-1.5 flex items-center justify-between text-[10px] font-mono-num text-[#747F94]">
                    <span>
                      {p.fileCount} 文件 · {formatBytes(p.totalBytes)}
                    </span>
                    <span>{formatRelativeTime(p.updatedAt)}</span>
                  </div>
                </button>
              );
            })
          )}
        </div>
      </aside>

      {/* Right Project Detail Pane */}
      <div className="flex-1 min-w-0 min-h-0 overflow-y-auto p-5">
        <div className="max-w-5xl mx-auto space-y-4">
          {/* Live Transfer Progress Banner */}
          {runningProjectTasks.map((task) => {
            const pct =
              task.progress >= 0
                ? Math.max(0, Math.min(100, Math.round(task.progress * 100)))
                : null;
            return (
              <div
                key={task.id}
                data-testid="projects-live-progress-banner"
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
                  <div className="flex items-center gap-2 shrink-0">
                    <span className="font-mono-num text-[11px] text-[#9DD3FF]">
                      {pct !== null ? `${pct}%` : '进行中'}
                    </span>
                    {task.cancellable && (
                      <button
                        type="button"
                        data-testid="projects-cancel-task-btn"
                        disabled={cancellingTaskId === task.id}
                        onClick={() => void handleCancelTask(task.id)}
                        className="h-6 px-2.5 rounded-md bg-rose-500/20 hover:bg-rose-500/30 disabled:opacity-50 border border-rose-400/45 text-[11px] font-medium text-rose-100 cursor-pointer transition"
                      >
                        {cancellingTaskId === task.id ? '取消中…' : '取消'}
                      </button>
                    )}
                  </div>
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

          {detailLoading && (!selectedDetail || selectedDetail.project.slug !== selectedSlug) ? (
            <div className="py-24 flex flex-col items-center gap-2 text-[#7D869A] text-[13px]">
              <Loader2 className="w-5 h-5 animate-spin text-[#5E9BFF]" />
              <span>正在加载工程详情…</span>
            </div>
          ) : detailError ? (
            <div className="p-4 rounded-xl bg-rose-500/12 border border-rose-400/35 text-[12.5px] text-rose-200">
              {detailError}
            </div>
          ) : !selectedDetail || !selectedProject || selectedProject.slug !== selectedSlug ? (
            <div className="py-24 text-center space-y-2 text-[#788296]">
              <FolderKanban className="w-8 h-8 mx-auto text-[#39455D]" />
              <div className="text-[13px]">请选择左侧工程，或新建一个制作工程。</div>
            </div>
          ) : (
            <>
              {/* Project Header */}
              <section className="rounded-xl bg-[#14171D] border border-[#242B38] p-4 space-y-3">
                <div className="flex flex-wrap items-start justify-between gap-3">
                  <div className="space-y-1.5 min-w-0">
                    <div className="flex flex-wrap items-center gap-2">
                      <h2 className="text-[17px] font-semibold text-white">
                        {selectedProject.name}
                      </h2>
                      <span className="px-2 py-0.5 rounded bg-[#18202E] border border-[#2B374C] text-[11px] font-mono-num text-[#BFD2F2]">
                        {selectedProject.projectType || 'general'}
                      </span>
                      <span
                        className={`px-2 py-0.5 rounded-full border text-[11px] font-medium ${
                          projectStatusMeta(selectedProject.status).cls
                        }`}
                      >
                        {projectStatusMeta(selectedProject.status).label}
                      </span>
                      <span
                        data-testid="project-active-branch-badge"
                        className="px-2 py-0.5 rounded-full bg-[#162235] border border-[#2E466E] text-[11px] font-mono-num text-[#A8CCFF] inline-flex items-center gap-1"
                      >
                        <GitBranch className="w-3 h-3" />
                        <span>{activeBranch}</span>
                      </span>
                    </div>
                    <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] font-mono-num text-[#8793A9]">
                      <span>{selectedProject.slug}</span>
                      <span>{selectedProject.fileCount} 文件</span>
                      <span>{formatBytes(selectedProject.totalBytes)}</span>
                      <span>{selectedDetail.references.length} 个引用</span>
                      {selectedProject.sourceNode && (
                        <span>来源：{selectedProject.sourceNode}</span>
                      )}
                    </div>
                    {selectedProject.localDir && (
                      <div className="text-[11px] font-mono-num text-[#9FB0CB] break-all">
                        本机目录：{selectedProject.localDir}
                      </div>
                    )}
                    {selectedProject.tags.length > 0 && (
                      <div className="flex flex-wrap gap-1 pt-0.5">
                        {selectedProject.tags.map((tag) => (
                          <span
                            key={tag}
                            className="px-1.5 py-0.2 rounded bg-[#1A2130] border border-[#2A3549] text-[10.5px] text-[#C5D2E8]"
                          >
                            #{tag}
                          </span>
                        ))}
                      </div>
                    )}
                    {selectedProject.description && (
                      <p className="text-[12px] text-[#B8C4DA] leading-relaxed">
                        {selectedProject.description}
                      </p>
                    )}
                  </div>

                  <div className="flex flex-wrap items-center gap-1.5 shrink-0">
                    {liveBranches.length > 1 && (
                      <select
                        aria-label="切换工程分支"
                        data-testid="project-branch-select"
                        disabled={versionBusy}
                        value={activeBranch}
                        onChange={(e) => void handleSwitchBranch(e.target.value)}
                        className="h-8 px-2 rounded-lg bg-[#0B0E13] border border-[#2E466E] text-[12px] font-mono-num text-[#BBD7FF] focus:outline-none focus:border-[#4F8CFF] disabled:opacity-50"
                      >
                        {liveBranches.map((b) => (
                          <option key={b} value={b}>
                            分支: {b}
                          </option>
                        ))}
                      </select>
                    )}
                    {selectedDetail.revisions.length > 0 && (
                      <select
                        aria-label="选择工程修订版本"
                        data-testid="project-revision-select"
                        value={selectedRevisionNo ?? selectedProject.currentRevisionNo}
                        onChange={(e) => handleRevisionChange(Number(e.target.value))}
                        className="h-8 px-2 rounded-lg bg-[#0B0E13] border border-[#2C374C] text-[12px] font-mono-num text-[#E2E8F4] focus:outline-none focus:border-[#4F8CFF]"
                      >
                        {selectedDetail.revisions.map((r) => (
                          <option key={r.id} value={r.revisionNo}>
                            r{r.revisionNo} · {r.fileCount} 文件
                          </option>
                        ))}
                      </select>
                    )}
                    <button
                      type="button"
                      data-testid="project-edit-meta-btn"
                      onClick={handleOpenEditForm}
                      className="h-8 px-2.5 rounded-lg bg-[#1A2232] hover:bg-[#232E44] border border-[#2F3E59] text-[11.5px] text-[#CFE0FF] inline-flex items-center gap-1 cursor-pointer"
                    >
                      <Pencil className="w-3.5 h-3.5" />
                      <span>编辑信息</span>
                    </button>
                    {!isDockerServer && selectedProject.localDir && onOpenFolder && (
                      <button
                        type="button"
                        data-testid="project-open-folder-btn"
                        onClick={() => onOpenFolder(selectedProject.localDir)}
                        className="h-8 px-2.5 rounded-lg bg-[#1A2232] hover:bg-[#232E44] border border-[#2F3E59] text-[11.5px] text-[#CFE0FF] inline-flex items-center gap-1 cursor-pointer"
                      >
                        <FolderOpen className="w-3.5 h-3.5" />
                        <span>打开目录</span>
                      </button>
                    )}
                    {confirmDeleteSlug === selectedProject.slug ? (
                      <div className="inline-flex items-center gap-1">
                        <button
                          type="button"
                          data-testid="project-delete-confirm-btn"
                          disabled={deletingSlug === selectedProject.slug}
                          onClick={() => void handleDeleteProject(selectedProject.slug)}
                          className="h-8 px-2.5 rounded-lg bg-rose-600 hover:bg-rose-500 disabled:opacity-50 text-[11.5px] font-semibold text-white cursor-pointer"
                        >
                          {deletingSlug === selectedProject.slug ? '删除中…' : '确认删除'}
                        </button>
                        <button
                          type="button"
                          onClick={() => setConfirmDeleteSlug(null)}
                          className="h-8 px-2 rounded-lg bg-[#1C2230] border border-[#2E384D] text-[11.5px] text-[#B8C4DA] cursor-pointer"
                        >
                          取消
                        </button>
                      </div>
                    ) : (
                      <button
                        type="button"
                        data-testid="project-delete-btn"
                        onClick={() => setConfirmDeleteSlug(selectedProject.slug)}
                        className="h-8 px-2.5 rounded-lg bg-rose-500/12 hover:bg-rose-500/22 border border-rose-400/35 text-[11.5px] text-rose-200 inline-flex items-center gap-1 cursor-pointer"
                      >
                        <Trash2 className="w-3.5 h-3.5" />
                        <span>删除工程</span>
                      </button>
                    )}
                  </div>
                </div>

                {selectedRevisionMeta?.changelog && (
                  <div className="flex items-center gap-1.5 text-[11px] text-[#9BB0D4] pt-1 border-t border-[#202735]">
                    <Clock className="w-3 h-3 shrink-0" />
                    <span>
                      r{selectedRevisionMeta.revisionNo} 备注：{selectedRevisionMeta.changelog}
                    </span>
                  </div>
                )}

                {/* Inline Edit Metadata Form */}
                {showEditForm && (
                  <div
                    data-testid="project-edit-form"
                    className="pt-3 border-t border-[#222938] space-y-2.5 text-[11.5px]"
                  >
                    <div className="grid grid-cols-1 md:grid-cols-3 gap-2.5">
                      <label className="space-y-1 text-[#9BA6BC]">
                        <span>工程名称</span>
                        <input
                          type="text"
                          value={editName}
                          onChange={(e) => setEditName(e.target.value)}
                          className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#2C374C] text-white"
                        />
                      </label>
                      <label className="space-y-1 text-[#9BA6BC]">
                        <span>工程类型</span>
                        <input
                          type="text"
                          value={editType}
                          onChange={(e) => setEditType(e.target.value)}
                          className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#2C374C] text-white font-mono-num"
                        />
                      </label>
                      <label className="space-y-1 text-[#9BA6BC]">
                        <span>状态</span>
                        <select
                          value={editStatus}
                          onChange={(e) => setEditStatus(e.target.value as ProjectStatus)}
                          className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#2C374C] text-white"
                        >
                          {PROJECT_STATUS_OPTIONS.filter((o) => o.key !== '').map((o) => (
                            <option key={o.key} value={o.key}>
                              {o.label}
                            </option>
                          ))}
                        </select>
                      </label>
                    </div>
                    <div className="grid grid-cols-1 md:grid-cols-2 gap-2.5">
                      <label className="space-y-1 text-[#9BA6BC]">
                        <span>本机工程目录</span>
                        <input
                          type="text"
                          autoComplete="off"
                          value={editLocalDir}
                          onChange={(e) => setEditLocalDir(e.target.value)}
                          className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#2C374C] text-white font-mono-num"
                        />
                      </label>
                      <label className="space-y-1 text-[#9BA6BC]">
                        <span>标签（逗号分隔）</span>
                        <input
                          type="text"
                          value={editTags}
                          onChange={(e) => setEditTags(e.target.value)}
                          className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#2C374C] text-white"
                        />
                      </label>
                    </div>
                    <label className="block space-y-1 text-[#9BA6BC]">
                      <span>说明</span>
                      <textarea
                        rows={2}
                        value={editDesc}
                        onChange={(e) => setEditDesc(e.target.value)}
                        className="w-full px-2.5 py-1.5 rounded-lg bg-[#0B0E13] border border-[#2C374C] text-white resize-none"
                      />
                    </label>
                    <div className="flex justify-end gap-2">
                      <button
                        type="button"
                        onClick={() => setShowEditForm(false)}
                        className="h-7.5 px-3 rounded-lg bg-[#1B2230] border border-[#2C3649] text-[#B8C4DA] cursor-pointer"
                      >
                        取消
                      </button>
                      <button
                        type="button"
                        disabled={savingMeta}
                        onClick={() => void handleSaveEditMeta()}
                        className="h-7.5 px-3 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-50 text-white font-semibold inline-flex items-center gap-1 cursor-pointer"
                      >
                        {savingMeta && <Loader2 className="w-3 h-3 animate-spin" />}
                        <span>保存修改</span>
                      </button>
                    </div>
                  </div>
                )}
              </section>

              {/* Historical Revision Banner */}
              {isViewingHistory && selectedRevisionNo !== undefined && (
                <div
                  data-testid="project-historical-banner"
                  className="px-4 py-2.5 rounded-xl bg-amber-500/12 border border-amber-400/40 flex flex-wrap items-center justify-between gap-2 text-[12px] text-amber-100"
                >
                  <div className="flex items-center gap-2">
                    <History className="w-4 h-4 text-amber-300 shrink-0" />
                    <span>
                      正在查看历史修订{' '}
                      <span className="font-mono-num font-semibold text-white">
                        r{selectedRevisionNo}
                      </span>
                      （当前分支 <span className="font-mono-num">{activeBranch}</span> HEAD 为{' '}
                      <span className="font-mono-num font-semibold text-white">
                        r{selectedProject.currentRevisionNo}
                      </span>
                      ）
                    </span>
                  </div>
                  <button
                    type="button"
                    data-testid="project-return-head-btn"
                    onClick={handleReturnToHead}
                    className="h-7 px-3 rounded-lg bg-amber-500/25 hover:bg-amber-500/35 border border-amber-400/50 text-[11.5px] font-semibold text-amber-50 cursor-pointer"
                  >
                    返回当前 HEAD
                  </button>
                </div>
              )}

              {/* Section 1: Version History & Branch Management */}
              <ProjectVersionTimeline
                projectSlug={selectedProject.slug}
                activeBranch={activeBranch}
                currentRevisionNo={selectedProject.currentRevisionNo}
                selectedRevisionNo={selectedRevisionNo}
                revisions={selectedDetail.revisions}
                refs={selectedDetail.refs ?? []}
                isDockerServer={isDockerServer}
                diffResult={diffResult}
                diffLoading={diffLoading}
                diffError={diffError}
                busy={versionBusy}
                lastPruneResult={lastPruneResult}
                onSelectRevision={handleRevisionChange}
                onSwitchBranch={handleSwitchBranch}
                onCreateRef={handleCreateRef}
                onDeleteRef={handleDeleteRef}
                onUpdateRevision={handleUpdateRevision}
                onCompare={handleCompareRevisions}
                onClearCompare={handleClearCompare}
                onRollback={handleRollbackRevision}
                onPrune={handlePruneRevisions}
                onRestoreToDisk={!isDockerServer ? handleRestoreToDisk : undefined}
              />

              {/* Section 2: Extensible References & Dependency Check */}
              <section
                data-testid="project-references-section"
                className="rounded-xl bg-[#14171D] border border-[#242B38] p-4 space-y-3"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <Link2 className="w-4 h-4 text-[#6EA8FF]" />
                    <div>
                      <div className="flex flex-wrap items-center gap-2">
                        <h3 className="text-[13.5px] font-semibold text-white">
                          关联引用资产（支持 PMX / BL / VMD / 音频 / 场景 / 参考图 / 工具包 / 任意自定义）
                        </h3>
                        {hasSnapshotRefs && (
                          <span
                            data-testid="project-refs-mode-badge"
                            className={`px-2 py-0.5 rounded-full border text-[10px] font-medium ${
                              showSnapshotRefs
                                ? 'bg-amber-500/15 border-amber-400/40 text-amber-200'
                                : 'bg-sky-500/15 border-sky-400/40 text-sky-200'
                            }`}
                          >
                            {showSnapshotRefs
                              ? `历史快照引用 r${selectedRevisionNo}`
                              : '当前工程引用'}
                          </span>
                        )}
                      </div>
                      {hasSnapshotRefs && (
                        <div className="mt-1 flex items-center gap-1.5 text-[10.5px]">
                          <button
                            type="button"
                            data-testid="project-refs-toggle-snapshot"
                            onClick={() => setRefViewMode('snapshot')}
                            className={`px-2 py-0.5 rounded border cursor-pointer ${
                              showSnapshotRefs
                                ? 'bg-amber-500/20 border-amber-400/50 text-amber-100'
                                : 'bg-[#0F1218] border-[#273041] text-[#8FA0BC] hover:text-white'
                            }`}
                          >
                            查看快照 r{selectedRevisionNo}
                          </button>
                          <button
                            type="button"
                            data-testid="project-refs-toggle-current"
                            onClick={() => setRefViewMode('current')}
                            className={`px-2 py-0.5 rounded border cursor-pointer ${
                              !showSnapshotRefs
                                ? 'bg-sky-500/20 border-sky-400/50 text-sky-100'
                                : 'bg-[#0F1218] border-[#273041] text-[#8FA0BC] hover:text-white'
                            }`}
                          >
                            查看/编辑当前工程 ({selectedDetail.references.length})
                          </button>
                        </div>
                      )}
                    </div>
                  </div>
                  <div className="flex items-center gap-2">
                    <button
                      type="button"
                      data-testid="project-check-deps-btn"
                      disabled={checkingDeps}
                      onClick={() => void handleCheckDependencies()}
                      className="h-7.5 px-3 rounded-lg bg-[#1E2A3F] hover:bg-[#293955] disabled:opacity-50 border border-[#344B70] text-[11.5px] font-medium text-[#CBE0FF] inline-flex items-center gap-1.5 cursor-pointer"
                    >
                      {checkingDeps ? (
                        <Loader2 className="w-3.5 h-3.5 animate-spin" />
                      ) : (
                        <ShieldCheck className="w-3.5 h-3.5" />
                      )}
                      <span>检查依赖</span>
                    </button>
                    <button
                      type="button"
                      data-testid="project-add-ref-btn"
                      onClick={() => {
                        setShowAddRefForm((v) => {
                          const next = !v;
                          if (next && hasSnapshotRefs) {
                            setRefViewMode('current');
                          }
                          return next;
                        });
                      }}
                      className="h-7.5 px-3 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] text-[11.5px] font-semibold text-white inline-flex items-center gap-1 cursor-pointer"
                    >
                      <Plus className="w-3.5 h-3.5" />
                      <span>添加引用</span>
                    </button>
                  </div>
                </div>

                {/* Dependency Health Strip */}
                {depReport && (
                  <div
                    data-testid="project-deps-report"
                    className="p-2.5 rounded-lg bg-[#0F1218] border border-[#232B3A] flex flex-wrap items-center gap-2 text-[11px]"
                  >
                    <span className="font-semibold text-[#DCEBFF]">依赖检查汇总：</span>
                    <span className="px-2 py-0.5 rounded-full bg-emerald-500/15 border border-emerald-400/35 text-emerald-200 font-mono-num">
                      全部就绪 {depReport.okCount}
                    </span>
                    <span className="px-2 py-0.5 rounded-full bg-amber-500/15 border border-amber-400/35 text-amber-200 font-mono-num">
                      有新版 {depReport.outdatedCount}
                    </span>
                    <span className="px-2 py-0.5 rounded-full bg-sky-500/15 border border-sky-400/35 text-sky-200 font-mono-num">
                      未缓存 {depReport.notHydratedCount}
                    </span>
                    <span className="px-2 py-0.5 rounded-full bg-rose-500/15 border border-rose-400/35 text-rose-200 font-mono-num">
                      缺失 {depReport.missingCount}
                    </span>
                    <span className="px-2 py-0.5 rounded-full bg-slate-500/15 border border-slate-400/35 text-slate-300 font-mono-num">
                      外部 {depReport.externalCount}
                    </span>
                  </div>
                )}

                {/* Add Reference Form */}
                {showAddRefForm && (
                  <div
                    data-testid="project-ref-form"
                    className="p-3 rounded-xl bg-[#0F1218] border border-[#2D3B55] space-y-2.5 text-[11.5px]"
                  >
                    <div className="grid grid-cols-1 md:grid-cols-2 gap-2.5">
                      <div className="space-y-1">
                        <label className="text-[#9BA6BC] block" htmlFor="project-ref-kind">
                          引用类型 refKind（支持任意自定义）
                        </label>
                        <input
                          id="project-ref-kind"
                          type="text"
                          data-testid="project-ref-kind-input"
                          value={refKind}
                          onChange={(e) => setRefKind(e.target.value)}
                          placeholder="pmx / blend / vmd / custom_lut"
                          className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#2C374C] text-white font-mono-num focus:outline-none focus:border-[#4F8CFF]"
                        />
                        <div className="flex flex-wrap gap-1">
                          {REF_KIND_PRESETS.map((k) => (
                            <button
                              key={k}
                              type="button"
                              onClick={() => setRefKind(k)}
                              className={`px-1.5 py-0.5 rounded border text-[10px] font-mono-num cursor-pointer ${
                                refKind === k
                                  ? 'bg-[#24324C] border-[#4F8CFF]/60 text-[#A8C9FF]'
                                  : 'bg-[#12161E] border-[#252D3D] text-[#8F99AD] hover:text-white'
                              }`}
                            >
                              {k}
                            </button>
                          ))}
                        </div>
                      </div>

                      <div className="space-y-1">
                        <label className="text-[#9BA6BC] block" htmlFor="project-ref-target-type">
                          目标类型 targetType
                        </label>
                        <select
                          id="project-ref-target-type"
                          data-testid="project-ref-target-type-select"
                          value={refTargetType}
                          onChange={(e) => setRefTargetType(e.target.value as ProjectRefTargetType)}
                          className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#2C374C] text-white focus:outline-none focus:border-[#4F8CFF]"
                        >
                          {REF_TARGET_TYPE_OPTIONS.map((opt) => (
                            <option key={opt.key} value={opt.key}>
                              {opt.label}
                            </option>
                          ))}
                        </select>

                        {/* Smart Dropdown */}
                        {(refTargetType === 'asset' || refTargetType === 'version') &&
                          allVariants.length > 0 && (
                            <select
                              aria-label="从资产库快速选择"
                              data-testid="project-ref-smart-select"
                              value=""
                              onChange={(e) => handleSmartPickTarget(e.target.value)}
                              className="w-full h-7.5 px-2 rounded-lg bg-[#111622] border border-[#2A3750] text-[11px] text-[#CBE0FF]"
                            >
                              <option value="">-- 从资产库快速选择 ({allVariants.length}) --</option>
                              {allVariants.map((v) => (
                                <option key={v.id} value={v.assetId || v.id}>
                                  {v.characterName} / {v.skinName} / {v.name}
                                </option>
                              ))}
                            </select>
                          )}
                        {refTargetType === 'tool_bundle' && toolBundles.length > 0 && (
                          <select
                            aria-label="从工具包快速选择"
                            data-testid="project-ref-smart-select"
                            value=""
                            onChange={(e) => handleSmartPickTarget(e.target.value)}
                            className="w-full h-7.5 px-2 rounded-lg bg-[#111622] border border-[#2A3750] text-[11px] text-[#CBE0FF]"
                          >
                            <option value="">-- 从工具包快速选择 ({toolBundles.length}) --</option>
                            {toolBundles.map((b) => (
                              <option key={b.slug} value={b.slug}>
                                {b.name} ({b.slug} · r{b.currentRevisionNo})
                              </option>
                            ))}
                          </select>
                        )}
                        {refTargetType === 'reference_set' && referenceSets.length > 0 && (
                          <select
                            aria-label="从参考图集快速选择"
                            data-testid="project-ref-smart-select"
                            value=""
                            onChange={(e) => handleSmartPickTarget(e.target.value)}
                            className="w-full h-7.5 px-2 rounded-lg bg-[#111622] border border-[#2A3750] text-[11px] text-[#CBE0FF]"
                          >
                            <option value="">-- 从参考图集快速选择 ({referenceSets.length}) --</option>
                            {referenceSets.map((r) => (
                              <option key={r.assetId} value={r.assetId}>
                                {r.title} ({r.characterName || '未分组'})
                              </option>
                            ))}
                          </select>
                        )}
                      </div>
                    </div>

                    <div className="grid grid-cols-1 md:grid-cols-3 gap-2.5">
                      <label className="space-y-1 text-[#9BA6BC]">
                        <span>目标 ID / 外部路径 (targetId)</span>
                        <input
                          type="text"
                          data-testid="project-ref-target-id-input"
                          value={refTargetId}
                          onChange={(e) => setRefTargetId(e.target.value)}
                          placeholder="assetId / slug / 本地或 URL 路径"
                          className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#2C374C] text-white font-mono-num"
                        />
                      </label>
                      <label className="space-y-1 text-[#9BA6BC]">
                        <span>锁定版本 / 提交 (targetCommitId)</span>
                        <input
                          type="text"
                          data-testid="project-ref-commit-input"
                          value={refTargetCommitId}
                          onChange={(e) => setRefTargetCommitId(e.target.value)}
                          placeholder="可选，例如 commitId 或 r2"
                          className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#2C374C] text-white font-mono-num"
                        />
                      </label>
                      <label className="space-y-1 text-[#9BA6BC]">
                        <span>分支 (targetBranch)</span>
                        <input
                          type="text"
                          value={refTargetBranch}
                          onChange={(e) => setRefTargetBranch(e.target.value)}
                          placeholder="可选，如 main"
                          className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#2C374C] text-white font-mono-num"
                        />
                      </label>
                    </div>

                    <div className="grid grid-cols-1 md:grid-cols-3 gap-2.5">
                      <label className="space-y-1 text-[#9BA6BC]">
                        <span>角色/用途标签 (roleLabel)</span>
                        <input
                          type="text"
                          data-testid="project-ref-role-input"
                          value={refRoleLabel}
                          onChange={(e) => setRefRoleLabel(e.target.value)}
                          placeholder="如：主角 / 主舞动作 / 调色"
                          className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#2C374C] text-white"
                        />
                      </label>
                      <label className="space-y-1 text-[#9BA6BC]">
                        <span>显示名称 (displayName)</span>
                        <input
                          type="text"
                          data-testid="project-ref-display-input"
                          value={refDisplayName}
                          onChange={(e) => setRefDisplayName(e.target.value)}
                          placeholder="如：安克雷奇-睡衣 v1.2"
                          className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#2C374C] text-white"
                        />
                      </label>
                      <label className="space-y-1 text-[#9BA6BC]">
                        <span>备注 (notes)</span>
                        <input
                          type="text"
                          value={refNotes}
                          onChange={(e) => setRefNotes(e.target.value)}
                          placeholder="可选说明"
                          className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#2C374C] text-white"
                        />
                      </label>
                    </div>

                    <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
                      <label className="inline-flex items-center gap-1.5 text-[#CBD5E8] cursor-pointer select-none">
                        <input
                          type="checkbox"
                          checked={refRequired}
                          onChange={(e) => setRefRequired(e.target.checked)}
                          className="rounded border-[#39455D] bg-[#0C0F14] text-[#4F8CFF]"
                        />
                        <span>必需依赖 (required)</span>
                      </label>
                      <div className="flex items-center gap-2">
                        <button
                          type="button"
                          onClick={() => setShowAddRefForm(false)}
                          className="h-7.5 px-3 rounded-lg bg-[#1B2230] border border-[#2C3649] text-[#B8C4DA] cursor-pointer"
                        >
                          取消
                        </button>
                        <button
                          type="button"
                          data-testid="project-save-ref-btn"
                          disabled={savingRef}
                          onClick={() => void handleAddReference()}
                          className="h-7.5 px-3 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-50 text-white font-semibold inline-flex items-center gap-1 cursor-pointer"
                        >
                          {savingRef && <Loader2 className="w-3 h-3 animate-spin" />}
                          <span>保存引用</span>
                        </button>
                      </div>
                    </div>
                  </div>
                )}

                {/* References Table */}
                {displayedReferences.length === 0 ? (
                  <div className="py-6 text-center text-[12px] text-[#788296] rounded-lg bg-[#0F1218] border border-[#202735]">
                    {showSnapshotRefs
                      ? `历史修订 r${selectedRevisionNo} 当时未记录关联引用。`
                      : '暂未关联任何引用资产。点击「+ 添加引用」登记 PMX / BL / VMD / 工具包或自定义引用。'}
                  </div>
                ) : (
                  <div className="overflow-x-auto rounded-lg border border-[#222938]">
                    <table className="w-full text-left border-collapse text-[11.5px]">
                      <thead>
                        <tr className="bg-[#12161E] border-b border-[#222938] text-[#8FA0BC]">
                          <th className="py-2 px-3 font-medium">类型</th>
                          <th className="py-2 px-3 font-medium">角色/用途</th>
                          <th className="py-2 px-3 font-medium">名称</th>
                          <th className="py-2 px-3 font-medium">目标 / 版本</th>
                          <th className="py-2 px-3 font-medium">依赖状态</th>
                          <th className="py-2 px-3 font-medium text-right">操作</th>
                        </tr>
                      </thead>
                      <tbody className="divide-y divide-[#1C222E] bg-[#0D1015]">
                        {displayedReferences.map((r) => {
                          const dep = showSnapshotRefs ? undefined : depByRefId.get(r.id);
                          const matchedVariant =
                            (r.targetType === 'asset' || r.targetType === 'version') &&
                            r.targetId
                              ? variantMatchMap.get(r.targetId) ?? null
                              : null;
                          return (
                            <tr
                              key={r.id}
                              data-testid={`project-ref-row-${r.id}`}
                              className="hover:bg-[#131823]"
                            >
                              <td className="py-2 px-3 whitespace-nowrap">
                                <span className="px-1.5 py-0.5 rounded bg-[#182234] border border-[#2D3D5A] text-[10.5px] font-mono-num text-[#A8C9FF]">
                                  {r.refKind}
                                </span>
                              </td>
                              <td className="py-2 px-3 text-[#C8D4EA] whitespace-nowrap">
                                {r.roleLabel || '—'}
                              </td>
                              <td className="py-2 px-3">
                                <div className="font-medium text-white">
                                  {r.displayName || dep?.resolvedName || r.targetId || '未命名引用'}
                                </div>
                                {r.notes && (
                                  <div className="text-[10.5px] text-[#7D879B] truncate max-w-[240px]">
                                    {r.notes}
                                  </div>
                                )}
                              </td>
                              <td className="py-2 px-3 font-mono-num text-[10.5px] text-[#98A6C0]">
                                <div>
                                  <span className="text-[#6F7C94]">{r.targetType}: </span>
                                  {r.targetId || '—'}
                                </div>
                                {(r.targetCommitId || r.targetBranch) && (
                                  <div className="text-[#7892BF]">
                                    {r.targetBranch ? `${r.targetBranch}` : ''}
                                    {r.targetBranch && r.targetCommitId ? ' @ ' : ''}
                                    {r.targetCommitId ? shortHash(r.targetCommitId, 12) : ''}
                                  </div>
                                )}
                              </td>
                              <td className="py-2 px-3">
                                {dep ? (
                                  <div className="space-y-0.5">
                                    <span
                                      className={`inline-flex px-1.5 py-0.5 rounded border text-[10px] font-medium ${
                                        depStatusMeta(dep.status).cls
                                      }`}
                                    >
                                      {depStatusMeta(dep.status).label}
                                    </span>
                                    {dep.message && (
                                      <div className="text-[10px] text-[#8E98AD] max-w-[220px]">
                                        {dep.message}
                                      </div>
                                    )}
                                  </div>
                                ) : (
                                  <span className="text-[10.5px] text-[#667085]">
                                    {showSnapshotRefs ? '快照记录' : '未检查'}
                                  </span>
                                )}
                              </td>
                              <td className="py-2 px-3 whitespace-nowrap text-right">
                                <div className="inline-flex items-center gap-1.5">
                                  {(r.targetType === 'asset' || r.targetType === 'version') &&
                                    onJumpToVariant &&
                                    r.targetId && (
                                      <button
                                        type="button"
                                        data-testid={`project-ref-locate-${r.id}`}
                                        onClick={() =>
                                          onJumpToVariant(
                                            matchedVariant?.id ?? r.targetId,
                                            r.targetCommitId || null,
                                          )
                                        }
                                        className="h-6.5 px-2 rounded bg-[#1A2538] hover:bg-[#243450] border border-[#314568] text-[10.5px] text-[#B8D5FF] inline-flex items-center gap-1 cursor-pointer"
                                      >
                                        <ExternalLink className="w-3 h-3" />
                                        <span>定位资产</span>
                                      </button>
                                    )}
                                  {showSnapshotRefs ? (
                                    <span className="text-[10px] text-[#7B889E] px-1">只读快照</span>
                                  ) : (
                                    <button
                                      type="button"
                                      data-testid={`project-ref-remove-${r.id}`}
                                      disabled={removingRefId === r.id}
                                      onClick={() => void handleDeleteReference(r.id)}
                                      title="移除此引用"
                                      className="h-6.5 w-6.5 rounded bg-rose-500/12 hover:bg-rose-500/24 border border-rose-400/30 text-rose-200 inline-flex items-center justify-center cursor-pointer disabled:opacity-50"
                                    >
                                      <Trash2 className="w-3 h-3" />
                                    </button>
                                  )}
                                </div>
                              </td>
                            </tr>
                          );
                        })}
                      </tbody>
                    </table>
                  </div>
                )}
              </section>

              {/* Section 3: Directory Snapshot Sync & Cross-Machine Restore */}
              <section
                ref={syncSectionRef}
                data-testid="project-sync-section"
                className="rounded-xl bg-[#14171D] border border-[#242B38] p-4 space-y-3"
              >
                <div className="flex items-center gap-2">
                  <Package className="w-4 h-4 text-[#6EA8FF]" />
                  <h3 className="text-[13.5px] font-semibold text-white">
                    工程目录快照同步与跨机恢复
                  </h3>
                </div>

                {isDockerServer ? (
                  <div
                    data-testid="projects-docker-banner"
                    className="p-3.5 rounded-xl bg-sky-500/10 border border-sky-400/35 text-[12px] text-sky-100 flex items-start gap-2.5 leading-relaxed"
                  >
                    <Server className="w-4 h-4 text-sky-300 shrink-0 mt-0.5" />
                    <span>
                      当前为 NAS 主服务端（Docker），可浏览工程、管理引用资产并检查依赖状态。工程目录打包快照上传与跨机恢复到本地硬盘请在 Windows 桌面客户端执行。
                    </span>
                  </div>
                ) : (
                  <div className="grid grid-cols-1 xl:grid-cols-2 gap-3.5">
                    {/* Pack & Upload Snapshot */}
                    <div className="rounded-xl bg-[#0F1218] border border-[#232B3A] p-3.5 space-y-2.5 text-[11.5px]">
                      <div className="font-semibold text-white flex items-center gap-1.5">
                        <Upload className="w-3.5 h-3.5 text-[#6EA8FF]" />
                        <span>打包快照并同步 NAS</span>
                      </div>
                      <label className="block space-y-1 text-[#9BA6BC]">
                        <span>工程源目录</span>
                        <input
                          type="text"
                          autoComplete="off"
                          data-testid="project-pack-source-input"
                          value={packSourceDir}
                          onChange={(e) => setPackSourceDir(e.target.value)}
                          placeholder="例如：F:\Projects\EP01"
                          className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#273041] text-white font-mono-num focus:outline-none focus:border-[#4F8CFF]"
                        />
                      </label>
                      <div className="grid grid-cols-1 md:grid-cols-2 gap-2">
                        <div className="space-y-1 text-[#9BA6BC]">
                          <label htmlFor="project-pack-branch-input" className="block">
                            提交分支（可输入新分支直接分叉）
                          </label>
                          <input
                            id="project-pack-branch-input"
                            type="text"
                            autoComplete="off"
                            data-testid="project-pack-branch-input"
                            value={packBranchName}
                            onChange={(e) => setPackBranchName(e.target.value)}
                            placeholder={activeBranch}
                            className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#273041] text-white font-mono-num focus:outline-none focus:border-[#4F8CFF]"
                          />
                          {liveBranches.length > 0 && (
                            <div className="flex flex-wrap gap-1">
                              {liveBranches.map((b) => (
                                <button
                                  key={b}
                                  type="button"
                                  onClick={() => setPackBranchName(b)}
                                  className={`px-1.5 py-0.5 rounded border text-[10px] font-mono-num cursor-pointer ${
                                    packBranchName === b
                                      ? 'bg-[#24324C] border-[#4F8CFF]/60 text-[#A8C9FF]'
                                      : 'bg-[#12161E] border-[#252D3D] text-[#8F99AD] hover:text-white'
                                  }`}
                                >
                                  {b}
                                </button>
                              ))}
                            </div>
                          )}
                        </div>
                        <label className="block space-y-1 text-[#9BA6BC]">
                          <span>版本标签（可选）</span>
                          <input
                            type="text"
                            autoComplete="off"
                            data-testid="project-pack-label-input"
                            value={packVersionLabel}
                            onChange={(e) => setPackVersionLabel(e.target.value)}
                            placeholder="例如：v1.0-rough"
                            className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#273041] text-white font-mono-num focus:outline-none focus:border-[#4F8CFF]"
                          />
                        </label>
                      </div>
                      <label className="block space-y-1 text-[#9BA6BC]">
                        <span>修订备注 / Changelog（可选）</span>
                        <input
                          type="text"
                          data-testid="project-pack-changelog-input"
                          value={packChangelog}
                          onChange={(e) => setPackChangelog(e.target.value)}
                          placeholder="例如：完成镜头 01-03 渲染与调色"
                          className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#273041] text-white focus:outline-none focus:border-[#4F8CFF]"
                        />
                      </label>
                      <div className="flex flex-wrap items-center gap-4 text-[#CBD5E8]">
                        <label className="inline-flex items-center gap-2 cursor-pointer select-none">
                          <input
                            type="checkbox"
                            data-testid="project-pack-push-nas-checkbox"
                            checked={packPushToNas}
                            onChange={(e) => setPackPushToNas(e.target.checked)}
                            className="rounded border-[#39455D] bg-[#0C0F14] text-[#4F8CFF]"
                          />
                          <span>同时增量推送到 NAS</span>
                        </label>
                        <label className="inline-flex items-center gap-2 cursor-pointer select-none">
                          <input
                            type="checkbox"
                            data-testid="project-pack-release-checkbox"
                            checked={packIsRelease}
                            onChange={(e) => setPackIsRelease(e.target.checked)}
                            className="rounded border-[#39455D] bg-[#0C0F14] text-amber-400"
                          />
                          <span>标记为正式版</span>
                        </label>
                      </div>
                      <div className="flex flex-wrap items-center gap-2 pt-1">
                        <button
                          type="button"
                          data-testid="project-pack-upload-btn"
                          disabled={packingUpload || !packSourceDir.trim()}
                          onClick={() => void handlePackAndUpload()}
                          className="h-8.5 px-3.5 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-50 text-[12px] font-semibold text-white inline-flex items-center gap-1.5 cursor-pointer"
                        >
                          {packingUpload ? (
                            <Loader2 className="w-3.5 h-3.5 animate-spin" />
                          ) : (
                            <Upload className="w-3.5 h-3.5" />
                          )}
                          <span>压缩打包快照并同步 (→ r{nextRevNo})</span>
                        </button>
                        {runningUploadTask && (
                          <button
                            type="button"
                            disabled={cancellingTaskId === runningUploadTask.id}
                            onClick={() => void handleCancelTask(runningUploadTask.id)}
                            className="h-8.5 px-3 rounded-lg bg-rose-500/20 hover:bg-rose-500/30 disabled:opacity-50 border border-rose-400/45 text-[11.5px] font-medium text-rose-100 cursor-pointer"
                          >
                            {cancellingTaskId === runningUploadTask.id ? '取消中…' : '取消上传'}
                          </button>
                        )}
                      </div>

                      {lastPackResult && (
                        <div
                          data-testid="project-pack-result"
                          className={`p-2.5 rounded-lg border text-[11px] space-y-1 ${
                            lastPackResult.remoteError
                              ? 'bg-amber-500/10 border-amber-400/35 text-amber-100'
                              : 'bg-emerald-500/10 border-emerald-400/35 text-emerald-100'
                          }`}
                        >
                          <div className="flex items-center gap-1.5 font-semibold">
                            {lastPackResult.remoteError ? (
                              <AlertTriangle className="w-3.5 h-3.5 text-amber-300 shrink-0" />
                            ) : (
                              <CheckCircle2 className="w-3.5 h-3.5 text-emerald-300 shrink-0" />
                            )}
                            <span>{lastPackResult.message}</span>
                          </div>
                          <div className="font-mono-num opacity-90">
                            r{lastPackResult.localProject.project.currentRevisionNo} · 上传对象{' '}
                            {lastPackResult.uploadedBlobs} · 跳过重复 {lastPackResult.skippedBlobs} ·{' '}
                            {formatBytes(lastPackResult.uploadedBytes)}
                            {(lastPackResult.packedBatchCount ?? 0) > 0
                              ? ` · 压缩打包 ${lastPackResult.packedBatchCount} 批`
                              : ''}
                          </div>
                          {lastPackResult.remoteError && (
                            <div className="text-amber-200">
                              NAS 同步提示：{lastPackResult.remoteError}
                            </div>
                          )}
                        </div>
                      )}
                    </div>

                    {/* Cross-Machine Restore */}
                    <div className="rounded-xl bg-[#0F1218] border border-[#232B3A] p-3.5 space-y-2.5 text-[11.5px]">
                      <div className="font-semibold text-white flex items-center gap-1.5">
                        <Download className="w-3.5 h-3.5 text-emerald-400" />
                        <span>跨机拉取 / 恢复工程</span>
                      </div>
                      <label className="block space-y-1 text-[#9BA6BC]">
                        <span>恢复目标目录</span>
                        <input
                          type="text"
                          autoComplete="off"
                          data-testid="project-restore-target-input"
                          value={restoreTargetDir}
                          onChange={(e) => setRestoreTargetDir(e.target.value)}
                          placeholder="例如：D:\Projects\EP01"
                          className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#273041] text-white font-mono-num focus:outline-none focus:border-[#4F8CFF]"
                        />
                      </label>
                      <div className="flex flex-wrap items-center gap-4 text-[#CBD5E8]">
                        <label className="inline-flex items-center gap-1.5 cursor-pointer select-none">
                          <input
                            type="checkbox"
                            data-testid="project-restore-backup-checkbox"
                            checked={restoreBackup}
                            onChange={(e) => setRestoreBackup(e.target.checked)}
                            className="rounded border-[#39455D] bg-[#0C0F14] text-[#4F8CFF]"
                          />
                          <span>覆盖前自动备份</span>
                        </label>
                        <label className="inline-flex items-center gap-1.5 cursor-pointer select-none">
                          <input
                            type="checkbox"
                            data-testid="project-restore-mirror-checkbox"
                            checked={restoreExactMirror}
                            onChange={(e) => {
                              setRestoreExactMirror(e.target.checked);
                              setRestorePreview(null);
                            }}
                            className="rounded border-[#39455D] bg-[#0C0F14] text-amber-500"
                          />
                          <span>严格镜像</span>
                        </label>
                      </div>
                      {restoreExactMirror && (
                        <div className="p-2 rounded-lg bg-amber-500/12 border border-amber-400/35 text-[11px] text-amber-100 flex items-start gap-1.5">
                          <AlertTriangle className="w-3.5 h-3.5 text-amber-300 shrink-0 mt-0.5" />
                          <span>已开启严格镜像：目标目录中不在当前工程修订内的多余文件将被清理。</span>
                        </div>
                      )}
                      <div className="flex flex-wrap items-center gap-2 pt-1">
                        <button
                          type="button"
                          data-testid="project-restore-preview-btn"
                          disabled={previewingRestore || applyingRestore || !restoreTargetDir.trim()}
                          onClick={() => void handlePreviewRestore()}
                          className="h-8.5 px-3 rounded-lg bg-[#1E2A3F] hover:bg-[#293955] disabled:opacity-50 border border-[#344B70] text-[12px] font-medium text-[#CBE0FF] inline-flex items-center gap-1.5 cursor-pointer"
                        >
                          {previewingRestore ? (
                            <Loader2 className="w-3.5 h-3.5 animate-spin" />
                          ) : (
                            <Eye className="w-3.5 h-3.5" />
                          )}
                          <span>预览差异</span>
                        </button>
                        <button
                          type="button"
                          data-testid="project-restore-apply-btn"
                          disabled={applyingRestore || previewingRestore || !restoreTargetDir.trim()}
                          onClick={() => void handleApplyRestore()}
                          className="h-8.5 px-3.5 rounded-lg bg-emerald-600 hover:bg-emerald-500 disabled:opacity-50 text-[12px] font-semibold text-white inline-flex items-center gap-1.5 cursor-pointer"
                        >
                          {applyingRestore ? (
                            <Loader2 className="w-3.5 h-3.5 animate-spin" />
                          ) : (
                            <Download className="w-3.5 h-3.5" />
                          )}
                          <span>立即拉取恢复</span>
                        </button>
                        {runningRestoreTask && (
                          <button
                            type="button"
                            disabled={cancellingTaskId === runningRestoreTask.id}
                            onClick={() => void handleCancelTask(runningRestoreTask.id)}
                            className="h-8.5 px-3 rounded-lg bg-rose-500/20 hover:bg-rose-500/30 disabled:opacity-50 border border-rose-400/45 text-[11.5px] font-medium text-rose-100 cursor-pointer"
                          >
                            {cancellingTaskId === runningRestoreTask.id ? '取消中…' : '取消恢复'}
                          </button>
                        )}
                      </div>

                      {restorePreview && (
                        <div
                          data-testid="project-restore-preview"
                          className="p-2.5 rounded-lg bg-[#0B0E13] border border-[#2C3A52] space-y-2 text-[11px]"
                        >
                          <div className="flex items-center justify-between">
                            <span className="font-semibold text-[#DCEBFF]">
                              差异预览（r{restorePreview.revisionNo}）
                            </span>
                            <span className="px-1.5 py-0.2 rounded bg-[#182234] border border-[#2D3D5A] text-[10px] font-mono-num text-[#9AC0FF]">
                              来源：{restorePreview.sourceUsed}
                            </span>
                          </div>
                          <div className="grid grid-cols-2 sm:grid-cols-4 gap-1.5 font-mono-num">
                            <div className="px-2 py-1 rounded bg-emerald-500/10 border border-emerald-400/30 text-emerald-200">
                              新增 {restorePreview.toAddCount}
                              <div className="text-[10px] opacity-80">
                                {formatBytes(restorePreview.toAddBytes)}
                              </div>
                            </div>
                            <div className="px-2 py-1 rounded bg-sky-500/10 border border-sky-400/30 text-sky-200">
                              更新 {restorePreview.toUpdateCount}
                              <div className="text-[10px] opacity-80">
                                {formatBytes(restorePreview.toUpdateBytes)}
                              </div>
                            </div>
                            <div className="px-2 py-1 rounded bg-slate-500/10 border border-slate-400/25 text-slate-200">
                              一致 {restorePreview.unchangedCount}
                            </div>
                            <div className="px-2 py-1 rounded bg-amber-500/10 border border-amber-400/30 text-amber-200">
                              独有 {restorePreview.localOnlyCount}
                            </div>
                          </div>
                          {(restorePreview.sampleAdd.length > 0 ||
                            restorePreview.sampleUpdate.length > 0 ||
                            restorePreview.sampleLocalOnly.length > 0) && (
                            <div className="grid grid-cols-1 md:grid-cols-3 gap-1.5 text-[10px] font-mono-num">
                              {restorePreview.sampleAdd.length > 0 && (
                                <div className="rounded bg-[#10141C] border border-[#1E2635] p-1.5 space-y-0.5">
                                  <div className="text-emerald-300 font-sans font-medium">
                                    待新增示例
                                  </div>
                                  {restorePreview.sampleAdd.map((p) => (
                                    <div key={p} className="truncate text-[#C6D2E6]" title={p}>
                                      + {p}
                                    </div>
                                  ))}
                                </div>
                              )}
                              {restorePreview.sampleUpdate.length > 0 && (
                                <div className="rounded bg-[#10141C] border border-[#1E2635] p-1.5 space-y-0.5">
                                  <div className="text-sky-300 font-sans font-medium">
                                    待更新示例
                                  </div>
                                  {restorePreview.sampleUpdate.map((p) => (
                                    <div key={p} className="truncate text-[#C6D2E6]" title={p}>
                                      ~ {p}
                                    </div>
                                  ))}
                                </div>
                              )}
                              {restorePreview.sampleLocalOnly.length > 0 && (
                                <div className="rounded bg-[#10141C] border border-[#1E2635] p-1.5 space-y-0.5">
                                  <div className="text-amber-300 font-sans font-medium">
                                    本机独有示例
                                  </div>
                                  {restorePreview.sampleLocalOnly.map((p) => (
                                    <div key={p} className="truncate text-[#C6D2E6]" title={p}>
                                      ? {p}
                                    </div>
                                  ))}
                                </div>
                              )}
                            </div>
                          )}
                        </div>
                      )}

                      {restoreResult && (
                        <div
                          data-testid="project-restore-result"
                          className="p-2.5 rounded-lg bg-emerald-500/10 border border-emerald-400/35 text-[11px] text-emerald-100 space-y-1"
                        >
                          <div className="flex items-center gap-1.5 font-semibold">
                            <CheckCircle2 className="w-3.5 h-3.5 text-emerald-300 shrink-0" />
                            <span>{restoreResult.message}</span>
                          </div>
                          <div className="font-mono-num opacity-90">
                            新增 {restoreResult.addedFiles} · 更新 {restoreResult.updatedFiles} · 一致{' '}
                            {restoreResult.unchangedFiles} · 移除 {restoreResult.removedFiles} · 下载{' '}
                            {formatBytes(restoreResult.downloadedBytes)}
                          </div>
                          {restoreResult.backupDir && (
                            <div className="font-mono-num text-[10.5px] break-all">
                              备份目录：{restoreResult.backupDir}
                            </div>
                          )}
                        </div>
                      )}
                    </div>
                  </div>
                )}
              </section>

              {/* Section 4: Searchable Project File Manifest */}
              <section
                data-testid="project-files-section"
                className="rounded-xl bg-[#14171D] border border-[#242B38] overflow-hidden"
              >
                <div className="px-4 py-2.5 bg-[#12161E] border-b border-[#202632] flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <ChevronRight className="w-3.5 h-3.5 text-[#6EA8FF]" />
                    <span className="text-[12.5px] font-semibold text-[#C8D4EA]">
                      工程文件清单 ({filteredFiles.length} / {selectedDetail.files.length})
                    </span>
                  </div>
                  <div className="relative w-full sm:w-64">
                    <Search className="w-3.5 h-3.5 text-[#727B8E] absolute left-2.5 top-1/2 -translate-y-1/2" />
                    <input
                      type="text"
                      data-testid="project-file-filter-input"
                      aria-label="搜索工程文件"
                      value={fileFilter}
                      onChange={(e) => {
                        setFileFilter(e.target.value);
                        setFileLimitState({ key: '', limit: PROJECT_FILES_INITIAL_LIMIT });
                      }}
                      placeholder="搜索文件名、路径、类型或哈希…"
                      className="w-full h-7 pl-8 pr-2 rounded-md bg-[#0B0E13] border border-[#273041] text-[11px] text-white placeholder:text-[#667085] focus:outline-none focus:border-[#4F8CFF]"
                    />
                  </div>
                </div>
                <div className="max-h-[300px] overflow-y-auto divide-y divide-[#1A202B] bg-[#0D1015]">
                  {filteredFiles.length === 0 ? (
                    <div className="py-8 text-center text-[12px] text-[#758096]">
                      {selectedDetail.files.length === 0
                        ? '当前工程尚未打包文件快照。'
                        : '没有匹配的文件。'}
                    </div>
                  ) : (
                    visibleFiles.map((f) => {
                      const rm = fileRoleMeta(f.fileRole);
                      return (
                        <div
                          key={f.relPath}
                          data-testid="project-file-row"
                          className="px-4 py-1.5 flex items-center justify-between gap-3 text-[11.5px] hover:bg-[#141923]"
                        >
                          <div className="flex items-center gap-2 min-w-0">
                            <span
                              className={`px-1.5 py-0.2 rounded border text-[9.5px] font-mono-num shrink-0 ${rm.cls}`}
                            >
                              {rm.label}
                            </span>
                            <span
                              className="font-mono-num text-[#DCE4F2] truncate"
                              title={f.relPath}
                            >
                              {f.relPath}
                            </span>
                            {f.isExecutable && (
                              <span className="px-1 py-0.2 rounded bg-amber-500/15 border border-amber-400/35 text-[9px] font-mono-num text-amber-200 shrink-0">
                                EXEC
                              </span>
                            )}
                          </div>
                          <div className="flex items-center gap-3 font-mono-num text-[10.5px] text-[#7C889F] shrink-0">
                            <span>{shortHash(f.blake3Hash, 8)}</span>
                            <span className="w-16 text-right">{formatBytes(f.rawSize)}</span>
                          </div>
                        </div>
                      );
                    })
                  )}
                </div>
                {filteredFiles.length > effectiveVisibleFileLimit && (() => {
                  const shown = Math.min(effectiveVisibleFileLimit, filteredFiles.length);
                  const remaining = filteredFiles.length - effectiveVisibleFileLimit;
                  const loadMoreCount = Math.min(PROJECT_FILES_LOAD_STEP, remaining);
                  const isHuge = filteredFiles.length > PROJECT_FILES_SHOW_ALL_CAP;
                  const largeStepCount = Math.min(PROJECT_FILES_LARGE_STEP, remaining);
                  return (
                    <div
                      data-testid="project-files-pagination"
                      className="px-4 py-2 bg-[#12161E] border-t border-[#202632] flex flex-wrap items-center justify-between gap-2 text-[11px]"
                    >
                      <div className="flex flex-wrap items-center gap-2 text-[#9AA8C1] font-mono-num">
                        <span>
                          已显示 {shown} / {filteredFiles.length} 个文件
                        </span>
                        {isHuge && (
                          <span className="font-sans text-[10.5px] text-amber-300/85">
                            建议输入关键词过滤，或分批加载
                          </span>
                        )}
                      </div>
                      <div className="flex items-center gap-1.5">
                        <button
                          type="button"
                          data-testid="project-files-load-more"
                          onClick={() =>
                            setFileLimitState((prev) => {
                              const current =
                                prev.key === currentLimitKey
                                  ? prev.limit
                                  : PROJECT_FILES_INITIAL_LIMIT;
                              return {
                                key: currentLimitKey,
                                limit: Math.min(
                                  filteredFiles.length,
                                  current + PROJECT_FILES_LOAD_STEP,
                                ),
                              };
                            })
                          }
                          className="h-6.5 px-2.5 rounded-md bg-[#1D273A] hover:bg-[#273550] border border-[#314466] text-[11px] font-medium text-[#D6E6FF] cursor-pointer"
                        >
                          再加载 {loadMoreCount} 项
                        </button>
                        {isHuge ? (
                          remaining > PROJECT_FILES_LOAD_STEP && (
                            <button
                              type="button"
                              data-testid="project-files-load-more-large"
                              onClick={() =>
                                setFileLimitState((prev) => {
                                  const current =
                                    prev.key === currentLimitKey
                                      ? prev.limit
                                      : PROJECT_FILES_INITIAL_LIMIT;
                                  return {
                                    key: currentLimitKey,
                                    limit: Math.min(
                                      filteredFiles.length,
                                      current + PROJECT_FILES_LARGE_STEP,
                                    ),
                                  };
                                })
                              }
                              className="h-6.5 px-2.5 rounded-md bg-[#171E2B] hover:bg-[#222C3F] border border-[#2C374C] text-[11px] text-[#B8C6DF] cursor-pointer"
                            >
                              再加载 {largeStepCount} 项
                            </button>
                          )
                        ) : (
                          <button
                            type="button"
                            data-testid="project-files-show-all"
                            onClick={() =>
                              setFileLimitState({
                                key: currentLimitKey,
                                limit: filteredFiles.length,
                              })
                            }
                            className="h-6.5 px-2.5 rounded-md bg-[#171E2B] hover:bg-[#222C3F] border border-[#2C374C] text-[11px] text-[#B8C6DF] cursor-pointer"
                          >
                            显示全部 ({filteredFiles.length})
                          </button>
                        )}
                      </div>
                    </div>
                  );
                })()}
              </section>
            </>
          )}
        </div>
      </div>
    </div>
  );
}

export default ProjectsView;
