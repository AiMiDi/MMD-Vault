import type {
  AssemblySlotInput,
  BranchCompositionSlotInput,
  UpsertBranchCompositionInput,
} from '../types/models';

export function buildOutfitDerivedBranchInput(
  targetAssetId: string,
  branchName: string,
  slotsToBind: AssemblySlotInput[],
): UpsertBranchCompositionInput {
  const bodySlot = slotsToBind.find((s) => s.slot === 'body');
  const partSlots = slotsToBind.filter((s) => s.slot !== 'body');

  const slots: BranchCompositionSlotInput[] = partSlots.map((s, idx) => {
    const isL1 = s.level === 'L1' || (!s.partAssetId && Boolean(s.occurrenceId));
    if (isL1) {
      const occId = s.occurrenceId?.trim() || null;
      if (!occId) {
        throw new Error(
          `槽位「${s.assetName || s.slot}」为 L1 部件但缺少 occurrenceId，请从部件衣柜重新加入或先提取为 L2 独立部件后再创建派生分支`,
        );
      }
      return {
        slot: s.slot,
        ordinal: idx,
        sourceKind: 'part_occurrence',
        targetAssetId: s.assetId,
        targetBranchName: 'main',
        pinnedCommitId: s.commitId,
        trackingMode: 'follow_branch',
        partOccurrenceId: occId,
        overlayPaths: [],
        stripBaseMaterials: [],
        allowTextureRewrite: true,
        enabled: true,
        notes: '',
      };
    }

    return {
      slot: s.slot,
      ordinal: idx,
      sourceKind: 'part_asset',
      targetAssetId: s.partAssetId || s.assetId,
      targetBranchName: 'main',
      pinnedCommitId: s.commitId,
      trackingMode: 'follow_branch',
      partOccurrenceId: null,
      overlayPaths: [],
      stripBaseMaterials: [],
      allowTextureRewrite: true,
      enabled: true,
      notes: '',
    };
  });

  const baseAssetId =
    bodySlot?.assetId && bodySlot.assetId !== targetAssetId
      ? bodySlot.assetId
      : undefined;

  return {
    branchName,
    ...(baseAssetId ? { baseAssetId } : {}),
    baseBranchName: 'main',
    composeMode: 'auto',
    autoSync: true,
    preserveLocalOverlays: true,
    createBranchFromBase: true,
    autoExtractL1: true,
    runInitialSync: true,
    slots,
  };
}
