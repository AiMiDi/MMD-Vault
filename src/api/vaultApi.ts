let demoDataPromise: Promise<typeof import('../data/demoData')> | null = null;
let wave3DemoDataPromise: Promise<typeof import('../data/wave3DemoData')> | null = null;

function loadDemoData() {
  return (demoDataPromise ??= import('../data/demoData'));
}

function loadWave3DemoData() {
  return (wave3DemoDataPromise ??= import('../data/wave3DemoData'));
}
import type {
  AppSettings,
  AssemblyConsistencyReport,
  AssemblyRecipeV1,
  AssetAvailability,
  AssetGraphResponse,
  AssetRecord,
  AssetRef,
  AudioInfoResponse,
  AudioPairingCandidate,
  AuthActionResponse,
  AuthChangePasswordRequest,
  AuthLoginRequest,
  AuthRotateApiTokenResponse,
  AuthSetupRequest,
  AuthStatusResponse,
  BatchAssignCategoryRequest,
  BindOrFetchWorkspaceRequest,
  BranchComposeMode,
  BranchCompositionListResponse,
  BranchCompositionSlotSummary,
  BranchCompositionSummary,
  BranchDriftStatus,
  BranchRole,
  BranchSlotSourceKind,
  BranchSlotTrackingMode,
  BranchSyncExecuteRequest,
  BranchSyncPreviewRequest,
  BranchSyncPreviewResponse,
  BranchSyncResult,
  BuildAssemblyRequest,
  BuildAssemblyResponse,
  CapabilitiesV2,
  CategoriesListResponse,
  CategoryRecord,
  CharacterNode,
  CommitManifestFile,
  CommitManifestResponse,
  CommitPreviewSourcesResponse,
  CommitSyncState,
  CompatibilityPreviewRequest,
  CompatibilityPreviewResponse,
  CreateAdaptationRequest,
  CreateAdaptationResponse,
  CreateCategoryRequest,
  CreateCommitV2Request,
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
  DownloadPlanEntry,
  DownloadPlanRequest,
  DownloadPlanResponse,
  ExecuteDownloadResponse,
  ExecuteRestoreV2Request,
  ExportReleaseRequest,
  ExportReleaseResponse,
  ExternalApp,
  ExtractPartRequest,
  ExtractPartResponse,
  FileAnalysisResponse,
  FileCounts,
  FileRole,
  GcV2Report,
  GenerateCommitPreviewGlbRequest,
  GeneratePreviewGlbResponse,
  GenerateThumbnailsResponse,
  GraphCommitNode,
  HealthInfo,
  ImportSavePointsResponse,
  IndexPartsRequest,
  IndexPartsResponse,
  JobStatusRecord,
  LibraryTreeResponse,
  MarkShadowSyncedRequest,
  MediaTracksResponse,
  MergeCommitRequest,
  MergeCommitResponse,
  MergePreviewResponse,
  NasPullRequest,
  NasPullResponse,
  NasPushResponse,
  NasPushStartResponse,
  NasTestResponse,
  OutboxEntry,
  PartItem,
  PartSlotDefinition,
  PartSlotRegistryResponse,
  PmxDiffReport,
  PmxQuickStats,
  Preview3dResponse,
  PreviewLinkedShadowItem,
  PreviewSourceBlendItem,
  PreviewSourceGlbMeta,
  PreviewSourcePmxItem,
  PreviewUpstreamSourceItem,
  PropagateSyncItemOutcome,
  PropagateSyncRequest,
  PropagateSyncResponse,
  RefKind,
  ReferenceImageDto,
  ReferenceListQuery,
  ReferenceListResponse,
  ReferenceSetDto,
  ReferenceVersionDetailDto,
  ReferenceVersionListResponse,
  ReferenceVersionSummaryDto,
  ResolveAssemblyRequest,
  ResolveAssemblyResponse,
  RestorePlanRequest,
  RestorePlanResponse,
  RestoreReferenceVersionRequest,
  RestoreVersionRequest,
  RestoreVersionResponse,
  SaveAssemblyRequest,
  SaveAssemblyResponse,
  SavedAssemblySlotSummary,
  SavedAssemblySummary,
  SaveMediaTracksRequest,
  SaveMediaTracksResponse,
  SavePointEntry,
  ScanSummary,
  SearchPartsQuery,
  SetAssetCategoriesRequest,
  ShelfEntry,
  SkinNode,
  StorageEstimateResponse,
  StorageStatsResponse,
  TextureItem,
  UpdateCategoryRequest,
  UpdatePartBindingRequest,
  UpdateReferenceRequest,
  UpdateReferenceVersionRequest,
  UploadReferenceImageOptions,
  UploadThumbnailResponse,
  UpsertBranchCompositionInput,
  VariantDetailResponse,
  VariantSummary,
  VaultStats,
  VaultVerifyResponse,
  VerifyAssemblyRequest,
  VersionCompareResponse,
  VersionFile,
  VersionRecord,
  WorkingCopyStatus,
  WorkspaceActionPlanRequest,
  WorkspaceActionPlanResponse,
  WorkspaceApplyPlanResponse,
  WorkspaceStatusResponse,
  WorkspaceSubmitRequest,
  WorkspaceSubmitResponse,
  WorkspaceSummary,
} from '../types/models';
import {
  DEFAULT_PART_SLOTS,
  ensurePartSlotRegistry,
  normalizePartSlotDefinition,
} from '../utils/partSlots';

declare global {
  interface Window {
    __TAURI_INTERNALS__?: {
      invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
    };
  }
}

export class ApiUnavailableError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'ApiUnavailableError';
  }
}

export class ApiHttpError extends Error {
  status: number;
  errorCode?: string;
  payload?: Record<string, unknown>;

  constructor(
    message: string,
    status: number,
    errorCode?: string,
    payload?: Record<string, unknown>,
  ) {
    super(message);
    this.name = 'ApiHttpError';
    this.status = status;
    this.errorCode = errorCode;
    this.payload = payload;
  }
}

export class HeadMovedError extends ApiHttpError {
  expectedHeadId: string | null;
  actualHeadId: string | null;

  constructor(
    message: string,
    expectedHeadId: string | null,
    actualHeadId: string | null,
    payload?: Record<string, unknown>,
  ) {
    super(message, 409, 'HEAD_MOVED', payload);
    this.name = 'HeadMovedError';
    this.expectedHeadId = expectedHeadId;
    this.actualHeadId = actualHeadId;
  }
}

export class AuthRequiredError extends ApiHttpError {
  needsSetup: boolean;

  constructor(message: string, errorCode?: string, payload?: Record<string, unknown>) {
    super(message, 401, errorCode ?? 'UNAUTHORIZED', payload);
    this.name = 'AuthRequiredError';
    this.needsSetup = errorCode === 'AUTH_SETUP_REQUIRED';
  }
}

export const V1_FALLBACK_CAPABILITIES: CapabilitiesV2 = {
  apiVersion: 1,
  storageLayouts: ['whole_blob'],
  supportsBranchGraph: false,
  supportsMerge: false,
  supportsRangeDownload: false,
  supportsZip64: false,
  workspaceWrite: false,
  chunkedRead: false,
  chunkedWrite: false,
  mmdAnalysis: 'none',
  supportsPartsIndex: false,
  supportsMediaStudio: false,
  supports3dPreview: false,
  supportsOutfitAssembly: false,
  supportsBlendAssembly: false,
  supportsReferences: false,
  supportsHistoryPrune: false,
  supportsCommitVerify: false,
  supportsBranchCompose: false,
  supportsCustomPartSlots: false,
  supportsAssemblyRecipes: false,
  supportsExactPmxRestore: false,
  supportsCompositionSync: false,
  supportsSkillHub: false,
  supportsRemoteMcp: false,
  supportsPlaceholderCommits: false,
  supportsEdgeMirror: false,
  supportsClientReleases: false,
  supportsNetSpeedtest: false,
};

export type DataSourceMode = 'local' | 'nas';

const DATA_SOURCE_STORAGE_KEY = 'mmd_vault_data_source';
const REMOTE_URL_STORAGE_KEY = 'mmd_vault_remote_url';
const REMOTE_TOKEN_STORAGE_KEY = 'mmd_vault_remote_token';
const REMOTE_CF_ID_STORAGE_KEY = 'mmd_vault_remote_cf_client_id';
const REMOTE_CF_SECRET_STORAGE_KEY = 'mmd_vault_remote_cf_client_secret';

let runtimeDataSource: DataSourceMode = (() => {
  if (typeof window === 'undefined') return 'local';
  try {
    return window.localStorage.getItem(DATA_SOURCE_STORAGE_KEY) === 'nas' ? 'nas' : 'local';
  } catch {
    return 'local';
  }
})();

let runtimeRemoteUrl = (() => {
  if (typeof window === 'undefined') return '';
  try {
    return (window.localStorage.getItem(REMOTE_URL_STORAGE_KEY) || '').trim().replace(/\/+$/, '');
  } catch {
    return '';
  }
})();

let runtimeRemoteToken = (() => {
  if (typeof window === 'undefined') return '';
  try {
    return (window.localStorage.getItem(REMOTE_TOKEN_STORAGE_KEY) || '').trim();
  } catch {
    return '';
  }
})();

let runtimeRemoteCfClientId = (() => {
  if (typeof window === 'undefined') return '';
  try {
    return (window.localStorage.getItem(REMOTE_CF_ID_STORAGE_KEY) || '').trim();
  } catch {
    return '';
  }
})();

let runtimeRemoteCfClientSecret = (() => {
  if (typeof window === 'undefined') return '';
  try {
    return (window.localStorage.getItem(REMOTE_CF_SECRET_STORAGE_KEY) || '').trim();
  } catch {
    return '';
  }
})();

export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && typeof window.__TAURI_INTERNALS__?.invoke === 'function';
}

export function getActiveDataSource(): DataSourceMode {
  return isTauriRuntime() ? runtimeDataSource : 'local';
}

export function hasPersistedDataSourceChoice(): boolean {
  if (typeof window === 'undefined') return false;
  try {
    return window.localStorage.getItem(DATA_SOURCE_STORAGE_KEY) !== null;
  } catch {
    return false;
  }
}

export function setActiveDataSource(mode: DataSourceMode): void {
  runtimeDataSource = mode === 'nas' ? 'nas' : 'local';
  if (typeof window !== 'undefined') {
    try {
      window.localStorage.setItem(DATA_SOURCE_STORAGE_KEY, runtimeDataSource);
    } catch {
      // ignore storage errors
    }
  }
}

export function setRemoteSourceConfig(
  url: string,
  token = '',
  cfAccessClientId?: string,
  cfAccessClientSecret?: string,
): void {
  runtimeRemoteUrl = url.trim().replace(/\/+$/, '');
  runtimeRemoteToken = token.trim();
  if (cfAccessClientId !== undefined) {
    runtimeRemoteCfClientId = cfAccessClientId.trim();
  }
  if (cfAccessClientSecret !== undefined) {
    runtimeRemoteCfClientSecret = cfAccessClientSecret.trim();
  }
  if (typeof window !== 'undefined') {
    try {
      if (runtimeRemoteUrl) {
        window.localStorage.setItem(REMOTE_URL_STORAGE_KEY, runtimeRemoteUrl);
      } else {
        window.localStorage.removeItem(REMOTE_URL_STORAGE_KEY);
      }
      if (runtimeRemoteToken) {
        window.localStorage.setItem(REMOTE_TOKEN_STORAGE_KEY, runtimeRemoteToken);
      } else {
        window.localStorage.removeItem(REMOTE_TOKEN_STORAGE_KEY);
      }
      if (cfAccessClientId !== undefined) {
        if (runtimeRemoteCfClientId) {
          window.localStorage.setItem(REMOTE_CF_ID_STORAGE_KEY, runtimeRemoteCfClientId);
        } else {
          window.localStorage.removeItem(REMOTE_CF_ID_STORAGE_KEY);
        }
      }
      if (cfAccessClientSecret !== undefined) {
        if (runtimeRemoteCfClientSecret) {
          window.localStorage.setItem(REMOTE_CF_SECRET_STORAGE_KEY, runtimeRemoteCfClientSecret);
        } else {
          window.localStorage.removeItem(REMOTE_CF_SECRET_STORAGE_KEY);
        }
      }
    } catch {
      // ignore storage errors
    }
  }
}

export function getRemoteSourceConfig(): {
  url: string;
  token: string;
  cfAccessClientId: string;
  cfAccessClientSecret: string;
} {
  return {
    url: runtimeRemoteUrl,
    token: runtimeRemoteToken,
    cfAccessClientId: runtimeRemoteCfClientId,
    cfAccessClientSecret: runtimeRemoteCfClientSecret,
  };
}

export function getActiveCfAccessHeaders(): Record<string, string> {
  if (!isUsingRemoteNasSource()) return {};
  const headers: Record<string, string> = {};
  if (runtimeRemoteCfClientId) {
    headers['CF-Access-Client-Id'] = runtimeRemoteCfClientId;
  }
  if (runtimeRemoteCfClientSecret) {
    headers['CF-Access-Client-Secret'] = runtimeRemoteCfClientSecret;
  }
  return headers;
}

export function isUsingRemoteNasSource(): boolean {
  return isTauriRuntime() && runtimeDataSource === 'nas' && runtimeRemoteUrl.length > 0;
}

const DEFAULT_LOCAL_DESKTOP_API_BASE_URL = 'http://127.0.0.1:17420';
let resolvedLocalDesktopApiBaseUrl = DEFAULT_LOCAL_DESKTOP_API_BASE_URL;
let initLocalDesktopBaseUrlPromise: Promise<string> | null = null;
let initLocalDesktopBaseUrlInvokeRef:
  | ((cmd: string, args?: Record<string, unknown>) => Promise<unknown>)
  | null = null;

function isValidLoopbackBaseUrl(raw: unknown): raw is string {
  if (typeof raw !== 'string') return false;
  const trimmed = raw.trim().replace(/\/+$/, '');
  const match = /^http:\/\/127\.0\.0\.1:(\d+)$/.exec(trimmed);
  if (!match) return false;
  const port = Number(match[1]);
  return Number.isInteger(port) && port >= 1 && port <= 65535;
}

export function resetDesktopLocalApiBaseUrlForTests(): void {
  resolvedLocalDesktopApiBaseUrl = DEFAULT_LOCAL_DESKTOP_API_BASE_URL;
  initLocalDesktopBaseUrlPromise = null;
  initLocalDesktopBaseUrlInvokeRef = null;
}

export function initDesktopLocalApiBaseUrl(): Promise<string> {
  const envBase = import.meta.env.VITE_API_BASE_URL as string | undefined;
  if (envBase && envBase.trim().length > 0) {
    return Promise.resolve(envBase.replace(/\/+$/, ''));
  }
  if (!isTauriRuntime()) {
    return Promise.resolve(DEFAULT_LOCAL_DESKTOP_API_BASE_URL);
  }
  const invokeFn = window.__TAURI_INTERNALS__!.invoke;
  if (initLocalDesktopBaseUrlPromise && initLocalDesktopBaseUrlInvokeRef === invokeFn) {
    return initLocalDesktopBaseUrlPromise;
  }
  initLocalDesktopBaseUrlInvokeRef = invokeFn;
  resolvedLocalDesktopApiBaseUrl = DEFAULT_LOCAL_DESKTOP_API_BASE_URL;
  initLocalDesktopBaseUrlPromise = (async () => {
    try {
      const raw = await invokeFn<string>('get_local_api_base_url', undefined);
      resolvedLocalDesktopApiBaseUrl = isValidLoopbackBaseUrl(raw)
        ? raw.trim().replace(/\/+$/, '')
        : DEFAULT_LOCAL_DESKTOP_API_BASE_URL;
    } catch {
      resolvedLocalDesktopApiBaseUrl = DEFAULT_LOCAL_DESKTOP_API_BASE_URL;
    }
    return resolvedLocalDesktopApiBaseUrl;
  })();
  return initLocalDesktopBaseUrlPromise;
}

export function getLocalDesktopApiBaseUrl(): string {
  const envBase = import.meta.env.VITE_API_BASE_URL as string | undefined;
  if (envBase && envBase.trim().length > 0) {
    return envBase.replace(/\/+$/, '');
  }
  return isTauriRuntime() ? resolvedLocalDesktopApiBaseUrl : DEFAULT_LOCAL_DESKTOP_API_BASE_URL;
}

export function getApiBaseUrl(): string {
  if (isUsingRemoteNasSource()) {
    return `${getLocalDesktopApiBaseUrl()}/api/v2/remote-proxy`;
  }
  const envBase = import.meta.env.VITE_API_BASE_URL as string | undefined;
  if (envBase && envBase.trim().length > 0) {
    return envBase.replace(/\/+$/, '');
  }
  if (isTauriRuntime()) {
    return getLocalDesktopApiBaseUrl();
  }
  return '';
}

export function getStoredWebApiToken(): string {
  if (typeof window === 'undefined') return '';
  try {
    return window.localStorage.getItem('model_vault_api_token') || '';
  } catch {
    return '';
  }
}

export function getActiveAuthToken(): string {
  if (isUsingRemoteNasSource()) {
    return runtimeRemoteToken || getStoredWebApiToken();
  }
  return getStoredWebApiToken();
}

export function setStoredWebApiToken(token: string): void {
  if (typeof window === 'undefined') return;
  try {
    const trimmed = token.trim();
    if (trimmed) {
      window.localStorage.setItem('model_vault_api_token', trimmed);
    } else {
      window.localStorage.removeItem('model_vault_api_token');
    }
  } catch {
    // ignore storage errors
  }
}

export function buildRawFileUrl(path: string | null | undefined): string | null {
  if (!path) return null;
  const trimmed = path.trim();
  if (!trimmed) return null;
  if (/^(https?:|data:|blob:)/i.test(trimmed)) return trimmed;
  const base = getApiBaseUrl();
  const token = getActiveAuthToken();
  // Relative API URLs (e.g. /api/blobs/<hash>) must NOT be double-wrapped into /api/files/raw
  if (trimmed.startsWith('/api/')) {
    const url = `${base}${trimmed}`;
    if (!token) return url;
    const sep = url.includes('?') ? '&' : '?';
    return `${url}${sep}token=${encodeURIComponent(token)}`;
  }
  const tokenParam = token ? `&token=${encodeURIComponent(token)}` : '';
  return `${base}/api/files/raw?path=${encodeURIComponent(trimmed)}${tokenParam}`;
}

export function buildBlobUrl(hash: string | null | undefined): string | null {
  if (!hash) return null;
  const base = getApiBaseUrl();
  const token = getActiveAuthToken();
  const tokenParam = token ? `?token=${encodeURIComponent(token)}` : '';
  return `${base}/api/blobs/${encodeURIComponent(hash)}${tokenParam}`;
}

export function buildCommitFileDownloadUrl(commitId: string, fileId: string): string {
  const base = getApiBaseUrl();
  const token = getActiveAuthToken();
  const tokenParam = token ? `?token=${encodeURIComponent(token)}` : '';
  return `${base}/api/v2/commits/${encodeURIComponent(commitId)}/files/${encodeURIComponent(fileId)}/content${tokenParam}`;
}

export function buildDownloadContentUrl(downloadIdOrUrl: string): string {
  const base = getApiBaseUrl();
  const token = getActiveAuthToken();
  const isFullOrApiPath =
    /^(https?:|\/api\/)/i.test(downloadIdOrUrl);
  const rawUrl = isFullOrApiPath
    ? downloadIdOrUrl.startsWith('http')
      ? downloadIdOrUrl
      : `${base}${downloadIdOrUrl}`
    : `${base}/api/v2/downloads/${encodeURIComponent(downloadIdOrUrl)}/content`;
  if (!token) return rawUrl;
  const sep = rawUrl.includes('?') ? '&' : '?';
  return `${rawUrl}${sep}token=${encodeURIComponent(token)}`;
}

/**
 * Auth-safe binary fetch for CAS blobs (e.g. `.glb` sidecars).
 * Sends `Authorization: Bearer <token>` and `X-Vault-Token` when configured
 * so WebGL GLB loading works on protected NAS/Tunnel endpoints without relying solely on cookies.
 */
export async function fetchBlobArrayBuffer(
  urlOrHash: string,
  opts?: { signal?: AbortSignal; maxBytes?: number },
): Promise<ArrayBuffer> {
  const trimmed = urlOrHash.trim();
  if (!trimmed) {
    throw new Error('缺少有效的 GLB 资源地址或哈希');
  }
  if (isTauriRuntime()) {
    await initDesktopLocalApiBaseUrl();
  }
  const isHash = /^[0-9a-f]{64}$/i.test(trimmed);
  const base = getApiBaseUrl();
  let url: string;
  if (isHash) {
    url = `${base}/api/blobs/${encodeURIComponent(trimmed)}`;
  } else if (/^(https?:|data:|blob:)/i.test(trimmed)) {
    url = trimmed;
  } else if (trimmed.startsWith('/api/')) {
    url = `${base}${trimmed}`;
  } else {
    url = buildRawFileUrl(trimmed) ?? trimmed;
  }

  const token = getActiveAuthToken();
  const headers: Record<string, string> = { ...getActiveCfAccessHeaders() };
  if (token) {
    headers['Authorization'] = `Bearer ${token}`;
    headers['X-Vault-Token'] = token;
  }

  const response = await fetch(url, {
    method: 'GET',
    credentials: 'same-origin',
    headers: Object.keys(headers).length > 0 ? headers : undefined,
    signal: opts?.signal,
  });
  if (!response.ok) {
    throw new ApiHttpError(`下载预览资源失败 (HTTP ${response.status})`, response.status);
  }
  const maxBytes = opts?.maxBytes ?? 128 * 1024 * 1024;
  const contentLen = Number(response.headers.get('content-length') || '0');
  if (contentLen > maxBytes) {
    await response.body?.cancel();
    throw new Error(`预览 GLB 文件超过大小上限 (${Math.round(maxBytes / 1024 / 1024)} MiB)`);
  }
  const buf = await response.arrayBuffer();
  if (buf.byteLength > maxBytes) {
    throw new Error(`预览 GLB 文件超过大小上限 (${Math.round(maxBytes / 1024 / 1024)} MiB)`);
  }
  return buf;
}

function isMissingTauriCommandError(err: unknown, tauriCmd: string): boolean {
  const msg = (
    err instanceof Error
      ? err.message
      : typeof err === 'string'
        ? err
        : err && typeof err === 'object' && 'message' in err
          ? String((err as { message: unknown }).message)
          : String(err ?? '')
  ).toLowerCase();
  if (!msg) return false;
  const escaped = tauriCmd.toLowerCase().replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  return (
    new RegExp(`command\\s+['"\`]?${escaped}['"\`]?\\s+not found`).test(msg) ||
    msg.includes('command not found') ||
    msg.includes('unknown command') ||
    msg.includes('unregistered command')
  );
}

function toBackendError(err: unknown): Error {
  if (err instanceof Error) return err;
  if (typeof err === 'string') return new Error(err);
  if (
    err &&
    typeof err === 'object' &&
    'message' in err &&
    typeof (err as { message: unknown }).message === 'string'
  ) {
    return new Error((err as { message: string }).message);
  }
  return new Error(String(err));
}

async function callBackend<T>(
  tauriCmd: string,
  tauriArgs: Record<string, unknown> | undefined,
  httpMethod: 'GET' | 'POST' | 'PUT' | 'PATCH' | 'DELETE',
  httpPath: string,
  httpBody?: unknown,
): Promise<T> {
  if (isTauriRuntime() && !isUsingRemoteNasSource()) {
    try {
      return await window.__TAURI_INTERNALS__!.invoke<T>(tauriCmd, tauriArgs);
    } catch (err) {
      if (httpMethod === 'DELETE' && !isMissingTauriCommandError(err, tauriCmd)) {
        throw toBackendError(err);
      }
      // Fallback to local HTTP API if command is not registered yet or running hybrid
      console.warn(`[vaultApi] Tauri invoke "${tauriCmd}" failed, falling back to HTTP:`, err);
    }
  }

  if (isTauriRuntime()) {
    await initDesktopLocalApiBaseUrl();
  }
  const url = `${getApiBaseUrl()}${httpPath}`;
  const headers: Record<string, string> = { ...getActiveCfAccessHeaders() };
  if (httpBody !== undefined) {
    headers['Content-Type'] = 'application/json';
  }
  const webToken = getActiveAuthToken();
  if (webToken) {
    headers['Authorization'] = `Bearer ${webToken}`;
    headers['X-Vault-Token'] = webToken;
  }
  let response: Response;
  try {
    response = await fetch(url, {
      method: httpMethod,
      cache: 'no-store',
      credentials: 'same-origin',
      headers: Object.keys(headers).length > 0 ? headers : undefined,
      body: httpBody !== undefined ? JSON.stringify(httpBody) : undefined,
    });
  } catch (err) {
    throw new ApiUnavailableError(
      err instanceof Error
        ? err.message
        : `无法连接到本地后端服务 (${getLocalDesktopApiBaseUrl().replace(/^https?:\/\//, '')})`,
    );
  }

  if (response.status === 502 || response.status === 503 || response.status === 504) {
    throw new ApiUnavailableError(`本地后端服务暂未就绪 (HTTP ${response.status})`);
  }

  if (!response.ok) {
    const rawText = await response.text().catch(() => '');
    const ct = response.headers.get('content-type') || '';
    // Vite dev/preview proxy returns HTTP 500 with an empty non-JSON body on ECONNREFUSED
    if (
      response.status === 500 &&
      !ct.includes('application/json') &&
      rawText.trim().length === 0
    ) {
      throw new ApiUnavailableError(
        `无法连接到本地后端服务 (${getLocalDesktopApiBaseUrl().replace(/^https?:\/\//, '')})`,
      );
    }
    let message = `请求失败 (HTTP ${response.status})`;
    let errorCode: string | undefined;
    let parsedObj: Record<string, unknown> | undefined;
    try {
      const parsed = JSON.parse(rawText) as Record<string, unknown>;
      parsedObj = parsed;
      errorCode =
        typeof parsed.errorCode === 'string'
          ? parsed.errorCode
          : typeof parsed.code === 'string'
            ? parsed.code
            : undefined;
      message =
        (typeof parsed.message === 'string' && parsed.message) ||
        (typeof parsed.error === 'string' && parsed.error) ||
        message;
    } catch {
      if (rawText.trim().length > 0 && rawText.length < 300) {
        message = rawText.trim();
      }
    }
    if (response.status === 401) {
      throw new AuthRequiredError(message, errorCode, parsedObj);
    }
    if (response.status === 409 && (errorCode === 'HEAD_MOVED' || parsedObj?.actualHeadId !== undefined)) {
      throw new HeadMovedError(
        message,
        parsedObj?.expectedHeadId ? String(parsedObj.expectedHeadId) : null,
        parsedObj?.actualHeadId ? String(parsedObj.actualHeadId) : null,
        parsedObj,
      );
    }
    throw new ApiHttpError(message, response.status, errorCode, parsedObj);
  }

  const contentType = response.headers.get('content-type') || '';
  if (response.status === 204 || !contentType.includes('application/json')) {
    return undefined as unknown as T;
  }
  return (await response.json()) as T;
}

function normalizeAuthStatus(raw: Record<string, unknown>): AuthStatusResponse {
  return {
    authRequired: Boolean(raw.authRequired),
    authenticated: Boolean(raw.authenticated),
    authMethod: String(raw.authMethod ?? 'none'),
    lanBypass: Boolean(raw.lanBypass),
    needsSetup: Boolean(raw.needsSetup),
    setupRequiresApiToken: Boolean(raw.setupRequiresApiToken),
    username: raw.username ? String(raw.username) : null,
    hasPasswordAccount: Boolean(raw.hasPasswordAccount),
    hasApiToken: Boolean(raw.hasApiToken),
    hasEnvApiToken: Boolean(raw.hasEnvApiToken),
    hasDbApiToken: Boolean(raw.hasDbApiToken),
    dbApiTokenPrefix: raw.dbApiTokenPrefix ? String(raw.dbApiTokenPrefix) : null,
    activeSessions: Number(raw.activeSessions ?? 0),
    mode: String(raw.mode ?? 'unknown'),
  };
}

// ---------- Normalizers (keep UI resilient to subtle backend schema extensions) ----------

function emptyFileCounts(): FileCounts {
  return { blend: 0, pmx: 0, texture: 0, md: 0, vmd: 0, thumbnail: 0, other: 0 };
}

function normalizePmxStats(raw: unknown): PmxQuickStats | null {
  if (!raw) return null;
  if (typeof raw === 'string') {
    try {
      return normalizePmxStats(JSON.parse(raw));
    } catch {
      return null;
    }
  }
  if (typeof raw !== 'object') return null;
  const o = raw as Record<string, unknown>;
  const vertexCount = Number(o.vertexCount ?? o.vertices ?? 0);
  const materialCount = Number(o.materialCount ?? o.materials ?? 0);
  const boneCount = Number(o.boneCount ?? o.bones ?? 0);
  const morphCount = Number(o.morphCount ?? o.morphs ?? 0);
  const rigidBodyCount = Number(o.rigidBodyCount ?? o.rigidBodies ?? 0);
  const jointCount = Number(o.jointCount ?? o.joints ?? 0);
  const textureCount = Number(o.textureCount ?? o.textures ?? 0);
  if (
    vertexCount === 0 &&
    materialCount === 0 &&
    boneCount === 0 &&
    rigidBodyCount === 0 &&
    jointCount === 0
  ) {
    return null;
  }
  return {
    vertexCount,
    materialCount,
    boneCount,
    morphCount,
    rigidBodyCount,
    jointCount,
    textureCount,
  };
}

function normalizeTags(raw: unknown): string[] {
  if (Array.isArray(raw)) return raw.map(String).filter(Boolean);
  if (typeof raw === 'string' && raw.trim()) {
    try {
      const parsed = JSON.parse(raw);
      if (Array.isArray(parsed)) return parsed.map(String).filter(Boolean);
    } catch {
      return raw
        .split(/[,，\s]+/)
        .map((s) => s.trim())
        .filter(Boolean);
    }
  }
  return [];
}

function normalizeFileCounts(raw: unknown): FileCounts {
  const counts = emptyFileCounts();
  if (!raw || typeof raw !== 'object') return counts;
  const o = raw as Record<string, unknown>;
  counts.blend = Number(o.blend ?? 0);
  counts.pmx = Number(o.pmx ?? 0);
  counts.texture = Number(o.texture ?? o.textures ?? 0);
  counts.md = Number(o.md ?? 0);
  counts.vmd = Number(o.vmd ?? 0);
  counts.thumbnail = Number(o.thumbnail ?? o.thumbnails ?? 0);
  counts.other = Number(o.other ?? 0);
  return counts;
}

function normalizeVariant(
  raw: Record<string, unknown>,
  characterId: string,
  characterName: string,
  skinId: string,
  skinName: string,
): VariantSummary {
  const pmxStats = normalizePmxStats(raw.pmxStats ?? raw.pmxStatsJson);
  const fileCounts = normalizeFileCounts(raw.fileCounts);
  const savePointsCount = Number(raw.savePointsCount ?? raw.savepointsCount ?? 0);
  const versionCount = Number(raw.versionCount ?? 0);
  const rawAvail = raw.availability ? String(raw.availability).toLowerCase() : '';
  const sourceExists =
    typeof raw.sourceExists === 'boolean' ? raw.sourceExists : undefined;
  const availability: AssetAvailability =
    rawAvail === 'archived' || rawAvail === 'scanned_only' || rawAvail === 'source_offline'
      ? (rawAvail as AssetAvailability)
      : versionCount > 0
        ? sourceExists === false
          ? 'source_offline'
          : 'archived'
        : 'scanned_only';

  const thumbnailPath = raw.thumbnailPath ? String(raw.thumbnailPath) : null;
  const secondaryThumbnailPath = raw.secondaryThumbnailPath
    ? String(raw.secondaryThumbnailPath)
    : null;
  const explicitPreviews = Array.isArray(raw.previewImages)
    ? raw.previewImages.map(String).filter((s) => s.trim().length > 0)
    : [];
  const fallbackPreviews = [thumbnailPath, secondaryThumbnailPath].filter(
    (s): s is string => Boolean(s && s.trim().length > 0),
  );
  const previewImages = Array.from(
    new Set(explicitPreviews.length > 0 ? explicitPreviews : fallbackPreviews),
  );

  return {
    id: String(raw.id ?? ''),
    assetId: raw.assetId ? String(raw.assetId) : undefined,
    skinId: String(raw.skinId ?? skinId),
    characterId: String(raw.characterId ?? characterId),
    characterName: String(raw.characterName ?? characterName),
    skinName: String(raw.skinName ?? skinName),
    name: String(raw.name ?? '未命名变体'),
    workDir: String(raw.workDir ?? ''),
    activeVersionId: raw.activeVersionId ? String(raw.activeVersionId) : null,
    currentVersionLabel: raw.currentVersionLabel ? String(raw.currentVersionLabel) : null,
    isRelease: Boolean(raw.isRelease ?? false),
    versionCount,
    savePointsCount,
    hasSavePoints: Boolean(raw.hasSavePoints ?? savePointsCount > 0),
    thumbnailPath,
    secondaryThumbnailPath,
    previewImages,
    tags: normalizeTags(raw.tags ?? raw.tagsJson),
    pmxStats,
    fileCounts,
    latestMessage: raw.latestMessage ? String(raw.latestMessage) : null,
    availability,
    sourceExists,
    createdAt: String(raw.createdAt ?? new Date().toISOString()),
    updatedAt: String(raw.updatedAt ?? raw.createdAt ?? new Date().toISOString()),
  };
}

function normalizeLibrary(raw: Record<string, unknown>): LibraryTreeResponse {
  const rawChars = Array.isArray(raw.characters) ? raw.characters : [];
  let totalVariants = 0;
  let totalVersions = 0;

  const characters: CharacterNode[] = rawChars.map((c) => {
    const co = c as Record<string, unknown>;
    const charId = String(co.id ?? '');
    const charName = String(co.name ?? '未命名角色');
    const rawSkins = Array.isArray(co.skins) ? co.skins : [];

    const skins: SkinNode[] = rawSkins.map((s) => {
      const so = s as Record<string, unknown>;
      const skinId = String(so.id ?? '');
      const skinName = String(so.name ?? '默认');
      const rawVars = Array.isArray(so.variants) ? so.variants : [];
      const variants = rawVars.map((v) => {
        const norm = normalizeVariant(
          v as Record<string, unknown>,
          charId,
          charName,
          skinId,
          skinName,
        );
        totalVariants += 1;
        totalVersions += norm.versionCount;
        return norm;
      });
      return {
        id: skinId,
        characterId: String(so.characterId ?? charId),
        name: skinName,
        description: so.description ? String(so.description) : null,
        sortOrder: Number(so.sortOrder ?? 0),
        variants,
      };
    });

    return {
      id: charId,
      name: charName,
      sortOrder: Number(co.sortOrder ?? 0),
      notes: co.notes ? String(co.notes) : null,
      coverPath: co.coverPath ? String(co.coverPath) : null,
      createdAt: String(co.createdAt ?? new Date().toISOString()),
      updatedAt: String(co.updatedAt ?? co.createdAt ?? new Date().toISOString()),
      skins,
    };
  });

  const rawStats = (raw.stats ?? {}) as Record<string, unknown>;
  const totalLogicalBytes = Number(rawStats.totalLogicalBytes ?? 0);
  const totalStoredBytes = Number(rawStats.totalStoredBytes ?? 0);
  const savedBytes = Number(
    rawStats.savedBytes ?? Math.max(0, totalLogicalBytes - totalStoredBytes),
  );
  const dedupRatio = Number(
    rawStats.dedupRatio ??
      (totalLogicalBytes > 0 ? savedBytes / totalLogicalBytes : 0),
  );

  const stats: VaultStats = {
    totalCharacters: Number(rawStats.totalCharacters ?? characters.length),
    totalVariants: Number(rawStats.totalVariants ?? totalVariants),
    totalVersions: Number(rawStats.totalVersions ?? totalVersions),
    totalBlobs: Number(rawStats.totalBlobs ?? 0),
    totalLogicalBytes,
    totalStoredBytes,
    savedBytes,
    dedupRatio,
  };

  return { characters, stats };
}

function normalizeCommitSyncState(raw: unknown): CommitSyncState {
  const value = String(raw ?? 'complete').toLowerCase();
  if (value === 'placeholder' || value === 'uploading' || value === 'remote_stub') {
    return value;
  }
  return 'complete';
}

function normalizeVersion(raw: Record<string, unknown>): VersionRecord {
  const sourceRaw = String(raw.sourceType ?? 'snapshot').toLowerCase();
  const sourceType =
    sourceRaw === 'savepoints' || sourceRaw === 'import' ? sourceRaw : 'snapshot';
  const syncState =
    raw.syncState !== undefined ? normalizeCommitSyncState(raw.syncState) : undefined;
  return {
    id: String(raw.id ?? ''),
    variantId: String(raw.variantId ?? ''),
    parentVersionId: raw.parentVersionId ? String(raw.parentVersionId) : null,
    branchName: String(raw.branchName ?? 'main'),
    versionLabel: String(raw.versionLabel ?? 'v1.0'),
    message: String(raw.message ?? ''),
    isRelease: Boolean(raw.isRelease ?? false),
    sourceType,
    sourceRef: raw.sourceRef ? String(raw.sourceRef) : null,
    thumbnailPath: raw.thumbnailPath ? String(raw.thumbnailPath) : null,
    totalRawSize: Number(raw.totalRawSize ?? 0),
    totalStoredSize: Number(raw.totalStoredSize ?? 0),
    fileCount: Number(raw.fileCount ?? 0),
    pmxStats: normalizePmxStats(raw.pmxStats ?? raw.pmxStatsJson),
    syncState,
    originNodeId: raw.originNodeId ? String(raw.originNodeId) : undefined,
    originNodeName: raw.originNodeName ? String(raw.originNodeName) : undefined,
    uploadedFiles: raw.uploadedFiles !== undefined ? Number(raw.uploadedFiles) : undefined,
    totalFiles: raw.totalFiles !== undefined ? Number(raw.totalFiles) : undefined,
    uploadedBytes: raw.uploadedBytes !== undefined ? Number(raw.uploadedBytes) : undefined,
    totalBytes: raw.totalBytes !== undefined ? Number(raw.totalBytes) : undefined,
    syncUpdatedAt: raw.syncUpdatedAt ? String(raw.syncUpdatedAt) : undefined,
    createdAt: String(raw.createdAt ?? new Date().toISOString()),
  };
}

function normalizeFile(raw: Record<string, unknown>, idx: number): VersionFile {
  const roleRaw = String(raw.role ?? 'other').toLowerCase() as FileRole;
  const validRoles: FileRole[] = [
    'blend',
    'pmx',
    'texture',
    'md',
    'vmd',
    'thumbnail',
    'other',
  ];
  const role: FileRole = validRoles.includes(roleRaw) ? roleRaw : 'other';
  return {
    id: String(raw.id ?? `file-${idx}-${raw.relPath ?? ''}`),
    versionId: raw.versionId ? String(raw.versionId) : null,
    relPath: String(raw.relPath ?? ''),
    absSourcePath: raw.absSourcePath ? String(raw.absSourcePath) : null,
    role,
    blake3Hash: raw.blake3Hash ? String(raw.blake3Hash) : null,
    rawSize: Number(raw.rawSize ?? raw.sizeBytes ?? 0),
    storedSize: Number(raw.storedSize ?? raw.rawSize ?? 0),
    mtime: raw.mtime != null ? String(raw.mtime) : null,
  };
}

function normalizeVariantDetail(
  raw: Record<string, unknown>,
  fallbackVariant?: VariantSummary,
): VariantDetailResponse {
  const rawVariant = (raw.variant ?? {}) as Record<string, unknown>;
  const variant = normalizeVariant(
    rawVariant,
    fallbackVariant?.characterId ?? String(rawVariant.characterId ?? ''),
    fallbackVariant?.characterName ?? String(rawVariant.characterName ?? ''),
    fallbackVariant?.skinId ?? String(rawVariant.skinId ?? ''),
    fallbackVariant?.skinName ?? String(rawVariant.skinName ?? ''),
  );

  const versions = Array.isArray(raw.versions)
    ? raw.versions.map((v) => normalizeVersion(v as Record<string, unknown>))
    : [];
  const currentFiles = Array.isArray(raw.currentFiles)
    ? raw.currentFiles.map((f, i) => normalizeFile(f as Record<string, unknown>, i))
    : [];
  const workingFiles = Array.isArray(raw.workingFiles)
    ? raw.workingFiles.map((f, i) => normalizeFile(f as Record<string, unknown>, i))
    : [];
  const savePoints: SavePointEntry[] = Array.isArray(raw.savePoints)
    ? raw.savePoints.map((sp) => {
        const o = sp as Record<string, unknown>;
        return {
          id: String(o.id ?? ''),
          blendPath: String(o.blendPath ?? ''),
          snapshotPath: String(o.snapshotPath ?? ''),
          versionLabel: String(o.versionLabel ?? ''),
          message: String(o.message ?? ''),
          timestamp: String(o.timestamp ?? ''),
          thumbnailPath: o.thumbnailPath ? String(o.thumbnailPath) : null,
          sizeBytes: Number(o.sizeBytes ?? 0),
        };
      })
    : [];

  // Backfill file counts if backend didn't embed them on variant summary
  const fileSource = currentFiles.length > 0 ? currentFiles : workingFiles;
  if (
    fileSource.length > 0 &&
    variant.fileCounts.blend === 0 &&
    variant.fileCounts.pmx === 0 &&
    variant.fileCounts.texture === 0 &&
    variant.fileCounts.md === 0 &&
    variant.fileCounts.vmd === 0
  ) {
    const counts = emptyFileCounts();
    for (const f of fileSource) {
      counts[f.role] += 1;
    }
    variant.fileCounts = counts;
  }

  return { variant, versions, currentFiles, workingFiles, savePoints };
}

// ---------- Public API Client ----------

export const vaultApi = {
  async getLibrary(): Promise<LibraryTreeResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'get_library_tree',
      undefined,
      'GET',
      '/api/library',
    );
    return normalizeLibrary(data);
  },

  async scanWorkspace(): Promise<ScanSummary> {
    const data = await callBackend<Record<string, unknown>>(
      'scan_workspace',
      undefined,
      'POST',
      '/api/scan',
      {},
    );
    return {
      charactersFound: Number(data.charactersFound ?? 0),
      skinsFound: Number(data.skinsFound ?? 0),
      variantsFound: Number(data.variantsFound ?? 0),
      newVariants: Number(data.newVariants ?? 0),
      updatedVariants: Number(data.updatedVariants ?? 0),
      savePointsDetected: Number(data.savePointsDetected ?? 0),
      filesIndexed: Number(data.filesIndexed ?? 0),
      durationMs: Number(data.durationMs ?? 0),
      warnings: Array.isArray(data.warnings) ? data.warnings.map(String) : [],
    };
  },

  async getVariantDetail(
    variantId: string,
    fallbackVariant?: VariantSummary,
  ): Promise<VariantDetailResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'get_variant_detail',
      { variantId },
      'GET',
      `/api/variants/${encodeURIComponent(variantId)}`,
    );
    return normalizeVariantDetail(data, fallbackVariant);
  },

  async createVersion(
    variantId: string,
    payload: CreateVersionRequest,
  ): Promise<VersionRecord> {
    const data = await callBackend<Record<string, unknown>>(
      'create_version',
      { variantId, request: payload },
      'POST',
      `/api/variants/${encodeURIComponent(variantId)}/versions`,
      payload,
    );
    return normalizeVersion((data.version as Record<string, unknown>) ?? data);
  },

  async restoreVersion(
    versionId: string,
    payload: RestoreVersionRequest,
  ): Promise<RestoreVersionResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'restore_version',
      { versionId, request: payload },
      'POST',
      `/api/versions/${encodeURIComponent(versionId)}/restore`,
      payload,
    );
    return {
      restoredFiles: Number(data.restoredFiles ?? 0),
      targetDir: String(data.targetDir ?? ''),
      safetyBackupVersionId: data.safetyBackupVersionId
        ? String(data.safetyBackupVersionId)
        : null,
      safetyBackupLabel: data.safetyBackupLabel ? String(data.safetyBackupLabel) : null,
    };
  },

  async setVersionRelease(versionId: string, isRelease: boolean): Promise<VersionRecord> {
    const data = await callBackend<Record<string, unknown>>(
      'set_version_release',
      { versionId, isRelease },
      'PATCH',
      `/api/versions/${encodeURIComponent(versionId)}/release`,
      { isRelease },
    );
    return normalizeVersion((data.version as Record<string, unknown>) ?? data);
  },

  async compareVersions(
    fromVersionId: string,
    toVersionId: string,
  ): Promise<VersionCompareResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'compare_versions',
      { fromVersionId, toVersionId },
      'POST',
      '/api/versions/compare',
      { fromVersionId, toVersionId },
    );
    const fileDiffs = Array.isArray(data.fileDiffs)
      ? (data.fileDiffs as VersionCompareResponse['fileDiffs'])
      : [];
    const computedSummary = {
      added: fileDiffs.filter((f) => f.status === 'added').length,
      removed: fileDiffs.filter((f) => f.status === 'removed').length,
      modified: fileDiffs.filter((f) => f.status === 'modified').length,
      unchanged: fileDiffs.filter((f) => f.status === 'unchanged').length,
    };
    return {
      fromVersion: normalizeVersion((data.fromVersion ?? {}) as Record<string, unknown>),
      toVersion: normalizeVersion((data.toVersion ?? {}) as Record<string, unknown>),
      pmxDiff: (data.pmxDiff as PmxDiffReport | null) ?? null,
      fileDiffs,
      summary: (data.summary as VersionCompareResponse['summary']) ?? computedSummary,
    };
  },

  async getVersionTextures(versionId: string): Promise<TextureItem[]> {
    const data = await callBackend<unknown>(
      'get_version_textures',
      { versionId },
      'GET',
      `/api/versions/${encodeURIComponent(versionId)}/textures`,
    );
    const list = Array.isArray(data)
      ? data
      : Array.isArray((data as Record<string, unknown>)?.textures)
        ? ((data as Record<string, unknown>).textures as unknown[])
        : [];
    return list.map((item) => {
      const o = item as Record<string, unknown>;
      return {
        relPath: String(o.relPath ?? ''),
        absSourcePath: o.absSourcePath ? String(o.absSourcePath) : null,
        blake3Hash: o.blake3Hash ? String(o.blake3Hash) : null,
        rawSize: Number(o.rawSize ?? 0),
        width: o.width != null ? Number(o.width) : null,
        height: o.height != null ? Number(o.height) : null,
        format: o.format ? String(o.format) : null,
      };
    });
  },

  async importSavePoints(variantId: string): Promise<ImportSavePointsResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'import_savepoints',
      { variantId },
      'POST',
      `/api/variants/${encodeURIComponent(variantId)}/import-savepoints`,
      {},
    );
    return {
      importedCount: Number(data.importedCount ?? 0),
      skippedCount: Number(data.skippedCount ?? 0),
      versions: Array.isArray(data.versions)
        ? data.versions.map((v) => normalizeVersion(v as Record<string, unknown>))
        : [],
    };
  },

  async launchExternalApp(
    app: ExternalApp,
    targetPath: string,
  ): Promise<{ launched: boolean; message?: string }> {
    const data = await callBackend<Record<string, unknown> | undefined>(
      'launch_external_app',
      { app, targetPath },
      'POST',
      '/api/launch',
      { app, targetPath },
    );
    return {
      launched: data?.launched !== false,
      message: data?.message ? String(data.message) : undefined,
    };
  },

  async exportReleasePackage(
    versionId: string,
    payload: ExportReleaseRequest,
  ): Promise<ExportReleaseResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'export_release_package',
      { versionId, request: payload },
      'POST',
      `/api/versions/${encodeURIComponent(versionId)}/export`,
      payload,
    );
    return {
      outputPath: String(data.outputPath ?? payload.outputDir),
      fileCount: Number(data.fileCount ?? 0),
      totalBytes: Number(data.totalBytes ?? 0),
      isZip: Boolean(data.isZip ?? payload.asZip),
    };
  },

  async getLocalSettingsDirect(): Promise<AppSettings | null> {
    if (!isTauriRuntime()) return null;
    try {
      const data = await window.__TAURI_INTERNALS__!.invoke<Record<string, unknown>>(
        'get_settings',
        undefined,
      );
      return {
        workspaceRoot: String(data.workspaceRoot ?? ''),
        vaultRoot: String(data.vaultRoot ?? ''),
        blenderPath: String(data.blenderPath ?? ''),
        pmxEditorPath: String(data.pmxEditorPath ?? ''),
        mdPath: String(data.mdPath ?? ''),
        pythonPath: String(data.pythonPath ?? ''),
        autoSafetyBackup: data.autoSafetyBackup !== false,
        autoGenerateThumbnails: data.autoGenerateThumbnails !== false,
        remoteVaultUrl: String(data.remoteVaultUrl ?? ''),
        remoteApiToken: String(data.remoteApiToken ?? ''),
        autoPushToNas: Boolean(data.autoPushToNas ?? false),
        extra:
          data.extra && typeof data.extra === 'object'
            ? (data.extra as Record<string, string>)
            : {},
      };
    } catch {
      return null;
    }
  },

  async updateLocalSettingsDirect(partial: Partial<AppSettings>): Promise<AppSettings | null> {
    if (!isTauriRuntime()) return null;
    const current = await this.getLocalSettingsDirect();
    const base: AppSettings = current ?? {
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
    const merged: AppSettings = {
      ...base,
      ...partial,
      extra: {
        ...(base.extra ?? {}),
        ...(partial.extra ?? {}),
      },
    };
    const data = await window.__TAURI_INTERNALS__!.invoke<Record<string, unknown>>(
      'update_settings',
      { settings: merged },
    );
    return {
      workspaceRoot: String(data?.workspaceRoot ?? merged.workspaceRoot),
      vaultRoot: String(data?.vaultRoot ?? merged.vaultRoot),
      blenderPath: String(data?.blenderPath ?? merged.blenderPath),
      pmxEditorPath: String(data?.pmxEditorPath ?? merged.pmxEditorPath),
      mdPath: String(data?.mdPath ?? merged.mdPath),
      pythonPath: String(data?.pythonPath ?? merged.pythonPath),
      autoSafetyBackup: data?.autoSafetyBackup !== false,
      autoGenerateThumbnails: data?.autoGenerateThumbnails !== false,
      remoteVaultUrl: String(data?.remoteVaultUrl ?? merged.remoteVaultUrl ?? ''),
      remoteApiToken: String(data?.remoteApiToken ?? merged.remoteApiToken ?? ''),
      autoPushToNas: Boolean(data?.autoPushToNas ?? merged.autoPushToNas ?? false),
      extra:
        data?.extra && typeof data.extra === 'object'
          ? (data.extra as Record<string, string>)
          : merged.extra ?? {},
    };
  },

  async getSettings(): Promise<AppSettings> {
    const data = await callBackend<Record<string, unknown>>(
      'get_settings',
      undefined,
      'GET',
      '/api/settings',
    );
    return {
      workspaceRoot: String(data.workspaceRoot ?? ''),
      vaultRoot: String(data.vaultRoot ?? ''),
      blenderPath: String(data.blenderPath ?? ''),
      pmxEditorPath: String(data.pmxEditorPath ?? ''),
      mdPath: String(data.mdPath ?? ''),
      pythonPath: String(data.pythonPath ?? ''),
      autoSafetyBackup: data.autoSafetyBackup !== false,
      autoGenerateThumbnails: data.autoGenerateThumbnails !== false,
      remoteVaultUrl: String(data.remoteVaultUrl ?? ''),
      remoteApiToken: String(data.remoteApiToken ?? ''),
      autoPushToNas: Boolean(data.autoPushToNas ?? false),
      extra:
        data.extra && typeof data.extra === 'object'
          ? (data.extra as Record<string, string>)
          : {},
    };
  },

  async updateSettings(settings: AppSettings): Promise<AppSettings> {
    const data = await callBackend<Record<string, unknown>>(
      'update_settings',
      { settings },
      'PUT',
      '/api/settings',
      settings,
    );
    return {
      workspaceRoot: String(data?.workspaceRoot ?? settings.workspaceRoot),
      vaultRoot: String(data?.vaultRoot ?? settings.vaultRoot),
      blenderPath: String(data?.blenderPath ?? settings.blenderPath),
      pmxEditorPath: String(data?.pmxEditorPath ?? settings.pmxEditorPath),
      mdPath: String(data?.mdPath ?? settings.mdPath),
      pythonPath: String(data?.pythonPath ?? settings.pythonPath),
      autoSafetyBackup: data?.autoSafetyBackup !== false,
      autoGenerateThumbnails: data?.autoGenerateThumbnails !== false,
      remoteVaultUrl: String(data?.remoteVaultUrl ?? settings.remoteVaultUrl ?? ''),
      remoteApiToken: String(data?.remoteApiToken ?? settings.remoteApiToken ?? ''),
      autoPushToNas: Boolean(data?.autoPushToNas ?? settings.autoPushToNas ?? false),
      extra:
        data?.extra && typeof data.extra === 'object'
          ? (data.extra as Record<string, string>)
          : settings.extra ?? {},
    };
  },

  async getAuthStatus(): Promise<AuthStatusResponse> {
    const fallbackOpen: AuthStatusResponse = {
      authRequired: false,
      authenticated: true,
      authMethod: 'open',
      lanBypass: false,
      needsSetup: false,
      setupRequiresApiToken: false,
      username: null,
      hasPasswordAccount: false,
      hasApiToken: false,
      hasEnvApiToken: false,
      hasDbApiToken: false,
      dbApiTokenPrefix: null,
      activeSessions: 0,
      mode: isTauriRuntime() && !isUsingRemoteNasSource() ? 'desktop' : 'unknown',
    };
    if (isTauriRuntime() && !isUsingRemoteNasSource()) {
      return fallbackOpen;
    }
    try {
      const data = await callBackend<Record<string, unknown>>(
        '__http_only_auth_status__',
        undefined,
        'GET',
        '/api/auth/status',
      );
      return normalizeAuthStatus(data);
    } catch (err) {
      if (err instanceof ApiHttpError && err.status === 404) {
        return fallbackOpen;
      }
      throw err;
    }
  },

  async setupAuth(req: AuthSetupRequest): Promise<AuthActionResponse> {
    const data = await callBackend<Record<string, unknown>>(
      '__http_only_auth_setup__',
      undefined,
      'POST',
      '/api/auth/setup',
      req,
    );
    return {
      ok: Boolean(data.ok ?? true),
      message: String(data.message ?? '初始化完成'),
      status: normalizeAuthStatus((data.status as Record<string, unknown>) ?? {}),
    };
  },

  async loginAuth(req: AuthLoginRequest): Promise<AuthActionResponse> {
    const data = await callBackend<Record<string, unknown>>(
      '__http_only_auth_login__',
      undefined,
      'POST',
      '/api/auth/login',
      req,
    );
    return {
      ok: Boolean(data.ok ?? true),
      message: String(data.message ?? '登录成功'),
      status: normalizeAuthStatus((data.status as Record<string, unknown>) ?? {}),
    };
  },

  async logoutAuth(): Promise<AuthActionResponse> {
    const data = await callBackend<Record<string, unknown>>(
      '__http_only_auth_logout__',
      undefined,
      'POST',
      '/api/auth/logout',
      {},
    );
    return {
      ok: Boolean(data.ok ?? true),
      message: String(data.message ?? '已退出登录'),
      status: normalizeAuthStatus((data.status as Record<string, unknown>) ?? {}),
    };
  },

  async changeAuthPassword(req: AuthChangePasswordRequest): Promise<AuthActionResponse> {
    const data = await callBackend<Record<string, unknown>>(
      '__http_only_auth_password__',
      undefined,
      'POST',
      '/api/auth/password',
      req,
    );
    return {
      ok: Boolean(data.ok ?? true),
      message: String(data.message ?? '密码已更新'),
      status: normalizeAuthStatus((data.status as Record<string, unknown>) ?? {}),
    };
  },

  async rotateAuthApiToken(): Promise<AuthRotateApiTokenResponse> {
    const data = await callBackend<Record<string, unknown>>(
      '__http_only_auth_rotate_token__',
      undefined,
      'POST',
      '/api/auth/api-token/rotate',
      {},
    );
    return {
      token: String(data.token ?? ''),
      prefix: String(data.prefix ?? ''),
      createdAt: String(data.createdAt ?? ''),
      hasEnvApiToken: Boolean(data.hasEnvApiToken),
    };
  },

  async revokeAuthApiToken(): Promise<AuthActionResponse> {
    const data = await callBackend<Record<string, unknown>>(
      '__http_only_auth_revoke_token__',
      undefined,
      'DELETE',
      '/api/auth/api-token',
    );
    return {
      ok: Boolean(data.ok ?? true),
      message: String(data.message ?? '已撤销 API Token'),
      status: normalizeAuthStatus((data.status as Record<string, unknown>) ?? {}),
    };
  },

  async revokeOtherAuthSessions(): Promise<AuthActionResponse> {
    const data = await callBackend<Record<string, unknown>>(
      '__http_only_auth_revoke_sessions__',
      undefined,
      'POST',
      '/api/auth/sessions/revoke-others',
      {},
    );
    return {
      ok: Boolean(data.ok ?? true),
      message: String(data.message ?? '已下线其他设备'),
      status: normalizeAuthStatus((data.status as Record<string, unknown>) ?? {}),
    };
  },

  async getHealth(): Promise<HealthInfo> {
    const data = await callBackend<Record<string, unknown>>(
      'health',
      undefined,
      'GET',
      '/api/health',
    );
    const vaultRoot = String(data.vaultRoot ?? '');
    const workspaceRoot = String(data.workspaceRoot ?? '');
    const platform = data.platform ? String(data.platform).toLowerCase() : undefined;
    const arch = data.arch ? String(data.arch).toLowerCase() : undefined;
    const mode = data.mode ? String(data.mode).toLowerCase() : undefined;
    const looksLinuxPath =
      vaultRoot.startsWith('/') || workspaceRoot.startsWith('/');
    const explicitCanLaunch =
      typeof data.canLaunchDesktopApps === 'boolean'
        ? data.canLaunchDesktopApps
        : typeof data.canLaunchDesktop === 'boolean'
          ? data.canLaunchDesktop
          : null;
    const canLaunchDesktop =
      explicitCanLaunch !== null
        ? explicitCanLaunch
        : platform
          ? platform === 'windows' || platform === 'macos'
          : !looksLinuxPath && mode !== 'docker' && mode !== 'nas';

    return {
      ok: Boolean(data.ok ?? true),
      version: String(data.version ?? '0.1.0'),
      vaultRoot,
      workspaceRoot,
      platform,
      arch,
      mode,
      canLaunchDesktop,
      authRequired: Boolean(data.authRequired ?? false),
    };
  },

  async testNasConnection(
    remoteUrl: string,
    apiToken?: string,
    cfAccessClientId?: string,
    cfAccessClientSecret?: string,
  ): Promise<NasTestResponse> {
    const body = {
      remoteUrl: remoteUrl.trim(),
      ...(apiToken?.trim() ? { apiToken: apiToken.trim() } : {}),
      ...(cfAccessClientId?.trim() ? { cfAccessClientId: cfAccessClientId.trim() } : {}),
      ...(cfAccessClientSecret?.trim()
        ? { cfAccessClientSecret: cfAccessClientSecret.trim() }
        : {}),
    };
    let data: Record<string, unknown>;
    if (isTauriRuntime()) {
      try {
        data = await window.__TAURI_INTERNALS__!.invoke<Record<string, unknown>>(
          'test_nas_connection',
          body,
        );
      } catch (err) {
        console.warn('[vaultApi] Tauri invoke "test_nas_connection" failed, falling back to HTTP:', err);
        data = await callBackend<Record<string, unknown>>(
          'test_nas_connection',
          body,
          'POST',
          '/api/sync/test',
          body,
        );
      }
    } else {
      data = await callBackend<Record<string, unknown>>(
        'test_nas_connection',
        body,
        'POST',
        '/api/sync/test',
        body,
      );
    }
    const rawStats =
      data.remoteStats && typeof data.remoteStats === 'object'
        ? (data.remoteStats as Record<string, unknown>)
        : null;
    const remoteStats: VaultStats | null = rawStats
      ? {
          totalCharacters: Number(rawStats.totalCharacters ?? 0),
          totalVariants: Number(rawStats.totalVariants ?? 0),
          totalVersions: Number(rawStats.totalVersions ?? 0),
          totalBlobs: Number(rawStats.totalBlobs ?? 0),
          totalLogicalBytes: Number(rawStats.totalLogicalBytes ?? 0),
          totalStoredBytes: Number(rawStats.totalStoredBytes ?? 0),
          savedBytes: Number(rawStats.savedBytes ?? 0),
          dedupRatio: Number(rawStats.dedupRatio ?? 0),
        }
      : null;

    return {
      ok: Boolean(data.ok ?? false),
      latencyMs: Number(data.latencyMs ?? 0),
      remoteStats,
      error: data.error ? String(data.error) : null,
    };
  },

  async pushVersionToNas(
    versionId: string,
    remoteUrl?: string,
    apiToken?: string,
  ): Promise<NasPushResponse> {
    const body = {
      versionId,
      ...(remoteUrl?.trim() ? { remoteUrl: remoteUrl.trim() } : {}),
      ...(apiToken?.trim() ? { apiToken: apiToken.trim() } : {}),
    };
    const data = await callBackend<Record<string, unknown>>(
      'push_version_to_nas',
      body,
      'POST',
      '/api/sync/push',
      body,
    );
    return {
      versionId: String(data.versionId ?? versionId),
      totalFiles: Number(data.totalFiles ?? 0),
      uploadedBlobs: Number(data.uploadedBlobs ?? 0),
      skippedBlobs: Number(data.skippedBlobs ?? 0),
      uploadedBytes: Number(data.uploadedBytes ?? 0),
      savedBytes: Number(data.savedBytes ?? 0),
    };
  },

  async startPushVersionToNas(
    versionId: string,
    remoteUrl?: string,
    apiToken?: string,
  ): Promise<NasPushStartResponse> {
    const body = {
      versionId,
      ...(remoteUrl?.trim() ? { remoteUrl: remoteUrl.trim() } : {}),
      ...(apiToken?.trim() ? { apiToken: apiToken.trim() } : {}),
    };
    const data = await callBackend<Record<string, unknown>>(
      'start_push_version_to_nas',
      body,
      'POST',
      '/api/sync/push-async',
      body,
    );
    return {
      jobId: String(data.jobId ?? data.id ?? ''),
    };
  },

  async uploadVariantThumbnail(
    variantId: string,
    file: Blob,
    slot: 0 | 1 = 0,
  ): Promise<UploadThumbnailResponse> {
    if (isTauriRuntime()) {
      await initDesktopLocalApiBaseUrl();
    }
    const url = `${getApiBaseUrl()}/api/variants/${encodeURIComponent(variantId)}/thumbnail?slot=${slot}`;
    const headers: Record<string, string> = {
      'Content-Type': file.type || 'image/png',
      ...getActiveCfAccessHeaders(),
    };
    const webToken = getActiveAuthToken();
    if (webToken) {
      headers['Authorization'] = `Bearer ${webToken}`;
      headers['X-Vault-Token'] = webToken;
    }
    let response: Response;
    try {
      response = await fetch(url, {
        method: 'PUT',
        credentials: 'same-origin',
        headers,
        body: file,
      });
    } catch (err) {
      throw new ApiUnavailableError(
        err instanceof Error ? err.message : '无法连接到模型仓库服务',
      );
    }
    if (!response.ok) {
      const msg = await response.text().catch(() => '');
      if (response.status === 401) {
        throw new AuthRequiredError(msg || '登录状态已失效，请重新登录');
      }
      throw new ApiHttpError(
        msg || `上传预览图失败 (HTTP ${response.status})`,
        response.status,
      );
    }
    const data = (await response.json()) as Record<string, unknown>;
    return {
      variantId: String(data.variantId ?? variantId),
      slot: Number(data.slot ?? slot),
      thumbnailPath: String(data.thumbnailPath ?? ''),
      previewImages: Array.isArray(data.previewImages) ? data.previewImages.map(String) : [],
      sizeBytes: Number(data.sizeBytes ?? file.size ?? 0),
    };
  },

  async deleteVariant(variantId: string, force = true): Promise<DeleteVariantResponse> {
    const data = await callBackend<Record<string, unknown> | undefined>(
      'delete_variant',
      { variantId, force },
      'DELETE',
      `/api/variants/${encodeURIComponent(variantId)}?force=${force ? 'true' : 'false'}`,
    );
    return {
      deleted: Boolean(data?.deleted ?? true),
      variantId: String(data?.variantId ?? variantId),
      reclaimedBytes: Number(data?.reclaimedBytes ?? 0),
      removedBlobs: Number(data?.removedBlobs ?? 0),
      removedChunks: Number(data?.removedChunks ?? 0),
    };
  },

  async deleteVariantThumbnail(
    variantId: string,
    slot: 0 | 1 = 1,
  ): Promise<{ variantId: string; slot: number; previewImages: string[] }> {
    const data = await callBackend<Record<string, unknown> | undefined>(
      'delete_variant_thumbnail',
      { variantId, slot },
      'DELETE',
      `/api/variants/${encodeURIComponent(variantId)}/thumbnail?slot=${slot}`,
    );
    return {
      variantId: String(data?.variantId ?? variantId),
      slot: Number(data?.slot ?? slot),
      previewImages: Array.isArray(data?.previewImages) ? data!.previewImages.map(String) : [],
    };
  },

  async pullVersionFromNas(req: NasPullRequest): Promise<NasPullResponse> {
    const body = {
      remoteVersionId: req.remoteVersionId,
      ...(req.remoteUrl?.trim() ? { remoteUrl: req.remoteUrl.trim() } : {}),
      ...(req.apiToken?.trim() ? { apiToken: req.apiToken.trim() } : {}),
      ...(req.targetDir ? { targetDir: req.targetDir } : {}),
      createSafetyBackup: req.createSafetyBackup,
    };
    const data = await callBackend<Record<string, unknown>>(
      'pull_version_from_nas',
      { request: body },
      'POST',
      '/api/sync/pull',
      body,
    );
    return {
      versionId: String(data.versionId ?? req.remoteVersionId),
      downloadedBlobs: Number(data.downloadedBlobs ?? 0),
      skippedBlobs: Number(data.skippedBlobs ?? 0),
      restoredFiles: Number(data.restoredFiles ?? 0),
    };
  },

  async verifyVault(): Promise<VaultVerifyResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'verify_vault',
      undefined,
      'POST',
      '/api/vault/verify',
      {},
    );
    const rawStats = (data.stats ?? {}) as Record<string, unknown>;
    return {
      ok: Boolean(data.ok ?? true),
      checkedBlobs: Number(data.checkedBlobs ?? 0),
      corruptedBlobs: Array.isArray(data.corruptedBlobs)
        ? data.corruptedBlobs.map(String)
        : [],
      missingBlobs: Array.isArray(data.missingBlobs) ? data.missingBlobs.map(String) : [],
      unreferencedBlobs: Number(data.unreferencedBlobs ?? 0),
      stats: {
        totalCharacters: Number(rawStats.totalCharacters ?? 0),
        totalVariants: Number(rawStats.totalVariants ?? 0),
        totalVersions: Number(rawStats.totalVersions ?? 0),
        totalBlobs: Number(rawStats.totalBlobs ?? 0),
        totalLogicalBytes: Number(rawStats.totalLogicalBytes ?? 0),
        totalStoredBytes: Number(rawStats.totalStoredBytes ?? 0),
        savedBytes: Number(rawStats.savedBytes ?? 0),
        dedupRatio: Number(rawStats.dedupRatio ?? 0),
      },
    };
  },

  async generateThumbnails(variantId?: string): Promise<GenerateThumbnailsResponse> {
    if (!isTauriRuntime() || isUsingRemoteNasSource()) throw new Error('请在本机桌面端生成缩略图');
    const data = await callBackend<Record<string, unknown>>(
      'generate_thumbnails',
      { variantId: variantId ?? null },
      'POST',
      '/api/thumbnails/generate',
      variantId ? { variantId } : {},
    );
    return {
      generated: Number(data.generated ?? 0),
      skipped: Number(data.skipped ?? 0),
      failed: Number(data.failed ?? 0),
    };
  },

  // ===========================================================================
  // M1 + M2: /api/v2 Stable Assets, Branch Graph, Refs, Merge, Downloads & Restore
  // ===========================================================================

  async getCapabilities(): Promise<CapabilitiesV2> {
    try {
      const data = await callBackend<Record<string, unknown>>(
        'get_capabilities_v2',
        undefined,
        'GET',
        '/api/v2/capabilities',
      );
      return {
        apiVersion: Number(data.apiVersion ?? 2),
        storageLayouts: Array.isArray(data.storageLayouts)
          ? data.storageLayouts.map(String)
          : ['whole_blob'],
        supportsBranchGraph: data.supportsBranchGraph !== false,
        supportsMerge: data.supportsMerge !== false,
        supportsRangeDownload: data.supportsRangeDownload !== false,
        supportsZip64: data.supportsZip64 !== false,
        workspaceWrite: Boolean(data.workspaceWrite ?? false),
        chunkedRead: Boolean(data.chunkedRead ?? false),
        chunkedWrite: Boolean(data.chunkedWrite ?? false),
        mmdAnalysis: data.mmdAnalysis ? String(data.mmdAnalysis) : 'rust-native',
        supportsPartsIndex: Boolean(data.supportsPartsIndex ?? false),
        supportsMediaStudio: Boolean(data.supportsMediaStudio ?? false),
        supports3dPreview: Boolean(data.supports3dPreview ?? false),
        clientPreviewOnly: data.clientPreviewOnly === true,
        supportsOutfitAssembly: Boolean(data.supportsOutfitAssembly ?? false),
        supportsBlendAssembly: Boolean(data.supportsBlendAssembly ?? false),
        supportsReferences: Boolean(data.supportsReferences ?? false),
        supportsHistoryPrune: Boolean(data.supportsHistoryPrune ?? false),
        supportsCommitVerify: Boolean(data.supportsCommitVerify ?? false),
        supportsBranchCompose: Boolean(data.supportsBranchCompose ?? false),
        supportsExportShadow: Boolean(data.supportsExportShadow ?? false),
        supportsGlbPreviewSidecar: Boolean(data.supportsGlbPreviewSidecar ?? false),
        supportsCustomPartSlots: Boolean(data.supportsCustomPartSlots ?? false),
        supportsAssemblyRecipes: Boolean(data.supportsAssemblyRecipes ?? false),
        supportsExactPmxRestore: Boolean(data.supportsExactPmxRestore ?? false),
        supportsCompositionSync: Boolean(data.supportsCompositionSync ?? false),
        supportsSkillHub: Boolean(data.supportsSkillHub ?? false),
        supportsRemoteMcp: Boolean(data.supportsRemoteMcp ?? false),
        supportsPlaceholderCommits: Boolean(data.supportsPlaceholderCommits ?? false),
        supportsEdgeMirror: Boolean(data.supportsEdgeMirror ?? false),
        supportsClientReleases: Boolean(data.supportsClientReleases ?? false),
        supportsNetSpeedtest: Boolean(data.supportsNetSpeedtest ?? false),
        canLaunchDesktopApps:
          typeof data.canLaunchDesktopApps === 'boolean'
            ? data.canLaunchDesktopApps
            : undefined,
        mode: data.mode ? String(data.mode) : undefined,
        platform: data.platform ? String(data.platform) : undefined,
        arch: data.arch ? String(data.arch) : undefined,
      };
    } catch (err) {
      if (
        err instanceof ApiHttpError &&
        (err.status === 404 || err.status === 405 || err.status === 501)
      ) {
        return { ...V1_FALLBACK_CAPABILITIES };
      }
      throw err;
    }
  },

  async getAssetGraph(assetOrVariantId: string): Promise<AssetGraphResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'get_asset_graph',
      { assetId: assetOrVariantId },
      'GET',
      `/api/v2/assets/${encodeURIComponent(assetOrVariantId)}/graph`,
    );

    const rawAsset = (data.asset ?? {}) as Record<string, unknown>;
    const asset: AssetRecord = {
      id: String(rawAsset.id ?? assetOrVariantId),
      kind: String(rawAsset.kind ?? 'model'),
      name: String(rawAsset.name ?? ''),
      legacyVariantId: rawAsset.legacyVariantId ? String(rawAsset.legacyVariantId) : null,
      origin: String(rawAsset.origin ?? 'workspace_scan'),
      status: String(rawAsset.status ?? 'active'),
      workspaceId: rawAsset.workspaceId ? String(rawAsset.workspaceId) : null,
      workDir: rawAsset.workDir ? String(rawAsset.workDir) : null,
      availability:
        rawAsset.availability === 'archived' ||
        rawAsset.availability === 'scanned_only' ||
        rawAsset.availability === 'source_offline'
          ? (rawAsset.availability as AssetAvailability)
          : undefined,
      createdAt: String(rawAsset.createdAt ?? new Date().toISOString()),
      updatedAt: String(rawAsset.updatedAt ?? new Date().toISOString()),
    };

    const refs: AssetRef[] = Array.isArray(data.refs)
      ? data.refs.map((r) => {
          const ro = r as Record<string, unknown>;
          const kind: RefKind = String(ro.kind ?? 'branch').toLowerCase() === 'tag' ? 'tag' : 'branch';
          return {
            id: ro.id ? String(ro.id) : undefined,
            assetId: String(ro.assetId ?? asset.id),
            kind,
            name: String(ro.name ?? ''),
            targetVersionId: String(ro.targetVersionId ?? ro.targetId ?? ''),
            generation: Number(ro.generation ?? 1),
            isProtected: Boolean(ro.isProtected ?? false),
            createdAt: String(ro.createdAt ?? new Date().toISOString()),
            updatedAt: String(ro.updatedAt ?? ro.createdAt ?? new Date().toISOString()),
          };
        })
      : [];

    const branchesByCommit = new Map<string, string[]>();
    const tagsByCommit = new Map<string, string[]>();
    for (const ref of refs) {
      const target = ref.targetVersionId;
      if (!target) continue;
      if (ref.kind === 'branch') {
        branchesByCommit.set(target, [...(branchesByCommit.get(target) ?? []), ref.name]);
      } else {
        tagsByCommit.set(target, [...(tagsByCommit.get(target) ?? []), ref.name]);
      }
    }

    const commits: GraphCommitNode[] = Array.isArray(data.commits)
      ? data.commits.map((c) => {
          const co = c as Record<string, unknown>;
          const id = String(co.id ?? '');
          const parents = Array.isArray(co.parents)
            ? co.parents.map(String).filter(Boolean)
            : co.parentVersionId
              ? [String(co.parentVersionId)]
              : [];
          const sourceRaw = String(co.sourceType ?? 'snapshot').toLowerCase();
          const sourceType =
            sourceRaw === 'savepoints' || sourceRaw === 'import' ? sourceRaw : 'snapshot';
          const availRaw = String(co.availability ?? 'archived').toLowerCase();
          const availability: AssetAvailability =
            availRaw === 'scanned_only' || availRaw === 'source_offline'
              ? (availRaw as AssetAvailability)
              : 'archived';
          const explicitBranches = Array.isArray(co.branches)
            ? co.branches.map(String)
            : Array.isArray(co.branchPins)
              ? co.branchPins.map(String)
              : [];
          const explicitTags = Array.isArray(co.tags)
            ? co.tags.map(String)
            : Array.isArray(co.tagPins)
              ? co.tagPins.map(String)
              : [];
          return {
            id,
            variantId: co.variantId ? String(co.variantId) : undefined,
            assetId: co.assetId ? String(co.assetId) : asset.id,
            parents,
            branchName: String(co.branchName ?? 'main'),
            versionLabel: String(co.versionLabel ?? 'v1.0'),
            message: String(co.message ?? ''),
            isRelease: Boolean(co.isRelease ?? false),
            sourceType,
            sourceRef: co.sourceRef ? String(co.sourceRef) : null,
            thumbnailPath: co.thumbnailPath ? String(co.thumbnailPath) : null,
            totalRawSize: Number(co.totalRawSize ?? 0),
            totalStoredSize: Number(co.totalStoredSize ?? 0),
            fileCount: Number(co.fileCount ?? 0),
            pmxStats: normalizePmxStats(co.pmxStats ?? co.pmxStatsJson),
            availability,
            branches: Array.from(new Set([...(branchesByCommit.get(id) ?? []), ...explicitBranches])),
            tags: Array.from(new Set([...(tagsByCommit.get(id) ?? []), ...explicitTags])),
            syncState:
              co.syncState !== undefined
                ? normalizeCommitSyncState(co.syncState)
                : availRaw === 'placeholder' || availRaw === 'uploading' || availRaw === 'remote_stub'
                  ? normalizeCommitSyncState(availRaw)
                  : undefined,
            originNodeId: co.originNodeId ? String(co.originNodeId) : undefined,
            originNodeName: co.originNodeName ? String(co.originNodeName) : undefined,
            uploadedFiles: co.uploadedFiles !== undefined ? Number(co.uploadedFiles) : undefined,
            totalFiles: co.totalFiles !== undefined ? Number(co.totalFiles) : undefined,
            uploadedBytes: co.uploadedBytes !== undefined ? Number(co.uploadedBytes) : undefined,
            totalBytes: co.totalBytes !== undefined ? Number(co.totalBytes) : undefined,
            syncUpdatedAt: co.syncUpdatedAt ? String(co.syncUpdatedAt) : undefined,
            createdAt: String(co.createdAt ?? new Date().toISOString()),
          };
        })
      : [];

    const branchCompositions = Array.isArray(data.branchCompositions)
      ? data.branchCompositions.map((item) => normalizeBranchCompositionSummary(item as Record<string, unknown>))
      : [];
    const dependentBranches = Array.isArray(data.dependentBranches)
      ? data.dependentBranches.map((item) => normalizeDependentBranchSummary(item as Record<string, unknown>))
      : [];

    return { asset, refs, commits, branchCompositions, dependentBranches };
  },

  async createRef(assetOrVariantId: string, req: CreateRefRequest): Promise<AssetRef> {
    const data = await callBackend<Record<string, unknown>>(
      'create_ref_v2',
      { assetId: assetOrVariantId, request: req },
      'POST',
      `/api/v2/assets/${encodeURIComponent(assetOrVariantId)}/refs`,
      req,
    );
    const ro = (data.ref as Record<string, unknown>) ?? data;
    return {
      id: ro.id ? String(ro.id) : undefined,
      assetId: String(ro.assetId ?? assetOrVariantId),
      kind: String(ro.kind ?? req.kind).toLowerCase() === 'tag' ? 'tag' : 'branch',
      name: String(ro.name ?? req.name),
      targetVersionId: String(ro.targetVersionId ?? ro.targetId ?? req.fromCommitId),
      generation: Number(ro.generation ?? 1),
      isProtected: Boolean(ro.isProtected ?? req.isProtected ?? false),
      createdAt: String(ro.createdAt ?? new Date().toISOString()),
      updatedAt: String(ro.updatedAt ?? new Date().toISOString()),
    };
  },

  async deleteRef(
    assetOrVariantId: string,
    kind: RefKind,
    name: string,
  ): Promise<{ deleted: boolean }> {
    const data = await callBackend<Record<string, unknown> | undefined>(
      'delete_ref_v2',
      { assetId: assetOrVariantId, kind, name },
      'DELETE',
      `/api/v2/assets/${encodeURIComponent(assetOrVariantId)}/refs/${encodeURIComponent(kind)}/${encodeURIComponent(name)}`,
    );
    return { deleted: data?.deleted !== false };
  },

  async createCommitV2(
    assetOrVariantId: string,
    req: CreateCommitV2Request,
  ): Promise<CreateCommitV2Result> {
    const data = await callBackend<Record<string, unknown>>(
      'create_commit_v2',
      { assetId: assetOrVariantId, request: req },
      'POST',
      `/api/v2/assets/${encodeURIComponent(assetOrVariantId)}/commits`,
      req,
    );
    const version = normalizeVersion(
      (data.commit as Record<string, unknown>) ??
        (data.version as Record<string, unknown>) ??
        data,
    );
    const rawProp = data.propagationSummary;
    const propagationSummary =
      rawProp && typeof rawProp === 'object'
        ? normalizePropagateSyncResponse(rawProp as Record<string, unknown>)
        : null;
    return propagationSummary ? { ...version, propagationSummary } : version;
  },

  // ===========================================================================
  // Composable Derivative Branches & Auto-Propagation
  // ===========================================================================

  async listBranchCompositions(assetId: string): Promise<BranchCompositionListResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'list_branch_compositions_v2',
      { assetId },
      'GET',
      `/api/v2/assets/${encodeURIComponent(assetId)}/branch-compositions`,
    );
    const compositions = Array.isArray(data.compositions)
      ? data.compositions.map((item) => normalizeBranchCompositionSummary(item as Record<string, unknown>))
      : [];
    const dependents = Array.isArray(data.dependents)
      ? data.dependents.map((item) => normalizeDependentBranchSummary(item as Record<string, unknown>))
      : [];
    return { compositions, dependents };
  },

  async upsertBranchComposition(
    assetId: string,
    req: UpsertBranchCompositionInput,
  ): Promise<BranchCompositionSummary> {
    const data = await callBackend<Record<string, unknown>>(
      'upsert_branch_composition_v2',
      { assetId, request: req },
      'PUT',
      `/api/v2/assets/${encodeURIComponent(assetId)}/branch-compositions`,
      req,
    );
    const raw = (data.composition as Record<string, unknown>) ?? data;
    return normalizeBranchCompositionSummary(raw);
  },

  async deleteBranchComposition(
    assetId: string,
    compositionId: string,
  ): Promise<{ deleted: boolean }> {
    const data = await callBackend<Record<string, unknown> | undefined>(
      'delete_branch_composition_v2',
      { assetId, compId: compositionId },
      'DELETE',
      `/api/v2/assets/${encodeURIComponent(assetId)}/branch-compositions/${encodeURIComponent(compositionId)}`,
    );
    return { deleted: data?.deleted !== false };
  },

  async previewBranchSync(
    compositionId: string,
    req: BranchSyncPreviewRequest = {},
  ): Promise<BranchSyncPreviewResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'preview_branch_sync_v2',
      { compId: compositionId, request: req },
      'POST',
      `/api/v2/branch-compositions/${encodeURIComponent(compositionId)}/preview-sync`,
      req,
    );
    const slotUpdates = Array.isArray(data.slotUpdates)
      ? data.slotUpdates.map((raw) => {
          const su = raw as Record<string, unknown>;
          return {
            slotId: su.slotId ? String(su.slotId) : su.id ? String(su.id) : undefined,
            id: su.id ? String(su.id) : undefined,
            slot: String(su.slot ?? 'other'),
            targetAssetId: su.targetAssetId ? String(su.targetAssetId) : null,
            targetAssetName: su.targetAssetName ? String(su.targetAssetName) : null,
            previousCommitId: su.previousCommitId
              ? String(su.previousCommitId)
              : su.lastSyncedCommitId
                ? String(su.lastSyncedCommitId)
                : null,
            lastSyncedCommitId: su.lastSyncedCommitId ? String(su.lastSyncedCommitId) : null,
            previousVersionLabel: su.previousVersionLabel ? String(su.previousVersionLabel) : null,
            nextCommitId: su.nextCommitId
              ? String(su.nextCommitId)
              : su.currentHeadCommitId
                ? String(su.currentHeadCommitId)
                : null,
            currentHeadCommitId: su.currentHeadCommitId ? String(su.currentHeadCommitId) : null,
            nextVersionLabel: su.nextVersionLabel
              ? String(su.nextVersionLabel)
              : su.currentHeadLabel
                ? String(su.currentHeadLabel)
                : null,
            currentHeadLabel: su.currentHeadLabel ? String(su.currentHeadLabel) : null,
            outdated: su.outdated != null ? Boolean(su.outdated) : undefined,
            changed: Boolean(su.changed ?? su.outdated ?? false),
          };
        })
      : [];
    return {
      compositionId: String(data.compositionId ?? compositionId),
      assetId: String(data.assetId ?? ''),
      branchName: String(data.branchName ?? ''),
      baseAssetId: String(data.baseAssetId ?? ''),
      baseBranchName: String(data.baseBranchName ?? 'main'),
      oldBaseCommitId: data.oldBaseCommitId ? String(data.oldBaseCommitId) : null,
      oldBaseLabel: data.oldBaseLabel ? String(data.oldBaseLabel) : null,
      newBaseCommitId: data.newBaseCommitId ? String(data.newBaseCommitId) : null,
      newBaseLabel: data.newBaseLabel ? String(data.newBaseLabel) : null,
      effectiveComposeMode: normalizeComposeMode(data.effectiveComposeMode),
      effectiveRecipe:
        data.effectiveRecipe && typeof data.effectiveRecipe === 'object'
          ? (data.effectiveRecipe as AssemblyRecipeV1)
          : null,
      exactRestoreEligible:
        typeof data.exactRestoreEligible === 'boolean' ? data.exactRestoreEligible : undefined,
      canSync: Boolean(data.canSync ?? true),
      requiresDesktopRebuild: Boolean(data.requiresDesktopRebuild ?? false),
      driftStatus: data.driftStatus ? normalizeDriftStatus(data.driftStatus) : undefined,
      fileChanges: Array.isArray(data.fileChanges)
        ? (data.fileChanges as BranchSyncPreviewResponse['fileChanges'])
        : [],
      conflicts: Array.isArray(data.conflicts)
        ? (data.conflicts as BranchSyncPreviewResponse['conflicts'])
        : [],
      slotUpdates,
      unchangedCount: data.unchangedCount != null ? Number(data.unchangedCount) : undefined,
      warnings: Array.isArray(data.warnings) ? data.warnings.map(String) : [],
      pmxCompatibility:
        data.pmxCompatibility && typeof data.pmxCompatibility === 'object'
          ? (data.pmxCompatibility as Record<string, unknown>)
          : null,
    };
  },

  async executeBranchSync(
    compositionId: string,
    req: BranchSyncExecuteRequest = {},
  ): Promise<BranchSyncResult> {
    const data = await callBackend<Record<string, unknown>>(
      'execute_branch_sync_v2',
      { compId: compositionId, request: req },
      'POST',
      `/api/v2/branch-compositions/${encodeURIComponent(compositionId)}/sync`,
      req,
    );
    return {
      compositionId: String(data.compositionId ?? compositionId),
      assetId: data.assetId ? String(data.assetId) : undefined,
      branchName: String(data.branchName ?? ''),
      status: String(data.status ?? 'synced'),
      effectiveComposeMode: data.effectiveComposeMode
        ? normalizeComposeMode(data.effectiveComposeMode)
        : undefined,
      commit:
        data.commit && typeof data.commit === 'object'
          ? normalizeVersion(data.commit as Record<string, unknown>)
          : null,
      branchRef:
        data.branchRef && typeof data.branchRef === 'object'
          ? (data.branchRef as AssetRef)
          : null,
      requiresDesktopRebuild: Boolean(data.requiresDesktopRebuild ?? false),
      conflictCount: data.conflictCount != null ? Number(data.conflictCount) : 0,
      warnings: Array.isArray(data.warnings) ? data.warnings.map(String) : [],
      message: String(data.message ?? ''),
      cascadedOutcomes: Array.isArray(data.cascadedOutcomes)
        ? data.cascadedOutcomes.map((c) => normalizePropagateOutcome(c as Record<string, unknown>))
        : [],
      exactRestoreAttempted: Boolean(data.exactRestoreAttempted ?? false),
      exactRestoreVerified: Boolean(data.exactRestoreVerified ?? false),
      sourceBlake3: data.sourceBlake3 ? String(data.sourceBlake3) : null,
      outputBlake3: data.outputBlake3 ? String(data.outputBlake3) : null,
      fallbackReason: data.fallbackReason ? String(data.fallbackReason) : null,
      preservedDocFiles: Array.isArray(data.preservedDocFiles)
        ? data.preservedDocFiles.map(String)
        : undefined,
      consistencyReport:
        data.consistencyReport && typeof data.consistencyReport === 'object'
          ? (data.consistencyReport as AssemblyConsistencyReport)
          : null,
    };
  },

  async propagateBranchSync(
    assetId: string,
    req: PropagateSyncRequest = {},
  ): Promise<PropagateSyncResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'propagate_branch_sync_v2',
      { assetId, request: req },
      'POST',
      `/api/v2/assets/${encodeURIComponent(assetId)}/propagate-sync`,
      req,
    );
    return normalizePropagateSyncResponse(data);
  },

  async markShadowSynced(
    compId: string,
    req: MarkShadowSyncedRequest = {},
  ): Promise<BranchCompositionSummary> {
    const data = await callBackend<Record<string, unknown>>(
      'mark_shadow_synced_v2',
      { compId, request: req },
      'POST',
      `/api/v2/branch-compositions/${encodeURIComponent(compId)}/mark-synced`,
      req,
    );
    const raw = (data.composition as Record<string, unknown>) ?? data;
    return normalizeBranchCompositionSummary(raw);
  },

  async listSavedAssemblies(): Promise<SavedAssemblySummary[]> {
    const data = await callBackend<unknown>(
      'list_saved_assemblies_v2',
      {},
      'GET',
      '/api/v2/assemblies',
    );
    const list = Array.isArray(data)
      ? data
      : Array.isArray((data as Record<string, unknown>)?.assemblies)
        ? ((data as Record<string, unknown>).assemblies as unknown[])
        : [];
    return list.map((raw) => {
      const o = raw as Record<string, unknown>;
      const slots: SavedAssemblySlotSummary[] = Array.isArray(o.slots)
        ? o.slots.map((s) => {
            const so = s as Record<string, unknown>;
            const params =
              so.parameters && typeof so.parameters === 'object'
                ? (so.parameters as Record<string, unknown>)
                : null;
            return {
              slot: String(so.slot ?? 'other'),
              assetId: String(so.targetAssetId ?? so.assetId ?? ''),
              assetName: so.assetName
                ? String(so.assetName)
                : params?.assetName
                  ? String(params.assetName)
                  : null,
              commitId: String(so.targetCommitId ?? so.commitId ?? ''),
              occurrenceId: so.occurrenceId
                ? String(so.occurrenceId)
                : params?.occurrenceId
                  ? String(params.occurrenceId)
                  : null,
              partAssetId: so.partAssetId
                ? String(so.partAssetId)
                : params?.partAssetId
                  ? String(params.partAssetId)
                  : null,
              versionLabel: so.versionLabel
                ? String(so.versionLabel)
                : params?.versionLabel
                  ? String(params.versionLabel)
                  : null,
              characterName: so.characterName
                ? String(so.characterName)
                : params?.characterName
                  ? String(params.characterName)
                  : null,
              level: so.level
                ? (String(so.level) as SavedAssemblySlotSummary['level'])
                : params?.level
                  ? (String(params.level) as SavedAssemblySlotSummary['level'])
                  : null,
            };
          })
        : [];
      return {
        assetId: String(o.assetId ?? o.id ?? ''),
        name: String(o.name ?? ''),
        kind: String(o.kind ?? 'outfit'),
        origin: o.origin ? String(o.origin) : undefined,
        latestCommitId: String(o.latestCommitId ?? o.commitId ?? ''),
        latestVersionLabel: String(o.latestVersionLabel ?? o.versionLabel ?? 'v1.0'),
        branchName: o.branchName ? String(o.branchName) : 'main',
        thumbnailPath: o.thumbnailPath ? String(o.thumbnailPath) : null,
        tags: Array.isArray(o.tags) ? o.tags.map(String) : [],
        fileCount: o.fileCount != null ? Number(o.fileCount) : undefined,
        totalRawSize: Number(o.totalRawSize ?? o.totalBytes ?? 0),
        slots,
        dependencies: Array.isArray(o.dependencies)
          ? (o.dependencies as SavedAssemblySummary['dependencies'])
          : [],
        createdAt: o.createdAt ? String(o.createdAt) : undefined,
        updatedAt: String(o.updatedAt ?? o.createdAt ?? new Date().toISOString()),
      };
    });
  },

  async previewMerge(
    assetId: string,
    sourceRefOrCommit: string,
    targetBranch: string,
  ): Promise<MergePreviewResponse> {
    const body = { assetId, sourceRefOrCommit, targetBranch };
    const data = await callBackend<Record<string, unknown>>(
      'preview_merge_v2',
      { request: body },
      'POST',
      '/api/v2/merges/preview',
      body,
    );
    return {
      assetId: String(data.assetId ?? assetId),
      baseCommitId: data.baseCommitId ? String(data.baseCommitId) : null,
      sourceCommitId: String(data.sourceCommitId ?? sourceRefOrCommit),
      sourceLabel: data.sourceLabel ? String(data.sourceLabel) : undefined,
      targetBranch: String(data.targetBranch ?? targetBranch),
      targetHeadId: String(data.targetHeadId ?? ''),
      targetLabel: data.targetLabel ? String(data.targetLabel) : undefined,
      canAutoMerge: Boolean(data.canAutoMerge ?? (Array.isArray(data.conflicts) && data.conflicts.length === 0)),
      autoMergedFiles: Array.isArray(data.autoMergedFiles)
        ? (data.autoMergedFiles as MergePreviewResponse['autoMergedFiles'])
        : [],
      conflicts: Array.isArray(data.conflicts)
        ? (data.conflicts as MergePreviewResponse['conflicts'])
        : [],
      warnings: Array.isArray(data.warnings) ? data.warnings.map(String) : [],
    };
  },

  async commitMerge(req: MergeCommitRequest): Promise<MergeCommitResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'commit_merge_v2',
      { request: req },
      'POST',
      '/api/v2/merges/commit',
      req,
    );
    return {
      versionId: String(data.versionId ?? data.commitId ?? ''),
      versionLabel: String(data.versionLabel ?? 'merge'),
      parents: Array.isArray(data.parents) ? data.parents.map(String) : [],
      targetBranch: String(data.targetBranch ?? req.targetBranch),
      conflictCount: Number(data.conflictCount ?? 0),
    };
  },

  async getCommitManifest(commitId: string): Promise<CommitManifestResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'get_commit_manifest_v2',
      { commitId },
      'GET',
      `/api/v2/commits/${encodeURIComponent(commitId)}/manifest`,
    );
    const rawFiles = Array.isArray(data.files) ? data.files : [];
    const files: CommitManifestFile[] = rawFiles.map((f, idx) => {
      const fo = f as Record<string, unknown>;
      const roleRaw = String(fo.role ?? 'other').toLowerCase() as FileRole;
      const validRoles: FileRole[] = [
        'blend',
        'pmx',
        'texture',
        'md',
        'vmd',
        'thumbnail',
        'other',
      ];
      return {
        fileId: String(fo.fileId ?? fo.id ?? `f-${idx}`),
        relPath: String(fo.relPath ?? ''),
        role: validRoles.includes(roleRaw) ? roleRaw : 'other',
        blake3Hash: String(fo.blake3Hash ?? ''),
        rawSize: Number(fo.rawSize ?? 0),
        isPrimary: Boolean(fo.isPrimary ?? false),
        availableInVault: fo.availableInVault !== false,
      };
    });
    return {
      schemaVersion: Number(data.schemaVersion ?? 1),
      commitId: String(data.commitId ?? commitId),
      assetId: data.assetId ? String(data.assetId) : undefined,
      files,
    };
  },

  async createDownloadPlan(req: DownloadPlanRequest): Promise<DownloadPlanResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'create_download_plan_v2',
      { request: req },
      'POST',
      '/api/v2/downloads/plan',
      req,
    );
    const entries: DownloadPlanEntry[] = Array.isArray(data.entries)
      ? data.entries.map((e) => {
          const eo = e as Record<string, unknown>;
          return {
            relPath: String(eo.relPath ?? ''),
            archivePath: String(eo.archivePath ?? eo.relPath ?? ''),
            role: (String(eo.role ?? 'other').toLowerCase() as FileRole) || 'other',
            rawSize: Number(eo.rawSize ?? 0),
            blake3Hash: eo.blake3Hash ? String(eo.blake3Hash) : null,
            fileId: eo.fileId ? String(eo.fileId) : null,
            commitId: eo.commitId ? String(eo.commitId) : null,
          };
        })
      : [];
    return {
      planId: String(data.planId ?? ''),
      expiresAt: String(data.expiresAt ?? ''),
      scope: (data.scope as DownloadPlanResponse['scope']) ?? req.scope,
      format: data.format === 'raw' ? 'raw' : 'zip',
      totalFiles: Number(data.totalFiles ?? entries.length),
      totalBytes: Number(
        data.totalBytes ?? entries.reduce((sum, e) => sum + e.rawSize, 0),
      ),
      missingDependencies: Array.isArray(data.missingDependencies)
        ? data.missingDependencies.map(String)
        : [],
      collisions: Array.isArray(data.collisions) ? data.collisions.map(String) : [],
      warnings: Array.isArray(data.warnings) ? data.warnings.map(String) : [],
      entries,
    };
  },

  async executeDownload(planId: string): Promise<ExecuteDownloadResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'execute_download_v2',
      { planId },
      'POST',
      '/api/v2/downloads',
      { planId },
    );
    const downloadId = String(data.downloadId ?? '');
    const rawUrl = data.downloadUrl
      ? String(data.downloadUrl)
      : `/api/v2/downloads/${encodeURIComponent(downloadId)}/content`;
    return {
      downloadId,
      status: String(data.status ?? 'ready'),
      fileName: String(data.fileName ?? 'download.zip'),
      totalBytes: Number(data.totalBytes ?? 0),
      blake3Hash: data.blake3Hash ? String(data.blake3Hash) : null,
      downloadUrl: buildDownloadContentUrl(rawUrl),
    };
  },

  async createRestorePlan(req: RestorePlanRequest): Promise<RestorePlanResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'create_restore_plan_v2',
      { request: req },
      'POST',
      '/api/v2/restores/plan',
      req,
    );
    return {
      planId: String(data.planId ?? ''),
      commitId: String(data.commitId ?? req.commitId),
      versionLabel: data.versionLabel ? String(data.versionLabel) : undefined,
      targetDir: String(data.targetDir ?? req.targetDir ?? ''),
      isNewDir: Boolean(data.isNewDir ?? !req.inPlace),
      isInPlace: Boolean(data.isInPlace ?? req.inPlace),
      requiresSafetyBackup: Boolean(data.requiresSafetyBackup ?? req.inPlace),
      filesToWrite: Number(data.filesToWrite ?? 0),
      filesToOverwrite: Number(data.filesToOverwrite ?? 0),
      untrackedPreserved: Number(data.untrackedPreserved ?? 0),
      totalBytes: Number(data.totalBytes ?? 0),
      warnings: Array.isArray(data.warnings) ? data.warnings.map(String) : [],
      entries: Array.isArray(data.entries)
        ? (data.entries as RestorePlanResponse['entries'])
        : [],
    };
  },

  async executeRestoreV2(req: ExecuteRestoreV2Request): Promise<RestoreVersionResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'execute_restore_v2',
      { request: req },
      'POST',
      '/api/v2/restores',
      req,
    );
    return {
      restoredFiles: Number(data.restoredFiles ?? 0),
      targetDir: String(data.targetDir ?? req.targetDir ?? ''),
      safetyBackupVersionId: data.safetyBackupVersionId
        ? String(data.safetyBackupVersionId)
        : null,
      safetyBackupLabel: data.safetyBackupLabel ? String(data.safetyBackupLabel) : null,
    };
  },

  // ===========================================================================
  // M2W: Personal Workspace, Partial Commit, Shelves, Outbox & Space Release
  // ===========================================================================

  async listWorkspaces(): Promise<WorkspaceSummary[]> {
    const data = await callBackend<unknown>(
      'list_workspaces_v2',
      undefined,
      'GET',
      '/api/v2/workspaces',
    );
    const list = Array.isArray(data)
      ? data
      : Array.isArray((data as Record<string, unknown>)?.workspaces)
        ? ((data as Record<string, unknown>).workspaces as unknown[])
        : [];
    return list.map((w) => {
      const o = w as Record<string, unknown>;
      return {
        id: String(o.id ?? ''),
        name: String(o.name ?? '默认工作区'),
        localRoot: String(o.localRoot ?? ''),
        vaultId: o.vaultId ? String(o.vaultId) : null,
        copyCount: o.copyCount != null ? Number(o.copyCount) : undefined,
        createdAt: String(o.createdAt ?? new Date().toISOString()),
        updatedAt: String(o.updatedAt ?? o.createdAt ?? new Date().toISOString()),
      };
    });
  },

  async bindOrFetchWorkspace(
    req: BindOrFetchWorkspaceRequest,
  ): Promise<WorkingCopyStatus> {
    const data = await callBackend<Record<string, unknown>>(
      'bind_or_fetch_workspace_v2',
      { request: req },
      'POST',
      '/api/v2/workspaces',
      req,
    );
    const co = (data.copy as Record<string, unknown>) ?? data;
    return normalizeWorkingCopy(co);
  },

  async getWorkspaceStatus(workspaceId: string): Promise<WorkspaceStatusResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'get_workspace_status_v2',
      { workspaceId },
      'GET',
      `/api/v2/workspaces/${encodeURIComponent(workspaceId)}/status`,
    );
    return normalizeWorkspaceStatus(data, workspaceId);
  },

  async refreshWorkspace(workspaceId: string): Promise<WorkspaceStatusResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'refresh_workspace_v2',
      { workspaceId },
      'POST',
      `/api/v2/workspaces/${encodeURIComponent(workspaceId)}/refresh`,
      {},
    );
    return normalizeWorkspaceStatus(data, workspaceId);
  },

  async planWorkspaceAction(
    workspaceId: string,
    req: WorkspaceActionPlanRequest,
  ): Promise<WorkspaceActionPlanResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'plan_workspace_action_v2',
      { workspaceId, request: req },
      'POST',
      `/api/v2/workspaces/${encodeURIComponent(workspaceId)}/plan`,
      req,
    );
    const rawEntries = Array.isArray(data.entries) ? data.entries : [];
    const entries = rawEntries.map((e) => {
      const eo = e as Record<string, unknown>;
      return {
        relPath: String(eo.relPath ?? ''),
        role: (String(eo.role ?? 'other').toLowerCase() as FileRole) || 'other',
        blake3Hash: eo.blake3Hash ? String(eo.blake3Hash) : null,
        rawSize: Number(eo.rawSize ?? 0),
        action: String(eo.action ?? req.action),
        eligible: Boolean(eo.eligible ?? true),
        nasVerified: typeof eo.nasVerified === 'boolean' ? eo.nasVerified : undefined,
        referencedByOtherCopies:
          eo.referencedByOtherCopies != null ? Number(eo.referencedByOtherCopies) : undefined,
        skipReason: eo.skipReason ? String(eo.skipReason) : null,
      };
    });
    return {
      planId: String(data.planId ?? ''),
      copyId: String(data.copyId ?? req.copyId),
      action: (data.action as WorkspaceActionPlanResponse['action']) ?? req.action,
      managed: Boolean(data.managed ?? false),
      nasReachable: Boolean(data.nasReachable ?? false),
      nasCommitVerified: Boolean(data.nasCommitVerified ?? false),
      baseCommitId: data.baseCommitId ? String(data.baseCommitId) : null,
      baseVersionLabel: data.baseVersionLabel ? String(data.baseVersionLabel) : null,
      canExecute: Boolean(data.canExecute ?? false),
      eligibleFiles: Number(
        data.eligibleFiles ?? entries.filter((e) => e.eligible).length,
      ),
      skippedFiles: Number(
        data.skippedFiles ?? entries.filter((e) => !e.eligible).length,
      ),
      netBytesToFree: Number(data.netBytesToFree ?? 0),
      estimatedDownloadBytes: Number(data.estimatedDownloadBytes ?? 0),
      estimatedDiskBytes: Number(data.estimatedDiskBytes ?? 0),
      blockingReasons: Array.isArray(data.blockingReasons)
        ? data.blockingReasons.map(String)
        : [],
      warnings: Array.isArray(data.warnings) ? data.warnings.map(String) : [],
      entries,
    };
  },

  async applyWorkspacePlan(
    workspaceId: string,
    planId: string,
  ): Promise<WorkspaceApplyPlanResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'apply_workspace_plan_v2',
      { workspaceId, planId },
      'POST',
      `/api/v2/workspaces/${encodeURIComponent(workspaceId)}/apply`,
      { planId },
    );
    return {
      planId: String(data.planId ?? planId),
      action: (data.action as WorkspaceApplyPlanResponse['action']) ?? 'fetch',
      appliedFiles: Number(data.appliedFiles ?? 0),
      skippedFiles: Number(data.skippedFiles ?? 0),
      netBytesFreed: Number(data.netBytesFreed ?? 0),
      warnings: Array.isArray(data.warnings) ? data.warnings.map(String) : [],
    };
  },

  async submitWorkspaceChanges(
    workspaceId: string,
    req: WorkspaceSubmitRequest,
  ): Promise<WorkspaceSubmitResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'submit_workspace_changes_v2',
      { workspaceId, request: req },
      'POST',
      `/api/v2/workspaces/${encodeURIComponent(workspaceId)}/submit`,
      req,
    );
    return {
      commitId: String(data.commitId ?? data.versionId ?? ''),
      versionLabel: String(data.versionLabel ?? 'v1.0'),
      branchName: String(data.branchName ?? req.branchName),
      outboxId: data.outboxId ? String(data.outboxId) : null,
      outboxStatus:
        (data.outboxStatus as WorkspaceSubmitResponse['outboxStatus']) ?? 'pending',
      totalFiles: Number(data.totalFiles ?? 0),
      baselineReusedCount: Number(data.baselineReusedCount ?? 0),
      modifiedCommittedCount: Number(data.modifiedCommittedCount ?? req.selectedPaths.length),
      uploadedBytes: data.uploadedBytes != null ? Number(data.uploadedBytes) : undefined,
      errorCode: data.errorCode ? String(data.errorCode) : null,
      errorMessage: data.errorMessage ? String(data.errorMessage) : null,
    };
  },

  async listShelves(workspaceId: string): Promise<ShelfEntry[]> {
    const data = await callBackend<unknown>(
      'list_shelves_v2',
      { workspaceId },
      'GET',
      `/api/v2/workspaces/${encodeURIComponent(workspaceId)}/shelves`,
    );
    const list = Array.isArray(data)
      ? data
      : Array.isArray((data as Record<string, unknown>)?.shelves)
        ? ((data as Record<string, unknown>).shelves as unknown[])
        : [];
    return list.map((s) => normalizeShelf(s as Record<string, unknown>));
  },

  async createShelf(
    workspaceId: string,
    req: CreateShelfRequest,
  ): Promise<ShelfEntry> {
    const data = await callBackend<Record<string, unknown>>(
      'create_shelf_v2',
      { workspaceId, request: req },
      'POST',
      `/api/v2/workspaces/${encodeURIComponent(workspaceId)}/shelves`,
      req,
    );
    return normalizeShelf((data.shelf as Record<string, unknown>) ?? data);
  },

  async applyShelf(
    workspaceId: string,
    shelfId: string,
    dropAfterApply = false,
  ): Promise<{ appliedFiles: number; warnings: string[] }> {
    const data = await callBackend<Record<string, unknown>>(
      'apply_shelf_v2',
      { workspaceId, shelfId, dropAfterApply },
      'POST',
      `/api/v2/workspaces/${encodeURIComponent(workspaceId)}/shelves/${encodeURIComponent(shelfId)}/apply`,
      { dropAfterApply },
    );
    return {
      appliedFiles: Number(data.appliedFiles ?? 0),
      warnings: Array.isArray(data.warnings) ? data.warnings.map(String) : [],
    };
  },

  // ===========================================================================
  // M3G: Global Storage Stats & Estimate
  // ===========================================================================

  async getStorageStats(): Promise<StorageStatsResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'get_storage_stats_v2',
      undefined,
      'GET',
      '/api/v2/storage/stats',
    );
    const perCharRaw = Array.isArray(data.perCharacter) ? data.perCharacter : [];
    const totalLogicalBytes = Number(data.totalLogicalBytes ?? 0);
    const perCharacterUniqueSumBytes = Number(
      data.perCharacterUniqueSumBytes ?? totalLogicalBytes,
    );
    const globalUniqueFileBytes = Number(
      data.globalUniqueFileBytes ?? perCharacterUniqueSumBytes,
    );
    const crossCharacterSavedBytes = Number(
      data.crossCharacterSavedBytes ??
        Math.max(0, perCharacterUniqueSumBytes - globalUniqueFileBytes),
    );
    return {
      totalLogicalBytes,
      perCharacterUniqueSumBytes,
      globalUniqueFileBytes,
      crossCharacterSavedBytes,
      globalUniqueChunkBytes: Number(
        data.globalUniqueChunkBytes ?? globalUniqueFileBytes,
      ),
      compressedPayloadBytes: Number(data.compressedPayloadBytes ?? 0),
      dbAndIndexBytes: Number(data.dbAndIndexBytes ?? 0),
      cacheBytes: Number(data.cacheBytes ?? 0),
      exportsBytes: Number(data.exportsBytes ?? 0),
      workspaceCopiesBytes: Number(data.workspaceCopiesBytes ?? 0),
      totalFiles: Number(data.totalFiles ?? 0),
      uniqueFiles: Number(data.uniqueFiles ?? 0),
      totalChunks: Number(data.totalChunks ?? 0),
      uniqueChunks: Number(data.uniqueChunks ?? 0),
      chunkedFiles: Number(data.chunkedFiles ?? 0),
      wholeBlobFiles: Number(data.wholeBlobFiles ?? 0),
      perCharacter: perCharRaw.map((c) => {
        const co = c as Record<string, unknown>;
        return {
          characterName: String(co.characterName ?? '未分类'),
          variantCount: Number(co.variantCount ?? 0),
          fileCount: Number(co.fileCount ?? 0),
          logicalBytes: Number(co.logicalBytes ?? 0),
          uniqueBytes: Number(co.uniqueBytes ?? 0),
          storedBytes: Number(co.storedBytes ?? 0),
        };
      }),
      measuredAt: data.measuredAt ? String(data.measuredAt) : null,
    };
  },

  async estimateStorage(pathsOrHashes: {
    paths?: string[];
    hashes?: string[];
  }): Promise<StorageEstimateResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'estimate_storage_v2',
      { request: pathsOrHashes },
      'POST',
      '/api/v2/storage/estimate',
      pathsOrHashes,
    );
    return {
      fileCount: Number(data.fileCount ?? 0),
      logicalBytes: Number(data.logicalBytes ?? 0),
      estimatedNewBytes: Number(data.estimatedNewBytes ?? 0),
      dedupRatio: Number(data.dedupRatio ?? 0),
    };
  },

  async runVaultGc(dryRun = true): Promise<GcV2Report> {
    const data = await callBackend<Record<string, unknown>>(
      'gc_vault_v2',
      { dryRun },
      'POST',
      '/api/v2/vault/gc',
      { dryRun },
    );
    return {
      dryRun: Boolean(data.dryRun ?? dryRun),
      rootCommits: Number(data.rootCommits ?? 0),
      reachableCommits: Number(data.reachableCommits ?? 0),
      reachableFiles: Number(data.reachableFiles ?? 0),
      reachableChunks: Number(data.reachableChunks ?? 0),
      candidateVersions: Number(data.candidateVersions ?? 0),
      removedVersions: Number(data.removedVersions ?? 0),
      candidateBlobs: Number(data.candidateBlobs ?? 0),
      candidateChunks: Number(data.candidateChunks ?? 0),
      removedBlobs: Number(data.removedBlobs ?? 0),
      removedChunks: Number(data.removedChunks ?? 0),
      orphanDiskFiles: Number(data.orphanDiskFiles ?? 0),
      orphanDiskBytes: Number(data.orphanDiskBytes ?? 0),
      expiredExportFiles: Number(data.expiredExportFiles ?? 0),
      expiredExportBytes: Number(data.expiredExportBytes ?? 0),
      orphanThumbnailFiles: Number(data.orphanThumbnailFiles ?? 0),
      orphanThumbnailBytes: Number(data.orphanThumbnailBytes ?? 0),
      reclaimableBytes: Number(data.reclaimableBytes ?? 0),
      reclaimedBytes: Number(data.reclaimedBytes ?? 0),
      retainedReasons: Array.isArray(data.retainedReasons)
        ? data.retainedReasons.map(String)
        : [],
    };
  },

  async deleteVersions(
    assetOrVariantId: string,
    req: DeleteVersionsRequest,
  ): Promise<DeleteVersionsReport> {
    const payload = {
      versionIds: req.versionIds,
      dryRun: req.dryRun ?? true,
      skipProtected: req.skipProtected ?? false,
      runGc: req.runGc ?? true,
    };
    const data = await callBackend<Record<string, unknown>>(
      'delete_versions_v2',
      { assetId: assetOrVariantId, request: payload },
      'POST',
      `/api/v2/assets/${encodeURIComponent(assetOrVariantId)}/versions/delete`,
      payload,
    );
    return {
      assetId: String(data.assetId ?? assetOrVariantId),
      dryRun: Boolean(data.dryRun ?? payload.dryRun),
      requestedCount: Number(data.requestedCount ?? req.versionIds.length),
      deletable: Array.isArray(data.deletable)
        ? (data.deletable as Record<string, unknown>[]).map((d) => ({
            versionId: String(d.versionId ?? ''),
            versionLabel: String(d.versionLabel ?? ''),
            branchName: String(d.branchName ?? 'main'),
            message: String(d.message ?? ''),
            createdAt: String(d.createdAt ?? ''),
            fileCount: Number(d.fileCount ?? 0),
            rawSize: Number(d.rawSize ?? 0),
            exclusiveBytes: Number(d.exclusiveBytes ?? 0),
          }))
        : [],
      protected: Array.isArray(data.protected)
        ? (data.protected as Record<string, unknown>[]).map((p) => ({
            versionId: String(p.versionId ?? ''),
            versionLabel: String(p.versionLabel ?? ''),
            branchName: String(p.branchName ?? 'main'),
            reasons: Array.isArray(p.reasons) ? p.reasons.map(String) : [],
          }))
        : [],
      deletedVersionIds: Array.isArray(data.deletedVersionIds)
        ? data.deletedVersionIds.map(String)
        : [],
      reparentedCommits: Array.isArray(data.reparentedCommits)
        ? (data.reparentedCommits as Record<string, unknown>[]).map((r) => ({
            commitId: String(r.commitId ?? ''),
            versionLabel: String(r.versionLabel ?? ''),
            oldParents: Array.isArray(r.oldParents) ? r.oldParents.map(String) : [],
            newParents: Array.isArray(r.newParents) ? r.newParents.map(String) : [],
          }))
        : [],
      estimatedReclaimableBytes: Number(data.estimatedReclaimableBytes ?? 0),
      reclaimableBlobs: Number(data.reclaimableBlobs ?? 0),
      reclaimableChunks: Number(data.reclaimableChunks ?? 0),
      sharedProtectedFiles: Number(data.sharedProtectedFiles ?? 0),
      sharedProtectedChunks: Number(data.sharedProtectedChunks ?? 0),
      removedBlobs: Number(data.removedBlobs ?? 0),
      removedChunks: Number(data.removedChunks ?? 0),
      reclaimedBytes: Number(data.reclaimedBytes ?? 0),
      remainingVersions: Number(data.remainingVersions ?? 0),
    };
  },

  // ===========================================================================
  // M4L: PMX + VMD Read-Only Analysis & Compatibility Preview
  // ===========================================================================

  async previewCompatibility(
    req: CompatibilityPreviewRequest,
  ): Promise<CompatibilityPreviewResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'preview_compatibility_v2',
      { request: req },
      'POST',
      '/api/v2/compatibility/preview',
      req,
    );
    return {
      pmxFileName: String(data.pmxFileName ?? ''),
      vmdFileName: String(data.vmdFileName ?? ''),
      analyzerEngine: String(data.analyzerEngine ?? 'rust-native'),
      parserBuild: data.parserBuild ? String(data.parserBuild) : null,
      isCameraOnly: Boolean(data.isCameraOnly ?? false),
      isPose: Boolean(data.isPose ?? false),
      notApplicable: Boolean(data.notApplicable ?? data.isCameraOnly ?? false),
      notApplicableReason: data.notApplicableReason
        ? String(data.notApplicableReason)
        : null,
      boneCoveragePct: Number(data.boneCoveragePct ?? 0),
      morphCoveragePct: Number(data.morphCoveragePct ?? 0),
      totalVmdBones: Number(data.totalVmdBones ?? 0),
      matchedBonesCount: Number(data.matchedBonesCount ?? 0),
      totalVmdMorphs: Number(data.totalVmdMorphs ?? 0),
      matchedMorphsCount: Number(data.matchedMorphsCount ?? 0),
      totalBoneKeyframes: Number(data.totalBoneKeyframes ?? 0),
      totalMorphKeyframes: Number(data.totalMorphKeyframes ?? 0),
      maxFrame: Number(data.maxFrame ?? 0),
      matchedBones: Array.isArray(data.matchedBones)
        ? (data.matchedBones as CompatibilityPreviewResponse['matchedBones'])
        : [],
      missingBones: Array.isArray(data.missingBones)
        ? data.missingBones.map(String)
        : [],
      matchedMorphs: Array.isArray(data.matchedMorphs)
        ? (data.matchedMorphs as CompatibilityPreviewResponse['matchedMorphs'])
        : [],
      missingMorphs: Array.isArray(data.missingMorphs)
        ? data.missingMorphs.map(String)
        : [],
      warnings: Array.isArray(data.warnings)
        ? (data.warnings as CompatibilityPreviewResponse['warnings'])
        : [],
      physicsVerified: Boolean(data.physicsVerified ?? false),
      discrepancyNotes: Array.isArray(data.discrepancyNotes)
        ? data.discrepancyNotes.map(String)
        : [],
    };
  },

  async getFileAnalysis(
    commitId: string,
    fileId: string,
  ): Promise<FileAnalysisResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'get_file_analysis_v2',
      { commitId, fileId },
      'GET',
      `/api/v2/commits/${encodeURIComponent(commitId)}/files/${encodeURIComponent(fileId)}/analysis`,
    );
    return {
      fileId: String(data.fileId ?? fileId),
      commitId: String(data.commitId ?? commitId),
      fileHash: String(data.fileHash ?? ''),
      role: (String(data.role ?? 'other').toLowerCase() as FileRole) || 'other',
      engine: String(data.engine ?? 'rust-native'),
      parserBuild: data.parserBuild ? String(data.parserBuild) : null,
      summary:
        data.summary && typeof data.summary === 'object'
          ? (data.summary as Record<string, unknown>)
          : {},
      warnings: Array.isArray(data.warnings) ? data.warnings.map(String) : [],
      cachedAt: data.cachedAt ? String(data.cachedAt) : null,
    };
  },

  // ===========================================================================
  // M4: Parts Wardrobe Indexing, Dynamic Slot Registry, Bindings & L2 Extraction
  // ===========================================================================

  async getPartSlots(): Promise<PartSlotRegistryResponse> {
    try {
      const data = await callBackend<Record<string, unknown>>(
        'get_part_slots_v2',
        undefined,
        'GET',
        '/api/v2/parts/slots',
      );
      const rawSlots = Array.isArray(data?.slots)
        ? data.slots.map((s) => normalizePartSlotDefinition(s as Record<string, unknown>))
        : [];
      const rawDefaults = Array.isArray(data?.defaults)
        ? data.defaults.map((s) => normalizePartSlotDefinition(s as Record<string, unknown>))
        : DEFAULT_PART_SLOTS.map((s) => ({ ...s, keywords: [...s.keywords] }));
      return {
        slots: ensurePartSlotRegistry(rawSlots),
        defaults: rawDefaults.length > 0 ? rawDefaults : DEFAULT_PART_SLOTS,
      };
    } catch (err) {
      if (
        err instanceof ApiHttpError &&
        (err.status === 404 || err.status === 405 || err.status === 501)
      ) {
        const defaults = DEFAULT_PART_SLOTS.map((s) => ({ ...s, keywords: [...s.keywords] }));
        return { slots: defaults, defaults };
      }
      throw err;
    }
  },

  async savePartSlots(slots: PartSlotDefinition[]): Promise<PartSlotRegistryResponse> {
    const payload = { slots };
    const data = await callBackend<Record<string, unknown>>(
      'save_part_slots_v2',
      { request: payload },
      'PUT',
      '/api/v2/parts/slots',
      payload,
    );
    const rawSlots = Array.isArray(data?.slots)
      ? data.slots.map((s) => normalizePartSlotDefinition(s as Record<string, unknown>))
      : slots;
    const rawDefaults = Array.isArray(data?.defaults)
      ? data.defaults.map((s) => normalizePartSlotDefinition(s as Record<string, unknown>))
      : DEFAULT_PART_SLOTS.map((s) => ({ ...s, keywords: [...s.keywords] }));
    return {
      slots: ensurePartSlotRegistry(rawSlots),
      defaults: rawDefaults.length > 0 ? rawDefaults : DEFAULT_PART_SLOTS,
    };
  },

  async verifyCommitAssembly(
    commitId: string,
    req: VerifyAssemblyRequest = {},
  ): Promise<AssemblyConsistencyReport> {
    const data = await callBackend<Record<string, unknown>>(
      'verify_commit_assembly_v2',
      { commitId, request: req },
      'POST',
      `/api/v2/commits/${encodeURIComponent(commitId)}/verify-assembly`,
      req,
    );
    return {
      schemaVersion: Number(data.schemaVersion ?? 1),
      passed: Boolean(data.passed ?? data.ok ?? false),
      engine: String(data.engine ?? 'blender-consistency-v1'),
      blenderVersion: data.blenderVersion ? String(data.blenderVersion) : null,
      blendPath: data.blendPath ? String(data.blendPath) : null,
      summary:
        data.summary && typeof data.summary === 'object'
          ? (data.summary as AssemblyConsistencyReport['summary'])
          : null,
      meshes: Array.isArray(data.meshes)
        ? (data.meshes as AssemblyConsistencyReport['meshes'])
        : [],
      driversChecked: Number(data.driversChecked ?? 0),
      brokenDrivers: Array.isArray(data.brokenDrivers)
        ? (data.brokenDrivers as AssemblyConsistencyReport['brokenDrivers'])
        : [],
      shapeKeyErrors: Array.isArray(data.shapeKeyErrors)
        ? (data.shapeKeyErrors as AssemblyConsistencyReport['shapeKeyErrors'])
        : [],
      poseChecks: Array.isArray(data.poseChecks)
        ? (data.poseChecks as AssemblyConsistencyReport['poseChecks'])
        : [],
      referenceParity:
        data.referenceParity && typeof data.referenceParity === 'object'
          ? (data.referenceParity as AssemblyConsistencyReport['referenceParity'])
          : null,
      missingObjects: Array.isArray(data.missingObjects) ? data.missingObjects.map(String) : [],
      missingImages: Array.isArray(data.missingImages) ? data.missingImages.map(String) : [],
      missingLibraries: Array.isArray(data.missingLibraries)
        ? data.missingLibraries.map(String)
        : [],
      warnings: Array.isArray(data.warnings) ? data.warnings.map(String) : [],
      errors: Array.isArray(data.errors) ? data.errors.map(String) : [],
    };
  },

  async indexParts(req: IndexPartsRequest): Promise<IndexPartsResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'index_parts_v2',
      { request: req },
      'POST',
      '/api/v2/parts/index',
      req,
    );
    const parts = Array.isArray(data.parts)
      ? (data.parts as PartItem[])
      : [];
    return {
      commitId: String(data.commitId ?? req.commitId),
      indexedCount: Number(data.indexedCount ?? parts.length),
      preservedBindings: Number(data.preservedBindings ?? 0),
      needsRebindCount: Number(data.needsRebindCount ?? 0),
      parts,
      warnings: Array.isArray(data.warnings) ? data.warnings.map(String) : [],
    };
  },

  async searchParts(query: SearchPartsQuery = {}): Promise<PartItem[]> {
    const params = new URLSearchParams();
    if (query.q?.trim()) params.set('q', query.q.trim());
    if (query.slot && query.slot !== 'all') params.set('slot', query.slot);
    if (query.character?.trim()) params.set('character', query.character.trim());
    if (query.format) params.set('format', query.format);
    if (query.level) params.set('level', query.level);
    if (query.includeExcluded) params.set('includeExcluded', 'true');
    const qs = params.toString();
    const data = await callBackend<unknown>(
      'search_parts_v2',
      { query },
      'GET',
      `/api/v2/parts${qs ? `?${qs}` : ''}`,
    );
    const list = Array.isArray(data)
      ? data
      : Array.isArray((data as Record<string, unknown>)?.parts)
        ? ((data as Record<string, unknown>).parts as unknown[])
        : [];
    return list as PartItem[];
  },

  async updatePartBinding(
    partId: string,
    req: UpdatePartBindingRequest,
  ): Promise<PartItem> {
    const data = await callBackend<Record<string, unknown>>(
      'update_part_binding_v2',
      { partId, request: req },
      'PATCH',
      `/api/v2/parts/${encodeURIComponent(partId)}/binding`,
      req,
    );
    return ((data.part as unknown) ?? data) as PartItem;
  },

  async extractPart(
    partId: string,
    req: ExtractPartRequest = {},
  ): Promise<ExtractPartResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'extract_part_v2',
      { partId, request: req },
      'POST',
      `/api/v2/parts/${encodeURIComponent(partId)}/extract`,
      req,
    );
    return {
      partAssetId: String(data.partAssetId ?? data.assetId ?? ''),
      commitId: String(data.commitId ?? ''),
      versionLabel: String(data.versionLabel ?? 'v1.0'),
      partName: String(data.partName ?? req.partName ?? ''),
      level: (String(data.level ?? 'L2') as ExtractPartResponse['level']) || 'L2',
      fileCount: Number(data.fileCount ?? 0),
      totalBytes: Number(data.totalBytes ?? 0),
      warnings: Array.isArray(data.warnings) ? data.warnings.map(String) : [],
      preservedDocFiles: Array.isArray(data.preservedDocFiles)
        ? data.preservedDocFiles.map(String)
        : undefined,
    };
  },

  // ===========================================================================
  // M5: Motion & Audio Studio
  // ===========================================================================

  async getMediaTracks(assetOrCommitId: string): Promise<MediaTracksResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'get_media_tracks_v2',
      { assetId: assetOrCommitId },
      'GET',
      `/api/v2/media/${encodeURIComponent(assetOrCommitId)}/tracks`,
    );
    return {
      assetId: String(data.assetId ?? assetOrCommitId),
      assetName: String(data.assetName ?? ''),
      commitId: String(data.commitId ?? ''),
      versionLabel: String(data.versionLabel ?? 'v1.0'),
      tracks: Array.isArray(data.tracks)
        ? (data.tracks as MediaTracksResponse['tracks'])
        : [],
      audioInfos: Array.isArray(data.audioInfos)
        ? (data.audioInfos as AudioInfoResponse[])
        : [],
      pairings: Array.isArray(data.pairings)
        ? (data.pairings as AudioPairingCandidate[])
        : [],
    };
  },

  async previewAudioPairings(commitId: string): Promise<AudioPairingCandidate[]> {
    if (!isTauriRuntime() || isUsingRemoteNasSource()) throw new Error('请在动作工作台本机匹配音频');
    const data = await callBackend<unknown>(
      'preview_audio_pairings_v2',
      { commitId },
      'POST',
      '/api/v2/media/pairings/preview',
      { commitId },
    );
    const list = Array.isArray(data)
      ? data
      : Array.isArray((data as Record<string, unknown>)?.pairings)
        ? ((data as Record<string, unknown>).pairings as unknown[])
        : [];
    return list as AudioPairingCandidate[];
  },

  async saveMediaTracks(
    assetId: string,
    req: SaveMediaTracksRequest,
  ): Promise<SaveMediaTracksResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'save_media_tracks_v2',
      { assetId, request: req },
      'POST',
      `/api/v2/media/${encodeURIComponent(assetId)}/tracks`,
      req,
    );
    return {
      commitId: String(data.commitId ?? ''),
      versionLabel: String(data.versionLabel ?? 'v1.0'),
      branchName: String(data.branchName ?? req.branchName ?? 'main'),
      reusedAudioBlob: Boolean(data.reusedAudioBlob ?? true),
      trackCount: Number(data.trackCount ?? req.tracks.length),
    };
  },

  async getAudioInfo(commitId: string, fileId: string): Promise<AudioInfoResponse> {
    if (!isTauriRuntime() || isUsingRemoteNasSource()) throw new Error('请在动作工作台本机读取波形');
    const data = await callBackend<Record<string, unknown>>(
      'get_audio_info_v2',
      { commitId, fileId },
      'GET',
      `/api/v2/commits/${encodeURIComponent(commitId)}/files/${encodeURIComponent(fileId)}/audio-info`,
    );
    return data as unknown as AudioInfoResponse;
  },

  // ===========================================================================
  // M6: Interactive 3D Preview Payload
  // ===========================================================================

  async getPreview3d(
    commitId: string,
    opts?: import('../preview/load').PreviewOptions,
  ): Promise<Preview3dResponse> {
    if (!isTauriRuntime() || isUsingRemoteNasSource()) {
      const { loadModel } = await import('../preview/load');
      return loadModel(id => vaultApi.getCommitManifest(id), buildCommitFileDownloadUrl, buildRawFileUrl, commitId, opts ?? {});
    }
    const params = new URLSearchParams();
    if (opts?.fileId) params.set('fileId', opts.fileId);
    if (opts?.compareCommitId) params.set('compareCommitId', opts.compareCommitId);
    if (opts?.compareFileId) params.set('compareFileId', opts.compareFileId);
    const qs = params.toString();
    const data = await callBackend<Record<string, unknown>>(
      'get_preview_3d_v2',
      { commitId, ...opts },
      'GET',
      `/api/v2/commits/${encodeURIComponent(commitId)}/preview-3d${qs ? `?${qs}` : ''}`,
    );
    const rawPrimary = ((data.primary as Record<string, unknown>) ?? data) as Record<string, unknown>;
    const rawCompare =
      data.compare && typeof data.compare === 'object'
        ? (data.compare as Record<string, unknown>)
        : null;
    const rawDiff =
      data.vertexDiff && typeof data.vertexDiff === 'object'
        ? (data.vertexDiff as Record<string, unknown>)
        : null;
    const rawMask = Array.isArray(rawDiff?.vertexMask)
      ? (rawDiff!.vertexMask as number[])
      : Array.isArray(rawDiff?.mask)
        ? (rawDiff!.mask as number[])
        : undefined;

    const { payload: primary, expandedMask } = normalizePreview3dPayload(
      rawPrimary,
      commitId,
      rawMask,
    );
    const compare = rawCompare
      ? normalizePreview3dPayload(rawCompare, opts?.compareCommitId ?? '').payload
      : null;

    const vertexDiff: Preview3dResponse['vertexDiff'] = rawDiff
      ? {
          topologyMatched: Boolean(rawDiff.topologyMatched ?? false),
          coveragePct: Number(rawDiff.coveragePct ?? 0),
          reason: rawDiff.reason ? String(rawDiff.reason) : null,
          changedVertexCount: Number(
            rawDiff.changedVertexCount ??
              Number(rawDiff.weightChangedCount ?? 0) + Number(rawDiff.positionChangedCount ?? 0),
          ),
          weightChangedCount: Number(rawDiff.weightChangedCount ?? 0),
          positionChangedCount: Number(rawDiff.positionChangedCount ?? 0),
          vertexMask: expandedMask ?? rawMask,
        }
      : null;

    return {
      primary,
      compare,
      vertexDiff,
      disclaimer: String(
        data.disclaimer ??
          rawPrimary.disclaimer ??
          '预览器仅展示几何、材质分区、骨架与刚体结构；未复现 MMD 专属着色器、驱动与物理模拟。',
      ),
    };
  },

  async getCommitPreviewSources(
    commitId: string,
  ): Promise<CommitPreviewSourcesResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'get_commit_preview_sources_v2',
      { commitId },
      'GET',
      `/api/v2/commits/${encodeURIComponent(commitId)}/preview-sources`,
    );
    return normalizeCommitPreviewSources(data, commitId);
  },

  async generateCommitPreviewGlb(
    commitId: string,
    req: GenerateCommitPreviewGlbRequest = {},
  ): Promise<GeneratePreviewGlbResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'generate_commit_preview_glb_v2',
      { commitId, request: req },
      'POST',
      `/api/v2/commits/${encodeURIComponent(commitId)}/preview-glb`,
      req,
    );
    const rawPreview = (data.preview as Record<string, unknown>) ?? {};
    return {
      commitId: String(data.commitId ?? commitId),
      fileId: String(data.fileId ?? ''),
      fileName: String(data.fileName ?? ''),
      generated: Boolean(data.generated ?? false),
      cached: Boolean(data.cached ?? false),
      preview: normalizePreviewGlbMeta(rawPreview),
    };
  },

  // ===========================================================================
  // M7 + M8 + M9: Outfit Combiner, L3 Assembly, Adaptations & Jobs
  // ===========================================================================

  async resolveAssembly(req: ResolveAssemblyRequest): Promise<ResolveAssemblyResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'resolve_assembly_v2',
      { request: req },
      'POST',
      '/api/v2/assemblies/resolve',
      req,
    );
    return data as unknown as ResolveAssemblyResponse;
  },

  async saveAssembly(req: SaveAssemblyRequest): Promise<SaveAssemblyResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'save_assembly_v2',
      { request: req },
      'POST',
      '/api/v2/assemblies/save',
      req,
    );
    return {
      assetId: String(data.assetId ?? ''),
      commitId: String(data.commitId ?? ''),
      versionLabel: String(data.versionLabel ?? 'v1.0'),
      kind: data.kind === 'scene' ? 'scene' : 'outfit',
      slotCount: Number(data.slotCount ?? req.slots.length),
    };
  },

  async buildAssembly(req: BuildAssemblyRequest): Promise<BuildAssemblyResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'build_assembly_v2',
      { request: req },
      'POST',
      '/api/v2/assemblies/build',
      req,
    );
    const rawUrl = data.downloadUrl ? String(data.downloadUrl) : null;
    const rawReport =
      data.verificationReport && typeof data.verificationReport === 'object'
        ? (data.verificationReport as Record<string, unknown>)
        : null;
    const rawPmxSummary =
      rawReport?.pmxSummary && typeof rawReport.pmxSummary === 'object'
        ? (rawReport.pmxSummary as Record<string, unknown>)
        : null;
    const verificationReport: BuildAssemblyResponse['verificationReport'] = rawReport
      ? {
          ok: Boolean(rawReport.ok ?? rawReport.status === 'ok'),
          engine: rawReport.engine
            ? String(rawReport.engine)
            : rawReport.parserBuildId
              ? String(rawReport.parserBuildId)
              : rawReport.backend
                ? String(rawReport.backend)
                : undefined,
          vertexCount:
            rawReport.vertexCount != null
              ? Number(rawReport.vertexCount)
              : rawPmxSummary?.vertexCount != null
                ? Number(rawPmxSummary.vertexCount)
                : undefined,
          boneCount:
            rawReport.boneCount != null
              ? Number(rawReport.boneCount)
              : rawPmxSummary?.boneCount != null
                ? Number(rawPmxSummary.boneCount)
                : undefined,
          materialCount:
            rawReport.materialCount != null
              ? Number(rawReport.materialCount)
              : rawPmxSummary?.materialCount != null
                ? Number(rawPmxSummary.materialCount)
                : undefined,
          missingTextures: Array.isArray(rawReport.missingTextures)
            ? rawReport.missingTextures.map(String)
            : [],
          warnings: Array.isArray(rawReport.warnings) ? rawReport.warnings.map(String) : [],
          errors: Array.isArray(rawReport.errors) ? rawReport.errors.map(String) : [],
          physicsVerified: Boolean(rawReport.physicsVerified ?? false),
          exactRestoreAttempted: Boolean(rawReport.exactRestoreAttempted ?? false),
          exactRestoreVerified: Boolean(rawReport.exactRestoreVerified ?? false),
          sourceBlake3: rawReport.sourceBlake3 ? String(rawReport.sourceBlake3) : null,
          outputBlake3: rawReport.outputBlake3 ? String(rawReport.outputBlake3) : null,
          fallbackReason: rawReport.fallbackReason ? String(rawReport.fallbackReason) : null,
          preservedDocFiles: Array.isArray(rawReport.preservedDocFiles)
            ? rawReport.preservedDocFiles.map(String)
            : undefined,
          consistencyReport:
            rawReport.consistencyReport && typeof rawReport.consistencyReport === 'object'
              ? (rawReport.consistencyReport as AssemblyConsistencyReport)
              : null,
        }
      : null;

    return {
      jobId: String(data.jobId ?? ''),
      status: (String(data.status ?? 'queued') as BuildAssemblyResponse['status']) || 'queued',
      targetFormat:
        (String(data.targetFormat ?? req.targetFormat) as BuildAssemblyResponse['targetFormat']) ||
        req.targetFormat,
      downloadUrl: rawUrl ? buildDownloadContentUrl(rawUrl) : null,
      outputAssetId: data.outputAssetId ? String(data.outputAssetId) : null,
      outputCommitId: data.outputCommitId ? String(data.outputCommitId) : null,
      preservedDocFiles: Array.isArray(data.preservedDocFiles)
        ? data.preservedDocFiles.map(String)
        : rawReport && Array.isArray(rawReport.preservedDocFiles)
          ? rawReport.preservedDocFiles.map(String)
          : undefined,
      verificationReport,
    };
  },

  async createAdaptation(req: CreateAdaptationRequest): Promise<CreateAdaptationResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'create_adaptation_v2',
      { request: req },
      'POST',
      '/api/v2/adaptations',
      req,
    );
    return {
      assetId: String(data.assetId ?? ''),
      commitId: String(data.commitId ?? ''),
      versionLabel: String(data.versionLabel ?? 'v1.0'),
      origin: String(data.origin ?? 'adaptation'),
    };
  },

  async getJob(jobId: string): Promise<JobStatusRecord> {
    const data = await callBackend<Record<string, unknown>>(
      'get_job_v2',
      { jobId },
      'GET',
      `/api/v2/jobs/${encodeURIComponent(jobId)}`,
    );
    const rawUrl = data.downloadUrl ? String(data.downloadUrl) : null;
    const rawProgress = Number(data.progress ?? 0);
    const normalizedProgress =
      rawProgress >= 0 && rawProgress <= 1 ? Math.round(rawProgress * 100) : Math.round(rawProgress);
    const rawResult =
      (data.result && typeof data.result === 'object'
        ? data.result
        : data.resultJson && typeof data.resultJson === 'object'
          ? data.resultJson
          : null) as Record<string, unknown> | null;
    return {
      id: String(data.id ?? jobId),
      kind: String(data.kind ?? 'assembly'),
      status: (String(data.status ?? 'running') as JobStatusRecord['status']) || 'running',
      progress: Math.min(100, Math.max(0, normalizedProgress)),
      stage: String(data.stage ?? ''),
      message: String(data.message ?? ''),
      errorCode: data.errorCode ? String(data.errorCode) : null,
      errorDetail: data.errorDetail ? String(data.errorDetail) : null,
      result: rawResult,
      artifactPath: data.artifactPath ? String(data.artifactPath) : null,
      downloadUrl: rawUrl ? buildDownloadContentUrl(rawUrl) : null,
      createdAt: String(data.createdAt ?? new Date().toISOString()),
      updatedAt: String(data.updatedAt ?? new Date().toISOString()),
    };
  },

  async cancelJob(jobId: string): Promise<JobStatusRecord> {
    const data = await callBackend<Record<string, unknown>>(
      'cancel_job_v2',
      { jobId },
      'POST',
      `/api/v2/jobs/${encodeURIComponent(jobId)}/cancel`,
      {},
    );
    return {
      id: String(data.id ?? jobId),
      kind: String(data.kind ?? 'assembly'),
      status: (String(data.status ?? 'cancelled') as JobStatusRecord['status']) || 'cancelled',
      progress: Number(data.progress ?? 0),
      stage: String(data.stage ?? 'cancelled'),
      message: String(data.message ?? '任务已取消'),
      errorCode: data.errorCode ? String(data.errorCode) : null,
      errorDetail: data.errorDetail ? String(data.errorDetail) : null,
      result: null,
      artifactPath: null,
      downloadUrl: null,
      createdAt: String(data.createdAt ?? new Date().toISOString()),
      updatedAt: String(data.updatedAt ?? new Date().toISOString()),
    };
  },

  // ===========================================================================
  // Custom Library Groups / Categories & Custom Asset Types (#108 / #109)
  // ===========================================================================

  async listAssetsV2(): Promise<AssetRecord[]> {
    const data = await callBackend<unknown>(
      'list_assets_v2',
      undefined,
      'GET',
      '/api/v2/assets',
    );
    const list = Array.isArray(data)
      ? data
      : Array.isArray((data as Record<string, unknown>)?.assets)
        ? ((data as Record<string, unknown>).assets as unknown[])
        : [];
    return list.map((item) => {
      const a = item as Record<string, unknown>;
      return {
        id: String(a.id ?? ''),
        kind: String(a.kind ?? 'model'),
        name: String(a.name ?? ''),
        legacyVariantId: a.legacyVariantId ? String(a.legacyVariantId) : null,
        origin: String(a.origin ?? 'workspace_scan'),
        status: String(a.status ?? 'active'),
        workspaceId: a.workspaceId ? String(a.workspaceId) : null,
        workDir: a.workDir ? String(a.workDir) : null,
        availability: a.availability as AssetAvailability | undefined,
        categoryIds: Array.isArray(a.categoryIds) ? a.categoryIds.map(String) : [],
        createdAt: String(a.createdAt ?? ''),
        updatedAt: String(a.updatedAt ?? ''),
      };
    });
  },

  async listCategories(): Promise<CategoriesListResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'list_categories_v2',
      undefined,
      'GET',
      '/api/v2/categories',
    );
    const rawCats = Array.isArray(data.categories) ? data.categories : [];
    const categories: CategoryRecord[] = rawCats.map((c) => {
      const o = c as Record<string, unknown>;
      return {
        id: String(o.id ?? ''),
        parentId: o.parentId ? String(o.parentId) : null,
        name: String(o.name ?? ''),
        kind: String(o.kind ?? 'custom'),
        color: String(o.color ?? '#38bdf8'),
        icon: String(o.icon ?? 'folder'),
        sortOrder: Number(o.sortOrder ?? 0),
        assetCount: Number(o.assetCount ?? 0),
      };
    });
    const rawMap =
      data.assetCategories && typeof data.assetCategories === 'object'
        ? (data.assetCategories as Record<string, unknown>)
        : {};
    const assetCategories: Record<string, string[]> = {};
    for (const [k, v] of Object.entries(rawMap)) {
      if (Array.isArray(v)) assetCategories[k] = v.map(String);
    }
    const rawKinds =
      data.assetKinds && typeof data.assetKinds === 'object'
        ? (data.assetKinds as Record<string, unknown>)
        : undefined;
    const assetKinds: Record<string, string> | undefined = rawKinds
      ? Object.fromEntries(Object.entries(rawKinds).map(([k, v]) => [k, String(v)]))
      : undefined;
    return { categories, assetCategories, assetKinds };
  },

  async createCategory(req: CreateCategoryRequest): Promise<CategoryRecord> {
    const data = await callBackend<Record<string, unknown>>(
      'create_category_v2',
      { request: req },
      'POST',
      '/api/v2/categories',
      req,
    );
    const o = ((data.category as Record<string, unknown>) ?? data) as Record<string, unknown>;
    return {
      id: String(o.id ?? ''),
      parentId: o.parentId ? String(o.parentId) : null,
      name: String(o.name ?? req.name),
      kind: String(o.kind ?? req.kind ?? 'custom'),
      color: String(o.color ?? req.color ?? '#38bdf8'),
      icon: String(o.icon ?? req.icon ?? 'folder'),
      sortOrder: Number(o.sortOrder ?? req.sortOrder ?? 0),
      assetCount: Number(o.assetCount ?? 0),
    };
  },

  async updateCategory(categoryId: string, req: UpdateCategoryRequest): Promise<CategoryRecord> {
    const data = await callBackend<Record<string, unknown>>(
      'update_category_v2',
      { categoryId, request: req },
      'PATCH',
      `/api/v2/categories/${encodeURIComponent(categoryId)}`,
      req,
    );
    const o = ((data.category as Record<string, unknown>) ?? data) as Record<string, unknown>;
    return {
      id: String(o.id ?? categoryId),
      parentId: o.parentId ? String(o.parentId) : null,
      name: String(o.name ?? req.name ?? ''),
      kind: String(o.kind ?? req.kind ?? 'custom'),
      color: String(o.color ?? req.color ?? '#38bdf8'),
      icon: String(o.icon ?? req.icon ?? 'folder'),
      sortOrder: Number(o.sortOrder ?? req.sortOrder ?? 0),
      assetCount: Number(o.assetCount ?? 0),
    };
  },

  async deleteCategory(categoryId: string): Promise<{ deleted: boolean }> {
    const data = await callBackend<Record<string, unknown> | undefined>(
      'delete_category_v2',
      { categoryId },
      'DELETE',
      `/api/v2/categories/${encodeURIComponent(categoryId)}`,
    );
    return { deleted: data?.deleted !== false };
  },

  async setAssetCategories(
    assetId: string,
    req: SetAssetCategoriesRequest,
  ): Promise<{ assetId: string; categoryIds: string[]; assetKind?: string }> {
    const data = await callBackend<Record<string, unknown>>(
      'set_asset_categories_v2',
      { assetId, request: req },
      'PUT',
      `/api/v2/assets/${encodeURIComponent(assetId)}/categories`,
      req,
    );
    return {
      assetId: String(data.assetId ?? assetId),
      categoryIds: Array.isArray(data.categoryIds)
        ? data.categoryIds.map(String)
        : req.categoryIds,
      assetKind: data.assetKind ? String(data.assetKind) : req.assetKind,
    };
  },

  async batchAssignCategory(
    req: BatchAssignCategoryRequest,
  ): Promise<{ updatedCount: number }> {
    const data = await callBackend<Record<string, unknown>>(
      'batch_assign_category_v2',
      { request: req },
      'POST',
      '/api/v2/categories/batch-assign',
      req,
    );
    return { updatedCount: Number(data.updatedCount ?? req.assetIds.length) };
  },

  // ===========================================================================
  // Reference Image / Concept & 3-View Library (#202 / #203)
  // ===========================================================================

  async listReferences(params?: ReferenceListQuery): Promise<ReferenceListResponse> {
    const qs = new URLSearchParams();
    if (params?.q?.trim()) qs.set('q', params.q.trim());
    if (params?.character?.trim()) qs.set('character', params.character.trim());
    if (params?.skin !== undefined && params.skin.trim()) qs.set('skin', params.skin.trim());
    if (params?.refType?.trim()) qs.set('refType', params.refType.trim());
    if (params?.tag?.trim()) qs.set('tag', params.tag.trim());
    if (params?.categoryId?.trim()) qs.set('categoryId', params.categoryId.trim());
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    const data = await callBackend<Record<string, unknown>>(
      'list_references_v2',
      { query: params ?? {} },
      'GET',
      `/api/v2/references${suffix}`,
    );
    const rawRefs = Array.isArray(data.references) ? data.references : [];
    const references = rawRefs.map((item) => normalizeReferenceSet(item as Record<string, unknown>));
    const rawSkinsByChar =
      data.skinsByCharacter && typeof data.skinsByCharacter === 'object'
        ? (data.skinsByCharacter as Record<string, unknown>)
        : {};
    const skinsByCharacter: Record<string, string[]> = {};
    for (const [k, v] of Object.entries(rawSkinsByChar)) {
      if (Array.isArray(v)) skinsByCharacter[k] = v.map(String);
    }
    const rawTypeLabels =
      data.refTypeLabels && typeof data.refTypeLabels === 'object'
        ? (data.refTypeLabels as Record<string, unknown>)
        : {};
    const refTypeLabels: Record<string, string> = {};
    for (const [k, v] of Object.entries(rawTypeLabels)) {
      if (typeof v === 'string' && v.trim()) refTypeLabels[k] = v.trim();
    }
    return {
      references,
      total: Number(data.total ?? references.length),
      characters: Array.isArray(data.characters) ? data.characters.map(String) : [],
      skins: Array.isArray(data.skins) ? data.skins.map(String) : [],
      skinsByCharacter,
      refTypes: Array.isArray(data.refTypes) ? data.refTypes.map(String) : [],
      refTypeLabels,
      allTags: Array.isArray(data.allTags) ? data.allTags.map(String) : [],
    };
  },

  async getReferenceTypeLabels(): Promise<import('../types/models').ReferenceTypeLabelsResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'get_reference_type_labels_v2',
      undefined,
      'GET',
      '/api/v2/references/type-labels',
    );
    const parseMap = (raw: unknown): Record<string, string> => {
      const out: Record<string, string> = {};
      if (raw && typeof raw === 'object') {
        for (const [k, v] of Object.entries(raw as Record<string, unknown>)) {
          if (typeof v === 'string' && v.trim()) out[k] = v.trim();
        }
      }
      return out;
    };
    return {
      labels: parseMap(data.labels),
      defaults: parseMap(data.defaults),
    };
  },

  async updateReferenceTypeLabels(
    labels: Record<string, string>,
  ): Promise<import('../types/models').ReferenceTypeLabelsResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'update_reference_type_labels_v2',
      { request: { labels } },
      'PUT',
      '/api/v2/references/type-labels',
      { labels },
    );
    const parseMap = (raw: unknown): Record<string, string> => {
      const out: Record<string, string> = {};
      if (raw && typeof raw === 'object') {
        for (const [k, v] of Object.entries(raw as Record<string, unknown>)) {
          if (typeof v === 'string' && v.trim()) out[k] = v.trim();
        }
      }
      return out;
    };
    return {
      labels: parseMap(data.labels),
      defaults: parseMap(data.defaults),
    };
  },

  async createReference(req: CreateReferenceRequest): Promise<ReferenceSetDto> {
    const data = await callBackend<Record<string, unknown>>(
      'create_reference_v2',
      { request: req },
      'POST',
      '/api/v2/references',
      req,
    );
    return normalizeReferenceSet(data);
  },

  async uploadReferenceImage(
    assetId: string,
    file: Blob,
    fileNameOrOptions?: string | UploadReferenceImageOptions,
    messageArg?: string,
  ): Promise<ReferenceSetDto> {
    const opts: UploadReferenceImageOptions =
      typeof fileNameOrOptions === 'object' && fileNameOrOptions !== null
        ? fileNameOrOptions
        : { fileName: fileNameOrOptions, message: messageArg };
    const resolvedName =
      opts.fileName?.trim() ||
      (typeof File !== 'undefined' && file instanceof File ? file.name : '') ||
      'reference.png';
    const qs = new URLSearchParams({ fileName: resolvedName });
    if (opts.message?.trim()) qs.set('message', opts.message.trim());
    if (opts.versionLabel?.trim()) qs.set('versionLabel', opts.versionLabel.trim());
    if (opts.replaceExisting) qs.set('replaceExisting', 'true');
    if (isTauriRuntime()) {
      await initDesktopLocalApiBaseUrl();
    }
    const url = `${getApiBaseUrl()}/api/v2/references/${encodeURIComponent(assetId)}/images?${qs.toString()}`;
    const headers: Record<string, string> = {
      'Content-Type': file.type || 'image/png',
      ...getActiveCfAccessHeaders(),
    };
    const authToken = getActiveAuthToken();
    if (authToken) {
      headers['Authorization'] = `Bearer ${authToken}`;
      headers['X-Vault-Token'] = authToken;
    }
    let response: Response;
    try {
      response = await fetch(url, {
        method: 'POST',
        credentials: 'same-origin',
        headers,
        body: file,
      });
    } catch (err) {
      throw new ApiUnavailableError(
        err instanceof Error ? err.message : '无法连接到模型仓库服务',
      );
    }
    if (!response.ok) {
      const msg = await response.text().catch(() => '');
      if (response.status === 401) {
        throw new AuthRequiredError(msg || '登录状态已失效，请重新登录');
      }
      throw new ApiHttpError(
        msg || `上传参考图失败 (HTTP ${response.status})`,
        response.status,
      );
    }
    const data = (await response.json()) as Record<string, unknown>;
    return normalizeReferenceSet(data);
  },

  async updateReference(
    assetId: string,
    req: UpdateReferenceRequest,
  ): Promise<ReferenceSetDto> {
    const data = await callBackend<Record<string, unknown>>(
      'update_reference_v2',
      { assetId, request: req },
      'PATCH',
      `/api/v2/references/${encodeURIComponent(assetId)}`,
      req,
    );
    return normalizeReferenceSet(data);
  },

  async deleteReference(assetId: string): Promise<void> {
    await callBackend<{ deleted: boolean }>(
      'delete_reference_v2',
      { assetId },
      'DELETE',
      `/api/v2/references/${encodeURIComponent(assetId)}`,
    );
  },

  async deleteReferenceImage(assetId: string, fileId: string): Promise<ReferenceSetDto> {
    const data = await callBackend<Record<string, unknown>>(
      'delete_reference_image_v2',
      { assetId, fileId },
      'DELETE',
      `/api/v2/references/${encodeURIComponent(assetId)}/images/${encodeURIComponent(fileId)}`,
    );
    return normalizeReferenceSet(data);
  },

  async listReferenceVersions(assetId: string): Promise<ReferenceVersionListResponse> {
    const data = await callBackend<Record<string, unknown>>(
      'list_reference_versions_v2',
      { assetId },
      'GET',
      `/api/v2/references/${encodeURIComponent(assetId)}/versions`,
    );
    const rawVersions = Array.isArray(data.versions) ? data.versions : [];
    const versions: ReferenceVersionSummaryDto[] = rawVersions.map((v) => {
      const vo = v as Record<string, unknown>;
      return {
        versionId: String(vo.versionId ?? vo.id ?? ''),
        versionLabel: String(vo.versionLabel ?? ''),
        message: String(vo.message ?? ''),
        isCurrent: Boolean(vo.isCurrent ?? false),
        isRelease: Boolean(vo.isRelease ?? false),
        imageCount: Number(vo.imageCount ?? 0),
        totalBytes: Number(vo.totalBytes ?? 0),
        createdAt: String(vo.createdAt ?? ''),
        coverUrl: vo.coverUrl ? (buildRawFileUrl(String(vo.coverUrl)) ?? String(vo.coverUrl)) : null,
        fileNames: Array.isArray(vo.fileNames) ? vo.fileNames.map(String) : [],
      };
    });
    return {
      assetId: String(data.assetId ?? assetId),
      variantId: data.variantId ? String(data.variantId) : null,
      title: String(data.title ?? ''),
      characterName: String(data.characterName ?? ''),
      skinName: String(data.skinName ?? ''),
      activeVersionId: data.activeVersionId ? String(data.activeVersionId) : null,
      activeVersionLabel: data.activeVersionLabel ? String(data.activeVersionLabel) : null,
      versions,
    };
  },

  async getReferenceVersion(
    assetId: string,
    versionId: string,
  ): Promise<ReferenceVersionDetailDto> {
    const data = await callBackend<Record<string, unknown>>(
      'get_reference_version_v2',
      { assetId, versionId },
      'GET',
      `/api/v2/references/${encodeURIComponent(assetId)}/versions/${encodeURIComponent(versionId)}`,
    );
    return normalizeReferenceVersionDetail(data, assetId, versionId);
  },

  async createReferenceVersion(
    assetId: string,
    request: CreateReferenceVersionRequest,
  ): Promise<ReferenceSetDto> {
    const data = await callBackend<Record<string, unknown>>(
      'create_reference_version_v2',
      { assetId, request },
      'POST',
      `/api/v2/references/${encodeURIComponent(assetId)}/versions`,
      request,
    );
    return normalizeReferenceSet(data);
  },

  async updateReferenceVersion(
    assetId: string,
    versionId: string,
    request: UpdateReferenceVersionRequest,
  ): Promise<ReferenceVersionDetailDto> {
    const data = await callBackend<Record<string, unknown>>(
      'update_reference_version_v2',
      { assetId, versionId, request },
      'PATCH',
      `/api/v2/references/${encodeURIComponent(assetId)}/versions/${encodeURIComponent(versionId)}`,
      request,
    );
    return normalizeReferenceVersionDetail(data, assetId, versionId);
  },

  async restoreReferenceVersion(
    assetId: string,
    versionId: string,
    request: RestoreReferenceVersionRequest = {},
  ): Promise<ReferenceSetDto> {
    const data = await callBackend<Record<string, unknown>>(
      'restore_reference_version_v2',
      { assetId, versionId, request },
      'POST',
      `/api/v2/references/${encodeURIComponent(assetId)}/versions/${encodeURIComponent(versionId)}/restore`,
      request,
    );
    return normalizeReferenceSet(data);
  },

  // Offline demo helpers (dynamically imported ONLY when backend is unreachable)
  demo: {
    library: async () => structuredClone((await loadDemoData()).DEMO_LIBRARY),
    settings: async () => structuredClone((await loadDemoData()).DEMO_SETTINGS),
    variantDetail: async (id: string) => (await loadDemoData()).buildDemoVariantDetail(id),
    assetGraph: async (id: string) => (await loadDemoData()).buildDemoAssetGraph(id),
    manifest: async (variantId: string, commitId: string) =>
      (await loadDemoData()).buildDemoManifest(variantId, commitId),
    downloadPlan: async (variantId: string, req: DownloadPlanRequest) =>
      (await loadDemoData()).buildDemoDownloadPlan(variantId, req),
    mergePreview: async (assetId: string, source: string, target: string) =>
      (await loadDemoData()).buildDemoMergePreview(assetId, source, target),
    restorePlan: async (workDir: string, req: RestorePlanRequest, label?: string) =>
      (await loadDemoData()).buildDemoRestorePlan(workDir, req, label),
    workspaceStatus: async () => (await loadDemoData()).buildDemoWorkspaceStatus(),
    workspacePlan: async (req: WorkspaceActionPlanRequest) =>
      (await loadDemoData()).buildDemoWorkspaceActionPlan(req),
    storageStats: async () => (await loadDemoData()).buildDemoStorageStats(),
    compatibilityPreview: async (req: CompatibilityPreviewRequest) =>
      (await loadDemoData()).buildDemoCompatibilityPreview(req),
    parts: async () => (await loadWave3DemoData()).buildDemoParts(),
    mediaTracks: async () => (await loadWave3DemoData()).buildDemoMediaTracks(),
    preview3d: async (commitId: string, compareCommitId?: string) =>
      (await loadWave3DemoData()).buildDemoPreview3d(commitId, compareCommitId),
    resolveAssembly: async (req: ResolveAssemblyRequest) =>
      (await loadWave3DemoData()).buildDemoResolveAssembly(req),
    savedAssemblies: async () => (await loadWave3DemoData()).buildDemoSavedAssemblies(),
    buildAssembly: async (req: BuildAssemblyRequest) =>
      (await loadWave3DemoData()).buildDemoAssemblyBuild(req),
    categories: async () => (await loadWave3DemoData()).buildDemoCategories(),
    references: async () => (await loadWave3DemoData()).buildDemoReferences(),
    referenceVersions: async (refSet: ReferenceSetDto) =>
      (await loadWave3DemoData()).buildDemoReferenceVersions(refSet),
    referenceVersionDetail: async (refSet: ReferenceSetDto, versionId: string) =>
      (await loadWave3DemoData()).buildDemoReferenceVersionDetail(refSet, versionId),
    compare: async (a: VersionRecord, b: VersionRecord) =>
      (await loadDemoData()).buildDemoCompare(a, b),
    textures: async () => (await loadDemoData()).buildDemoTextures(),
  },
};

function normalizeComposeMode(raw: unknown): BranchComposeMode {
  const s = String(raw ?? 'auto').toLowerCase();
  if (s === 'file_overlay' || s === 'pmx_assemble' || s === 'blend_assemble') return s;
  return 'auto';
}

function normalizeDriftStatus(raw: unknown): BranchDriftStatus {
  const s = String(raw ?? 'up_to_date').toLowerCase();
  if (
    s === 'base_updated' ||
    s === 'part_updated' ||
    s === 'both_updated' ||
    s === 'conflict' ||
    s === 'needs_desktop_rebuild' ||
    s === 'upstream_missing'
  ) {
    return s;
  }
  return 'up_to_date';
}

function normalizeBranchCompositionSlotSummary(
  o: Record<string, unknown>,
): BranchCompositionSlotSummary {
  const sourceRaw = String(o.sourceKind ?? 'part_asset').toLowerCase();
  const sourceKind: BranchSlotSourceKind =
    sourceRaw === 'part_occurrence' || sourceRaw === 'branch_overlay' ? sourceRaw : 'part_asset';
  const trackRaw = String(o.trackingMode ?? 'follow_branch').toLowerCase();
  const trackingMode: BranchSlotTrackingMode =
    trackRaw === 'pinned_commit' ? 'pinned_commit' : 'follow_branch';
  return {
    id: String(o.id ?? ''),
    slot: String(o.slot ?? 'other'),
    ordinal: Number(o.ordinal ?? 0),
    sourceKind,
    targetAssetId: o.targetAssetId ? String(o.targetAssetId) : null,
    targetAssetName: o.targetAssetName ? String(o.targetAssetName) : null,
    targetBranchName: o.targetBranchName ? String(o.targetBranchName) : null,
    trackingMode,
    pinnedCommitId: o.pinnedCommitId ? String(o.pinnedCommitId) : null,
    currentHeadCommitId: o.currentHeadCommitId ? String(o.currentHeadCommitId) : null,
    currentHeadLabel: o.currentHeadLabel ? String(o.currentHeadLabel) : null,
    lastSyncedCommitId: o.lastSyncedCommitId ? String(o.lastSyncedCommitId) : null,
    partOccurrenceId: o.partOccurrenceId ? String(o.partOccurrenceId) : null,
    overlayPaths: Array.isArray(o.overlayPaths) ? o.overlayPaths.map(String) : [],
    stripBaseMaterials: Array.isArray(o.stripBaseMaterials)
      ? o.stripBaseMaterials.map(String)
      : [],
    allowTextureRewrite: o.allowTextureRewrite !== false,
    enabled: o.enabled !== false,
    notes: String(o.notes ?? ''),
    outdated: Boolean(o.outdated ?? false),
    missing: Boolean(o.missing ?? false),
  };
}

function normalizeBranchRole(raw: unknown): BranchRole {
  return String(raw ?? 'source').toLowerCase() === 'export_shadow' ? 'export_shadow' : 'source';
}

function normalizePreviewGlbMeta(o: Record<string, unknown>): PreviewSourceGlbMeta {
  const glbHash = String(o.glbBlake3Hash ?? '');
  const rawUrl = o.glbUrl ? String(o.glbUrl) : glbHash ? `/api/blobs/${encodeURIComponent(glbHash)}` : '';
  return {
    sourceBlake3Hash: String(o.sourceBlake3Hash ?? ''),
    glbBlake3Hash: glbHash,
    glbUrl: buildRawFileUrl(rawUrl) ?? rawUrl,
    vertexCount: Number(o.vertexCount ?? 0),
    faceCount: Number(o.faceCount ?? 0),
    fileSize: Number(o.fileSize ?? 0),
    generator: String(o.generator ?? ''),
    createdAt: String(o.createdAt ?? ''),
    availableInVault: o.availableInVault !== false,
  };
}

function normalizeCommitPreviewSources(
  data: Record<string, unknown>,
  fallbackCommitId: string,
): CommitPreviewSourcesResponse {
  const rawPmx = Array.isArray(data.pmxFiles) ? data.pmxFiles : [];
  const rawBlend = Array.isArray(data.blendFiles) ? data.blendFiles : [];
  const rawShadows = Array.isArray(data.linkedShadows) ? data.linkedShadows : [];
  const rawUpstream =
    data.upstreamSource && typeof data.upstreamSource === 'object'
      ? (data.upstreamSource as Record<string, unknown>)
      : null;

  const pmxFiles: PreviewSourcePmxItem[] = rawPmx.map((item) => {
    const o = item as Record<string, unknown>;
    return {
      fileId: String(o.fileId ?? ''),
      relPath: String(o.relPath ?? ''),
      fileName: String(o.fileName ?? ''),
      blake3Hash: String(o.blake3Hash ?? ''),
      rawSize: Number(o.rawSize ?? 0),
      isPrimary: Boolean(o.isPrimary ?? false),
      availableInVault: o.availableInVault !== false,
    };
  });

  const blendFiles: PreviewSourceBlendItem[] = rawBlend.map((item) => {
    const o = item as Record<string, unknown>;
    const rawGlb =
      o.glbPreview && typeof o.glbPreview === 'object'
        ? (o.glbPreview as Record<string, unknown>)
        : null;
    return {
      fileId: String(o.fileId ?? ''),
      relPath: String(o.relPath ?? ''),
      fileName: String(o.fileName ?? ''),
      blake3Hash: String(o.blake3Hash ?? ''),
      rawSize: Number(o.rawSize ?? 0),
      isPrimary: Boolean(o.isPrimary ?? false),
      availableInVault: o.availableInVault !== false,
      glbPreview: rawGlb ? normalizePreviewGlbMeta(rawGlb) : null,
    };
  });

  const linkedShadows: PreviewLinkedShadowItem[] = rawShadows.map((item) => {
    const o = item as Record<string, unknown>;
    return {
      compositionId: String(o.compositionId ?? ''),
      assetId: String(o.assetId ?? ''),
      assetName: String(o.assetName ?? ''),
      branchName: String(o.branchName ?? ''),
      shadowCommitId: o.shadowCommitId ? String(o.shadowCommitId) : null,
      shadowVersionLabel: o.shadowVersionLabel ? String(o.shadowVersionLabel) : null,
      driftStatus: normalizeDriftStatus(o.driftStatus),
      lastSyncedBaseCommitId: o.lastSyncedBaseCommitId ? String(o.lastSyncedBaseCommitId) : null,
      lastSyncedBaseLabel: o.lastSyncedBaseLabel ? String(o.lastSyncedBaseLabel) : null,
      isSyncedToThisCommit: Boolean(o.isSyncedToThisCommit ?? false),
      hasPmx: Boolean(o.hasPmx ?? false),
      primaryPmxFileId: o.primaryPmxFileId ? String(o.primaryPmxFileId) : null,
      primaryPmxFileName: o.primaryPmxFileName ? String(o.primaryPmxFileName) : null,
    };
  });

  const upstreamSource: PreviewUpstreamSourceItem | null = rawUpstream
    ? {
        compositionId: String(rawUpstream.compositionId ?? ''),
        assetId: String(rawUpstream.assetId ?? ''),
        assetName: String(rawUpstream.assetName ?? ''),
        branchName: String(rawUpstream.branchName ?? 'main'),
        sourceCommitId: rawUpstream.sourceCommitId ? String(rawUpstream.sourceCommitId) : null,
        sourceVersionLabel: rawUpstream.sourceVersionLabel
          ? String(rawUpstream.sourceVersionLabel)
          : null,
        hasCachedGlb: Boolean(rawUpstream.hasCachedGlb ?? false),
      }
    : null;

  return {
    commitId: String(data.commitId ?? fallbackCommitId),
    assetId: String(data.assetId ?? ''),
    branchName: String(data.branchName ?? 'main'),
    versionLabel: String(data.versionLabel ?? ''),
    canGenerateGlbOnServer: Boolean(data.canGenerateGlbOnServer ?? false),
    pmxFiles,
    blendFiles,
    linkedShadows,
    upstreamSource,
  };
}

function normalizeBranchCompositionSummary(o: Record<string, unknown>): BranchCompositionSummary {
  const slots = Array.isArray(o.slots)
    ? o.slots.map((s) => normalizeBranchCompositionSlotSummary(s as Record<string, unknown>))
    : [];
  return {
    id: String(o.id ?? ''),
    assetId: String(o.assetId ?? ''),
    branchName: String(o.branchName ?? ''),
    branchHeadCommitId: o.branchHeadCommitId ? String(o.branchHeadCommitId) : null,
    branchHeadLabel: o.branchHeadLabel ? String(o.branchHeadLabel) : null,
    baseAssetId: String(o.baseAssetId ?? o.assetId ?? ''),
    baseAssetName: o.baseAssetName ? String(o.baseAssetName) : null,
    baseBranchName: String(o.baseBranchName ?? 'main'),
    baseHeadCommitId: o.baseHeadCommitId ? String(o.baseHeadCommitId) : null,
    baseHeadLabel: o.baseHeadLabel ? String(o.baseHeadLabel) : null,
    lastSyncedBaseCommitId: o.lastSyncedBaseCommitId ? String(o.lastSyncedBaseCommitId) : null,
    lastSyncedBaseLabel: o.lastSyncedBaseLabel ? String(o.lastSyncedBaseLabel) : null,
    lastSyncedBranchCommitId: o.lastSyncedBranchCommitId
      ? String(o.lastSyncedBranchCommitId)
      : null,
    composeMode: normalizeComposeMode(o.composeMode),
    branchRole: normalizeBranchRole(o.branchRole),
    autoSync: Boolean(o.autoSync ?? false),
    preserveLocalOverlays: o.preserveLocalOverlays !== false,
    recipe:
      o.recipe && typeof o.recipe === 'object'
        ? (o.recipe as AssemblyRecipeV1)
        : null,
    driftStatus: normalizeDriftStatus(o.driftStatus),
    outdatedSlots: Array.isArray(o.outdatedSlots) ? o.outdatedSlots.map(String) : [],
    lastSyncStatus: String(o.lastSyncStatus ?? 'idle'),
    lastSyncMessage: String(o.lastSyncMessage ?? ''),
    lastSyncReport:
      o.lastSyncReport && typeof o.lastSyncReport === 'object'
        ? (o.lastSyncReport as Record<string, unknown>)
        : null,
    slots,
    createdAt: o.createdAt ? String(o.createdAt) : undefined,
    updatedAt: String(o.updatedAt ?? o.createdAt ?? new Date().toISOString()),
  };
}

function normalizeDependentBranchSummary(o: Record<string, unknown>): DependentBranchSummary {
  return {
    compositionId: String(o.compositionId ?? o.id ?? ''),
    assetId: String(o.assetId ?? ''),
    assetName: o.assetName ? String(o.assetName) : null,
    branchName: String(o.branchName ?? ''),
    branchHeadCommitId: o.branchHeadCommitId ? String(o.branchHeadCommitId) : null,
    branchHeadLabel: o.branchHeadLabel ? String(o.branchHeadLabel) : null,
    baseAssetId: o.baseAssetId ? String(o.baseAssetId) : undefined,
    baseBranchName: String(o.baseBranchName ?? 'main'),
    lastSyncedBaseCommitId: o.lastSyncedBaseCommitId ? String(o.lastSyncedBaseCommitId) : null,
    lastSyncedBaseLabel: o.lastSyncedBaseLabel ? String(o.lastSyncedBaseLabel) : null,
    composeMode: normalizeComposeMode(o.composeMode),
    branchRole: normalizeBranchRole(o.branchRole),
    autoSync: Boolean(o.autoSync ?? false),
    driftStatus: normalizeDriftStatus(o.driftStatus),
    outdatedSlots: Array.isArray(o.outdatedSlots) ? o.outdatedSlots.map(String) : [],
    slotCount: Number(o.slotCount ?? 0),
    lastSyncStatus: o.lastSyncStatus ? String(o.lastSyncStatus) : undefined,
    lastSyncMessage: o.lastSyncMessage ? String(o.lastSyncMessage) : undefined,
    isCrossAsset: o.isCrossAsset != null ? Boolean(o.isCrossAsset) : undefined,
    updatedAt: o.updatedAt ? String(o.updatedAt) : undefined,
  };
}

function normalizePropagateOutcome(o: Record<string, unknown>): PropagateSyncItemOutcome {
  return {
    compositionId: String(o.compositionId ?? ''),
    assetId: String(o.assetId ?? ''),
    assetName: o.assetName ? String(o.assetName) : null,
    branchName: String(o.branchName ?? ''),
    status: String(o.status ?? 'skipped'),
    newCommitId: o.newCommitId ? String(o.newCommitId) : null,
    newVersionLabel: o.newVersionLabel ? String(o.newVersionLabel) : null,
    conflictCount: o.conflictCount != null ? Number(o.conflictCount) : 0,
    message: String(o.message ?? ''),
  };
}

function normalizePropagateSyncResponse(o: Record<string, unknown>): PropagateSyncResponse {
  const outcomes = Array.isArray(o.outcomes)
    ? o.outcomes.map((item) => normalizePropagateOutcome(item as Record<string, unknown>))
    : [];
  return {
    baseAssetId: String(o.baseAssetId ?? ''),
    baseBranchName: String(o.baseBranchName ?? 'main'),
    baseCommitId: o.baseCommitId ? String(o.baseCommitId) : null,
    totalDependents: Number(o.totalDependents ?? outcomes.length),
    syncedCount: Number(o.syncedCount ?? 0),
    skippedCount: Number(o.skippedCount ?? 0),
    conflictCount: Number(o.conflictCount ?? 0),
    needsDesktopCount: Number(o.needsDesktopCount ?? 0),
    errorCount: Number(o.errorCount ?? 0),
    outcomes,
  };
}

function normalizeReferenceImages(rawImages: unknown[]): ReferenceImageDto[] {
  return rawImages.map((img, idx) => {
    const io = img as Record<string, unknown>;
    const hash = String(io.blake3Hash ?? '');
    const rawUrl = io.url ? String(io.url) : hash ? `/api/blobs/${encodeURIComponent(hash)}` : '';
    const resolvedUrl = buildRawFileUrl(rawUrl) ?? rawUrl;
    const relPath = String(io.relPath ?? io.fileName ?? `image_${idx + 1}.png`);
    const fileName = String(io.fileName ?? relPath.split('/').pop() ?? relPath);
    return {
      fileId: String(io.fileId ?? io.id ?? `rf-${idx}`),
      relPath,
      fileName,
      blake3Hash: hash,
      rawSize: Number(io.rawSize ?? 0),
      width: io.width != null ? Number(io.width) : null,
      height: io.height != null ? Number(io.height) : null,
      format: String(io.format ?? 'png'),
      url: resolvedUrl,
    };
  });
}

function normalizeReferenceVersionDetail(
  o: Record<string, unknown>,
  fallbackAssetId: string,
  fallbackVersionId: string,
): ReferenceVersionDetailDto {
  const images = normalizeReferenceImages(Array.isArray(o.images) ? o.images : []);
  const coverUrl = o.coverUrl
    ? (buildRawFileUrl(String(o.coverUrl)) ?? String(o.coverUrl))
    : images[0]?.url ?? null;
  return {
    assetId: String(o.assetId ?? fallbackAssetId),
    variantId: o.variantId ? String(o.variantId) : null,
    title: String(o.title ?? ''),
    characterName: String(o.characterName ?? ''),
    skinName: String(o.skinName ?? ''),
    versionId: String(o.versionId ?? fallbackVersionId),
    versionLabel: String(o.versionLabel ?? ''),
    message: String(o.message ?? ''),
    isCurrent: Boolean(o.isCurrent ?? false),
    isRelease: Boolean(o.isRelease ?? false),
    imageCount: Number(o.imageCount ?? images.length),
    totalBytes: Number(o.totalBytes ?? images.reduce((s, i) => s + i.rawSize, 0)),
    createdAt: String(o.createdAt ?? ''),
    coverUrl,
    images,
  };
}

function normalizeReferenceSet(o: Record<string, unknown>): ReferenceSetDto {
  const rawImages = Array.isArray(o.images) ? o.images : [];
  const images = normalizeReferenceImages(rawImages);
  const previewImages = Array.isArray(o.previewImages)
    ? o.previewImages
        .map((p) => buildRawFileUrl(String(p)) ?? String(p))
        .filter((p) => p.length > 0)
    : images.slice(0, 2).map((i) => i.url);
  const coverUrl = o.coverUrl
    ? (buildRawFileUrl(String(o.coverUrl)) ?? String(o.coverUrl))
    : previewImages[0] ?? images[0]?.url ?? null;
  return {
    assetId: String(o.assetId ?? o.id ?? ''),
    variantId: o.variantId ? String(o.variantId) : null,
    title: String(o.title ?? o.name ?? '未命名参考图集'),
    characterName: String(o.characterName ?? ''),
    skinName: String(o.skinName ?? ''),
    refType: String(o.refType ?? 'concept'),
    tags: Array.isArray(o.tags) ? o.tags.map(String) : [],
    notes: String(o.notes ?? ''),
    categoryIds: Array.isArray(o.categoryIds) ? o.categoryIds.map(String) : [],
    activeVersionId: o.activeVersionId ? String(o.activeVersionId) : null,
    activeVersionLabel: o.activeVersionLabel ? String(o.activeVersionLabel) : null,
    versionCount: Number(o.versionCount ?? 0),
    imageCount: Number(o.imageCount ?? images.length),
    totalBytes: Number(o.totalBytes ?? images.reduce((s, i) => s + i.rawSize, 0)),
    coverUrl,
    previewImages,
    images,
    createdAt: String(o.createdAt ?? ''),
    updatedAt: String(o.updatedAt ?? o.createdAt ?? ''),
  };
}

function normalizeWorkingCopy(co: Record<string, unknown>): WorkingCopyStatus {
  const rawFiles = Array.isArray(co.files) ? co.files : [];
  const files = rawFiles.map((f) => {
    const fo = f as Record<string, unknown>;
    return {
      relPath: String(fo.relPath ?? ''),
      role: (String(fo.role ?? 'other').toLowerCase() as FileRole) || 'other',
      status:
        (String(fo.status ?? 'synced') as WorkingCopyStatus['files'][number]['status']) ||
        'synced',
      materializedState: fo.materializedState
        ? (String(
            fo.materializedState,
          ) as WorkingCopyStatus['files'][number]['materializedState'])
        : undefined,
      baseHash: fo.baseHash ? String(fo.baseHash) : null,
      observedHash: fo.observedHash ? String(fo.observedHash) : null,
      baseSize: fo.baseSize != null ? Number(fo.baseSize) : null,
      observedSize: fo.observedSize != null ? Number(fo.observedSize) : null,
      renameFrom: fo.renameFrom ? String(fo.renameFrom) : null,
      locked: Boolean(fo.locked ?? false),
      warnings: Array.isArray(fo.warnings) ? fo.warnings.map(String) : undefined,
    };
  });
  return {
    id: String(co.id ?? ''),
    workspaceId: String(co.workspaceId ?? ''),
    assetId: String(co.assetId ?? ''),
    assetName: String(co.assetName ?? co.name ?? '未命名资产'),
    characterName: co.characterName ? String(co.characterName) : undefined,
    skinName: co.skinName ? String(co.skinName) : undefined,
    branchName: String(co.branchName ?? 'main'),
    baseCommitId: co.baseCommitId ? String(co.baseCommitId) : null,
    baseVersionLabel: co.baseVersionLabel ? String(co.baseVersionLabel) : null,
    lastRemoteHead: co.lastRemoteHead ? String(co.lastRemoteHead) : null,
    localDir: String(co.localDir ?? ''),
    managed: Boolean(co.managed ?? false),
    status: (String(co.status ?? 'synced') as WorkingCopyStatus['status']) || 'synced',
    lastVerifiedAt: co.lastVerifiedAt ? String(co.lastVerifiedAt) : null,
    files,
    modifiedCount: Number(
      co.modifiedCount ?? files.filter((f) => f.status === 'modified').length,
    ),
    addedCount: Number(co.addedCount ?? files.filter((f) => f.status === 'added').length),
    missingCount: Number(
      co.missingCount ?? files.filter((f) => f.status === 'missing_confirm').length,
    ),
    untrackedCount: Number(
      co.untrackedCount ?? files.filter((f) => f.status === 'untracked').length,
    ),
    pendingOutboxCount: Number(co.pendingOutboxCount ?? 0),
    shelfCount: Number(co.shelfCount ?? 0),
    localBytes: Number(co.localBytes ?? 0),
  };
}

function normalizeShelf(so: Record<string, unknown>): ShelfEntry {
  const rawFiles = Array.isArray(so.files) ? so.files : [];
  return {
    id: String(so.id ?? ''),
    copyId: String(so.copyId ?? ''),
    assetId: String(so.assetId ?? ''),
    baseCommitId: so.baseCommitId ? String(so.baseCommitId) : null,
    branchName: String(so.branchName ?? 'main'),
    name: String(so.name ?? '未命名暂存'),
    message: String(so.message ?? ''),
    fileCount: Number(so.fileCount ?? rawFiles.length),
    totalBytes: Number(so.totalBytes ?? 0),
    syncedToNas: Boolean(so.syncedToNas ?? false),
    files: rawFiles.map((f) => {
      const fo = f as Record<string, unknown>;
      return {
        relPath: String(fo.relPath ?? ''),
        role: (String(fo.role ?? 'other').toLowerCase() as FileRole) || 'other',
        rawSize: Number(fo.rawSize ?? 0),
        blake3Hash: fo.blake3Hash ? String(fo.blake3Hash) : null,
      };
    }),
    createdAt: String(so.createdAt ?? new Date().toISOString()),
  };
}

function normalizeWorkspaceStatus(
  data: Record<string, unknown>,
  fallbackId: string,
): WorkspaceStatusResponse {
  const ws = (data.workspace ?? {}) as Record<string, unknown>;
  const rawCopies = Array.isArray(data.copies) ? data.copies : [];
  const rawOutbox = Array.isArray(data.outbox) ? data.outbox : [];
  const rawShelves = Array.isArray(data.shelves) ? data.shelves : [];
  return {
    workspace: {
      id: String(ws.id ?? fallbackId),
      name: String(ws.name ?? '本地工作区'),
      localRoot: String(ws.localRoot ?? ''),
      vaultId: ws.vaultId ? String(ws.vaultId) : null,
      copyCount: rawCopies.length,
      createdAt: String(ws.createdAt ?? new Date().toISOString()),
      updatedAt: String(ws.updatedAt ?? new Date().toISOString()),
    },
    copies: rawCopies.map((c) => normalizeWorkingCopy(c as Record<string, unknown>)),
    outbox: rawOutbox.map((o) => {
      const oo = o as Record<string, unknown>;
      return {
        id: String(oo.id ?? ''),
        copyId: String(oo.copyId ?? ''),
        assetId: String(oo.assetId ?? ''),
        assetName: oo.assetName ? String(oo.assetName) : undefined,
        commitId: String(oo.commitId ?? ''),
        branchName: String(oo.branchName ?? 'main'),
        expectedHeadId: oo.expectedHeadId ? String(oo.expectedHeadId) : null,
        idempotencyKey: oo.idempotencyKey ? String(oo.idempotencyKey) : null,
        status: (String(oo.status ?? 'pending') as OutboxEntry['status']) || 'pending',
        errorCode: oo.errorCode ? String(oo.errorCode) : null,
        errorMessage: oo.errorMessage ? String(oo.errorMessage) : null,
        attempts: Number(oo.attempts ?? 0),
        createdAt: String(oo.createdAt ?? new Date().toISOString()),
        updatedAt: String(oo.updatedAt ?? new Date().toISOString()),
      };
    }),
    shelves: rawShelves.map((s) => normalizeShelf(s as Record<string, unknown>)),
    nasReachable: Boolean(data.nasReachable ?? false),
    lastVerifiedAt: data.lastVerifiedAt ? String(data.lastVerifiedAt) : null,
  };
}

function normalizePreview3dPayload(
  raw: Record<string, unknown>,
  fallbackCommitId: string,
  globalVertexMask?: number[],
): { payload: Preview3dResponse['primary']; expandedMask?: number[] } {
  const sharedPositions = Array.isArray(raw.positions) ? (raw.positions as number[]) : null;
  const sharedNormals = Array.isArray(raw.normals) ? (raw.normals as number[]) : null;
  const sharedUvs = Array.isArray(raw.uvs) ? (raw.uvs as number[]) : null;
  const rawSubs = Array.isArray(raw.submeshes) ? raw.submeshes : [];

  const expandedMask: number[] = [];
  let usedSharedExpansion = false;

  const submeshes = rawSubs.map((s, idx) => {
    const so = s as Record<string, unknown>;
    const materialName = String(so.materialName ?? so.name ?? `Material_${idx}`);
    const diffuseArr = Array.isArray(so.diffuse) ? (so.diffuse as number[]) : [0.8, 0.85, 0.9, 1];
    const diffuse: [number, number, number, number] = [
      Number(diffuseArr[0] ?? 0.8),
      Number(diffuseArr[1] ?? 0.85),
      Number(diffuseArr[2] ?? 0.9),
      Number(diffuseArr[3] ?? 1),
    ];
    const specArr = Array.isArray(so.specular) ? (so.specular as number[]) : null;
    const specular: [number, number, number] | undefined = specArr
      ? [Number(specArr[0] ?? 0), Number(specArr[1] ?? 0), Number(specArr[2] ?? 0)]
      : undefined;
    const ambArr = Array.isArray(so.ambient) ? (so.ambient as number[]) : null;
    const ambient: [number, number, number] | undefined = ambArr
      ? [Number(ambArr[0] ?? 0.5), Number(ambArr[1] ?? 0.5), Number(ambArr[2] ?? 0.5)]
      : undefined;
    const edgeArr = Array.isArray(so.edgeColor) ? (so.edgeColor as number[]) : null;
    const edgeColor: [number, number, number, number] | undefined = edgeArr
      ? [
          Number(edgeArr[0] ?? 0),
          Number(edgeArr[1] ?? 0),
          Number(edgeArr[2] ?? 0),
          Number(edgeArr[3] ?? 1),
        ]
      : undefined;

    const mmdExtras = {
      specular,
      specularPower: so.specularPower != null ? Number(so.specularPower) : undefined,
      ambient,
      edgeEnabled: typeof so.edgeEnabled === 'boolean' ? so.edgeEnabled : undefined,
      edgeColor,
      edgeScale: so.edgeScale != null ? Number(so.edgeScale) : undefined,
      doubleSided: typeof so.doubleSided === 'boolean' ? so.doubleSided : undefined,
      texturePath: so.texturePath ? String(so.texturePath) : null,
      textureUrl: so.textureUrl ? buildRawFileUrl(String(so.textureUrl)) : null,
      sphereTexturePath: so.sphereTexturePath ? String(so.sphereTexturePath) : null,
      sphereTextureUrl: so.sphereTextureUrl ? buildRawFileUrl(String(so.sphereTextureUrl)) : null,
      sphereMode: so.sphereMode != null ? Number(so.sphereMode) : 0,
      toonTexturePath: so.toonTexturePath ? String(so.toonTexturePath) : null,
      toonTextureUrl: so.toonTextureUrl ? buildRawFileUrl(String(so.toonTextureUrl)) : null,
      isSharedToon: typeof so.isSharedToon === 'boolean' ? so.isSharedToon : undefined,
      sharedToonIndex: so.sharedToonIndex != null ? Number(so.sharedToonIndex) : undefined,
    };

    const rawIndices = Array.isArray(so.indices) ? (so.indices as number[]) : [];
    const ownPositions = Array.isArray(so.positions) ? (so.positions as number[]) : [];
    const ownNormals = Array.isArray(so.normals) ? (so.normals as number[]) : [];
    const ownUvs = Array.isArray(so.uvs) ? (so.uvs as number[]) : undefined;

    if (ownPositions.length === 0 && sharedPositions && sharedPositions.length > 0 && rawIndices.length > 0) {
      usedSharedExpansion = true;
      const remap = new Map<number, number>();
      const positions: number[] = [];
      const normals: number[] = [];
      const uvs: number[] = [];
      const indices: number[] = [];
      let nextLocal = 0;

      for (const gi of rawIndices) {
        let li = remap.get(gi);
        if (li === undefined) {
          li = nextLocal++;
          remap.set(gi, li);
          positions.push(
            sharedPositions[gi * 3] ?? 0,
            sharedPositions[gi * 3 + 1] ?? 0,
            sharedPositions[gi * 3 + 2] ?? 0,
          );
          if (sharedNormals && sharedNormals.length > gi * 3 + 2) {
            normals.push(sharedNormals[gi * 3], sharedNormals[gi * 3 + 1], sharedNormals[gi * 3 + 2]);
          } else {
            normals.push(0, 1, 0);
          }
          if (sharedUvs && sharedUvs.length > gi * 2 + 1) {
            uvs.push(sharedUvs[gi * 2], sharedUvs[gi * 2 + 1]);
          }
          if (globalVertexMask) {
            expandedMask.push(globalVertexMask[gi] ?? 0);
          }
        }
        indices.push(li);
      }

      return {
        materialIndex: Number(so.materialIndex ?? idx),
        materialName,
        diffuse,
        ...mmdExtras,
        positions,
        normals,
        uvs: uvs.length > 0 ? uvs : undefined,
        indices,
      };
    }

    return {
      materialIndex: Number(so.materialIndex ?? idx),
      materialName,
      diffuse,
      ...mmdExtras,
      positions: ownPositions,
      normals: ownNormals,
      uvs: ownUvs,
      indices: rawIndices,
    };
  });

  const rawBones = Array.isArray(raw.bones)
    ? raw.bones
    : Array.isArray(raw.skeleton)
      ? raw.skeleton
      : [];
  const bones = rawBones.map((b) => {
    const bo = b as Record<string, unknown>;
    const start = (Array.isArray(bo.parentPos)
      ? bo.parentPos
      : Array.isArray(bo.start)
        ? bo.start
        : [0, 0, 0]) as [number, number, number];
    const end = (Array.isArray(bo.pos)
      ? bo.pos
      : Array.isArray(bo.end)
        ? bo.end
        : [0, 0, 0]) as [number, number, number];
    return {
      name: String(bo.name ?? ''),
      parentPos: start,
      pos: end,
    };
  });

  const rawRbs = Array.isArray(raw.rigidBodies) ? raw.rigidBodies : [];
  const rigidBodies = rawRbs.map((r) => {
    const ro = r as Record<string, unknown>;
    const shapeRaw = String(ro.shape ?? 'sphere').toLowerCase();
    const shape: 'sphere' | 'box' | 'capsule' =
      shapeRaw === 'box' || shapeRaw === 'capsule' ? shapeRaw : 'sphere';
    return {
      name: String(ro.name ?? ''),
      shape,
      size: (Array.isArray(ro.size) ? ro.size : [1, 1, 1]) as [number, number, number],
      position: (Array.isArray(ro.position) ? ro.position : [0, 0, 0]) as [number, number, number],
      rotation: (Array.isArray(ro.rotation) ? ro.rotation : [0, 0, 0]) as [number, number, number],
      physicsMode: Number(ro.physicsMode ?? 0),
    };
  });

  return {
    payload: {
      commitId: String(raw.commitId ?? fallbackCommitId),
      versionLabel: raw.versionLabel ? String(raw.versionLabel) : undefined,
      fileId: raw.fileId ? String(raw.fileId) : undefined,
      fileName: String(raw.fileName ?? raw.modelName ?? 'model.pmx'),
      format: raw.format === 'glb' ? 'glb' : 'pmx',
      vertexCount: Number(raw.vertexCount ?? 0),
      faceCount: Number(raw.faceCount ?? 0),
      submeshes,
      bones,
      rigidBodies,
      glbUrl: raw.glbUrl ? String(raw.glbUrl) : null,
      unavailableReason: raw.unavailableReason ? String(raw.unavailableReason) : null,
    },
    expandedMask: usedSharedExpansion && globalVertexMask ? expandedMask : undefined,
  };
}
