import {
  ApiHttpError,
  ApiUnavailableError,
  AuthRequiredError,
  getActiveAuthToken,
  getActiveCfAccessHeaders,
  getApiBaseUrl,
  getLocalDesktopApiBaseUrl,
  initDesktopLocalApiBaseUrl,
  isTauriRuntime,
} from './vaultApi';
import type {
  DeleteProjectReferenceResponse,
  DeleteProjectResponse,
  PackUploadProjectRequest,
  PackUploadProjectResult,
  ProjectDependencyReport,
  ProjectDetail,
  ProjectListResponse,
  ProjectRestoreApplyResult,
  ProjectRestorePreview,
  ProjectRestoreRequest,
  ProjectSummary,
  UpsertProjectMetaInput,
  UpsertProjectReferenceInput,
  UpsertProjectReferenceResponse,
} from '../types/projects';

export type ProjectScopeSource = 'active' | 'local';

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
  options?: { useLocalMirrorBase?: boolean },
): Promise<T> {
  if (isTauriRuntime()) {
    await initDesktopLocalApiBaseUrl();
  }
  const baseUrl = options?.useLocalMirrorBase
    ? isTauriRuntime()
      ? getLocalDesktopApiBaseUrl()
      : getApiBaseUrl()
    : getApiBaseUrl();
  const url = `${baseUrl}${path}`;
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
      err instanceof Error ? err.message : '无法连接到工程后端服务',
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

export const projectsApi = {
  async listProjects(params?: {
    projectType?: string;
    status?: string;
    q?: string;
    includeDeleted?: boolean;
    scopeSource?: ProjectScopeSource;
  }): Promise<ProjectListResponse> {
    if (params?.scopeSource === 'local' && isTauriRuntime()) {
      const data = await window.__TAURI_INTERNALS__!.invoke<{
        projects?: ProjectSummary[];
        total?: number;
      }>('list_local_projects_v2', {
        projectType: params?.projectType || undefined,
        status: params?.status || undefined,
        query: params?.q?.trim() || undefined,
        includeDeleted: params?.includeDeleted,
      });
      const projects = Array.isArray(data?.projects) ? data.projects : [];
      return { projects, total: Number(data?.total ?? projects.length) };
    }
    const qs = toQuery({
      projectType: params?.projectType || undefined,
      status: params?.status || undefined,
      q: params?.q?.trim() || undefined,
      includeDeleted: params?.includeDeleted ? 'true' : undefined,
    });
    const data = await requestJson<ProjectListResponse>('GET', `/api/v2/projects${qs}`);
    const projects = Array.isArray(data?.projects) ? data.projects : [];
    return { projects, total: Number(data?.total ?? projects.length) };
  },

  async getProject(
    slug: string,
    params?: {
      revisionNo?: number;
      includeDeleted?: boolean;
      scopeSource?: ProjectScopeSource;
    },
  ): Promise<ProjectDetail> {
    if (params?.scopeSource === 'local' && isTauriRuntime()) {
      return window.__TAURI_INTERNALS__!.invoke<ProjectDetail>('get_local_project_v2', {
        slug,
        revisionNo: params?.revisionNo,
        includeDeleted: params?.includeDeleted,
      });
    }
    const qs = toQuery({
      revisionNo: params?.revisionNo !== undefined ? params.revisionNo : undefined,
      includeDeleted: params?.includeDeleted ? 'true' : undefined,
    });
    return requestJson<ProjectDetail>(
      'GET',
      `/api/v2/projects/${encodeURIComponent(slug)}${qs}`,
    );
  },

  async saveProjectMeta(
    input: UpsertProjectMetaInput,
    scopeSource?: ProjectScopeSource,
  ): Promise<ProjectDetail> {
    if (scopeSource === 'local' && isTauriRuntime()) {
      return window.__TAURI_INTERNALS__!.invoke<ProjectDetail>(
        'save_local_project_meta_v2',
        { request: input },
      );
    }
    return requestJson<ProjectDetail>('POST', '/api/v2/projects', input);
  },

  async deleteProject(
    slug: string,
    scopeSource?: ProjectScopeSource,
  ): Promise<DeleteProjectResponse> {
    if (scopeSource === 'local' && isTauriRuntime()) {
      return window.__TAURI_INTERNALS__!.invoke<DeleteProjectResponse>(
        'delete_local_project_v2',
        { slug },
      );
    }
    return requestJson<DeleteProjectResponse>(
      'DELETE',
      `/api/v2/projects/${encodeURIComponent(slug)}`,
    );
  },

  async upsertProjectReference(
    slug: string,
    input: UpsertProjectReferenceInput,
    scopeSource?: ProjectScopeSource,
  ): Promise<UpsertProjectReferenceResponse> {
    const payload: UpsertProjectReferenceInput = {
      ...input,
      projectSlug: slug,
    };
    if (scopeSource === 'local' && isTauriRuntime()) {
      return window.__TAURI_INTERNALS__!.invoke<UpsertProjectReferenceResponse>(
        'upsert_local_project_reference_v2',
        { slug, request: payload },
      );
    }
    return requestJson<UpsertProjectReferenceResponse>(
      'POST',
      `/api/v2/projects/${encodeURIComponent(slug)}/references`,
      payload,
    );
  },

  async deleteProjectReference(
    slug: string,
    refId: string,
    scopeSource?: ProjectScopeSource,
  ): Promise<DeleteProjectReferenceResponse> {
    if (scopeSource === 'local' && isTauriRuntime()) {
      return window.__TAURI_INTERNALS__!.invoke<DeleteProjectReferenceResponse>(
        'delete_local_project_reference_v2',
        { slug, refId },
      );
    }
    return requestJson<DeleteProjectReferenceResponse>(
      'DELETE',
      `/api/v2/projects/${encodeURIComponent(slug)}/references/${encodeURIComponent(refId)}`,
    );
  },

  async checkProjectDependencies(
    slug: string,
    scopeSource?: ProjectScopeSource,
  ): Promise<ProjectDependencyReport> {
    if (scopeSource === 'local' && isTauriRuntime()) {
      return window.__TAURI_INTERNALS__!.invoke<ProjectDependencyReport>(
        'check_local_project_dependencies_v2',
        { slug },
      );
    }
    return requestJson<ProjectDependencyReport>(
      'GET',
      `/api/v2/projects/${encodeURIComponent(slug)}/dependencies`,
    );
  },

  async packAndUploadProject(
    req: PackUploadProjectRequest,
  ): Promise<PackUploadProjectResult> {
    if (isTauriRuntime()) {
      return window.__TAURI_INTERNALS__!.invoke<PackUploadProjectResult>(
        'pack_and_upload_project_v2',
        { request: req },
      );
    }
    return requestJson<PackUploadProjectResult>(
      'POST',
      '/api/v2/projects/local/pack-and-upload',
      req,
      { useLocalMirrorBase: true },
    );
  },

  async previewProjectRestore(
    req: ProjectRestoreRequest,
  ): Promise<ProjectRestorePreview> {
    if (isTauriRuntime()) {
      return window.__TAURI_INTERNALS__!.invoke<ProjectRestorePreview>(
        'preview_project_restore_v2',
        { request: req },
      );
    }
    return requestJson<ProjectRestorePreview>(
      'POST',
      '/api/v2/projects/local/preview-restore',
      req,
      { useLocalMirrorBase: true },
    );
  },

  async applyProjectRestore(
    req: ProjectRestoreRequest,
  ): Promise<ProjectRestoreApplyResult> {
    if (isTauriRuntime()) {
      return window.__TAURI_INTERNALS__!.invoke<ProjectRestoreApplyResult>(
        'apply_project_restore_v2',
        { request: req },
      );
    }
    return requestJson<ProjectRestoreApplyResult>(
      'POST',
      '/api/v2/projects/local/apply-restore',
      req,
      { useLocalMirrorBase: true },
    );
  },
};
