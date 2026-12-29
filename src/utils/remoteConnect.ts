export interface RemoteConnectProfile {
  url: string;
  token?: string;
  cfAccessClientId?: string;
  cfAccessClientSecret?: string;
  nodeName?: string;
}

export type ParseRemoteConnectResult =
  | { ok: true; profile: RemoteConnectProfile; source: 'uri' | 'json' | 'url' }
  | { ok: false; error: string };

function normalizeBaseUrl(rawUrl: string): string | null {
  const trimmed = rawUrl.trim();
  if (!trimmed) return null;
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return null;
  }
  if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
    return null;
  }
  if (!parsed.hostname) {
    return null;
  }
  // Remove trailing slashes and any hash/query accidentally pasted on bare origin
  const cleanPath = parsed.pathname.replace(/\/+$/, '');
  return `${parsed.origin}${cleanPath}`;
}

function utf8ToBase64Url(input: string): string {
  const bytes = new TextEncoder().encode(input);
  let binary = '';
  const chunkSize = 0x8000;
  for (let i = 0; i < bytes.length; i += chunkSize) {
    const slice = bytes.subarray(i, i + chunkSize);
    binary += String.fromCharCode(...slice);
  }
  return btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/g, '');
}

function base64UrlToUtf8(b64url: string): string {
  const normalized = b64url.trim().replace(/-/g, '+').replace(/_/g, '/');
  if (!normalized || !/^[A-Za-z0-9+/]*={0,2}$/.test(normalized)) {
    throw new Error('Base64URL 格式无效');
  }
  const padLen = (4 - (normalized.length % 4)) % 4;
  const padded = normalized + '='.repeat(padLen);
  const binary = atob(padded);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i);
  }
  return new TextDecoder('utf-8', { fatal: true }).decode(bytes);
}

function sanitizeProfileObject(obj: Record<string, unknown>): ParseRemoteConnectResult | { ok: true; profile: RemoteConnectProfile } {
  const rawUrl =
    typeof obj.url === 'string'
      ? obj.url
      : typeof obj.remoteUrl === 'string'
        ? obj.remoteUrl
        : typeof obj.remoteVaultUrl === 'string'
          ? obj.remoteVaultUrl
          : '';
  const url = normalizeBaseUrl(rawUrl);
  if (!url) {
    return {
      ok: false,
      error: '连接配置中的服务地址无效，仅支持 http:// 或 https:// 协议',
    };
  }

  const pickStr = (...keys: string[]): string | undefined => {
    for (const k of keys) {
      const val = obj[k];
      if (typeof val === 'string' && val.trim().length > 0) {
        return val.trim();
      }
    }
    return undefined;
  };

  const profile: RemoteConnectProfile = { url };
  const token = pickStr('token', 'apiToken', 'remoteApiToken');
  if (token) profile.token = token;
  const cfId = pickStr('cfAccessClientId', 'cf_access_client_id');
  if (cfId) profile.cfAccessClientId = cfId;
  const cfSecret = pickStr('cfAccessClientSecret', 'cf_access_client_secret');
  if (cfSecret) profile.cfAccessClientSecret = cfSecret;
  const nodeName = pickStr('nodeName', 'node_name');
  if (nodeName) profile.nodeName = nodeName;

  return { ok: true, profile };
}

export function encodeRemoteConnectCode(profile: RemoteConnectProfile): string {
  const url = normalizeBaseUrl(profile.url);
  if (!url) {
    throw new Error('服务地址必须以 http:// 或 https:// 开头');
  }
  const payload: RemoteConnectProfile = { url };
  if (profile.token?.trim()) payload.token = profile.token.trim();
  if (profile.cfAccessClientId?.trim()) {
    payload.cfAccessClientId = profile.cfAccessClientId.trim();
  }
  if (profile.cfAccessClientSecret?.trim()) {
    payload.cfAccessClientSecret = profile.cfAccessClientSecret.trim();
  }
  if (profile.nodeName?.trim()) payload.nodeName = profile.nodeName.trim();

  const encoded = utf8ToBase64Url(JSON.stringify(payload));
  return `mmdvault://connect?v=1&data=${encoded}`;
}

export function parseRemoteConnectInput(raw: string): ParseRemoteConnectResult {
  const trimmed = raw.trim();
  if (!trimmed) {
    return { ok: false, error: '请输入连接码、JSON 配置或 NAS 服务地址' };
  }

  // 1) mmdvault://connect?v=1&data=<base64url-json>
  if (/^mmdvault:\/\//i.test(trimmed)) {
    let parsedUri: URL;
    try {
      parsedUri = new URL(trimmed);
    } catch {
      return { ok: false, error: '无法解析 mmdvault:// 连接码格式' };
    }
    if (parsedUri.hostname.toLowerCase() !== 'connect') {
      return { ok: false, error: '不支持的连接码类型，应为 mmdvault://connect?...' };
    }
    const version = parsedUri.searchParams.get('v');
    if (version && version !== '1') {
      return { ok: false, error: `不支持的连接码版本 v=${version}` };
    }
    const dataParam = parsedUri.searchParams.get('data');
    if (!dataParam) {
      return { ok: false, error: '连接码缺少 data 参数' };
    }
    let decodedJson: string;
    try {
      decodedJson = base64UrlToUtf8(dataParam);
    } catch {
      return { ok: false, error: '连接码 data 字段解码失败（可能已截断或损坏）' };
    }
    let parsedObj: unknown;
    try {
      parsedObj = JSON.parse(decodedJson);
    } catch {
      return { ok: false, error: '连接码解码内容不是有效的 JSON' };
    }
    if (!parsedObj || typeof parsedObj !== 'object' || Array.isArray(parsedObj)) {
      return { ok: false, error: '连接码内容格式错误' };
    }
    const res = sanitizeProfileObject(parsedObj as Record<string, unknown>);
    if (!res.ok) return res;
    return { ok: true, profile: res.profile, source: 'uri' };
  }

  // 2) Raw JSON { url, token?, cfAccessClientId?, cfAccessClientSecret? }
  if (trimmed.startsWith('{')) {
    let parsedObj: unknown;
    try {
      parsedObj = JSON.parse(trimmed);
    } catch {
      return { ok: false, error: 'JSON 格式无效，请检查括号与引号' };
    }
    if (!parsedObj || typeof parsedObj !== 'object' || Array.isArray(parsedObj)) {
      return { ok: false, error: 'JSON 根节点必须是对象' };
    }
    const res = sanitizeProfileObject(parsedObj as Record<string, unknown>);
    if (!res.ok) return res;
    return { ok: true, profile: res.profile, source: 'json' };
  }

  // 3) Bare URL (strictly http:// or https://)
  const url = normalizeBaseUrl(trimmed);
  if (!url) {
    return {
      ok: false,
      error: '地址格式无效，仅支持 mmdvault://connect、JSON 或 http(s):// 地址',
    };
  }
  return {
    ok: true,
    profile: { url },
    source: 'url',
  };
}
