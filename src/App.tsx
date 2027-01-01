import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { HardDrive, RefreshCw, Server, WifiOff } from 'lucide-react';
import {
  ApiHttpError,
  ApiUnavailableError,
  AuthRequiredError,
  getActiveDataSource,
  getLocalDesktopApiBaseUrl,
  getRemoteSourceConfig,
  hasPersistedDataSourceChoice,
  HeadMovedError,
  initDesktopLocalApiBaseUrl,
  isTauriRuntime,
  isUsingRemoteNasSource,
  setActiveDataSource,
  setRemoteSourceConfig,
  V1_FALLBACK_CAPABILITIES,
  vaultApi,
  type DataSourceMode,
} from './api/vaultApi';
import { collabApi, formatCommitSyncError } from './api/collabApi';
import { compareCovers, coverKey, coverPaths, groupCharacters, loadCoverChoices } from './utils/gallery';
import { buildOutfitDerivedBranchInput } from './utils/branchCompose';
import { legacyTrackIndex, localPairings } from './preview/media';
import { AuthGate } from './components/AuthGate';
import { BottomDock } from './components/BottomDock';
import {
  MediaStudioView,
  type MediaAssetOption,
  type MediaDownloadCategory,
} from './components/MediaStudioView';
import { ModelGrid, type LibraryScopeKey } from './components/ModelGrid';
import { OutfitBuilderView } from './components/OutfitBuilderView';
import { PartsWardrobeView } from './components/PartsWardrobeView';
import { ReferenceGalleryView } from './components/ReferenceGalleryView';
import { Sidebar, type NavSelection } from './components/Sidebar';
import { StorageStatsView } from './components/StorageStatsView';
import { ToastHost, type ToastMessage } from './components/ToastHost';
import { TopHeader, type MainViewKey } from './components/TopHeader';
import { VersionInspector } from './components/VersionInspector';
import { WorkspacePanel } from './components/WorkspacePanel';
import type { BranchSyncModalTab } from './components/modals/BranchSyncModal';
import type { PreviewSourceTab } from './components/modals/Preview3DModal';
import type { PruneHistoryVersionItem } from './components/modals/PruneHistoryModal';
import type { RestoreSubmitPayload } from './components/modals/RestoreModal';
import type {
  HeadConflictState,
  SnapshotSubmitOptions,
} from './components/modals/SnapshotModal';
import {
  buildChoicesFromManifest,
  type CompatFileChoice,
} from './utils/compatibility';

const AccountSecurityModal = lazy(() =>
  import('./components/modals/AccountSecurityModal').then((m) => ({
    default: m.AccountSecurityModal,
  })),
);
const ClientDownloadModal = lazy(() =>
  import('./components/modals/ClientDownloadModal').then((m) => ({
    default: m.ClientDownloadModal,
  })),
);
const DesktopUpdateModal = lazy(() =>
  import('./components/modals/DesktopUpdateModal').then((m) => ({
    default: m.DesktopUpdateModal,
  })),
);
const SkillsCollabView = lazy(() =>
  import('./components/SkillsCollabView').then((m) => ({
    default: m.SkillsCollabView,
  })),
);
const ProjectsView = lazy(() =>
  import('./components/ProjectsView').then((m) => ({
    default: m.ProjectsView,
  })),
);
const BranchSyncModal = lazy(() =>
  import('./components/modals/BranchSyncModal').then((m) => ({ default: m.BranchSyncModal })),
);
const CompareModal = lazy(() =>
  import('./components/modals/CompareModal').then((m) => ({ default: m.CompareModal })),
);
const CompatibilityModal = lazy(() =>
  import('./components/modals/CompatibilityModal').then((m) => ({
    default: m.CompatibilityModal,
  })),
);
const CreateBranchModal = lazy(() =>
  import('./components/modals/CreateBranchModal').then((m) => ({ default: m.CreateBranchModal })),
);
const DownloadModal = lazy(() =>
  import('./components/modals/DownloadModal').then((m) => ({ default: m.DownloadModal })),
);
const ExportModal = lazy(() =>
  import('./components/modals/ExportModal').then((m) => ({ default: m.ExportModal })),
);
const MergeModal = lazy(() =>
  import('./components/modals/MergeModal').then((m) => ({ default: m.MergeModal })),
);
const Preview3DModal = lazy(() =>
  import('./components/modals/Preview3DModal').then((m) => ({ default: m.Preview3DModal })),
);
const DeleteModelModal = lazy(() =>
  import('./components/modals/DeleteModelModal').then((m) => ({ default: m.DeleteModelModal })),
);
const PruneHistoryModal = lazy(() =>
  import('./components/modals/PruneHistoryModal').then((m) => ({ default: m.PruneHistoryModal })),
);
const RestoreModal = lazy(() =>
  import('./components/modals/RestoreModal').then((m) => ({ default: m.RestoreModal })),
);
const SettingsModal = lazy(() =>
  import('./components/modals/SettingsModal').then((m) => ({ default: m.SettingsModal })),
);
const SnapshotModal = lazy(() =>
  import('./components/modals/SnapshotModal').then((m) => ({ default: m.SnapshotModal })),
);
const TextureBrowserModal = lazy(() =>
  import('./components/modals/TextureBrowserModal').then((m) => ({
    default: m.TextureBrowserModal,
  })),
);
import { copyTextToClipboard } from './utils/aiRef';
import { assetKindLabel, formatBytes } from './utils/format';
import type { DesktopUpdateCheckResult, LiveTransferStatus } from './types/collab';
import type {
  AppSettings,
  AssemblySlotInput,
  AssetGraphResponse,
  AssetRecord,
  AuthChangePasswordRequest,
  AuthLoginRequest,
  AuthRotateApiTokenResponse,
  AuthSetupRequest,
  AuthStatusResponse,
  BuildAssemblyRequest,
  BuildAssemblyResponse,
  BranchCompositionSummary,
  BranchSyncExecuteRequest,
  BranchSyncPreviewRequest,
  CapabilitiesV2,
  CardSizeKey,
  CategoryRecord,
  CommitManifestFile,
  CommitPreviewSourcesResponse,
  CompatibilityPreviewRequest,
  CreateAdaptationRequest,
  CreateCategoryRequest,
  CreateCommitV2Result,
  CreateRefRequest,
  CreateReferenceRequest,
  CreateReferenceVersionRequest,
  CreateShelfRequest,
  CreateVersionRequest,
  DeleteVariantResponse,
  DeleteVersionsReport,
  DeleteVersionsRequest,
  DependentBranchSummary,
  DownloadPlanRequest,
  ExportReleaseRequest,
  ExportReleaseResponse,
  ExternalApp,
  GcV2Report,
  GraphCommitNode,
  HealthInfo,
  JobStatusRecord,
  LibraryTreeResponse,
  MediaTracksResponse,
  MergeCommitRequest,
  NasPushTelemetry,
  NasTestResponse,
  PartItem,
  Preview3dResponse,
  PreviewLinkedShadowItem,
  QuickFilterKey,
  RefKind,
  ReferenceSetDto,
  ReferenceVersionDetailDto,
  ReferenceVersionListResponse,
  ResolveAssemblyRequest,
  ResolveAssemblyResponse,
  RestorePlanRequest,
  RestoreReferenceVersionRequest,
  SaveAssemblyRequest,
  SavedAssemblySummary,
  SaveMediaTracksRequest,
  SortKey,
  StorageStatsResponse,
  TextureItem,
  UpdateCategoryRequest,
  UpdatePartBindingRequest,
  UpdateReferenceRequest,
  UpdateReferenceVersionRequest,
  UploadReferenceImageOptions,
  UpsertBranchCompositionInput,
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

const EMPTY_SETTINGS: AppSettings = {
  workspaceRoot: '',
  vaultRoot: '',
  blenderPath: '',
  pmxEditorPath: '',
  mdPath: '',
  pythonPath: '',
  autoSafetyBackup: true,
  autoGenerateThumbnails: true,
  remoteVaultUrl: '',
  remoteApiToken: '',
  autoPushToNas: false,
  extra: {},
};

const LIBRARY_SYNC_TASK_KINDS = new Set([
  'mirror_sync',
  'mirror_hydrate',
  'pin_cache',
  'hydrate',
  'nas_push',
  'nas_pull',
]);

export function matchesLibraryScope(kind: string, scope: LibraryScopeKey): boolean {
  const normalized = kind.trim().toLowerCase();
  if (scope === 'scenes') return normalized === 'scene';
  if (scope === 'references') return normalized === 'reference';
  if (scope === 'models') {
    return (
      normalized !== 'scene' &&
      normalized !== 'motion' &&
      normalized !== 'audio' &&
      normalized !== 'reference'
    );
  }
  return true;
}

function buildMediaAssetOptions(
  assetsV2: AssetRecord[],
  variants: VariantSummary[],
): MediaAssetOption[] {
  const variantById = new Map<string, VariantSummary>();
  for (const v of variants) {
    variantById.set(v.id, v);
    if (v.assetId) variantById.set(v.assetId, v);
  }
  const result: MediaAssetOption[] = [];
  for (const a of assetsV2) {
    const kind = (a.kind || '').toLowerCase();
    const linked =
      (a.legacyVariantId ? variantById.get(a.legacyVariantId) : undefined) ??
      variantById.get(a.id);
    if (kind === 'motion' || kind === 'audio') {
      result.push({
        ...a,
        skinName: linked?.skinName,
        characterName: linked?.characterName,
        vmdCount: linked?.fileCounts.vmd,
      });
    } else if (kind === 'scene') {
      // Exclude plain 3D stage .pmx scenes from Motion & Audio Studio;
      // keep genuine M9 performance scene projects or VMD-only scene records.
      const origin = (a.origin || '').toLowerCase();
      const isPerformanceProject =
        origin === 'assembly' ||
        origin === 'scene_builder' ||
        (linked != null && linked.fileCounts.vmd > 0 && linked.fileCounts.pmx === 0);
      if (isPerformanceProject) {
        result.push({
          ...a,
          skinName: linked?.skinName,
          characterName: linked?.characterName,
          vmdCount: linked?.fileCounts.vmd,
        });
      }
    }
  }
  // Start with a movement sequence when available, then list the other packs in library order.
  const movement = (a: MediaAssetOption) =>
    a.kind === 'motion' && /走路|步行|移动|移動|歩行|walk/i.test((a.skinName ?? '') + a.name);
  return result.sort((a,b) => Number(movement(b)) - Number(movement(a)) ||
    (movement(a) ? (b.vmdCount ?? 0) - (a.vmdCount ?? 0) : 0));
}

export function App() {
  const isDesktopTauri = isTauriRuntime();
  const [dataSource, setDataSource] = useState<DataSourceMode>(() => getActiveDataSource());
  const [localRemoteConfig, setLocalRemoteConfig] = useState<{
    url: string;
    token: string;
    cfAccessClientId: string;
    cfAccessClientSecret: string;
  }>(() => getRemoteSourceConfig());
  const [pinnedAssetIds, setPinnedAssetIds] = useState<Set<string>>(() => new Set());
  const [pinnedCharacters, setPinnedCharacters] = useState<Set<string>>(() => new Set());
  const [showThumbnails, setShowThumbnails] = useState<boolean>(() => {
    if (typeof window === 'undefined') return true;
    try {
      return window.localStorage.getItem('mmd_vault_show_thumbnails') !== '0';
    } catch {
      return true;
    }
  });

  const handleToggleShowThumbnails = useCallback(() => {
    setShowThumbnails((prev) => {
      const next = !prev;
      try {
        window.localStorage.setItem('mmd_vault_show_thumbnails', next ? '1' : '0');
      } catch {
        // ignore storage errors
      }
      return next;
    });
  }, []);

  // Core library & connection state
  const [library, setLibrary] = useState<LibraryTreeResponse>(EMPTY_LIBRARY);
  const libraryRef = useRef<LibraryTreeResponse>(library);
  libraryRef.current = library;
  const [settings, setSettings] = useState<AppSettings>(EMPTY_SETTINGS);
  const [settingsLoaded, setSettingsLoaded] = useState(false);
  const [settingsLoading, setSettingsLoading] = useState(false);
  const [settingsLoadError, setSettingsLoadError] = useState<string | null>(null);
  const [serverHealth, setServerHealth] = useState<HealthInfo | null>(null);
  const [offlineDemo, setOfflineDemo] = useState(false);
  const [reconnecting, setReconnecting] = useState(false);
  const [canLaunchDesktop, setCanLaunchDesktop] = useState(true);
  const [capabilities, setCapabilities] = useState<CapabilitiesV2>(V1_FALLBACK_CAPABILITIES);
  const [activeView, setActiveView] = useState<MainViewKey>('library');
  const [libraryScope, setLibraryScope] = useState<LibraryScopeKey>('models');
  const activeViewRef = useRef<MainViewKey>(activeView);
  activeViewRef.current = activeView;
  const libraryScopeRef = useRef<LibraryScopeKey>(libraryScope);
  libraryScopeRef.current = libraryScope;

  // M2W Personal Workspace, M3G Storage Stats, M4L Compatibility states
  const [workspaceStatus, setWorkspaceStatus] = useState<WorkspaceStatusResponse | null>(null);
  const [workspaceLoading, setWorkspaceLoading] = useState(false);
  const [workspaceRefreshing, setWorkspaceRefreshing] = useState(false);

  const [storageStats, setStorageStats] = useState<StorageStatsResponse | null>(null);
  const [storageLoading, setStorageLoading] = useState(false);

  const [compatOpen, setCompatOpen] = useState(false);
  const [pruneHistoryTarget, setPruneHistoryTarget] = useState<{
    assetId: string;
    assetTitle: string;
    versions: PruneHistoryVersionItem[];
    anchorVersionId?: string | null;
    isReference?: boolean;
    onAfterComplete?: () => void;
  } | null>(null);
  const [deleteModelTarget, setDeleteModelTarget] = useState<{
    variant: VariantSummary;
    versionCount: number;
    sourceMode: DataSourceMode;
    isRemoteNas: boolean;
    sourceScopeLabel: string;
  } | null>(null);
  const [compatPmxChoices, setCompatPmxChoices] = useState<CompatFileChoice[]>([]);
  const [compatVmdChoices, setCompatVmdChoices] = useState<CompatFileChoice[]>([]);

  // Custom Library Groups / Categories & Custom Asset Types (#108/#109)
  const [categories, setCategories] = useState<CategoryRecord[]>([]);
  const [assetCategories, setAssetCategories] = useState<Record<string, string[]>>({});
  const [assetKinds, setAssetKinds] = useState<Record<string, string>>({});

  // Wave 3: M4 Parts Wardrobe, M5 Media Studio, M6 3D Preview, M7-M9 Outfit Builder, References (#203)
  const [references, setReferences] = useState<ReferenceSetDto[]>([]);
  const [referenceAssetIds, setReferenceAssetIds] = useState<string[]>([]);
  const [referencesLoaded, setReferencesLoaded] = useState(false);
  const [refTypeLabels, setRefTypeLabels] = useState<Record<string, string>>({});
  const [referencesLoading, setReferencesLoading] = useState(false);
  const referencesLoadedRef = useRef(false);

  // Web Login, First-Time Setup & Account Security State
  const [authStatus, setAuthStatus] = useState<AuthStatusResponse | null>(null);
  const [authNotice, setAuthNotice] = useState<string | null>(null);
  const [authCfBlocked, setAuthCfBlocked] = useState(false);
  const [accountSecurityOpen, setAccountSecurityOpen] = useState(false);
  const [clientDownloadOpen, setClientDownloadOpen] = useState(false);
  const [desktopUpdateOpen, setDesktopUpdateOpen] = useState(false);
  const [desktopUpdateInfo, setDesktopUpdateInfo] = useState<DesktopUpdateCheckResult | null>(
    null,
  );
  const [liveTransfers, setLiveTransfers] = useState<LiveTransferStatus | null>(null);

  // Quiet delayed background check for Windows Desktop Client updates
  useEffect(() => {
    if (!isDesktopTauri) return;
    const timer = window.setTimeout(() => {
      void collabApi
        .checkDesktopUpdate('auto')
        .then((res) => setDesktopUpdateInfo(res))
        .catch(() => undefined);
    }, 3500);
    return () => window.clearTimeout(timer);
  }, [isDesktopTauri]);

  const [parts, setParts] = useState<PartItem[]>([]);
  const [partsLoading, setPartsLoading] = useState(false);
  const [partsIndexing, setPartsIndexing] = useState(false);
  const partsLoadedRef = useRef(false);
  const savedAssembliesLoadedRef = useRef(false);
  const loadPartsRef = useRef<(() => Promise<void>) | null>(null);
  const loadSavedAssembliesRef = useRef<(() => Promise<void>) | null>(null);

  const [mediaData, setMediaData] = useState<MediaTracksResponse | null>(null);
  const [mediaLoading, setMediaLoading] = useState(false);
  const [mediaAssets, setMediaAssets] = useState<MediaAssetOption[]>([]);
  const [selectedMediaAssetId, setSelectedMediaAssetId] = useState<string | null>(null);
  const lastLoadedMediaKeyRef = useRef<string | null>(null);
  const mediaRequest = useRef<AbortController | null>(null);
  const previewRequest = useRef<AbortController | null>(null);
  useEffect(() => () => {
    mediaRequest.current?.abort();
    previewRequest.current?.abort();
  }, [dataSource]);

  const [preview3dOpen, setPreview3dOpen] = useState(false);
  const [preview3dSubtitle, setPreview3dSubtitle] = useState('');
  const [preview3dCommitId, setPreview3dCommitId] = useState<string | null>(null);
  const [preview3dData, setPreview3dData] = useState<Preview3dResponse | null>(null);
  const [preview3dLoading, setPreview3dLoading] = useState(false);
  const [preview3dError, setPreview3dError] = useState<string | null>(null);
  const [preview3dSources, setPreview3dSources] = useState<CommitPreviewSourcesResponse | null>(null);
  const [preview3dSourcesLoading, setPreview3dSourcesLoading] = useState(false);
  const [preview3dActiveTab, setPreview3dActiveTab] = useState<PreviewSourceTab | undefined>(undefined);
  const [preview3dActiveShadowId, setPreview3dActiveShadowId] = useState<string | null>(null);
  const [preview3dGeneratingGlb, setPreview3dGeneratingGlb] = useState(false);

  const [outfitSlots, setOutfitSlots] = useState<AssemblySlotInput[]>([]);
  const [outfitResolved, setOutfitResolved] = useState<ResolveAssemblyResponse | null>(null);
  const [outfitResolving, setOutfitResolving] = useState(false);
  const [outfitBuilding, setOutfitBuilding] = useState(false);
  const [outfitSaving, setOutfitSaving] = useState(false);
  const [outfitAdapting, setOutfitAdapting] = useState(false);
  const [activeJob, setActiveJob] = useState<JobStatusRecord | null>(null);
  const [lastBuildResult, setLastBuildResult] = useState<BuildAssemblyResponse | null>(null);
  const [outfitPreview3d, setOutfitPreview3d] = useState<Preview3dResponse | null>(null);
  const [savedAssemblies, setSavedAssemblies] = useState<SavedAssemblySummary[]>([]);
  const [savedAssembliesLoading, setSavedAssembliesLoading] = useState(false);
  const jobPollTimerRef = useRef<number | null>(null);

  const [branchSyncModal, setBranchSyncModal] = useState<{
    open: boolean;
    tab: BranchSyncModalTab;
    composition: BranchCompositionSummary | null;
    targetBranchName?: string;
  }>({ open: false, tab: 'sync', composition: null });
  const [branchModalInitMode, setBranchModalInitMode] = useState<'plain' | 'composed' | 'shadow'>('plain');
  const [branchModalPreselectedPart, setBranchModalPreselectedPart] = useState<PartItem | null>(null);
  const [propagatingSync, setPropagatingSync] = useState(false);
  const [snapshotInitMarkShadowSynced, setSnapshotInitMarkShadowSynced] = useState(false);
  const [snapshotDefaultBranch, setSnapshotDefaultBranch] = useState<string | undefined>(undefined);

  // Navigation, search, filter, sort
  const [navSelection, setNavSelection] = useState<NavSelection>({ type: 'all' });
  const navSelectionRef = useRef<NavSelection>(navSelection);
  navSelectionRef.current = navSelection;
  const [searchQuery, setSearchQuery] = useState('');
  const [quickFilter, setQuickFilter] = useState<QuickFilterKey>('all');
  const searchInputRef = useRef<HTMLInputElement>(null);
  const pendingSearchFocusRef = useRef(false);
  const [sortKey, setSortKey] = useState<SortKey>('gallery');

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setInspectorExpanded(false);
        if (activeViewRef.current === 'library') {
          searchInputRef.current?.focus();
          searchInputRef.current?.select();
        } else {
          pendingSearchFocusRef.current = true;
          setActiveView('library');
        }
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, []);

  useEffect(() => {
    if (activeView !== 'library' || !pendingSearchFocusRef.current) return;
    const raf = window.requestAnimationFrame(() => {
      if (activeViewRef.current !== 'library') return;
      pendingSearchFocusRef.current = false;
      searchInputRef.current?.focus();
      searchInputRef.current?.select();
    });
    return () => window.cancelAnimationFrame(raf);
  }, [activeView]);
  const [coverChoices, setCoverChoices] = useState(loadCoverChoices);
  const [inspectorOpen, setInspectorOpen] = useState(false);
  const [inspectorExpanded, setInspectorExpanded] = useState(false);
  const detailRequest = useRef(0);
  const pendingSelectedVersionRef = useRef<{ variantId: string; commitId: string } | null>(null);
  const [cardSize, setCardSize] = useState<CardSizeKey>('medium');

  // Selected variant, detail & v2 DAG graph
  const [selectedVariantId, setSelectedVariantId] = useState<string | null>(null);
  const libraryReqSeqRef = useRef(0);
  const libraryInFlightCountRef = useRef(0);
  const lastLibraryLoadedAtRef = useRef(0);
  const lastReturnRefreshAttemptRef = useRef(0);
  const nonSilentRefreshCountRef = useRef(0);
  const seenSucceededLibraryTasksRef = useRef<Set<string> | null>(null);
  const [refreshingLibrary, setRefreshingLibrary] = useState(false);
  const offlineDemoRef = useRef(offlineDemo);
  offlineDemoRef.current = offlineDemo;
  const authBlockedRef = useRef(false);
  authBlockedRef.current = Boolean(authStatus?.authRequired && !authStatus?.authenticated);
  const selectedVariantIdRef = useRef<string | null>(selectedVariantId);
  selectedVariantIdRef.current = selectedVariantId;
  const inspectorOpenRef = useRef(inspectorOpen);
  inspectorOpenRef.current = inspectorOpen;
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
  const [nasPushProgress, setNasPushProgress] = useState<NasPushTelemetry | null>(null);
  const nasPushPollTimerRef = useRef<number | null>(null);
  const [uploadingThumbSlot, setUploadingThumbSlot] = useState<0 | 1 | null>(null);

  // Modal states
  const [snapshotOpen, setSnapshotOpen] = useState(false);
  const [snapshotSubmitting, setSnapshotSubmitting] = useState(false);
  const [headConflict, setHeadConflict] = useState<HeadConflictState | null>(null);

  const [branchModalCommit, setBranchModalCommit] = useState<GraphCommitNode | null>(null);
  const [branchSubmitting, setBranchSubmitting] = useState(false);

  const [downloadGraph, setDownloadGraph] = useState<AssetGraphResponse | null>(null);
  const [downloadCategory, setDownloadCategory] = useState<MediaDownloadCategory>();
  const downloadRequest = useRef(0);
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

  const isNasServer = useMemo(() => {
    if (isDesktopTauri && dataSource === 'nas') return true;
    const mode = (serverHealth?.mode ?? capabilities.mode ?? '').toLowerCase();
    if (mode === 'docker' || mode === 'nas') return true;
    if (serverHealth && !serverHealth.canLaunchDesktop) return true;
    if (capabilities.canLaunchDesktopApps === false) return true;
    return !canLaunchDesktop;
  }, [
    isDesktopTauri,
    dataSource,
    serverHealth,
    capabilities.mode,
    capabilities.canLaunchDesktopApps,
    canLaunchDesktop,
  ]);

  const nasConfigured = !isNasServer && Boolean(settings.remoteVaultUrl?.trim());
  const canPinLocalCache = !offlineDemo && (isDesktopTauri || !isNasServer);

  const resolveDeleteScope = useCallback(() => {
    const sourceMode = getActiveDataSource();
    if (offlineDemo) {
      return {
        sourceMode,
        isRemoteNas: false,
        sourceScopeLabel: '本机缓存库',
      };
    }
    const mode = (serverHealth?.mode ?? capabilities.mode ?? '').toLowerCase();
    const isRemoteNas = isDesktopTauri
      ? isUsingRemoteNasSource()
      : mode === 'docker' || mode === 'nas' || mode === 'server' || !canLaunchDesktop;
    return {
      sourceMode,
      isRemoteNas,
      sourceScopeLabel: isRemoteNas ? 'NAS 远端库' : '本机缓存库',
    };
  }, [offlineDemo, isDesktopTauri, serverHealth?.mode, capabilities.mode, canLaunchDesktop]);

  const applyMirrorPinsFromConfig = useCallback(
    (cfg: { pinnedAssetIds?: string[]; pinnedCharacters?: string[] } | null) => {
      if (!cfg) return;
      setPinnedAssetIds(new Set(cfg.pinnedAssetIds ?? []));
      setPinnedCharacters(new Set(cfg.pinnedCharacters ?? []));
    },
    [],
  );

  // Initial & manual reload
  const loadLibraryAndSettings = useCallback(
    async (silent = false) => {
      const reqSeq = ++libraryReqSeqRef.current;
      libraryInFlightCountRef.current += 1;
      let reqSource: DataSourceMode = getActiveDataSource();
      try {
        if (isDesktopTauri) {
          await initDesktopLocalApiBaseUrl();
          const [localCfg, mirrorCfg] = await Promise.all([
            vaultApi.getLocalSettingsDirect().catch(() => null),
            collabApi.getMirrorConfig().catch(() => null),
          ]);
          if (reqSeq !== libraryReqSeqRef.current) return;
          if (mirrorCfg) {
            applyMirrorPinsFromConfig(mirrorCfg);
          }
          let effectiveUrl = getRemoteSourceConfig().url;
          if (localCfg) {
            effectiveUrl =
              (localCfg.remoteVaultUrl ?? '').trim() ||
              (mirrorCfg?.effectiveRemoteUrl ?? '').trim();
            const effectiveToken = (localCfg.remoteApiToken ?? '').trim();
            const effectiveCfId = (localCfg.extra?.cfAccessClientId ?? '').trim();
            const effectiveCfSecret = (localCfg.extra?.cfAccessClientSecret ?? '').trim();
            setLocalRemoteConfig({
              url: effectiveUrl,
              token: effectiveToken,
              cfAccessClientId: effectiveCfId,
              cfAccessClientSecret: effectiveCfSecret,
            });
            setRemoteSourceConfig(effectiveUrl, effectiveToken, effectiveCfId, effectiveCfSecret);
          } else if (!effectiveUrl && mirrorCfg?.effectiveRemoteUrl?.trim()) {
            effectiveUrl = mirrorCfg.effectiveRemoteUrl.trim();
            const prev = getRemoteSourceConfig();
            setLocalRemoteConfig({
              url: effectiveUrl,
              token: prev.token,
              cfAccessClientId: prev.cfAccessClientId,
              cfAccessClientSecret: prev.cfAccessClientSecret,
            });
            setRemoteSourceConfig(
              effectiveUrl,
              prev.token,
              prev.cfAccessClientId,
              prev.cfAccessClientSecret,
            );
          }
          if (
            !hasPersistedDataSourceChoice() &&
            effectiveUrl &&
            (localCfg?.extra?.preferredDataSource === 'nas' ||
              (localCfg?.extra?.preferredDataSource !== 'local' &&
                mirrorCfg?.mode === 'edge_mirror'))
          ) {
            setDeleteModelTarget(null);
            setActiveDataSource('nas');
            setDataSource('nas');
          } else if (getActiveDataSource() === 'nas' && !effectiveUrl) {
            setDeleteModelTarget(null);
            setActiveDataSource('local');
            setDataSource('local');
          }
        }

        if (reqSeq !== libraryReqSeqRef.current) return;
        const activeSource = getActiveDataSource();
        reqSource = activeSource;
        const probedAuth = await vaultApi.getAuthStatus().catch((err) => {
          if (err instanceof ApiUnavailableError) throw err;
          if (err instanceof AuthRequiredError && err.errorCode === 'CF_ACCESS_REQUIRED') {
            throw err;
          }
          return null;
        });
        if (reqSeq !== libraryReqSeqRef.current || getActiveDataSource() !== reqSource) return;
        if (probedAuth) {
          setAuthStatus(probedAuth);
          if (probedAuth.authenticated) {
            setAuthCfBlocked(false);
          }
          if (probedAuth.authRequired && !probedAuth.authenticated) {
            setSettingsLoaded(false);
            setOfflineDemo(false);
            return;
          }
        }
        const shouldLoadRefs =
          activeViewRef.current === 'references' || libraryScopeRef.current === 'references';
        const [lib, cfg, health, caps, catRes, assetsV2, refRes] = await Promise.all([
          vaultApi.getLibrary(),
          vaultApi.getSettings().catch(() => null),
          vaultApi.getHealth().catch(() => null),
          vaultApi.getCapabilities().catch(() => ({ ...V1_FALLBACK_CAPABILITIES })),
          vaultApi.listCategories().catch(() => null),
          vaultApi.listAssetsV2().catch(() => []),
          shouldLoadRefs ? vaultApi.listReferences().catch(() => null) : Promise.resolve(null),
        ]);
        if (reqSeq !== libraryReqSeqRef.current || getActiveDataSource() !== reqSource) return;
        setOfflineDemo(false);
        setAuthCfBlocked(false);
        setLibrary(lib);
        lastLibraryLoadedAtRef.current = Date.now();
        setReferenceAssetIds(
          assetsV2.filter((a) => a.kind === 'reference').map((a) => a.id),
        );
        if (refRes) {
          setReferences(refRes.references);
          setRefTypeLabels(refRes.refTypeLabels ?? {});
          referencesLoadedRef.current = true;
          setReferencesLoaded(true);
        }
        if (cfg) {
          setSettings(cfg);
          setSettingsLoaded(true);
          setSettingsLoadError(null);
          if (isDesktopTauri && activeSource === 'local') {
            const url = (cfg.remoteVaultUrl ?? '').trim();
            const token = (cfg.remoteApiToken ?? '').trim();
            const cfAccessClientId = (cfg.extra?.cfAccessClientId ?? '').trim();
            const cfAccessClientSecret = (cfg.extra?.cfAccessClientSecret ?? '').trim();
            setLocalRemoteConfig({ url, token, cfAccessClientId, cfAccessClientSecret });
            setRemoteSourceConfig(url, token, cfAccessClientId, cfAccessClientSecret);
          }
        }
        if (health) {
          setServerHealth(health);
        }
        setCapabilities(caps);

        const flatVariants = lib.characters.flatMap((c) => c.skins.flatMap((s) => s.variants));
        const standaloneMedia = buildMediaAssetOptions(assetsV2, flatVariants);
        setMediaAssets(standaloneMedia);
        setSelectedMediaAssetId((prev) => {
          if (prev && standaloneMedia.some((a) => a.id === prev)) {
            return prev;
          }
          return standaloneMedia[0]?.id ?? null;
        });

        const mergedKinds: Record<string, string> = { ...(catRes?.assetKinds ?? {}) };
        if (catRes) {
          setCategories(catRes.categories);
          const mergedCats: Record<string, string[]> = { ...catRes.assetCategories };
          for (const a of assetsV2) {
            if (a.kind) {
              mergedKinds[a.id] = a.kind;
              if (a.legacyVariantId) mergedKinds[a.legacyVariantId] = a.kind;
            }
            if (a.categoryIds && a.categoryIds.length > 0) {
              mergedCats[a.id] = a.categoryIds;
              if (a.legacyVariantId) mergedCats[a.legacyVariantId] = a.categoryIds;
            } else if (a.legacyVariantId && mergedCats[a.id]) {
              mergedCats[a.legacyVariantId] = mergedCats[a.id];
            }
          }
          setAssetCategories(mergedCats);
          setAssetKinds(mergedKinds);
        }

        if (isDesktopTauri && activeSource === 'nas') {
          setCanLaunchDesktop(false);
        } else if (health) {
          setCanLaunchDesktop(health.canLaunchDesktop);
        } else if (typeof caps.canLaunchDesktopApps === 'boolean') {
          setCanLaunchDesktop(caps.canLaunchDesktopApps);
        } else if (cfg) {
          setCanLaunchDesktop(!cfg.vaultRoot.startsWith('/'));
        }

        // Preserve selection if still present, else prefer first model variant
        const firstModel = [...flatVariants].sort(compareCovers).find((v) =>
          matchesLibraryScope(
            mergedKinds[v.assetId ?? v.id] ?? mergedKinds[v.id] ?? v.assetKind ?? 'model',
            'models',
          ),
        );
        const firstId = firstModel?.id ?? flatVariants[0]?.id ?? null;
        setSelectedVariantId((prev) => {
          if (prev && flatVariants.some((v) => v.id === prev)) {
            return prev;
          }
          return firstId;
        });
        if (!silent) {
          pushToast(
            'success',
            activeSource === 'nas' ? '已直连 NAS 远端仓库' : '已连接模型仓库服务',
          );
        }
      } catch (err) {
        if (reqSeq !== libraryReqSeqRef.current || getActiveDataSource() !== reqSource) return;
        if (err instanceof AuthRequiredError) {
          const isCfBlock = err.errorCode === 'CF_ACCESS_REQUIRED';
          setOfflineDemo(false);
          setAuthCfBlocked(isCfBlock);
          setAuthNotice(err.message || '请先登录后访问 Model Vault');
          const latest = isCfBlock
            ? null
            : await vaultApi.getAuthStatus().catch(() => null);
          if (reqSeq !== libraryReqSeqRef.current || getActiveDataSource() !== reqSource) return;
          setAuthStatus(
            latest ?? {
              authRequired: true,
              authenticated: false,
              authMethod: 'none',
              needsSetup: err.needsSetup,
              setupRequiresApiToken: false,
              username: null,
              hasPasswordAccount: !err.needsSetup,
              hasApiToken: false,
              hasEnvApiToken: false,
              hasDbApiToken: false,
              dbApiTokenPrefix: null,
              activeSessions: 0,
              mode: 'unknown',
            },
          );
        } else if (err instanceof ApiUnavailableError) {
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
            supportsPartsIndex: true,
            supportsMediaStudio: true,
            supports3dPreview: true,
            supportsOutfitAssembly: true,
            supportsBlendAssembly: true,
            supportsReferences: true,
          });
          const [demoLib, demoCats, demoMedia, demoRefs] = await Promise.all([
            vaultApi.demo.library(),
            vaultApi.demo.categories(),
            vaultApi.demo.mediaTracks(),
            vaultApi.demo.references(),
          ]);
          if (reqSeq !== libraryReqSeqRef.current || getActiveDataSource() !== reqSource) return;
          setLibrary(demoLib);
          // Never overwrite settings with fake Windows DEMO_SETTINGS when offline (#145)
          setCategories(demoCats.categories);
          setAssetCategories(demoCats.assetCategories);
          setAssetKinds(demoCats.assetKinds ?? {});
          setReferences(demoRefs.references);
          setReferenceAssetIds(demoRefs.references.map((r) => r.assetId));
          setRefTypeLabels(demoRefs.refTypeLabels ?? {});
          referencesLoadedRef.current = true;
          setReferencesLoaded(true);
          setMediaAssets([
            {
              id: demoMedia.assetId,
              kind: 'motion',
              name: demoMedia.assetName,
              legacyVariantId: null,
              origin: 'workspace_scan',
              status: 'active',
              workspaceId: null,
              workDir: 'F:\\blender\\演示动作与音频',
              availability: 'archived',
              createdAt: new Date().toISOString(),
              updatedAt: new Date().toISOString(),
            },
          ]);
          setSelectedMediaAssetId((prev) => prev ?? demoMedia.assetId);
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
      } finally {
        libraryInFlightCountRef.current = Math.max(0, libraryInFlightCountRef.current - 1);
      }
    },
    [isDesktopTauri, pushToast],
  );

  useEffect(() => {
    void loadLibraryAndSettings(true);
  }, [loadLibraryAndSettings]);

  // Refresh pinned local-cache sets for non-Docker standalone/web desktop views
  useEffect(() => {
    if (!canPinLocalCache || isDesktopTauri) return;
    void collabApi
      .getMirrorConfig()
      .then((cfg) => applyMirrorPinsFromConfig(cfg))
      .catch(() => undefined);
  }, [canPinLocalCache, isDesktopTauri, applyMirrorPinsFromConfig]);

  const handleLocalConfigSaved = useCallback(async () => {
    const [localCfg, mirrorCfg] = await Promise.all([
      isDesktopTauri ? vaultApi.getLocalSettingsDirect().catch(() => null) : Promise.resolve(null),
      collabApi.getMirrorConfig().catch(() => null),
    ]);
    if (mirrorCfg) {
      applyMirrorPinsFromConfig(mirrorCfg);
    }
    if (isDesktopTauri) {
      const prev = getRemoteSourceConfig();
      const url = localCfg
        ? (localCfg.remoteVaultUrl ?? '').trim() || (mirrorCfg?.effectiveRemoteUrl ?? '').trim()
        : (mirrorCfg?.effectiveRemoteUrl ?? '').trim() || prev.url;
      const token = localCfg
        ? (localCfg.remoteApiToken ?? '').trim()
        : prev.token;
      const cfId = localCfg
        ? (localCfg.extra?.cfAccessClientId ?? '').trim()
        : prev.cfAccessClientId;
      const cfSecret = localCfg
        ? (localCfg.extra?.cfAccessClientSecret ?? '').trim()
        : prev.cfAccessClientSecret;
      setLocalRemoteConfig({
        url,
        token,
        cfAccessClientId: cfId,
        cfAccessClientSecret: cfSecret,
      });
      setRemoteSourceConfig(url, token, cfId, cfSecret);
      if (localCfg && getActiveDataSource() === 'local') {
        setSettings((prevSettings) => ({
          ...prevSettings,
          ...localCfg,
          extra: { ...(prevSettings.extra ?? {}), ...(localCfg.extra ?? {}) },
        }));
      }
    }
  }, [isDesktopTauri, applyMirrorPinsFromConfig]);

  const handleTogglePinCharacterCache = useCallback(
    async (characterName: string) => {
      if (!canPinLocalCache) return;
      const currentlyPinned = pinnedCharacters.has(characterName);
      try {
        const res = await collabApi.pinAndCacheToLocal({
          action: currentlyPinned ? 'unpin' : 'pin',
          characterNames: [characterName],
          label: characterName,
          hydrateNow: !currentlyPinned,
        });
        setPinnedAssetIds(new Set(res.pinnedAssetIds ?? []));
        setPinnedCharacters(new Set(res.pinnedCharacters ?? []));
        pushToast(
          'success',
          currentlyPinned ? '已取消本地缓存固定' : '已加入本地缓存并开始后台拉取',
          res.message || `角色目录：${characterName}`,
        );
      } catch (err) {
        pushToast(
          'error',
          currentlyPinned ? '取消缓存固定失败' : '加入本地缓存失败',
          err instanceof Error ? err.message : String(err),
        );
      }
    },
    [canPinLocalCache, pinnedCharacters, pushToast],
  );

  const handleTogglePinModelCache = useCallback(
    async (variant: VariantSummary) => {
      if (!canPinLocalCache) return;
      const assetId = variant.assetId || variant.id;
      const individuallyPinned =
        pinnedAssetIds.has(assetId) || pinnedAssetIds.has(variant.id);
      const charPinnedOnly =
        !individuallyPinned && pinnedCharacters.has(variant.characterName);
      if (charPinnedOnly) {
        pushToast(
          'info',
          `该模型随角色目录「${variant.characterName}」固定`,
          '如需取消固定，请在左侧角色目录点击固定图标取消。',
        );
        return;
      }
      const currentlyPinned = individuallyPinned;
      try {
        const res = await collabApi.pinAndCacheToLocal({
          action: currentlyPinned ? 'unpin' : 'pin',
          assetIds: [assetId],
          commitIds:
            !currentlyPinned && variant.activeVersionId
              ? [variant.activeVersionId]
              : [],
          label: variant.name,
          hydrateNow: !currentlyPinned,
        });
        setPinnedAssetIds(new Set(res.pinnedAssetIds ?? []));
        setPinnedCharacters(new Set(res.pinnedCharacters ?? []));
        pushToast(
          'success',
          currentlyPinned ? '已取消本地缓存固定' : '已加入本地缓存并开始后台拉取',
          res.message || variant.name,
        );
      } catch (err) {
        pushToast(
          'error',
          currentlyPinned ? '取消缓存固定失败' : '加入本地缓存失败',
          err instanceof Error ? err.message : String(err),
        );
      }
    },
    [canPinLocalCache, pinnedAssetIds, pinnedCharacters, pushToast],
  );

  const handlePinVariantsBatchToCache = useCallback(
    async (variantsToPin: VariantSummary[], label: string) => {
      if (!canPinLocalCache || variantsToPin.length === 0) return;
      const assetIds = Array.from(
        new Set(variantsToPin.map((v) => v.assetId || v.id).filter(Boolean)),
      );
      const commitIds = Array.from(
        new Set(variantsToPin.map((v) => v.activeVersionId).filter((id): id is string => Boolean(id))),
      );
      try {
        const res = await collabApi.pinAndCacheToLocal({
          action: 'pin',
          assetIds,
          commitIds,
          label,
          hydrateNow: true,
        });
        setPinnedAssetIds(new Set(res.pinnedAssetIds ?? []));
        setPinnedCharacters(new Set(res.pinnedCharacters ?? []));
        pushToast(
          'success',
          '已加入本地缓存并开始后台拉取',
          res.message || `${label}（${assetIds.length} 个模型）`,
        );
      } catch (err) {
        pushToast(
          'error',
          '批量加入本地缓存失败',
          err instanceof Error ? err.message : String(err),
        );
      }
    },
    [canPinLocalCache, pushToast],
  );

  // Fetch variant detail + v2 DAG graph whenever selectedVariantId changes
  const loadVariantDetail = useCallback(
    async (variant: VariantSummary | null) => {
      const request = ++detailRequest.current;
      setDetailLoading(false);
      if (!variant) {
        setVariantDetail(null);
        setAssetGraph(null);
        setSelectedVersionId(null);
        return;
      }

      if (offlineDemo) {
        const [demo, demoGraph] = await Promise.all([
          vaultApi.demo.variantDetail(variant.id),
          vaultApi.demo.assetGraph(variant.id),
        ]);
        if (request !== detailRequest.current) return;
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
        if (request !== detailRequest.current) return;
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
        if (request !== detailRequest.current) return;
        pushToast(
          'error',
          '加载变体详情失败',
          err instanceof Error ? err.message : String(err),
        );
      } finally {
        if (request === detailRequest.current) setDetailLoading(false);
      }
    },
    [offlineDemo, capabilities.apiVersion, capabilities.supportsBranchGraph, pushToast],
  );

  // Refresh library tree, categories, asset kinds, references index, and open inspector detail
  const reloadLibrarySlice = useCallback(
    async (opts?: { rethrow?: boolean }): Promise<LibraryTreeResponse | null> => {
      if (offlineDemoRef.current || authBlockedRef.current) return null;
      const reqSeq = ++libraryReqSeqRef.current;
      libraryInFlightCountRef.current += 1;
      const reqSource = getActiveDataSource();
      try {
        const [lib, catRes, assetsV2] = await Promise.all([
          vaultApi.getLibrary(),
          vaultApi.listCategories().catch(() => null),
          vaultApi.listAssetsV2().catch(() => null),
        ]);
        if (reqSeq !== libraryReqSeqRef.current || getActiveDataSource() !== reqSource) {
          return null;
        }
        setLibrary(lib);
        lastLibraryLoadedAtRef.current = Date.now();
        const flatVariants = lib.characters.flatMap((c) => c.skins.flatMap((s) => s.variants));
        if (assetsV2 !== null) {
          setReferenceAssetIds(
            assetsV2.filter((a) => a.kind === 'reference').map((a) => a.id),
          );
          const standaloneMedia = buildMediaAssetOptions(assetsV2, flatVariants);
          setMediaAssets(standaloneMedia);
          setSelectedMediaAssetId((prev) => {
            if (prev && standaloneMedia.some((a) => a.id === prev)) {
              return prev;
            }
            return standaloneMedia[0]?.id ?? null;
          });
        }
        if (catRes) {
          setCategories(catRes.categories);
          const mergedCats: Record<string, string[]> = { ...catRes.assetCategories };
          const mergedKinds: Record<string, string> = { ...(catRes.assetKinds ?? {}) };
          if (assetsV2 !== null) {
            for (const a of assetsV2) {
              if (a.kind) {
                mergedKinds[a.id] = a.kind;
                if (a.legacyVariantId) mergedKinds[a.legacyVariantId] = a.kind;
              }
              if (a.categoryIds && a.categoryIds.length > 0) {
                mergedCats[a.id] = a.categoryIds;
                if (a.legacyVariantId) mergedCats[a.legacyVariantId] = a.categoryIds;
              } else if (a.legacyVariantId && mergedCats[a.id]) {
                mergedCats[a.legacyVariantId] = mergedCats[a.id];
              }
            }
          }
          for (const v of flatVariants) {
            if (v.assetId && v.assetId !== v.id) {
              if (mergedKinds[v.assetId]) mergedKinds[v.id] = mergedKinds[v.assetId];
              if (mergedCats[v.assetId]) mergedCats[v.id] = mergedCats[v.assetId];
            }
          }
          setAssetCategories(mergedCats);
          setAssetKinds(mergedKinds);
        } else if (assetsV2 !== null) {
          const updatedKindAssetIds = new Set<string>();
          const updatedCatAssetIds = new Set<string>();
          for (const a of assetsV2) {
            if (a.kind) updatedKindAssetIds.add(a.id);
            if (a.categoryIds && a.categoryIds.length > 0) updatedCatAssetIds.add(a.id);
          }
          setAssetKinds((prev) => {
            const next = { ...prev };
            for (const a of assetsV2) {
              if (a.kind) {
                next[a.id] = a.kind;
                if (a.legacyVariantId) next[a.legacyVariantId] = a.kind;
              }
            }
            for (const v of flatVariants) {
              if (v.assetId && v.assetId !== v.id && updatedKindAssetIds.has(v.assetId)) {
                next[v.id] = next[v.assetId];
              }
            }
            return next;
          });
          setAssetCategories((prev) => {
            const next = { ...prev };
            for (const a of assetsV2) {
              if (a.categoryIds && a.categoryIds.length > 0) {
                next[a.id] = a.categoryIds;
                if (a.legacyVariantId) next[a.legacyVariantId] = a.categoryIds;
              } else if (a.legacyVariantId && next[a.id]) {
                next[a.legacyVariantId] = next[a.id];
              }
            }
            for (const v of flatVariants) {
              if (v.assetId && v.assetId !== v.id && updatedCatAssetIds.has(v.assetId)) {
                next[v.id] = next[v.assetId];
              }
            }
            return next;
          });
        }
        if (inspectorOpenRef.current && selectedVariantIdRef.current) {
          const freshVariant = flatVariants.find((v) => v.id === selectedVariantIdRef.current);
          if (freshVariant) {
            void loadVariantDetail(freshVariant);
          }
        }
        return lib;
      } catch (err) {
        if (
          opts?.rethrow &&
          reqSeq === libraryReqSeqRef.current &&
          getActiveDataSource() === reqSource
        ) {
          throw err;
        }
        return null;
      } finally {
        libraryInFlightCountRef.current = Math.max(0, libraryInFlightCountRef.current - 1);
      }
    },
    [loadVariantDetail],
  );

  useEffect(() => {
    setCompareSelection([]);
    setAssetGraph(null);
    setVariantDetail(null);
    const pending = pendingSelectedVersionRef.current;
    if (pending && pending.variantId === selectedVariant?.id) {
      pendingSelectedVersionRef.current = null;
      setSelectedVersionId(pending.commitId);
    } else {
      setSelectedVersionId(null);
    }
    void loadVariantDetail(selectedVariant);
  }, [selectedVariant?.id, offlineDemo, capabilities.apiVersion]);

  const getEffectiveVariantKind = useCallback(
    (v: VariantSummary) =>
      (assetKinds[v.assetId ?? v.id] ?? assetKinds[v.id] ?? v.assetKind ?? 'model').toLowerCase(),
    [assetKinds],
  );

  const motionModels = useMemo(
    () =>
      allVariants
        .filter((v) =>
          (v.fileCounts.pmx > 0 || v.pmxStats != null) &&
          matchesLibraryScope(getEffectiveVariantKind(v), 'models'),
        )
        .sort((a, b) => compareCovers(a, b, coverChoices)),
    [allVariants, getEffectiveVariantKind, coverChoices],
  );

  const scopeCounts = useMemo(() => {
    let models = 0;
    let scenes = 0;
    const refIds = new Set<string>(
      referencesLoaded ? references.map((r) => r.assetId) : referenceAssetIds,
    );
    for (const v of allVariants) {
      const k = getEffectiveVariantKind(v);
      if (matchesLibraryScope(k, 'scenes')) scenes += 1;
      if (matchesLibraryScope(k, 'models')) models += 1;
      if (matchesLibraryScope(k, 'references')) refIds.add(v.assetId ?? v.id);
    }
    return { models, scenes, references: refIds.size, all: allVariants.length };
  }, [allVariants, references, referenceAssetIds, referencesLoaded, getEffectiveVariantKind]);

  const scopedCharacters = useMemo(() => {
    if (libraryScope === 'all') return groupCharacters(library.characters);
    return groupCharacters(library.characters
      .map((ch) => ({
        ...ch,
        skins: ch.skins
          .map((sk) => ({
            ...sk,
            variants: sk.variants.filter((v) =>
              matchesLibraryScope(getEffectiveVariantKind(v), libraryScope),
            ),
          }))
          .filter((sk) => sk.variants.length > 0),
      }))
      .filter((ch) => ch.skins.length > 0));
  }, [library.characters, libraryScope, getEffectiveVariantKind]);

  const handleLibraryScopeChange = useCallback(
    (nextScope: LibraryScopeKey) => {
      if (nextScope === 'references') {
        setInspectorExpanded(false);
        setActiveView('references');
        return;
      }
      setLibraryScope(nextScope);
      setNavSelection({ type: 'all' });
      setInspectorOpen(false);
      setInspectorExpanded(false);
    },
    [],
  );

  // Filtered & sorted variants for Center Grid
  const { visibleVariants, breadcrumb } = useMemo(() => {
    let pool: VariantSummary[] = [];
    let crumbs: string[] = [
      libraryScope === 'scenes'
        ? '全部场景'
        : libraryScope === 'all'
          ? '全部资产'
          : '全部模型',
    ];

    if (navSelection.type === 'all') {
      pool = allVariants.filter((v) =>
        matchesLibraryScope(getEffectiveVariantKind(v), libraryScope),
      );
    } else if (navSelection.type === 'character') {
      const ch =
        scopedCharacters.find((c) => c.id === navSelection.characterId) ??
        library.characters.find((c) => c.id === navSelection.characterId);
      if (ch) {
        crumbs = [ch.name];
        pool = ch.skins.flatMap((s) => s.variants);
      }
    } else if (navSelection.type === 'skin') {
      const ch =
        scopedCharacters.find((c) => c.id === navSelection.characterId) ??
        library.characters.find((c) => c.id === navSelection.characterId);
      const sk = ch?.skins.find((s) => s.id === navSelection.skinId);
      if (ch && sk) {
        crumbs = [ch.name, sk.name];
        pool = sk.variants;
      }
    } else if (navSelection.type === 'category') {
      const targetCat = categories.find((c) => c.id === navSelection.categoryId);
      crumbs = ['自定义分组', targetCat?.name ?? navSelection.categoryId];
      // Include descendant custom categories
      const allowedIds = new Set<string>([navSelection.categoryId]);
      let changed = true;
      while (changed) {
        changed = false;
        for (const c of categories) {
          if (c.parentId && allowedIds.has(c.parentId) && !allowedIds.has(c.id)) {
            allowedIds.add(c.id);
            changed = true;
          }
        }
      }
      pool = allVariants.filter((v) => {
        const ids =
          assetCategories[v.assetId ?? v.id] ??
          assetCategories[v.id] ??
          v.categoryIds ??
          [];
        return ids.some((id) => allowedIds.has(id));
      });
    } else if (navSelection.type === 'assetKind') {
      crumbs = ['资产类型', assetKindLabel(navSelection.assetKind)];
      pool = allVariants.filter((v) => {
        const kind =
          assetKinds[v.assetId ?? v.id] ?? assetKinds[v.id] ?? v.assetKind ?? 'model';
        return kind === navSelection.assetKind;
      });
    }

    // Apply quick filter
    pool = pool.filter((v) => {
      if (quickFilter === 'missingCover') return coverPaths(v, coverChoices[v.id]).length === 0;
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
      if (sortKey === 'gallery') return compareCovers(a, b, coverChoices);
      if (sortKey === 'name') return a.name.localeCompare(b.name, 'zh-CN');
      if (sortKey === 'versionCount') return b.versionCount - a.versionCount;
      return new Date(b.updatedAt).getTime() - new Date(a.updatedAt).getTime();
    });

    return { visibleVariants: sorted, breadcrumb: crumbs };
  }, [
    allVariants,
    library.characters,
    scopedCharacters,
    libraryScope,
    getEffectiveVariantKind,
    categories,
    assetCategories,
    assetKinds,
    navSelection,
    quickFilter,
    coverChoices,
    searchQuery,
    sortKey,
  ]);

  useEffect(() => {
    if (activeView !== 'library') return;
    if (!visibleVariants.some(v => v.id === selectedVariantId)) {
      setSelectedVariantId(visibleVariants[0]?.id ?? null);
      setInspectorOpen(false);
      setInspectorExpanded(false);
    }
  }, [activeView, visibleVariants, selectedVariantId]);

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
      await reloadLibrarySlice();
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

  const stopNasPushPolling = useCallback(() => {
    if (nasPushPollTimerRef.current != null) {
      window.clearInterval(nasPushPollTimerRef.current);
      nasPushPollTimerRef.current = null;
    }
  }, []);

  useEffect(() => () => stopNasPushPolling(), [stopNasPushPolling]);

  const handleUploadVariantThumbnail = useCallback(
    async (variantId: string, file: File, slot: 0 | 1) => {
      setUploadingThumbSlot(slot);
      try {
        if (offlineDemo) {
          const objectUrl = URL.createObjectURL(file);
          setLibrary((prev) => ({
            ...prev,
            characters: prev.characters.map((ch) => ({
              ...ch,
              skins: ch.skins.map((sk) => ({
                ...sk,
                variants: sk.variants.map((v) => {
                  if (v.id !== variantId) return v;
                  const next0 = slot === 0 ? objectUrl : v.thumbnailPath;
                  const next1 = slot === 1 ? objectUrl : v.secondaryThumbnailPath ?? null;
                  const nextList = [next0, next1].filter((s): s is string => Boolean(s));
                  return {
                    ...v,
                    thumbnailPath: next0,
                    secondaryThumbnailPath: next1,
                    previewImages: nextList,
                  };
                }),
              })),
            })),
          }));
          pushToast('success', `离线演示：已更新预览图 ${slot + 1}`);
          return;
        }
        await vaultApi.uploadVariantThumbnail(variantId, file, slot);
        await reloadLibrarySlice();
        if (selectedVariant && selectedVariant.id === variantId) {
          await loadVariantDetail(selectedVariant);
        }
        pushToast('success', `预览图 ${slot + 1} 上传成功`);
      } catch (err) {
        pushToast(
          'error',
          `上传预览图 ${slot + 1} 失败`,
          err instanceof Error ? err.message : String(err),
        );
      } finally {
        setUploadingThumbSlot(null);
      }
    },
    [offlineDemo, reloadLibrarySlice, loadVariantDetail, selectedVariant, pushToast],
  );

  const handleDeleteVariantThumbnail = useCallback(
    async (variantId: string, slot: 0 | 1) => {
      setUploadingThumbSlot(slot);
      try {
        if (offlineDemo) {
          setLibrary((prev) => ({
            ...prev,
            characters: prev.characters.map((ch) => ({
              ...ch,
              skins: ch.skins.map((sk) => ({
                ...sk,
                variants: sk.variants.map((v) => {
                  if (v.id !== variantId) return v;
                  const next0 = slot === 0 ? null : v.thumbnailPath;
                  const next1 = slot === 1 ? null : v.secondaryThumbnailPath ?? null;
                  return {
                    ...v,
                    thumbnailPath: next0,
                    secondaryThumbnailPath: next1,
                    previewImages: [next0, next1].filter((s): s is string => Boolean(s)),
                  };
                }),
              })),
            })),
          }));
          pushToast('info', `已移除预览图 ${slot + 1}`);
          return;
        }
        await vaultApi.deleteVariantThumbnail(variantId, slot);
        await reloadLibrarySlice();
        pushToast('info', `已清除预览图 ${slot + 1}`);
      } catch (err) {
        pushToast(
          'error',
          `清除预览图 ${slot + 1} 失败`,
          err instanceof Error ? err.message : String(err),
        );
      } finally {
        setUploadingThumbSlot(null);
      }
    },
    [offlineDemo, reloadLibrarySlice, pushToast],
  );

  const handleCancelNasPush = useCallback(
    async (jobId: string) => {
      stopNasPushPolling();
      setPushingToNas(false);
      if (offlineDemo) {
        setNasPushProgress(null);
        pushToast('info', '已取消 NAS 推送任务');
        return;
      }
      try {
        await vaultApi.cancelJob(jobId);
        setNasPushProgress(null);
        pushToast('info', '已取消 NAS 推送任务');
      } catch (err) {
        pushToast(
          'error',
          '取消推送失败',
          err instanceof Error ? err.message : String(err),
        );
      }
    },
    [offlineDemo, stopNasPushPolling, pushToast],
  );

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
      stopNasPushPolling();
      setPushingToNas(true);
      setNasPushProgress({
        jobId: '',
        versionLabel: version.versionLabel,
        status: 'running',
        progressPct: 3,
        stage: 'prepare',
        message: '正在检测 NAS 缺块清单...',
        uploadedItems: 0,
        totalItems: 0,
        skippedItems: 0,
        uploadedBytes: 0,
        totalUploadBytes: 0,
        savedBytes: 0,
        speedBytesPerSec: 0,
      });

      try {
        let jobId = '';
        let fallbackToSync = false;
        try {
          const started = await vaultApi.startPushVersionToNas(
            version.id,
            settings.remoteVaultUrl,
            settings.remoteApiToken,
          );
          jobId = started.jobId;
        } catch (startErr) {
          if (
            startErr instanceof ApiHttpError &&
            (startErr.status === 404 || startErr.status === 405 || startErr.status === 501)
          ) {
            fallbackToSync = true;
          } else {
            throw startErr;
          }
        }

        if (fallbackToSync || !jobId) {
          const res = await vaultApi.pushVersionToNas(
            version.id,
            settings.remoteVaultUrl,
            settings.remoteApiToken,
          );
          setNasPushProgress(null);
          setPushingToNas(false);
          pushToast(
            'success',
            `已推送 ${version.versionLabel} 至 NAS`,
            `上传 ${res.uploadedBlobs} 个新块 (${formatBytes(res.uploadedBytes)})，跳过 ${res.skippedBlobs} 个未改动块，节省传输 ${formatBytes(res.savedBytes)}`,
          );
          return;
        }

        setNasPushProgress((prev) => (prev ? { ...prev, jobId } : prev));

        const pollOnce = async () => {
          try {
            const job = await vaultApi.getJob(jobId);
            const r = (job.result ?? {}) as Record<string, unknown>;
            const telemetry: NasPushTelemetry = {
              jobId: job.id,
              versionLabel: version.versionLabel,
              status: job.status,
              progressPct: job.progress,
              stage: job.stage || String(r.phase ?? 'uploading'),
              phase: r.phase ? String(r.phase) : undefined,
              message: job.message,
              uploadedItems: Number(r.uploadedItems ?? 0),
              totalItems: Number(r.totalItems ?? 0),
              skippedItems: Number(r.skippedItems ?? 0),
              uploadedBytes: Number(r.uploadedBytes ?? 0),
              totalUploadBytes: Number(r.totalUploadBytes ?? 0),
              savedBytes: Number(r.savedBytes ?? 0),
              speedBytesPerSec: Number(r.speedBytesPerSec ?? 0),
              currentItem: r.currentItem ? String(r.currentItem) : null,
              errorDetail: job.errorDetail ?? null,
            };
            setNasPushProgress(telemetry);

            if (job.status === 'succeeded') {
              stopNasPushPolling();
              setPushingToNas(false);
              const finalRes = (r.result && typeof r.result === 'object'
                ? r.result
                : r) as Record<string, unknown>;
              const upItems = Number(finalRes.uploadedBlobs ?? finalRes.uploadedItems ?? telemetry.uploadedItems);
              const skipItems = Number(finalRes.skippedBlobs ?? finalRes.skippedItems ?? telemetry.skippedItems);
              const upBytes = Number(finalRes.uploadedBytes ?? telemetry.uploadedBytes);
              const savedB = Number(finalRes.savedBytes ?? telemetry.savedBytes);
              pushToast(
                'success',
                `已推送 ${version.versionLabel} 至 NAS`,
                `上传 ${upItems} 块 (${formatBytes(upBytes)})，跳过 ${skipItems} 块，节省 ${formatBytes(savedB)}`,
              );
              window.setTimeout(() => {
                setNasPushProgress((cur) => (cur?.jobId === jobId ? null : cur));
              }, 1600);
            } else if (job.status === 'failed') {
              stopNasPushPolling();
              setPushingToNas(false);
              pushToast(
                'error',
                `推送 ${version.versionLabel} 至 NAS 失败`,
                job.errorDetail || job.message || '远端推送异常',
              );
              setNasPushProgress(null);
            } else if (job.status === 'cancelled') {
              stopNasPushPolling();
              setPushingToNas(false);
              setNasPushProgress(null);
              pushToast('info', `已取消推送 ${version.versionLabel}`);
            }
          } catch (pollErr) {
            stopNasPushPolling();
            setPushingToNas(false);
            setNasPushProgress(null);
            pushToast(
              'error',
              `读取 NAS 推送进度失败`,
              pollErr instanceof Error ? pollErr.message : String(pollErr),
            );
          }
        };

        void pollOnce();
        nasPushPollTimerRef.current = window.setInterval(() => {
          void pollOnce();
        }, 350);
      } catch (err) {
        stopNasPushPolling();
        setPushingToNas(false);
        setNasPushProgress(null);
        pushToast(
          'error',
          `推送 ${version.versionLabel} 至 NAS 失败`,
          err instanceof Error ? err.message : String(err),
        );
      }
    },
    [
      offlineDemo,
      stopNasPushPolling,
      pushToast,
      settings.remoteApiToken,
      settings.remoteVaultUrl,
    ],
  );

  const handleTestNasConnection = async (
    remoteUrl: string,
    apiToken?: string,
    cfAccessClientId?: string,
    cfAccessClientSecret?: string,
  ) => {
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
      const res = await vaultApi.testNasConnection(
        trimmed,
        apiToken,
        cfAccessClientId,
        cfAccessClientSecret,
      );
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
            autoPropagateDependents: req.autoPropagateDependents,
            autoIndexParts: req.autoIndexParts,
            markShadowSynced: req.markShadowSynced,
            syncedSourceCommitId: req.syncedSourceCommitId,
            generateGlbPreview: req.generateGlbPreview,
          })
        : await vaultApi.createVersion(selectedVariant.id, req);

      setSnapshotOpen(false);
      setSnapshotInitMarkShadowSynced(false);
      setSnapshotDefaultBranch(undefined);
      setHeadConflict(null);
      await reloadLibrarySlice();
      await loadVariantDetail(selectedVariant);
      setSelectedVersionId(created.id);
      const prop = v2Enabled ? ((created as CreateCommitV2Result).propagationSummary ?? null) : null;
      const propNote =
        prop && prop.totalDependents > 0
          ? ` · 派生同步：成功 ${prop.syncedCount}，冲突 ${prop.conflictCount}，待桌面重建 ${prop.needsDesktopCount}`
          : '';
      pushToast(
        'success',
        `快照 ${created.versionLabel} 创建成功`,
        `${created.fileCount} 个文件已通过 BLAKE3 去重归档${propNote}`,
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

  const handleDeleteVersions = useCallback(
    async (
      assetId: string,
      req: DeleteVersionsRequest,
    ): Promise<DeleteVersionsReport | null> => {
      if (offlineDemo) {
        return {
          assetId,
          dryRun: req.dryRun ?? true,
          requestedCount: req.versionIds.length,
          deletable: [],
          protected: [],
          deletedVersionIds: [],
          reparentedCommits: [],
          estimatedReclaimableBytes: 0,
          reclaimableBlobs: 0,
          reclaimableChunks: 0,
          sharedProtectedFiles: 0,
          sharedProtectedChunks: 0,
          removedBlobs: 0,
          removedChunks: 0,
          reclaimedBytes: 0,
          remainingVersions: 0,
        };
      }
      return vaultApi.deleteVersions(assetId, req);
    },
    [offlineDemo],
  );

  const handleOpenDownloadModal = async (
    commit: GraphCommitNode, mediaGraph?: AssetGraphResponse, category?: MediaDownloadCategory,
  ) => {
    const request = ++downloadRequest.current;
    setDownloadGraph(mediaGraph ?? null);
    setDownloadCategory(category);
    setManifestFiles([]);
    setDownloadModalCommit(commit);
    if (offlineDemo && selectedVariant) {
      const m = await vaultApi.demo.manifest(selectedVariant.id, commit.id);
      setManifestFiles(m.files);
      return;
    }
    setManifestLoading(true);
    try {
      const m = await vaultApi.getCommitManifest(commit.id);
      if (request === downloadRequest.current) setManifestFiles(m.files);
    } catch (err) {
      if (request !== downloadRequest.current) return;
      setManifestFiles([]);
      const syncHint = formatCommitSyncError(err);
      pushToast(
        'error',
        syncHint ? '提交尚未就绪' : '加载版本文件清单失败',
        syncHint ?? (err instanceof Error ? err.message : String(err)),
      );
    } finally {
      if (request === downloadRequest.current) setManifestLoading(false);
    }
  };

  const handleRequestDownloadPlan = useCallback(
    async (req: DownloadPlanRequest) => {
      if (offlineDemo && selectedVariant) {
        return vaultApi.demo.downloadPlan(selectedVariant.id, req);
      }
      try {
        return await vaultApi.createDownloadPlan(req);
      } catch (err) {
        const syncHint = formatCommitSyncError(err);
        if (syncHint) {
          pushToast('error', '无法生成下载计划', syncHint);
          throw new Error(syncHint);
        }
        throw err;
      }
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
      try {
        const res = await vaultApi.executeDownload(planId);
        pushToast('success', '历史版本包已准备就绪', res.fileName);
        return res;
      } catch (err) {
        const syncHint = formatCommitSyncError(err);
        if (syncHint) {
          pushToast('error', '无法执行下载', syncHint);
          throw new Error(syncHint);
        }
        throw err;
      }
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
      await reloadLibrarySlice();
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
          setCompareResult(await vaultApi.demo.compare(a, b));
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
      await reloadLibrarySlice();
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
      await reloadLibrarySlice();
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
      await reloadLibrarySlice();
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
      setTextures(await vaultApi.demo.textures());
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
        pushToast('info', '当前为 NAS 远端/网页模式', '请切回本地库后启动外部 3D 软件');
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
    const ok = await copyTextToClipboard(path);
    pushToast('info', ok ? '已复制目录路径' : '工作目录路径', path);
  };

  const handleCopiedAiRef = useCallback(
    (refText: string, label: string) => {
      pushToast('success', `已复制${label}`, refText);
    },
    [pushToast],
  );

  const handleOpenSettings = useCallback(async () => {
    setVerifyResult(null);
    setNasTestResult(null);
    setSettingsLoadError(null);
    setSettingsOpen(true);
    if (isDesktopTauri && getActiveDataSource() === 'local') {
      setSettingsLoading(true);
      try {
        const [localSettings, freshHealth] = await Promise.all([
          vaultApi.getLocalSettingsDirect().catch(() => null),
          vaultApi.getHealth().catch(() => null),
        ]);
        if (localSettings) {
          setSettings(localSettings);
          setSettingsLoaded(true);
        } else if (!offlineDemo) {
          const freshSettings = await vaultApi.getSettings();
          setSettings(freshSettings);
          setSettingsLoaded(true);
        }
        if (freshHealth) {
          setServerHealth(freshHealth);
          setCanLaunchDesktop(freshHealth.canLaunchDesktop);
        }
      } catch (err) {
        if (err instanceof ApiUnavailableError) {
          setOfflineDemo(true);
        }
        setSettingsLoadError(err instanceof Error ? err.message : String(err));
      } finally {
        setSettingsLoading(false);
      }
      return;
    }
    if (offlineDemo) return;
    setSettingsLoading(true);
    try {
      const [freshSettings, freshHealth] = await Promise.all([
        vaultApi.getSettings(),
        vaultApi.getHealth().catch(() => null),
      ]);
      setSettings(freshSettings);
      setSettingsLoaded(true);
      if (freshHealth) {
        setServerHealth(freshHealth);
        setCanLaunchDesktop(
          isDesktopTauri && getActiveDataSource() === 'nas'
            ? false
            : freshHealth.canLaunchDesktop,
        );
      }
    } catch (err) {
      if (err instanceof ApiUnavailableError) {
        setOfflineDemo(true);
      }
      setSettingsLoadError(err instanceof Error ? err.message : String(err));
    } finally {
      setSettingsLoading(false);
    }
  }, [offlineDemo, isDesktopTauri]);

  const handleSaveSettings = async (next: AppSettings) => {
    const isLocalDesktop = isDesktopTauri && getActiveDataSource() === 'local';
    if (!isLocalDesktop && (offlineDemo || !settingsLoaded)) {
      pushToast('error', '当前处于离线或未加载配置状态', '为防止覆盖真实配置，请先重新连接服务端');
      return;
    }
    setSettingsSaving(true);
    try {
      const rawSaved =
        isLocalDesktop && (offlineDemo || !settingsLoaded)
          ? await vaultApi.updateLocalSettingsDirect({
              workspaceRoot: next.workspaceRoot,
              vaultRoot: next.vaultRoot,
              blenderPath: next.blenderPath,
              pmxEditorPath: next.pmxEditorPath,
              mdPath: next.mdPath,
              pythonPath: next.pythonPath,
              autoSafetyBackup: next.autoSafetyBackup,
              autoGenerateThumbnails: next.autoGenerateThumbnails,
              remoteVaultUrl: next.remoteVaultUrl,
              remoteApiToken: next.remoteApiToken,
              autoPushToNas: next.autoPushToNas,
              extra: next.extra,
            })
          : await vaultApi.updateSettings(next);
      const saved = rawSaved ?? next;
      setSettings(saved);
      setSettingsLoaded(true);
      if (isDesktopTauri && getActiveDataSource() === 'local') {
        const url = (saved.remoteVaultUrl ?? '').trim();
        const token = (saved.remoteApiToken ?? '').trim();
        const cfAccessClientId = (saved.extra?.cfAccessClientId ?? '').trim();
        const cfAccessClientSecret = (saved.extra?.cfAccessClientSecret ?? '').trim();
        setLocalRemoteConfig({ url, token, cfAccessClientId, cfAccessClientSecret });
        setRemoteSourceConfig(url, token, cfAccessClientId, cfAccessClientSecret);
      }
      setSettingsOpen(false);
      if (saved.vaultRoot !== settings.vaultRoot || saved.workspaceRoot !== settings.workspaceRoot) {
        await loadLibraryAndSettings(true);
      }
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
        setWorkspaceStatus(await vaultApi.demo.workspaceStatus());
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
      setStorageStats(await vaultApi.demo.storageStats());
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

  const handleRunVaultGc = useCallback(
    async (dryRun: boolean): Promise<GcV2Report | null> => {
      if (offlineDemo) return null;
      const report = await vaultApi.runVaultGc(dryRun);
      if (!dryRun) {
        await loadStorageStats();
        await loadLibraryAndSettings(true);
        pushToast(
          'success',
          '仓库空间回收完成',
          `释放 ${formatBytes(report.reclaimedBytes)}（清理 ${report.removedBlobs} 对象 / ${report.removedChunks} 分块 / ${report.removedVersions} 提交）`,
        );
      }
      return report;
    },
    [offlineDemo, loadStorageStats, loadLibraryAndSettings, pushToast],
  );

  const handleConfirmDeleteModel = useCallback(
    async (variantId: string): Promise<DeleteVariantResponse> => {
      const currentScope = resolveDeleteScope();
      if (
        deleteModelTarget &&
        (getActiveDataSource() !== deleteModelTarget.sourceMode ||
          currentScope.isRemoteNas !== deleteModelTarget.isRemoteNas)
      ) {
        throw new Error('数据源已切换，请重新确认后再删除');
      }

      const existingVariant =
        deleteModelTarget?.variant.id === variantId
          ? deleteModelTarget.variant
          : (allVariants.find((v) => v.id === variantId) ?? null);
      const targetName = existingVariant?.name ?? variantId;
      const targetAssetId = existingVariant?.assetId;
      const targetGraphAssetId =
        assetGraph &&
        (assetGraph.asset.legacyVariantId === variantId ||
          assetGraph.asset.id === (targetAssetId ?? variantId))
          ? assetGraph.asset.id
          : undefined;
      const targetCharacterName = existingVariant?.characterName;
      const fallbackRemovedVersions = Math.max(
        0,
        existingVariant?.versionCount ?? 0,
        variantDetail?.variant.id === variantId ? variantDetail.versions.length : 0,
        targetGraphAssetId ? (assetGraph?.commits.length ?? 0) : 0,
      );
      const wasPinned =
        pinnedAssetIds.has(variantId) ||
        (targetAssetId ? pinnedAssetIds.has(targetAssetId) : false) ||
        (targetGraphAssetId ? pinnedAssetIds.has(targetGraphAssetId) : false) ||
        (targetCharacterName ? pinnedCharacters.has(targetCharacterName) : false);

      const pruneDeletedVariantFromLibrary = (prev: LibraryTreeResponse) => {
        let removedVersions = 0;
        let foundVariant = false;
        const characters = prev.characters
          .map((ch) => ({
            ...ch,
            skins: ch.skins
              .map((sk) => {
                const kept = sk.variants.filter((v) => {
                  if (v.id === variantId) {
                    foundVariant = true;
                    removedVersions += v.versionCount ?? 0;
                    return false;
                  }
                  return true;
                });
                return { ...sk, variants: kept };
              })
              .filter((sk) => sk.variants.length > 0),
          }))
          .filter((ch) => ch.skins.length > 0);
        const totalVariants = characters.reduce(
          (acc, ch) => acc + ch.skins.reduce((sAcc, sk) => sAcc + sk.variants.length, 0),
          0,
        );
        const versionDelta = foundVariant ? removedVersions : fallbackRemovedVersions;
        const next: LibraryTreeResponse = {
          ...prev,
          characters,
          stats: {
            ...prev.stats,
            totalCharacters: characters.length,
            totalVariants,
            totalVersions: Math.max(0, prev.stats.totalVersions - versionDelta),
          },
        };
        const currentNav = navSelectionRef.current;
        const charStillExists =
          currentNav.type === 'character' || currentNav.type === 'skin'
            ? characters.some((ch) => ch.id === currentNav.characterId)
            : true;
        const skinStillExists =
          currentNav.type === 'skin'
            ? characters.some(
                (ch) =>
                  ch.id === currentNav.characterId &&
                  ch.skins.some((sk) => sk.id === currentNav.skinId),
              )
            : true;
        return {
          next,
          shouldResetNav:
            (currentNav.type === 'character' && !charStillExists) ||
            (currentNav.type === 'skin' && !skinStillExists),
        };
      };

      const applyPostDeleteCleanup = () => {
        const deletedAssetIds = new Set(
          [variantId, targetAssetId, targetGraphAssetId].filter((id): id is string => Boolean(id)),
        );
        const wasSelected = selectedVariantIdRef.current === variantId;

        // 1. Optimistically prune deleted variant from library & reset empty navSelection
        //    BEFORE clearing selectedVariantId so auto-selection never re-selects the deleted ID.
        const prunedSnapshot = pruneDeletedVariantFromLibrary(libraryRef.current);
        libraryRef.current = prunedSnapshot.next;
        setLibrary((prev) => pruneDeletedVariantFromLibrary(prev).next);
        if (prunedSnapshot.shouldResetNav) {
          const resetNav: NavSelection = { type: 'all' };
          navSelectionRef.current = resetNav;
          setNavSelection(resetNav);
        }

        // 2. Close delete modal and clear/cancel inspector & detail fetch
        setDeleteModelTarget(null);
        if (wasSelected) {
          detailRequest.current += 1;
          selectedVariantIdRef.current = null;
          setSelectedVariantId(null);
          setVariantDetail(null);
          setAssetGraph(null);
          setSelectedVersionId(null);
          setCompareSelection([]);
          setDetailLoading(false);
          setInspectorOpen(false);
          setInspectorExpanded(false);
        }

        // 3. Abort/close variant-scoped modals & preview/compare states
        const previewTargetsDeleted =
          wasSelected ||
          Boolean(
            preview3dCommitId &&
              (variantDetail?.versions.some((v) => v.id === preview3dCommitId) ||
                assetGraph?.commits.some((c) => c.id === preview3dCommitId)),
          );
        if (previewTargetsDeleted) {
          previewRequest.current?.abort();
          setPreview3dOpen(false);
          setPreview3dLoading(false);
          setPreview3dSourcesLoading(false);
          setPreview3dData(null);
          setPreview3dSources(null);
          setPreview3dActiveTab(undefined);
          setPreview3dActiveShadowId(null);
          setPreview3dCommitId(null);
          setPreview3dError(null);
        }
        if (wasSelected) {
          setCompareOpen(false);
          setCompareResult(null);
          setCompareError(null);
          setRestoreTarget(null);
          setBranchModalCommit(null);
          downloadRequest.current += 1;
          setDownloadModalCommit(null);
          setMergeOpen(false);
          setSnapshotOpen(false);
          setSnapshotInitMarkShadowSynced(false);
          setSnapshotDefaultBranch(undefined);
          setHeadConflict(null);
          setTexturesOpen(false);
          setTextures([]);
          setExportOpen(false);
          setExportResult(null);
          setBranchSyncModal({ open: false, tab: 'sync', composition: null });
        }
        setPruneHistoryTarget((prev) =>
          prev && deletedAssetIds.has(prev.assetId) ? null : prev,
        );

        // 4. Prune orphaned coverChoices from state and localStorage
        setCoverChoices((prev) => {
          if (!(variantId in prev)) return prev;
          const next = { ...prev };
          delete next[variantId];
          try {
            localStorage.setItem(coverKey, JSON.stringify(next));
          } catch {
            // ignore storage errors
          }
          return next;
        });

        // 5. Invalidate parts / savedAssemblies caches so ghost items never linger
        partsLoadedRef.current = false;
        savedAssembliesLoadedRef.current = false;
        setParts([]);
        setSavedAssemblies([]);
        if (activeViewRef.current === 'parts') {
          void loadPartsRef.current?.();
        } else if (activeViewRef.current === 'outfit') {
          void loadPartsRef.current?.();
          void loadSavedAssembliesRef.current?.();
        }
      };

      if (offlineDemo) {
        applyPostDeleteCleanup();
        pushToast(
          'success',
          `已删除模型「${targetName}」`,
          '离线演示模式：已释放 0 B（回收 0 对象 / 0 分块）',
        );
        return {
          deleted: true,
          variantId,
          reclaimedBytes: 0,
          removedBlobs: 0,
          removedChunks: 0,
        };
      }

      const reqSource = deleteModelTarget?.sourceMode ?? getActiveDataSource();
      let res: DeleteVariantResponse;
      try {
        res = await vaultApi.deleteVariant(variantId, true);
      } catch (err) {
        if (err instanceof AuthRequiredError) {
          const capturedSeq = libraryReqSeqRef.current;
          const isCfBlock = err.errorCode === 'CF_ACCESS_REQUIRED';
          setDeleteModelTarget(null);
          setOfflineDemo(false);
          setAuthCfBlocked(isCfBlock);
          setAuthNotice(err.message || '请先登录后访问 Model Vault');
          const latest = isCfBlock
            ? null
            : await vaultApi.getAuthStatus().catch(() => null);
          if (
            capturedSeq === libraryReqSeqRef.current &&
            getActiveDataSource() === reqSource
          ) {
            setAuthStatus(
              latest ?? {
                authRequired: true,
                authenticated: false,
                authMethod: 'none',
                needsSetup: err.needsSetup,
                setupRequiresApiToken: false,
                username: null,
                hasPasswordAccount: !err.needsSetup,
                hasApiToken: false,
                hasEnvApiToken: false,
                hasDbApiToken: false,
                dbApiTokenPrefix: null,
                activeSessions: 0,
                mode: 'unknown',
              },
            );
          }
          return {
            deleted: false,
            variantId,
            reclaimedBytes: 0,
            removedBlobs: 0,
            removedChunks: 0,
          };
        }
        throw err;
      }

      applyPostDeleteCleanup();
      pushToast(
        'success',
        `已删除模型「${targetName}」`,
        `已释放 ${formatBytes(res.reclaimedBytes)}（回收 ${res.removedBlobs} 对象 / ${res.removedChunks} 分块）`,
      );
      await loadLibraryAndSettings(true);
      await loadStorageStats();
      if (wasPinned && canPinLocalCache) {
        await collabApi
          .getMirrorConfig()
          .then((cfg) => applyMirrorPinsFromConfig(cfg))
          .catch(() => undefined);
      }
      return res;
    },
    [
      resolveDeleteScope,
      deleteModelTarget,
      allVariants,
      assetGraph,
      variantDetail,
      preview3dCommitId,
      pinnedAssetIds,
      pinnedCharacters,
      offlineDemo,
      pushToast,
      loadLibraryAndSettings,
      loadStorageStats,
      canPinLocalCache,
      applyMirrorPinsFromConfig,
    ],
  );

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
        await reloadLibrarySlice();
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
    [offlineDemo, workspaceStatus?.workspace.id, loadWorkspaceStatus, reloadLibrarySlice, pushToast],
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
      const m = await vaultApi.demo.manifest(selectedVariant.id, selectedCommit.id);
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

  // ---------- Custom Library Groups & Asset Types Handlers (#108/#109) ----------

  const reloadCategories = useCallback(async () => {
    if (offlineDemo) return;
    try {
      const [catRes, assetsV2] = await Promise.all([
        vaultApi.listCategories(),
        vaultApi.listAssetsV2().catch(() => []),
      ]);
      setCategories(catRes.categories);
      const mergedCats: Record<string, string[]> = { ...catRes.assetCategories };
      const mergedKinds: Record<string, string> = { ...(catRes.assetKinds ?? {}) };
      for (const a of assetsV2) {
        if (a.kind) {
          mergedKinds[a.id] = a.kind;
          if (a.legacyVariantId) mergedKinds[a.legacyVariantId] = a.kind;
        }
        if (a.categoryIds && a.categoryIds.length > 0) {
          mergedCats[a.id] = a.categoryIds;
          if (a.legacyVariantId) mergedCats[a.legacyVariantId] = a.categoryIds;
        } else if (a.legacyVariantId && mergedCats[a.id]) {
          mergedCats[a.legacyVariantId] = mergedCats[a.id];
        }
      }
      setAssetCategories(mergedCats);
      setAssetKinds(mergedKinds);
    } catch {
      // Keep current state if category reload fails transiently
    }
  }, [offlineDemo]);

  const handleCreateCategory = useCallback(
    async (req: CreateCategoryRequest) => {
      if (offlineDemo) {
        const created: CategoryRecord = {
          id: `cat-demo-${Date.now()}`,
          parentId: req.parentId ?? null,
          name: req.name.trim(),
          kind: req.kind ?? 'custom',
          color: req.color ?? '#38bdf8',
          icon: req.icon ?? 'folder',
          sortOrder: categories.length,
          assetCount: 0,
        };
        setCategories((prev) => [...prev, created]);
        pushToast('success', `已创建分组「${created.name}」`);
        return created;
      }
      try {
        const created = await vaultApi.createCategory(req);
        await reloadCategories();
        pushToast('success', `已创建分组「${created.name}」`);
        return created;
      } catch (err) {
        pushToast(
          'error',
          '创建自定义分组失败',
          err instanceof Error ? err.message : String(err),
        );
        return null;
      }
    },
    [offlineDemo, categories.length, reloadCategories, pushToast],
  );

  const handleUpdateCategory = useCallback(
    async (categoryId: string, req: UpdateCategoryRequest) => {
      if (offlineDemo) {
        setCategories((prev) =>
          prev.map((c) =>
            c.id === categoryId
              ? {
                  ...c,
                  name: req.name ?? c.name,
                  color: req.color ?? c.color,
                  parentId: req.parentId !== undefined ? req.parentId : c.parentId,
                }
              : c,
          ),
        );
        pushToast('success', '已更新自定义分组');
        return;
      }
      try {
        await vaultApi.updateCategory(categoryId, req);
        await reloadCategories();
        pushToast('success', '已更新自定义分组');
      } catch (err) {
        pushToast(
          'error',
          '更新分组失败',
          err instanceof Error ? err.message : String(err),
        );
      }
    },
    [offlineDemo, reloadCategories, pushToast],
  );

  const handleDeleteCategory = useCallback(
    async (categoryId: string) => {
      if (offlineDemo) {
        setCategories((prev) =>
          prev
            .filter((c) => c.id !== categoryId)
            .map((c) => (c.parentId === categoryId ? { ...c, parentId: null } : c)),
        );
        setAssetCategories((prev) => {
          const next: Record<string, string[]> = {};
          for (const [k, ids] of Object.entries(prev)) {
            next[k] = ids.filter((id) => id !== categoryId);
          }
          return next;
        });
        pushToast('info', '已删除自定义分组', '模型资产与历史版本均已完整保留');
        return;
      }
      try {
        await vaultApi.deleteCategory(categoryId);
        await reloadCategories();
        pushToast('info', '已删除自定义分组', '仅移除分组标签，所有模型与版本均未删除');
      } catch (err) {
        pushToast(
          'error',
          '删除分组失败',
          err instanceof Error ? err.message : String(err),
        );
      }
    },
    [offlineDemo, reloadCategories, pushToast],
  );

  const handleSaveAssetCategories = useCallback(
    async (categoryIds: string[], assetKind?: string) => {
      if (!selectedVariant) return;
      const targetId = activeAssetId || selectedVariant.id;
      if (offlineDemo) {
        setAssetCategories((prev) => ({
          ...prev,
          [targetId]: categoryIds,
          [selectedVariant.id]: categoryIds,
        }));
        if (assetKind) {
          setAssetKinds((prev) => ({
            ...prev,
            [targetId]: assetKind,
            [selectedVariant.id]: assetKind,
          }));
        }
        pushToast(
          'success',
          '已更新资产分组与类型',
          `${selectedVariant.name} · ${assetKindLabel(assetKind)} (${categoryIds.length} 个分组)`,
        );
        return;
      }
      try {
        await vaultApi.setAssetCategories(targetId, { categoryIds, assetKind });
        await reloadCategories();
        pushToast(
          'success',
          '已更新资产分组与类型',
          `${selectedVariant.name} · ${assetKindLabel(assetKind)} (${categoryIds.length} 个分组)`,
        );
      } catch (err) {
        pushToast(
          'error',
          '保存分组与类型失败',
          err instanceof Error ? err.message : String(err),
        );
      }
    },
    [offlineDemo, selectedVariant, activeAssetId, reloadCategories, pushToast],
  );

  // ---------- Wave 3: M4 Parts Wardrobe Handlers ----------

  const loadParts = useCallback(async () => {
    if (offlineDemo) {
      setParts(await vaultApi.demo.parts());
      partsLoadedRef.current = true;
      return;
    }
    setPartsLoading(true);
    try {
      const list = await vaultApi.searchParts({ includeExcluded: true });
      setParts(list);
      partsLoadedRef.current = true;
    } catch (err) {
      pushToast(
        'error',
        '加载部件衣柜失败',
        err instanceof Error ? err.message : String(err),
      );
    } finally {
      setPartsLoading(false);
    }
  }, [offlineDemo, pushToast]);
  loadPartsRef.current = loadParts;

  const handleIndexCurrentCommitParts = useCallback(async () => {
    if (!selectedCommit) return;
    if (offlineDemo) {
      setParts(await vaultApi.demo.parts());
      partsLoadedRef.current = true;
      pushToast('success', `离线演示：已索引 ${selectedCommit.versionLabel} 的部件清单`);
      return;
    }
    setPartsIndexing(true);
    try {
      const res = await vaultApi.indexParts({
        commitId: selectedCommit.id,
        includeBlend: true,
      });
      await loadParts();
      pushToast(
        'success',
        `部件索引完成（${res.indexedCount} 项）`,
        `保留人工纠偏 ${res.preservedBindings} 项，待复核 ${res.needsRebindCount} 项`,
      );
    } catch (err) {
      pushToast(
        'error',
        '索引部件失败',
        err instanceof Error ? err.message : String(err),
      );
    } finally {
      setPartsIndexing(false);
    }
  }, [offlineDemo, selectedCommit, loadParts, pushToast]);

  const handleIndexSpecificCommitParts = useCallback(
    async (commitId: string, label?: string) => {
      if (!commitId) return;
      if (offlineDemo) {
        setParts(await vaultApi.demo.parts());
        partsLoadedRef.current = true;
        pushToast('success', `离线演示：已索引 ${label || commitId} 的部件清单`);
        return;
      }
      setPartsIndexing(true);
      try {
        const res = await vaultApi.indexParts({
          commitId,
          includeBlend: true,
        });
        await loadParts();
        pushToast(
          'success',
          `部件索引完成（${res.indexedCount} 项）`,
          `${label ? `${label} · ` : ''}保留纠偏 ${res.preservedBindings} 项，待复核 ${res.needsRebindCount} 项`,
        );
      } catch (err) {
        pushToast(
          'error',
          '索引部件失败',
          err instanceof Error ? err.message : String(err),
        );
      } finally {
        setPartsIndexing(false);
      }
    },
    [offlineDemo, loadParts, pushToast],
  );

  // ---------- Composable Derivative Branches & Auto-Propagation ----------

  const loadSavedAssemblies = useCallback(async () => {
    if (offlineDemo) {
      setSavedAssemblies(await vaultApi.demo.savedAssemblies());
      savedAssembliesLoadedRef.current = true;
      return;
    }
    setSavedAssembliesLoading(true);
    try {
      const list = await vaultApi.listSavedAssemblies();
      setSavedAssemblies(list);
      savedAssembliesLoadedRef.current = true;
    } catch (err) {
      pushToast(
        'error',
        '加载已保存搭配失败',
        err instanceof Error ? err.message : String(err),
      );
    } finally {
      setSavedAssembliesLoading(false);
    }
  }, [offlineDemo, pushToast]);
  loadSavedAssembliesRef.current = loadSavedAssemblies;

  const handleUpsertBranchComposition = useCallback(
    async (targetAssetId: string, req: UpsertBranchCompositionInput) => {
      if (offlineDemo) {
        pushToast('success', `离线演示：已配置派生分支 ${req.branchName}`);
        return undefined;
      }
      try {
        const saved = await vaultApi.upsertBranchComposition(targetAssetId, req);
        if (selectedVariant && (selectedVariant.assetId || selectedVariant.id) === targetAssetId) {
          await loadVariantDetail(selectedVariant);
        }
        await reloadLibrarySlice();
        pushToast('success', `已保存派生分支 ${saved.branchName}`, `跟踪上游 ${saved.baseBranchName}`);
        return saved;
      } catch (err) {
        pushToast(
          'error',
          `保存派生分支 ${req.branchName} 失败`,
          err instanceof Error ? err.message : String(err),
        );
        throw err;
      }
    },
    [offlineDemo, selectedVariant, loadVariantDetail, reloadLibrarySlice, pushToast],
  );

  const handleDeleteBranchComposition = useCallback(
    async (compositionId: string) => {
      if (!selectedVariant) return;
      if (offlineDemo) {
        pushToast('info', '离线演示：已解除分支派生绑定');
        return;
      }
      try {
        await vaultApi.deleteBranchComposition(activeAssetId || selectedVariant.id, compositionId);
        await loadVariantDetail(selectedVariant);
        pushToast('info', '已解除分支派生绑定', '分支指针与历史提交已完整保留');
      } catch (err) {
        pushToast(
          'error',
          '解除分支派生绑定失败',
          err instanceof Error ? err.message : String(err),
        );
        throw err;
      }
    },
    [offlineDemo, selectedVariant, activeAssetId, loadVariantDetail, pushToast],
  );

  const handlePreviewBranchSync = useCallback(
    async (compositionId: string, req: BranchSyncPreviewRequest = {}) => {
      if (offlineDemo) {
        pushToast('info', '离线演示模式', '演示模式下无法连接后端计算真实同步差异');
        return {
          compositionId,
          assetId: activeAssetId || selectedVariant?.id || 'demo',
          branchName: 'demo',
          baseAssetId: activeAssetId || selectedVariant?.id || 'demo',
          baseBranchName: 'main',
          effectiveComposeMode: req.overrideComposeMode ?? 'auto',
          canSync: false,
          requiresDesktopRebuild: false,
          fileChanges: [],
          conflicts: [],
          slotUpdates: [],
          warnings: ['离线演示模式：跳过真实后端同步预览'],
        };
      }
      return await vaultApi.previewBranchSync(compositionId, req);
    },
    [offlineDemo, activeAssetId, selectedVariant?.id, pushToast],
  );

  const handleExecuteBranchSync = useCallback(
    async (compositionId: string, req: BranchSyncExecuteRequest) => {
      if (offlineDemo) {
        pushToast('info', '离线演示：已模拟执行分支同步', '演示模式不会写入真实仓库');
        return {
          compositionId,
          branchName: 'demo',
          status: 'demo',
          warnings: ['离线演示模式：未写入真实仓库'],
          message: '离线演示模式：未修改仓库数据',
        };
      }
      try {
        const res = await vaultApi.executeBranchSync(compositionId, req);
        if (selectedVariant) {
          await loadVariantDetail(selectedVariant);
        }
        await reloadLibrarySlice();
        pushToast(
          res.status === 'conflict' ? 'info' : 'success',
          `分支 ${res.branchName} 同步：${res.status}`,
          res.message || (res.commit?.versionLabel ? `已生成 ${res.commit.versionLabel}` : undefined),
        );
        return res;
      } catch (err) {
        pushToast(
          'error',
          '执行分支同步失败',
          err instanceof Error ? err.message : String(err),
        );
        throw err;
      }
    },
    [offlineDemo, selectedVariant, loadVariantDetail, reloadLibrarySlice, pushToast],
  );

  const handlePropagateBranchSync = useCallback(
    async (baseBranchName: string) => {
      if (!selectedVariant) return;
      if (offlineDemo) {
        pushToast('info', '离线演示：已跳过真实批量同步', '连接本地或 NAS 后端后可执行下游同步');
        return;
      }
      setPropagatingSync(true);
      try {
        const res = await vaultApi.propagateBranchSync(activeAssetId || selectedVariant.id, {
          baseBranchName,
        });
        await loadVariantDetail(selectedVariant);
        await reloadLibrarySlice();
        pushToast(
          res.conflictCount > 0 || res.errorCount > 0 ? 'info' : 'success',
          `批量同步完成（${res.syncedCount}/${res.totalDependents}）`,
          `跳过 ${res.skippedCount} · 冲突 ${res.conflictCount} · 待桌面重建 ${res.needsDesktopCount}`,
        );
      } catch (err) {
        pushToast(
          'error',
          '批量同步派生分支失败',
          err instanceof Error ? err.message : String(err),
        );
      } finally {
        setPropagatingSync(false);
      }
    },
    [offlineDemo, selectedVariant, activeAssetId, loadVariantDetail, reloadLibrarySlice, pushToast],
  );

  const handleMarkShadowSynced = useCallback(
    async (comp: BranchCompositionSummary) => {
      if (!selectedVariant) return;
      if (offlineDemo) {
        pushToast('success', `离线演示：已登记 ${comp.branchName} 对齐源版本`);
        return;
      }
      try {
        const updated = await vaultApi.markShadowSynced(comp.id);
        await loadVariantDetail(selectedVariant);
        await reloadLibrarySlice();
        pushToast(
          'success',
          `已对齐 PMX 影子 ${updated.branchName}`,
          updated.lastSyncedBaseLabel ? `当前对齐源版本：${updated.lastSyncedBaseLabel}` : undefined,
        );
      } catch (err) {
        pushToast(
          'error',
          '登记影子对齐失败',
          err instanceof Error ? err.message : String(err),
        );
      }
    },
    [offlineDemo, selectedVariant, loadVariantDetail, reloadLibrarySlice, pushToast],
  );

  const handleOpenSnapshotForShadow = useCallback((comp: BranchCompositionSummary) => {
    setHeadConflict(null);
    setSnapshotDefaultBranch(comp.branchName);
    setSnapshotInitMarkShadowSynced(true);
    setSnapshotOpen(true);
  }, []);

  const handleJumpToShadowAsset = useCallback(
    (shadow: DependentBranchSummary) => {
      const target = allVariants.find(
        (v) => v.assetId === shadow.assetId || v.id === shadow.assetId,
      );
      if (target) {
        setSelectedVariantId(target.id);
        if (shadow.branchHeadCommitId) {
          setSelectedVersionId(shadow.branchHeadCommitId);
        }
        setInspectorOpen(true);
      } else {
        pushToast('info', `未在当前列表找到影子资产 ${shadow.assetName || shadow.assetId}`);
      }
    },
    [allVariants, pushToast],
  );

  const handleJumpToProjectVariant = useCallback(
    (variantId: string, commitId?: string | null) => {
      const target = allVariants.find(
        (v) => v.id === variantId || v.assetId === variantId,
      );
      if (!target) {
        pushToast('info', `未在当前资产库找到对应模型 ${variantId}`);
        return;
      }
      setNavSelection({ type: 'all' });
      setLibraryScope('all');
      setSearchQuery('');
      setQuickFilter('all');
      setActiveView('library');
      if (commitId) {
        pendingSelectedVersionRef.current = { variantId: target.id, commitId };
        setSelectedVersionId(commitId);
      } else {
        pendingSelectedVersionRef.current = null;
      }
      setSelectedVariantId(target.id);
      setInspectorOpen(true);
    },
    [allVariants, pushToast],
  );

  const handleCreateDerivedBranchFromPart = useCallback(
    (part: PartItem) => {
      if (!selectedCommit) {
        pushToast('info', '请先在资产库选择一个基线角色版本');
        return;
      }
      setBranchModalInitMode('composed');
      setBranchModalPreselectedPart(part);
      setBranchModalCommit(selectedCommit);
      if (!partsLoadedRef.current) void loadParts();
    },
    [selectedCommit, loadParts, pushToast],
  );

  const handleSaveOutfitAsDerivedBranch = useCallback(
    async (targetAssetId: string, branchName: string, slotsToBind: AssemblySlotInput[]) => {
      let req: UpsertBranchCompositionInput;
      try {
        req = buildOutfitDerivedBranchInput(targetAssetId, branchName, slotsToBind);
      } catch (err) {
        pushToast(
          'error',
          '保存为派生分支失败',
          err instanceof Error ? err.message : String(err),
        );
        throw err;
      }
      await handleUpsertBranchComposition(targetAssetId, req);
    },
    [handleUpsertBranchComposition, pushToast],
  );

  const handleUpdatePartBinding = useCallback(
    async (partId: string, req: UpdatePartBindingRequest) => {
      if (offlineDemo) {
        setParts((prev) =>
          prev.map((p) =>
            p.id === partId
              ? {
                  ...p,
                  displayName: req.displayName ?? p.displayName,
                  slot: req.slot ?? p.slot,
                  groupKey: req.groupKey !== undefined ? req.groupKey : p.groupKey,
                  excluded: req.excluded !== undefined ? req.excluded : p.excluded,
                  reviewState: req.reviewState ?? (req.excluded ? 'excluded' : 'confirmed'),
                  needsReview: false,
                }
              : p,
          ),
        );
        pushToast('success', '已保存部件人工归类与纠偏');
        return;
      }
      try {
        const updated = await vaultApi.updatePartBinding(partId, req);
        setParts((prev) => prev.map((p) => (p.id === partId ? updated : p)));
        pushToast('success', '已保存部件人工绑定设置');
      } catch (err) {
        pushToast(
          'error',
          '更新部件绑定失败',
          err instanceof Error ? err.message : String(err),
        );
      }
    },
    [offlineDemo, pushToast],
  );

  const handleExtractPart = useCallback(
    async (part: PartItem) => {
      if (offlineDemo) {
        setParts((prev) =>
          prev.map((p) =>
            p.id === part.id
              ? { ...p, level: 'L2', partAssetId: `part-demo-${p.id}`, partCommitId: `pc-${Date.now()}` }
              : p,
          ),
        );
        pushToast('success', `离线演示：已提取独立 L2 部件「${part.displayName || part.name}」`);
        return;
      }
      try {
        const res = await vaultApi.extractPart(part.id, {
          partName: part.displayName || part.name,
        });
        await loadParts();
        pushToast(
          'success',
          `已提取独立 ${res.level} 部件「${res.partName}」`,
          `${res.fileCount} 个关联文件 (${formatBytes(res.totalBytes)})`,
        );
      } catch (err) {
        pushToast(
          'error',
          '提取 L2 部件失败',
          err instanceof Error ? err.message : String(err),
        );
      }
    },
    [offlineDemo, loadParts, pushToast],
  );

  const handleSaveRemoteDirect = useCallback(
    async (remote: {
      remoteVaultUrl: string;
      remoteApiToken: string;
      cfAccessClientId: string;
      cfAccessClientSecret: string;
      vaultRoot?: string;
      workspaceRoot?: string;
    }) => {
      try {
        const saved = await vaultApi.updateLocalSettingsDirect({
          remoteVaultUrl: remote.remoteVaultUrl,
          remoteApiToken: remote.remoteApiToken,
          ...(remote.vaultRoot?.trim() ? { vaultRoot: remote.vaultRoot.trim() } : {}),
          ...(remote.workspaceRoot?.trim() ? { workspaceRoot: remote.workspaceRoot.trim() } : {}),
          extra: {
            cfAccessClientId: remote.cfAccessClientId,
            cfAccessClientSecret: remote.cfAccessClientSecret,
          },
        });
        const url = remote.remoteVaultUrl.trim();
        const token = remote.remoteApiToken.trim();
        const cfId = remote.cfAccessClientId.trim();
        const cfSecret = remote.cfAccessClientSecret.trim();
        setLocalRemoteConfig({ url, token, cfAccessClientId: cfId, cfAccessClientSecret: cfSecret });
        setRemoteSourceConfig(url, token, cfId, cfSecret);
        if (saved) {
          setSettings((prev) => ({
            ...prev,
            remoteVaultUrl: saved.remoteVaultUrl,
            remoteApiToken: saved.remoteApiToken,
            ...(remote.vaultRoot?.trim() ? { vaultRoot: saved.vaultRoot } : {}),
            ...(remote.workspaceRoot?.trim() ? { workspaceRoot: saved.workspaceRoot } : {}),
            extra: { ...(prev.extra ?? {}), ...(saved.extra ?? {}) },
          }));
        }
        pushToast('success', '已保存远端 NAS 连接配置到本机');
      } catch (err) {
        pushToast(
          'error',
          '保存本机连接配置失败',
          err instanceof Error ? err.message : String(err),
        );
        throw err;
      }
    },
    [pushToast],
  );

  const handleSaveRemoteAndReconnect = useCallback(
    async (remote: {
      remoteVaultUrl: string;
      remoteApiToken: string;
      cfAccessClientId: string;
      cfAccessClientSecret: string;
      vaultRoot?: string;
      workspaceRoot?: string;
    }) => {
      await handleSaveRemoteDirect(remote);
      const url = remote.remoteVaultUrl.trim();
      if (url) {
        setDeleteModelTarget(null);
        setActiveDataSource('nas');
        setDataSource('nas');
        void vaultApi
          .updateLocalSettingsDirect({ extra: { preferredDataSource: 'nas' } })
          .catch(() => undefined);
      }
      setOfflineDemo(false);
      setSettingsLoadError(null);
      setSettingsOpen(false);
      await loadLibraryAndSettings(false);
    },
    [handleSaveRemoteDirect, loadLibraryAndSettings],
  );

  const handleApplyRecommendedUploadMode = useCallback(
    async (mode: 'direct' | 'placeholder_first') => {
      try {
        await collabApi.saveMirrorConfig({ uploadMode: mode });
        pushToast(
          'success',
          '已应用推荐同步模式',
          mode === 'direct' ? '当前设为直传模式 (direct)' : '当前设为先占位快照 + 后台增量同步',
        );
      } catch {
        pushToast(
          'info',
          '已更新本地推荐偏好',
          '保存设置后生效；也可在「技能与协作 → 多地镜像与定时同步」中保存',
        );
      }
    },
    [pushToast],
  );

  const handleChangeDataSource = useCallback(
    async (nextMode: DataSourceMode) => {
      if (!isDesktopTauri || nextMode === dataSource) return;
      if (nextMode === 'nas' && !localRemoteConfig.url.trim()) {
        pushToast(
          'info',
          '尚未配置 NAS 远端地址',
          '请在「仓库与软件设置 → NAS 远程历史仓库」填入 NAS 服务地址并保存后再一键切换',
        );
        void handleOpenSettings();
        return;
      }
      setRemoteSourceConfig(
        localRemoteConfig.url,
        localRemoteConfig.token,
        localRemoteConfig.cfAccessClientId,
        localRemoteConfig.cfAccessClientSecret,
      );
      libraryReqSeqRef.current += 1;
      lastLibraryLoadedAtRef.current = 0;
      lastReturnRefreshAttemptRef.current = 0;
      seenSucceededLibraryTasksRef.current = null;
      setActiveDataSource(nextMode);
      setDataSource(nextMode);
      setDeleteModelTarget(null);
      void vaultApi
        .updateLocalSettingsDirect({ extra: { preferredDataSource: nextMode } })
        .catch(() => undefined);
      setSettingsLoaded(false);
      setSettingsLoadError(null);
      if (nextMode === 'local') {
        setAuthCfBlocked(false);
        setAuthNotice(null);
        setAuthStatus(null);
      }
      // Clear cached views so every tab reloads fresh from the selected source
      setParts([]);
      partsLoadedRef.current = false;
      setSavedAssemblies([]);
      savedAssembliesLoadedRef.current = false;
      setReferences([]);
      setReferenceAssetIds([]);
      setRefTypeLabels({});
      referencesLoadedRef.current = false;
      setReferencesLoaded(false);
      setMediaData(null);
      setMediaAssets([]);
      setSelectedMediaAssetId(null);
      lastLoadedMediaKeyRef.current = null;
      setWorkspaceStatus(null);
      setStorageStats(null);
      setVariantDetail(null);
      setAssetGraph(null);
      setSelectedVariantId(null);
      setInspectorOpen(false);
      setInspectorExpanded(false);
      setNavSelection({ type: 'all' });
      await loadLibraryAndSettings(false);
    },
    [
      isDesktopTauri,
      dataSource,
      localRemoteConfig.url,
      localRemoteConfig.token,
      localRemoteConfig.cfAccessClientId,
      localRemoteConfig.cfAccessClientSecret,
      handleOpenSettings,
      loadLibraryAndSettings,
      pushToast,
    ],
  );

  // ---------- Wave 3: M5 Motion & Audio Studio Handlers ----------

  const mediaSelectorAssets = useMemo<MediaAssetOption[]>(() => {
    const list = [...mediaAssets];
    if (selectedVariant && (list.length === 0 || selectedVariant.fileCounts.vmd > 0)) {
      const modelId = activeAssetId || selectedVariant.id;
      if (modelId && !list.some((a) => a.id === modelId)) {
        list.push({
          id: modelId,
          kind: 'model',
          name: `当前模型: ${selectedVariant.name}`,
          legacyVariantId: selectedVariant.id,
          origin: 'workspace_scan',
          status: 'active',
          workspaceId: null,
          workDir: selectedVariant.workDir,
          availability: selectedVariant.availability,
          createdAt: selectedVariant.createdAt,
          updatedAt: selectedVariant.updatedAt,
          skinName: selectedVariant.skinName,
          characterName: selectedVariant.characterName,
          vmdCount: selectedVariant.fileCounts.vmd,
        });
      }
    }
    return list;
  }, [mediaAssets, selectedVariant, activeAssetId]);

  const loadMediaTracks = useCallback(
    async (overrideAssetId?: string, refreshAssetList = false) => {
      mediaRequest.current?.abort();
      const request = new AbortController();
      mediaRequest.current = request;
      if (offlineDemo) {
        setMediaData(await vaultApi.demo.mediaTracks());
        return;
      }
      let currentMediaAssets = mediaAssets;
      if (refreshAssetList || currentMediaAssets.length === 0) {
        const fetchedAssets = await vaultApi.listAssetsV2().catch(() => []);
        if (request.signal.aborted) return;
        const standalone = buildMediaAssetOptions(fetchedAssets, allVariants);
        if (standalone.length > 0 || refreshAssetList) {
          currentMediaAssets = standalone;
          setMediaAssets(standalone);
        }
      }

      const targetId =
        overrideAssetId ??
        selectedMediaAssetId ??
        currentMediaAssets[0]?.id ??
        (selectedVariant && selectedVariant.fileCounts.vmd > 0
          ? activeAssetId || selectedVariant.id
          : undefined);

      if (!targetId) {
        setMediaLoading(false);
        setMediaData(null);
        return;
      }
      lastLoadedMediaKeyRef.current = targetId;
      if (targetId !== selectedMediaAssetId) {
        setSelectedMediaAssetId(targetId);
      }

      setMediaLoading(true);
      setMediaData(null);
      try {
        const desktop = isDesktopTauri && dataSource === 'local';
        const res = desktop || capabilities.clientPreviewOnly
          ? await vaultApi.getMediaTracks(targetId)
          : await legacyTrackIndex(targetId, request.signal);
        if (request.signal.aborted) return;
        if (!desktop) res.pairings = localPairings(res.tracks);
        setMediaData(res);
      } catch (err) {
        if (request.signal.aborted) return;
        pushToast(
          'error',
          '加载动作与音频轨道失败',
          err instanceof Error ? err.message : String(err),
        );
      } finally {
        if (!request.signal.aborted) setMediaLoading(false);
      }
    },
    [
      offlineDemo,
      mediaAssets,
      isDesktopTauri,
      dataSource,
      capabilities.clientPreviewOnly,
      allVariants,
      selectedMediaAssetId,
      activeAssetId,
      selectedVariant,
      pushToast,
    ],
  );

  const handleSelectMediaAsset = useCallback(
    (assetId: string) => {
      lastLoadedMediaKeyRef.current = assetId;
      setSelectedMediaAssetId(assetId);
      void loadMediaTracks(assetId);
    },
    [loadMediaTracks],
  );

  const handleSaveMediaTracks = useCallback(
    async (req: SaveMediaTracksRequest) => {
      if (offlineDemo) {
        setMediaData((prev) => (prev ? { ...prev, tracks: req.tracks } : prev));
        pushToast('success', '离线演示：已保存多轨微秒偏移新版本（复用音频内容块）');
        return;
      }
      const targetId =
        selectedMediaAssetId || mediaData?.assetId || activeAssetId || selectedVariant?.id;
      if (!targetId) return;
      try {
        const res = await vaultApi.saveMediaTracks(targetId, req);
        await loadMediaTracks(targetId);
        pushToast(
          'success',
          `已保存多轨新版本 ${res.versionLabel}`,
          `${res.trackCount} 条轨道${res.reusedAudioBlob ? ' · 复用音频 BLAKE3 块 (0 字节重复)' : ''}`,
        );
      } catch (err) {
        pushToast(
          'error',
          '保存动作音频轨道失败',
          err instanceof Error ? err.message : String(err),
        );
      }
    },
    [
      offlineDemo,
      selectedMediaAssetId,
      mediaData?.assetId,
      activeAssetId,
      selectedVariant?.id,
      loadMediaTracks,
      pushToast,
    ],
  );

  const handleDownloadMediaCategory = async (category: MediaDownloadCategory) => {
    if (offlineDemo && selectedCommit) {
      await handleOpenDownloadModal(selectedCommit);
      return;
    }
    if (!mediaData) return;
    const request = ++downloadRequest.current;
    const current = mediaRequest.current;
    try {
      const graph = await vaultApi.getAssetGraph(mediaData.assetId);
      if (request !== downloadRequest.current || current !== mediaRequest.current) return;
      const commit = graph.commits.find(c => c.id === mediaData.commitId);
      if (!commit) throw new Error('该动作版本已不可用，请刷新列表');
      await handleOpenDownloadModal(commit, graph, category);
    } catch (err) {
      pushToast('error', '无法读取动作包', err instanceof Error ? err.message : String(err));
    }
  };

  // ---------- Wave 3: M6 Interactive 3D Preview Handlers ----------

  const loadPmxForPreview = useCallback(
    async (commitId: string, fileId?: string, versionLabel?: string, signal?: AbortSignal) => {
      setPreview3dLoading(true);
      setPreview3dError(null);
      try {
        const res = await vaultApi.getPreview3d(commitId, { fileId, signal });
        if (signal?.aborted) return;
        if (versionLabel) res.primary.versionLabel = versionLabel;
        setPreview3dData(res);
      } catch (err) {
        if (signal?.aborted) return;
        setPreview3dData(null);
        setPreview3dError(
          formatCommitSyncError(err) ?? (err instanceof Error ? err.message : String(err)),
        );
      } finally {
        if (!signal?.aborted) setPreview3dLoading(false);
      }
    },
    [],
  );

  const handleOpenPreview3d = useCallback(
    async (commit: GraphCommitNode) => {
      if (commit.syncState === 'placeholder' || commit.syncState === 'uploading') {
        pushToast(
          'info',
          '该提交仍在上传占位中',
          `已上传 ${commit.uploadedFiles ?? 0}/${commit.totalFiles ?? commit.fileCount} 文件${commit.originNodeName ? `（来源：${commit.originNodeName}）` : ''}，请等待完成后再预览。`,
        );
        return;
      }
      setPreview3dOpen(true);
      setPreview3dError(null);
      setPreview3dData(null);
      setPreview3dSources(null);
      setPreview3dActiveTab(undefined);
      setPreview3dActiveShadowId(null);
      setPreview3dCommitId(commit.id);
      setPreview3dSubtitle(`${selectedVariant?.name ?? ''} · ${commit.versionLabel}`);
      if (offlineDemo) {
        setPreview3dData(await vaultApi.demo.preview3d(commit.id));
        return;
      }
      previewRequest.current?.abort();
      const request = new AbortController();
      previewRequest.current = request;

      setPreview3dSourcesLoading(true);
      let sources: CommitPreviewSourcesResponse | null = null;
      try {
        sources = await vaultApi.getCommitPreviewSources(commit.id);
      } catch (err) {
        const syncHint = formatCommitSyncError(err);
        if (syncHint) {
          if (!request.signal.aborted) {
            setPreview3dSourcesLoading(false);
            setPreview3dError(syncHint);
          }
          return;
        }
        sources = null;
      } finally {
        if (!request.signal.aborted) setPreview3dSourcesLoading(false);
      }
      if (request.signal.aborted) return;

      if (!sources) {
        await loadPmxForPreview(commit.id, undefined, commit.versionLabel, request.signal);
        return;
      }

      setPreview3dSources(sources);
      const primaryBlend =
        sources.blendFiles.find((b) => b.isPrimary) ?? sources.blendFiles[0] ?? null;
      const hasPmx = sources.pmxFiles.length > 0;
      const hasGlb = Boolean(primaryBlend?.glbPreview);
      const pmxShadow = sources.linkedShadows.find((s) => s.hasPmx) ?? null;

      if (hasPmx) {
        setPreview3dActiveTab('current_pmx');
        const primaryPmx =
          sources.pmxFiles.find((p) => p.isPrimary) ?? sources.pmxFiles[0];
        await loadPmxForPreview(commit.id, primaryPmx?.fileId, commit.versionLabel, request.signal);
      } else if (hasGlb || primaryBlend) {
        setPreview3dActiveTab('blend_glb');
      } else if (pmxShadow && pmxShadow.shadowCommitId) {
        setPreview3dActiveTab('linked_shadow');
        setPreview3dActiveShadowId(pmxShadow.compositionId);
        await loadPmxForPreview(
          pmxShadow.shadowCommitId,
          pmxShadow.primaryPmxFileId ?? undefined,
          pmxShadow.shadowVersionLabel ?? undefined,
          request.signal,
        );
      } else {
        await loadPmxForPreview(commit.id, undefined, commit.versionLabel, request.signal);
      }
    },
    [offlineDemo, selectedVariant?.name, loadPmxForPreview, pushToast],
  );

  const [hydratingCommitId, setHydratingCommitId] = useState<string | null>(null);
  const handleHydrateCommit = useCallback(
    async (commitId: string) => {
      setHydratingCommitId(commitId);
      try {
        const res = await collabApi.hydrateCommit(commitId);
        pushToast(
          'success',
          '已拉取提交本体',
          `已同步 ${res.hydratedFiles} 个文件（${formatBytes(res.downloadedBytes)}）`,
        );
        if (selectedVariant) {
          await loadVariantDetail(selectedVariant);
        }
      } catch (err) {
        pushToast(
          'error',
          '按需拉取本体失败',
          formatCommitSyncError(err) ?? (err instanceof Error ? err.message : String(err)),
        );
      } finally {
        setHydratingCommitId(null);
      }
    },
    [pushToast, selectedVariant, loadVariantDetail],
  );

  const handleSelectPreviewSourceTab = useCallback(
    async (tab: PreviewSourceTab, shadow?: PreviewLinkedShadowItem) => {
      setPreview3dActiveTab(tab);
      setPreview3dError(null);
      if (tab === 'blend_glb') {
        previewRequest.current?.abort();
        setPreview3dLoading(false);
        return;
      }
      if (!preview3dSources) return;
      previewRequest.current?.abort();
      const request = new AbortController();
      previewRequest.current = request;

      if (tab === 'current_pmx') {
        setPreview3dActiveShadowId(null);
        const primaryPmx =
          preview3dSources.pmxFiles.find((p) => p.isPrimary) ?? preview3dSources.pmxFiles[0];
        await loadPmxForPreview(
          preview3dSources.commitId,
          primaryPmx?.fileId,
          preview3dSources.versionLabel,
          request.signal,
        );
      } else if (tab === 'linked_shadow') {
        const target =
          shadow ??
          preview3dSources.linkedShadows.find((s) => s.hasPmx) ??
          preview3dSources.linkedShadows[0];
        if (!target || !target.shadowCommitId) {
          setPreview3dData(null);
          setPreview3dError('该关联 PMX 影子分支尚无可预览的 PMX 提交');
          return;
        }
        setPreview3dActiveShadowId(target.compositionId);
        await loadPmxForPreview(
          target.shadowCommitId,
          target.primaryPmxFileId ?? undefined,
          target.shadowVersionLabel ?? undefined,
          request.signal,
        );
      }
    },
    [preview3dSources, loadPmxForPreview],
  );

  const handleGeneratePreviewGlb = useCallback(
    async (commitId: string, fileId?: string) => {
      setPreview3dGeneratingGlb(true);
      setPreview3dError(null);
      try {
        const gen = await vaultApi.generateCommitPreviewGlb(commitId, { fileId });
        const refreshed = await vaultApi.getCommitPreviewSources(commitId);
        setPreview3dSources(refreshed);
        setPreview3dActiveTab('blend_glb');
        pushToast(
          'success',
          gen.cached ? '已命中缓存 GLB 预览' : '已生成 .blend 3D 预览 (GLB)',
          `${gen.fileName} · 推送 NAS 时将自动同步`,
        );
      } catch (err) {
        const msg = err instanceof Error ? err.message : String(err);
        setPreview3dError(msg);
        pushToast('error', '生成 GLB 3D 预览失败', msg);
      } finally {
        setPreview3dGeneratingGlb(false);
      }
    },
    [pushToast],
  );

  const handlePreviewShadow = useCallback(
    async (shadow: DependentBranchSummary) => {
      if (!shadow.branchHeadCommitId) return;
      setPreview3dOpen(true);
      setPreview3dError(null);
      setPreview3dData(null);
      setPreview3dSources(null);
      setPreview3dActiveTab('current_pmx');
      setPreview3dCommitId(shadow.branchHeadCommitId);
      setPreview3dSubtitle(
        `${shadow.assetName || shadow.branchName} · ${shadow.branchHeadLabel || shadow.branchName}`,
      );
      previewRequest.current?.abort();
      const request = new AbortController();
      previewRequest.current = request;
      await loadPmxForPreview(
        shadow.branchHeadCommitId,
        undefined,
        shadow.branchHeadLabel ?? undefined,
        request.signal,
      );
    },
    [loadPmxForPreview],
  );

  const handleOpenPreview3dCompare = useCallback(
    async (fromId: string, toId: string) => {
      setCompareOpen(false);
      setPreview3dOpen(true);
      setPreview3dError(null);
      setPreview3dSources(null);
      setPreview3dActiveTab(undefined);
      setPreview3dActiveShadowId(null);
      setPreview3dCommitId(toId);
      const fromVer = variantDetail?.versions.find((v) => v.id === fromId);
      const toVer = variantDetail?.versions.find((v) => v.id === toId);
      setPreview3dSubtitle(
        `${selectedVariant?.name ?? ''} · ${toVer?.versionLabel ?? 'B'} 对比 ${fromVer?.versionLabel ?? 'A'}`,
      );
      if (offlineDemo) {
        setPreview3dData(await vaultApi.demo.preview3d(toId, fromId));
        return;
      }
      previewRequest.current?.abort();
      const request = new AbortController();
      previewRequest.current = request;
      setPreview3dLoading(true);
      try {
        const res = await vaultApi.getPreview3d(toId, { compareCommitId: fromId, signal: request.signal });
        if (request.signal.aborted) return;
        res.primary.versionLabel = toVer?.versionLabel;
        if (res.compare) res.compare.versionLabel = fromVer?.versionLabel;
        setPreview3dData(res);
      } catch (err) {
        if (request.signal.aborted) return;
        setPreview3dData(null);
        setPreview3dError(err instanceof Error ? err.message : String(err));
      } finally {
        if (!request.signal.aborted) setPreview3dLoading(false);
      }
    },
    [offlineDemo, selectedVariant?.name, variantDetail?.versions],
  );

  // ---------- Wave 3: M7-M9 Outfit Combiner, L3 Assembly & Jobs ----------

  const stopJobPolling = useCallback(() => {
    if (jobPollTimerRef.current != null) {
      window.clearInterval(jobPollTimerRef.current);
      jobPollTimerRef.current = null;
    }
  }, []);

  useEffect(() => () => stopJobPolling(), [stopJobPolling]);

  const handleResolveAssembly = useCallback(
    async (req: ResolveAssemblyRequest) => {
      if (offlineDemo) {
        setOutfitResolved(await vaultApi.demo.resolveAssembly(req));
        return;
      }
      setOutfitResolving(true);
      try {
        const res = await vaultApi.resolveAssembly(req);
        setOutfitResolved(res);
      } catch (err) {
        pushToast(
          'error',
          '兼容性校验失败',
          err instanceof Error ? err.message : String(err),
        );
      } finally {
        setOutfitResolving(false);
      }
    },
    [offlineDemo, pushToast],
  );

  const handleSendPartToOutfit = useCallback(
    (part: PartItem) => {
      const slotItem: AssemblySlotInput = {
        slot: part.slot,
        assetId: part.partAssetId || part.assetId,
        commitId: part.partCommitId || part.commitId,
        occurrenceId: part.occurrenceId ?? (part.partAssetId ? null : part.id),
        partAssetId: part.partAssetId ?? null,
        assetName: part.displayName || part.name,
        versionLabel: part.versionLabel,
        characterName: part.characterName,
        level: part.level,
      };
      const nextSlots =
        part.slot === 'accessory'
          ? [...outfitSlots, slotItem]
          : [...outfitSlots.filter((s) => s.slot !== part.slot), slotItem];
      setOutfitSlots(nextSlots);
      setActiveView('outfit');
      const allowBlend = offlineDemo || capabilities.supportsBlendAssembly !== false;
      void handleResolveAssembly({
        name: '自定义换装搭配',
        slots: nextSlots,
        requestedOutputs: allowBlend ? ['sources', 'pmx', 'blend'] : ['sources', 'pmx'],
      });
      pushToast('info', `已将「${part.displayName || part.name}」加入换装搭配`);
    },
    [outfitSlots, offlineDemo, capabilities.supportsBlendAssembly, handleResolveAssembly, pushToast],
  );

  const handleSaveAssembly = useCallback(
    async (req: SaveAssemblyRequest) => {
      if (offlineDemo) {
        pushToast(
          'success',
          `离线演示：已保存${req.kind === 'scene' ? '演出工程' : '换装搭配'}「${req.name}」`,
          `锁定 ${req.slots.length} 个不可变槽位版本`,
        );
        return;
      }
      setOutfitSaving(true);
      try {
        const res = await vaultApi.saveAssembly(req);
        await reloadLibrarySlice();
        await loadSavedAssemblies();
        pushToast(
          'success',
          `已保存${res.kind === 'scene' ? '演出工程' : '换装搭配'} (${res.versionLabel})`,
          `已锁定 ${res.slotCount} 个槽位`,
        );
      } catch (err) {
        pushToast(
          'error',
          '保存搭配失败',
          err instanceof Error ? err.message : String(err),
        );
      } finally {
        setOutfitSaving(false);
      }
    },
    [offlineDemo, reloadLibrarySlice, loadSavedAssemblies, pushToast],
  );

  const handleBuildAssembly = useCallback(
    async (req: BuildAssemblyRequest) => {
      stopJobPolling();
      setLastBuildResult(null);
      if (offlineDemo) {
        const res = await vaultApi.demo.buildAssembly(req);
        setLastBuildResult(res);
        setActiveJob({
          id: res.jobId,
          kind: `assembly_${req.targetFormat}`,
          status: 'succeeded',
          progress: 100,
          stage: '校验完成',
          message:
            req.targetFormat === 'sources'
              ? '离线演示：L2 原件包与依赖清单已打包完成'
              : `离线演示：L3 ${req.targetFormat.toUpperCase()} 装配产物已完成独立结构校验`,
          downloadUrl: res.downloadUrl,
          createdAt: new Date().toISOString(),
          updatedAt: new Date().toISOString(),
        });
        pushToast('success', '离线演示：装配构建完成');
        return;
      }
      setOutfitBuilding(true);
      try {
        const res = await vaultApi.buildAssembly(req);
        setLastBuildResult(res);
        setActiveJob({
          id: res.jobId,
          kind: `assembly_${req.targetFormat}`,
          status: res.status,
          progress: res.status === 'succeeded' ? 100 : 15,
          stage: res.status === 'succeeded' ? '已完成' : '正在构建装配任务',
          message:
            res.status === 'succeeded'
              ? '装配构建与独立校验已完成'
              : '后台正在执行装配与校验，可随时取消...',
          downloadUrl: res.downloadUrl,
          createdAt: new Date().toISOString(),
          updatedAt: new Date().toISOString(),
        });

        if (res.jobId && (res.status === 'queued' || res.status === 'running')) {
          jobPollTimerRef.current = window.setInterval(async () => {
            try {
              const st = await vaultApi.getJob(res.jobId);
              setActiveJob(st);
              if (st.status === 'succeeded' || st.status === 'failed' || st.status === 'cancelled') {
                stopJobPolling();
                setOutfitBuilding(false);
                if (st.status === 'succeeded') {
                  pushToast('success', '装配构建任务已完成', st.message || undefined);
                } else if (st.status === 'failed') {
                  pushToast('error', '装配构建任务失败', st.errorDetail || st.message);
                }
              }
            } catch {
              stopJobPolling();
              setOutfitBuilding(false);
            }
          }, 1200);
        } else {
          setOutfitBuilding(false);
          if (res.status === 'succeeded') {
            pushToast('success', '装配构建已完成');
          }
        }
      } catch (err) {
        setOutfitBuilding(false);
        pushToast(
          'error',
          '发起装配构建失败',
          err instanceof Error ? err.message : String(err),
        );
      }
    },
    [offlineDemo, stopJobPolling, pushToast],
  );

  const handleCancelJob = useCallback(
    async (jobId: string) => {
      stopJobPolling();
      setOutfitBuilding(false);
      if (offlineDemo) {
        setActiveJob((prev) =>
          prev && prev.id === jobId
            ? { ...prev, status: 'cancelled', stage: '已取消', message: '任务已被用户取消' }
            : prev,
        );
        pushToast('info', '已取消构建任务');
        return;
      }
      try {
        const st = await vaultApi.cancelJob(jobId);
        setActiveJob(st);
        pushToast('info', '已取消装配构建任务', jobId);
      } catch (err) {
        pushToast(
          'error',
          '取消任务失败',
          err instanceof Error ? err.message : String(err),
        );
      }
    },
    [offlineDemo, stopJobPolling, pushToast],
  );

  const handleCreateAdaptation = useCallback(
    async (req: CreateAdaptationRequest) => {
      if (offlineDemo) {
        pushToast(
          'success',
          `离线演示：已派生跨角色适配资产「${req.name || req.targetCharacter}」`,
          'origin=adaptation，已关联原始服装 commit',
        );
        return;
      }
      setOutfitAdapting(true);
      try {
        const res = await vaultApi.createAdaptation(req);
        await reloadLibrarySlice();
        pushToast(
          'success',
          `已创建跨角色适配版 (${res.versionLabel})`,
          `资产 ${res.assetId} · 来源 ${res.origin}`,
        );
      } catch (err) {
        pushToast(
          'error',
          '创建跨角色适配版失败',
          err instanceof Error ? err.message : String(err),
        );
      } finally {
        setOutfitAdapting(false);
      }
    },
    [offlineDemo, reloadLibrarySlice, pushToast],
  );

  const handleLoadOutfitPreview = useCallback(async () => {
    const bodyCommitId = outfitSlots.find((s) => s.slot === 'body')?.commitId ?? selectedCommit?.id;
    if (!bodyCommitId) return;
    if (offlineDemo) {
      setOutfitPreview3d(await vaultApi.demo.preview3d(bodyCommitId));
      return;
    }
    try {
      const res = await vaultApi.getPreview3d(bodyCommitId);
      setOutfitPreview3d(res);
    } catch {
      setOutfitPreview3d(null);
    }
  }, [offlineDemo, outfitSlots, selectedCommit?.id]);

  // ---------- Reference Image / Concept & 3-View Library Handlers (#203) ----------

  const loadReferences = useCallback(
    async (silent = false) => {
      if (offlineDemo) {
        const demoRefs = await vaultApi.demo.references();
        setReferences(demoRefs.references);
        setRefTypeLabels((prev) =>
          Object.keys(prev).length > 0 ? prev : (demoRefs.refTypeLabels ?? {}),
        );
        setReferenceAssetIds(demoRefs.references.map((r) => r.assetId));
        referencesLoadedRef.current = true;
        setReferencesLoaded(true);
        return;
      }
      setReferencesLoading(true);
      try {
        const res = await vaultApi.listReferences();
        setReferences(res.references);
        setReferenceAssetIds(res.references.map((r) => r.assetId));
        setRefTypeLabels(res.refTypeLabels ?? {});
        referencesLoadedRef.current = true;
        setReferencesLoaded(true);
      } catch (err) {
        if (!silent) {
          pushToast(
            'error',
            '加载参考图库失败',
            err instanceof Error ? err.message : String(err),
          );
        }
      } finally {
        setReferencesLoading(false);
      }
    },
    [offlineDemo, pushToast],
  );

  const handleUpdateRefTypeLabels = useCallback(
    async (labels: Record<string, string>): Promise<Record<string, string> | null> => {
      if (offlineDemo) {
        setRefTypeLabels(labels);
        pushToast('success', '已更新参考图分类名称（演示模式）');
        return labels;
      }
      try {
        const res = await vaultApi.updateReferenceTypeLabels(labels);
        setRefTypeLabels(res.labels);
        pushToast('success', '已更新参考图分类名称');
        return res.labels;
      } catch (err) {
        pushToast(
          'error',
          '更新分类名称失败',
          err instanceof Error ? err.message : String(err),
        );
        return null;
      }
    },
    [offlineDemo, pushToast],
  );

  const handleCreateReference = useCallback(
    async (
      req: CreateReferenceRequest,
      files: File[],
      onProgress?: (current: number, total: number) => void,
    ): Promise<ReferenceSetDto | null> => {
      if (offlineDemo) {
        const now = new Date().toISOString();
        const images = files.map((file, idx) => {
          const url =
            typeof URL !== 'undefined' && typeof URL.createObjectURL === 'function'
              ? URL.createObjectURL(file)
              : '';
          onProgress?.(idx + 1, files.length);
          return {
            fileId: `demo-rf-${Date.now()}-${idx}`,
            relPath: file.name,
            fileName: file.name,
            blake3Hash: `demo${Date.now().toString(16)}${idx}`,
            rawSize: file.size,
            width: null,
            height: null,
            format: (file.name.split('.').pop() || 'png').toLowerCase(),
            url,
          };
        });
        const created: ReferenceSetDto = {
          assetId: `ref-demo-${Date.now()}`,
          variantId: null,
          title: req.title,
          characterName: req.characterName ?? '',
          skinName: req.skinName ?? '',
          refType: req.refType ?? 'concept',
          tags: req.tags ?? [],
          notes: req.notes ?? '',
          categoryIds: req.categoryIds ?? [],
          activeVersionId: `ver-ref-demo-${Date.now()}`,
          activeVersionLabel: 'v1.0',
          versionCount: 1,
          imageCount: images.length,
          totalBytes: images.reduce((s, i) => s + i.rawSize, 0),
          coverUrl: images[0]?.url ?? null,
          previewImages: images.slice(0, 2).map((i) => i.url),
          images,
          createdAt: now,
          updatedAt: now,
        };
        setReferences((prev) => [created, ...prev]);
        pushToast('success', `离线演示：已创建参考图集「${created.title}」`, `包含 ${images.length} 张图片`);
        return created;
      }

      try {
        let current = await vaultApi.createReference(req);
        for (let i = 0; i < files.length; i += 1) {
          const file = files[i];
          current = await vaultApi.uploadReferenceImage(current.assetId, file, file.name);
          onProgress?.(i + 1, files.length);
        }
        setReferences((prev) => [current, ...prev.filter((r) => r.assetId !== current.assetId)]);
        pushToast(
          'success',
          `已创建参考图集「${current.title}」`,
          files.length > 0 ? `成功上传 ${current.imageCount} 张参考图` : undefined,
        );
        return current;
      } catch (err) {
        pushToast(
          'error',
          '创建参考图集失败',
          err instanceof Error ? err.message : String(err),
        );
        return null;
      }
    },
    [offlineDemo, pushToast],
  );

  const handleUploadReferenceImage = useCallback(
    async (
      assetId: string,
      file: File,
      options?: UploadReferenceImageOptions,
    ): Promise<ReferenceSetDto | null> => {
      if (offlineDemo) {
        const url =
          typeof URL !== 'undefined' && typeof URL.createObjectURL === 'function'
            ? URL.createObjectURL(file)
            : '';
        let updatedSet: ReferenceSetDto | null = null;
        setReferences((prev) =>
          prev.map((r) => {
            if (r.assetId !== assetId) return r;
            const newImg = {
              fileId: `demo-rf-${Date.now()}`,
              relPath: file.name,
              fileName: file.name,
              blake3Hash: `demo${Date.now().toString(16)}`,
              rawSize: file.size,
              width: null,
              height: null,
              format: (file.name.split('.').pop() || 'png').toLowerCase(),
              url,
            };
            const nextImages = options?.replaceExisting
              ? r.images.some((im) => im.fileName.toLowerCase() === file.name.toLowerCase())
                ? r.images.map((im) =>
                    im.fileName.toLowerCase() === file.name.toLowerCase() ? newImg : im,
                  )
                : [...r.images, newImg]
              : [...r.images, newImg];
            const nextVerCount = Math.max(1, r.versionCount) + 1;
            updatedSet = {
              ...r,
              versionCount: nextVerCount,
              activeVersionLabel: options?.versionLabel || `v1.${nextVerCount - 1}`,
              imageCount: nextImages.length,
              totalBytes: nextImages.reduce((s, i) => s + i.rawSize, 0),
              coverUrl: nextImages[0]?.url ?? url,
              previewImages: nextImages.slice(0, 2).map((i) => i.url),
              images: nextImages,
              updatedAt: new Date().toISOString(),
            };
            return updatedSet;
          }),
        );
        pushToast(
          'success',
          options?.replaceExisting
            ? `离线演示：已覆盖更新参考图「${file.name}」为新版本`
            : `离线演示：已追加参考图「${file.name}」`,
        );
        return updatedSet;
      }

      try {
        const updated = await vaultApi.uploadReferenceImage(assetId, file, {
          ...options,
          fileName: options?.fileName || file.name,
        });
        setReferences((prev) =>
          prev.map((r) => (r.assetId === assetId ? updated : r)),
        );
        pushToast(
          'success',
          options?.replaceExisting
            ? `已覆盖更新「${file.name}」为 ${updated.activeVersionLabel || '新版本'}`
            : `已上传参考图「${file.name}」`,
        );
        return updated;
      } catch (err) {
        pushToast(
          'error',
          `上传参考图「${file.name}」失败`,
          err instanceof Error ? err.message : String(err),
        );
        return null;
      }
    },
    [offlineDemo, pushToast],
  );

  const handleUpdateReference = useCallback(
    async (assetId: string, req: UpdateReferenceRequest, quiet = false): Promise<ReferenceSetDto | null> => {
      try {
        if (getActiveDataSource() !== dataSource) return null;
        const original = references.find(r => r.assetId === assetId);
        if (!original) return null;
        const updated = offlineDemo
          ? { ...original, ...req, updatedAt: new Date().toISOString() }
          : await vaultApi.updateReference(assetId, req);
        if (getActiveDataSource() !== dataSource) return null;
        setReferences(prev => prev.map(r => r.assetId === assetId ? updated : r));
        if (req.categoryIds) {
          setAssetCategories(prev => ({
            ...prev,
            [assetId]: updated.categoryIds,
            ...(updated.variantId ? { [updated.variantId]: updated.categoryIds } : {}),
          }));
        }
        if (!quiet) pushToast('success', '已保存参考图集信息');
        return updated;
      } catch (err) {
        if (!quiet) pushToast(
          'error', '更新参考图集信息失败',
          err instanceof Error ? err.message : String(err),
        );
        return null;
      }
    },
    [offlineDemo, pushToast, references, dataSource],
  );

  const handleDeleteReferenceImage = useCallback(
    async (assetId: string, fileId: string): Promise<ReferenceSetDto | null> => {
      if (offlineDemo) {
        let updatedSet: ReferenceSetDto | null = null;
        setReferences((prev) =>
          prev.map((r) => {
            if (r.assetId !== assetId) return r;
            const nextImages = r.images.filter((i) => i.fileId !== fileId);
            updatedSet = {
              ...r,
              imageCount: nextImages.length,
              totalBytes: nextImages.reduce((s, i) => s + i.rawSize, 0),
              coverUrl: nextImages[0]?.url ?? null,
              previewImages: nextImages.slice(0, 2).map((i) => i.url),
              images: nextImages,
              updatedAt: new Date().toISOString(),
            };
            return updatedSet;
          }),
        );
        pushToast('info', '已从当前版本移除该参考图（历史版本已保留）');
        return updatedSet;
      }

      try {
        const updated = await vaultApi.deleteReferenceImage(assetId, fileId);
        setReferences((prev) =>
          prev.map((r) => (r.assetId === assetId ? updated : r)),
        );
        pushToast('info', '已从当前版本移除该参考图（历史版本已保留）');
        return updated;
      } catch (err) {
        pushToast(
          'error',
          '移除参考图失败',
          err instanceof Error ? err.message : String(err),
        );
        return null;
      }
    },
    [offlineDemo, pushToast],
  );

  const handleDeleteReference = useCallback(
    async (assetId: string): Promise<boolean> => {
      if (getActiveDataSource() !== dataSource) return false;
      try {
        if (!offlineDemo) await vaultApi.deleteReference(assetId);
        if (getActiveDataSource() === dataSource) {
          setReferences(prev => prev.filter(ref => ref.assetId !== assetId));
        }
        return true;
      } catch (err) {
        pushToast('error', '删除参考图集失败', err instanceof Error ? err.message : String(err));
        return false;
      }
    },
    [dataSource, offlineDemo, pushToast],
  );

  const handleListReferenceVersions = useCallback(
    async (assetId: string): Promise<ReferenceVersionListResponse | null> => {
      if (offlineDemo) {
        const found = references.find((r) => r.assetId === assetId);
        return found ? vaultApi.demo.referenceVersions(found) : null;
      }
      try {
        return await vaultApi.listReferenceVersions(assetId);
      } catch (err) {
        pushToast(
          'error',
          '加载参考图版本历史失败',
          err instanceof Error ? err.message : String(err),
        );
        return null;
      }
    },
    [offlineDemo, references, pushToast],
  );

  const handleGetReferenceVersion = useCallback(
    async (assetId: string, versionId: string): Promise<ReferenceVersionDetailDto | null> => {
      if (offlineDemo) {
        const found = references.find((r) => r.assetId === assetId);
        return found ? vaultApi.demo.referenceVersionDetail(found, versionId) : null;
      }
      try {
        return await vaultApi.getReferenceVersion(assetId, versionId);
      } catch (err) {
        pushToast(
          'error',
          '加载参考图历史版本详情失败',
          err instanceof Error ? err.message : String(err),
        );
        return null;
      }
    },
    [offlineDemo, references, pushToast],
  );

  const handleCreateReferenceVersion = useCallback(
    async (
      assetId: string,
      req: CreateReferenceVersionRequest,
    ): Promise<ReferenceSetDto | null> => {
      if (offlineDemo) {
        let updatedSet: ReferenceSetDto | null = null;
        setReferences((prev) =>
          prev.map((r) => {
            if (r.assetId !== assetId) return r;
            const nextCount = Math.max(1, r.versionCount) + 1;
            updatedSet = {
              ...r,
              versionCount: nextCount,
              activeVersionId: `ver-ref-demo-${Date.now()}`,
              activeVersionLabel: req.versionLabel || `v1.${nextCount - 1}`,
              updatedAt: new Date().toISOString(),
            };
            return updatedSet;
          }),
        );
        pushToast('success', '离线演示：已创建参考图版本快照');
        return updatedSet;
      }
      try {
        const updated = await vaultApi.createReferenceVersion(assetId, req);
        setReferences((prev) => prev.map((r) => (r.assetId === assetId ? updated : r)));
        pushToast('success', `已创建参考图快照 ${updated.activeVersionLabel || ''}`);
        return updated;
      } catch (err) {
        pushToast(
          'error',
          '创建参考图版本快照失败',
          err instanceof Error ? err.message : String(err),
        );
        return null;
      }
    },
    [offlineDemo, pushToast],
  );

  const handleUpdateReferenceVersion = useCallback(
    async (
      assetId: string,
      versionId: string,
      req: UpdateReferenceVersionRequest,
    ): Promise<ReferenceVersionDetailDto | null> => {
      if (offlineDemo) {
        const found = references.find((r) => r.assetId === assetId);
        if (!found) return null;
        const baseDetail = await vaultApi.demo.referenceVersionDetail(found, versionId);
        pushToast('success', '离线演示：已更新参考图版本信息');
        return {
          ...baseDetail,
          versionLabel: req.versionLabel ?? baseDetail.versionLabel,
          message: req.message ?? baseDetail.message,
          isRelease: req.isRelease ?? baseDetail.isRelease,
        };
      }
      try {
        const updated = await vaultApi.updateReferenceVersion(assetId, versionId, req);
        pushToast('success', `已更新版本 ${updated.versionLabel} 信息`);
        return updated;
      } catch (err) {
        pushToast(
          'error',
          '更新参考图版本失败',
          err instanceof Error ? err.message : String(err),
        );
        return null;
      }
    },
    [offlineDemo, references, pushToast],
  );

  const handleRestoreReferenceVersion = useCallback(
    async (
      assetId: string,
      versionId: string,
      req?: RestoreReferenceVersionRequest,
    ): Promise<ReferenceSetDto | null> => {
      if (offlineDemo) {
        const found = references.find((r) => r.assetId === assetId);
        if (!found) return null;
        const hist = await vaultApi.demo.referenceVersionDetail(found, versionId);
        const nextCount = Math.max(1, found.versionCount) + 1;
        const restored: ReferenceSetDto = {
          ...found,
          versionCount: nextCount,
          activeVersionId: `ver-ref-restore-${Date.now()}`,
          activeVersionLabel: req?.versionLabel || `v1.${nextCount - 1}`,
          images: hist.images,
          imageCount: hist.images.length,
          totalBytes: hist.totalBytes,
          coverUrl: hist.coverUrl,
          previewImages: hist.images.slice(0, 2).map((i) => i.url),
          updatedAt: new Date().toISOString(),
        };
        setReferences((prev) => prev.map((r) => (r.assetId === assetId ? restored : r)));
        pushToast('success', `离线演示：已恢复为新版本 ${restored.activeVersionLabel}`);
        return restored;
      }
      try {
        const restored = await vaultApi.restoreReferenceVersion(assetId, versionId, req);
        setReferences((prev) => prev.map((r) => (r.assetId === assetId ? restored : r)));
        pushToast(
          'success',
          `已无损恢复为当前版本 ${restored.activeVersionLabel || ''}`,
          '所有历史版本均完整保留',
        );
        return restored;
      } catch (err) {
        pushToast(
          'error',
          '恢复参考图历史版本失败',
          err instanceof Error ? err.message : String(err),
        );
        return null;
      }
    },
    [offlineDemo, references, pushToast],
  );

  const knownSkinsByCharacter = useMemo(() => {
    const map: Record<string, string[]> = {};
    for (const ch of library.characters) {
      const names = ch.skins.map((s) => s.name.trim()).filter(Boolean);
      if (ch.name.trim() && names.length > 0) {
        map[ch.name.trim()] = Array.from(new Set([...(map[ch.name.trim()] ?? []), ...names]));
      }
    }
    return map;
  }, [library.characters]);

  const handleRefreshLibrary = useCallback(
    async (opts?: { silent?: boolean }) => {
      const silent = Boolean(opts?.silent);
      if (authBlockedRef.current) return;
      const reqSource = getActiveDataSource();
      if (!silent) {
        nonSilentRefreshCountRef.current += 1;
        setRefreshingLibrary(true);
      }
      try {
        if (offlineDemoRef.current) {
          await loadLibraryAndSettings(silent);
          return;
        }
        const lib = await reloadLibrarySlice({ rethrow: !silent });
        if (lib && referencesLoadedRef.current) {
          void loadReferences(true);
        }
        if (!silent && lib) {
          const variantCount = lib.characters.reduce(
            (sum, ch) => sum + ch.skins.reduce((s, sk) => s + sk.variants.length, 0),
            0,
          );
          pushToast('success', '模型库已刷新', `共 ${variantCount} 个模型变体`);
        }
      } catch (err) {
        if (err instanceof AuthRequiredError) {
          if (getActiveDataSource() !== reqSource) return;
          const capturedSeq = libraryReqSeqRef.current;
          const isCfBlock = err.errorCode === 'CF_ACCESS_REQUIRED';
          setOfflineDemo(false);
          setAuthCfBlocked(isCfBlock);
          setAuthNotice(err.message || '请先登录后访问 Model Vault');
          const latest = isCfBlock
            ? null
            : await vaultApi.getAuthStatus().catch(() => null);
          if (
            capturedSeq !== libraryReqSeqRef.current ||
            getActiveDataSource() !== reqSource
          ) {
            return;
          }
          setAuthStatus(
            latest ?? {
              authRequired: true,
              authenticated: false,
              authMethod: 'none',
              needsSetup: err.needsSetup,
              setupRequiresApiToken: false,
              username: null,
              hasPasswordAccount: !err.needsSetup,
              hasApiToken: false,
              hasEnvApiToken: false,
              hasDbApiToken: false,
              dbApiTokenPrefix: null,
              activeSessions: 0,
              mode: 'unknown',
            },
          );
          return;
        }
        if (!silent) {
          pushToast(
            'error',
            '刷新模型库失败',
            err instanceof Error ? err.message : String(err),
          );
        }
      } finally {
        if (!silent) {
          nonSilentRefreshCountRef.current = Math.max(0, nonSilentRefreshCountRef.current - 1);
          if (nonSilentRefreshCountRef.current === 0) {
            setRefreshingLibrary(false);
          }
        }
      }
    },
    [loadLibraryAndSettings, reloadLibrarySlice, loadReferences, pushToast],
  );

  // Auto-refresh library when switching back to the library tab
  const prevActiveViewRef = useRef<MainViewKey>(activeView);
  useEffect(() => {
    const prev = prevActiveViewRef.current;
    prevActiveViewRef.current = activeView;
    if (
      activeView === 'library' &&
      prev !== 'library' &&
      !offlineDemoRef.current &&
      !authBlockedRef.current
    ) {
      void reloadLibrarySlice();
    }
  }, [activeView, reloadLibrarySlice]);

  // Auto-refresh library when a background sync/hydrate/push/pull/pin task succeeds (incl. fast <3.5s tasks)
  useEffect(() => {
    const tasks = liveTransfers?.tasks;
    if (!tasks) return;
    if (seenSucceededLibraryTasksRef.current === null) {
      const initial = new Set<string>();
      for (const task of tasks) {
        if (LIBRARY_SYNC_TASK_KINDS.has(task.kind) && task.status === 'succeeded') {
          initial.add(task.id);
        }
      }
      seenSucceededLibraryTasksRef.current = initial;
      return;
    }
    const seen = seenSucceededLibraryTasksRef.current;
    let shouldRefresh = false;
    for (const task of tasks) {
      if (!LIBRARY_SYNC_TASK_KINDS.has(task.kind)) continue;
      if (task.status === 'succeeded' && !seen.has(task.id)) {
        seen.add(task.id);
        shouldRefresh = true;
      }
    }
    if (seen.size > 200) {
      const liveIds = new Set(tasks.map((t) => t.id));
      for (const id of seen) {
        if (seen.size <= 200) break;
        if (!liveIds.has(id)) seen.delete(id);
      }
    }
    if (shouldRefresh && !offlineDemoRef.current && !authBlockedRef.current) {
      void handleRefreshLibrary({ silent: true });
    }
  }, [liveTransfers, handleRefreshLibrary]);

  // Auto-refresh library when window regains focus or becomes visible after >= 5s
  useEffect(() => {
    const maybeRefreshOnReturn = () => {
      if (typeof document !== 'undefined' && document.hidden) return;
      if (activeViewRef.current !== 'library') return;
      if (offlineDemoRef.current || authBlockedRef.current) return;
      if (libraryInFlightCountRef.current > 0) return;
      const now = Date.now();
      if (now - lastReturnRefreshAttemptRef.current < 5000) return;
      if (
        lastLibraryLoadedAtRef.current <= 0 ||
        now - lastLibraryLoadedAtRef.current < 5000
      ) {
        return;
      }
      lastReturnRefreshAttemptRef.current = now;
      void reloadLibrarySlice();
    };
    window.addEventListener('focus', maybeRefreshOnReturn);
    document.addEventListener('visibilitychange', maybeRefreshOnReturn);
    return () => {
      window.removeEventListener('focus', maybeRefreshOnReturn);
      document.removeEventListener('visibilitychange', maybeRefreshOnReturn);
    };
  }, [reloadLibrarySlice]);

  // Lazy load Wave 3 tabs when activated (guarded by *LoadedRef so empty results don't refetch-loop)
  useEffect(() => {
    if (
      (activeView === 'references' || libraryScope === 'references') &&
      !referencesLoadedRef.current
    ) {
      void loadReferences(false);
    } else if (activeView === 'parts' && !partsLoadedRef.current) {
      void loadParts();
    } else if (activeView === 'media') {
      const preferredId = selectedMediaAssetId ?? mediaAssets[0]?.id;
      const key = preferredId || '__auto__';
      if (lastLoadedMediaKeyRef.current !== key) {
        lastLoadedMediaKeyRef.current = key;
        void loadMediaTracks(preferredId, mediaAssets.length === 0);
      }
    } else if (activeView === 'outfit') {
      if (!partsLoadedRef.current) void loadParts();
      if (!savedAssembliesLoadedRef.current) void loadSavedAssemblies();
      if (!mediaData) {
        const preferredId = selectedMediaAssetId ?? mediaAssets[0]?.id;
        const key = preferredId || '__auto__';
        if (lastLoadedMediaKeyRef.current !== key) {
          lastLoadedMediaKeyRef.current = key;
          void loadMediaTracks(preferredId, mediaAssets.length === 0);
        }
      }
    }
  }, [
    activeView,
    libraryScope,
    mediaData,
    mediaAssets,
    selectedMediaAssetId,
    loadReferences,
    loadParts,
    loadSavedAssemblies,
    loadMediaTracks,
  ]);

  const indexableCommitOptions = useMemo(() => {
    return allVariants
      .filter((v) => Boolean(v.activeVersionId) && v.fileCounts.pmx + v.fileCounts.blend > 0)
      .map((v) => ({
        assetId: v.assetId || v.id,
        assetName: v.name,
        commitId: v.activeVersionId!,
        versionLabel: v.currentVersionLabel || 'HEAD',
      }));
  }, [allVariants]);

  const targetCharacterAssetOptions = useMemo(() => {
    return allVariants
      .filter((v) => {
        const kind = (v.assetKind || 'model').toLowerCase();
        return kind === 'model' || kind === 'character';
      })
      .map((v) => ({
        assetId: v.assetId || v.id,
        name: `${v.characterName ? `${v.characterName} / ` : ''}${v.name}`,
      }));
  }, [allVariants]);

  const selectedAssignedCategoryIds = useMemo(() => {
    if (!selectedVariant) return [];
    const keyId = activeAssetId || selectedVariant.id;
    return (
      assetCategories[keyId] ??
      assetCategories[selectedVariant.id] ??
      selectedVariant.categoryIds ??
      []
    );
  }, [selectedVariant, activeAssetId, assetCategories]);

  const selectedAssetKind = useMemo(() => {
    if (!selectedVariant) return 'model';
    const keyId = activeAssetId || selectedVariant.id;
    return (
      assetKinds[keyId] ??
      assetKinds[selectedVariant.id] ??
      assetGraph?.asset.kind ??
      selectedVariant.assetKind ??
      'model'
    );
  }, [selectedVariant, activeAssetId, assetKinds, assetGraph?.asset.kind]);

  const toggleCompareSelection = (versionId: string) => {
    setCompareSelection((prev) => {
      if (prev.includes(versionId)) return prev.filter((id) => id !== versionId);
      if (prev.length >= 2) return [prev[1], versionId];
      return [...prev, versionId];
    });
  };

  const handleAuthSetup = useCallback(
    async (req: AuthSetupRequest) => {
      const res = await vaultApi.setupAuth(req);
      setAuthStatus(res.status);
      setAuthNotice(null);
      setAuthCfBlocked(false);
      pushToast('success', '管理员账号初始化完成', '已自动安全登录');
      await loadLibraryAndSettings(true);
    },
    [loadLibraryAndSettings, pushToast],
  );

  const handleAuthLogin = useCallback(
    async (req: AuthLoginRequest) => {
      const res = await vaultApi.loginAuth(req);
      setAuthStatus(res.status);
      setAuthNotice(null);
      setAuthCfBlocked(false);
      pushToast('success', '登录成功');
      await loadLibraryAndSettings(true);
    },
    [loadLibraryAndSettings, pushToast],
  );

  const handleAuthLogout = useCallback(async () => {
    try {
      const res = await vaultApi.logoutAuth();
      setAuthStatus(res.status);
    } catch {
      setAuthStatus((prev) =>
        prev
          ? { ...prev, authenticated: false, authMethod: 'none', username: null }
          : null,
      );
    }
    setReferences([]);
    setReferenceAssetIds([]);
    setRefTypeLabels({});
    referencesLoadedRef.current = false;
    setReferencesLoaded(false);
    setParts([]);
    partsLoadedRef.current = false;
    setSavedAssemblies([]);
    savedAssembliesLoadedRef.current = false;
    setMediaData(null);
    setMediaAssets([]);
    setVariantDetail(null);
    setAssetGraph(null);
    setAuthNotice('您已安全退出登录');
  }, []);

  const handleAuthChangePassword = useCallback(
    async (req: AuthChangePasswordRequest): Promise<boolean> => {
      const res = await vaultApi.changeAuthPassword(req);
      setAuthStatus(res.status);
      pushToast('success', '管理员密码已更新', res.message);
      return true;
    },
    [pushToast],
  );

  const handleRotateAuthApiToken = useCallback(async (): Promise<AuthRotateApiTokenResponse | null> => {
    try {
      const res = await vaultApi.rotateAuthApiToken();
      const latest = await vaultApi.getAuthStatus().catch(() => null);
      if (latest) setAuthStatus(latest);
      pushToast('success', '已生成新的 API Token', '请立即复制保存，关闭后不再展示明文');
      return res;
    } catch (err) {
      pushToast('error', '生成 API Token 失败', err instanceof Error ? err.message : String(err));
      return null;
    }
  }, [pushToast]);

  const handleRevokeAuthApiToken = useCallback(async (): Promise<boolean> => {
    try {
      const res = await vaultApi.revokeAuthApiToken();
      setAuthStatus(res.status);
      pushToast('success', '已撤销动态 API Token');
      return true;
    } catch (err) {
      pushToast('error', '撤销 API Token 失败', err instanceof Error ? err.message : String(err));
      return false;
    }
  }, [pushToast]);

  const handleRevokeOtherSessions = useCallback(async (): Promise<boolean> => {
    try {
      const res = await vaultApi.revokeOtherAuthSessions();
      setAuthStatus(res.status);
      pushToast('success', res.message);
      return true;
    } catch (err) {
      pushToast('error', '操作失败', err instanceof Error ? err.message : String(err));
      return false;
    }
  }, [pushToast]);

  if (!offlineDemo && authStatus?.authRequired && !authStatus.authenticated) {
    const desktopNasAuthGate = isDesktopTauri && dataSource === 'nas';
    return (
      <>
        <AuthGate
          status={authStatus}
          notice={authNotice}
          cfAccessBlocked={desktopNasAuthGate && authCfBlocked}
          desktopNasMode={desktopNasAuthGate}
          remoteUrl={localRemoteConfig.url}
          onOpenSettings={desktopNasAuthGate ? () => void handleOpenSettings() : undefined}
          onSwitchToLocal={
            desktopNasAuthGate ? () => void handleChangeDataSource('local') : undefined
          }
          onSetup={handleAuthSetup}
          onLogin={handleAuthLogin}
        />
        {desktopNasAuthGate && settingsOpen && (
          <Suspense fallback={null}>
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
              offlineMode={offlineDemo}
              settingsLoaded={false}
              loadingSettings={settingsLoading}
              loadError="远端 NAS 尚未登录，当前仅保存本机连接配置"
              isNasServer={true}
              onReconnect={handleReconnect}
              onSave={handleSaveSettings}
              onVerifyVault={handleVerifyVault}
              onTestNas={handleTestNasConnection}
              onApplyRecommendedUploadMode={handleApplyRecommendedUploadMode}
              allowRemoteSaveWhenNasMode={isDesktopTauri}
              localRemoteConfigOverride={localRemoteConfig}
              onSaveRemoteDirect={handleSaveRemoteDirect}
              onSaveRemoteAndReconnect={handleSaveRemoteAndReconnect}
              onOpenDesktopUpdate={() => setDesktopUpdateOpen(true)}
              desktopUpdateAvailable={Boolean(desktopUpdateInfo?.updateAvailable)}
            />
          </Suspense>
        )}
        {desktopNasAuthGate && desktopUpdateOpen && (
          <Suspense fallback={null}>
            <DesktopUpdateModal
              open={desktopUpdateOpen}
              onClose={() => setDesktopUpdateOpen(false)}
              initialInfo={desktopUpdateInfo}
              onUpdateInfo={setDesktopUpdateInfo}
              onNotify={pushToast}
            />
          </Suspense>
        )}
        <ToastHost toasts={toasts} onDismiss={dismissToast} />
      </>
    );
  }

  return (
    <div className="h-screen w-screen bg-[#0F1115] text-[#ECEEF2] flex flex-col overflow-hidden">
      {/* Offline Fallback Banner (ONLY shown when backend is unreachable) */}
      {offlineDemo && (
        <div className="h-8 shrink-0 bg-amber-500/15 border-b border-amber-500/35 px-4 flex items-center justify-between text-[12px] text-amber-200 select-none">
          <div className="flex items-center gap-2 min-w-0">
            <WifiOff className="w-3.5 h-3.5 text-amber-400 shrink-0" />
            <span className="truncate">
              <strong>
                {isDesktopTauri && dataSource === 'nas'
                  ? 'NAS 远端库暂未连通 — 显示离线预览数据'
                  : '后端未连接 — 显示离线预览数据'}
              </strong>
              <span className="hidden sm:inline text-amber-200/80 ml-2">
                {isDesktopTauri && dataSource === 'nas'
                  ? `（远端地址 ${localRemoteConfig.url || '未设置'}）`
                  : `（等待本地服务 ${getLocalDesktopApiBaseUrl()} 启动）`}
              </span>
            </span>
          </div>
          <div className="flex items-center gap-2 shrink-0">
            {isDesktopTauri && dataSource === 'nas' && (
              <button
                type="button"
                onClick={() => void handleChangeDataSource('local')}
                className="h-6 px-2.5 rounded bg-[#1A202D] hover:bg-[#232B3D] border border-amber-400/35 text-amber-100 text-[11.5px] font-medium flex items-center gap-1 transition cursor-pointer"
              >
                <HardDrive className="w-3 h-3" />
                <span>切回本地库</span>
              </button>
            )}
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
        </div>
      )}

      {/* Desktop Client Remote NAS Direct-Connect Banner */}
      {isDesktopTauri && dataSource === 'nas' && !offlineDemo && (
        <div
          data-testid="nas-direct-banner"
          className="h-7 shrink-0 bg-emerald-500/12 border-b border-emerald-500/30 px-4 flex items-center justify-between text-[11.5px] text-emerald-200 select-none"
        >
          <div className="flex items-center gap-2 min-w-0">
            <Server className="w-3.5 h-3.5 text-emerald-400 shrink-0" />
            <span className="truncate">
              <strong>当前直连 NAS 远端库</strong>
              <span className="text-emerald-200/75 ml-2 font-mono">{localRemoteConfig.url}</span>
            </span>
          </div>
          <button
            type="button"
            onClick={() => void handleChangeDataSource('local')}
            className="h-5 px-2 rounded bg-emerald-500/20 hover:bg-emerald-500/30 text-emerald-100 text-[11px] font-medium flex items-center gap-1 transition cursor-pointer shrink-0"
          >
            <HardDrive className="w-3 h-3" />
            <span>切回本地库</span>
          </button>
        </div>
      )}

      {/* 1. Top Header Bar */}
      <TopHeader
        activeView={activeView}
        onChangeView={view => {
          if (view === 'media' && activeView === 'library' && inspectorOpen && selectedVariant?.fileCounts.vmd) {
            setSelectedMediaAssetId(activeAssetId || selectedVariant.id);
          }
          setInspectorExpanded(false);
          setActiveView(view);
        }}
        workspacePendingCount={workspacePendingCount}
        referenceCount={scopeCounts.references}
        v2Enabled={v2Enabled}
        showDataSourceSwitcher={isDesktopTauri}
        dataSource={dataSource}
        remoteNasConfigured={Boolean(localRemoteConfig.url.trim())}
        onChangeDataSource={(mode) => void handleChangeDataSource(mode)}
        stats={library.stats}
        scanning={scanning}
        onScanWorkspace={handleScanWorkspace}
        onOpenSettings={() => void handleOpenSettings()}
        onOpenSnapshot={() => setSnapshotOpen(true)}
        canCreateSnapshot={Boolean(selectedVariant) && inspectorOpen && activeView === 'library'}
        authStatus={!offlineDemo ? authStatus : null}
        onOpenAccountSecurity={!offlineDemo && authStatus ? () => setAccountSecurityOpen(true) : undefined}
        onOpenClientDownload={!isDesktopTauri ? () => setClientDownloadOpen(true) : undefined}
        desktopUpdateAvailable={Boolean(desktopUpdateInfo?.updateAvailable)}
        onOpenDesktopUpdate={isDesktopTauri ? () => setDesktopUpdateOpen(true) : undefined}
        transfersEnabled={!offlineDemo || isDesktopTauri}
        onCancelJob={handleCancelJob}
        onLiveTransfersUpdate={setLiveTransfers}
      />

      {/* 2+3+4. Main Studio Workspace (资产库 | 参考图 | 部件衣柜 | 动作音频 | 换装搭配 | 工作区 | 存储统计) */}
      <main className="relative flex-1 min-h-0 flex overflow-hidden">
        {activeView === 'references' ? (
          <ReferenceGalleryView
            key={dataSource}
            references={references}
            loading={referencesLoading}
            knownCharacters={library.characters.map((c) => c.name)}
            knownSkinsByCharacter={knownSkinsByCharacter}
            categories={categories}
            refTypeLabels={refTypeLabels}
            onUpdateRefTypeLabels={handleUpdateRefTypeLabels}
            onRefresh={() => { void loadReferences(false); void reloadCategories(); }}
            onCreateGroup={v2Enabled ? handleCreateCategory : undefined}
            onRenameGroup={v2Enabled ? (id, name) => handleUpdateCategory(id, { name }) : undefined}
            onCreateReference={handleCreateReference}
            onUploadImage={handleUploadReferenceImage}
            onUpdateReference={handleUpdateReference}
            onDeleteImage={handleDeleteReferenceImage}
            onDeleteReference={handleDeleteReference}
            onListVersions={handleListReferenceVersions}
            onGetVersion={handleGetReferenceVersion}
            onCreateVersion={handleCreateReferenceVersion}
            onUpdateVersion={handleUpdateReferenceVersion}
            onRestoreVersion={handleRestoreReferenceVersion}
            onOpenPruneHistory={(refSet, verList, onDone) =>
              setPruneHistoryTarget({
                assetId: refSet.assetId,
                assetTitle: refSet.title,
                anchorVersionId: verList.activeVersionId,
                isReference: true,
                versions: verList.versions.map((v) => ({
                  id: v.versionId,
                  versionLabel: v.versionLabel,
                  branchName: 'main',
                  message: v.message,
                  isRelease: v.isRelease,
                  isCurrent: v.isCurrent,
                  fileCount: v.imageCount,
                  rawSize: v.totalBytes,
                  createdAt: v.createdAt,
                })),
                onAfterComplete: onDone,
              })
            }
            onCopiedAiRef={handleCopiedAiRef}
          />
        ) : activeView === 'parts' ? (
          <PartsWardrobeView
            parts={parts}
            loading={partsLoading}
            indexing={partsIndexing}
            canIndexCurrent={Boolean(selectedCommit)}
            currentCommitLabel={
              selectedVariant && selectedCommit
                ? `${selectedVariant.name} ${selectedCommit.versionLabel}`
                : undefined
            }
            indexableOptions={indexableCommitOptions}
            onIndexSpecificCommit={(cid, label) => void handleIndexSpecificCommitParts(cid, label)}
            onRefresh={() => void loadParts()}
            onIndexCurrentCommit={() => void handleIndexCurrentCommitParts()}
            onUpdateBinding={handleUpdatePartBinding}
            onExtractPart={handleExtractPart}
            onSendToOutfit={handleSendPartToOutfit}
            onCreateDerivedBranchFromPart={v2Enabled ? handleCreateDerivedBranchFromPart : undefined}
            onCopiedAiRef={handleCopiedAiRef}
          />
        ) : activeView === 'media' ? (
          <MediaStudioView
            models={motionModels}
            data={mediaData}
            localPlayback={!offlineDemo && (!isDesktopTauri || dataSource === 'nas')}
            puppetEnabled={!offlineDemo}
            loading={mediaLoading}
            mediaAssets={mediaSelectorAssets}
            selectedMediaAssetId={selectedMediaAssetId ?? mediaData?.assetId ?? null}
            onSelectMediaAsset={handleSelectMediaAsset}
            onRefresh={() => void loadMediaTracks(selectedMediaAssetId ?? undefined, true)}
            onSaveTracks={handleSaveMediaTracks}
            onDownloadCategory={handleDownloadMediaCategory}
            onCopiedAiRef={handleCopiedAiRef}
          />
        ) : activeView === 'outfit' ? (
          <OutfitBuilderView
            parts={parts}
            initialSlots={outfitSlots}
            resolved={outfitResolved}
            resolving={outfitResolving}
            building={outfitBuilding}
            saving={outfitSaving}
            adapting={outfitAdapting}
            supportsBlendAssembly={offlineDemo || capabilities.supportsBlendAssembly !== false}
            activeJob={activeJob}
            lastBuildResult={lastBuildResult}
            preview3d={outfitPreview3d}
            availableTracks={mediaData?.tracks ?? []}
            savedAssemblies={savedAssemblies}
            savedAssembliesLoading={savedAssembliesLoading}
            targetCharacterAssets={targetCharacterAssetOptions}
            onRefreshSavedAssemblies={() => void loadSavedAssemblies()}
            onSaveAsDerivedBranch={v2Enabled ? handleSaveOutfitAsDerivedBranch : undefined}
            onClearSlots={() => {
              setOutfitSlots([]);
              setOutfitResolved(null);
            }}
            onResolve={handleResolveAssembly}
            onSaveAssembly={handleSaveAssembly}
            onBuildAssembly={handleBuildAssembly}
            onCancelJob={handleCancelJob}
            onCreateAdaptation={handleCreateAdaptation}
            onLoadPreview={handleLoadOutfitPreview}
          />
        ) : activeView === 'workspace' ? (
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
        ) : activeView === 'projects' ? (
          <Suspense
            fallback={
              <div className="flex-1 flex items-center justify-center text-[13px] text-[#8E98AD]">
                正在加载制作工程…
              </div>
            }
          >
            <ProjectsView
              key={dataSource}
              library={library}
              isDockerServer={!isDesktopTauri && isNasServer}
              liveTransfers={liveTransfers}
              onNotify={pushToast}
              onJumpToVariant={handleJumpToProjectVariant}
              onOpenFolder={
                isDesktopTauri
                  ? (dir) => {
                      const tauriInvoke = window.__TAURI_INTERNALS__?.invoke;
                      if (!tauriInvoke) {
                        void handleCopyPath(dir);
                        return;
                      }
                      void tauriInvoke('launch_external_app', {
                        app: 'explorer',
                        targetPath: dir,
                      }).then(
                        () => pushToast('success', '已启动 资源管理器', dir),
                        () => void handleCopyPath(dir),
                      );
                    }
                  : canLaunchDesktop
                    ? (dir) => void handleLaunchApp('explorer', dir)
                    : undefined
              }
            />
          </Suspense>
        ) : activeView === 'storage' ? (
          <StorageStatsView
            stats={storageStats}
            loading={storageLoading}
            onRefresh={() => void loadStorageStats()}
            onRunGc={v2Enabled && !offlineDemo ? handleRunVaultGc : undefined}
          />
        ) : activeView === 'skills' ? (
          <Suspense
            fallback={
              <div className="flex-1 flex items-center justify-center text-[13px] text-[#8E98AD]">
                正在加载技能与协作中心…
              </div>
            }
          >
            <SkillsCollabView
              onNotify={pushToast}
              onOpenClientDownload={() => setClientDownloadOpen(true)}
              onLocalConfigSaved={handleLocalConfigSaved}
              onLibraryDataChanged={() => void handleRefreshLibrary({ silent: true })}
              liveTransfers={liveTransfers}
            />
          </Suspense>
        ) : (
          <>
            <Sidebar
              characters={scopedCharacters}
              allCharacters={library.characters}
              scopeLabel={
                libraryScope === 'scenes'
                  ? '全部场景'
                  : libraryScope === 'all'
                    ? '全部资产'
                    : '全部模型'
              }
              treeHeading={
                libraryScope === 'scenes'
                  ? '舞台与场景目录'
                  : libraryScope === 'all'
                    ? '全部资产目录'
                    : '角色与皮肤目录'
              }
              treeUnit={libraryScope === 'scenes' ? '分类' : '角色'}
              stats={library.stats}
              selection={navSelection}
              onSelect={(sel) => {
                if (sel.type === 'assetKind' && sel.assetKind === 'reference') {
                  const hasVariantRef = allVariants.some(
                    (v) => getEffectiveVariantKind(v) === 'reference',
                  );
                  if (!hasVariantRef) {
                    setActiveView('references');
                    return;
                  }
                }
                setNavSelection(sel);
              }}
              onOpenSettings={() => void handleOpenSettings()}
              categories={categories}
              assetCategories={assetCategories}
              assetKinds={assetKinds}
              extraKindCounts={{ reference: scopeCounts.references }}
              onCreateCategory={v2Enabled ? async req => { await handleCreateCategory(req); } : undefined}
              onUpdateCategory={v2Enabled ? handleUpdateCategory : undefined}
              onDeleteCategory={v2Enabled ? handleDeleteCategory : undefined}
              canPinLocalCache={canPinLocalCache}
              pinnedCharacters={pinnedCharacters}
              onTogglePinCharacterCache={(name) => void handleTogglePinCharacterCache(name)}
              onPinSkinToCache={(charName, skinName, variants) =>
                void handlePinVariantsBatchToCache(variants, `${charName} / ${skinName}`)
              }
            />

            <ModelGrid
              breadcrumb={breadcrumb}
              variants={visibleVariants}
              coverChoices={coverChoices}
              selectedVariantId={inspectorOpen ? selectedVariantId : null}
              onSelectVariant={(v) => {
                setSelectedVariantId(v.id);
                setInspectorOpen(true);
              }}
              sortKey={sortKey}
              onSortChange={setSortKey}
              cardSize={cardSize}
              onCardSizeChange={setCardSize}
              workspaceRoot={settings.workspaceRoot}
              scanning={scanning}
              generatingThumbs={generatingThumbs}
              refreshingLibrary={refreshingLibrary}
              onScanWorkspace={handleScanWorkspace}
              onRefreshLibrary={() => void handleRefreshLibrary({ silent: false })}
              onRefreshThumbnails={isDesktopTauri && dataSource === 'local' ? handleRefreshThumbnails : undefined}
              hasActiveSearchOrFilter={
                searchQuery.trim().length > 0 ||
                quickFilter !== 'all' ||
                navSelection.type === 'category' ||
                navSelection.type === 'assetKind'
              }
              onResetFilters={() => {
                setSearchQuery('');
                setQuickFilter('all');
                if (navSelection.type === 'category' || navSelection.type === 'assetKind') {
                  setNavSelection({ type: 'all' });
                }
              }}
              categories={categories}
              assetCategories={assetCategories}
              assetKinds={assetKinds}
              libraryScope={libraryScope}
              onLibraryScopeChange={handleLibraryScopeChange}
              scopeCounts={scopeCounts}
              onCopiedAiRef={handleCopiedAiRef}
              canPinLocalCache={canPinLocalCache}
              pinnedAssetIds={pinnedAssetIds}
              pinnedCharacters={pinnedCharacters}
              onTogglePinModelCache={(v) => void handleTogglePinModelCache(v)}
              onPinCurrentDirectoryToCache={() => {
                if (navSelection.type === 'character') {
                  const ch =
                    scopedCharacters.find((c) => c.id === navSelection.characterId) ??
                    library.characters.find((c) => c.id === navSelection.characterId);
                  if (ch) {
                    void handleTogglePinCharacterCache(ch.name);
                    return;
                  }
                }
                void handlePinVariantsBatchToCache(
                  visibleVariants,
                  breadcrumb[breadcrumb.length - 1] || '当前目录',
                );
              }}
              currentDirectoryLabel={breadcrumb.join(' / ')}
              currentDirectoryPinned={
                navSelection.type === 'character'
                  ? pinnedCharacters.has(breadcrumb[0] ?? '')
                  : visibleVariants.length > 0 &&
                    visibleVariants.every(
                      (v) =>
                        pinnedAssetIds.has(v.assetId || v.id) ||
                        pinnedAssetIds.has(v.id) ||
                        pinnedCharacters.has(v.characterName),
                    )
              }
              showThumbnails={showThumbnails}
              onToggleShowThumbnails={handleToggleShowThumbnails}
              searchQuery={searchQuery}
              onSearchChange={setSearchQuery}
              quickFilter={quickFilter}
              onQuickFilterChange={setQuickFilter}
              searchInputRef={searchInputRef}
            />

            {inspectorOpen && selectedVariant && <VersionInspector
              isExpanded={inspectorExpanded}
              onToggleExpand={() => setInspectorExpanded((prev) => !prev)}
              onClose={() => {
                setInspectorOpen(false);
                setInspectorExpanded(false);
              }}
              coverChoice={coverChoices[selectedVariant.id]}
              onChooseCover={(choice) => {
                const next = { ...coverChoices };
                if (choice == null) delete next[selectedVariant.id];
                else next[selectedVariant.id] = choice;
                setCoverChoices(next);
                try {
                  localStorage.setItem(coverKey, JSON.stringify(next));
                } catch {
                  pushToast('error', '本机存储不可用，封面选择仅本次有效');
                }
              }}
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
              onOpenPreview3d={(commit) => void handleOpenPreview3d(commit)}
              onOpenMerge={() => setMergeOpen(true)}
              onOpenPruneHistory={() => {
                if (!selectedVariant) return;
                const commits = assetGraph?.commits ?? [];
                const sourceList: PruneHistoryVersionItem[] =
                  commits.length > 0
                    ? commits.map((c) => ({
                        id: c.id,
                        versionLabel: c.versionLabel,
                        branchName: c.branchName,
                        message: c.message,
                        isRelease: c.isRelease,
                        fileCount: c.fileCount,
                        rawSize: c.totalRawSize,
                        createdAt: c.createdAt,
                        branches: c.branches,
                        tags: c.tags,
                      }))
                    : (variantDetail?.versions ?? []).map((v) => ({
                        id: v.id,
                        versionLabel: v.versionLabel,
                        branchName: v.branchName,
                        message: v.message,
                        isRelease: v.isRelease,
                        fileCount: v.fileCount,
                        rawSize: v.totalRawSize,
                        createdAt: v.createdAt,
                      }));
                setPruneHistoryTarget({
                  assetId: activeAssetId || selectedVariant.id,
                  assetTitle: `${selectedVariant.characterName} / ${selectedVariant.name}`,
                  anchorVersionId: selectedCommit?.id ?? selectedVersion?.id ?? null,
                  versions: sourceList,
                });
              }}
              onOpenDeleteModel={(v) => {
                const graphCount =
                  assetGraph &&
                  (assetGraph.asset.legacyVariantId === v.id ||
                    assetGraph.asset.id === (v.assetId ?? v.id))
                    ? assetGraph.commits.length
                    : undefined;
                const detailCount =
                  variantDetail?.variant.id === v.id
                    ? variantDetail.versions.length
                    : undefined;
                const scope = resolveDeleteScope();
                setDeleteModelTarget({
                  variant: v,
                  versionCount: Math.max(
                    graphCount ?? 0,
                    detailCount ?? 0,
                    v.versionCount ?? 0,
                  ),
                  sourceMode: scope.sourceMode,
                  isRemoteNas: scope.isRemoteNas,
                  sourceScopeLabel: scope.sourceScopeLabel,
                });
              }}
              onDeleteRef={(kind, name) => void handleDeleteRef(kind, name)}
              onToggleRelease={handleToggleRelease}
              onImportSavePoints={handleImportSavePoints}
              importingSavePoints={importingSavePoints}
              nasConfigured={nasConfigured}
              pushingToNas={pushingToNas}
              nasPushProgress={nasPushProgress}
              onPushToNas={(ver) => void handlePushVersionToNas(ver)}
              onCancelNasPush={(jobId) => void handleCancelNasPush(jobId)}
              onUploadThumbnail={handleUploadVariantThumbnail}
              onDeleteThumbnail={handleDeleteVariantThumbnail}
              uploadingThumbSlot={uploadingThumbSlot}
              onOpenSnapshot={() => {
                setHeadConflict(null);
                setSnapshotDefaultBranch(undefined);
                setSnapshotInitMarkShadowSynced(false);
                setSnapshotOpen(true);
              }}
              onOpenFolder={(p) => handleLaunchApp('explorer', p)}
              onCopyPath={handleCopyPath}
              onCopiedAiRef={handleCopiedAiRef}
              categories={categories}
              assignedCategoryIds={selectedAssignedCategoryIds}
              assetKind={selectedAssetKind}
              onSaveAssetCategories={v2Enabled ? handleSaveAssetCategories : undefined}
              indexedParts={parts}
              indexingParts={partsIndexing}
              propagatingSync={propagatingSync}
              onQuickIndexParts={(commit) => void handleIndexSpecificCommitParts(commit.id, `${selectedVariant.name} ${commit.versionLabel}`)}
              onOpenBranchSync={(composition, tab) => {
                if (!partsLoadedRef.current) void loadParts();
                setBranchSyncModal({ open: true, tab, composition });
              }}
              onOpenBindBranch={(branchName) => {
                if (!partsLoadedRef.current) void loadParts();
                setBranchSyncModal({ open: true, tab: 'config', composition: null, targetBranchName: branchName });
              }}
              onPropagateBranch={(baseBranchName) => void handlePropagateBranchSync(baseBranchName)}
              onMarkShadowSynced={(comp) => void handleMarkShadowSynced(comp)}
              onOpenSnapshotForShadow={handleOpenSnapshotForShadow}
              onJumpToShadowAsset={handleJumpToShadowAsset}
              onPreviewShadow={(shadow) => void handlePreviewShadow(shadow)}
              onHydrateCommit={handleHydrateCommit}
              hydratingCommitId={hydratingCommitId}
              canPinLocalCache={canPinLocalCache}
              isPinnedLocalCache={Boolean(
                pinnedAssetIds.has(selectedVariant.assetId || selectedVariant.id) ||
                  pinnedAssetIds.has(selectedVariant.id) ||
                  pinnedCharacters.has(selectedVariant.characterName),
              )}
              onTogglePinLocalCache={() => void handleTogglePinModelCache(selectedVariant)}
              showThumbnails={showThumbnails}
            />}
          </>
        )}
      </main>

      {/* 5. Bottom Software & Action Dock */}
      {activeView === 'library' && inspectorOpen && selectedVariant && <BottomDock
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
        onOpenPreview3d={() => selectedCommit && void handleOpenPreview3d(selectedCommit)}
        onOpenCompatibility={() => void handleOpenCompatibilityModal()}
      />}

      {/* 6. Rich Modals (lazy-loaded & mounted only when opened) */}
      <Suspense fallback={null}>
        {snapshotOpen && (
          <SnapshotModal
            open={snapshotOpen}
            onClose={() => {
              setSnapshotOpen(false);
              setSnapshotInitMarkShadowSynced(false);
              setSnapshotDefaultBranch(undefined);
              setHeadConflict(null);
            }}
            variant={selectedVariant}
            detail={variantDetail}
            branchHeads={branchHeads}
            branchCompositions={assetGraph?.branchCompositions ?? []}
            dependentBranches={assetGraph?.dependentBranches ?? []}
            defaultBranchName={snapshotDefaultBranch ?? selectedCommit?.branchName}
            initialMarkShadowSynced={snapshotInitMarkShadowSynced}
            canGenerateGlbPreview={Boolean(
              canLaunchDesktop &&
                dataSource !== 'nas' &&
                (capabilities.supportsGlbPreviewSidecar || capabilities.supportsBlendAssembly),
            )}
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
        )}

        {Boolean(branchModalCommit) && (
          <CreateBranchModal
            open={Boolean(branchModalCommit)}
            onClose={() => {
              setBranchModalCommit(null);
              setBranchModalInitMode('plain');
              setBranchModalPreselectedPart(null);
            }}
            assetId={activeAssetId || selectedVariant?.id || ''}
            assetName={selectedVariant?.name ?? ''}
            baseCommit={branchModalCommit}
            existingNames={(assetGraph?.refs ?? []).map((r) => r.name)}
            availableBaseBranches={(assetGraph?.refs ?? [])
              .filter((r) => r.kind === 'branch')
              .map((r) => r.name)}
            sourceAssets={allVariants.map((v) => ({
              assetId: v.assetId || v.id,
              name: `${v.characterName} / ${v.name}`,
              branches: ['main'],
            }))}
            onLoadSourceBranches={async (sourceAssetId) => {
              if (offlineDemo || !v2Enabled) return ['main'];
              try {
                const graph = await vaultApi.getAssetGraph(sourceAssetId);
                const names = Array.from(
                  new Set(
                    graph.refs
                      .filter((r) => r.kind === 'branch')
                      .map((r) => r.name),
                  ),
                );
                return names.length > 0 ? names : ['main'];
              } catch {
                return ['main'];
              }
            }}
            parts={parts}
            preselectedPart={branchModalPreselectedPart}
            initialMode={branchModalInitMode}
            submitting={branchSubmitting}
            onSubmit={handleCreateRefSubmit}
            onSubmitComposed={
              v2Enabled
                ? async (req) => {
                    setBranchSubmitting(true);
                    try {
                      await handleUpsertBranchComposition(activeAssetId || selectedVariant?.id || '', req);
                      setBranchModalCommit(null);
                      setBranchModalInitMode('plain');
                      setBranchModalPreselectedPart(null);
                    } finally {
                      setBranchSubmitting(false);
                    }
                  }
                : undefined
            }
          />
        )}

        {branchSyncModal.open && (
          <BranchSyncModal
            open={branchSyncModal.open}
            initialTab={branchSyncModal.tab}
            onClose={() =>
              setBranchSyncModal((prev) => ({ ...prev, open: false, composition: null }))
            }
            assetId={activeAssetId || selectedVariant?.id || ''}
            assetName={selectedVariant?.name ?? ''}
            composition={branchSyncModal.composition}
            targetBranchName={branchSyncModal.targetBranchName}
            availableBaseBranches={(assetGraph?.refs ?? [])
              .filter((r) => r.kind === 'branch')
              .map((r) => r.name)}
            parts={parts}
            supportsBlendAssembly={offlineDemo || capabilities.supportsBlendAssembly !== false}
            onPreviewSync={handlePreviewBranchSync}
            onExecuteSync={handleExecuteBranchSync}
            onSaveComposition={async (req) => {
              await handleUpsertBranchComposition(activeAssetId || selectedVariant?.id || '', req);
            }}
            onDeleteComposition={handleDeleteBranchComposition}
          />
        )}

        {Boolean(downloadModalCommit) && (
          <DownloadModal
            open={Boolean(downloadModalCommit)}
            onClose={() => { downloadRequest.current++; setDownloadModalCommit(null); }}
            assetId={downloadGraph?.asset.id ?? activeAssetId}
            assetName={downloadGraph?.asset.name ?? selectedVariant?.name ?? ''}
            mediaCategory={downloadCategory}
            commit={downloadModalCommit}
            allCommits={downloadGraph?.commits ?? assetGraph?.commits ?? []}
            manifestFiles={manifestFiles}
            manifestLoading={manifestLoading}
            onRequestPlan={handleRequestDownloadPlan}
            onExecuteDownload={handleExecuteDownload}
          />
        )}

        {mergeOpen && (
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
        )}

        {compareOpen && (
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
            onOpenPreview3dCompare={
              v2Enabled ? (a, b) => void handleOpenPreview3dCompare(a, b) : undefined
            }
          />
        )}

        {preview3dOpen && (
          <Preview3DModal
            open={preview3dOpen}
            onClose={() => {
              previewRequest.current?.abort();
              setPreview3dLoading(false);
              setPreview3dSourcesLoading(false);
              setPreview3dData(null);
              setPreview3dSources(null);
              setPreview3dActiveTab(undefined);
              setPreview3dActiveShadowId(null);
              setPreview3dCommitId(null);
              setPreview3dOpen(false);
            }}
            titleSubtitle={preview3dSubtitle}
            data={preview3dData}
            loading={preview3dLoading}
            error={preview3dError}
            previewSources={preview3dSources}
            previewSourcesLoading={preview3dSourcesLoading}
            activeSourceTab={preview3dActiveTab}
            activeShadowId={preview3dActiveShadowId}
            onSelectSourceTab={(tab, shadow) => void handleSelectPreviewSourceTab(tab, shadow)}
            onGenerateGlb={preview3dCommitId ? handleGeneratePreviewGlb : undefined}
            generatingGlb={preview3dGeneratingGlb}
          />
        )}

        {Boolean(restoreTarget) && (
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
        )}

        {texturesOpen && (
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
        )}

        {exportOpen && (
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
        )}

        {settingsOpen && (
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
            offlineMode={offlineDemo}
            settingsLoaded={settingsLoaded}
            loadingSettings={settingsLoading}
            loadError={settingsLoadError}
            isNasServer={isNasServer}
            onReconnect={handleReconnect}
            onSave={handleSaveSettings}
            onVerifyVault={handleVerifyVault}
            onTestNas={handleTestNasConnection}
            onApplyRecommendedUploadMode={handleApplyRecommendedUploadMode}
            allowRemoteSaveWhenNasMode={isDesktopTauri}
            localRemoteConfigOverride={isDesktopTauri ? localRemoteConfig : undefined}
            onSaveRemoteDirect={isDesktopTauri ? handleSaveRemoteDirect : undefined}
            onSaveRemoteAndReconnect={isDesktopTauri ? handleSaveRemoteAndReconnect : undefined}
            onOpenDesktopUpdate={isDesktopTauri ? () => setDesktopUpdateOpen(true) : undefined}
            desktopUpdateAvailable={Boolean(desktopUpdateInfo?.updateAvailable)}
          />
        )}

        {isDesktopTauri && desktopUpdateOpen && (
          <DesktopUpdateModal
            open={desktopUpdateOpen}
            onClose={() => setDesktopUpdateOpen(false)}
            initialInfo={desktopUpdateInfo}
            onUpdateInfo={setDesktopUpdateInfo}
            onNotify={pushToast}
          />
        )}

        {compatOpen && (
          <CompatibilityModal
            open={compatOpen}
            onClose={() => setCompatOpen(false)}
            pmxChoices={compatPmxChoices}
            vmdChoices={compatVmdChoices}
            onPreview={handlePreviewCompatibility}
          />
        )}

        {pruneHistoryTarget && (
          <PruneHistoryModal
            open={Boolean(pruneHistoryTarget)}
            onClose={() => setPruneHistoryTarget(null)}
            assetId={pruneHistoryTarget.assetId}
            assetTitle={pruneHistoryTarget.assetTitle}
            versions={pruneHistoryTarget.versions}
            anchorVersionId={pruneHistoryTarget.anchorVersionId}
            onDeleteVersions={handleDeleteVersions}
            onCompleted={async (report) => {
              pushToast(
                'success',
                `已删除 ${report.deletedVersionIds.length} 个旧版本`,
                `实际释放 ${formatBytes(report.reclaimedBytes)}（回收 ${report.removedBlobs} 对象 / ${report.removedChunks} 分块）`,
              );
              pruneHistoryTarget.onAfterComplete?.();
              if (pruneHistoryTarget.isReference) {
                await loadReferences(false);
              } else if (selectedVariant) {
                await loadVariantDetail(selectedVariant);
              }
              await loadLibraryAndSettings(true);
              await loadStorageStats();
            }}
          />
        )}

        {deleteModelTarget && (
          <DeleteModelModal
            open={Boolean(deleteModelTarget)}
            onClose={() => setDeleteModelTarget(null)}
            variant={deleteModelTarget.variant}
            versionCount={deleteModelTarget.versionCount}
            sourceScopeLabel={deleteModelTarget.sourceScopeLabel}
            isRemoteNas={deleteModelTarget.isRemoteNas}
            onConfirmDelete={handleConfirmDeleteModel}
          />
        )}

        {accountSecurityOpen && (
          <AccountSecurityModal
            open={accountSecurityOpen}
            onClose={() => setAccountSecurityOpen(false)}
            status={authStatus}
            onChangePassword={handleAuthChangePassword}
            onRotateApiToken={handleRotateAuthApiToken}
            onRevokeApiToken={handleRevokeAuthApiToken}
            onRevokeOtherSessions={handleRevokeOtherSessions}
            onLogout={handleAuthLogout}
          />
        )}

        {clientDownloadOpen && (
          <ClientDownloadModal
            open={clientDownloadOpen}
            onClose={() => setClientDownloadOpen(false)}
            onNotify={pushToast}
          />
        )}
      </Suspense>

      <ToastHost toasts={toasts} onDismiss={dismissToast} />
    </div>
  );
}

export default App;
