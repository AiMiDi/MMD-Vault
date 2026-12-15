import { useCallback, useEffect, useMemo, useState } from 'react';
import { RefreshCw, WifiOff } from 'lucide-react';
import {
  ApiUnavailableError,
  HeadMovedError,
  V1_FALLBACK_CAPABILITIES,
  vaultApi,
} from './api/vaultApi';
import { BottomDock } from './components/BottomDock';
import { ModelGrid } from './components/ModelGrid';
import { Sidebar, type NavSelection } from './components/Sidebar';
import { StorageStatsView } from './components/StorageStatsView';
import { ToastHost, type ToastMessage } from './components/ToastHost';
import { TopHeader, type MainViewKey } from './components/TopHeader';
import { VersionInspector } from './components/VersionInspector';
import { WorkspacePanel } from './components/WorkspacePanel';
import { CompareModal } from './components/modals/CompareModal';
import {
  buildChoicesFromManifest,
  CompatibilityModal,
  type CompatFileChoice,
} from './components/modals/CompatibilityModal';
import { CreateBranchModal } from './components/modals/CreateBranchModal';
import { DownloadModal } from './components/modals/DownloadModal';
import { ExportModal } from './components/modals/ExportModal';
import { MergeModal } from './components/modals/MergeModal';
import { RestoreModal, type RestoreSubmitPayload } from './components/modals/RestoreModal';
import { SettingsModal } from './components/modals/SettingsModal';
import {
  SnapshotModal,
  type HeadConflictState,
  type SnapshotSubmitOptions,
} from './components/modals/SnapshotModal';
import { TextureBrowserModal } from './components/modals/TextureBrowserModal';
import { formatBytes } from './utils/format';
import type {
  AppSettings,
  AssetGraphResponse,
  CapabilitiesV2,
  CardSizeKey,
  CommitManifestFile,
  CompatibilityPreviewRequest,
  CreateRefRequest,
  CreateShelfRequest,
  CreateVersionRequest,
  DownloadPlanRequest,
  ExportReleaseRequest,
  ExportReleaseResponse,
  ExternalApp,
  GraphCommitNode,
  LibraryTreeResponse,
  MergeCommitRequest,
  NasTestResponse,
  QuickFilterKey,
  RefKind,
  RestorePlanRequest,
  SortKey,
  StorageStatsResponse,
  TextureItem,
  VariantDetailResponse,
  VariantSummary,
  VaultVerifyResponse,
  VersionCompareResponse,
  VersionRecord,
  WorkspaceActionPlanRequest,
  WorkspaceStatusResponse,
  WorkspaceSubmitRequest,
} from './types/models';

const EMPTY_LIBRARY: LibraryTreeResponse = {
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

export function App() {
  // Core library & connection state
  const [library, setLibrary] = useState<LibraryTreeResponse>(EMPTY_LIBRARY);
  const [settings, setSettings] = useState<AppSettings>(() => vaultApi.demo.settings());
  const [offlineDemo, setOfflineDemo] = useState(false);
  const [reconnecting, setReconnecting] = useState(false);
  const [canLaunchDesktop, setCanLaunchDesktop] = useState(true);
  const [capabilities, setCapabilities] = useState<CapabilitiesV2>(V1_FALLBACK_CAPABILITIES);
  const [activeView, setActiveView] = useState<MainViewKey>('library');

  // M2W Personal Workspace, M3G Storage Stats, M4L Compatibility states
  const [workspaceStatus, setWorkspaceStatus] = useState<WorkspaceStatusResponse | null>(null);
  const [workspaceLoading, setWorkspaceLoading] = useState(false);
  const [workspaceRefreshing, setWorkspaceRefreshing] = useState(false);

  const [storageStats, setStorageStats] = useState<StorageStatsResponse | null>(null);
  const [storageLoading, setStorageLoading] = useState(false);

  const [compatOpen, setCompatOpen] = useState(false);
  const [compatPmxChoices, setCompatPmxChoices] = useState<CompatFileChoice[]>([]);
  const [compatVmdChoices, setCompatVmdChoices] = useState<CompatFileChoice[]>([]);

  // Navigation, search, filter, sort
  const [navSelection, setNavSelection] = useState<NavSelection>({ type: 'all' });
  const [searchQuery, setSearchQuery] = useState('');
  const [quickFilter, setQuickFilter] = useState<QuickFilterKey>('all');
  const [sortKey, setSortKey] = useState<SortKey>('updatedAt');
  const [cardSize, setCardSize] = useState<CardSizeKey>('medium');

  // Selected variant, detail & v2 DAG graph
  const [selectedVariantId, setSelectedVariantId] = useState<string | null>(null);
  const [variantDetail, setVariantDetail] = useState<VariantDetailResponse | null>(null);
  const [assetGraph, setAssetGraph] = useState<AssetGraphResponse | null>(null);
  const [detailLoading, setDetailLoading] = useState(false);
  const [selectedVersionId, setSelectedVersionId] = useState<string | null>(null);
  const [compareSelection, setCompareSelection] = useState<string[]>([]);

  // Busy states
  const [scanning, setScanning] = useState(false);
  const [generatingThumbs, setGeneratingThumbs] = useState(false);
  const [importingSavePoints, setImportingSavePoints] = useState(false);
  const [pushingToNas, setPushingToNas] = useState(false);

  // Modal states
  const [snapshotOpen, setSnapshotOpen] = useState(false);
  const [snapshotSubmitting, setSnapshotSubmitting] = useState(false);
  const [headConflict, setHeadConflict] = useState<HeadConflictState | null>(null);

  const [branchModalCommit, setBranchModalCommit] = useState<GraphCommitNode | null>(null);
  const [branchSubmitting, setBranchSubmitting] = useState(false);

  const [downloadModalCommit, setDownloadModalCommit] = useState<GraphCommitNode | null>(null);
  const [manifestFiles, setManifestFiles] = useState<CommitManifestFile[]>([]);
  const [manifestLoading, setManifestLoading] = useState(false);

  const [mergeOpen, setMergeOpen] = useState(false);

  const [compareOpen, setCompareOpen] = useState(false);
  const [comparePair, setComparePair] = useState<{ fromId: string; toId: string }>({
    fromId: '',
    toId: '',
  });
  const [compareResult, setCompareResult] = useState<VersionCompareResponse | null>(null);
  const [compareLoading, setCompareLoading] = useState(false);
  const [compareError, setCompareError] = useState<string | null>(null);

  const [restoreTarget, setRestoreTarget] = useState<VersionRecord | null>(null);
  const [restoreSubmitting, setRestoreSubmitting] = useState(false);

  const [texturesOpen, setTexturesOpen] = useState(false);
  const [textures, setTextures] = useState<TextureItem[]>([]);
  const [texturesLoading, setTexturesLoading] = useState(false);

  const [exportOpen, setExportOpen] = useState(false);
  const [exportSubmitting, setExportSubmitting] = useState(false);
  const [exportResult, setExportResult] = useState<ExportReleaseResponse | null>(null);

  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsSaving, setSettingsSaving] = useState(false);
  const [vaultVerifying, setVaultVerifying] = useState(false);
  const [verifyResult, setVerifyResult] = useState<VaultVerifyResponse | null>(null);
  const [testingNas, setTestingNas] = useState(false);
  const [nasTestResult, setNasTestResult] = useState<NasTestResponse | null>(null);

  // Toasts
  const [toasts, setToasts] = useState<ToastMessage[]>([]);

  const pushToast = useCallback(
    (kind: ToastMessage['kind'], title: string, description?: string) => {
      const id = `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
      setToasts((prev) => [...prev.slice(-3), { id, kind, title, description }]);
      window.setTimeout(() => {
        setToasts((prev) => prev.filter((t) => t.id !== id));
      }, 4600);
    },
    [],
  );

  const dismissToast = useCallback((id: string) => {
    setToasts((prev) => prev.filter((t) => t.id !== id));
  }, []);

  // Flatten all variants for quick lookup
  const allVariants = useMemo(() => {
    const out: VariantSummary[] = [];
    for (const ch of library.characters) {
      for (const sk of ch.skins) {
        for (const v of sk.variants) {
          out.push(v);
        }
      }
    }
    return out;
  }, [library]);

  const selectedVariant = useMemo(
    () => allVariants.find((v) => v.id === selectedVariantId) ?? null,
    [allVariants, selectedVariantId],
  );

  const selectedVersion = useMemo(() => {
    const versions = variantDetail?.versions ?? [];
    if (versions.length === 0) return null;
    return (
      versions.find((v) => v.id === selectedVersionId) ??
      versions.find((v) => v.id === variantDetail?.variant.activeVersionId) ??
      versions[0]
    );
  }, [variantDetail, selectedVersionId]);

  const activeFiles = useMemo(() => {
    if (!variantDetail) return [];
    return variantDetail.currentFiles.length > 0
      ? variantDetail.currentFiles
      : variantDetail.workingFiles;
  }, [variantDetail]);

  const v2Enabled =
    offlineDemo || (capabilities.apiVersion >= 2 && capabilities.supportsBranchGraph);

  const selectedCommit: GraphCommitNode | null = useMemo(() => {
    const commits = assetGraph?.commits ?? [];
    if (commits.length > 0) {
      return (
        commits.find((c) => c.id === selectedVersionId) ??
        commits.find((c) => c.id === variantDetail?.variant.activeVersionId) ??
        commits[0]
      );
    }
    if (!selectedVersion) return null;
    return {
      id: selectedVersion.id,
      variantId: selectedVersion.variantId,
      parents: selectedVersion.parentVersionId ? [selectedVersion.parentVersionId] : [],
      branchName: selectedVersion.branchName,
      versionLabel: selectedVersion.versionLabel,
      message: selectedVersion.message,
      isRelease: selectedVersion.isRelease,
      sourceType: selectedVersion.sourceType,
      sourceRef: selectedVersion.sourceRef,
      thumbnailPath: selectedVersion.thumbnailPath,
      totalRawSize: selectedVersion.totalRawSize,
      totalStoredSize: selectedVersion.totalStoredSize,
      fileCount: selectedVersion.fileCount,
      pmxStats: selectedVersion.pmxStats,
      availability: selectedVariant?.availability ?? 'archived',
      branches: [],
      tags: [],
      createdAt: selectedVersion.createdAt,
    };
  }, [assetGraph, selectedVersionId, variantDetail, selectedVersion, selectedVariant]);

  const branchHeads = useMemo(() => {
    const map: Record<string, string> = {};
    for (const ref of assetGraph?.refs ?? []) {
      if (ref.kind === 'branch' && ref.targetVersionId) {
        map[ref.name] = ref.targetVersionId;
      }
    }
    return map;
  }, [assetGraph]);

  const activeAssetId =
    assetGraph?.asset.id ?? selectedVariant?.assetId ?? selectedVariant?.id ?? '';

  const nasConfigured = Boolean(settings.remoteVaultUrl?.trim());

  // Initial & manual reload
  const loadLibraryAndSettings = useCallback(
    async (silent = false) => {
      try {
        const [lib, cfg, health, caps] = await Promise.all([
          vaultApi.getLibrary(),
          vaultApi.getSettings().catch(() => vaultApi.demo.settings()),
          vaultApi.getHealth().catch(() => null),
          vaultApi.getCapabilities().catch(() => ({ ...V1_FALLBACK_CAPABILITIES })),
        ]);
        setOfflineDemo(false);
        setLibrary(lib);
        setSettings(cfg);
        setCapabilities(caps);
        if (health) {
          setCanLaunchDesktop(health.canLaunchDesktop);
        } else if (typeof caps.canLaunchDesktopApps === 'boolean') {
          setCanLaunchDesktop(caps.canLaunchDesktopApps);
        } else {
          setCanLaunchDesktop(!cfg.vaultRoot.startsWith('/'));
        }

        // Preserve selection if still present, else select first variant
        const firstId = lib.characters[0]?.skins[0]?.variants[0]?.id ?? null;
        setSelectedVariantId((prev) => {
          if (
            prev &&
            lib.characters.some((c) =>
              c.skins.some((s) => s.variants.some((v) => v.id === prev)),
            )
          ) {
            return prev;
          }
          return firstId;
        });
        if (!silent) {
          pushToast('success', '已连接本地模型仓库服务');
        }
      } catch (err) {
        if (err instanceof ApiUnavailableError) {
          setOfflineDemo(true);
          setCapabilities({
            apiVersion: 2,
            storageLayouts: ['whole_blob', 'chunked'],
            supportsBranchGraph: true,
            supportsMerge: true,
            supportsRangeDownload: true,
            supportsZip64: true,
            workspaceWrite: true,
            chunkedRead: true,
            chunkedWrite: true,
            mmdAnalysis: 'rust-native',
          });
          const demoLib = vaultApi.demo.library();
          setLibrary(demoLib);
          setSettings(vaultApi.demo.settings());
          const firstDemo = demoLib.characters[0]?.skins[2]?.variants[0]?.id ??
            demoLib.characters[0]?.skins[0]?.variants[0]?.id ?? null;
          setSelectedVariantId((prev) => prev ?? firstDemo);
        } else {
          pushToast(
            'error',
            '加载模型库失败',
            err instanceof Error ? err.message : String(err),
          );
        }
      }
    },
    [pushToast],
  );

  useEffect(() => {
    void loadLibraryAndSettings(true);
  }, [loadLibraryAndSettings]);

  // Fetch variant detail + v2 DAG graph whenever selectedVariantId changes
  const loadVariantDetail = useCallback(
    async (variant: VariantSummary | null) => {
      if (!variant) {
        setVariantDetail(null);
        setAssetGraph(null);
        setSelectedVersionId(null);
        return;
      }

      if (offlineDemo) {
        const demo = vaultApi.demo.variantDetail(variant.id);
        const demoGraph = vaultApi.demo.assetGraph(variant.id);
        setVariantDetail(demo);
        setAssetGraph(demoGraph);
        setSelectedVersionId(demo?.variant.activeVersionId ?? demo?.versions[0]?.id ?? null);
        return;
      }

      setDetailLoading(true);
      try {
        const [detail, graph] = await Promise.all([
          vaultApi.getVariantDetail(variant.id, variant),
          capabilities.apiVersion >= 2 && capabilities.supportsBranchGraph
            ? vaultApi.getAssetGraph(variant.assetId ?? variant.id).catch(() => null)
            : Promise.resolve(null),
        ]);
        setVariantDetail(detail);
        setAssetGraph(graph);
        setSelectedVersionId((prev) => {
          const allIds = new Set([
            ...detail.versions.map((v) => v.id),
            ...(graph?.commits.map((c) => c.id) ?? []),
          ]);
          if (prev && allIds.has(prev)) return prev;
          return (
            detail.variant.activeVersionId ??
            graph?.commits[0]?.id ??
            detail.versions[0]?.id ??
            null
          );
        });
      } catch (err) {
        pushToast(
          'error',
          '加载变体详情失败',
          err instanceof Error ? err.message : String(err),
        );
      } finally {
        setDetailLoading(false);
      }
    },
    [offlineDemo, capabilities.apiVersion, capabilities.supportsBranchGraph, pushToast],
  );

  useEffect(() => {
    setCompareSelection([]);
    void loadVariantDetail(selectedVariant);
  }, [selectedVariant?.id, offlineDemo, capabilities.apiVersion]);

  // Filtered & sorted variants for Center Grid
  const { visibleVariants, breadcrumb } = useMemo(() => {
    let pool: VariantSummary[] = [];
    let crumbs: string[] = ['全部模型'];

    if (navSelection.type === 'all') {
      pool = allVariants;
    } else if (navSelection.type === 'character') {
      const ch = library.characters.find((c) => c.id === navSelection.characterId);
      if (ch) {
        crumbs = [ch.name];
        pool = ch.skins.flatMap((s) => s.variants);
      }
    } else {
      const ch = library.characters.find((c) => c.id === navSelection.characterId);
      const sk = ch?.skins.find((s) => s.id === navSelection.skinId);
      if (ch && sk) {
        crumbs = [ch.name, sk.name];
        pool = sk.variants;
      }
    }

    // Apply quick filter
    pool = pool.filter((v) => {
      if (quickFilter === 'hasPmx') return v.fileCounts.pmx > 0 || v.pmxStats != null;
      if (quickFilter === 'hasBlend') return v.fileCounts.blend > 0;
      if (quickFilter === 'releaseOnly') return v.isRelease;
      if (quickFilter === 'hasSavePoints') return v.hasSavePoints || v.savePointsCount > 0;
      return true;
    });

    // Apply instant search
    const q = searchQuery.trim().toLowerCase();
    if (q) {
      pool = pool.filter((v) => {
        const haystack = [
          v.name,
          v.characterName,
          v.skinName,
          v.workDir,
          v.latestMessage ?? '',
          v.currentVersionLabel ?? '',
          ...v.tags,
        ]
          .join(' ')
          .toLowerCase();
        return haystack.includes(q);
      });
    }

    // Apply sort
    const sorted = [...pool].sort((a, b) => {
      if (sortKey === 'name') return a.name.localeCompare(b.name, 'zh-CN');
      if (sortKey === 'versionCount') return b.versionCount - a.versionCount;
      return new Date(b.updatedAt).getTime() - new Date(a.updatedAt).getTime();
    });

    return { visibleVariants: sorted, breadcrumb: crumbs };
  }, [allVariants, library.characters, navSelection, quickFilter, searchQuery, sortKey]);

  // ---------- Handlers ----------

  const handleReconnect = async () => {
    setReconnecting(true);
    try {
      await loadLibraryAndSettings(false);
    } finally {
      setReconnecting(false);
    }
  };

  const handleScanWorkspace = async () => {
    if (offlineDemo) {
      pushToast('info', '当前处于离线预览模式', '启动本地后端服务后即可扫描真实工作区目录');
      return;
    }
    setScanning(true);
    try {
      const summary = await vaultApi.scanWorkspace();
      await loadLibraryAndSettings(true);
      if (selectedVariant) {
        await loadVariantDetail(selectedVariant);
      }
      pushToast(
        'success',
        '工作区扫描完成',
        `发现 ${summary.charactersFound} 角色 · ${summary.variantsFound} 变体（新增 ${summary.newVariants}），索引 ${summary.filesIndexed} 个文件`,
      );
    } catch (err) {
      pushToast(
        'error',
        '扫描工作区失败',
        err instanceof Error ? err.message : String(err),
      );
    } finally {
      setScanning(false);
    }
  };

  const handleRefreshThumbnails = async () => {
    if (offlineDemo) {
      pushToast('info', '离线预览模式', '连接本地后端后可从 .blend / Blender 渲染提取缩略图');
      return;
    }
    setGeneratingThumbs(true);
    try {
      const res = await vaultApi.generateThumbnails();
      await loadLibraryAndSettings(true);
      pushToast(
        'success',
        '缩略图刷新完成',
        `新生成 ${res.generated} 张，跳过 ${res.skipped} 张${res.failed > 0 ? `，失败 ${res.failed} 张` : ''}`,
      );
    } catch (err) {
      pushToast(
        'error',
        '生成缩略图失败',
        err instanceof Error ? err.message : String(err),
      );
    } finally {
      setGeneratingThumbs(false);
    }
  };

  const handlePushVersionToNas = useCallback(
    async (version: VersionRecord) => {
      if (!settings.remoteVaultUrl?.trim()) {
        pushToast('info', '尚未配置 NAS 远程地址', '请在「仓库与软件设置」中填写 NAS 服务地址');
        return;
      }
      if (offlineDemo) {
        pushToast(
          'success',
          `离线演示：已模拟推送 ${version.versionLabel} 至 NAS`,
          '上传 1 个变更对象块 (6.1 MB)，跳过 8 个未改动贴图块，节省传输 22.3 MB',
        );
        return;
      }
      setPushingToNas(true);
      try {
        const res = await vaultApi.pushVersionToNas(
          version.id,
          settings.remoteVaultUrl,
          settings.remoteApiToken,
        );
        pushToast(
          'success',
          `已推送 ${version.versionLabel} 至 NAS`,
          `上传 ${res.uploadedBlobs} 个新块 (${formatBytes(res.uploadedBytes)})，跳过 ${res.skippedBlobs} 个未改动块，节省传输 ${formatBytes(res.savedBytes)}`,
        );
      } catch (err) {
        pushToast(
          'error',
          `推送 ${version.versionLabel} 至 NAS 失败`,
          err instanceof Error ? err.message : String(err),
        );
      } finally {
        setPushingToNas(false);
      }
    },
    [offlineDemo, pushToast, settings.remoteApiToken, settings.remoteVaultUrl],
  );

  const handleTestNasConnection = async (remoteUrl: string, apiToken?: string) => {
    const trimmed = remoteUrl.trim();
    if (!trimmed) return;
    if (offlineDemo) {
      setNasTestResult({
        ok: true,
        latencyMs: 12,
        remoteStats: library.stats,
        error: null,
      });
      return;
    }
    setTestingNas(true);
    try {
      const res = await vaultApi.testNasConnection(trimmed, apiToken);
      setNasTestResult(res);
      pushToast(
        res.ok ? 'success' : 'error',
        res.ok ? `NAS 连接成功 (${res.latencyMs} ms)` : 'NAS 连接失败',
        res.ok ? trimmed : res.error || undefined,
      );
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setNasTestResult({ ok: false, latencyMs: 0, remoteStats: null, error: msg });
      pushToast('error', 'NAS 连接测试失败', msg);
    } finally {
      setTestingNas(false);
    }
  };

  const handleCreateSnapshot = async (
    req: CreateVersionRequest,
    opts: SnapshotSubmitOptions,
  ) => {
    if (!selectedVariant) return;
    setSnapshotSubmitting(true);
    setHeadConflict(null);
    try {
      if (offlineDemo) {
        const newVer: VersionRecord = {
          id: `demo-ver-${Date.now()}`,
          variantId: selectedVariant.id,
          parentVersionId: opts.expectedHeadId ?? variantDetail?.versions[0]?.id ?? null,
          branchName: req.branchName,
          versionLabel: req.versionLabel || 'v1.5',
          message: req.message,
          isRelease: req.isRelease,
          sourceType: 'snapshot',
          sourceRef: null,
          thumbnailPath: null,
          totalRawSize: 176_100_000,
          totalStoredSize: 54_800_000,
          fileCount: activeFiles.length || 9,
          pmxStats: selectedVariant.pmxStats,
          createdAt: new Date().toISOString(),
        };
        setVariantDetail((prev) =>
          prev
            ? {
                ...prev,
                variant: {
                  ...prev.variant,
                  activeVersionId: newVer.id,
                  currentVersionLabel: newVer.versionLabel,
                  isRelease: newVer.isRelease || prev.variant.isRelease,
                  versionCount: prev.versions.length + 1,
                },
                versions: [newVer, ...prev.versions],
              }
            : prev,
        );
        setAssetGraph((prev) => {
          if (!prev) return prev;
          const node: GraphCommitNode = {
            id: newVer.id,
            variantId: newVer.variantId,
            assetId: prev.asset.id,
            parents: newVer.parentVersionId ? [newVer.parentVersionId] : [],
            branchName: newVer.branchName,
            versionLabel: newVer.versionLabel,
            message: newVer.message,
            isRelease: newVer.isRelease,
            sourceType: 'snapshot',
            sourceRef: null,
            thumbnailPath: null,
            totalRawSize: newVer.totalRawSize,
            totalStoredSize: newVer.totalStoredSize,
            fileCount: newVer.fileCount,
            pmxStats: newVer.pmxStats,
            availability: 'archived',
            branches: [newVer.branchName],
            tags: [],
            createdAt: newVer.createdAt,
          };
          const updatedRefs = prev.refs.some(
            (r) => r.kind === 'branch' && r.name === newVer.branchName,
          )
            ? prev.refs.map((r) =>
                r.kind === 'branch' && r.name === newVer.branchName
                  ? { ...r, targetVersionId: newVer.id, generation: r.generation + 1 }
                  : r,
              )
            : [
                ...prev.refs,
                {
                  assetId: prev.asset.id,
                  kind: 'branch' as const,
                  name: newVer.branchName,
                  targetVersionId: newVer.id,
                  generation: 1,
                  isProtected: false,
                  createdAt: newVer.createdAt,
                  updatedAt: newVer.createdAt,
                },
              ];
          return {
            ...prev,
            refs: updatedRefs,
            commits: [node, ...prev.commits],
          };
        });
        setSelectedVersionId(newVer.id);
        setSnapshotOpen(false);
        pushToast(
          'success',
          `离线演示：已创建快照 ${newVer.versionLabel}`,
          opts.pushToNas ? '已模拟同步至 NAS 远程历史仓库' : undefined,
        );
        return;
      }

      const created = v2Enabled
        ? await vaultApi.createCommitV2(activeAssetId || selectedVariant.id, {
            branchName: req.branchName,
            expectedHeadId: opts.expectedHeadId,
            idempotencyKey: opts.idempotencyKey,
            message: req.message,
            versionLabel: req.versionLabel,
            isRelease: req.isRelease,
          })
        : await vaultApi.createVersion(selectedVariant.id, req);

      setSnapshotOpen(false);
      setHeadConflict(null);
      await loadLibraryAndSettings(true);
      await loadVariantDetail(selectedVariant);
      setSelectedVersionId(created.id);
      pushToast(
        'success',
        `快照 ${created.versionLabel} 创建成功`,
        `${created.fileCount} 个文件已通过 BLAKE3 去重归档`,
      );
      if (opts.pushToNas && settings.remoteVaultUrl?.trim()) {
        await handlePushVersionToNas(created);
      }
    } catch (err) {
      if (err instanceof HeadMovedError) {
        setHeadConflict({
          expectedHeadId: err.expectedHeadId,
          actualHeadId: err.actualHeadId,
          message: err.message,
        });
        pushToast('error', '目标分支已有新提交 (HEAD_MOVED)', '请刷新最新头或从当前基线另开分支');
      } else {
        pushToast(
          'error',
          '创建版本快照失败',
          err instanceof Error ? err.message : String(err),
        );
      }
    } finally {
      setSnapshotSubmitting(false);
    }
  };

  const handleCreateRefSubmit = async (req: CreateRefRequest) => {
    if (!selectedVariant) return;
    setBranchSubmitting(true);
    try {
      if (offlineDemo) {
        setAssetGraph((prev) => {
          if (!prev) return prev;
          const nowIso = new Date().toISOString();
          return {
            ...prev,
            refs: [
              ...prev.refs,
              {
                id: `demo-ref-${Date.now()}`,
                assetId: prev.asset.id,
                kind: req.kind,
                name: req.name,
                targetVersionId: req.fromCommitId,
                generation: 1,
                isProtected: Boolean(req.isProtected),
                createdAt: nowIso,
                updatedAt: nowIso,
              },
            ],
            commits: prev.commits.map((c) =>
              c.id === req.fromCommitId
                ? {
                    ...c,
                    branches:
                      req.kind === 'branch' ? Array.from(new Set([...c.branches, req.name])) : c.branches,
                    tags: req.kind === 'tag' ? Array.from(new Set([...c.tags, req.name])) : c.tags,
                  }
                : c,
            ),
          };
        });
        setBranchModalCommit(null);
        pushToast(
          'success',
          req.kind === 'branch' ? `已创建分支 ${req.name}` : `已创建标签 ${req.name}`,
          '0 字节新增 · 主线与工作目录保持原状',
        );
        return;
      }

      await vaultApi.createRef(activeAssetId || selectedVariant.id, req);
      setBranchModalCommit(null);
      await loadVariantDetail(selectedVariant);
      pushToast(
        'success',
        req.kind === 'branch' ? `已创建分支 ${req.name}` : `已创建固定标签 ${req.name}`,
        '仅插入引用指针（0 字节新增），主线与本地工作目录未改动',
      );
    } catch (err) {
      pushToast(
        'error',
        req.kind === 'branch' ? '创建分支失败' : '创建标签失败',
        err instanceof Error ? err.message : String(err),
      );
    } finally {
      setBranchSubmitting(false);
    }
  };

  const handleDeleteRef = async (kind: RefKind, name: string) => {
    if (!selectedVariant) return;
    try {
      if (offlineDemo) {
        setAssetGraph((prev) =>
          prev
            ? {
                ...prev,
                refs: prev.refs.filter((r) => !(r.kind === kind && r.name === name)),
                commits: prev.commits.map((c) => ({
                  ...c,
                  branches: kind === 'branch' ? c.branches.filter((b) => b !== name) : c.branches,
                  tags: kind === 'tag' ? c.tags.filter((t) => t !== name) : c.tags,
                })),
              }
            : prev,
        );
        pushToast('info', `已移除${kind === 'branch' ? '分支' : '标签'}指针 ${name}`, '提交历史与受保护标签已保留');
        return;
      }
      await vaultApi.deleteRef(activeAssetId || selectedVariant.id, kind, name);
      await loadVariantDetail(selectedVariant);
      pushToast('info', `已删除${kind === 'branch' ? '分支' : '标签'}指针 ${name}`, '历史提交与固定标签仍完整保留');
    } catch (err) {
      pushToast(
        'error',
        '删除引用指针失败',
        err instanceof Error ? err.message : String(err),
      );
    }
  };

  const handleOpenDownloadModal = async (commit: GraphCommitNode) => {
    setDownloadModalCommit(commit);
    if (!selectedVariant) return;
    if (offlineDemo) {
      setManifestFiles(vaultApi.demo.manifest(selectedVariant.id, commit.id).files);
      return;
    }
    setManifestLoading(true);
    try {
      const m = await vaultApi.getCommitManifest(commit.id);
      setManifestFiles(m.files);
    } catch (err) {
      setManifestFiles([]);
      pushToast(
        'error',
        '加载版本文件清单失败',
        err instanceof Error ? err.message : String(err),
      );
    } finally {
      setManifestLoading(false);
    }
  };

  const handleRequestDownloadPlan = useCallback(
    async (req: DownloadPlanRequest) => {
      if (offlineDemo && selectedVariant) {
        return vaultApi.demo.downloadPlan(selectedVariant.id, req);
      }
      return vaultApi.createDownloadPlan(req);
    },
    [offlineDemo, selectedVariant],
  );

  const handleExecuteDownload = useCallback(
    async (planId: string) => {
      if (offlineDemo) {
        return {
          downloadId: planId,
          status: 'ready',
          fileName: `${selectedVariant?.name ?? 'model'}_${downloadModalCommit?.versionLabel ?? 'v1'}.zip`,
          totalBytes: 24_800_000,
          blake3Hash: '3f118b0c72a45d9e',
          downloadUrl: '#demo-download',
        };
      }
      const res = await vaultApi.executeDownload(planId);
      pushToast('success', '历史版本包已准备就绪', res.fileName);
      return res;
    },
    [offlineDemo, selectedVariant?.name, downloadModalCommit?.versionLabel, pushToast],
  );

  const handlePreviewMerge = useCallback(
    async (assetId: string, sourceRefOrCommit: string, targetBranch: string) => {
      if (offlineDemo) {
        return vaultApi.demo.mergePreview(assetId, sourceRefOrCommit, targetBranch);
      }
      return vaultApi.previewMerge(assetId, sourceRefOrCommit, targetBranch);
    },
    [offlineDemo],
  );

  const handleCommitMerge = async (req: MergeCommitRequest) => {
    if (!selectedVariant) return;
    try {
      if (offlineDemo) {
        setMergeOpen(false);
        pushToast('success', `离线演示：已合并 ${req.sourceRefOrCommit} 至 ${req.targetBranch}`);
        return;
      }
      const res = await vaultApi.commitMerge(req);
      setMergeOpen(false);
      await loadLibraryAndSettings(true);
      await loadVariantDetail(selectedVariant);
      setSelectedVersionId(res.versionId);
      pushToast(
        'success',
        `已创建双父合并提交 ${res.versionLabel}`,
        `目标分支 ${res.targetBranch}，父节点 ${res.parents.length} 个`,
      );
    } catch (err) {
      pushToast(
        'error',
        '合并分支失败',
        err instanceof Error ? err.message : String(err),
      );
    }
  };

  const handleRequestRestorePlan = useCallback(
    async (req: RestorePlanRequest) => {
      if (offlineDemo && selectedVariant) {
        return vaultApi.demo.restorePlan(
          selectedVariant.workDir,
          req,
          restoreTarget?.versionLabel,
        );
      }
      return vaultApi.createRestorePlan(req);
    },
    [offlineDemo, selectedVariant, restoreTarget?.versionLabel],
  );

  const runCompare = useCallback(
    async (fromId: string, toId: string) => {
      setComparePair({ fromId, toId });
      setCompareError(null);

      if (!fromId || !toId || fromId === toId) {
        setCompareResult(null);
        setCompareError('请选择两个不同的版本进行对比');
        return;
      }

      if (offlineDemo) {
        const versions = variantDetail?.versions ?? [];
        const a = versions.find((v) => v.id === fromId);
        const b = versions.find((v) => v.id === toId);
        if (a && b) {
          setCompareResult(vaultApi.demo.compare(a, b));
        }
        return;
      }

      setCompareLoading(true);
      try {
        const res = await vaultApi.compareVersions(fromId, toId);
        setCompareResult(res);
      } catch (err) {
        setCompareResult(null);
        setCompareError(err instanceof Error ? err.message : String(err));
      } finally {
        setCompareLoading(false);
      }
    },
    [offlineDemo, variantDetail?.versions],
  );

  const handleOpenCompare = (fromId: string, toId: string) => {
    setCompareOpen(true);
    void runCompare(fromId, toId);
  };

  const handleRestoreSubmit = async (req: RestoreSubmitPayload) => {
    if (!restoreTarget) return;
    setRestoreSubmitting(true);
    try {
      if (offlineDemo) {
        setRestoreTarget(null);
        pushToast(
          'success',
          `离线演示：已模拟恢复 ${restoreTarget.versionLabel}`,
          req.targetDir
            ? `已还原到独立目录 ${req.targetDir}`
            : req.createSafetyBackup
              ? '已模拟生成 safety-backup 安全备份'
              : undefined,
        );
        return;
      }

      const res = v2Enabled
        ? await vaultApi.executeRestoreV2({
            planId: req.planId,
            commitId: restoreTarget.id,
            targetDir: req.targetDir,
            inPlace: req.inPlace,
            mode: req.mode,
            createSafetyBackup: req.createSafetyBackup,
          })
        : await vaultApi.restoreVersion(restoreTarget.id, req);
      setRestoreTarget(null);
      await loadLibraryAndSettings(true);
      if (selectedVariant) await loadVariantDetail(selectedVariant);
      pushToast(
        'success',
        `已恢复 ${res.restoredFiles} 个文件`,
        res.safetyBackupLabel
          ? `已先自动创建备份 ${res.safetyBackupLabel}，还原至 ${res.targetDir}`
          : `还原至 ${res.targetDir}`,
      );
    } catch (err) {
      pushToast(
        'error',
        '恢复版本失败',
        err instanceof Error ? err.message : String(err),
      );
    } finally {
      setRestoreSubmitting(false);
    }
  };

  const handleToggleRelease = async (version: VersionRecord) => {
    const nextState = !version.isRelease;
    try {
      if (offlineDemo) {
        setVariantDetail((prev) =>
          prev
            ? {
                ...prev,
                versions: prev.versions.map((v) =>
                  v.id === version.id ? { ...v, isRelease: nextState } : v,
                ),
              }
            : prev,
        );
        pushToast(
          'success',
          nextState ? `已将 ${version.versionLabel} 标记为正式版` : `已取消 ${version.versionLabel} 的正式版标记`,
        );
        return;
      }

      await vaultApi.setVersionRelease(version.id, nextState);
      await loadLibraryAndSettings(true);
      if (selectedVariant) await loadVariantDetail(selectedVariant);
      pushToast(
        'success',
        nextState ? `已将 ${version.versionLabel} 设为正式版` : `已取消 ${version.versionLabel} 正式版标记`,
      );
    } catch (err) {
      pushToast(
        'error',
        '更新正式版状态失败',
        err instanceof Error ? err.message : String(err),
      );
    }
  };

  const handleImportSavePoints = async () => {
    if (!selectedVariant) return;
    if (offlineDemo) {
      pushToast('info', '离线预览模式', '连接本地后端后可自动导入 SavePoints 历史快照');
      return;
    }
    setImportingSavePoints(true);
    try {
      const res = await vaultApi.importSavePoints(selectedVariant.id);
      await loadLibraryAndSettings(true);
      await loadVariantDetail(selectedVariant);
      pushToast(
        'success',
        'SavePoints 导入完成',
        `新导入 ${res.importedCount} 条历史快照，跳过已存在 ${res.skippedCount} 条`,
      );
    } catch (err) {
      pushToast(
        'error',
        '导入 SavePoints 失败',
        err instanceof Error ? err.message : String(err),
      );
    } finally {
      setImportingSavePoints(false);
    }
  };

  const handleOpenTextures = async () => {
    setTexturesOpen(true);
    if (offlineDemo) {
      setTextures(vaultApi.demo.textures());
      return;
    }

    if (!selectedVersion) {
      const workingTextures: TextureItem[] = activeFiles
        .filter((f) => f.role === 'texture')
        .map((f) => ({
          relPath: f.relPath,
          absSourcePath: f.absSourcePath,
          blake3Hash: f.blake3Hash,
          rawSize: f.rawSize,
          width: null,
          height: null,
          format: null,
        }));
      setTextures(workingTextures);
      return;
    }

    setTexturesLoading(true);
    try {
      const items = await vaultApi.getVersionTextures(selectedVersion.id);
      setTextures(items);
    } catch (err) {
      pushToast(
        'error',
        '读取贴图列表失败',
        err instanceof Error ? err.message : String(err),
      );
      setTextures([]);
    } finally {
      setTexturesLoading(false);
    }
  };

  const handleExportSubmit = async (req: ExportReleaseRequest) => {
    if (!selectedVersion) return;
    setExportSubmitting(true);
    try {
      if (offlineDemo) {
        setExportResult({
          outputPath: req.asZip ? `${req.outputDir}.zip` : req.outputDir,
          fileCount: activeFiles.length || 6,
          totalBytes: 24_800_000,
          isZip: req.asZip,
        });
        pushToast('success', '离线演示：发布包预览生成成功');
        return;
      }

      const res = await vaultApi.exportReleasePackage(selectedVersion.id, req);
      setExportResult(res);
      pushToast('success', '发布包导出成功', res.outputPath);
    } catch (err) {
      pushToast(
        'error',
        '导出发布包失败',
        err instanceof Error ? err.message : String(err),
      );
    } finally {
      setExportSubmitting(false);
    }
  };

  const handleLaunchApp = async (app: ExternalApp, targetPath: string) => {
    if (!targetPath) return;
    if (!canLaunchDesktop) {
      if (app === 'explorer') {
        await handleCopyPath(targetPath);
      } else {
        pushToast('info', '当前为 NAS 网页模式', '请在本地电脑客户端中启动外部 3D 软件');
      }
      return;
    }
    if (offlineDemo) {
      pushToast('info', `离线预览：将使用 ${app} 打开`, targetPath);
      return;
    }
    try {
      await vaultApi.launchExternalApp(app, targetPath);
      const appNames: Record<ExternalApp, string> = {
        blender: 'Blender',
        pmxeditor: 'PmxEditor',
        md: 'Marvelous Designer',
        explorer: '资源管理器',
      };
      pushToast('success', `已启动 ${appNames[app]}`, targetPath);
    } catch (err) {
      if (app === 'explorer') {
        await handleCopyPath(targetPath);
        return;
      }
      pushToast(
        'error',
        '启动外部程序失败',
        err instanceof Error ? err.message : String(err),
      );
    }
  };

  const handleCopyPath = async (path: string) => {
    try {
      await navigator.clipboard.writeText(path);
      pushToast('info', '已复制目录路径', path);
    } catch {
      pushToast('info', '工作目录路径', path);
    }
  };

  const handleSaveSettings = async (next: AppSettings) => {
    setSettingsSaving(true);
    try {
      if (offlineDemo) {
        setSettings(next);
        setSettingsOpen(false);
        pushToast('success', '离线预览：配置已暂存');
        return;
      }
      const saved = await vaultApi.updateSettings(next);
      setSettings(saved);
      setSettingsOpen(false);
      await loadLibraryAndSettings(true);
      pushToast('success', '仓库与软件设置已保存');
    } catch (err) {
      pushToast(
        'error',
        '保存设置失败',
        err instanceof Error ? err.message : String(err),
      );
    } finally {
      setSettingsSaving(false);
    }
  };

  const handleVerifyVault = async () => {
    if (offlineDemo) {
      setVerifyResult({
        ok: true,
        checkedBlobs: library.stats.totalBlobs,
        corruptedBlobs: [],
        missingBlobs: [],
        unreferencedBlobs: 0,
        stats: library.stats,
      });
      return;
    }
    setVaultVerifying(true);
    try {
      const res = await vaultApi.verifyVault();
      setVerifyResult(res);
      setLibrary((prev) => ({ ...prev, stats: res.stats }));
      pushToast(
        res.ok ? 'success' : 'error',
        res.ok ? '仓库完整性校验通过' : '检测到仓库对象异常',
        `共校验 ${res.checkedBlobs} 个 BLAKE3 对象块`,
      );
    } catch (err) {
      pushToast(
        'error',
        '校验仓库失败',
        err instanceof Error ? err.message : String(err),
      );
    } finally {
      setVaultVerifying(false);
    }
  };

  const workspaceWriteEnabled = offlineDemo
    ? true
    : typeof capabilities.workspaceWrite === 'boolean'
      ? capabilities.workspaceWrite
      : canLaunchDesktop;

  const workspacePendingCount = useMemo(() => {
    if (!workspaceStatus) return 0;
    const mods = workspaceStatus.copies.reduce(
      (sum, c) => sum + c.modifiedCount + c.addedCount + c.missingCount,
      0,
    );
    const outbox = workspaceStatus.outbox.filter((o) => o.status !== 'confirmed').length;
    return mods + outbox;
  }, [workspaceStatus]);

  const loadWorkspaceStatus = useCallback(
    async (refresh = false) => {
      if (offlineDemo) {
        setWorkspaceStatus(vaultApi.demo.workspaceStatus());
        return;
      }
      if (refresh) setWorkspaceRefreshing(true);
      else setWorkspaceLoading(true);
      try {
        const list = await vaultApi.listWorkspaces();
        const wsId = workspaceStatus?.workspace.id ?? list[0]?.id ?? 'default';
        const st = refresh
          ? await vaultApi.refreshWorkspace(wsId)
          : await vaultApi.getWorkspaceStatus(wsId);
        setWorkspaceStatus(st);
      } catch (err) {
        pushToast(
          'error',
          '加载个人工作区失败',
          err instanceof Error ? err.message : String(err),
        );
      } finally {
        setWorkspaceLoading(false);
        setWorkspaceRefreshing(false);
      }
    },
    [offlineDemo, workspaceStatus?.workspace.id, pushToast],
  );

  const loadStorageStats = useCallback(async () => {
    if (offlineDemo) {
      setStorageStats(vaultApi.demo.storageStats());
      return;
    }
    setStorageLoading(true);
    try {
      const res = await vaultApi.getStorageStats();
      setStorageStats(res);
    } catch (err) {
      pushToast(
        'error',
        '加载存储统计失败',
        err instanceof Error ? err.message : String(err),
      );
    } finally {
      setStorageLoading(false);
    }
  }, [offlineDemo, pushToast]);

  useEffect(() => {
    if (activeView === 'workspace' && !workspaceStatus) {
      void loadWorkspaceStatus(false);
    } else if (activeView === 'storage' && !storageStats) {
      void loadStorageStats();
    }
  }, [activeView, workspaceStatus, storageStats, loadWorkspaceStatus, loadStorageStats]);

  const handleWorkspaceRequestPlan = useCallback(
    async (req: WorkspaceActionPlanRequest) => {
      if (offlineDemo) {
        return vaultApi.demo.workspacePlan(req);
      }
      const wsId = workspaceStatus?.workspace.id ?? 'default';
      return vaultApi.planWorkspaceAction(wsId, req);
    },
    [offlineDemo, workspaceStatus?.workspace.id],
  );

  const handleWorkspaceApplyPlan = useCallback(
    async (planId: string) => {
      if (offlineDemo) {
        pushToast('success', '离线演示：工作区计划已执行');
        return {
          planId,
          action: 'release' as const,
          appliedFiles: 3,
          skippedFiles: 0,
          netBytesFreed: 142_600_000,
          warnings: [],
        };
      }
      const wsId = workspaceStatus?.workspace.id ?? 'default';
      const res = await vaultApi.applyWorkspacePlan(wsId, planId);
      await loadWorkspaceStatus(true);
      pushToast(
        'success',
        `工作区操作已完成 (${res.action})`,
        res.netBytesFreed > 0
          ? `处理 ${res.appliedFiles} 个文件，净释放 ${formatBytes(res.netBytesFreed)}`
          : `处理 ${res.appliedFiles} 个文件`,
      );
      return res;
    },
    [offlineDemo, workspaceStatus?.workspace.id, loadWorkspaceStatus, pushToast],
  );

  const handleWorkspaceSubmitChanges = useCallback(
    async (req: WorkspaceSubmitRequest) => {
      if (offlineDemo) {
        pushToast(
          'success',
          `离线演示：部分提交 ${req.selectedPaths.length} 个文件成功`,
          '未勾选的文件已沿用基线版本，已加入待推队列',
        );
        return;
      }
      const wsId = workspaceStatus?.workspace.id ?? 'default';
      try {
        const res = await vaultApi.submitWorkspaceChanges(wsId, req);
        await loadWorkspaceStatus(true);
        await loadLibraryAndSettings(true);
        pushToast(
          res.outboxStatus === 'conflict' ? 'error' : 'success',
          `工作区提交 ${res.versionLabel} (${res.outboxStatus === 'confirmed' ? 'NAS 已确认' : '已入待推队列'})`,
          `提交 ${res.modifiedCommittedCount} 项，沿用基线 ${res.baselineReusedCount} 项`,
        );
      } catch (err) {
        pushToast(
          'error',
          '工作区部分提交失败',
          err instanceof Error ? err.message : String(err),
        );
      }
    },
    [offlineDemo, workspaceStatus?.workspace.id, loadWorkspaceStatus, loadLibraryAndSettings, pushToast],
  );

  const handleWorkspaceCreateShelf = useCallback(
    async (req: CreateShelfRequest) => {
      if (offlineDemo) {
        pushToast('success', `离线演示：已暂存 ${req.name}（仅本机未同步）`);
        return;
      }
      const wsId = workspaceStatus?.workspace.id ?? 'default';
      const shelf = await vaultApi.createShelf(wsId, req);
      await loadWorkspaceStatus(true);
      pushToast('success', `已创建暂存 ${shelf.name}`, '暂存保存在本机 CAS，未同步至 NAS');
    },
    [offlineDemo, workspaceStatus?.workspace.id, loadWorkspaceStatus, pushToast],
  );

  const handleWorkspaceApplyShelf = useCallback(
    async (shelfId: string) => {
      if (offlineDemo) {
        pushToast('success', '离线演示：已取回暂存修改到当前副本');
        return;
      }
      const wsId = workspaceStatus?.workspace.id ?? 'default';
      const res = await vaultApi.applyShelf(wsId, shelfId);
      await loadWorkspaceStatus(true);
      pushToast('success', `已取回暂存（应用 ${res.appliedFiles} 个文件）`);
    },
    [offlineDemo, workspaceStatus?.workspace.id, loadWorkspaceStatus, pushToast],
  );

  const handleOpenCompatibilityModal = useCallback(async () => {
    if (!selectedVariant || !selectedCommit) return;
    setCompatOpen(true);
    if (offlineDemo) {
      const m = vaultApi.demo.manifest(selectedVariant.id, selectedCommit.id);
      const { pmx, vmd } = buildChoicesFromManifest(
        selectedVariant.name,
        selectedCommit.id,
        selectedCommit.versionLabel,
        m.files,
      );
      setCompatPmxChoices(pmx);
      setCompatVmdChoices([
        ...vmd,
        {
          commitId: selectedCommit.id,
          versionLabel: selectedCommit.versionLabel,
          fileId: 'demo-camera-vmd',
          relPath: 'camera/Toon_Camera.vmd',
          assetName: selectedVariant.name,
        },
      ]);
      return;
    }
    try {
      const m = await vaultApi.getCommitManifest(selectedCommit.id);
      const { pmx, vmd } = buildChoicesFromManifest(
        selectedVariant.name,
        selectedCommit.id,
        selectedCommit.versionLabel,
        m.files,
      );
      setCompatPmxChoices(pmx);
      setCompatVmdChoices(vmd);
    } catch (err) {
      pushToast(
        'error',
        '加载兼容检测候选文件失败',
        err instanceof Error ? err.message : String(err),
      );
    }
  }, [offlineDemo, selectedVariant, selectedCommit, pushToast]);

  const handlePreviewCompatibility = useCallback(
    async (req: CompatibilityPreviewRequest) => {
      if (offlineDemo) {
        return vaultApi.demo.compatibilityPreview(req);
      }
      return vaultApi.previewCompatibility(req);
    },
    [offlineDemo],
  );

  const toggleCompareSelection = (versionId: string) => {
    setCompareSelection((prev) => {
      if (prev.includes(versionId)) return prev.filter((id) => id !== versionId);
      if (prev.length >= 2) return [prev[1], versionId];
      return [...prev, versionId];
    });
  };

  return (
    <div className="h-screen w-screen bg-[#0F1115] text-[#ECEEF2] flex flex-col overflow-hidden">
      {/* Offline Fallback Banner (ONLY shown when backend is unreachable) */}
      {offlineDemo && (
        <div className="h-8 shrink-0 bg-amber-500/15 border-b border-amber-500/35 px-4 flex items-center justify-between text-[12px] text-amber-200 select-none">
          <div className="flex items-center gap-2 min-w-0">
            <WifiOff className="w-3.5 h-3.5 text-amber-400 shrink-0" />
            <span className="truncate">
              <strong>后端未连接 — 显示离线预览数据</strong>
              <span className="hidden sm:inline text-amber-200/80 ml-2">
                （等待本地服务 http://127.0.0.1:17420 启动）
              </span>
            </span>
          </div>
          <button
            type="button"
            onClick={handleReconnect}
            disabled={reconnecting}
            className="h-6 px-2.5 rounded bg-amber-500/25 hover:bg-amber-500/35 text-amber-100 text-[11.5px] font-medium flex items-center gap-1 transition cursor-pointer shrink-0"
          >
            <RefreshCw className={`w-3 h-3 ${reconnecting ? 'animate-spin' : ''}`} />
            <span>{reconnecting ? '连接中...' : '重新连接'}</span>
          </button>
        </div>
      )}

      {/* 1. Top Header Bar */}
      <TopHeader
        activeView={activeView}
        onChangeView={setActiveView}
        workspacePendingCount={workspacePendingCount}
        v2Enabled={v2Enabled}
        searchQuery={searchQuery}
        onSearchChange={setSearchQuery}
        quickFilter={quickFilter}
        onQuickFilterChange={setQuickFilter}
        stats={library.stats}
        scanning={scanning}
        onScanWorkspace={handleScanWorkspace}
        onOpenSettings={() => {
          setVerifyResult(null);
          setNasTestResult(null);
          setSettingsOpen(true);
        }}
        onOpenSnapshot={() => setSnapshotOpen(true)}
        canCreateSnapshot={Boolean(selectedVariant)}
      />

      {/* 2+3+4. Main Studio Workspace (资产库 | 个人工作区 | 存储统计) */}
      <main className="flex-1 min-h-0 flex overflow-hidden">
        {activeView === 'workspace' ? (
          <WorkspacePanel
            status={workspaceStatus}
            loading={workspaceLoading}
            refreshing={workspaceRefreshing}
            workspaceWrite={workspaceWriteEnabled}
            onRefresh={() => void loadWorkspaceStatus(true)}
            onRequestPlan={handleWorkspaceRequestPlan}
            onApplyPlan={handleWorkspaceApplyPlan}
            onSubmitChanges={handleWorkspaceSubmitChanges}
            onCreateShelf={handleWorkspaceCreateShelf}
            onApplyShelf={handleWorkspaceApplyShelf}
          />
        ) : activeView === 'storage' ? (
          <StorageStatsView
            stats={storageStats}
            loading={storageLoading}
            onRefresh={() => void loadStorageStats()}
          />
        ) : (
          <>
            <Sidebar
              characters={library.characters}
              stats={library.stats}
              selection={navSelection}
              onSelect={setNavSelection}
              onOpenSettings={() => {
                setVerifyResult(null);
                setNasTestResult(null);
                setSettingsOpen(true);
              }}
            />

            <ModelGrid
              breadcrumb={breadcrumb}
              variants={visibleVariants}
              selectedVariantId={selectedVariantId}
              onSelectVariant={(v) => setSelectedVariantId(v.id)}
              sortKey={sortKey}
              onSortChange={setSortKey}
              cardSize={cardSize}
              onCardSizeChange={setCardSize}
              workspaceRoot={settings.workspaceRoot}
              scanning={scanning}
              generatingThumbs={generatingThumbs}
              onScanWorkspace={handleScanWorkspace}
              onRefreshThumbnails={handleRefreshThumbnails}
              hasActiveSearchOrFilter={searchQuery.trim().length > 0 || quickFilter !== 'all'}
              onResetFilters={() => {
                setSearchQuery('');
                setQuickFilter('all');
              }}
            />

            <VersionInspector
              variant={selectedVariant}
              detail={variantDetail}
              graph={assetGraph}
              v2Enabled={v2Enabled}
              loading={detailLoading}
              selectedVersionId={selectedCommit?.id ?? selectedVersion?.id ?? null}
              onSelectVersion={setSelectedVersionId}
              compareSelection={compareSelection}
              onToggleCompareSelection={toggleCompareSelection}
              onClearCompareSelection={() => setCompareSelection([])}
              onOpenCompare={handleOpenCompare}
              onOpenRestore={(ver) => setRestoreTarget(ver)}
              onOpenCreateBranch={(commit) => setBranchModalCommit(commit)}
              onOpenDownload={(commit) => void handleOpenDownloadModal(commit)}
              onOpenMerge={() => setMergeOpen(true)}
              onDeleteRef={(kind, name) => void handleDeleteRef(kind, name)}
              onToggleRelease={handleToggleRelease}
              onImportSavePoints={handleImportSavePoints}
              importingSavePoints={importingSavePoints}
              nasConfigured={nasConfigured}
              pushingToNas={pushingToNas}
              onPushToNas={(ver) => void handlePushVersionToNas(ver)}
              onOpenSnapshot={() => {
                setHeadConflict(null);
                setSnapshotOpen(true);
              }}
              onOpenFolder={(p) => handleLaunchApp('explorer', p)}
              onCopyPath={handleCopyPath}
            />
          </>
        )}
      </main>

      {/* 5. Bottom Software & Action Dock */}
      <BottomDock
        variant={selectedVariant}
        selectedVersion={selectedVersion}
        files={activeFiles}
        canLaunchDesktop={canLaunchDesktop}
        v2Enabled={v2Enabled}
        onLaunchApp={handleLaunchApp}
        onCopyPath={handleCopyPath}
        onOpenTextures={handleOpenTextures}
        onOpenExport={() => {
          setExportResult(null);
          setExportOpen(true);
        }}
        onOpenDownload={() => selectedCommit && void handleOpenDownloadModal(selectedCommit)}
        onOpenCreateBranch={() => selectedCommit && setBranchModalCommit(selectedCommit)}
        onOpenCompatibility={() => void handleOpenCompatibilityModal()}
      />

      {/* 6. Rich Modals */}
      <SnapshotModal
        open={snapshotOpen}
        onClose={() => {
          setSnapshotOpen(false);
          setHeadConflict(null);
        }}
        variant={selectedVariant}
        detail={variantDetail}
        branchHeads={branchHeads}
        defaultBranchName={selectedCommit?.branchName}
        headConflict={headConflict}
        onRefreshHead={async () => {
          if (selectedVariant) await loadVariantDetail(selectedVariant);
        }}
        onBranchFromBaseline={(fromCommitId) => {
          setSnapshotOpen(false);
          setHeadConflict(null);
          const target =
            assetGraph?.commits.find((c) => c.id === fromCommitId) ?? selectedCommit;
          if (target) setBranchModalCommit(target);
        }}
        onClearConflict={() => setHeadConflict(null)}
        submitting={snapshotSubmitting}
        nasConfigured={nasConfigured}
        nasUrl={settings.remoteVaultUrl}
        defaultAutoPushToNas={Boolean(settings.autoPushToNas)}
        onSubmit={handleCreateSnapshot}
      />

      <CreateBranchModal
        open={Boolean(branchModalCommit)}
        onClose={() => setBranchModalCommit(null)}
        assetName={selectedVariant?.name ?? ''}
        baseCommit={branchModalCommit}
        existingNames={(assetGraph?.refs ?? []).map((r) => r.name)}
        submitting={branchSubmitting}
        onSubmit={handleCreateRefSubmit}
      />

      <DownloadModal
        open={Boolean(downloadModalCommit)}
        onClose={() => setDownloadModalCommit(null)}
        assetId={activeAssetId}
        assetName={selectedVariant?.name ?? ''}
        commit={downloadModalCommit}
        allCommits={assetGraph?.commits ?? []}
        manifestFiles={manifestFiles}
        manifestLoading={manifestLoading}
        onRequestPlan={handleRequestDownloadPlan}
        onExecuteDownload={handleExecuteDownload}
      />

      <MergeModal
        open={mergeOpen}
        onClose={() => setMergeOpen(false)}
        assetId={activeAssetId}
        assetName={selectedVariant?.name ?? ''}
        branchRefs={(assetGraph?.refs ?? []).filter((r) => r.kind === 'branch')}
        defaultSourceBranch={
          selectedCommit?.branchName && selectedCommit.branchName !== 'main'
            ? selectedCommit.branchName
            : undefined
        }
        onPreviewMerge={handlePreviewMerge}
        onCommitMerge={handleCommitMerge}
      />

      <CompareModal
        open={compareOpen}
        onClose={() => setCompareOpen(false)}
        variantName={selectedVariant?.name ?? ''}
        versions={variantDetail?.versions ?? []}
        fromVersionId={comparePair.fromId}
        toVersionId={comparePair.toId}
        onChangePair={(a, b) => void runCompare(a, b)}
        compareResult={compareResult}
        loading={compareLoading}
        error={compareError}
      />

      <RestoreModal
        open={Boolean(restoreTarget)}
        onClose={() => setRestoreTarget(null)}
        variant={selectedVariant}
        assetId={activeAssetId}
        version={restoreTarget}
        defaultAutoBackup={settings.autoSafetyBackup}
        v2Enabled={v2Enabled}
        submitting={restoreSubmitting}
        onRequestPlan={handleRequestRestorePlan}
        onSubmit={handleRestoreSubmit}
      />

      <TextureBrowserModal
        open={texturesOpen}
        onClose={() => setTexturesOpen(false)}
        titleSubtitle={
          selectedVariant
            ? `${selectedVariant.name}${selectedVersion ? ` · ${selectedVersion.versionLabel}` : ''}`
            : ''
        }
        textures={textures}
        loading={texturesLoading}
      />

      <ExportModal
        open={exportOpen}
        onClose={() => setExportOpen(false)}
        variant={selectedVariant}
        version={selectedVersion}
        files={activeFiles}
        vaultRoot={settings.vaultRoot}
        submitting={exportSubmitting}
        result={exportResult}
        onSubmit={handleExportSubmit}
        onOpenFolder={(p) => handleLaunchApp('explorer', p)}
      />

      <SettingsModal
        open={settingsOpen}
        onClose={() => setSettingsOpen(false)}
        settings={settings}
        stats={library.stats}
        saving={settingsSaving}
        verifying={vaultVerifying}
        verifyResult={verifyResult}
        testingNas={testingNas}
        nasTestResult={nasTestResult}
        onSave={handleSaveSettings}
        onVerifyVault={handleVerifyVault}
        onTestNas={handleTestNasConnection}
      />

      <CompatibilityModal
        open={compatOpen}
        onClose={() => setCompatOpen(false)}
        pmxChoices={compatPmxChoices}
        vmdChoices={compatVmdChoices}
        onPreview={handlePreviewCompatibility}
      />

      <ToastHost toasts={toasts} onDismiss={dismissToast} />
    </div>
  );
}

export default App;
