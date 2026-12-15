import {
  buildDemoAssetGraph,
  buildDemoCompare,
  buildDemoCompatibilityPreview,
  buildDemoDownloadPlan,
  buildDemoManifest,
  buildDemoMergePreview,
  buildDemoRestorePlan,
  buildDemoStorageStats,
  buildDemoTextures,
  buildDemoVariantDetail,
  buildDemoWorkspaceActionPlan,
  buildDemoWorkspaceStatus,
  DEMO_LIBRARY,
  DEMO_SETTINGS,
} from '../data/demoData';
import type {
  AppSettings,
  AssetAvailability,
  AssetGraphResponse,
  AssetRecord,
  AssetRef,
  BindOrFetchWorkspaceRequest,
  CapabilitiesV2,
  CharacterNode,
  CommitManifestFile,
  CommitManifestResponse,
  CompatibilityPreviewRequest,
  CompatibilityPreviewResponse,
  CreateCommitV2Request,
  CreateRefRequest,
  CreateShelfRequest,
  CreateVersionRequest,
  DownloadPlanEntry,
  DownloadPlanRequest,
  DownloadPlanResponse,
  ExecuteDownloadResponse,
  ExecuteRestoreV2Request,
  ExportReleaseRequest,
  ExportReleaseResponse,
  ExternalApp,
  FileAnalysisResponse,
  FileCounts,
  FileRole,
  GenerateThumbnailsResponse,
  GraphCommitNode,
  HealthInfo,
  ImportSavePointsResponse,
  LibraryTreeResponse,
  MergeCommitRequest,
  MergeCommitResponse,
  MergePreviewResponse,
  NasPullRequest,
  NasPullResponse,
  NasPushResponse,
  NasTestResponse,
  OutboxEntry,
  PmxDiffReport,
  PmxQuickStats,
  RefKind,
  RestorePlanRequest,
  RestorePlanResponse,
  RestoreVersionRequest,
  RestoreVersionResponse,
  SavePointEntry,
  ScanSummary,
  ShelfEntry,
  SkinNode,
  StorageEstimateResponse,
  StorageStatsResponse,
  TextureItem,
  VariantDetailResponse,
  VariantSummary,
  VaultStats,
  VaultVerifyResponse,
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
};

export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && typeof window.__TAURI_INTERNALS__?.invoke === 'function';
}

export function getApiBaseUrl(): string {
  const envBase = import.meta.env.VITE_API_BASE_URL as string | undefined;
  if (envBase && envBase.trim().length > 0) {
    return envBase.replace(/\/+$/, '');
  }
  if (isTauriRuntime()) {
    return 'http://127.0.0.1:17420';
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
  if (/^(https?:|data:|blob:)/i.test(path)) return path;
  const base = getApiBaseUrl();
  const token = getStoredWebApiToken();
  const tokenParam = token ? `&token=${encodeURIComponent(token)}` : '';
  return `${base}/api/files/raw?path=${encodeURIComponent(path)}${tokenParam}`;
}

export function buildBlobUrl(hash: string | null | undefined): string | null {
  if (!hash) return null;
  const base = getApiBaseUrl();
  const token = getStoredWebApiToken();
  const tokenParam = token ? `?token=${encodeURIComponent(token)}` : '';
  return `${base}/api/blobs/${encodeURIComponent(hash)}${tokenParam}`;
}

export function buildCommitFileDownloadUrl(commitId: string, fileId: string): string {
  const base = getApiBaseUrl();
  const token = getStoredWebApiToken();
  const tokenParam = token ? `?token=${encodeURIComponent(token)}` : '';
  return `${base}/api/v2/commits/${encodeURIComponent(commitId)}/files/${encodeURIComponent(fileId)}/content${tokenParam}`;
}

export function buildDownloadContentUrl(downloadIdOrUrl: string): string {
  const base = getApiBaseUrl();
  const token = getStoredWebApiToken();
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

async function callBackend<T>(
  tauriCmd: string,
  tauriArgs: Record<string, unknown> | undefined,
  httpMethod: 'GET' | 'POST' | 'PUT' | 'PATCH' | 'DELETE',
  httpPath: string,
  httpBody?: unknown,
): Promise<T> {
  if (isTauriRuntime()) {
    try {
      return await window.__TAURI_INTERNALS__!.invoke<T>(tauriCmd, tauriArgs);
    } catch (err) {
      // Fallback to local HTTP API if command is not registered yet or running hybrid
      console.warn(`[vaultApi] Tauri invoke "${tauriCmd}" failed, falling back to HTTP:`, err);
    }
  }

  const url = `${getApiBaseUrl()}${httpPath}`;
  const headers: Record<string, string> = {};
  if (httpBody !== undefined) {
    headers['Content-Type'] = 'application/json';
  }
  const webToken = getStoredWebApiToken();
  if (webToken) {
    headers['X-Vault-Token'] = webToken;
  }
  let response: Response;
  try {
    response = await fetch(url, {
      method: httpMethod,
      headers: Object.keys(headers).length > 0 ? headers : undefined,
      body: httpBody !== undefined ? JSON.stringify(httpBody) : undefined,
    });
  } catch (err) {
    throw new ApiUnavailableError(
      err instanceof Error ? err.message : '无法连接到本地后端服务 (127.0.0.1:17420)',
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
      throw new ApiUnavailableError('无法连接到本地后端服务 (127.0.0.1:17420)');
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
    thumbnailPath: raw.thumbnailPath ? String(raw.thumbnailPath) : null,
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

function normalizeVersion(raw: Record<string, unknown>): VersionRecord {
  const sourceRaw = String(raw.sourceType ?? 'snapshot').toLowerCase();
  const sourceType =
    sourceRaw === 'savepoints' || sourceRaw === 'import' ? sourceRaw : 'snapshot';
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

  async getSettings(): Promise<AppSettings> {
    const data = await callBackend<Record<string, unknown>>(
      'get_settings',
      undefined,
      'GET',
      '/api/settings',
    );
    return {
      workspaceRoot: String(data.workspaceRoot ?? 'F:\\blender'),
      vaultRoot: String(data.vaultRoot ?? 'F:\\blender\\.model-vault'),
      blenderPath: String(data.blenderPath ?? ''),
      pmxEditorPath: String(data.pmxEditorPath ?? ''),
      mdPath: String(data.mdPath ?? ''),
      pythonPath: String(data.pythonPath ?? 'python'),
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

  async testNasConnection(remoteUrl: string, apiToken?: string): Promise<NasTestResponse> {
    const body = {
      remoteUrl: remoteUrl.trim(),
      ...(apiToken?.trim() ? { apiToken: apiToken.trim() } : {}),
    };
    const data = await callBackend<Record<string, unknown>>(
      'test_nas_connection',
      body,
      'POST',
      '/api/sync/test',
      body,
    );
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
            createdAt: String(co.createdAt ?? new Date().toISOString()),
          };
        })
      : [];

    return { asset, refs, commits };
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
  ): Promise<VersionRecord> {
    const data = await callBackend<Record<string, unknown>>(
      'create_commit_v2',
      { assetId: assetOrVariantId, request: req },
      'POST',
      `/api/v2/assets/${encodeURIComponent(assetOrVariantId)}/commits`,
      req,
    );
    return normalizeVersion(
      (data.commit as Record<string, unknown>) ??
        (data.version as Record<string, unknown>) ??
        data,
    );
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

  // Offline demo helpers (ONLY invoked when backend is unreachable)
  demo: {
    library: () => structuredClone(DEMO_LIBRARY),
    settings: () => structuredClone(DEMO_SETTINGS),
    variantDetail: (id: string) => buildDemoVariantDetail(id),
    assetGraph: (id: string) => buildDemoAssetGraph(id),
    manifest: (variantId: string, commitId: string) => buildDemoManifest(variantId, commitId),
    downloadPlan: (variantId: string, req: DownloadPlanRequest) =>
      buildDemoDownloadPlan(variantId, req),
    mergePreview: (assetId: string, source: string, target: string) =>
      buildDemoMergePreview(assetId, source, target),
    restorePlan: (workDir: string, req: RestorePlanRequest, label?: string) =>
      buildDemoRestorePlan(workDir, req, label),
    workspaceStatus: () => buildDemoWorkspaceStatus(),
    workspacePlan: (req: WorkspaceActionPlanRequest) => buildDemoWorkspaceActionPlan(req),
    storageStats: () => buildDemoStorageStats(),
    compatibilityPreview: (req: CompatibilityPreviewRequest) =>
      buildDemoCompatibilityPreview(req),
    compare: (a: VersionRecord, b: VersionRecord) => buildDemoCompare(a, b),
    textures: () => buildDemoTextures(),
  },
};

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
