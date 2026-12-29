import {
  ApiHttpError,
  ApiUnavailableError,
  AuthRequiredError,
  getActiveAuthToken,
  getApiBaseUrl,
} from './vaultApi';
import type {
  CancelPlaceholderResponse,
  DeleteSkillResponse,
  EdgeMirrorConfig,
  EdgeMirrorStatus,
  McpToolDescriptor,
  MirrorEvictRequest,
  MirrorEvictResult,
  MirrorHydrateResult,
  MirrorSyncRequest,
  MirrorSyncResult,
  MirrorUploadMode,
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
  UpsertSkillRequest,
} from '../types/collab';

function buildAuthHeaders(extra?: Record<string, string>): Record<string, string> {
  const headers: Record<string, string> = { ...(extra ?? {}) };
  const token = getActiveAuthToken();
  if (token) {
    headers['Authorization'] = `Bearer ${token}`;
    headers['X-Vault-Token'] = token;
  }
  return headers;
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

async function requestJson<T>(
  method: 'GET' | 'POST' | 'PUT' | 'DELETE',
  path: string,
  body?: unknown,
): Promise<T> {
  const url = `${getApiBaseUrl()}${path}`;
  const headers = buildAuthHeaders(
    body !== undefined ? { 'Content-Type': 'application/json' } : undefined,
  );
  let response: Response;
  try {
    response = await fetch(url, {
      method,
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

export function getCollabBaseOrigin(): string {
  const base = getApiBaseUrl();
  if (base) return base.replace(/\/+$/, '');
  if (typeof window !== 'undefined' && window.location?.origin) {
    return window.location.origin.replace(/\/+$/, '');
  }
  return 'http://127.0.0.1:17420';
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
    uploadMode: normalizeMirrorUploadMode(cfg.uploadMode),
  };
}

export function formatCommitSyncError(err: unknown): string | null {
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
    const cfg = await requestJson<EdgeMirrorConfig>('GET', '/api/v2/mirror/config');
    return normalizeMirrorConfig(cfg);
  },

  async saveMirrorConfig(
    config: Partial<EdgeMirrorConfig>,
  ): Promise<EdgeMirrorConfig> {
    const payload =
      config.uploadMode !== undefined
        ? { ...config, uploadMode: normalizeMirrorUploadMode(config.uploadMode) }
        : config;
    const saved = await requestJson<EdgeMirrorConfig>('PUT', '/api/v2/mirror/config', payload);
    return normalizeMirrorConfig(saved);
  },

  async getMirrorStatus(): Promise<EdgeMirrorStatus> {
    return requestJson<EdgeMirrorStatus>('GET', '/api/v2/mirror/status');
  },

  async triggerMirrorSync(payload?: MirrorSyncRequest): Promise<MirrorSyncResult> {
    return requestJson<MirrorSyncResult>('POST', '/api/v2/mirror/sync', payload ?? {});
  },

  async hydrateCommit(commitId: string): Promise<MirrorHydrateResult> {
    return requestJson<MirrorHydrateResult>(
      'POST',
      `/api/v2/mirror/hydrate/${encodeURIComponent(commitId)}`,
      {},
    );
  },

  async evictMirrorCache(payload?: MirrorEvictRequest): Promise<MirrorEvictResult> {
    return requestJson<MirrorEvictResult>('POST', '/api/v2/mirror/evict', payload ?? {});
  },

  // ---------- Live Streamable HTTP MCP Probe ----------
  async listMcpTools(): Promise<{
    sessionId: string | null;
    tools: McpToolDescriptor[];
    endpoint: string;
  }> {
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
