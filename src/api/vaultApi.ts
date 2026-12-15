import {
  buildDemoCompare,
  buildDemoTextures,
  buildDemoVariantDetail,
  DEMO_LIBRARY,
  DEMO_SETTINGS,
} from '../data/demoData';
import type {
  AppSettings,
  CharacterNode,
  CreateVersionRequest,
  ExportReleaseRequest,
  ExportReleaseResponse,
  ExternalApp,
  FileCounts,
  FileRole,
  GenerateThumbnailsResponse,
  HealthInfo,
  ImportSavePointsResponse,
  LibraryTreeResponse,
  NasPullRequest,
  NasPullResponse,
  NasPushResponse,
  NasTestResponse,
  PmxDiffReport,
  PmxQuickStats,
  RestoreVersionRequest,
  RestoreVersionResponse,
  SavePointEntry,
  ScanSummary,
  SkinNode,
  TextureItem,
  VariantDetailResponse,
  VariantSummary,
  VaultStats,
  VaultVerifyResponse,
  VersionCompareResponse,
  VersionFile,
  VersionRecord,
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
    try {
      const parsed = JSON.parse(rawText) as { error?: string; message?: string };
      message = parsed.error || parsed.message || message;
    } catch {
      if (rawText.trim().length > 0 && rawText.length < 300) {
        message = rawText.trim();
      }
    }
    throw new Error(message);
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
  return {
    id: String(raw.id ?? ''),
    skinId: String(raw.skinId ?? skinId),
    characterId: String(raw.characterId ?? characterId),
    characterName: String(raw.characterName ?? characterName),
    skinName: String(raw.skinName ?? skinName),
    name: String(raw.name ?? '未命名变体'),
    workDir: String(raw.workDir ?? ''),
    activeVersionId: raw.activeVersionId ? String(raw.activeVersionId) : null,
    currentVersionLabel: raw.currentVersionLabel ? String(raw.currentVersionLabel) : null,
    isRelease: Boolean(raw.isRelease ?? false),
    versionCount: Number(raw.versionCount ?? 0),
    savePointsCount,
    hasSavePoints: Boolean(raw.hasSavePoints ?? savePointsCount > 0),
    thumbnailPath: raw.thumbnailPath ? String(raw.thumbnailPath) : null,
    tags: normalizeTags(raw.tags ?? raw.tagsJson),
    pmxStats,
    fileCounts,
    latestMessage: raw.latestMessage ? String(raw.latestMessage) : null,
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

  // Offline demo helpers (ONLY invoked when backend is unreachable)
  demo: {
    library: () => structuredClone(DEMO_LIBRARY),
    settings: () => structuredClone(DEMO_SETTINGS),
    variantDetail: (id: string) => buildDemoVariantDetail(id),
    compare: (a: VersionRecord, b: VersionRecord) => buildDemoCompare(a, b),
    textures: () => buildDemoTextures(),
  },
};
