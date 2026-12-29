import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Download,
  Eye,
  FolderSearch,
  HardDrive,
  Info,
  Loader2,
  Package,
  RefreshCw,
  Search,
  Server,
  ShieldCheck,
  Trash2,
  Upload,
  Wrench,
} from 'lucide-react';
import { collabApi, formatCfAccessError } from '../api/collabApi';
import { ApiHttpError } from '../api/vaultApi';
import type {
  LiveTransferStatus,
  LocalBlenderVersionSource,
  LocalToolDiscoveryResult,
  PackUploadToolRequest,
  PackUploadToolResult,
  ToolAlignApplyResult,
  ToolAlignPreview,
  ToolBundleDetail,
  ToolBundleKind,
  ToolBundleSummary,
} from '../types/collab';
import { formatBytes, formatRelativeTime, shortHash } from '../utils/format';

export interface ToolsAlignPanelProps {
  isDockerServer: boolean;
  liveTransfers?: LiveTransferStatus | null;
  onNotify?: (kind: 'success' | 'error' | 'info', title: string, detail?: string) => void;
  onLocalConfigSaved?: () => Promise<void> | void;
}

const TOOL_KIND_OPTIONS: Array<{ key: '' | ToolBundleKind; label: string }> = [
  { key: '', label: '全部' },
  { key: 'pmxeditor_full', label: 'PE 完整套件' },
  { key: 'pmxeditor_plugins', label: 'PE 插件配置' },
  { key: 'blender_addons', label: 'Blender 插件' },
  { key: 'custom_tool', label: '自定义工具' },
];

function toolKindMeta(kind: string): { label: string; cls: string } {
  switch (kind) {
    case 'pmxeditor_full':
      return {
        label: 'PE 完整套件',
        cls: 'bg-sky-500/15 border-sky-400/35 text-sky-200',
      };
    case 'pmxeditor_plugins':
      return {
        label: 'PE 插件配置',
        cls: 'bg-cyan-500/15 border-cyan-400/35 text-cyan-200',
      };
    case 'blender_addons':
      return {
        label: 'Blender 插件',
        cls: 'bg-orange-500/15 border-orange-400/35 text-orange-200',
      };
    default:
      return {
        label: '自定义工具',
        cls: 'bg-violet-500/15 border-violet-400/35 text-violet-200',
      };
  }
}

function errMessage(err: unknown): string {
  const cfMsg = formatCfAccessError(err);
  if (cfMsg) return cfMsg;
  if (err instanceof ApiHttpError) return err.message;
  if (err instanceof Error) return err.message;
  return '操作失败，请稍后重试';
}

function blenderDefaultSlug(version: string): string {
  const safe = version.trim().replace(/\./g, '-').replace(/[^a-z0-9-]/gi, '').toLowerCase();
  return safe ? `blender-${safe}-addons` : 'blender-addons';
}

function getAllBlenderItems(src: LocalBlenderVersionSource | null) {
  if (!src) return [];
  return [...(src.addonItems ?? []), ...(src.extensionItems ?? [])];
}

function suggestAlignTargetDir(
  bundle: ToolBundleSummary | null,
  discovery: LocalToolDiscoveryResult | null,
): string {
  if (!bundle) return '';
  if (bundle.kind === 'pmxeditor_full' || bundle.kind === 'pmxeditor_plugins') {
    return discovery?.pmxEditor?.rootDir || '';
  }
  if (bundle.kind === 'blender_addons') {
    const versions = discovery?.blenderVersions ?? [];
    if (bundle.targetVersion) {
      const exact = versions.find((v) => v.version === bundle.targetVersion);
      if (exact?.baseDir) return exact.baseDir;
    }
    return versions[0]?.baseDir || '';
  }
  return bundle.defaultInstallSubdir || '';
}

export function ToolsAlignPanel({
  isDockerServer,
  liveTransfers = null,
  onNotify,
  onLocalConfigSaved,
}: ToolsAlignPanelProps) {
  const onNotifyRef = useRef(onNotify);
  onNotifyRef.current = onNotify;

  const notify = useCallback(
    (kind: 'success' | 'error' | 'info', title: string, detail?: string) => {
      onNotifyRef.current?.(kind, title, detail);
    },
    [],
  );

  // ---------- Local Discovery & Pack/Upload State (Desktop / Standalone) ----------
  const [discovery, setDiscovery] = useState<LocalToolDiscoveryResult | null>(null);
  const [discovering, setDiscovering] = useState(false);
  const [discoveryError, setDiscoveryError] = useState<string | null>(null);

  const [pmxDirInput, setPmxDirInput] = useState('');
  const [selectedBlenderVersion, setSelectedBlenderVersion] = useState('');
  const [selectedBlenderItems, setSelectedBlenderItems] = useState<Set<string>>(new Set());
  const [includeBlenderConfig, setIncludeBlenderConfig] = useState(false);
  const [blenderSlug, setBlenderSlug] = useState('blender-addons');

  const [showCustomTool, setShowCustomTool] = useState(false);
  const [customDir, setCustomDir] = useState('');
  const [customSlug, setCustomSlug] = useState('');
  const [customName, setCustomName] = useState('');
  const [customTargetApp, setCustomTargetApp] = useState('custom');
  const [customTargetVersion, setCustomTargetVersion] = useState('');
  const [customDescription, setCustomDescription] = useState('');

  const [uploadChangelog, setUploadChangelog] = useState('');
  const [pushToNas, setPushToNas] = useState(true);
  const [uploadingKind, setUploadingKind] = useState<string | null>(null);
  const [lastUploadResult, setLastUploadResult] = useState<PackUploadToolResult | null>(null);

  // ---------- Catalog & Detail State ----------
  const [scopeSource, setScopeSource] = useState<'active' | 'local'>('active');
  const [kindFilter, setKindFilter] = useState<'' | ToolBundleKind>('');
  const [bundles, setBundles] = useState<ToolBundleSummary[]>([]);
  const [bundlesLoading, setBundlesLoading] = useState(false);
  const [bundlesError, setBundlesError] = useState<string | null>(null);

  const [selectedSlug, setSelectedSlug] = useState<string | null>(null);
  const [selectedRevisionNo, setSelectedRevisionNo] = useState<number | undefined>(undefined);
  const [selectedDetail, setSelectedDetail] = useState<ToolBundleDetail | null>(null);
  const [detailLoading, setDetailLoading] = useState(false);
  const [detailError, setDetailError] = useState<string | null>(null);
  const [fileFilter, setFileFilter] = useState('');
  const [deletingSlug, setDeletingSlug] = useState<string | null>(null);

  // ---------- Align State ----------
  const [alignTargetDir, setAlignTargetDir] = useState('');
  const [alignDirManualSlug, setAlignDirManualSlug] = useState<string | null>(null);
  const [backupBeforeOverwrite, setBackupBeforeOverwrite] = useState(true);
  const [exactMirror, setExactMirror] = useState(false);
  const [previewingAlign, setPreviewingAlign] = useState(false);
  const [applyingAlign, setApplyingAlign] = useState(false);
  const [alignPreview, setAlignPreview] = useState<ToolAlignPreview | null>(null);
  const [alignResult, setAlignResult] = useState<ToolAlignApplyResult | null>(null);

  const effectiveScope: 'active' | 'local' = isDockerServer ? 'active' : scopeSource;

  const detailReqSeqRef = useRef(0);
  const skipDetailFetchSlugRef = useRef<string | null>(null);
  const selectedSlugRef = useRef<string | null>(null);
  selectedSlugRef.current = selectedSlug;
  const alignSeqRef = useRef(0);

  const activeBlenderSource = useMemo<LocalBlenderVersionSource | null>(() => {
    const list = discovery?.blenderVersions ?? [];
    if (list.length === 0) return null;
    return list.find((v) => v.version === selectedBlenderVersion) ?? list[0];
  }, [discovery, selectedBlenderVersion]);

  const activeBlenderAllItems = useMemo(
    () => getAllBlenderItems(activeBlenderSource),
    [activeBlenderSource],
  );

  const applyBlenderVersionSelection = useCallback((src: LocalBlenderVersionSource | null) => {
    setIncludeBlenderConfig(false);
    if (!src) {
      setSelectedBlenderVersion('');
      setSelectedBlenderItems(new Set());
      setBlenderSlug('blender-addons');
      return;
    }
    setSelectedBlenderVersion(src.version);
    setSelectedBlenderItems(new Set(getAllBlenderItems(src).map((item) => item.relPath)));
    setBlenderSlug(blenderDefaultSlug(src.version));
  }, []);

  const runDiscovery = useCallback(async () => {
    if (isDockerServer) return;
    setDiscovering(true);
    setDiscoveryError(null);
    try {
      const res = await collabApi.discoverLocalToolSources();
      setDiscovery(res);
      if (res.pmxEditor?.rootDir) {
        setPmxDirInput(res.pmxEditor.rootDir);
      }
      const versions = res.blenderVersions ?? [];
      if (versions.length > 0) {
        setSelectedBlenderVersion((prev) => {
          const picked = versions.find((v) => v.version === prev) ?? versions[0];
          setSelectedBlenderItems(new Set(getAllBlenderItems(picked).map((item) => item.relPath)));
          setBlenderSlug(blenderDefaultSlug(picked.version));
          if (picked.version !== prev || (!picked.hasUserpref && !picked.hasStartup)) {
            setIncludeBlenderConfig(false);
          }
          return picked.version;
        });
      } else {
        applyBlenderVersionSelection(null);
      }
    } catch (err) {
      setDiscoveryError(errMessage(err));
    } finally {
      setDiscovering(false);
    }
  }, [isDockerServer, applyBlenderVersionSelection]);

  const loadBundles = useCallback(
    async (opts?: { preferredSlug?: string; keepDetail?: boolean }) => {
      setBundlesLoading(true);
      setBundlesError(null);
      try {
        const res = await collabApi.listToolBundles({
          kind: kindFilter || undefined,
          scopeSource: effectiveScope,
        });
        setBundles(res.bundles);
        setSelectedSlug((prev) => {
          const candidate = opts?.preferredSlug ?? prev;
          if (candidate && res.bundles.some((b) => b.slug === candidate)) {
            return candidate;
          }
          if (opts?.keepDetail && candidate) {
            return candidate;
          }
          return res.bundles[0]?.slug ?? null;
        });
      } catch (err) {
        setBundlesError(errMessage(err));
      } finally {
        setBundlesLoading(false);
      }
    },
    [kindFilter, effectiveScope],
  );

  const loadBundleDetail = useCallback(
    async (slug: string, revisionNo?: number) => {
      const reqId = ++detailReqSeqRef.current;
      setDetailLoading(true);
      setDetailError(null);
      try {
        const detail = await collabApi.getToolBundle(slug, revisionNo, effectiveScope);
        if (reqId !== detailReqSeqRef.current) return;
        setSelectedDetail(detail);
        const revFromDetail =
          revisionNo ??
          (detail.bundle.currentRevisionNo > 0 ? detail.bundle.currentRevisionNo : undefined);
        setSelectedRevisionNo(revFromDetail);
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
    if (!isDockerServer) {
      void runDiscovery();
    }
  }, [isDockerServer, runDiscovery]);

  useEffect(() => {
    void loadBundles();
  }, [loadBundles]);

  useEffect(() => {
    const skipKey = skipDetailFetchSlugRef.current;
    skipDetailFetchSlugRef.current = null;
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
    void loadBundleDetail(selectedSlug, undefined);
    // Intentionally reset to latest revision only when slug or scopeSource changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selectedSlug, effectiveScope]);

  // Auto-suggest align targetDir when selected bundle or discovery updates
  const selectedBundleSummary = selectedDetail?.bundle ?? null;
  useEffect(() => {
    if (!selectedBundleSummary) {
      setAlignTargetDir('');
      setAlignDirManualSlug(null);
      return;
    }
    if (alignDirManualSlug === selectedBundleSummary.slug) return;
    const suggested = suggestAlignTargetDir(selectedBundleSummary, discovery);
    setAlignTargetDir(suggested);
  }, [selectedBundleSummary?.slug, selectedBundleSummary?.kind, selectedBundleSummary?.targetVersion, selectedBundleSummary?.defaultInstallSubdir, discovery, alignDirManualSlug]);

  // Clear stale preview/result and invalidate in-flight align requests when bundle changes
  useEffect(() => {
    alignSeqRef.current += 1;
    setPreviewingAlign(false);
    setApplyingAlign(false);
    setAlignPreview(null);
    setAlignResult(null);
    setFileFilter('');
  }, [selectedSlug, effectiveScope]);

  const handleSelectBlenderVersion = (version: string) => {
    const picked = (discovery?.blenderVersions ?? []).find((v) => v.version === version) ?? null;
    applyBlenderVersionSelection(picked);
  };

  const handleToggleBlenderItem = (relPath: string) => {
    setSelectedBlenderItems((prev) => {
      const next = new Set(prev);
      if (next.has(relPath)) next.delete(relPath);
      else next.add(relPath);
      return next;
    });
  };

  const handlePackAndUpload = async (req: PackUploadToolRequest, busyKey: string) => {
    if (!req.sourceDir.trim()) {
      notify('error', '请填写源目录路径');
      return;
    }
    if (!req.slug.trim()) {
      notify('error', '请填写工具包 Slug 标识');
      return;
    }
    setUploadingKind(busyKey);
    setLastUploadResult(null);
    try {
      const result = await collabApi.packAndUploadToolBundle({
        ...req,
        slug: req.slug.trim().toLowerCase(),
        sourceDir: req.sourceDir.trim(),
        changelog: uploadChangelog.trim() || req.changelog || undefined,
        pushToNas,
      });
      setLastUploadResult(result);
      if (result.remoteError) {
        notify('info', `已入库本地，但推送 NAS 失败`, result.remoteError);
      } else {
        notify(
          'success',
          `${result.localBundle.bundle.name} 已入库`,
          result.message || `修订 r${result.localBundle.bundle.currentRevisionNo}`,
        );
      }
      const nextSlug = result.localBundle.bundle.slug;
      detailReqSeqRef.current += 1;
      skipDetailFetchSlugRef.current =
        selectedSlugRef.current !== nextSlug ? `${effectiveScope}:${nextSlug}` : null;
      selectedSlugRef.current = nextSlug;
      setSelectedSlug(nextSlug);
      setSelectedDetail(result.localBundle);
      setSelectedRevisionNo(result.localBundle.bundle.currentRevisionNo);
      setDetailError(null);
      await loadBundles({ preferredSlug: nextSlug, keepDetail: true });
    } catch (err) {
      notify('error', '打包入库失败', errMessage(err));
    } finally {
      setUploadingKind(null);
    }
  };

  const handlePackPmxPreset = (preset: 'full' | 'plugins') => {
    if (preset === 'full') {
      void handlePackAndUpload(
        {
          slug: 'pmxeditor-full',
          name: 'PmxEditor 完整套件',
          kind: 'pmxeditor_full',
          targetApp: 'pmxeditor',
          description: 'PmxEditor 本体、_plugin 插件、_data 与配置',
          sourceDir: pmxDirInput,
        },
        'pmxeditor_full',
      );
      return;
    }
    void handlePackAndUpload(
      {
        slug: 'pmxeditor-plugins',
        name: 'PmxEditor 插件与配置',
        kind: 'pmxeditor_plugins',
        targetApp: 'pmxeditor',
        description: 'PmxEditor _plugin 插件与配置文件',
        sourceDir: pmxDirInput,
      },
      'pmxeditor_plugins',
    );
  };

  const handlePackBlender = () => {
    if (!activeBlenderSource) return;
    const selectedList = Array.from(selectedBlenderItems);
    if (selectedList.length === 0) {
      notify('error', '请至少勾选一个 Blender 插件或扩展');
      return;
    }
    void handlePackAndUpload(
      {
        slug: blenderSlug.trim() || blenderDefaultSlug(activeBlenderSource.version),
        name: `Blender ${activeBlenderSource.version} 插件与扩展`,
        kind: 'blender_addons',
        targetApp: 'blender',
        targetVersion: activeBlenderSource.version,
        description: `Blender ${activeBlenderSource.version} 选中的插件与扩展`,
        sourceDir: activeBlenderSource.baseDir,
        selectedItems: selectedList,
        includeBlenderConfig,
      },
      'blender_addons',
    );
  };

  const handlePackCustom = () => {
    void handlePackAndUpload(
      {
        slug: customSlug,
        name: customName.trim() || customSlug.trim() || '自定义工具包',
        kind: 'custom_tool',
        targetApp: customTargetApp.trim() || 'custom',
        targetVersion: customTargetVersion.trim() || undefined,
        description: customDescription.trim() || undefined,
        sourceDir: customDir,
      },
      'custom_tool',
    );
  };

  const handleRevisionChange = (nextRev: number) => {
    if (!selectedSlug) return;
    alignSeqRef.current += 1;
    setPreviewingAlign(false);
    setApplyingAlign(false);
    setSelectedRevisionNo(nextRev);
    setAlignPreview(null);
    setAlignResult(null);
    void loadBundleDetail(selectedSlug, nextRev);
  };

  const handleDeleteBundle = async (slug: string) => {
    setDeletingSlug(slug);
    try {
      await collabApi.deleteToolBundle(slug, effectiveScope);
      notify('success', `已删除工具包 ${slug}`);
      if (selectedSlug === slug) {
        alignSeqRef.current += 1;
        setPreviewingAlign(false);
        setApplyingAlign(false);
        setSelectedSlug(null);
        setSelectedDetail(null);
        setAlignPreview(null);
        setAlignResult(null);
      }
      await loadBundles();
    } catch (err) {
      notify('error', `删除工具包 ${slug} 失败`, errMessage(err));
    } finally {
      setDeletingSlug(null);
    }
  };

  const handlePreviewAlign = async () => {
    if (!selectedDetail) return;
    const targetDir = alignTargetDir.trim();
    if (!targetDir) {
      notify('error', '请填写本机目标目录');
      return;
    }
    const reqId = ++alignSeqRef.current;
    setPreviewingAlign(true);
    setAlignPreview(null);
    setAlignResult(null);
    try {
      const preview = await collabApi.previewToolBundleAlign({
        slug: selectedDetail.bundle.slug,
        revisionNo: selectedRevisionNo ?? selectedDetail.bundle.currentRevisionNo,
        targetDir,
        source: effectiveScope === 'local' ? 'local' : 'auto',
        exactMirror,
        backupBeforeOverwrite,
      });
      if (reqId !== alignSeqRef.current) return;
      setAlignPreview(preview);
    } catch (err) {
      if (reqId !== alignSeqRef.current) return;
      notify('error', '预览差异失败', errMessage(err));
    } finally {
      if (reqId === alignSeqRef.current) {
        setPreviewingAlign(false);
      }
    }
  };

  const handleApplyAlign = async () => {
    if (!selectedDetail) return;
    const targetDir = alignTargetDir.trim();
    if (!targetDir) {
      notify('error', '请填写本机目标目录');
      return;
    }
    const reqId = ++alignSeqRef.current;
    setApplyingAlign(true);
    setAlignResult(null);
    try {
      const res = await collabApi.applyToolBundleAlign({
        slug: selectedDetail.bundle.slug,
        revisionNo: selectedRevisionNo ?? selectedDetail.bundle.currentRevisionNo,
        targetDir,
        source: effectiveScope === 'local' ? 'local' : 'auto',
        exactMirror,
        backupBeforeOverwrite,
      });
      if (reqId === alignSeqRef.current) {
        setAlignResult(res);
        setAlignPreview(null);
        notify(
          'success',
          '已完成本机工具对齐',
          res.message || `新增 ${res.addedFiles} · 更新 ${res.updatedFiles} · 移除 ${res.removedFiles}`,
        );
      }
      if (res.autoConfiguredExePath) {
        await onLocalConfigSaved?.();
      }
    } catch (err) {
      if (reqId !== alignSeqRef.current) return;
      notify('error', '执行对齐失败', errMessage(err));
    } finally {
      if (reqId === alignSeqRef.current) {
        setApplyingAlign(false);
      }
    }
  };

  const runningToolTasks = useMemo(
    () =>
      (liveTransfers?.tasks ?? []).filter(
        (t) => t.status === 'running' && (t.kind === 'tool_upload' || t.kind === 'tool_align'),
      ),
    [liveTransfers],
  );

  const selectedRevisionMeta = useMemo(() => {
    if (!selectedDetail) return null;
    const targetRev = selectedRevisionNo ?? selectedDetail.bundle.currentRevisionNo;
    return (
      selectedDetail.revisions.find((r) => r.revisionNo === targetRev) ??
      selectedDetail.revisions[0] ??
      null
    );
  }, [selectedDetail, selectedRevisionNo]);

  const filteredFiles = useMemo(() => {
    const files = selectedDetail?.files ?? [];
    const q = fileFilter.trim().toLowerCase();
    if (!q) return files;
    return files.filter((f) => f.relPath.toLowerCase().includes(q));
  }, [selectedDetail, fileFilter]);

  return (
    <div data-testid="tools-align-panel" className="flex-1 min-h-0 overflow-y-auto p-5">
      <div className="max-w-7xl mx-auto space-y-4">
        {/* Live Tool Upload / Align Progress Strip */}
        {runningToolTasks.map((task) => {
          const pct =
            task.progress >= 0
              ? Math.max(0, Math.min(100, Math.round(task.progress * 100)))
              : null;
          return (
            <div
              key={task.id}
              data-testid="tools-live-progress-banner"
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

        {/* Docker NAS Read-Only Info Banner */}
        {isDockerServer && (
          <div
            data-testid="tools-docker-banner"
            className="p-3.5 rounded-xl bg-sky-500/10 border border-sky-400/35 text-[12px] text-sky-100 flex items-start gap-2.5 leading-relaxed"
          >
            <Server className="w-4 h-4 text-sky-300 shrink-0 mt-0.5" />
            <span>
              当前为 NAS 主服务端（Docker），展示已归档的 PmxEditor / Blender 工具与插件套件。请在 Windows 桌面客户端上传本机插件或一键对齐到其他电脑。
            </span>
          </div>
        )}

        {/* Section A: Desktop / Standalone Local Discovery & Upload */}
        {!isDockerServer && (
          <section
            data-testid="tools-local-discovery"
            className="rounded-xl bg-[#14171D] border border-[#242B38] p-4 space-y-4"
          >
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <FolderSearch className="w-4 h-4 text-[#6EA8FF]" />
                <div>
                  <h2 className="text-[13.5px] font-semibold text-white">本机工具探测与一键入库</h2>
                  <p className="text-[11px] text-[#7E899E]">
                    自动探测 PmxEditor 与多版本 Blender 插件/扩展，按 BLAKE3 去重归档到仓库与 NAS
                  </p>
                </div>
              </div>
              <button
                type="button"
                data-testid="tools-rediscover-btn"
                disabled={discovering}
                onClick={() => void runDiscovery()}
                className="h-8 px-3 rounded-lg bg-[#1C2536] hover:bg-[#26324A] disabled:opacity-50 border border-[#324360] text-[12px] font-medium text-[#CFE0FF] inline-flex items-center gap-1.5 cursor-pointer"
              >
                <RefreshCw className={`w-3.5 h-3.5 ${discovering ? 'animate-spin' : ''}`} />
                <span>重新探测本机工具</span>
              </button>
            </div>

            {discoveryError && (
              <div className="p-2.5 rounded-lg bg-rose-500/12 border border-rose-400/35 text-[11.5px] text-rose-200 flex items-center gap-2">
                <AlertTriangle className="w-3.5 h-3.5 shrink-0" />
                <span>探测本机工具失败：{discoveryError}</span>
              </div>
            )}

            {/* Shared Upload Options */}
            <div className="flex flex-wrap items-center gap-3 p-2.5 rounded-lg bg-[#0F1218] border border-[#202735]">
              <input
                type="text"
                data-testid="tools-upload-changelog"
                value={uploadChangelog}
                onChange={(e) => setUploadChangelog(e.target.value)}
                placeholder="更新备注 / Changelog（可选，例如：更新 PmxAgent 与常用插件）"
                aria-label="更新备注"
                className="flex-1 min-w-[220px] h-8 px-2.5 rounded-lg bg-[#0C0F14] border border-[#273041] text-[12px] text-white placeholder:text-[#667085] focus:outline-none focus:border-[#4F8CFF]"
              />
              <label className="inline-flex items-center gap-2 text-[12px] text-[#CBD5E8] cursor-pointer shrink-0 select-none">
                <input
                  type="checkbox"
                  data-testid="tools-push-to-nas-checkbox"
                  checked={pushToNas}
                  onChange={(e) => setPushToNas(e.target.checked)}
                  className="rounded border-[#39455D] bg-[#0C0F14] text-[#4F8CFF] focus:ring-[#4F8CFF]"
                />
                <span>同时增量推送到 NAS</span>
              </label>
            </div>

            {/* PmxEditor & Blender Cards */}
            <div className="grid grid-cols-1 xl:grid-cols-2 gap-3.5">
              {/* PmxEditor Card */}
              <div
                data-testid="tools-pmxeditor-card"
                className="rounded-xl bg-[#0F1218] border border-[#232B3A] p-3.5 flex flex-col justify-between gap-3"
              >
                <div className="space-y-2.5">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-2">
                      <Wrench className="w-4 h-4 text-sky-400" />
                      <span className="text-[13px] font-semibold text-white">PmxEditor</span>
                    </div>
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span
                        className={`px-2 py-0.5 rounded-full border text-[10.5px] font-medium ${
                          discovery?.pmxEditor?.detected
                            ? 'bg-emerald-500/12 border-emerald-400/35 text-emerald-200'
                            : 'bg-amber-500/12 border-amber-400/35 text-amber-200'
                        }`}
                      >
                        {discovery?.pmxEditor?.detected ? '已探测' : '未自动探测'}
                      </span>
                      {discovery?.pmxEditor?.hasPluginDir && (
                        <span className="px-2 py-0.5 rounded-full bg-sky-500/12 border border-sky-400/35 text-[10.5px] font-mono-num text-sky-200">
                          _plugin: {discovery.pmxEditor.pluginCount} 个插件
                        </span>
                      )}
                      {discovery?.pmxEditor?.hasPmxAgent && (
                        <span className="px-2 py-0.5 rounded-full bg-violet-500/15 border border-violet-400/35 text-[10.5px] font-medium text-violet-200">
                          PmxAgent
                        </span>
                      )}
                    </div>
                  </div>

                  {discovery?.pmxEditor?.exePath && (
                    <div className="text-[11px] font-mono-num text-[#8FA0BC] break-all">
                      主程序：{discovery.pmxEditor.exePath}
                    </div>
                  )}

                  <label className="block space-y-1 text-[11px] text-[#9BA6BC]">
                    <span>PmxEditor 根目录（可手动修改）</span>
                    <input
                      type="text"
                      data-testid="tools-pmx-dir-input"
                      value={pmxDirInput}
                      onChange={(e) => setPmxDirInput(e.target.value)}
                      placeholder="例如：D:\Tools\PmxEditor"
                      className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#273041] text-[12px] font-mono-num text-white placeholder:text-[#5F697D] focus:outline-none focus:border-[#4F8CFF]"
                    />
                  </label>

                  {discovery?.pmxEditor?.detected && (
                    <div className="flex flex-wrap items-center gap-3 text-[10.5px] font-mono-num text-[#7E8AA0]">
                      <span>完整估算约 {discovery.pmxEditor.estimatedFullFiles} 文件</span>
                      <span>插件估算约 {discovery.pmxEditor.estimatedPluginFiles} 文件</span>
                      <span>_data：{discovery.pmxEditor.hasDataDir ? '存在' : '无'}</span>
                    </div>
                  )}
                </div>

                <div className="flex flex-wrap gap-2 pt-1">
                  <button
                    type="button"
                    data-testid="tools-pack-pmx-full-btn"
                    disabled={uploadingKind !== null || !pmxDirInput.trim()}
                    onClick={() => handlePackPmxPreset('full')}
                    className="flex-1 min-w-[190px] h-8.5 px-3 rounded-lg bg-[#24437A] hover:bg-[#2E5496] disabled:opacity-50 border border-[#4572BF] text-[11.5px] font-semibold text-[#EAF2FF] inline-flex items-center justify-center gap-1.5 cursor-pointer"
                  >
                    {uploadingKind === 'pmxeditor_full' ? (
                      <Loader2 className="w-3.5 h-3.5 animate-spin" />
                    ) : (
                      <Upload className="w-3.5 h-3.5" />
                    )}
                    <span>PE 完整套件入库（本体+插件+配置）</span>
                  </button>
                  <button
                    type="button"
                    data-testid="tools-pack-pmx-plugins-btn"
                    disabled={uploadingKind !== null || !pmxDirInput.trim()}
                    onClick={() => handlePackPmxPreset('plugins')}
                    className="h-8.5 px-3 rounded-lg bg-[#1A2436] hover:bg-[#24324A] disabled:opacity-50 border border-[#314361] text-[11.5px] font-medium text-[#CFE0FF] inline-flex items-center justify-center gap-1.5 cursor-pointer"
                  >
                    {uploadingKind === 'pmxeditor_plugins' ? (
                      <Loader2 className="w-3.5 h-3.5 animate-spin" />
                    ) : (
                      <Package className="w-3.5 h-3.5" />
                    )}
                    <span>仅 PE 插件与配置入库</span>
                  </button>
                </div>
              </div>

              {/* Blender Addons & Extensions Card */}
              <div
                data-testid="tools-blender-card"
                className="rounded-xl bg-[#0F1218] border border-[#232B3A] p-3.5 flex flex-col justify-between gap-3"
              >
                <div className="space-y-2.5">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-2">
                      <Package className="w-4 h-4 text-orange-400" />
                      <span className="text-[13px] font-semibold text-white">Blender 插件与扩展</span>
                    </div>
                    {discovery && discovery.blenderVersions.length > 0 && (
                      <select
                        aria-label="选择 Blender 版本"
                        data-testid="tools-blender-version-select"
                        value={activeBlenderSource?.version ?? ''}
                        onChange={(e) => handleSelectBlenderVersion(e.target.value)}
                        className="h-7 px-2 rounded-lg bg-[#0B0E13] border border-[#2C374C] text-[11.5px] font-mono-num text-[#E2E8F4] focus:outline-none focus:border-[#4F8CFF]"
                      >
                        {discovery.blenderVersions.map((v) => (
                          <option key={v.version} value={v.version}>
                            Blender {v.version}
                          </option>
                        ))}
                      </select>
                    )}
                  </div>

                  {!activeBlenderSource ? (
                    <div className="py-5 text-center text-[11.5px] text-[#7D879B] bg-[#0B0E13] rounded-lg border border-[#1E2533]">
                      {discovering
                        ? '正在探测本机 Blender 目录…'
                        : '未自动探测到 Blender 插件或扩展目录，可使用下方「自定义工具目录入库」。'}
                    </div>
                  ) : (
                    <>
                      <div className="text-[10.5px] font-mono-num text-[#808EA8] break-all">
                        {activeBlenderSource.baseDir}
                      </div>

                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <span className="text-[11px] text-[#9EB0CE]">
                          已选{' '}
                          <span className="font-mono-num text-white font-semibold">
                            {selectedBlenderItems.size}
                          </span>{' '}
                          / {activeBlenderAllItems.length} 项
                        </span>
                        <div className="flex items-center gap-1.5">
                          <button
                            type="button"
                            onClick={() =>
                              setSelectedBlenderItems(
                                new Set(activeBlenderAllItems.map((i) => i.relPath)),
                              )
                            }
                            className="h-6 px-2 rounded bg-[#18202E] hover:bg-[#222D40] border border-[#2B374C] text-[10.5px] text-[#BFD2F2] cursor-pointer"
                          >
                            全选
                          </button>
                          <button
                            type="button"
                            onClick={() => setSelectedBlenderItems(new Set())}
                            className="h-6 px-2 rounded bg-[#18202E] hover:bg-[#222D40] border border-[#2B374C] text-[10.5px] text-[#9BA6BC] cursor-pointer"
                          >
                            清空
                          </button>
                        </div>
                      </div>

                      <div className="max-h-[168px] overflow-y-auto rounded-lg bg-[#0B0E13] border border-[#202735] p-1.5 space-y-1">
                        {activeBlenderAllItems.length === 0 ? (
                          <div className="py-3 text-center text-[11px] text-[#737E94]">
                            该版本下暂无已发现的插件或扩展。
                          </div>
                        ) : (
                          activeBlenderAllItems.map((item) => {
                            const checked = selectedBlenderItems.has(item.relPath);
                            return (
                              <label
                                key={item.relPath}
                                className={`flex items-center justify-between gap-2 px-2 py-1.5 rounded-md cursor-pointer transition text-[11.5px] ${
                                  checked
                                    ? 'bg-[#172235] text-[#E6EEFC]'
                                    : 'text-[#9CA8BE] hover:bg-[#131823]'
                                }`}
                              >
                                <span className="flex items-center gap-2 min-w-0">
                                  <input
                                    type="checkbox"
                                    checked={checked}
                                    onChange={() => handleToggleBlenderItem(item.relPath)}
                                    className="rounded border-[#39455D] bg-[#0C0F14] text-[#4F8CFF] focus:ring-[#4F8CFF] shrink-0"
                                  />
                                  <span className="truncate font-medium">{item.name}</span>
                                </span>
                                <span
                                  className={`px-1.5 py-0.2 rounded border text-[9.5px] shrink-0 ${
                                    item.kind === 'extension'
                                      ? 'bg-orange-500/12 border-orange-400/35 text-orange-200'
                                      : 'bg-sky-500/12 border-sky-400/35 text-sky-200'
                                  }`}
                                >
                                  {item.kind === 'extension' ? '4.2+/5.x 扩展' : '传统插件'}
                                </span>
                              </label>
                            );
                          })
                        )}
                      </div>

                      <div className="grid grid-cols-1 sm:grid-cols-[1fr_auto] gap-2 items-center">
                        <input
                          type="text"
                          data-testid="tools-blender-slug-input"
                          value={blenderSlug}
                          onChange={(e) => setBlenderSlug(e.target.value)}
                          aria-label="Blender 工具包 Slug"
                          placeholder="blender-5-3-addons"
                          className="h-7.5 px-2.5 rounded-lg bg-[#0B0E13] border border-[#273041] text-[11.5px] font-mono-num text-white focus:outline-none focus:border-[#4F8CFF]"
                        />
                        <label
                          className={`inline-flex items-center gap-1.5 text-[11px] select-none ${
                            activeBlenderSource.hasUserpref || activeBlenderSource.hasStartup
                              ? 'text-[#CBD5E8] cursor-pointer'
                              : 'text-[#6D788D] cursor-not-allowed'
                          }`}
                        >
                          <input
                            type="checkbox"
                            data-testid="tools-include-blender-config"
                            checked={includeBlenderConfig}
                            disabled={
                              !activeBlenderSource.hasUserpref && !activeBlenderSource.hasStartup
                            }
                            onChange={(e) => setIncludeBlenderConfig(e.target.checked)}
                            className="rounded border-[#39455D] bg-[#0C0F14] text-[#4F8CFF] focus:ring-[#4F8CFF]"
                          />
                          <span>同时包含 userpref.blend / startup.blend 配置</span>
                        </label>
                      </div>
                    </>
                  )}
                </div>

                <button
                  type="button"
                  data-testid="tools-pack-blender-btn"
                  disabled={
                    uploadingKind !== null ||
                    !activeBlenderSource ||
                    selectedBlenderItems.size === 0
                  }
                  onClick={handlePackBlender}
                  className="h-8.5 px-3 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-50 text-[12px] font-semibold text-white inline-flex items-center justify-center gap-1.5 cursor-pointer"
                >
                  {uploadingKind === 'blender_addons' ? (
                    <Loader2 className="w-3.5 h-3.5 animate-spin" />
                  ) : (
                    <Upload className="w-3.5 h-3.5" />
                  )}
                  <span>打包选中插件并入库</span>
                </button>
              </div>
            </div>

            {/* Collapsible Custom Tool Folder */}
            <div className="pt-1 border-t border-[#202735]">
              <button
                type="button"
                data-testid="tools-custom-toggle"
                onClick={() => setShowCustomTool((v) => !v)}
                className="inline-flex items-center gap-1 text-[11.5px] font-medium text-[#8EA5CE] hover:text-white cursor-pointer"
              >
                {showCustomTool ? (
                  <ChevronDown className="w-3.5 h-3.5" />
                ) : (
                  <ChevronRight className="w-3.5 h-3.5" />
                )}
                <span>自定义工具目录入库</span>
              </button>
              {showCustomTool && (
                <div className="mt-2.5 p-3 rounded-xl bg-[#0F1218] border border-[#232B3A] space-y-2.5">
                  <div className="grid grid-cols-1 md:grid-cols-3 gap-2.5">
                    <label className="md:col-span-2 space-y-1 text-[11px] text-[#9BA6BC]">
                      <span>源目录路径</span>
                      <input
                        type="text"
                        value={customDir}
                        onChange={(e) => setCustomDir(e.target.value)}
                        placeholder="例如：D:\Tools\CustomPreset"
                        className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#273041] text-[12px] font-mono-num text-white"
                      />
                    </label>
                    <label className="space-y-1 text-[11px] text-[#9BA6BC]">
                      <span>Slug 标识</span>
                      <input
                        type="text"
                        value={customSlug}
                        onChange={(e) => setCustomSlug(e.target.value)}
                        placeholder="my-tool-pack"
                        className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#273041] text-[12px] font-mono-num text-white"
                      />
                    </label>
                  </div>
                  <div className="grid grid-cols-1 md:grid-cols-4 gap-2.5">
                    <label className="space-y-1 text-[11px] text-[#9BA6BC]">
                      <span>显示名称</span>
                      <input
                        type="text"
                        value={customName}
                        onChange={(e) => setCustomName(e.target.value)}
                        placeholder="自定义预设包"
                        className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#273041] text-[12px] text-white"
                      />
                    </label>
                    <label className="space-y-1 text-[11px] text-[#9BA6BC]">
                      <span>目标软件</span>
                      <input
                        type="text"
                        value={customTargetApp}
                        onChange={(e) => setCustomTargetApp(e.target.value)}
                        placeholder="custom"
                        className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#273041] text-[12px] font-mono-num text-white"
                      />
                    </label>
                    <label className="space-y-1 text-[11px] text-[#9BA6BC]">
                      <span>目标版本（可选）</span>
                      <input
                        type="text"
                        value={customTargetVersion}
                        onChange={(e) => setCustomTargetVersion(e.target.value)}
                        placeholder="1.0"
                        className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#273041] text-[12px] font-mono-num text-white"
                      />
                    </label>
                    <label className="space-y-1 text-[11px] text-[#9BA6BC]">
                      <span>说明（可选）</span>
                      <input
                        type="text"
                        value={customDescription}
                        onChange={(e) => setCustomDescription(e.target.value)}
                        placeholder="工具用途说明"
                        className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#273041] text-[12px] text-white"
                      />
                    </label>
                  </div>
                  <div className="flex justify-end">
                    <button
                      type="button"
                      disabled={uploadingKind !== null || !customDir.trim() || !customSlug.trim()}
                      onClick={handlePackCustom}
                      className="h-8 px-3.5 rounded-lg bg-[#253249] hover:bg-[#314260] disabled:opacity-50 border border-[#3B5176] text-[11.5px] font-medium text-[#DCEBFF] inline-flex items-center gap-1.5 cursor-pointer"
                    >
                      {uploadingKind === 'custom_tool' ? (
                        <Loader2 className="w-3.5 h-3.5 animate-spin" />
                      ) : (
                        <Upload className="w-3.5 h-3.5" />
                      )}
                      <span>打包自定义目录并入库</span>
                    </button>
                  </div>
                </div>
              )}
            </div>

            {/* Last Upload Result Banner */}
            {lastUploadResult && (
              <div
                data-testid="tools-upload-result"
                className={`p-3 rounded-xl border text-[12px] space-y-1 ${
                  lastUploadResult.remoteError
                    ? 'bg-amber-500/10 border-amber-400/35 text-amber-100'
                    : 'bg-emerald-500/10 border-emerald-400/35 text-emerald-100'
                }`}
              >
                <div className="flex flex-wrap items-center gap-2 font-semibold">
                  {lastUploadResult.remoteError ? (
                    <AlertTriangle className="w-4 h-4 text-amber-300 shrink-0" />
                  ) : (
                    <CheckCircle2 className="w-4 h-4 text-emerald-300 shrink-0" />
                  )}
                  <span>{lastUploadResult.message}</span>
                </div>
                <div className="text-[11px] font-mono-num opacity-90">
                  {lastUploadResult.localBundle.bundle.slug} r
                  {lastUploadResult.localBundle.bundle.currentRevisionNo} · 上传对象{' '}
                  {lastUploadResult.uploadedBlobs} · 跳过重复 {lastUploadResult.skippedBlobs} ·{' '}
                  {formatBytes(lastUploadResult.uploadedBytes)} ·{' '}
                  {lastUploadResult.remoteSynced ? '已同步至 NAS' : '仅本地入库'}
                </div>
                {lastUploadResult.remoteError && (
                  <div className="text-[11px] text-amber-200">
                    NAS 同步提示：{lastUploadResult.remoteError}
                  </div>
                )}
              </div>
            )}
          </section>
        )}

        {/* Section B: Archived Tool Bundles & One-Click Align */}
        <section
          data-testid="tools-bundle-catalog"
          className="rounded-xl bg-[#14171D] border border-[#242B38] overflow-hidden"
        >
          <div className="px-4 py-3 border-b border-[#222834] flex flex-wrap items-center justify-between gap-2.5">
            <div className="flex flex-wrap items-center gap-2">
              <h2 className="text-[13.5px] font-semibold text-white">
                {isDockerServer ? '已归档工具与插件套件' : '仓库工具包与一键对齐到本机'}
              </h2>
              <span className="px-1.5 py-0.2 rounded bg-[#1B2332] border border-[#2D3A52] text-[10.5px] font-mono-num text-[#9EB7E5]">
                {bundles.length}
              </span>
            </div>

            <div className="flex flex-wrap items-center gap-2">
              {!isDockerServer && (
                <div
                  role="group"
                  aria-label="工具包数据源"
                  className="flex items-center rounded-lg bg-[#0E1116] border border-[#252C3B] p-0.5"
                >
                  <button
                    type="button"
                    data-testid="tools-scope-active"
                    onClick={() => setScopeSource('active')}
                    className={`h-6.5 px-2.5 rounded-md text-[11px] font-medium transition cursor-pointer inline-flex items-center gap-1 ${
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
                    data-testid="tools-scope-local"
                    onClick={() => setScopeSource('local')}
                    className={`h-6.5 px-2.5 rounded-md text-[11px] font-medium transition cursor-pointer inline-flex items-center gap-1 ${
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

              <button
                type="button"
                onClick={() => void loadBundles()}
                title="刷新工具包列表"
                className="h-7.5 px-2.5 rounded-lg bg-[#1A202D] hover:bg-[#232C3E] border border-[#2C3548] text-[11.5px] text-[#B8C4DA] hover:text-white inline-flex items-center gap-1 cursor-pointer"
              >
                <RefreshCw className={`w-3.5 h-3.5 ${bundlesLoading ? 'animate-spin' : ''}`} />
                <span>刷新</span>
              </button>
            </div>
          </div>

          {/* Kind Filter Chips */}
          <div className="px-4 py-2 border-b border-[#1F2531] bg-[#12151B] flex flex-wrap items-center gap-1.5">
            {TOOL_KIND_OPTIONS.map((opt) => {
              const active = kindFilter === opt.key;
              return (
                <button
                  key={opt.key || 'all'}
                  type="button"
                  onClick={() => setKindFilter(opt.key)}
                  className={`h-6.5 px-2.5 rounded-full border text-[11px] font-medium transition cursor-pointer ${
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

          <div className="grid grid-cols-1 lg:grid-cols-[320px_1fr] min-h-[420px]">
            {/* Left List */}
            <div className="border-r border-[#222834] bg-[#11141A] p-2.5 space-y-1.5 overflow-y-auto max-h-[680px]">
              {bundlesError && (
                <div className="p-2.5 rounded-lg bg-rose-500/12 border border-rose-400/35 text-[11.5px] text-rose-200">
                  {bundlesError}
                </div>
              )}
              {bundlesLoading && bundles.length === 0 ? (
                <div className="py-12 flex flex-col items-center gap-2 text-[#7D869A] text-[12px]">
                  <Loader2 className="w-4 h-4 animate-spin text-[#5E9BFF]" />
                  <span>正在加载工具包…</span>
                </div>
              ) : bundles.length === 0 ? (
                <div className="py-12 text-center text-[12px] text-[#788296] px-4 leading-relaxed">
                  当前筛选下暂无已归档工具包。
                  {!isDockerServer && ' 可在上方探测本机工具并一键入库。'}
                </div>
              ) : (
                bundles.map((bundle) => {
                  const active = selectedSlug === bundle.slug;
                  const meta = toolKindMeta(bundle.kind);
                  return (
                    <button
                      key={bundle.slug}
                      type="button"
                      data-testid={`tool-bundle-item-${bundle.slug}`}
                      onClick={() => setSelectedSlug(bundle.slug)}
                      className={`w-full text-left p-2.5 rounded-xl border transition cursor-pointer ${
                        active
                          ? 'bg-[#1B2436] border-[#4F8CFF]/60'
                          : 'bg-[#0F1218] border-[#212734] hover:border-[#323C52] hover:bg-[#151A23]'
                      }`}
                    >
                      <div className="flex items-start justify-between gap-2">
                        <div className="min-w-0">
                          <div className="text-[12.5px] font-semibold text-[#F0F4FA] truncate">
                            {bundle.name}
                          </div>
                          <div className="text-[10.5px] font-mono-num text-[#7E8AA0] truncate">
                            {bundle.slug}
                          </div>
                        </div>
                        <span className="px-1.5 py-0.2 rounded bg-[#182234] border border-[#2D3D5A] text-[10px] font-mono-num text-[#9AC0FF] shrink-0">
                          r{bundle.currentRevisionNo}
                        </span>
                      </div>
                      <div className="mt-1.5 flex flex-wrap items-center gap-1.5">
                        <span className={`px-1.5 py-0.2 rounded border text-[9.5px] ${meta.cls}`}>
                          {meta.label}
                        </span>
                        <span className="text-[10px] font-mono-num text-[#8793A9]">
                          {bundle.targetApp}
                          {bundle.targetVersion ? ` ${bundle.targetVersion}` : ''}
                        </span>
                      </div>
                      <div className="mt-1.5 flex items-center justify-between text-[10px] font-mono-num text-[#747F94]">
                        <span>
                          {bundle.fileCount} 文件 · {formatBytes(bundle.totalBytes)}
                        </span>
                        <span>{formatRelativeTime(bundle.updatedAt)}</span>
                      </div>
                    </button>
                  );
                })
              )}
            </div>

            {/* Right Detail Pane */}
            <div className="p-4 space-y-4 overflow-y-auto max-h-[680px]">
              {detailLoading ? (
                <div className="py-16 flex flex-col items-center gap-2 text-[#7D869A] text-[12px]">
                  <Loader2 className="w-5 h-5 animate-spin text-[#5E9BFF]" />
                  <span>正在加载工具包详情…</span>
                </div>
              ) : detailError ? (
                <div className="p-3 rounded-xl bg-rose-500/12 border border-rose-400/35 text-[12px] text-rose-200">
                  加载详情失败：{detailError}
                </div>
              ) : !selectedDetail ? (
                <div className="py-16 text-center text-[12.5px] text-[#788296] flex flex-col items-center gap-2">
                  <Info className="w-5 h-5 text-[#66738A]" />
                  <span>从左侧选择一个工具包查看修订版本、文件清单{!isDockerServer ? '并对齐到本机' : ''}。</span>
                </div>
              ) : (
                <>
                  {/* Detail Header */}
                  <div className="flex flex-wrap items-start justify-between gap-3 pb-3 border-b border-[#222834]">
                    <div className="space-y-1 min-w-0">
                      <div className="flex flex-wrap items-center gap-2">
                        <h3 className="text-[15px] font-semibold text-white">
                          {selectedDetail.bundle.name}
                        </h3>
                        <span
                          className={`px-2 py-0.5 rounded border text-[10.5px] ${toolKindMeta(selectedDetail.bundle.kind).cls}`}
                        >
                          {toolKindMeta(selectedDetail.bundle.kind).label}
                        </span>
                      </div>
                      <div className="text-[11px] font-mono-num text-[#7E899E] flex flex-wrap items-center gap-2">
                        <span>{selectedDetail.bundle.slug}</span>
                        <span>· {selectedDetail.bundle.targetApp}{selectedDetail.bundle.targetVersion ? ` ${selectedDetail.bundle.targetVersion}` : ''}</span>
                        <span>· {shortHash(selectedRevisionMeta?.contentHash ?? selectedDetail.bundle.contentHash, 10)}</span>
                        <span>· {selectedRevisionMeta?.fileCount ?? selectedDetail.bundle.fileCount} 文件</span>
                        <span>· {formatBytes(selectedRevisionMeta?.totalBytes ?? selectedDetail.bundle.totalBytes)}</span>
                        {selectedDetail.bundle.sourceNode && (
                          <span>· 来源 {selectedDetail.bundle.sourceNode}</span>
                        )}
                      </div>
                      {selectedDetail.bundle.description && (
                        <p className="text-[12px] text-[#BFC9DC]">{selectedDetail.bundle.description}</p>
                      )}
                      {selectedRevisionMeta?.changelog && (
                        <p className="text-[11.5px] text-[#9AB0D4]">
                          修订备注：{selectedRevisionMeta.changelog}
                        </p>
                      )}
                    </div>

                    <div className="flex items-center gap-2 shrink-0">
                      {selectedDetail.revisions.length > 0 && (
                        <select
                          aria-label="选择工具包修订版本"
                          data-testid="tools-revision-select"
                          value={selectedRevisionNo ?? selectedDetail.bundle.currentRevisionNo}
                          onChange={(e) => handleRevisionChange(Number(e.target.value))}
                          className="h-8 px-2.5 rounded-lg bg-[#0E1116] border border-[#2C374C] text-[12px] font-mono-num text-[#DCE4F2] focus:outline-none focus:border-[#4F8CFF]"
                        >
                          {selectedDetail.revisions.map((rev) => (
                            <option key={rev.id} value={rev.revisionNo}>
                              r{rev.revisionNo} ({formatRelativeTime(rev.createdAt)})
                            </option>
                          ))}
                        </select>
                      )}
                      <button
                        type="button"
                        data-testid="tools-delete-bundle-btn"
                        disabled={deletingSlug === selectedDetail.bundle.slug}
                        onClick={() => void handleDeleteBundle(selectedDetail.bundle.slug)}
                        className="h-8 px-2.5 rounded-lg bg-rose-500/12 hover:bg-rose-500/22 disabled:opacity-50 border border-rose-400/35 text-[12px] text-rose-200 inline-flex items-center gap-1 cursor-pointer"
                      >
                        <Trash2 className="w-3.5 h-3.5" />
                        <span>删除</span>
                      </button>
                    </div>
                  </div>

                  {/* Desktop One-Click Align Box */}
                  {!isDockerServer && (
                    <div
                      data-testid="tools-align-box"
                      className="rounded-xl bg-[#0F1218] border border-[#28354C] p-3.5 space-y-3"
                    >
                      <div className="flex items-center justify-between gap-2">
                        <div className="flex items-center gap-2">
                          <ShieldCheck className="w-4 h-4 text-emerald-400" />
                          <h4 className="text-[12.5px] font-semibold text-white">一键对齐到本机</h4>
                        </div>
                        <span className="text-[10.5px] font-mono-num text-[#8794AC]">
                          r{selectedRevisionNo ?? selectedDetail.bundle.currentRevisionNo} ·{' '}
                          {effectiveScope === 'local' ? '来源：本机缓存' : '来源：自动（缓存/NAS）'}
                        </span>
                      </div>

                      <label className="block space-y-1 text-[11px] text-[#9BA6BC]">
                        <span>目标安装目录（已根据本机探测自动推荐）</span>
                        <input
                          type="text"
                          data-testid="tools-align-target-input"
                          value={alignTargetDir}
                          onChange={(e) => {
                            setAlignTargetDir(e.target.value);
                            setAlignDirManualSlug(selectedDetail.bundle.slug);
                            setAlignPreview(null);
                          }}
                          placeholder="输入本机 PmxEditor / Blender / 工具目标目录"
                          className="w-full h-8 px-2.5 rounded-lg bg-[#0B0E13] border border-[#2A3447] text-[12px] font-mono-num text-white placeholder:text-[#5F697D] focus:outline-none focus:border-[#4F8CFF]"
                        />
                      </label>

                      <div className="flex flex-wrap items-center gap-4 text-[11.5px] text-[#CBD5E8]">
                        <label className="inline-flex items-center gap-1.5 cursor-pointer select-none">
                          <input
                            type="checkbox"
                            data-testid="tools-align-backup-checkbox"
                            checked={backupBeforeOverwrite}
                            onChange={(e) => setBackupBeforeOverwrite(e.target.checked)}
                            className="rounded border-[#39455D] bg-[#0C0F14] text-[#4F8CFF] focus:ring-[#4F8CFF]"
                          />
                          <span>覆盖前自动备份原文件</span>
                        </label>
                        <label className="inline-flex items-center gap-1.5 cursor-pointer select-none">
                          <input
                            type="checkbox"
                            data-testid="tools-align-mirror-checkbox"
                            checked={exactMirror}
                            onChange={(e) => {
                              setExactMirror(e.target.checked);
                              setAlignPreview(null);
                            }}
                            className="rounded border-[#39455D] bg-[#0C0F14] text-amber-500 focus:ring-amber-500"
                          />
                          <span>严格镜像（清理本机多余文件）</span>
                        </label>
                      </div>

                      {exactMirror && (
                        <div
                          data-testid="tools-exact-mirror-warning"
                          className="p-2.5 rounded-lg bg-amber-500/12 border border-amber-400/40 text-[11.5px] text-amber-100 flex items-start gap-2"
                        >
                          <AlertTriangle className="w-3.5 h-3.5 text-amber-300 shrink-0 mt-0.5" />
                          <span>
                            已开启严格镜像：目标目录中不在当前工具包内的本机文件将被删除，请先点击「预览差异」核对清单。
                          </span>
                        </div>
                      )}

                      <div className="flex flex-wrap items-center gap-2">
                        <button
                          type="button"
                          data-testid="tools-preview-align-btn"
                          disabled={previewingAlign || applyingAlign || !alignTargetDir.trim()}
                          onClick={() => void handlePreviewAlign()}
                          className="h-8 px-3.5 rounded-lg bg-[#1E2A3F] hover:bg-[#293955] disabled:opacity-50 border border-[#344B70] text-[12px] font-medium text-[#CBE0FF] inline-flex items-center gap-1.5 cursor-pointer"
                        >
                          {previewingAlign ? (
                            <Loader2 className="w-3.5 h-3.5 animate-spin" />
                          ) : (
                            <Eye className="w-3.5 h-3.5" />
                          )}
                          <span>预览差异</span>
                        </button>
                        <button
                          type="button"
                          data-testid="tools-apply-align-btn"
                          disabled={applyingAlign || previewingAlign || !alignTargetDir.trim()}
                          onClick={() => void handleApplyAlign()}
                          className="h-8 px-4 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-50 text-[12px] font-semibold text-white inline-flex items-center gap-1.5 cursor-pointer"
                        >
                          {applyingAlign ? (
                            <Loader2 className="w-3.5 h-3.5 animate-spin" />
                          ) : (
                            <Download className="w-3.5 h-3.5" />
                          )}
                          <span>立即对齐到本机</span>
                        </button>
                      </div>

                      {/* Diff Preview Card */}
                      {alignPreview && (
                        <div
                          data-testid="tools-align-preview"
                          className="p-3 rounded-lg bg-[#0B0E13] border border-[#2C3A52] space-y-2.5"
                        >
                          <div className="flex flex-wrap items-center justify-between gap-2 text-[11.5px]">
                            <span className="font-semibold text-[#DCEBFF]">
                              差异预览（r{alignPreview.revisionNo} ·{' '}
                              {alignPreview.targetExists ? '目标目录已存在' : '将新建目标目录'}）
                            </span>
                            <span className="px-1.5 py-0.2 rounded bg-[#182234] border border-[#2D3D5A] text-[10px] font-mono-num text-[#9AC0FF]">
                              来源：{alignPreview.sourceUsed === 'nas' ? 'NAS' : '本机缓存'}
                            </span>
                          </div>
                          <div className="grid grid-cols-2 sm:grid-cols-4 gap-2 text-[11px] font-mono-num">
                            <div className="px-2.5 py-1.5 rounded bg-emerald-500/10 border border-emerald-400/30 text-emerald-200">
                              新增 {alignPreview.toAddCount}
                              <div className="text-[10px] opacity-80">
                                {formatBytes(alignPreview.toAddBytes)}
                              </div>
                            </div>
                            <div className="px-2.5 py-1.5 rounded bg-sky-500/10 border border-sky-400/30 text-sky-200">
                              更新 {alignPreview.toUpdateCount}
                              <div className="text-[10px] opacity-80">
                                {formatBytes(alignPreview.toUpdateBytes)}
                              </div>
                            </div>
                            <div className="px-2.5 py-1.5 rounded bg-slate-500/10 border border-slate-400/25 text-slate-200">
                              已一致 {alignPreview.unchangedCount}
                            </div>
                            <div className="px-2.5 py-1.5 rounded bg-amber-500/10 border border-amber-400/30 text-amber-200">
                              本机独有 {alignPreview.localOnlyCount}
                            </div>
                          </div>

                          {(alignPreview.sampleAdd.length > 0 ||
                            alignPreview.sampleUpdate.length > 0 ||
                            alignPreview.sampleLocalOnly.length > 0) && (
                            <div className="grid grid-cols-1 md:grid-cols-3 gap-2 text-[10.5px] font-mono-num">
                              {alignPreview.sampleAdd.length > 0 && (
                                <div className="rounded bg-[#10141C] border border-[#1E2635] p-2 space-y-1">
                                  <div className="text-emerald-300 font-sans font-medium">
                                    待新增示例
                                  </div>
                                  {alignPreview.sampleAdd.map((p) => (
                                    <div key={p} className="truncate text-[#C6D2E6]" title={p}>
                                      + {p}
                                    </div>
                                  ))}
                                </div>
                              )}
                              {alignPreview.sampleUpdate.length > 0 && (
                                <div className="rounded bg-[#10141C] border border-[#1E2635] p-2 space-y-1">
                                  <div className="text-sky-300 font-sans font-medium">
                                    待更新示例
                                  </div>
                                  {alignPreview.sampleUpdate.map((p) => (
                                    <div key={p} className="truncate text-[#C6D2E6]" title={p}>
                                      ~ {p}
                                    </div>
                                  ))}
                                </div>
                              )}
                              {alignPreview.sampleLocalOnly.length > 0 && (
                                <div className="rounded bg-[#10141C] border border-[#1E2635] p-2 space-y-1">
                                  <div className="text-amber-300 font-sans font-medium">
                                    本机独有示例
                                  </div>
                                  {alignPreview.sampleLocalOnly.map((p) => (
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

                      {/* Apply Result Card */}
                      {alignResult && (
                        <div
                          data-testid="tools-align-result"
                          className="p-3 rounded-lg bg-emerald-500/10 border border-emerald-400/35 text-[11.5px] text-emerald-100 space-y-1"
                        >
                          <div className="flex items-center gap-1.5 font-semibold">
                            <CheckCircle2 className="w-4 h-4 text-emerald-300 shrink-0" />
                            <span>{alignResult.message}</span>
                          </div>
                          <div className="font-mono-num text-[11px] opacity-90">
                            新增 {alignResult.addedFiles} · 更新 {alignResult.updatedFiles} · 一致{' '}
                            {alignResult.unchangedFiles} · 移除 {alignResult.removedFiles} · 下载{' '}
                            {alignResult.downloadedBlobs} 对象（{formatBytes(alignResult.downloadedBytes)}）
                          </div>
                          {alignResult.backupDir && (
                            <div className="font-mono-num text-[10.5px] text-emerald-200 break-all">
                              备份目录：{alignResult.backupDir}
                            </div>
                          )}
                          {alignResult.autoConfiguredExePath && (
                            <div className="font-mono-num text-[10.5px] text-sky-200 break-all">
                              已自动更新本机 pmxEditorPath：{alignResult.autoConfiguredExePath}
                            </div>
                          )}
                        </div>
                      )}
                    </div>
                  )}

                  {/* Searchable File Manifest */}
                  <div className="rounded-xl bg-[#0D1015] border border-[#222938] overflow-hidden">
                    <div className="px-3 py-2 bg-[#12161E] border-b border-[#202632] flex flex-wrap items-center justify-between gap-2">
                      <span className="text-[11.5px] font-semibold text-[#C8D4EA]">
                        文件清单 ({filteredFiles.length} / {selectedDetail.files.length})
                      </span>
                      <div className="relative w-full sm:w-64">
                        <Search className="w-3.5 h-3.5 text-[#727B8E] absolute left-2.5 top-1/2 -translate-y-1/2" />
                        <input
                          type="text"
                          data-testid="tools-file-filter-input"
                          value={fileFilter}
                          onChange={(e) => setFileFilter(e.target.value)}
                          placeholder="搜索文件名 / 路径…"
                          aria-label="搜索工具包文件"
                          className="w-full h-7 pl-8 pr-2 rounded-md bg-[#0B0E13] border border-[#273041] text-[11px] text-white placeholder:text-[#667085] focus:outline-none focus:border-[#4F8CFF]"
                        />
                      </div>
                    </div>
                    <div className="max-h-[280px] overflow-y-auto divide-y divide-[#1A202B]">
                      {filteredFiles.length === 0 ? (
                        <div className="py-6 text-center text-[11.5px] text-[#758096]">
                          没有匹配的文件。
                        </div>
                      ) : (
                        filteredFiles.map((f) => (
                          <div
                            key={f.relPath}
                            className="px-3 py-1.5 flex items-center justify-between gap-3 text-[11px] hover:bg-[#141923]"
                          >
                            <div className="flex items-center gap-2 min-w-0">
                              <span className="font-mono-num text-[#DCE4F2] truncate" title={f.relPath}>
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
                        ))
                      )}
                    </div>
                  </div>
                </>
              )}
            </div>
          </div>
        </section>
      </div>
    </div>
  );
}

export default ToolsAlignPanel;
