import type { CategoryRecord, ReferenceSetDto, UpdateReferenceRequest } from '../types/models';
import { referenceTypeMeta, type ReferenceTypeLabelMap } from './format';

export function parseTagInput(raw: string) {
  return [
    ...new Set(
      raw
        .split(/[,，、\n]+/)
        .map((s) => s.trim())
        .filter(Boolean),
    ),
  ];
}

const names = new Intl.Collator('zh-CN', { numeric: true });
export type ReferenceSort = 'recent' | 'name' | 'images';
export type ReferenceFilter = {
  character: string | null;
  skin: string | null;
  category: string | null;
  tags: string[];
  type: string;
  query: string;
  untagged: boolean;
};

// null means unrestricted. An empty string selects sets without an assignment.
export const allRefs: ReferenceFilter = {
  character: null,
  skin: null,
  category: null,
  tags: [],
  type: '',
  query: '',
  untagged: false,
};

export function indexReferences(refs: ReferenceSetDto[], categories: CategoryRecord[]) {
  const byId = new Map(categories.map((c) => [c.id, c]));
  const byCharacter = new Map<string, ReferenceSetDto[]>();
  const tags = new Map<string, number>();
  const groups = new Map<string, Set<string>>();
  const ungrouped = new Set<string>();
  let untagged = 0;

  // Use parent IDs, never ambiguous path strings. Also tolerate stale links in old libraries.
  const paths = new Map(
    categories.map((cat) => {
      const path: CategoryRecord[] = [];
      const seen = new Set<string>();
      let c: CategoryRecord | undefined = cat;
      while (c && !seen.has(c.id)) {
        path.unshift(c);
        seen.add(c.id);
        c = c.parentId ? byId.get(c.parentId) : undefined;
      }
      groups.set(cat.id, new Set());
      return [cat.id, path];
    }),
  );
  const tree = [...paths.values()]
    .sort((a, b) => {
      for (let i = 0; i < Math.min(a.length, b.length); i++) {
        if (a[i].id !== b[i].id)
          return (
            a[i].sortOrder - b[i].sortOrder ||
            names.compare(a[i].name, b[i].name) ||
            a[i].id.localeCompare(b[i].id)
          );
      }
      return a.length - b.length;
    })
    .map((path) => ({
      ...path[path.length - 1],
      label: path.map((c) => c.name).join(' / '),
      parents: path.slice(0, -1).map((c) => c.id),
    }));
  const parentIds = new Set(tree.map((c) => c.parentId));
  const labels = new Map(tree.map((c) => [c.id, c.label]));
  for (const ref of refs) {
    const key = ref.characterName.trim();
    if (!byCharacter.has(key)) byCharacter.set(key, []);
    byCharacter.get(key)!.push(ref);
    if (!ref.tags.length) untagged++;
    for (const tag of new Set(ref.tags)) tags.set(tag, (tags.get(tag) ?? 0) + 1);
    if (!ref.categoryIds.some((id) => byId.has(id))) ungrouped.add(ref.assetId);
    for (const id of ref.categoryIds) {
      for (const cat of paths.get(id) ?? []) groups.get(cat.id)!.add(ref.assetId);
    }
  }
  const characters = [...byCharacter]
    .map(([name, sets]) => {
      const skinCounts = new Map<string, number>();
      for (const s of sets) {
        const sk = (s.skinName || '').trim();
        skinCounts.set(sk, (skinCounts.get(sk) ?? 0) + 1);
      }
      const hasNamedSkin = [...skinCounts.keys()].some((k) => k.length > 0);
      const skins = hasNamedSkin
        ? [...skinCounts.entries()]
            .map(([skinName, count]) => ({ name: skinName, count }))
            .sort((a, b) => Number(!a.name) - Number(!b.name) || names.compare(a.name, b.name))
        : [];
      return {
        name,
        sets,
        skins,
        images: sets.reduce((n, r) => n + r.imageCount, 0),
        updatedAt: sets.reduce((date, r) => (r.updatedAt > date ? r.updatedAt : date), ''),
      };
    })
    .sort((a, b) => Number(!a.name) - Number(!b.name) || names.compare(a.name, b.name));
  const skinsByCharacter: Record<string, string[]> = {};
  const allSkinSet = new Set<string>();
  for (const ch of characters) {
    const namedSkins = ch.skins.map((s) => s.name).filter(Boolean);
    if (ch.name && namedSkins.length > 0) {
      skinsByCharacter[ch.name] = namedSkins;
    }
    for (const sk of namedSkins) allSkinSet.add(sk);
  }
  const allSkins = [...allSkinSet].sort((a, b) => names.compare(a, b));
  const tagList = [...tags].sort(([a, x], [b, y]) => y - x || names.compare(a, b));
  return {
    byId,
    tree,
    groups,
    labels,
    parentIds,
    characters,
    allSkins,
    skinsByCharacter,
    tagList,
    untagged,
    ungrouped,
  };
}

export type ReferenceIndex = ReturnType<typeof indexReferences>;

export function filterReferences(
  refs: ReferenceSetDto[],
  index: ReferenceIndex,
  f: ReferenceFilter,
  sort: ReferenceSort,
  typeLabels?: ReferenceTypeLabelMap | null,
) {
  const query = f.query.trim().toLowerCase();
  const group = f.category === '' ? index.ungrouped : index.groups.get(f.category ?? '');
  const typeCounts = new Map<string, number>();
  const results = refs.filter((r) => {
    if (f.character !== null && r.characterName.trim() !== f.character) return false;
    if (f.skin !== null && (r.skinName || '').trim() !== f.skin) return false;
    if (f.category !== null && !group?.has(r.assetId)) return false;
    if (f.untagged && r.tags.length) return false;
    if (!f.tags.every((tag) => r.tags.includes(tag))) return false;
    if (
      query &&
      ![
        r.title,
        r.characterName,
        r.skinName,
        r.refType,
        referenceTypeMeta(r.refType, typeLabels).label,
        r.notes,
        ...r.tags,
        ...r.images.map((i) => i.fileName),
        ...r.categoryIds.map((id) => index.labels.get(id)),
      ]
        .join(' ')
        .toLowerCase()
        .includes(query)
    )
      return false;
    const type = r.refType.toLowerCase() || 'other';
    typeCounts.set(type, (typeCounts.get(type) ?? 0) + 1);
    return !f.type || type === f.type;
  });
  results.sort((a, b) =>
    sort === 'name'
      ? names.compare(a.title, b.title)
      : (sort === 'images' ? b.imageCount - a.imageCount : 0) ||
        b.updatedAt.localeCompare(a.updatedAt),
  );
  return { results, typeCounts };
}

export function batchPatch(
  ref: ReferenceSetDto,
  edits: { character: string; skin?: string; type: string; tags: string; group: string },
): UpdateReferenceRequest {
  const patch: UpdateReferenceRequest = {};
  if (edits.character.trim() && edits.character.trim() !== ref.characterName)
    patch.characterName = edits.character.trim();
  if (edits.skin && edits.skin.trim() && edits.skin.trim() !== (ref.skinName || ''))
    patch.skinName = edits.skin.trim();
  if (edits.type && edits.type !== ref.refType) patch.refType = edits.type;
  if (edits.group && !ref.categoryIds.includes(edits.group))
    patch.categoryIds = [...ref.categoryIds, edits.group];
  const extra = parseTagInput(edits.tags).filter((t) => !ref.tags.includes(t));
  if (extra.length) patch.tags = [...ref.tags, ...extra];
  return patch;
}
