import type {
  GraphCommitNode,
  PartItem,
  ReferenceImageDto,
  ReferenceSetDto,
  VariantSummary,
  VersionRecord,
} from '../types/models';

/**
 * Copy plain text to the system clipboard reliably across:
 * 1. Secure contexts (HTTPS / localhost / Tauri WebView2) via `navigator.clipboard.writeText`
 * 2. Plain HTTP LAN origins (e.g. `http://<nas-ip>:17420`), where `navigator.clipboard` is
 *    undefined or blocked, via an offscreen readonly `<textarea>` + `document.execCommand('copy')`.
 */
export async function copyTextToClipboard(text: string): Promise<boolean> {
  if (
    typeof navigator !== 'undefined' &&
    navigator.clipboard &&
    typeof navigator.clipboard.writeText === 'function'
  ) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      // Fall through to legacy execCommand fallback on blocked/non-secure contexts
    }
  }

  if (typeof document === 'undefined' || !document.body) {
    return false;
  }

  const prevFocused =
    document.activeElement instanceof HTMLElement ? document.activeElement : null;
  const textarea = document.createElement('textarea');
  textarea.value = text;
  textarea.setAttribute('readonly', '');
  textarea.setAttribute('aria-hidden', 'true');
  textarea.style.position = 'fixed';
  textarea.style.left = '-9999px';
  textarea.style.top = '0';
  textarea.style.opacity = '0';
  textarea.style.pointerEvents = 'none';

  document.body.appendChild(textarea);
  try {
    textarea.focus({ preventScroll: true });
    textarea.select();
    textarea.setSelectionRange(0, text.length);
    return typeof document.execCommand === 'function'
      ? Boolean(document.execCommand('copy'))
      : false;
  } catch {
    return false;
  } finally {
    if (textarea.parentNode) {
      textarea.parentNode.removeChild(textarea);
    }
    if (prevFocused && typeof prevFocused.focus === 'function') {
      try {
        prevFocused.focus({ preventScroll: true });
      } catch {
        // Ignore focus restoration errors
      }
    }
  }
}

const UUID_REGEX = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/**
 * Shortens standard 36-char UUIDs to their 8-char hex prefix (natively prefix-resolved by
 * `/api/v2/refs/resolve` inside the vault service without any external shortlink dependency).
 * Non-UUID IDs (e.g. custom slugs or demo IDs) are preserved verbatim.
 */
export function shortenId(id: string | null | undefined): string {
  const trimmed = cleanInline(id);
  if (!trimmed) return '';
  return UUID_REGEX.test(trimmed) ? trimmed.slice(0, 8).toLowerCase() : trimmed;
}

function cleanInline(value: string | null | undefined): string {
  if (!value) return '';
  return value.replace(/[\r\n]+/g, ' ').trim();
}

function truncateText(text: string, maxLen: number): string {
  if (text.length <= maxLen) return text;
  return `${text.slice(0, Math.max(1, maxLen - 1))}…`;
}

function buildCompactPathLabel(
  characterName?: string | null,
  skinName?: string | null,
  variantName?: string | null,
): string {
  const parts = [characterName, skinName, variantName]
    .map((p) => cleanInline(p))
    .filter((p) => p.length > 0);
  if (parts.length === 0) return '未命名资产';
  const deduped: string[] = [];
  for (const part of parts) {
    if (deduped[deduped.length - 1] !== part) {
      deduped.push(part);
    }
  }
  return deduped.join('/');
}

function buildCompactRefSummary(
  title: string,
  characterName?: string | null,
  skinName?: string | null,
): string {
  const t = cleanInline(title);
  const ch = cleanInline(characterName);
  const sk = cleanInline(skinName);
  const prefixes: string[] = [];
  if (ch && !t.includes(ch)) prefixes.push(ch);
  if (sk && !t.includes(sk)) prefixes.push(sk);
  const combined =
    prefixes.length > 0 ? `${prefixes.join('·')} ${t}`.trim() : t || prefixes.join('·') || '参考图';
  return truncateText(combined, 36);
}

export interface AssetRefOptions {
  assetKind?: string | null;
}

export type VersionRefLike = Pick<VersionRecord | GraphCommitNode, 'id' | 'versionLabel'>;

export interface MediaRefTarget {
  id: string;
  name: string;
  characterName?: string | null;
  skinName?: string | null;
  kind?: string | null;
  assetKind?: string | null;
}

export interface ParsedAiRef {
  kind: 'reference' | 'asset' | 'version' | 'media' | 'part';
  isLegacy: boolean;
  uri: string;
  primaryId: string;
  versionToken: string | null;
  fileToken: string | null;
  legacyVersionId: string | null;
  legacyFileId: string | null;
}

/**
 * Parses both new compact (`mmd-vault://r/...`, `a/...`, `v/...`, `m/...`, `p/...`) and legacy
 * (`mmd-vault://reference/...`, `asset/...`, `version/...`, `media/...`, `part/...`) references.
 */
export function parseAiRef(raw: string): ParsedAiRef | null {
  const trimmed = cleanInline(raw);
  const idx = trimmed.indexOf('mmd-vault://');
  if (idx < 0) return null;
  const after = trimmed.slice(idx + 'mmd-vault://'.length);
  const pipeIdx = after.indexOf('|');
  const uriBody = (pipeIdx >= 0 ? after.slice(0, pipeIdx) : after.split(/\s+/)[0]).trim();
  const tail = pipeIdx >= 0 ? after.slice(pipeIdx + 1) : '';
  const parts = uriBody.split('/');
  if (parts.length < 2) return null;

  const rawKind = parts[0].toLowerCase();
  const kindMap: Record<string, { kind: ParsedAiRef['kind']; legacy: boolean }> = {
    r: { kind: 'reference', legacy: false },
    reference: { kind: 'reference', legacy: true },
    a: { kind: 'asset', legacy: false },
    asset: { kind: 'asset', legacy: true },
    v: { kind: 'version', legacy: false },
    version: { kind: 'version', legacy: true },
    m: { kind: 'media', legacy: false },
    media: { kind: 'media', legacy: true },
    p: { kind: 'part', legacy: false },
    part: { kind: 'part', legacy: true },
  };
  const mapped = kindMap[rawKind];
  if (!mapped) return null;

  const second = parts[1];
  const atIdx = second.indexOf('@');
  const primaryId = (atIdx >= 0 ? second.slice(0, atIdx) : second).trim();
  const versionToken =
    atIdx >= 0 ? second.slice(atIdx + 1).trim() || null : null;
  const fileToken = parts.length >= 3 ? parts.slice(2).join('/').trim() || null : null;
  if (!primaryId) return null;

  let legacyVersionId: string | null = null;
  let legacyFileId: string | null = null;
  const openBracket = tail.lastIndexOf('[');
  const closeBracket = tail.lastIndexOf(']');
  if (openBracket >= 0 && closeBracket > openBracket) {
    const inner = tail.slice(openBracket + 1, closeBracket);
    for (const seg of inner.split(',')) {
      const eq = seg.indexOf('=');
      if (eq < 0) continue;
      const k = seg.slice(0, eq).trim();
      const v = seg.slice(eq + 1).trim();
      if (!v || v === 'none') continue;
      if (k === 'versionId' || k === 'commitId') legacyVersionId = v;
      if (k === 'fileId') legacyFileId = v;
    }
  }

  return {
    kind: mapped.kind,
    isLegacy: mapped.legacy,
    uri: `mmd-vault://${uriBody}`,
    primaryId,
    versionToken,
    fileToken,
    legacyVersionId,
    legacyFileId,
  };
}

export function formatAssetRef(
  variant: Pick<
    VariantSummary,
    | 'id'
    | 'name'
    | 'characterName'
    | 'skinName'
    | 'assetKind'
    | 'currentVersionLabel'
    | 'activeVersionId'
    | 'workDir'
  >,
  options?: AssetRefOptions,
): string {
  const shortId = shortenId(variant.id);
  const pathLabel = buildCompactPathLabel(variant.characterName, variant.skinName, variant.name);
  const kind = cleanInline(options?.assetKind || variant.assetKind) || 'model';
  const version = cleanInline(variant.currentVersionLabel);
  const metaParts: string[] = [];
  if (kind !== 'model') metaParts.push(kind);
  if (version && version !== 'none') metaParts.push(version);
  const meta = metaParts.length > 0 ? ` (${metaParts.join(', ')})` : '';
  return `mmd-vault://a/${shortId} | ${pathLabel}${meta}`;
}

export function formatVersionRef(
  variant: Pick<
    VariantSummary,
    'id' | 'name' | 'characterName' | 'skinName' | 'assetKind' | 'workDir'
  >,
  version: VersionRefLike,
  options?: AssetRefOptions,
): string {
  const shortAssetId = shortenId(variant.id);
  const shortVerId = shortenId(version.id) || cleanInline(version.versionLabel);
  const pathLabel = buildCompactPathLabel(variant.characterName, variant.skinName, variant.name);
  const label = cleanInline(version.versionLabel) || shortVerId;
  const kind = cleanInline(options?.assetKind || variant.assetKind) || 'model';
  const kindSuffix = kind !== 'model' ? ` (${kind})` : '';
  return `mmd-vault://v/${shortAssetId}@${shortVerId} | ${pathLabel}@${label}${kindSuffix}`;
}

export interface ReferenceImageVersionRef {
  versionId: string;
  versionLabel: string;
}

export function formatReferenceSetRef(refSet: ReferenceSetDto): string {
  const shortAssetId = shortenId(refSet.assetId);
  const summary = buildCompactRefSummary(
    refSet.title || refSet.assetId,
    refSet.characterName,
    refSet.skinName,
  );
  const refType = cleanInline(refSet.refType) || 'concept';
  return `mmd-vault://r/${shortAssetId} | ${summary} (${refType}, ${refSet.imageCount}图)`;
}

export function formatReferenceImageRef(
  refSet: ReferenceSetDto,
  image: ReferenceImageDto,
  version?: ReferenceImageVersionRef | null,
): string {
  const shortAssetId = shortenId(refSet.assetId);
  const shortFileId = shortenId(image.fileId);
  const fileName = truncateText(cleanInline(image.fileName || image.relPath) || shortFileId, 32);
  const summary = buildCompactRefSummary(
    refSet.title || refSet.assetId,
    refSet.characterName,
    refSet.skinName,
  );
  const verId = shortenId(version?.versionId);
  const verLabel = cleanInline(version?.versionLabel) || verId;
  const uriVer = verId ? `@${verId}` : '';
  const summaryVer = verId ? `@${verLabel}` : '';
  return `mmd-vault://r/${shortAssetId}${uriVer}/${shortFileId} | ${summary}${summaryVer}/${fileName}`;
}

export function formatMediaRef(
  target: MediaRefTarget,
  version?: VersionRefLike | null,
): string {
  const shortId = shortenId(target.id);
  const pathLabel = buildCompactPathLabel(target.characterName, target.skinName, target.name);
  const kind = cleanInline(target.assetKind || target.kind) || 'motion';
  const shortVerId = version ? shortenId(version.id) : '';
  const verLabel = version ? cleanInline(version.versionLabel) || shortVerId : '';
  const uriVer = shortVerId ? `@${shortVerId}` : '';
  const labelVer = verLabel ? `@${verLabel}` : '';
  return `mmd-vault://m/${shortId}${uriVer} | ${pathLabel}${labelVer} (${kind})`;
}

export function formatPartRef(part: PartItem): string {
  const shortPartId = shortenId(part.id);
  const partName = truncateText(cleanInline(part.displayName || part.name) || shortPartId, 28);
  const assetName = truncateText(cleanInline(part.assetName), 20);
  const ver = cleanInline(part.versionLabel);
  const source = assetName ? `${assetName}${ver ? `@${ver}` : ''}` : ver;
  const metaParts = [`${part.slot}·${part.level}`];
  if (source) metaParts.push(source);
  return `mmd-vault://p/${shortPartId} | ${partName} (${metaParts.join(', ')})`;
}
