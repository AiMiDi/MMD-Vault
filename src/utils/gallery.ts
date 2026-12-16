import type { CharacterNode, VariantSummary } from '../types/models';

export type CoverChoice = 0 | 1 | 'missing';
export type CoverChoices = Record<string, CoverChoice>;
export const coverKey = 'model-vault.cover-choices.v1';

export function loadCoverChoices(): CoverChoices {
  try {
    const entries = Object.entries(JSON.parse(localStorage.getItem(coverKey) ?? '{}'));
    return Object.fromEntries(
      entries.filter(([, x]) => x === 0 || x === 1 || x === 'missing'),
    ) as CoverChoices;
  } catch {
    return {};
  }
}

export function coverPaths(v: VariantSummary, choice?: CoverChoice) {
  if (choice === 'missing') return [];
  const paths = v.previewImages?.length
    ? v.previewImages
    : [v.thumbnailPath, v.secondaryThumbnailPath];
  const ordered = [...new Set(paths.filter((p): p is string => !!p))].slice(0, 2);
  return choice === 1 ? ordered.reverse() : ordered;
}

// Prefer intentional covers. A normal map discovered during import is not a portrait.
function rank(v: VariantSummary, choices?: CoverChoices) {
  const [path, second] = coverPaths(v, choices?.[v.id]);
  if (!path) return 0;
  if (choices?.[v.id] != null) return 10;
  if (/(?:_n|_normal|_sph|_roughness|_mask)\.\w+$/i.test(path)) return 1;
  if (/素体|底模/.test(v.skinName + v.characterName)) return 2;
  if (/[/\\](封面|cover|preview)\.\w+$/i.test(path)) return 8;
  if (second?.startsWith('/api/blobs/')) return 8;
  if (v.versionCount > 1) return 6;
  if (/[(（]by /i.test(v.name)) return 5;
  if (v.fileCounts.pmx || v.fileCounts.blend) return 4;
  return 3;
}

const collate = new Intl.Collator('zh-CN', { numeric: true });
export function compareCovers(a: VariantSummary, b: VariantSummary, choices?: CoverChoices) {
  return (
    rank(b, choices) - rank(a, choices) ||
    b.versionCount - a.versionCount ||
    Number(/^[_\d]/.test(a.name)) - Number(/^[_\d]/.test(b.name)) ||
    collate.compare(a.name, b.name)
  );
}

// Merge spelling variants for navigation only. Preserve the original ids for edits and downloads.
export function groupCharacters(nodes: CharacterNode[]) {
  const grouped = new Map<string, CharacterNode>();
  for (const node of nodes) {
    const key = node.name.trim().toLowerCase();
    const existing = grouped.get(key);
    if (existing) existing.skins.push(...node.skins);
    else grouped.set(key, { ...node, skins: [...node.skins] });
  }
  return [...grouped.values()];
}
