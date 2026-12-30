import {
  ApiHttpError,
  ApiUnavailableError,
  AuthRequiredError,
  getActiveAuthToken,
  getActiveCfAccessHeaders,
  getApiBaseUrl,
  getLocalDesktopApiBaseUrl,
  getRemoteSourceConfig,
  initDesktopLocalApiBaseUrl,
  isTauriRuntime,
  isUsingRemoteNasSource,
} from './vaultApi';
import type {
  CancelPlaceholderResponse,
  CancelTransferTaskResponse,
  ClientReleasesResponse,
  CreateSkillRatingRequest,
  CreateSkillRatingResponse,
  DeleteSkillResponse,
  DesktopUpdateCheckResult,
  DesktopUpdateProgress,
  DesktopUpdateSourcePreference,
  DesktopUpdateStartRequest,
  DetectedSoftwarePaths,
  EdgeMirrorConfig,
  EdgeMirrorStatus,
  IterateSkillRequest,
  LiveTransferStatus,
  LocalToolDiscoveryResult,
  McpToolDescriptor,
  MirrorEvictRequest,
  MirrorEvictResult,
  MirrorHydrateResult,
  MirrorSyncRequest,
  MirrorSyncResult,
  MirrorUploadMode,
  NasSpeedtestNetworkTier,
  NasSpeedtestRequest,
  NasSpeedtestResult,
  PackUploadToolRequest,
  PackUploadToolResult,
  PinCacheRequest,
  PinCacheResponse,
  PlaceholderCommitSummary,
  RecordLessonRequest,
  RecordLessonResponse,
  ReviewLessonCandidateRequest,
  ReviewLessonCandidateResponse,
  SkillBudgetSummary,
  SkillDetail,
  SkillLesson,
  SkillLessonCandidate,
  SkillLessonStatus,
  SkillLessonTier,
  SkillListResponse,
  SkillManifestResponse,
  SkillRatingRecord,
  SkillUpdatesSummary,
  ToolAlignApplyResult,
  ToolAlignPreview,
  ToolAlignRequest,
  ToolBundleDetail,
  ToolBundleSummary,
  UpsertSkillRequest,
} from '../types/collab';

function buildAuthHeaders(extra?: Record<string, string>): Record<string, string> {
  const headers: Record<string, string> = {
    ...getActiveCfAccessHeaders(),
    ...(extra ?? {}),
  };
  const token = getActiveAuthToken();
  if (token) {
    headers['Authorization'] = `Bearer ${token}`;
    headers['X-Vault-Token'] = token;
  }
  return headers;
}

export function resolveClientReleaseDownloadUrl(rawUrl: string): string {
  const trimmed = rawUrl.trim();
  if (!trimmed) return '';
  if (/^https?:\/\//i.test(trimmed)) return trimmed;
  const base = getApiBaseUrl();
  const full = trimmed.startsWith('/') ? `${base}${trimmed}` : `${base}/${trimmed}`;
  const token = getActiveAuthToken();
  if (!token) return full;
  const sep = full.includes('?') ? '&' : '?';
  return `${full}${sep}token=${encodeURIComponent(token)}`;
}

export function classifyNasNetwork(
  avgMs: number,
  downloadMbps: number | null | undefined,
  uploadMbps: number | null | undefined,
): { networkTier: NasSpeedtestNetworkTier; recommendedUploadMode: MirrorUploadMode } {
  const hasDown = typeof downloadMbps === 'number' && Number.isFinite(downloadMbps);
  const hasUp = typeof uploadMbps === 'number' && Number.isFinite(uploadMbps);
  if (hasDown && hasUp) {
    if (avgMs <= 25 && Math.min(downloadMbps, uploadMbps) >= 80) {
      return { networkTier: 'lan', recommendedUploadMode: 'direct' };
    }
    if (avgMs <= 120 && uploadMbps >= 15) {
      return { networkTier: 'good', recommendedUploadMode: 'placeholder_first' };
    }
    return { networkTier: 'remote_slow', recommendedUploadMode: 'placeholder_first' };
  }
  if (avgMs <= 25) {
    return { networkTier: 'lan', recommendedUploadMode: 'direct' };
  }
  if (avgMs <= 120) {
    return { networkTier: 'good', recommendedUploadMode: 'placeholder_first' };
  }
  return { networkTier: 'remote_slow', recommendedUploadMode: 'placeholder_first' };
}

export interface BrowserDirectSpeedtestOptions {
  baseUrl?: string;
  token?: string;
  cfAccessClientId?: string;
  cfAccessClientSecret?: string;
  probeCount?: number;
  downloadBytes?: number;
  uploadBytes?: number;
}

const SPEEDTEST_PATTERN_CHUNK_SIZE = 64 * 1024;
let cachedSpeedtestPatternChunk: Uint8Array | null = null;

function getSpeedtestPatternChunk(): Uint8Array {
  if (cachedSpeedtestPatternChunk) return cachedSpeedtestPatternChunk;
  const chunk = new Uint8Array(SPEEDTEST_PATTERN_CHUNK_SIZE);
  let state = 0x9e3779b9;
  for (let i = 0; i < SPEEDTEST_PATTERN_CHUNK_SIZE; i += 1) {
    state ^= state << 13;
    state ^= state >>> 17;
    state ^= state << 5;
    chunk[i] = state & 0xff;
  }
  cachedSpeedtestPatternChunk = chunk;
  return chunk;
}

function makeIncompressibleBytes(length: number): Uint8Array {
  const chunk = getSpeedtestPatternChunk();
  const buf = new Uint8Array(length);
  for (let offset = 0; offset < length; offset += SPEEDTEST_PATTERN_CHUNK_SIZE) {
    const remaining = length - offset;
    buf.set(
      remaining >= SPEEDTEST_PATTERN_CHUNK_SIZE ? chunk : chunk.subarray(0, remaining),
      offset,
    );
  }
  return buf;
}

function normalizeNasSpeedtestResult(
  raw: Record<string, unknown> | null | undefined,
  fallbackUrl?: string,
): NasSpeedtestResult {
  const dl =
    raw?.download && typeof raw.download === 'object'
      ? (raw.download as Record<string, unknown>)
      : null;
  const ul =
    raw?.upload && typeof raw.upload === 'object'
      ? (raw.upload as Record<string, unknown>)
      : null;
  const tierRaw = String(raw?.networkTier ?? 'remote_slow');
  const networkTier: NasSpeedtestNetworkTier =
    tierRaw === 'lan' || tierRaw === 'good' || tierRaw === 'remote_slow'
      ? tierRaw
      : 'remote_slow';
  const samplesMs = Array.isArray(raw?.samplesMs)
    ? raw.samplesMs.map((n) => Number(n)).filter((n) => Number.isFinite(n))
    : [];
  return {
    ok: raw?.ok !== false,
    targetUrl: String(raw?.remoteUrl ?? raw?.targetUrl ?? fallbackUrl ?? ''),
    latencySupported: raw?.latencySupported !== false,
    bandwidthSupported:
      typeof raw?.bandwidthSupported === 'boolean'
        ? raw.bandwidthSupported
        : Boolean(dl || ul),
    minMs: Number(raw?.minMs ?? 0),
    avgMs: Number(raw?.avgMs ?? 0),
    maxMs: Number(raw?.maxMs ?? 0),
    jitterMs: Number(raw?.jitterMs ?? 0),
    samplesMs,
    downloadBytes: dl ? Number(dl.bytes ?? 0) : raw?.downloadBytes != null ? Number(raw.downloadBytes) : null,
    downloadElapsedMs: dl ? Number(dl.elapsedMs ?? 0) : raw?.downloadElapsedMs != null ? Number(raw.downloadElapsedMs) : null,
    downloadMbps: dl ? Number(dl.mbps ?? 0) : raw?.downloadMbps != null ? Number(raw.downloadMbps) : null,
    downloadMbytesPerSec: dl
      ? Number(dl.mbytesPerSec ?? 0)
      : raw?.downloadMbytesPerSec != null
        ? Number(raw.downloadMbytesPerSec)
        : null,
    uploadBytes: ul ? Number(ul.bytes ?? 0) : raw?.uploadBytes != null ? Number(raw.uploadBytes) : null,
    uploadElapsedMs: ul ? Number(ul.elapsedMs ?? 0) : raw?.uploadElapsedMs != null ? Number(raw.uploadElapsedMs) : null,
    uploadMbps: ul ? Number(ul.mbps ?? 0) : raw?.uploadMbps != null ? Number(raw.uploadMbps) : null,
    uploadMbytesPerSec: ul
      ? Number(ul.mbytesPerSec ?? 0)
      : raw?.uploadMbytesPerSec != null
        ? Number(raw.uploadMbytesPerSec)
        : null,
    networkTier,
    recommendedUploadMode: normalizeMirrorUploadMode(raw?.recommendedUploadMode),
    note: raw?.bandwidthNote
      ? String(raw.bandwidthNote)
      : raw?.note
        ? String(raw.note)
        : raw?.recommendationReason
          ? String(raw.recommendationReason)
          : null,
    error: raw?.error ? String(raw.error) : null,
  };
}

export async function runBrowserDirectSpeedtest(
  opts?: BrowserDirectSpeedtestOptions,
): Promise<NasSpeedtestResult> {
  if (!opts?.baseUrl && isTauriRuntime()) {
    await initDesktopLocalApiBaseUrl();
  }
  const rawBase = (opts?.baseUrl ?? getApiBaseUrl()).trim().replace(/\/+$/, '');
  const targetUrl = rawBase || (typeof window !== 'undefined' ? window.location.origin : '');
  const probeCount = Math.max(1, Math.min(10, opts?.probeCount ?? 5));
  const downloadBytes = Math.max(64 * 1024, Math.min(16 * 1024 * 1024, opts?.downloadBytes ?? 4 * 1024 * 1024));
  const uploadBytes = Math.max(64 * 1024, Math.min(16 * 1024 * 1024, opts?.uploadBytes ?? 2 * 1024 * 1024));

  const headers: Record<string, string> = { ...getActiveCfAccessHeaders() };
  const token = (opts?.token ?? getActiveAuthToken()).trim();
  if (token) {
    headers['Authorization'] = `Bearer ${token}`;
    headers['X-Vault-Token'] = token;
  }
  if (opts?.cfAccessClientId?.trim()) {
    headers['CF-Access-Client-Id'] = opts.cfAccessClientId.trim();
  }
  if (opts?.cfAccessClientSecret?.trim()) {
    headers['CF-Access-Client-Secret'] = opts.cfAccessClientSecret.trim();
  }

  const samplesMs: number[] = [];
  const nowMs = () => (typeof performance !== 'undefined' ? performance.now() : Date.now());

  try {
    for (let i = 0; i < probeCount; i += 1) {
      const t0 = nowMs();
      const resp = await fetch(`${rawBase}/api/health?_t=${Date.now()}-${i}`, {
        method: 'GET',
        cache: 'no-store',
        credentials: 'same-origin',
        headers: Object.keys(headers).length > 0 ? headers : undefined,
      });
      await resp.text().catch(() => '');
      if (resp.status === 401 || resp.status === 403) {
        return {
          ok: false,
          targetUrl,
          latencySupported: false,
          bandwidthSupported: false,
          minMs: 0,
          avgMs: 0,
          maxMs: 0,
          jitterMs: 0,
          samplesMs: [],
          networkTier: 'remote_slow',
          recommendedUploadMode: 'placeholder_first',
          error: `鉴权失败 (HTTP ${resp.status})，请检查 API Token 或 Cloudflare Access 配置`,
        };
      }
      if (!resp.ok) {
        throw new Error(`健康探测失败 (HTTP ${resp.status})`);
      }
      samplesMs.push(Math.max(0.1, Number((nowMs() - t0).toFixed(2))));
    }
  } catch (err) {
    return {
      ok: false,
      targetUrl,
      latencySupported: false,
      bandwidthSupported: false,
      minMs: 0,
      avgMs: 0,
      maxMs: 0,
      jitterMs: 0,
      samplesMs: [],
      networkTier: 'remote_slow',
      recommendedUploadMode: 'placeholder_first',
      error: err instanceof Error ? err.message : '无法连接到目标 NAS 节点',
    };
  }

  const minMs = Number(Math.min(...samplesMs).toFixed(2));
  const maxMs = Number(Math.max(...samplesMs).toFixed(2));
  const avgMs = Number((samplesMs.reduce((a, b) => a + b, 0) / samplesMs.length).toFixed(2));
  let jitterSum = 0;
  for (let i = 1; i < samplesMs.length; i += 1) {
    jitterSum += Math.abs(samplesMs[i] - samplesMs[i - 1]);
  }
  const jitterMs = samplesMs.length > 1 ? Number((jitterSum / (samplesMs.length - 1)).toFixed(2)) : 0;

  let downloadElapsedMs: number | null = null;
  let actualDownloadBytes: number | null = null;
  let downloadMbps: number | null = null;
  let downloadMbytesPerSec: number | null = null;
  let uploadElapsedMs: number | null = null;
  let actualUploadBytes: number | null = null;
  let uploadMbps: number | null = null;
  let uploadMbytesPerSec: number | null = null;
  let bandwidthSupported = false;
  let note: string | null = null;

  // Download test
  try {
    const t0 = nowMs();
    const dlResp = await fetch(
      `${rawBase}/api/v2/net/download-test?bytes=${downloadBytes}&_t=${Date.now()}`,
      {
        method: 'GET',
        cache: 'no-store',
        credentials: 'same-origin',
        headers: Object.keys(headers).length > 0 ? headers : undefined,
      },
    );
    if (dlResp.status === 401 || dlResp.status === 403) {
      return {
        ok: false,
        targetUrl,
        latencySupported: true,
        bandwidthSupported: false,
        minMs,
        avgMs,
        maxMs,
        jitterMs,
        samplesMs,
        networkTier: 'remote_slow',
        recommendedUploadMode: 'placeholder_first',
        error: `下载测速鉴权失败 (HTTP ${dlResp.status})，请检查 API Token 或 Cloudflare Access 配置`,
      };
    }
    if (dlResp.status === 404 || dlResp.status === 405) {
      note = '远端 NAS 版本较旧，暂不支持带宽测速接口，已降级为延迟探测。';
    } else if (dlResp.ok) {
      const buf = await dlResp.arrayBuffer();
      const elapsed = Math.max(1, nowMs() - t0);
      actualDownloadBytes = buf.byteLength;
      downloadElapsedMs = Number(elapsed.toFixed(1));
      const sec = elapsed / 1000;
      downloadMbps = Number(((buf.byteLength * 8) / sec / 1_000_000).toFixed(2));
      downloadMbytesPerSec = Number((buf.byteLength / (1024 * 1024) / sec).toFixed(2));
      bandwidthSupported = true;
    } else {
      note = `下载测速返回 HTTP ${dlResp.status}，已跳过下载测速。`;
    }
  } catch (err) {
    note = err instanceof Error ? `下载测速失败：${err.message}` : '下载测速失败';
  }

  // Upload test (skip if server already reported 404/405 on download test)
  if (!note || !note.includes('版本较旧')) {
    try {
      const payload = makeIncompressibleBytes(uploadBytes);
      const t0 = nowMs();
      const ulResp = await fetch(`${rawBase}/api/v2/net/upload-test`, {
        method: 'POST',
        cache: 'no-store',
        credentials: 'same-origin',
        headers: {
          ...headers,
          'Content-Type': 'application/octet-stream',
        },
        body: payload as unknown as BodyInit,
      });
      if (ulResp.status === 401 || ulResp.status === 403) {
        return {
          ok: false,
          targetUrl,
          latencySupported: true,
          bandwidthSupported: false,
          minMs,
          avgMs,
          maxMs,
          jitterMs,
          samplesMs,
          downloadBytes: actualDownloadBytes,
          downloadElapsedMs,
          downloadMbps,
          downloadMbytesPerSec,
          networkTier: 'remote_slow',
          recommendedUploadMode: 'placeholder_first',
          error: `上传测速鉴权失败 (HTTP ${ulResp.status})，请检查 API Token 或 Cloudflare Access 配置`,
        };
      }
      if (ulResp.status === 404 || ulResp.status === 405) {
        note = note ?? '远端 NAS 暂不支持上传测速接口，已仅展示延迟/下载数据。';
      } else if (ulResp.ok) {
        const clientElapsed = Math.max(1, nowMs() - t0);
        const json = (await ulResp.json().catch(() => null)) as Record<string, unknown> | null;
        const recvBytes = Number(json?.receivedBytes ?? payload.byteLength);
        const serverElapsed = Number(json?.elapsedMs ?? 0);
        const elapsed = serverElapsed > 0 ? Math.max(serverElapsed, clientElapsed * 0.5) : clientElapsed;
        actualUploadBytes = recvBytes;
        uploadElapsedMs = Number(elapsed.toFixed(1));
        const sec = elapsed / 1000;
        uploadMbps = Number(((recvBytes * 8) / sec / 1_000_000).toFixed(2));
        uploadMbytesPerSec = Number((recvBytes / (1024 * 1024) / sec).toFixed(2));
        bandwidthSupported = true;
      } else {
        note = note ?? `上传测速返回 HTTP ${ulResp.status}，已跳过上传测速。`;
      }
    } catch (err) {
      note = note ?? (err instanceof Error ? `上传测速失败：${err.message}` : '上传测速失败');
    }
  }

  const { networkTier, recommendedUploadMode } = classifyNasNetwork(
    avgMs,
    downloadMbps,
    uploadMbps,
  );

  return {
    ok: true,
    targetUrl,
    latencySupported: true,
    bandwidthSupported,
    minMs,
    avgMs,
    maxMs,
    jitterMs,
    samplesMs,
    downloadBytes: actualDownloadBytes,
    downloadElapsedMs,
    downloadMbps,
    downloadMbytesPerSec,
    uploadBytes: actualUploadBytes,
    uploadElapsedMs,
    uploadMbps,
    uploadMbytesPerSec,
    networkTier,
    recommendedUploadMode,
    note,
    error: null,
  };
}

async function parseErrorResponse(response: Response): Promise<never> {
  const rawText = await response.text().catch(() => '');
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
  throw new ApiHttpError(message, response.status, errorCode, parsedObj);
}

function getMirrorApiBaseUrl(): string {
  return isTauriRuntime() ? getLocalDesktopApiBaseUrl() : getApiBaseUrl();
}

async function requestJson<T>(
  method: 'GET' | 'POST' | 'PUT' | 'DELETE',
  path: string,
  body?: unknown,
  options?: { baseUrl?: string; skipRemoteAuth?: boolean; useLocalMirrorBase?: boolean },
): Promise<T> {
  if (isTauriRuntime()) {
    await initDesktopLocalApiBaseUrl();
  }
  const baseUrl =
    options?.baseUrl ?? (options?.useLocalMirrorBase ? getMirrorApiBaseUrl() : getApiBaseUrl());
  const url = `${baseUrl}${path}`;
  const headers: Record<string, string> = options?.skipRemoteAuth
    ? body !== undefined
      ? { 'Content-Type': 'application/json' }
      : {}
    : buildAuthHeaders(body !== undefined ? { 'Content-Type': 'application/json' } : undefined);
  let response: Response;
  try {
    response = await fetch(url, {
      method,
      cache: 'no-store',
      credentials: 'same-origin',
      headers: Object.keys(headers).length > 0 ? headers : undefined,
      body: body !== undefined ? JSON.stringify(body) : undefined,
    });
  } catch (err) {
    throw new ApiUnavailableError(
      err instanceof Error ? err.message : '无法连接到协作后端服务',
    );
  }

  if (response.status === 502 || response.status === 503 || response.status === 504) {
    throw new ApiUnavailableError(`后端服务暂未就绪 (HTTP ${response.status})`);
  }

  if (!response.ok) {
    await parseErrorResponse(response);
  }

  const contentType = response.headers.get('content-type') || '';
  if (response.status === 204 || !contentType.includes('application/json')) {
    return undefined as unknown as T;
  }
  return (await response.json()) as T;
}

function toQuery(params: Record<string, string | number | boolean | undefined>): string {
  const search = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) {
    if (v === undefined || v === '') continue;
    search.set(k, String(v));
  }
  const qs = search.toString();
  return qs ? `?${qs}` : '';
}

const IMAGE_EXTENSIONS = new Set([
  '.png',
  '.jpg',
  '.jpeg',
  '.webp',
  '.gif',
  '.bmp',
  '.ico',
  '.svg',
]);

const KNOWN_BINARY_EXTENSIONS = new Set([
  '.sqlite',
  '.sqlite3',
  '.db',
  '.wal',
  '.shm',
  '.zip',
  '.tar',
  '.gz',
  '.7z',
  '.rar',
  '.pdf',
  '.glb',
  '.gltf',
  '.pmx',
  '.pmd',
  '.vmd',
  '.blend',
  '.blend1',
  '.fbx',
  '.obj',
  '.pyc',
  '.pyo',
  '.pyd',
  '.so',
  '.exe',
  '.dll',
  '.dylib',
  '.woff',
  '.woff2',
  '.ttf',
  '.otf',
  '.mp3',
  '.wav',
  '.ogg',
  '.mp4',
  '.webm',
  '.mov',
]);

function getFileExtension(relPath: string): string {
  const clean = relPath.split('?')[0].split('#')[0];
  const base = clean.slice(Math.max(clean.lastIndexOf('/'), clean.lastIndexOf('\\')) + 1);
  const dot = base.lastIndexOf('.');
  return dot >= 0 ? base.slice(dot).toLowerCase() : '';
}

export function isImageSkillFile(file: { relPath: string; mimeType?: string }): boolean {
  const mime = (file.mimeType || '').split(';')[0].trim().toLowerCase();
  if (mime.startsWith('image/')) return true;
  return IMAGE_EXTENSIONS.has(getFileExtension(file.relPath));
}

export function isBinarySkillFile(file: {
  relPath: string;
  mimeType?: string;
  isText?: boolean;
}): boolean {
  if (isImageSkillFile(file)) return false;
  if (file.isText === false) return true;
  return KNOWN_BINARY_EXTENSIONS.has(getFileExtension(file.relPath));
}

export function getCollabBaseOrigin(): string {
  if (isUsingRemoteNasSource()) {
    const remoteUrl = getRemoteSourceConfig().url.trim();
    if (remoteUrl) return remoteUrl.replace(/\/+$/, '');
  }
  const base = getApiBaseUrl();
  if (base) return base.replace(/\/+$/, '');
  if (typeof window !== 'undefined' && window.location?.origin) {
    return window.location.origin.replace(/\/+$/, '');
  }
  return getLocalDesktopApiBaseUrl();
}

export function normalizeMirrorUploadMode(raw: unknown): MirrorUploadMode {
  if (raw === 'direct') return 'direct';
  if (raw === 'placeholder_then_sync' || raw === 'placeholder_first') {
    return 'placeholder_first';
  }
  return 'placeholder_first';
}

function normalizeMirrorConfig(cfg: EdgeMirrorConfig): EdgeMirrorConfig {
  return {
    ...cfg,
    syncReferences:
      typeof cfg.syncReferences === 'boolean' ? cfg.syncReferences : true,
    uploadMode: normalizeMirrorUploadMode(cfg.uploadMode),
    effectiveRemoteUrl:
      typeof cfg.effectiveRemoteUrl === 'string'
        ? cfg.effectiveRemoteUrl
        : undefined,
    inheritedRemoteTokenSet:
      typeof cfg.inheritedRemoteTokenSet === 'boolean'
        ? cfg.inheritedRemoteTokenSet
        : undefined,
    remoteSessionActive:
      typeof cfg.remoteSessionActive === 'boolean'
        ? cfg.remoteSessionActive
        : undefined,
  };
}

export function formatCfAccessError(err: unknown): string | null {
  if (err instanceof ApiHttpError && err.errorCode === 'CF_ACCESS_REQUIRED') {
    return err.message || '远端 NAS 被 Cloudflare Access 拦截，请填写 CF-Access-Client-Id 与 CF-Access-Client-Secret，或在 Zero Trust 中放行 /api/* 与 /mcp。';
  }
  return null;
}

export function formatCommitSyncError(err: unknown): string | null {
  const cfErr = formatCfAccessError(err);
  if (cfErr) return cfErr;
  if (!(err instanceof ApiHttpError)) return null;
  if (err.errorCode === 'COMMIT_INCOMPLETE') {
    const origin = err.payload?.originNodeName ? String(err.payload.originNodeName) : '';
    const uploaded = Number(err.payload?.uploadedFiles ?? 0);
    const total = Number(err.payload?.totalFiles ?? 0);
    return `该提交仍在上传占位中（${uploaded}/${total} 文件${origin ? `，来源：${origin}` : ''}）。请等待发起端完成同步后再下载或预览。`;
  }
  if (err.errorCode === 'REMOTE_STUB_NOT_HYDRATED') {
    const origin = err.payload?.originNodeName ? String(err.payload.originNodeName) : '';
    return `该提交当前仅为远端元数据${origin ? `（来源：${origin}）` : ''}，本地尚未拉取文件本体。请先点击「按需拉取本体 (Hydrate)」再下载或预览。`;
  }
  return null;
}

export const collabApi = {
  // ---------- Skill Hub ----------
  async listSkills(params?: {
    q?: string;
    scope?: string;
    includeDeleted?: boolean;
  }): Promise<SkillListResponse> {
    const qs = toQuery({
      q: params?.q?.trim(),
      scope: params?.scope,
      includeDeleted: params?.includeDeleted ? 'true' : undefined,
    });
    const data = await requestJson<SkillListResponse>('GET', `/api/v2/skills${qs}`);
    return {
      skills: Array.isArray(data?.skills) ? data.skills : [],
      total: Number(data?.total ?? (Array.isArray(data?.skills) ? data.skills.length : 0)),
    };
  },

  async getSkill(slug: string): Promise<SkillDetail> {
    return requestJson<SkillDetail>('GET', `/api/v2/skills/${encodeURIComponent(slug)}`);
  },

  async readSkillFile(slug: string, relPath: string): Promise<{
    content: string;
    contentType: string;
    etag: string | null;
    revisionNo: number | null;
  }> {
    if (isTauriRuntime()) {
      await initDesktopLocalApiBaseUrl();
    }
    const qs = toQuery({ path: relPath });
    const url = `${getApiBaseUrl()}/api/v2/skills/${encodeURIComponent(slug)}/file${qs}`;
    const headers = buildAuthHeaders();
    let response: Response;
    try {
      response = await fetch(url, {
        method: 'GET',
        credentials: 'same-origin',
        headers: Object.keys(headers).length > 0 ? headers : undefined,
      });
    } catch (err) {
      throw new ApiUnavailableError(
        err instanceof Error ? err.message : '无法读取技能文件',
      );
    }
    if (!response.ok) {
      await parseErrorResponse(response);
    }
    const contentType = response.headers.get('content-type') || 'text/plain; charset=utf-8';
    const content = await response.text();
    const revHeader = response.headers.get('x-skill-revision-no');
    return {
      content,
      contentType,
      etag: response.headers.get('etag'),
      revisionNo: revHeader ? Number(revHeader) : null,
    };
  },

  async readSkillFileBlob(
    slug: string,
    relPath: string,
    revisionNo?: number,
  ): Promise<{ blob: Blob; contentType: string }> {
    if (isTauriRuntime()) {
      await initDesktopLocalApiBaseUrl();
    }
    const qs = toQuery({
      path: relPath,
      revisionNo: revisionNo !== undefined ? revisionNo : undefined,
    });
    const url = `${getApiBaseUrl()}/api/v2/skills/${encodeURIComponent(slug)}/file${qs}`;
    const headers = buildAuthHeaders();
    let response: Response;
    try {
      response = await fetch(url, {
        method: 'GET',
        credentials: 'same-origin',
        headers: Object.keys(headers).length > 0 ? headers : undefined,
      });
    } catch (err) {
      throw new ApiUnavailableError(
        err instanceof Error ? err.message : '无法读取技能文件',
      );
    }
    if (!response.ok) {
      await parseErrorResponse(response);
    }
    const contentType = response.headers.get('content-type') || 'application/octet-stream';
    const blob = await response.blob();
    return { blob, contentType };
  },

  async upsertSkill(slug: string, payload: UpsertSkillRequest): Promise<SkillDetail> {
    return requestJson<SkillDetail>(
      'PUT',
      `/api/v2/skills/${encodeURIComponent(slug)}`,
      payload,
    );
  },

  async deleteSkill(slug: string): Promise<DeleteSkillResponse> {
    return requestJson<DeleteSkillResponse>(
      'DELETE',
      `/api/v2/skills/${encodeURIComponent(slug)}`,
    );
  },

  async getSkillsManifest(scope?: string): Promise<SkillManifestResponse> {
    const qs = toQuery({ scope });
    return requestJson<SkillManifestResponse>('GET', `/api/v2/skills/manifest${qs}`);
  },

  async listSkillUpdates(opts?: {
    scope?: string;
    limit?: number;
  }): Promise<SkillUpdatesSummary> {
    const qs = toQuery({
      scope: opts?.scope || undefined,
      limit: opts?.limit,
    });
    const data = await requestJson<SkillUpdatesSummary>('GET', `/api/v2/skills/updates${qs}`);
    return {
      updates: Array.isArray(data?.updates) ? data.updates : [],
      lowScoreSkills: Array.isArray(data?.lowScoreSkills) ? data.lowScoreSkills : [],
      totalSkills: Number(data?.totalSkills ?? 0),
      ratedSkills: Number(data?.ratedSkills ?? 0),
      needsIterationCount: Number(data?.needsIterationCount ?? 0),
    };
  },

  async listSkillRatings(
    slug: string,
    opts?: { revisionNo?: number; limit?: number },
  ): Promise<{ ratings: SkillRatingRecord[]; total: number }> {
    const qs = toQuery({
      revisionNo: opts?.revisionNo !== undefined ? opts.revisionNo : undefined,
      limit: opts?.limit,
    });
    const data = await requestJson<{ ratings: SkillRatingRecord[]; total: number }>(
      'GET',
      `/api/v2/skills/${encodeURIComponent(slug)}/ratings${qs}`,
    );
    const ratings = Array.isArray(data?.ratings) ? data.ratings : [];
    return {
      ratings,
      total: Number(data?.total ?? ratings.length),
    };
  },

  async rateSkill(
    slug: string,
    body: CreateSkillRatingRequest,
  ): Promise<CreateSkillRatingResponse> {
    return requestJson<CreateSkillRatingResponse>(
      'POST',
      `/api/v2/skills/${encodeURIComponent(slug)}/ratings`,
      body,
    );
  },

  async iterateSkill(slug: string, body: IterateSkillRequest): Promise<SkillDetail> {
    return requestJson<SkillDetail>(
      'POST',
      `/api/v2/skills/${encodeURIComponent(slug)}/iterate`,
      body,
    );
  },

  // ---------- Auto-Skill Lessons ----------
  async searchLessons(params?: {
    q?: string;
    scope?: string;
    tier?: SkillLessonTier | '';
    status?: SkillLessonStatus | '';
    includeGlobal?: boolean;
    limit?: number;
  }): Promise<{ lessons: SkillLesson[]; total: number }> {
    const qs = toQuery({
      q: params?.q?.trim(),
      scope: params?.scope,
      tier: params?.tier || undefined,
      status: params?.status || undefined,
      includeGlobal: params?.includeGlobal === false ? 'false' : 'true',
      limit: params?.limit ?? 30,
    });
    const data = await requestJson<{ lessons: SkillLesson[]; total: number }>(
      'GET',
      `/api/v2/skill-lessons${qs}`,
    );
    return {
      lessons: Array.isArray(data?.lessons) ? data.lessons : [],
      total: Number(data?.total ?? 0),
    };
  },

  async recordLesson(payload: RecordLessonRequest): Promise<RecordLessonResponse> {
    return requestJson<RecordLessonResponse>('POST', '/api/v2/skill-lessons', payload);
  },

  async listLessonCandidates(params?: {
    scope?: string;
    status?: string;
  }): Promise<{ candidates: SkillLessonCandidate[]; total: number }> {
    const qs = toQuery({
      scope: params?.scope,
      status: params?.status ?? 'pending',
    });
    const data = await requestJson<{ candidates: SkillLessonCandidate[]; total: number }>(
      'GET',
      `/api/v2/skill-lessons/candidates${qs}`,
    );
    return {
      candidates: Array.isArray(data?.candidates) ? data.candidates : [],
      total: Number(data?.total ?? 0),
    };
  },

  async reviewLessonCandidate(
    candidateId: string,
    payload: ReviewLessonCandidateRequest,
  ): Promise<ReviewLessonCandidateResponse> {
    return requestJson<ReviewLessonCandidateResponse>(
      'POST',
      `/api/v2/skill-lessons/candidates/${encodeURIComponent(candidateId)}/review`,
      payload,
    );
  },

  async getSkillBudget(scope?: string): Promise<SkillBudgetSummary> {
    const qs = toQuery({ scope });
    return requestJson<SkillBudgetSummary>('GET', `/api/v2/skill-lessons/budget${qs}`);
  },

  // ---------- Placeholders & Multi-Site Edge Mirror ----------
  async listPlaceholders(): Promise<PlaceholderCommitSummary[]> {
    const data = await requestJson<{ placeholders: PlaceholderCommitSummary[] }>(
      'GET',
      '/api/v2/sync/placeholders',
    );
    return Array.isArray(data?.placeholders) ? data.placeholders : [];
  },

  async cancelPlaceholder(commitId: string): Promise<CancelPlaceholderResponse> {
    return requestJson<CancelPlaceholderResponse>(
      'DELETE',
      `/api/v2/sync/placeholder/${encodeURIComponent(commitId)}`,
    );
  },

  async getMirrorConfig(): Promise<EdgeMirrorConfig> {
    if (isTauriRuntime()) {
      const cfg = await window.__TAURI_INTERNALS__!.invoke<EdgeMirrorConfig>(
        'get_mirror_config_v2',
        undefined,
      );
      return normalizeMirrorConfig(cfg);
    }
    const cfg = await requestJson<EdgeMirrorConfig>('GET', '/api/v2/mirror/config', undefined, {
      useLocalMirrorBase: true,
      skipRemoteAuth: false,
    });
    return normalizeMirrorConfig(cfg);
  },

  async saveMirrorConfig(
    config: Partial<EdgeMirrorConfig>,
  ): Promise<EdgeMirrorConfig> {
    const payload: Partial<EdgeMirrorConfig> = {
      ...config,
      ...(config.uploadMode !== undefined
        ? { uploadMode: normalizeMirrorUploadMode(config.uploadMode) }
        : {}),
      ...(config.syncReferences !== undefined
        ? { syncReferences: Boolean(config.syncReferences) }
        : {}),
    };
    if (isTauriRuntime()) {
      const saved = await window.__TAURI_INTERNALS__!.invoke<EdgeMirrorConfig>(
        'save_mirror_config_v2',
        { request: payload },
      );
      return normalizeMirrorConfig(saved);
    }
    const saved = await requestJson<EdgeMirrorConfig>('PUT', '/api/v2/mirror/config', payload, {
      useLocalMirrorBase: true,
      skipRemoteAuth: false,
    });
    return normalizeMirrorConfig(saved);
  },

  async getMirrorStatus(): Promise<EdgeMirrorStatus> {
    if (isTauriRuntime()) {
      return window.__TAURI_INTERNALS__!.invoke<EdgeMirrorStatus>(
        'get_mirror_status_v2',
        undefined,
      );
    }
    return requestJson<EdgeMirrorStatus>('GET', '/api/v2/mirror/status', undefined, {
      useLocalMirrorBase: true,
      skipRemoteAuth: false,
    });
  },

  async triggerMirrorSync(payload?: MirrorSyncRequest): Promise<MirrorSyncResult> {
    if (isTauriRuntime()) {
      return window.__TAURI_INTERNALS__!.invoke<MirrorSyncResult>(
        'trigger_mirror_sync_v2',
        { request: payload ?? {} },
      );
    }
    return requestJson<MirrorSyncResult>('POST', '/api/v2/mirror/sync', payload ?? {}, {
      useLocalMirrorBase: true,
      skipRemoteAuth: false,
    });
  },

  async hydrateCommit(commitId: string): Promise<MirrorHydrateResult> {
    if (isTauriRuntime()) {
      return window.__TAURI_INTERNALS__!.invoke<MirrorHydrateResult>(
        'hydrate_mirror_commit_v2',
        { commitId },
      );
    }
    return requestJson<MirrorHydrateResult>(
      'POST',
      `/api/v2/mirror/hydrate/${encodeURIComponent(commitId)}`,
      {},
      {
        useLocalMirrorBase: true,
        skipRemoteAuth: false,
      },
    );
  },

  async evictMirrorCache(payload?: MirrorEvictRequest): Promise<MirrorEvictResult> {
    if (isTauriRuntime()) {
      return window.__TAURI_INTERNALS__!.invoke<MirrorEvictResult>(
        'evict_mirror_cache_v2',
        { request: payload ?? {} },
      );
    }
    return requestJson<MirrorEvictResult>('POST', '/api/v2/mirror/evict', payload ?? {}, {
      useLocalMirrorBase: true,
      skipRemoteAuth: false,
    });
  },

  async pinAndCacheToLocal(req: PinCacheRequest): Promise<PinCacheResponse> {
    if (isTauriRuntime()) {
      return window.__TAURI_INTERNALS__!.invoke<PinCacheResponse>(
        'pin_and_cache_to_local',
        { request: req },
      );
    }
    return requestJson<PinCacheResponse>('POST', '/api/v2/mirror/pin-cache', req, {
      useLocalMirrorBase: true,
      skipRemoteAuth: false,
    });
  },

  async removeKnownMirrorNode(nodeId: string): Promise<{ ok: boolean; nodeId: string }> {
    return requestJson<{ ok: boolean; nodeId: string }>(
      'DELETE',
      `/api/v2/mirror/nodes/${encodeURIComponent(nodeId)}`,
      undefined,
      {
        useLocalMirrorBase: true,
        skipRemoteAuth: false,
      },
    );
  },

  // ---------- Client Releases & Speedtest ----------
  async getClientReleases(refresh = false): Promise<ClientReleasesResponse> {
    const qs = toQuery({ refresh: refresh ? 'true' : undefined });
    const data = await requestJson<Record<string, unknown>>('GET', `/api/v2/client-releases${qs}`);
    const rawLocal = Array.isArray(data?.localFiles) ? data.localFiles : [];
    const localFiles = rawLocal.map((item) => {
      const f = (item ?? {}) as Record<string, unknown>;
      return {
        fileName: String(f.fileName ?? f.filename ?? ''),
        sizeBytes: Number(f.sizeBytes ?? 0),
        updatedAt: f.updatedAt ? String(f.updatedAt) : f.modifiedAt ? String(f.modifiedAt) : null,
        downloadUrl: String(f.downloadUrl ?? ''),
        platform: f.platform ? String(f.platform) : undefined,
        kind: f.kind ? String(f.kind) : undefined,
        sha256: f.sha256 ? String(f.sha256) : null,
      };
    });
    return {
      serverVersion: String(data?.serverVersion ?? '0.0.0'),
      repo: String(data?.repo ?? 'AiMiDi/MMD-Vault'),
      githubReleasesPageUrl: String(
        data?.githubReleasesPageUrl ?? 'https://github.com/AiMiDi/MMD-Vault/releases',
      ),
      recommendedDownloadUrl: data?.recommendedDownloadUrl ? String(data.recommendedDownloadUrl) : null,
      recommendedSource: data?.recommendedSource ? String(data.recommendedSource) : null,
      localReleasesDir: data?.localReleasesDir ? String(data.localReleasesDir) : null,
      localFiles,
      githubRelease: (data?.githubRelease as ClientReleasesResponse['githubRelease']) ?? null,
      githubError: data?.githubError ? String(data.githubError) : null,
      cachedAt: data?.cachedAt ? String(data.cachedAt) : null,
    };
  },

  async runNasSpeedtest(req?: NasSpeedtestRequest): Promise<NasSpeedtestResult> {
    if (isTauriRuntime()) {
      const raw = await window.__TAURI_INTERNALS__!.invoke<Record<string, unknown>>(
        'run_nas_speedtest_v2',
        { request: req ?? {} },
      );
      return normalizeNasSpeedtestResult(raw, req?.remoteUrl);
    }
    const raw = await requestJson<Record<string, unknown>>(
      'POST',
      '/api/v2/mirror/speedtest',
      req ?? {},
    );
    return normalizeNasSpeedtestResult(raw, req?.remoteUrl);
  },

  // ---------- Windows Desktop Client In-Place Self-Upgrade ----------
  async checkDesktopUpdate(
    preferSource: DesktopUpdateSourcePreference = 'auto',
  ): Promise<DesktopUpdateCheckResult> {
    if (!isTauriRuntime()) {
      throw new Error('原地升级仅支持 Windows 桌面客户端');
    }
    return window.__TAURI_INTERNALS__!.invoke<DesktopUpdateCheckResult>(
      'check_desktop_update',
      { preferSource },
    );
  },

  async getDesktopUpdateStatus(): Promise<DesktopUpdateProgress> {
    if (!isTauriRuntime()) {
      throw new Error('原地升级仅支持 Windows 桌面客户端');
    }
    return window.__TAURI_INTERNALS__!.invoke<DesktopUpdateProgress>(
      'get_desktop_update_status',
      undefined,
    );
  },

  async startDesktopSelfUpdate(
    request?: DesktopUpdateStartRequest,
  ): Promise<DesktopUpdateProgress> {
    if (!isTauriRuntime()) {
      throw new Error('原地升级仅支持 Windows 桌面客户端');
    }
    return window.__TAURI_INTERNALS__!.invoke<DesktopUpdateProgress>(
      'start_desktop_self_update',
      { request: request ?? {} },
    );
  },

  // ---------- Live Transfer Telemetry & Local Software Detection ----------
  async getLiveTransferStatus(): Promise<LiveTransferStatus> {
    if (isTauriRuntime()) {
      return window.__TAURI_INTERNALS__!.invoke<LiveTransferStatus>(
        'get_live_transfer_status',
        undefined,
      );
    }
    return requestJson<LiveTransferStatus>('GET', '/api/v2/transfers/live');
  },

  async cancelTransferTask(taskId: string): Promise<CancelTransferTaskResponse> {
    if (isTauriRuntime()) {
      return window.__TAURI_INTERNALS__!.invoke<CancelTransferTaskResponse>(
        'cancel_transfer_task',
        { taskId },
      );
    }
    return requestJson<CancelTransferTaskResponse>(
      'POST',
      `/api/v2/transfers/${encodeURIComponent(taskId)}/cancel`,
      {},
      {
        useLocalMirrorBase: true,
        skipRemoteAuth: false,
      },
    );
  },

  async detectLocalSoftwarePaths(): Promise<DetectedSoftwarePaths> {
    if (isTauriRuntime()) {
      return window.__TAURI_INTERNALS__!.invoke<DetectedSoftwarePaths>(
        'detect_local_software_paths',
        undefined,
      );
    }
    return requestJson<DetectedSoftwarePaths>(
      'POST',
      '/api/v2/mirror/detect-local-env',
      {},
      {
        useLocalMirrorBase: true,
        skipRemoteAuth: false,
      },
    );
  },

  // ---------- PE & Blender Tool/Plugin Vault Alignment ----------
  async listToolBundles(params?: {
    kind?: string;
    includeDeleted?: boolean;
    scopeSource?: 'active' | 'local';
  }): Promise<{ bundles: ToolBundleSummary[]; total: number }> {
    if (params?.scopeSource === 'local' && isTauriRuntime()) {
      const data = await window.__TAURI_INTERNALS__!.invoke<{
        bundles?: ToolBundleSummary[];
        total?: number;
      }>('list_local_tool_bundles_v2', {
        kind: params?.kind || undefined,
        includeDeleted: params?.includeDeleted,
      });
      const bundles = Array.isArray(data?.bundles) ? data.bundles : [];
      return { bundles, total: Number(data?.total ?? bundles.length) };
    }
    const qs = toQuery({
      kind: params?.kind || undefined,
      includeDeleted: params?.includeDeleted ? 'true' : undefined,
    });
    const data = await requestJson<{ bundles: ToolBundleSummary[]; total: number }>(
      'GET',
      `/api/v2/tools${qs}`,
    );
    const bundles = Array.isArray(data?.bundles) ? data.bundles : [];
    return { bundles, total: Number(data?.total ?? bundles.length) };
  },

  async getToolBundle(
    slug: string,
    revisionNo?: number,
    scopeSource?: 'active' | 'local',
  ): Promise<ToolBundleDetail> {
    if (scopeSource === 'local' && isTauriRuntime()) {
      return window.__TAURI_INTERNALS__!.invoke<ToolBundleDetail>(
        'get_local_tool_bundle_v2',
        { slug, revisionNo },
      );
    }
    const qs = toQuery({
      revisionNo: revisionNo !== undefined ? revisionNo : undefined,
    });
    return requestJson<ToolBundleDetail>(
      'GET',
      `/api/v2/tools/${encodeURIComponent(slug)}${qs}`,
    );
  },

  async deleteToolBundle(
    slug: string,
    scopeSource?: 'active' | 'local',
  ): Promise<{ ok: boolean; slug: string }> {
    if (scopeSource === 'local' && isTauriRuntime()) {
      return window.__TAURI_INTERNALS__!.invoke<{ ok: boolean; slug: string }>(
        'delete_local_tool_bundle_v2',
        { slug },
      );
    }
    return requestJson<{ ok: boolean; slug: string }>(
      'DELETE',
      `/api/v2/tools/${encodeURIComponent(slug)}`,
    );
  },

  async discoverLocalToolSources(): Promise<LocalToolDiscoveryResult> {
    if (isTauriRuntime()) {
      return window.__TAURI_INTERNALS__!.invoke<LocalToolDiscoveryResult>(
        'discover_local_tool_sources_v2',
        undefined,
      );
    }
    return requestJson<LocalToolDiscoveryResult>(
      'POST',
      '/api/v2/tools/local/discover',
      {},
      {
        useLocalMirrorBase: true,
        skipRemoteAuth: false,
      },
    );
  },

  async packAndUploadToolBundle(req: PackUploadToolRequest): Promise<PackUploadToolResult> {
    if (isTauriRuntime()) {
      return window.__TAURI_INTERNALS__!.invoke<PackUploadToolResult>(
        'pack_and_upload_tool_bundle_v2',
        { request: req },
      );
    }
    return requestJson<PackUploadToolResult>(
      'POST',
      '/api/v2/tools/local/pack-and-upload',
      req,
      {
        useLocalMirrorBase: true,
        skipRemoteAuth: false,
      },
    );
  },

  async previewToolBundleAlign(req: ToolAlignRequest): Promise<ToolAlignPreview> {
    if (isTauriRuntime()) {
      return window.__TAURI_INTERNALS__!.invoke<ToolAlignPreview>(
        'preview_tool_bundle_align_v2',
        { request: req },
      );
    }
    return requestJson<ToolAlignPreview>(
      'POST',
      '/api/v2/tools/local/preview-align',
      req,
      {
        useLocalMirrorBase: true,
        skipRemoteAuth: false,
      },
    );
  },

  async applyToolBundleAlign(req: ToolAlignRequest): Promise<ToolAlignApplyResult> {
    if (isTauriRuntime()) {
      return window.__TAURI_INTERNALS__!.invoke<ToolAlignApplyResult>(
        'apply_tool_bundle_align_v2',
        { request: req },
      );
    }
    return requestJson<ToolAlignApplyResult>(
      'POST',
      '/api/v2/tools/local/apply-align',
      req,
      {
        useLocalMirrorBase: true,
        skipRemoteAuth: false,
      },
    );
  },

  // ---------- Live Streamable HTTP MCP Probe ----------
  async listMcpTools(): Promise<{
    sessionId: string | null;
    tools: McpToolDescriptor[];
    endpoint: string;
  }> {
    if (isTauriRuntime()) {
      await initDesktopLocalApiBaseUrl();
    }
    const endpoint = `${getApiBaseUrl()}/mcp`;
    const initHeaders = buildAuthHeaders({
      'Content-Type': 'application/json',
      Accept: 'application/json, text/event-stream',
    });
    const initResp = await fetch(endpoint, {
      method: 'POST',
      credentials: 'same-origin',
      headers: initHeaders,
      body: JSON.stringify({
        jsonrpc: '2.0',
        id: 1,
        method: 'initialize',
        params: {
          protocolVersion: '2025-03-26',
          capabilities: {},
          clientInfo: { name: 'model-vault-ui', version: '0.1.0' },
        },
      }),
    });
    if (!initResp.ok) {
      await parseErrorResponse(initResp);
    }
    const sessionId = initResp.headers.get('mcp-session-id');

    const listHeaders = buildAuthHeaders({
      'Content-Type': 'application/json',
      Accept: 'application/json, text/event-stream',
      ...(sessionId ? { 'Mcp-Session-Id': sessionId } : {}),
    });
    const listResp = await fetch(endpoint, {
      method: 'POST',
      credentials: 'same-origin',
      headers: listHeaders,
      body: JSON.stringify({
        jsonrpc: '2.0',
        id: 2,
        method: 'tools/list',
        params: {},
      }),
    });
    if (!listResp.ok) {
      await parseErrorResponse(listResp);
    }
    const json = (await listResp.json()) as {
      result?: { tools?: McpToolDescriptor[] };
      error?: { message?: string };
    };
    if (json.error) {
      throw new ApiHttpError(json.error.message || 'MCP tools/list 失败', 500);
    }
    return {
      sessionId,
      tools: Array.isArray(json.result?.tools) ? json.result!.tools! : [],
      endpoint: `${getCollabBaseOrigin()}/mcp`,
    };
  },
};
