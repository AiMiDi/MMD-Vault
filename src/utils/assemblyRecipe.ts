import type {
  ArmatureMergePolicy,
  AssemblyRecipeMode,
  AssemblyRecipeV1,
  PmxDisplayFramePolicy,
  PmxTexturePolicy,
  SlotAssemblyOverride,
} from '../types/models';

export interface AssemblyRecipeDraft {
  enabled: boolean;
  mode: AssemblyRecipeMode;
  baseSlot: string;
  strictExactRestore: boolean;
  armatureMergePolicy: ArmatureMergePolicy;
  preservePhysicsHelpers: boolean;
  pruneUnusedBones: boolean;
  /** `null` = follow backend auto-default (true when pruning bones or hiding base objects). */
  pruneOrphanPhysicsHelpers: boolean | null;
  hideBaseObjectsText: string;
  materialDrawOrderText: string;
  preserveModelInfoFromBase: boolean;
  modelNameJp: string;
  modelCommentJp: string;
  texturePolicy: PmxTexturePolicy;
  displayFramePolicy: PmxDisplayFramePolicy;
  extraAssetPathsText: string;
  includeDocFiles: boolean;
  slots: Record<string, SlotAssemblyOverride>;
  /** Original recipe snapshot so CLI/MCP-only fields survive round-trips. */
  baseRecipe?: AssemblyRecipeV1 | null;
}

export interface SlotOverrideInput {
  slot: string;
  hideBaseObjects: string[];
  stripBaseMaterials: string[];
  overlayPaths?: string[];
}

export function parseListText(text: string): string[] {
  return Array.from(
    new Set(
      text
        .split(/[,，\n]+/)
        .map((s) => s.trim())
        .filter(Boolean),
    ),
  );
}

function cloneJsonValue<T>(val: T): T {
  if (typeof structuredClone === 'function') {
    return structuredClone(val);
  }
  return JSON.parse(JSON.stringify(val)) as T;
}

export function mergeSlotOverrides(
  items: SlotOverrideInput[],
): Record<string, SlotAssemblyOverride> {
  const merged = new Map<
    string,
    { hide: Set<string>; strip: Set<string>; overlay: Set<string> }
  >();
  for (const item of items) {
    const key = item.slot.trim().toLowerCase();
    if (!key) continue;
    let bucket = merged.get(key);
    if (!bucket) {
      bucket = { hide: new Set(), strip: new Set(), overlay: new Set() };
      merged.set(key, bucket);
    }
    for (const h of item.hideBaseObjects) {
      const t = h.trim();
      if (t) bucket.hide.add(t);
    }
    for (const st of item.stripBaseMaterials) {
      const t = st.trim();
      if (t) bucket.strip.add(t);
    }
    for (const ov of item.overlayPaths ?? []) {
      const t = ov.trim();
      if (t) bucket.overlay.add(t);
    }
  }

  const out: Record<string, SlotAssemblyOverride> = {};
  for (const [key, bucket] of merged.entries()) {
    out[key] = {
      hideBaseObjects: Array.from(bucket.hide),
      stripBaseMaterials: Array.from(bucket.strip),
      boneRemapMap: {},
      overlayPaths: Array.from(bucket.overlay),
      extraOptions: {},
    };
  }
  return out;
}

export function createDefaultRecipeDraft(baseSlot = 'body'): AssemblyRecipeDraft {
  return {
    enabled: false,
    mode: 'free_compose',
    baseSlot,
    strictExactRestore: false,
    armatureMergePolicy: 'merge_incremental_bones',
    preservePhysicsHelpers: false,
    pruneUnusedBones: false,
    pruneOrphanPhysicsHelpers: null,
    hideBaseObjectsText: '',
    materialDrawOrderText: '',
    preserveModelInfoFromBase: true,
    modelNameJp: '',
    modelCommentJp: '',
    texturePolicy: 'rewrite_on_collision',
    displayFramePolicy: 'merge_by_name',
    extraAssetPathsText: '',
    includeDocFiles: true,
    slots: {},
    baseRecipe: null,
  };
}

export function recipeToDraft(
  recipe?: AssemblyRecipeV1 | null,
  fallbackBaseSlot = 'body',
): AssemblyRecipeDraft {
  if (!recipe) {
    return createDefaultRecipeDraft(fallbackBaseSlot);
  }
  const cloned = cloneJsonValue(recipe);
  const modelInfo = cloned.pmx?.modelInfo;
  return {
    enabled: true,
    mode: cloned.mode ?? 'free_compose',
    baseSlot: cloned.baseSlot || fallbackBaseSlot,
    strictExactRestore: Boolean(cloned.strictExactRestore),
    armatureMergePolicy: cloned.blender?.armatureMergePolicy ?? 'merge_incremental_bones',
    preservePhysicsHelpers: Boolean(cloned.blender?.preservePhysicsHelpers),
    pruneUnusedBones: Boolean(cloned.blender?.pruneUnusedBones),
    pruneOrphanPhysicsHelpers:
      cloned.blender?.pruneOrphanPhysicsHelpers != null
        ? Boolean(cloned.blender.pruneOrphanPhysicsHelpers)
        : null,
    hideBaseObjectsText: (cloned.blender?.hideBaseObjects ?? []).join('\n'),
    materialDrawOrderText: (cloned.pmx?.materialDrawOrder ?? []).join('\n'),
    preserveModelInfoFromBase: modelInfo ? modelInfo.preserveFromBase !== false : true,
    modelNameJp: modelInfo?.nameJp ?? '',
    modelCommentJp: modelInfo?.commentJp ?? '',
    texturePolicy: cloned.pmx?.texturePolicy ?? 'rewrite_on_collision',
    displayFramePolicy: cloned.pmx?.displayFramePolicy ?? 'merge_by_name',
    extraAssetPathsText: (cloned.pmx?.extraAssetPaths ?? []).join('\n'),
    includeDocFiles: cloned.pmx?.includeDocFiles !== false,
    slots: cloned.slots ? cloneJsonValue(cloned.slots) : {},
    baseRecipe: cloned,
  };
}

export function draftToRecipe(
  draft: AssemblyRecipeDraft,
  slotOverrides?: Record<string, SlotAssemblyOverride>,
  replaceSlotOverrideKeys?: string[],
): AssemblyRecipeV1 {
  const base = draft.baseRecipe ? cloneJsonValue(draft.baseRecipe) : null;
  const hideBaseObjects = parseListText(draft.hideBaseObjectsText);
  const materialDrawOrder = parseListText(draft.materialDrawOrderText);
  const extraAssetPaths = parseListText(draft.extraAssetPathsText);

  const mergedSlots: Record<string, SlotAssemblyOverride> = base?.slots
    ? cloneJsonValue(base.slots)
    : draft.slots
      ? cloneJsonValue(draft.slots)
      : {};

  const keysToReplace = new Set<string>(
    (replaceSlotOverrideKeys ?? []).map((k) => k.trim().toLowerCase()).filter(Boolean),
  );
  if (slotOverrides) {
    for (const key of Object.keys(slotOverrides)) {
      keysToReplace.add(key.trim().toLowerCase());
    }
  }

  for (const key of keysToReplace) {
    const incoming = slotOverrides?.[key];
    const existing = mergedSlots[key];
    const nextHide = incoming ? Array.from(new Set(incoming.hideBaseObjects)) : [];
    const nextStrip = incoming ? Array.from(new Set(incoming.stripBaseMaterials)) : [];
    const hasAdvancedExisting = Boolean(
      existing &&
        (existing.armatureMergePolicy != null ||
          Object.keys(existing.boneRemapMap ?? {}).length > 0 ||
          Object.keys(existing.extraOptions ?? {}).length > 0 ||
          existing.allowTextureRewrite != null ||
          (existing.overlayPaths ?? []).length > 0),
    );
    const hasIncomingOverlay = Boolean(incoming && incoming.overlayPaths.length > 0);

    if (nextHide.length === 0 && nextStrip.length === 0 && !hasAdvancedExisting && !hasIncomingOverlay) {
      delete mergedSlots[key];
    } else if (existing) {
      mergedSlots[key] = {
        ...existing,
        hideBaseObjects: nextHide,
        stripBaseMaterials: nextStrip,
        overlayPaths: hasIncomingOverlay ? incoming!.overlayPaths : (existing.overlayPaths ?? []),
      };
    } else if (incoming) {
      mergedSlots[key] = {
        ...incoming,
        hideBaseObjects: nextHide,
        stripBaseMaterials: nextStrip,
      };
    }
  }

  const nextModelInfo = {
    ...(base?.pmx?.modelInfo ?? {}),
    preserveFromBase: draft.preserveModelInfoFromBase,
  };
  const trimmedNameJp = draft.modelNameJp.trim();
  if (trimmedNameJp) {
    nextModelInfo.nameJp = trimmedNameJp;
  } else {
    delete nextModelInfo.nameJp;
  }
  const trimmedCommentJp = draft.modelCommentJp.trim();
  if (trimmedCommentJp) {
    nextModelInfo.commentJp = trimmedCommentJp;
  } else {
    delete nextModelInfo.commentJp;
  }

  const nextBlender: NonNullable<AssemblyRecipeV1['blender']> = {
    ...(base?.blender ?? {}),
    armatureMergePolicy: draft.armatureMergePolicy,
    hideBaseObjects,
    boneRemapMap: base?.blender?.boneRemapMap ? { ...base.blender.boneRemapMap } : {},
    preservePhysicsHelpers: draft.preservePhysicsHelpers,
    pruneUnusedBones: draft.pruneUnusedBones,
    verify: base?.blender?.verify
      ? {
          ...base.blender.verify,
          poseTestBones: [...(base.blender.verify.poseTestBones ?? [])],
        }
      : {
          checkDrivers: true,
          checkShapeKeys: true,
          poseTestBones: [],
        },
  };
  if (draft.pruneOrphanPhysicsHelpers !== null) {
    nextBlender.pruneOrphanPhysicsHelpers = draft.pruneOrphanPhysicsHelpers;
  } else {
    delete nextBlender.pruneOrphanPhysicsHelpers;
  }

  const result: AssemblyRecipeV1 = {
    ...(base ?? {}),
    schemaVersion: base?.schemaVersion ?? 1,
    mode: draft.mode,
    baseSlot: draft.baseSlot.trim() || 'body',
    strictExactRestore: draft.strictExactRestore,
    blender: nextBlender,
    pmx: {
      ...(base?.pmx ?? {}),
      materialDrawOrder,
      modelInfo: nextModelInfo,
      texturePolicy: draft.texturePolicy,
      displayFramePolicy: draft.displayFramePolicy,
      extraAssetPaths,
      includeDocFiles: draft.includeDocFiles,
    },
    slots: mergedSlots,
  };

  if (base?.hooks !== undefined) {
    result.hooks = base.hooks ? { ...base.hooks } : base.hooks;
  }

  return result;
}

export function isRecipeDraftCustomized(draft: AssemblyRecipeDraft): boolean {
  if (draft.enabled) return true;
  if (draft.baseRecipe) return true;
  if (draft.mode !== 'free_compose') return true;
  if (draft.strictExactRestore) return true;
  if (draft.armatureMergePolicy !== 'merge_incremental_bones') return true;
  if (draft.preservePhysicsHelpers) return true;
  if (draft.pruneUnusedBones) return true;
  if (draft.pruneOrphanPhysicsHelpers !== null) return true;
  if (draft.hideBaseObjectsText.trim().length > 0) return true;
  if (draft.materialDrawOrderText.trim().length > 0) return true;
  if (!draft.preserveModelInfoFromBase) return true;
  if (draft.modelNameJp.trim().length > 0 || draft.modelCommentJp.trim().length > 0) return true;
  if (draft.texturePolicy !== 'rewrite_on_collision') return true;
  if (draft.displayFramePolicy !== 'merge_by_name') return true;
  if (draft.extraAssetPathsText.trim().length > 0) return true;
  if (!draft.includeDocFiles) return true;
  return false;
}
