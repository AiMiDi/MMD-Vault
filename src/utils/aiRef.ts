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

function cleanInline(value: string | null | undefined): string {
  if (!value) return '';
  return value.replace(/[\r\n]+/g, ' ').trim();
}

function buildPathLabel(
  characterName?: string | null,
  skinName?: string | null,
  variantName?: string | null,
): string {
  const parts = [characterName, skinName, variantName]
    .map((p) => cleanInline(p))
    .filter((p) => p.length > 0);
  if (parts.length === 0) return '未命名资产';
  // Collapse consecutive identical segments (e.g. standalone assets repeating name)
  const deduped: string[] = [];
  for (const part of parts) {
    if (deduped[deduped.length - 1] !== part) {
      deduped.push(part);
    }
  }
  return deduped.join(' / ');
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
  const pathLabel = buildPathLabel(variant.characterName, variant.skinName, variant.name);
  const kind = cleanInline(options?.assetKind || variant.assetKind) || 'model';
  const version = cleanInline(variant.currentVersionLabel) || 'none';
  const versionId = cleanInline(variant.activeVersionId) || 'none';
  const workDir = cleanInline(variant.workDir);
  const dirSegment = workDir ? `, dir=${workDir}` : '';
  return `mmd-vault://asset/${variant.id} | ${pathLabel} [kind=${kind}, version=${version}, versionId=${versionId}${dirSegment}]`;
}

export function formatVersionRef(
  variant: Pick<
    VariantSummary,
    'id' | 'name' | 'characterName' | 'skinName' | 'assetKind' | 'workDir'
  >,
  version: VersionRefLike,
  options?: AssetRefOptions,
): string {
  const pathLabel = buildPathLabel(variant.characterName, variant.skinName, variant.name);
  const label = cleanInline(version.versionLabel) || version.id;
  const kind = cleanInline(options?.assetKind || variant.assetKind) || 'model';
  const workDir = cleanInline(variant.workDir);
  const dirSegment = workDir ? `, dir=${workDir}` : '';
  return `mmd-vault://version/${variant.id}@${label} | ${pathLabel} [variantId=${variant.id}, versionId=${version.id}, kind=${kind}${dirSegment}]`;
}

export interface ReferenceImageVersionRef {
  versionId: string;
  versionLabel: string;
}

export function formatReferenceSetRef(refSet: ReferenceSetDto): string {
  const title = cleanInline(refSet.title) || refSet.assetId;
  const character = cleanInline(refSet.characterName) || '未指定';
  const skin = cleanInline(refSet.skinName);
  const skinPart = skin ? `, skin=${skin}` : '';
  const refType = cleanInline(refSet.refType) || 'concept';
  return `mmd-vault://reference/${refSet.assetId} | ${title} [character=${character}${skinPart}, refType=${refType}, images=${refSet.imageCount}]`;
}

export function formatReferenceImageRef(
  refSet: ReferenceSetDto,
  image: ReferenceImageDto,
  version?: ReferenceImageVersionRef | null,
): string {
  const title = cleanInline(refSet.title) || refSet.assetId;
  const fileName = cleanInline(image.fileName || image.relPath) || image.fileId;
  const character = cleanInline(refSet.characterName) || '未指定';
  const skin = cleanInline(refSet.skinName);
  const skinPart = skin ? `, skin=${skin}` : '';
  const refType = cleanInline(refSet.refType) || 'concept';
  const blake3 = cleanInline(image.blake3Hash);
  const verId = cleanInline(version?.versionId);
  const verLabel = cleanInline(version?.versionLabel) || verId;
  const atVersion = verId ? `@${verLabel}` : '';
  const verSegment = verId ? `, versionId=${verId}` : '';
  return `mmd-vault://reference/${refSet.assetId}${atVersion}/${image.fileId} | ${title}/${fileName} [character=${character}${skinPart}, refType=${refType}, assetId=${refSet.assetId}${verSegment}, fileId=${image.fileId}, blake3=${blake3}]`;
}

export function formatMediaRef(
  target: MediaRefTarget,
  version?: VersionRefLike | null,
): string {
  const pathLabel = buildPathLabel(target.characterName, target.skinName, target.name);
  const kind = cleanInline(target.assetKind || target.kind) || 'motion';
  const verLabel = version ? cleanInline(version.versionLabel) : '';
  const verId = version ? cleanInline(version.id) : '';
  const atVersion = verLabel ? `@${verLabel}` : '';
  const verSegment = verId ? `, versionId=${verId}` : '';
  return `mmd-vault://media/${target.id}${atVersion} | ${pathLabel} [variantId=${target.id}${verSegment}, kind=${kind}]`;
}

export function formatPartRef(part: PartItem): string {
  const partName = cleanInline(part.displayName || part.name) || part.id;
  const sourceLabel = cleanInline(
    `${part.assetName} (${part.versionLabel}, ${part.sourceFormat.toUpperCase()}:${part.name})`,
  );
  return `mmd-vault://part/${part.id} | ${partName} [assetId=${part.assetId}, commitId=${part.commitId}, slot=${part.slot}, level=${part.level}, source=${sourceLabel}]`;
}
