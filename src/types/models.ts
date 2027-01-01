export type FileRole =
  | 'blend'
  | 'pmx'
  | 'texture'
  | 'md'
  | 'vmd'
  | 'thumbnail'
  | 'other';

export type VersionSourceType = 'snapshot' | 'savepoints' | 'import';

export type ExternalApp = 'blender' | 'pmxeditor' | 'md' | 'explorer';

export interface PmxQuickStats {
  vertexCount: number;
  materialCount: number;
  boneCount: number;
  morphCount: number;
  rigidBodyCount: number;
  jointCount: number;
  textureCount: number;
}

export interface FileCounts {
  blend: number;
  pmx: number;
  texture: number;
  md: number;
  vmd: number;
  thumbnail: number;
  other: number;
}

export interface VaultStats {
  totalCharacters: number;
  totalVariants: number;
  totalVersions: number;
  totalBlobs: number;
  totalLogicalBytes: number;
  totalStoredBytes: number;
  savedBytes: number;
  dedupRatio: number;
}

export type AssetAvailability = 'archived' | 'scanned_only' | 'source_offline';

export type CommitSyncState = 'complete' | 'placeholder' | 'uploading' | 'remote_stub';

export interface VariantSummary {
  id: string;
  assetId?: string;
  skinId: string;
  characterId: string;
  characterName: string;
  skinName: string;
  name: string;
  workDir: string;
  activeVersionId: string | null;
  currentVersionLabel: string | null;
  isRelease: boolean;
  versionCount: number;
  savePointsCount: number;
  hasSavePoints: boolean;
  thumbnailPath: string | null;
  secondaryThumbnailPath?: string | null;
  previewImages?: string[];
  tags: string[];
  pmxStats: PmxQuickStats | null;
  fileCounts: FileCounts;
  latestMessage: string | null;
  availability?: AssetAvailability;
  sourceExists?: boolean;
  assetKind?: string;
  categoryIds?: string[];
  createdAt: string;
  updatedAt: string;
}

export interface SkinNode {
  id: string;
  characterId: string;
  name: string;
  description: string | null;
  sortOrder: number;
  variants: VariantSummary[];
}

export interface CharacterNode {
  id: string;
  name: string;
  sortOrder: number;
  notes: string | null;
  coverPath: string | null;
  createdAt: string;
  updatedAt: string;
  skins: SkinNode[];
}

export interface LibraryTreeResponse {
  characters: CharacterNode[];
  stats: VaultStats;
}

export interface VersionRecord {
  id: string;
  variantId: string;
  parentVersionId: string | null;
  branchName: string;
  versionLabel: string;
  message: string;
  isRelease: boolean;
  sourceType: VersionSourceType;
  sourceRef: string | null;
  thumbnailPath: string | null;
  totalRawSize: number;
  totalStoredSize: number;
  fileCount: number;
  pmxStats: PmxQuickStats | null;
  syncState?: CommitSyncState;
  originNodeId?: string;
  originNodeName?: string;
  uploadedFiles?: number;
  totalFiles?: number;
  uploadedBytes?: number;
  totalBytes?: number;
  syncUpdatedAt?: string;
  createdAt: string;
}

export interface VersionFile {
  id: string;
  versionId: string | null;
  relPath: string;
  absSourcePath: string | null;
  role: FileRole;
  blake3Hash: string | null;
  rawSize: number;
  storedSize: number;
  mtime: string | null;
}

export interface SavePointEntry {
  id: string;
  blendPath: string;
  snapshotPath: string;
  versionLabel: string;
  message: string;
  timestamp: string;
  thumbnailPath: string | null;
  sizeBytes: number;
}

export interface VariantDetailResponse {
  variant: VariantSummary;
  versions: VersionRecord[];
  currentFiles: VersionFile[];
  workingFiles: VersionFile[];
  savePoints: SavePointEntry[];
}

export interface DiffMetric {
  before: number;
  after: number;
  delta: number;
}

export interface RigidBodyParamChange {
  field: string;
  before: string;
  after: string;
}

export interface RigidBodyParamDiff {
  name: string;
  changes: Array<string | RigidBodyParamChange>;
}

export interface PmxDiffReport {
  fromName: string;
  toName: string;
  vertices: DiffMetric;
  faces?: DiffMetric;
  materials: DiffMetric;
  bones: DiffMetric;
  morphs: DiffMetric;
  rigidBodies: DiffMetric;
  joints: DiffMetric;
  textures?: DiffMetric;
  modifiedWeightVertices: number;
  addedTextures: string[];
  removedTextures: string[];
  modifiedTextures: string[];
  addedMaterials?: string[];
  removedMaterials?: string[];
  addedBones: string[];
  removedBones: string[];
  addedMorphs?: string[];
  removedMorphs?: string[];
  addedRigidBodies: string[];
  removedRigidBodies: string[];
  modifiedRigidBodyParams: RigidBodyParamDiff[];
  addedJoints?: string[];
  removedJoints?: string[];
}

export interface FileDiffEntry {
  relPath: string;
  role: FileRole;
  status: 'added' | 'removed' | 'modified' | 'unchanged';
  beforeSize: number | null;
  afterSize: number | null;
  beforeHash: string | null;
  afterHash: string | null;
}

export interface VersionCompareResponse {
  fromVersion: VersionRecord;
  toVersion: VersionRecord;
  pmxDiff: PmxDiffReport | null;
  fileDiffs: FileDiffEntry[];
  summary: {
    added: number;
    removed: number;
    modified: number;
    unchanged: number;
  };
}

export interface TextureItem {
  relPath: string;
  absSourcePath: string | null;
  blake3Hash: string | null;
  rawSize: number;
  width: number | null;
  height: number | null;
  format: string | null;
}

export interface AppSettings {
  workspaceRoot: string;
  vaultRoot: string;
  blenderPath: string;
  pmxEditorPath: string;
  mdPath: string;
  pythonPath: string;
  autoSafetyBackup: boolean;
  autoGenerateThumbnails: boolean;
  remoteVaultUrl?: string;
  remoteApiToken?: string;
  autoPushToNas?: boolean;
  extra?: Record<string, string>;
}

export interface NasTestResponse {
  ok: boolean;
  latencyMs: number;
  remoteStats?: VaultStats | null;
  error?: string | null;
}

export interface NasPushRequest {
  versionId: string;
  remoteUrl?: string;
  apiToken?: string;
}

export interface NasPushResponse {
  versionId: string;
  totalFiles: number;
  uploadedBlobs: number;
  skippedBlobs: number;
  uploadedBytes: number;
  savedBytes: number;
}

export interface NasPushStartResponse {
  jobId: string;
}

export interface NasPushTelemetry {
  jobId: string;
  versionLabel: string;
  status: JobStatusRecord['status'];
  progressPct: number; // 0..100
  stage: string;
  phase?: string;
  message: string;
  uploadedItems: number;
  totalItems: number;
  skippedItems: number;
  uploadedBytes: number;
  totalUploadBytes: number;
  savedBytes: number;
  speedBytesPerSec: number;
  currentItem?: string | null;
  errorDetail?: string | null;
}

export interface UploadThumbnailResponse {
  variantId: string;
  slot: number;
  thumbnailPath: string;
  previewImages: string[];
  sizeBytes: number;
}

export interface NasPullRequest {
  remoteVersionId: string;
  remoteUrl?: string;
  apiToken?: string;
  targetDir?: string | null;
  createSafetyBackup: boolean;
}

export interface NasPullResponse {
  versionId: string;
  downloadedBlobs: number;
  skippedBlobs: number;
  restoredFiles: number;
}

export interface HealthInfo {
  ok: boolean;
  version: string;
  vaultRoot: string;
  workspaceRoot: string;
  platform?: string;
  arch?: string;
  mode?: string;
  canLaunchDesktop: boolean;
  authRequired?: boolean;
}

// =============================================================================
// M1 + M2: /api/v2 Stable Assets, Explicit Refs, Multi-Parent DAG & Downloads
// =============================================================================

export interface CapabilitiesV2 {
  apiVersion: number;
  storageLayouts: string[];
  supportsBranchGraph: boolean;
  supportsMerge: boolean;
  supportsRangeDownload: boolean;
  supportsZip64: boolean;
  workspaceWrite?: boolean;
  chunkedRead?: boolean;
  chunkedWrite?: boolean;
  mmdAnalysis?: string;
  supportsPartsIndex?: boolean;
  supportsMediaStudio?: boolean;
  supports3dPreview?: boolean;
  clientPreviewOnly?: boolean;
  supportsOutfitAssembly?: boolean;
  supportsBlendAssembly?: boolean;
  supportsReferences?: boolean;
  supportsHistoryPrune?: boolean;
  supportsCommitVerify?: boolean;
  supportsBranchCompose?: boolean;
  supportsExportShadow?: boolean;
  supportsGlbPreviewSidecar?: boolean;
  supportsCustomPartSlots?: boolean;
  supportsAssemblyRecipes?: boolean;
  supportsExactPmxRestore?: boolean;
  supportsCompositionSync?: boolean;
  supportsSkillHub?: boolean;
  supportsRemoteMcp?: boolean;
  supportsPlaceholderCommits?: boolean;
  supportsEdgeMirror?: boolean;
  supportsClientReleases?: boolean;
  supportsNetSpeedtest?: boolean;
  canLaunchDesktopApps?: boolean;
  mode?: string;
  platform?: string;
  arch?: string;
}

export interface AssetRecord {
  id: string;
  kind: string;
  name: string;
  legacyVariantId: string | null;
  origin: string;
  status: string;
  workspaceId: string | null;
  workDir?: string | null;
  availability?: AssetAvailability;
  thumbnailPath?: string | null;
  secondaryThumbnailPath?: string | null;
  previewImages?: string[];
  categoryIds?: string[];
  createdAt: string;
  updatedAt: string;
}

export type RefKind = 'branch' | 'tag';

export interface AssetRef {
  id?: string;
  assetId: string;
  kind: RefKind;
  name: string;
  targetVersionId: string;
  generation: number;
  isProtected: boolean;
  createdAt: string;
  updatedAt: string;
}

export interface GraphCommitNode {
  id: string;
  variantId?: string;
  assetId?: string;
  parents: string[];
  branchName: string;
  versionLabel: string;
  message: string;
  isRelease: boolean;
  sourceType: VersionSourceType;
  sourceRef: string | null;
  thumbnailPath: string | null;
  totalRawSize: number;
  totalStoredSize: number;
  fileCount: number;
  pmxStats: PmxQuickStats | null;
  availability: AssetAvailability;
  branches: string[];
  tags: string[];
  syncState?: CommitSyncState;
  originNodeId?: string;
  originNodeName?: string;
  uploadedFiles?: number;
  totalFiles?: number;
  uploadedBytes?: number;
  totalBytes?: number;
  syncUpdatedAt?: string;
  createdAt: string;
}

export interface AssetGraphResponse {
  asset: AssetRecord;
  refs: AssetRef[];
  commits: GraphCommitNode[];
  branchCompositions?: BranchCompositionSummary[];
  dependentBranches?: DependentBranchSummary[];
}

export interface CreateRefRequest {
  kind: RefKind;
  name: string;
  fromCommitId: string;
  isProtected?: boolean;
}

export interface CreateCommitV2Request {
  branchName: string;
  expectedHeadId?: string | null;
  idempotencyKey?: string;
  message: string;
  versionLabel?: string;
  isRelease?: boolean;
  includePaths?: string[];
  sourceDir?: string;
  autoPropagateDependents?: boolean;
  autoIndexParts?: boolean;
  markShadowSynced?: boolean;
  syncedSourceCommitId?: string | null;
  generateGlbPreview?: boolean;
}

export interface CreateCommitV2Result extends VersionRecord {
  propagationSummary?: PropagateSyncResponse | null;
}

export type MergeResolutionChoice = 'ours' | 'theirs';

export interface MergeAutoFile {
  relPath: string;
  role: FileRole;
  source: MergeResolutionChoice;
  blake3Hash?: string | null;
}

export interface MergeConflictItem {
  relPath: string;
  role: FileRole;
  baseHash?: string | null;
  oursHash?: string | null;
  theirsHash?: string | null;
  reason?: string;
}

export interface MergePreviewResponse {
  assetId: string;
  baseCommitId: string | null;
  sourceCommitId: string;
  sourceLabel?: string;
  targetBranch: string;
  targetHeadId: string;
  targetLabel?: string;
  canAutoMerge: boolean;
  autoMergedFiles: MergeAutoFile[];
  conflicts: MergeConflictItem[];
  warnings: string[];
}

export interface MergeCommitRequest {
  assetId: string;
  sourceRefOrCommit: string;
  targetBranch: string;
  expectedTargetHeadId?: string | null;
  resolutions?: Record<string, MergeResolutionChoice>;
  message?: string;
}

export interface MergeCommitResponse {
  versionId: string;
  versionLabel: string;
  parents: string[];
  targetBranch: string;
  conflictCount: number;
}

export interface CommitManifestFile {
  fileId: string;
  relPath: string;
  role: FileRole;
  blake3Hash: string;
  rawSize: number;
  isPrimary: boolean;
  availableInVault: boolean;
}

export interface CommitManifestResponse {
  schemaVersion: number;
  commitId: string;
  assetId?: string;
  files: CommitManifestFile[];
}

export type DownloadScope =
  | 'single'
  | 'with_dependencies'
  | 'full_project'
  | 'compare_ab'
  | 'release_package';

export interface DownloadPlanItemInput {
  assetId: string;
  commitId: string;
  fileIds?: string[];
}

export interface DownloadPlanRequest {
  items: DownloadPlanItemInput[];
  scope: DownloadScope;
  compareWithCommitId?: string;
  format: 'raw' | 'zip';
  includeManifest?: boolean;
}

export interface DownloadPlanEntry {
  relPath: string;
  archivePath: string;
  role: FileRole;
  rawSize: number;
  blake3Hash?: string | null;
  fileId?: string | null;
  commitId?: string | null;
}

export interface DownloadPlanResponse {
  planId: string;
  expiresAt: string;
  scope: DownloadScope;
  format: 'raw' | 'zip';
  totalFiles: number;
  totalBytes: number;
  missingDependencies: string[];
  collisions: string[];
  warnings: string[];
  entries: DownloadPlanEntry[];
}

export interface ExecuteDownloadResponse {
  downloadId: string;
  status: string;
  fileName: string;
  totalBytes: number;
  blake3Hash?: string | null;
  downloadUrl: string;
}

export interface RestorePlanRequest {
  assetId?: string;
  commitId: string;
  targetDir?: string | null;
  inPlace?: boolean;
  createSafetyBackup?: boolean;
}

export interface RestorePlanEntry {
  relPath: string;
  action: 'create' | 'overwrite' | 'unchanged';
  rawSize: number;
}

export interface RestorePlanResponse {
  planId: string;
  commitId: string;
  versionLabel?: string;
  targetDir: string;
  isNewDir: boolean;
  isInPlace: boolean;
  requiresSafetyBackup: boolean;
  filesToWrite: number;
  filesToOverwrite: number;
  untrackedPreserved: number;
  totalBytes: number;
  warnings: string[];
  entries: RestorePlanEntry[];
}

export interface ExecuteRestoreV2Request {
  planId?: string;
  commitId: string;
  targetDir?: string | null;
  mode?: 'new_dir' | 'in_place';
  inPlace?: boolean;
  createSafetyBackup: boolean;
}

// =============================================================================
// M2W: Personal P4-Style Workspace, Partial Commit, Shelves, Outbox & Release
// =============================================================================

export type WorkspaceVisibleStatus =
  | 'nas_only'
  | 'local_only'
  | 'synced'
  | 'modified'
  | 'nas_ahead'
  | 'conflict'
  | 'offline';

export type WorkspaceFileStatusKind =
  | 'synced'
  | 'added'
  | 'modified'
  | 'missing_confirm'
  | 'renamed'
  | 'untracked'
  | 'mtime_only'
  | 'not_fetched'
  | 'released';

export interface WorkspaceSummary {
  id: string;
  name: string;
  localRoot: string;
  vaultId?: string | null;
  copyCount?: number;
  createdAt: string;
  updatedAt: string;
}

export interface WorkspaceFileEntry {
  relPath: string;
  role: FileRole;
  status: WorkspaceFileStatusKind;
  materializedState?: 'materialized' | 'not_fetched' | 'released' | 'missing_confirm';
  baseHash?: string | null;
  observedHash?: string | null;
  baseSize?: number | null;
  observedSize?: number | null;
  renameFrom?: string | null;
  locked?: boolean;
  warnings?: string[];
}

export interface WorkingCopyStatus {
  id: string;
  workspaceId: string;
  assetId: string;
  assetName: string;
  characterName?: string;
  skinName?: string;
  branchName: string;
  baseCommitId: string | null;
  baseVersionLabel?: string | null;
  lastRemoteHead?: string | null;
  localDir: string;
  managed: boolean;
  status: WorkspaceVisibleStatus;
  lastVerifiedAt?: string | null;
  files: WorkspaceFileEntry[];
  modifiedCount: number;
  addedCount: number;
  missingCount: number;
  untrackedCount: number;
  pendingOutboxCount: number;
  shelfCount: number;
  localBytes: number;
}

export type OutboxStatusKind = 'pending' | 'pushing' | 'confirmed' | 'conflict' | 'failed';

export interface OutboxEntry {
  id: string;
  copyId: string;
  assetId: string;
  assetName?: string;
  commitId: string;
  branchName: string;
  expectedHeadId?: string | null;
  idempotencyKey?: string | null;
  status: OutboxStatusKind;
  errorCode?: string | null;
  errorMessage?: string | null;
  attempts: number;
  createdAt: string;
  updatedAt: string;
}

export interface ShelfEntry {
  id: string;
  copyId: string;
  assetId: string;
  baseCommitId: string | null;
  branchName: string;
  name: string;
  message: string;
  fileCount: number;
  totalBytes: number;
  syncedToNas: boolean;
  files: Array<{ relPath: string; role: FileRole; rawSize: number; blake3Hash?: string | null }>;
  createdAt: string;
}

export interface WorkspaceStatusResponse {
  workspace: WorkspaceSummary;
  copies: WorkingCopyStatus[];
  outbox: OutboxEntry[];
  shelves: ShelfEntry[];
  nasReachable: boolean;
  lastVerifiedAt?: string | null;
}

export interface BindOrFetchWorkspaceRequest {
  workspaceId?: string;
  assetId: string;
  branchName?: string;
  commitId?: string;
  localDir: string;
  managed: boolean;
  scope?: 'full' | 'pmx_only' | 'custom';
  includePaths?: string[];
}

export type WorkspaceActionKind = 'fetch' | 'switch' | 'revert' | 'release';

export interface WorkspaceActionPlanRequest {
  copyId: string;
  action: WorkspaceActionKind;
  targetBranch?: string;
  targetCommitId?: string;
  selectedPaths?: string[];
}

export interface WorkspacePlanFileEntry {
  relPath: string;
  role: FileRole;
  blake3Hash?: string | null;
  rawSize: number;
  action: string;
  eligible: boolean;
  nasVerified?: boolean;
  referencedByOtherCopies?: number;
  skipReason?: string | null;
}

export interface WorkspaceActionPlanResponse {
  planId: string;
  copyId: string;
  action: WorkspaceActionKind;
  managed: boolean;
  nasReachable: boolean;
  nasCommitVerified: boolean;
  baseCommitId?: string | null;
  baseVersionLabel?: string | null;
  canExecute: boolean;
  eligibleFiles: number;
  skippedFiles: number;
  netBytesToFree: number;
  estimatedDownloadBytes: number;
  estimatedDiskBytes: number;
  blockingReasons: string[];
  warnings: string[];
  entries: WorkspacePlanFileEntry[];
}

export interface WorkspaceApplyPlanResponse {
  planId: string;
  action: WorkspaceActionKind;
  appliedFiles: number;
  skippedFiles: number;
  netBytesFreed: number;
  warnings: string[];
}

export interface WorkspaceSubmitRequest {
  copyId: string;
  branchName: string;
  message: string;
  versionLabel?: string;
  selectedPaths: string[];
  explicitDeletes?: string[];
  pushToNas?: boolean;
  idempotencyKey?: string;
}

export interface WorkspaceSubmitResponse {
  commitId: string;
  versionLabel: string;
  branchName: string;
  outboxId?: string | null;
  outboxStatus: OutboxStatusKind;
  totalFiles: number;
  baselineReusedCount: number;
  modifiedCommittedCount: number;
  uploadedBytes?: number;
  errorCode?: string | null;
  errorMessage?: string | null;
}

export interface CreateShelfRequest {
  copyId: string;
  name: string;
  message?: string;
  selectedPaths?: string[];
  revertAfterShelf?: boolean;
}

// =============================================================================
// M3G: Global Cross-Character Dedup Storage Statistics
// =============================================================================

export interface StorageCharacterBreakdown {
  characterName: string;
  variantCount: number;
  fileCount: number;
  logicalBytes: number;
  uniqueBytes: number;
  storedBytes: number;
}

export interface StorageStatsResponse {
  totalLogicalBytes: number;
  perCharacterUniqueSumBytes: number;
  globalUniqueFileBytes: number;
  crossCharacterSavedBytes: number;
  globalUniqueChunkBytes: number;
  compressedPayloadBytes: number;
  dbAndIndexBytes: number;
  cacheBytes: number;
  exportsBytes?: number;
  workspaceCopiesBytes: number;
  totalFiles: number;
  uniqueFiles: number;
  totalChunks: number;
  uniqueChunks: number;
  chunkedFiles: number;
  wholeBlobFiles: number;
  perCharacter: StorageCharacterBreakdown[];
  measuredAt?: string | null;
}

export interface StorageEstimateResponse {
  fileCount: number;
  logicalBytes: number;
  estimatedNewBytes: number;
  dedupRatio: number;
}

export interface GcV2Report {
  dryRun: boolean;
  rootCommits: number;
  reachableCommits: number;
  reachableFiles: number;
  reachableChunks: number;
  candidateVersions: number;
  removedVersions: number;
  candidateBlobs: number;
  candidateChunks: number;
  removedBlobs: number;
  removedChunks: number;
  orphanDiskFiles: number;
  orphanDiskBytes: number;
  expiredExportFiles: number;
  expiredExportBytes: number;
  orphanThumbnailFiles: number;
  orphanThumbnailBytes: number;
  reclaimableBytes: number;
  reclaimedBytes: number;
  retainedReasons: string[];
}

export interface DeleteVersionsRequest {
  versionIds: string[];
  dryRun?: boolean;
  skipProtected?: boolean;
  runGc?: boolean;
}

export interface VersionDeletionCandidate {
  versionId: string;
  versionLabel: string;
  branchName: string;
  message: string;
  createdAt: string;
  fileCount: number;
  rawSize: number;
  exclusiveBytes: number;
}

export interface ProtectedVersionInfo {
  versionId: string;
  versionLabel: string;
  branchName: string;
  reasons: string[];
}

export interface ReparentedCommitInfo {
  commitId: string;
  versionLabel: string;
  oldParents: string[];
  newParents: string[];
}

export interface DeleteVersionsReport {
  assetId: string;
  dryRun: boolean;
  requestedCount: number;
  deletable: VersionDeletionCandidate[];
  protected: ProtectedVersionInfo[];
  deletedVersionIds: string[];
  reparentedCommits: ReparentedCommitInfo[];
  estimatedReclaimableBytes: number;
  reclaimableBlobs: number;
  reclaimableChunks: number;
  sharedProtectedFiles: number;
  sharedProtectedChunks: number;
  removedBlobs: number;
  removedChunks: number;
  reclaimedBytes: number;
  remainingVersions: number;
}

export interface DeleteVariantResponse {
  deleted: boolean;
  variantId: string;
  reclaimedBytes: number;
  removedBlobs: number;
  removedChunks: number;
}

// =============================================================================
// M4L: PMX + VMD Read-Only Structural Analysis & Compatibility Preview
// =============================================================================

export interface CompatTrackMatch {
  name: string;
  matchedBy: 'exact' | 'normalized' | 'alias' | 'truncated_sjis';
  targetName?: string | null;
  frameCount?: number | null;
  warnings?: string[];
}

export interface CompatWarningItem {
  kind: 'sjis_truncation' | 'duplicate_name' | 'alias_candidate' | 'encoding' | 'other';
  track: 'bone' | 'morph' | 'general';
  name: string;
  detail: string;
}

export interface CompatibilityPreviewRequest {
  pmxCommitId: string;
  pmxFileId: string;
  vmdCommitId: string;
  vmdFileId: string;
}

export interface CompatibilityPreviewResponse {
  pmxFileName: string;
  vmdFileName: string;
  analyzerEngine: string;
  parserBuild?: string | null;
  isCameraOnly: boolean;
  isPose: boolean;
  notApplicable: boolean;
  notApplicableReason?: string | null;
  boneCoveragePct: number;
  morphCoveragePct: number;
  totalVmdBones: number;
  matchedBonesCount: number;
  totalVmdMorphs: number;
  matchedMorphsCount: number;
  totalBoneKeyframes: number;
  totalMorphKeyframes: number;
  maxFrame: number;
  matchedBones: CompatTrackMatch[];
  missingBones: string[];
  matchedMorphs: CompatTrackMatch[];
  missingMorphs: string[];
  warnings: CompatWarningItem[];
  physicsVerified: boolean;
  discrepancyNotes: string[];
}

export interface FileAnalysisResponse {
  fileId: string;
  commitId: string;
  fileHash: string;
  role: FileRole;
  engine: string;
  parserBuild?: string | null;
  summary: Record<string, unknown>;
  warnings: string[];
  cachedAt?: string | null;
}

// =============================================================================
// M4: Parts Wardrobe Index, Dynamic Slot Registry & L2 Part Extraction
// =============================================================================

export type PartSlotRole = 'base' | 'exclusive' | 'multi';

export interface PartSlotDefinition {
  key: string;
  label: string;
  role: PartSlotRole;
  keywords: string[];
  defaultDrawOrder: number;
  builtin: boolean;
}

export interface PartSlotRegistryResponse {
  slots: PartSlotDefinition[];
  defaults: PartSlotDefinition[];
}

export interface UpdatePartSlotsRequest {
  slots: PartSlotDefinition[];
}

export type PartSlot = string;

export type PartCapabilityLevel = 'L1' | 'L2' | 'L3';
export type PartReviewState = 'auto' | 'confirmed' | 'excluded' | 'needs_rebind';

export interface PartItem {
  id: string;
  occurrenceId?: string;
  assetId: string;
  assetName: string;
  characterName?: string;
  commitId: string;
  versionLabel: string;
  fileId: string;
  fileHash?: string | null;
  sourceFormat: 'pmx' | 'blend';
  name: string;
  displayName: string;
  slot: PartSlot;
  groupKey?: string | null;
  level: PartCapabilityLevel;
  partAssetId?: string | null;
  partCommitId?: string | null;
  vertexCount: number;
  faceCount: number;
  materials: string[];
  textures: string[];
  bones: string[];
  dependencies: string[];
  confidence: number;
  needsReview: boolean;
  excluded: boolean;
  reviewState: PartReviewState;
  compatibleChars: string[];
  tags: string[];
  warnings: string[];
  notes?: string | null;
  thumbnailPath?: string | null;
  createdAt?: string;
  updatedAt?: string;
}

export interface IndexPartsRequest {
  commitId: string;
  fileId?: string;
  includeBlend?: boolean;
}

export interface IndexPartsResponse {
  commitId: string;
  indexedCount: number;
  preservedBindings: number;
  needsRebindCount: number;
  parts: PartItem[];
  warnings: string[];
}

export interface SearchPartsQuery {
  q?: string;
  slot?: string;
  character?: string;
  format?: 'pmx' | 'blend' | '';
  level?: PartCapabilityLevel | '';
  includeExcluded?: boolean;
}

export interface UpdatePartBindingRequest {
  displayName?: string;
  slot?: PartSlot;
  groupKey?: string | null;
  excluded?: boolean;
  reviewState?: PartReviewState;
  compatibleChars?: string[];
  tags?: string[];
  notes?: string;
}

export interface ExtractPartRequest {
  partName?: string;
  branchName?: string;
  includeBlend?: boolean;
}

export interface ExtractPartResponse {
  partAssetId: string;
  commitId: string;
  versionLabel: string;
  partName: string;
  level: PartCapabilityLevel;
  fileCount: number;
  totalBytes: number;
  warnings: string[];
  preservedDocFiles?: string[];
}

// =============================================================================
// M5: Motion, Audio & Performance Studio
// =============================================================================

export type MediaTrackKind = 'motion' | 'camera' | 'morph' | 'light' | 'audio' | 'dancer';

export interface AudioInfoResponse {
  fileId: string;
  commitId: string;
  fileName: string;
  blake3Hash: string;
  formatTag: string;
  sampleRate: number;
  bitsPerSample: number;
  channels: number;
  sampleCount: number;
  durationUs: number;
  waveformPeaks: number[];
  riffChunks: string[];
  warnings: string[];
}

export interface MediaTrackItem {
  id: string;
  trackKind: MediaTrackKind;
  trackName: string;
  targetAssetId?: string | null;
  targetCommitId?: string | null;
  fileId?: string | null;
  relPath?: string | null;
  blake3Hash?: string | null;
  offsetUs: number;
  fpsNum: number;
  fpsDen: number;
  inUs?: number | null;
  outUs?: number | null;
  speed: number;
  loopFlag: boolean;
  frameMax?: number | null;
  keyframeCount?: number | null;
  isCameraOnly?: boolean;
  isPose?: boolean;
  metadata?: Record<string, unknown>;
}

export interface AudioPairingCandidate {
  vmdFileId: string;
  vmdRelPath: string;
  wavFileId: string;
  wavRelPath: string;
  wavBlake3Hash: string;
  confidence: number;
  durationDiffMs?: number | null;
  reasons: string[];
  sameNameConflict?: boolean;
}

export interface MediaTracksResponse {
  assetId: string;
  assetName: string;
  commitId: string;
  versionLabel: string;
  tracks: MediaTrackItem[];
  audioInfos: AudioInfoResponse[];
  pairings: AudioPairingCandidate[];
}

export interface SaveMediaTracksRequest {
  baseCommitId?: string;
  branchName?: string;
  message: string;
  tracks: MediaTrackItem[];
  audioCommitId?: string | null;
  audioFileId?: string | null;
}

export interface SaveMediaTracksResponse {
  commitId: string;
  versionLabel: string;
  branchName: string;
  reusedAudioBlob: boolean;
  trackCount: number;
}

// =============================================================================
// M6: Interactive Three.js 3D Preview & Dual-Viewport Diff
// =============================================================================

export interface Preview3dSubmesh {
  materialIndex: number;
  materialName: string;
  diffuse: [number, number, number, number];
  specular?: [number, number, number];
  specularPower?: number;
  ambient?: [number, number, number];
  edgeEnabled?: boolean;
  edgeColor?: [number, number, number, number];
  edgeScale?: number;
  doubleSided?: boolean;
  texturePath?: string | null;
  textureUrl?: string | null;
  sphereTexturePath?: string | null;
  sphereTextureUrl?: string | null;
  sphereMode?: number;
  toonTexturePath?: string | null;
  toonTextureUrl?: string | null;
  isSharedToon?: boolean;
  sharedToonIndex?: number;
  positions: number[] | Float32Array;
  normals: number[] | Float32Array;
  uvs?: number[] | Float32Array;
  indices: number[] | Uint32Array;
}

export interface Preview3dBoneSegment {
  name: string;
  parentPos: [number, number, number];
  pos: [number, number, number];
}

export interface Preview3dRigidBody {
  name: string;
  shape: 'sphere' | 'box' | 'capsule';
  size: [number, number, number];
  position: [number, number, number];
  rotation: [number, number, number];
  physicsMode: number;
}

export interface Preview3dVertexDiff {
  topologyMatched: boolean;
  coveragePct: number;
  reason?: string | null;
  changedVertexCount: number;
  weightChangedCount: number;
  positionChangedCount: number;
  vertexMask?: number[];
}

export interface Preview3dMeshPayload {
  commitId: string;
  versionLabel?: string;
  fileId?: string;
  fileName: string;
  format: 'pmx' | 'glb';
  vertexCount: number;
  faceCount: number;
  submeshes: Preview3dSubmesh[];
  bones: Preview3dBoneSegment[];
  rigidBodies: Preview3dRigidBody[];
  glbUrl?: string | null;
  unavailableReason?: string | null;
}

export interface Preview3dResponse {
  primary: Preview3dMeshPayload;
  compare?: Preview3dMeshPayload | null;
  vertexDiff?: Preview3dVertexDiff | null;
  disclaimer: string;
}

export interface PreviewSourcePmxItem {
  fileId: string;
  relPath: string;
  fileName: string;
  blake3Hash: string;
  rawSize: number;
  isPrimary: boolean;
  availableInVault: boolean;
}

export interface PreviewSourceGlbMeta {
  sourceBlake3Hash: string;
  glbBlake3Hash: string;
  glbUrl: string;
  vertexCount: number;
  faceCount: number;
  fileSize: number;
  generator: string;
  createdAt: string;
  availableInVault: boolean;
}

export interface PreviewSourceBlendItem {
  fileId: string;
  relPath: string;
  fileName: string;
  blake3Hash: string;
  rawSize: number;
  isPrimary: boolean;
  availableInVault: boolean;
  glbPreview: PreviewSourceGlbMeta | null;
}

export interface PreviewLinkedShadowItem {
  compositionId: string;
  assetId: string;
  assetName: string;
  branchName: string;
  shadowCommitId: string | null;
  shadowVersionLabel: string | null;
  driftStatus: BranchDriftStatus;
  lastSyncedBaseCommitId: string | null;
  lastSyncedBaseLabel: string | null;
  isSyncedToThisCommit: boolean;
  hasPmx: boolean;
  primaryPmxFileId: string | null;
  primaryPmxFileName: string | null;
}

export interface PreviewUpstreamSourceItem {
  compositionId: string;
  assetId: string;
  assetName: string;
  branchName: string;
  sourceCommitId: string | null;
  sourceVersionLabel: string | null;
  hasCachedGlb: boolean;
}

export interface CommitPreviewSourcesResponse {
  commitId: string;
  assetId: string;
  branchName: string;
  versionLabel: string;
  canGenerateGlbOnServer: boolean;
  pmxFiles: PreviewSourcePmxItem[];
  blendFiles: PreviewSourceBlendItem[];
  linkedShadows: PreviewLinkedShadowItem[];
  upstreamSource: PreviewUpstreamSourceItem | null;
}

export interface GenerateCommitPreviewGlbRequest {
  fileId?: string;
  force?: boolean;
  maxTextureSize?: number;
  imageFormat?: 'WEBP' | 'JPEG' | 'AUTO';
}

export interface GeneratePreviewGlbResponse {
  commitId: string;
  fileId: string;
  fileName: string;
  generated: boolean;
  cached: boolean;
  preview: PreviewSourceGlbMeta;
}

// =============================================================================
// M7 + M8 + M9: Outfit Combiner, Assembly Recipes, L3 Verification & Jobs
// =============================================================================

export type CompatStatusLevel = 'compatible' | 'needs_adaptation' | 'incompatible' | 'unverified';

export type AssemblyRecipeMode = 'free_compose' | 'exact_restore' | 'file_overlay';

export type ArmatureMergePolicy = 'merge_incremental_bones' | 'rebind_only' | 'keep_separate';

export type PmxTexturePolicy = 'preserve_aliases' | 'dedup' | 'rewrite_on_collision';

export type PmxDisplayFramePolicy = 'merge_by_name' | 'prefix';

export interface BlenderVerifyRecipe {
  checkDrivers: boolean;
  checkShapeKeys: boolean;
  poseTestBones: string[];
  referenceBlendPath?: string | null;
  maxVertexDelta?: number | null;
}

export interface BlenderAssemblyRecipe {
  armatureMergePolicy: ArmatureMergePolicy;
  hideBaseObjects: string[];
  boneRemapMap: Record<string, string>;
  preservePhysicsHelpers: boolean;
  pruneUnusedBones?: boolean;
  pruneOrphanPhysicsHelpers?: boolean;
  verify?: BlenderVerifyRecipe | null;
}

export interface PmxModelInfoRecipe {
  preserveFromBase: boolean;
  nameJp?: string | null;
  nameEn?: string | null;
  commentJp?: string | null;
  commentEn?: string | null;
}

export interface PmxAssemblyRecipe {
  materialDrawOrder: string[];
  modelInfo?: PmxModelInfoRecipe | null;
  texturePolicy: PmxTexturePolicy;
  displayFramePolicy: PmxDisplayFramePolicy;
  extraAssetPaths: string[];
  includeDocFiles?: boolean;
}

export interface SlotAssemblyOverride {
  hideBaseObjects: string[];
  stripBaseMaterials: string[];
  armatureMergePolicy?: ArmatureMergePolicy | null;
  boneRemapMap: Record<string, string>;
  allowTextureRewrite?: boolean | null;
  overlayPaths: string[];
  extraOptions: Record<string, unknown>;
}

export interface AssemblyHooksRecipe {
  preMerge?: string | null;
  postMerge?: string | null;
  postVerify?: string | null;
}

export interface AssemblyRecipeV1 {
  schemaVersion: number;
  mode: AssemblyRecipeMode;
  baseSlot: string;
  strictExactRestore: boolean;
  blender?: BlenderAssemblyRecipe | null;
  pmx?: PmxAssemblyRecipe | null;
  slots: Record<string, SlotAssemblyOverride>;
  hooks?: AssemblyHooksRecipe | null;
}

export interface AssemblyConsistencySummary {
  meshCount: number;
  armatureCount: number;
  totalVertices: number;
  totalFaces: number;
  totalShapeKeys: number;
  totalBones: number;
  totalUvLayers: number;
  totalVertexGroups: number;
}

export interface AssemblyConsistencyMeshItem {
  objectName: string;
  vertexCount: number;
  faceCount: number;
  uvLayerCount: number;
  uvLayers: string[];
  vertexGroupCount: number;
  unmatchedVertexGroups: string[];
  shapeKeyCount: number;
  materialCount: number;
  armatureName?: string | null;
}

export interface AssemblyConsistencyBrokenDriver {
  owner: string;
  dataPath: string;
  expression: string;
  reason: string;
}

export interface AssemblyConsistencyShapeKeyError {
  objectName: string;
  shapeKey: string;
  reason: string;
}

export interface AssemblyConsistencyPoseCheck {
  boneName: string;
  angleDeg: number;
  passed: boolean;
  nanVertices: number;
  restRadius: number;
  posedRadius: number;
  error?: string | null;
}

export interface AssemblyConsistencyReferenceParity {
  referencePath: string;
  vertexCountMatch: boolean;
  topologyMatch: boolean;
  uvMatch: boolean;
  weightMatch: boolean;
  shapeKeyMatch: boolean;
  driverMatch: boolean;
  maxVertexDelta: number;
  tolerance: number;
  mismatches: string[];
}

export interface AssemblyConsistencyReport {
  schemaVersion: number;
  passed: boolean;
  engine: string;
  blenderVersion?: string | null;
  blendPath?: string | null;
  summary?: AssemblyConsistencySummary | null;
  meshes: AssemblyConsistencyMeshItem[];
  driversChecked: number;
  brokenDrivers: AssemblyConsistencyBrokenDriver[];
  shapeKeyErrors: AssemblyConsistencyShapeKeyError[];
  poseChecks: AssemblyConsistencyPoseCheck[];
  referenceParity?: AssemblyConsistencyReferenceParity | null;
  missingObjects: string[];
  missingImages: string[];
  missingLibraries: string[];
  warnings: string[];
  errors: string[];
}

export interface VerifyAssemblyRequest {
  fileId?: string;
  expectObjects?: string[];
  poseTestBones?: string[];
  checkDrivers?: boolean;
  checkShapeKeys?: boolean;
  referenceCommitId?: string;
  referenceFileId?: string;
  referenceBlendPath?: string;
  maxVertexDelta?: number;
}

export interface AssemblySlotInput {
  slot: PartSlot;
  assetId: string;
  commitId: string;
  occurrenceId?: string | null;
  partAssetId?: string | null;
  assetName?: string;
  versionLabel?: string;
  characterName?: string;
  level?: PartCapabilityLevel;
  parameters?: Record<string, unknown>;
}

export interface AssemblyIssue {
  severity: 'error' | 'warning' | 'info';
  code: string;
  slot?: string | null;
  message: string;
  fixHint?: string | null;
}

export interface AssemblyDependencyItem {
  assetId: string;
  assetName: string;
  commitId: string;
  versionLabel?: string;
  role: string;
  requiredBy?: string | null;
  rawSize: number;
}

export interface ResolveAssemblyRequest {
  name: string;
  slots: AssemblySlotInput[];
  requestedOutputs: Array<'sources' | 'pmx' | 'blend'>;
  recipe?: AssemblyRecipeV1 | null;
}

export interface ResolveAssemblyResponse {
  name: string;
  slots: AssemblySlotInput[];
  dependencies: AssemblyDependencyItem[];
  totalBytes: number;
  compatibility: {
    overall: CompatStatusLevel;
    rig: CompatStatusLevel;
    textures: CompatStatusLevel;
    geometry: CompatStatusLevel;
    motion: CompatStatusLevel;
    issues: AssemblyIssue[];
  };
  allowedOutputs: Array<'sources' | 'pmx' | 'blend'>;
  manifestHash?: string | null;
}

export interface SaveAssemblyRequest {
  kind: 'outfit' | 'scene';
  name: string;
  message?: string;
  slots: AssemblySlotInput[];
  tracks?: MediaTrackItem[];
  audioCommitId?: string | null;
  audioFileId?: string | null;
  recipe?: AssemblyRecipeV1 | null;
}

export interface SaveAssemblyResponse {
  assetId: string;
  commitId: string;
  versionLabel: string;
  kind: 'outfit' | 'scene';
  slotCount: number;
}

export interface BuildAssemblyRequest {
  outfitCommitId?: string;
  resolveRequest?: ResolveAssemblyRequest;
  targetFormat: 'sources' | 'pmx' | 'blend';
  runTestMotionCommitId?: string;
  saveAsAssetName?: string;
  recipe?: AssemblyRecipeV1 | null;
}

export interface JobStatusRecord {
  id: string;
  kind: string;
  status: 'queued' | 'running' | 'succeeded' | 'failed' | 'cancelled';
  progress: number;
  stage: string;
  message: string;
  errorCode?: string | null;
  errorDetail?: string | null;
  result?: Record<string, unknown> | null;
  artifactPath?: string | null;
  downloadUrl?: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface BuildAssemblyResponse {
  jobId: string;
  status: JobStatusRecord['status'];
  targetFormat: 'sources' | 'pmx' | 'blend';
  downloadUrl?: string | null;
  outputAssetId?: string | null;
  outputCommitId?: string | null;
  verificationReport?: {
    ok: boolean;
    engine?: string;
    vertexCount?: number;
    boneCount?: number;
    materialCount?: number;
    missingTextures?: string[];
    warnings?: string[];
    errors?: string[];
    physicsVerified?: boolean;
    exactRestoreAttempted?: boolean;
    exactRestoreVerified?: boolean;
    sourceBlake3?: string | null;
    outputBlake3?: string | null;
    fallbackReason?: string | null;
    preservedDocFiles?: string[];
    consistencyReport?: AssemblyConsistencyReport | null;
  } | null;
  preservedDocFiles?: string[];
}

export interface CreateAdaptationRequest {
  sourceAssetId: string;
  sourceCommitId: string;
  targetCharacter: string;
  name?: string;
  notes?: string;
}

export interface CreateAdaptationResponse {
  assetId: string;
  commitId: string;
  versionLabel: string;
  origin: string;
}

// =============================================================================
// Custom Library Groups / Categories & Custom Asset Types (#108 / #109)
// =============================================================================

export interface CategoryRecord {
  id: string;
  parentId: string | null;
  name: string;
  kind: string;
  color: string;
  icon: string;
  sortOrder: number;
  assetCount: number;
}

export interface CategoriesListResponse {
  categories: CategoryRecord[];
  assetCategories: Record<string, string[]>;
  assetKinds?: Record<string, string>;
}

export interface CreateCategoryRequest {
  name: string;
  parentId?: string | null;
  kind?: string;
  color?: string;
  icon?: string;
  sortOrder?: number;
}

export interface UpdateCategoryRequest {
  name?: string;
  parentId?: string | null;
  kind?: string;
  color?: string;
  icon?: string;
  sortOrder?: number;
}

export interface SetAssetCategoriesRequest {
  categoryIds: string[];
  assetKind?: string;
}

export interface BatchAssignCategoryRequest {
  assetIds: string[];
  categoryId: string;
  mode: 'add' | 'remove';
}

// =============================================================================
// Reference Image / Concept & 3-View Library (#202 / #203)
// =============================================================================

export type ReferenceType =
  | 'turnaround'
  | 'concept'
  | 'outfit'
  | 'hair'
  | 'face'
  | 'prop'
  | 'other';

export interface ReferenceImageDto {
  fileId: string;
  relPath: string;
  fileName: string;
  blake3Hash: string;
  rawSize: number;
  width?: number | null;
  height?: number | null;
  format: string;
  url: string;
}

export interface ReferenceSetDto {
  assetId: string;
  variantId: string | null;
  title: string;
  characterName: string;
  skinName: string;
  refType: ReferenceType | string;
  tags: string[];
  notes: string;
  categoryIds: string[];
  activeVersionId: string | null;
  activeVersionLabel: string | null;
  versionCount: number;
  imageCount: number;
  totalBytes: number;
  coverUrl: string | null;
  previewImages: string[];
  images: ReferenceImageDto[];
  createdAt: string;
  updatedAt: string;
}

export interface ReferenceListResponse {
  references: ReferenceSetDto[];
  total: number;
  characters: string[];
  skins: string[];
  skinsByCharacter: Record<string, string[]>;
  refTypes: string[];
  refTypeLabels?: Record<string, string>;
  allTags: string[];
}

export interface ReferenceTypeLabelsResponse {
  labels: Record<string, string>;
  defaults: Record<string, string>;
}

export interface ReferenceListQuery {
  q?: string;
  character?: string;
  skin?: string;
  refType?: string;
  tag?: string;
  categoryId?: string;
}

export interface CreateReferenceRequest {
  title: string;
  characterName?: string;
  skinName?: string;
  refType?: ReferenceType | string;
  tags?: string[];
  notes?: string;
  categoryIds?: string[];
  sourceDir?: string;
  sourceFiles?: string[];
  message?: string;
}

export interface UpdateReferenceRequest {
  title?: string;
  characterName?: string;
  skinName?: string;
  refType?: ReferenceType | string;
  tags?: string[];
  notes?: string;
  categoryIds?: string[];
}

export interface UploadReferenceImageOptions {
  fileName?: string;
  message?: string;
  versionLabel?: string;
  replaceExisting?: boolean;
}

export interface ReferenceVersionSummaryDto {
  versionId: string;
  versionLabel: string;
  message: string;
  isCurrent: boolean;
  isRelease: boolean;
  imageCount: number;
  totalBytes: number;
  createdAt: string;
  coverUrl: string | null;
  fileNames: string[];
}

export interface ReferenceVersionListResponse {
  assetId: string;
  variantId: string | null;
  title: string;
  characterName: string;
  skinName: string;
  activeVersionId: string | null;
  activeVersionLabel: string | null;
  versions: ReferenceVersionSummaryDto[];
}

export interface ReferenceVersionDetailDto {
  assetId: string;
  variantId: string | null;
  title: string;
  characterName: string;
  skinName: string;
  versionId: string;
  versionLabel: string;
  message: string;
  isCurrent: boolean;
  isRelease: boolean;
  imageCount: number;
  totalBytes: number;
  createdAt: string;
  coverUrl: string | null;
  images: ReferenceImageDto[];
}

export interface CreateReferenceVersionRequest {
  versionLabel?: string;
  message?: string;
  isRelease?: boolean;
}

export interface UpdateReferenceVersionRequest {
  versionLabel?: string;
  message?: string;
  isRelease?: boolean;
}

export interface RestoreReferenceVersionRequest {
  versionLabel?: string;
  message?: string;
}

export interface ScanSummary {
  charactersFound: number;
  skinsFound: number;
  variantsFound: number;
  newVariants: number;
  updatedVariants: number;
  savePointsDetected: number;
  filesIndexed: number;
  durationMs: number;
  warnings: string[];
}

export interface CreateVersionRequest {
  versionLabel?: string;
  branchName: string;
  message: string;
  isRelease: boolean;
  autoPropagateDependents?: boolean;
  autoIndexParts?: boolean;
  markShadowSynced?: boolean;
  syncedSourceCommitId?: string | null;
  generateGlbPreview?: boolean;
}

// =============================================================================
// Composable Derivative Branches & Upstream Auto-Propagation
// =============================================================================

export type BranchRole = 'source' | 'export_shadow';

export type BranchComposeMode = 'auto' | 'file_overlay' | 'pmx_assemble' | 'blend_assemble';

export type BranchDriftStatus =
  | 'up_to_date'
  | 'base_updated'
  | 'part_updated'
  | 'both_updated'
  | 'conflict'
  | 'needs_desktop_rebuild'
  | 'upstream_missing';

export type BranchSlotSourceKind = 'part_asset' | 'part_occurrence' | 'branch_overlay';

export type BranchSlotTrackingMode = 'follow_branch' | 'pinned_commit';

export interface BranchCompositionSlotInput {
  slot: PartSlot | string;
  ordinal?: number;
  sourceKind: BranchSlotSourceKind;
  targetAssetId?: string | null;
  targetBranchName?: string | null;
  pinnedCommitId?: string | null;
  trackingMode?: BranchSlotTrackingMode;
  partOccurrenceId?: string | null;
  overlayPaths?: string[];
  stripBaseMaterials?: string[];
  allowTextureRewrite?: boolean;
  enabled?: boolean;
  notes?: string;
}

export interface UpsertBranchCompositionInput {
  branchName: string;
  baseAssetId?: string | null;
  baseBranchName?: string;
  composeMode?: BranchComposeMode;
  branchRole?: BranchRole;
  sourceCommitId?: string | null;
  autoSync?: boolean;
  preserveLocalOverlays?: boolean;
  slots: BranchCompositionSlotInput[];
  createBranchFromBase?: boolean;
  fromCommitId?: string | null;
  autoExtractL1?: boolean;
  runInitialSync?: boolean;
  recipe?: AssemblyRecipeV1 | null;
}

export interface MarkShadowSyncedRequest {
  sourceCommitId?: string;
  shadowCommitId?: string;
  message?: string;
}

export interface BranchCompositionRecord {
  id: string;
  assetId: string;
  branchName: string;
  baseAssetId: string;
  baseBranchName: string;
  composeMode: BranchComposeMode;
  branchRole?: BranchRole;
  autoSync: boolean;
  preserveLocalOverlays: boolean;
  recipe?: AssemblyRecipeV1 | null;
  lastSyncedBaseCommitId?: string | null;
  lastSyncedBranchCommitId?: string | null;
  lastSyncStatus: string;
  lastSyncMessage: string;
  createdAt?: string;
  updatedAt: string;
}

export interface BranchCompositionSlotSummary {
  id: string;
  slot: string;
  ordinal: number;
  sourceKind: BranchSlotSourceKind;
  targetAssetId?: string | null;
  targetAssetName?: string | null;
  targetBranchName?: string | null;
  trackingMode: BranchSlotTrackingMode;
  pinnedCommitId?: string | null;
  currentHeadCommitId?: string | null;
  currentHeadLabel?: string | null;
  lastSyncedCommitId?: string | null;
  partOccurrenceId?: string | null;
  overlayPaths: string[];
  stripBaseMaterials: string[];
  allowTextureRewrite: boolean;
  enabled: boolean;
  notes: string;
  outdated?: boolean;
  missing?: boolean;
}

export interface BranchCompositionSummary {
  id: string;
  assetId: string;
  branchName: string;
  branchHeadCommitId?: string | null;
  branchHeadLabel?: string | null;
  baseAssetId: string;
  baseAssetName?: string | null;
  baseBranchName: string;
  baseHeadCommitId?: string | null;
  baseHeadLabel?: string | null;
  lastSyncedBaseCommitId?: string | null;
  lastSyncedBaseLabel?: string | null;
  lastSyncedBranchCommitId?: string | null;
  composeMode: BranchComposeMode;
  branchRole?: BranchRole;
  autoSync: boolean;
  preserveLocalOverlays: boolean;
  recipe?: AssemblyRecipeV1 | null;
  driftStatus: BranchDriftStatus;
  outdatedSlots: string[];
  lastSyncStatus: string;
  lastSyncMessage: string;
  lastSyncReport?: Record<string, unknown> | null;
  slots: BranchCompositionSlotSummary[];
  createdAt?: string;
  updatedAt: string;
}

export interface DependentBranchSummary {
  compositionId: string;
  assetId: string;
  assetName?: string | null;
  branchName: string;
  branchHeadCommitId?: string | null;
  branchHeadLabel?: string | null;
  baseAssetId?: string;
  baseBranchName: string;
  lastSyncedBaseCommitId?: string | null;
  lastSyncedBaseLabel?: string | null;
  composeMode: BranchComposeMode;
  branchRole?: BranchRole;
  autoSync: boolean;
  driftStatus: BranchDriftStatus;
  outdatedSlots: string[];
  slotCount: number;
  lastSyncStatus?: string;
  lastSyncMessage?: string;
  isCrossAsset?: boolean;
  updatedAt?: string;
}

export interface BranchCompositionListResponse {
  compositions: BranchCompositionSummary[];
  dependents: DependentBranchSummary[];
}

export interface BranchSyncConflictItem {
  relPath: string;
  role?: FileRole;
  kind?: string;
  baseHash?: string | null;
  oldBaseHash?: string | null;
  baseOldHash?: string | null;
  baseNewHash?: string | null;
  branchHash?: string | null;
  reason?: string;
}

export interface BranchSyncFileChange {
  relPath: string;
  role?: FileRole;
  action: 'add' | 'update' | 'remove' | 'conflict' | 'added' | 'modified' | 'removed' | 'preserved_overlay' | 'assembled' | string;
  source?: string;
  blake3Hash?: string | null;
  rawSize?: number | null;
  beforeHash?: string | null;
  afterHash?: string | null;
}

export interface BranchSyncSlotUpdate {
  slotId?: string;
  id?: string;
  slot: string;
  targetAssetId?: string | null;
  targetAssetName?: string | null;
  previousCommitId?: string | null;
  lastSyncedCommitId?: string | null;
  previousVersionLabel?: string | null;
  nextCommitId?: string | null;
  currentHeadCommitId?: string | null;
  nextVersionLabel?: string | null;
  currentHeadLabel?: string | null;
  outdated?: boolean;
  changed: boolean;
}

export interface BranchSyncPreviewRequest {
  overrideComposeMode?: BranchComposeMode;
  allowTextureRewrite?: boolean;
  overrideRecipe?: AssemblyRecipeV1 | null;
}

export interface BranchSyncPreviewResponse {
  compositionId: string;
  assetId: string;
  branchName: string;
  baseAssetId: string;
  baseBranchName: string;
  oldBaseCommitId?: string | null;
  oldBaseLabel?: string | null;
  newBaseCommitId?: string | null;
  newBaseLabel?: string | null;
  effectiveComposeMode: BranchComposeMode;
  effectiveRecipe?: AssemblyRecipeV1 | null;
  exactRestoreEligible?: boolean;
  canSync: boolean;
  requiresDesktopRebuild: boolean;
  driftStatus?: BranchDriftStatus;
  fileChanges: BranchSyncFileChange[];
  conflicts: BranchSyncConflictItem[];
  slotUpdates: BranchSyncSlotUpdate[];
  unchangedCount?: number;
  warnings: string[];
  pmxCompatibility?: Record<string, unknown> | null;
}

export interface BranchSyncExecuteRequest {
  resolutions?: Record<string, 'base' | 'branch'>;
  overrideComposeMode?: BranchComposeMode;
  overrideRecipe?: AssemblyRecipeV1 | null;
  message?: string;
  allowTextureRewrite?: boolean;
  cascadeAutoSync?: boolean;
}

export interface BranchSyncResult {
  compositionId: string;
  assetId?: string;
  branchName: string;
  status: string;
  effectiveComposeMode?: BranchComposeMode;
  commit?: VersionRecord | null;
  branchRef?: AssetRef | null;
  requiresDesktopRebuild?: boolean;
  conflictCount?: number;
  warnings: string[];
  message: string;
  cascadedOutcomes?: PropagateSyncItemOutcome[];
  exactRestoreAttempted?: boolean;
  exactRestoreVerified?: boolean;
  sourceBlake3?: string | null;
  outputBlake3?: string | null;
  fallbackReason?: string | null;
  preservedDocFiles?: string[];
  consistencyReport?: AssemblyConsistencyReport | null;
}

export interface PropagateSyncRequest {
  baseBranchName?: string;
  compositionIds?: string[];
  onlyAutoSync?: boolean;
  allowTextureRewrite?: boolean;
}

export interface PropagateSyncItemOutcome {
  compositionId: string;
  assetId: string;
  assetName?: string | null;
  branchName: string;
  status: 'synced' | 'skipped' | 'conflict' | 'needs_desktop_rebuild' | 'error' | string;
  newCommitId?: string | null;
  newVersionLabel?: string | null;
  conflictCount?: number;
  message: string;
}

export interface PropagateSyncResponse {
  baseAssetId: string;
  baseBranchName: string;
  baseCommitId?: string | null;
  totalDependents: number;
  syncedCount: number;
  skippedCount: number;
  conflictCount: number;
  needsDesktopCount: number;
  errorCount: number;
  outcomes: PropagateSyncItemOutcome[];
}

export interface SavedAssemblySlotSummary {
  slot: string;
  assetId: string;
  assetName?: string | null;
  commitId: string;
  occurrenceId?: string | null;
  partAssetId?: string | null;
  versionLabel?: string | null;
  characterName?: string | null;
  level?: PartCapabilityLevel | null;
}

export interface SavedAssemblySummary {
  assetId: string;
  name: string;
  kind: 'outfit' | 'scene' | string;
  origin?: string;
  latestCommitId: string;
  latestVersionLabel: string;
  branchName?: string;
  thumbnailPath?: string | null;
  tags?: string[];
  fileCount?: number;
  totalRawSize: number;
  slots: SavedAssemblySlotSummary[];
  dependencies?: AssemblyDependencyItem[];
  createdAt?: string;
  updatedAt: string;
}

export interface RestoreVersionRequest {
  createSafetyBackup: boolean;
  targetDir?: string | null;
}

export interface RestoreVersionResponse {
  restoredFiles: number;
  targetDir: string;
  safetyBackupVersionId: string | null;
  safetyBackupLabel: string | null;
}

export interface ExportReleaseRequest {
  outputDir: string;
  includeReadme: boolean;
  asZip: boolean;
  includeBlend?: boolean;
}

export interface ExportReleaseResponse {
  outputPath: string;
  fileCount: number;
  totalBytes: number;
  isZip: boolean;
}

export interface ImportSavePointsResponse {
  importedCount: number;
  skippedCount: number;
  versions: VersionRecord[];
}

export interface VaultVerifyResponse {
  ok: boolean;
  checkedBlobs: number;
  corruptedBlobs: string[];
  missingBlobs: string[];
  unreferencedBlobs: number;
  stats: VaultStats;
}

export interface GenerateThumbnailsResponse {
  generated: number;
  skipped: number;
  failed: number;
}

export type QuickFilterKey = 'all' | 'missingCover' | 'hasPmx' | 'hasBlend' | 'releaseOnly' | 'hasSavePoints';
export type SortKey = 'gallery' | 'updatedAt' | 'name' | 'versionCount';
export type CardSizeKey = 'compact' | 'medium' | 'large';

export interface AuthStatusResponse {
  authRequired: boolean;
  authenticated: boolean;
  authMethod: 'none' | 'session' | 'api_token' | 'open' | 'lan_bypass' | string;
  lanBypass?: boolean;
  needsSetup: boolean;
  setupRequiresApiToken: boolean;
  username: string | null;
  hasPasswordAccount: boolean;
  hasApiToken: boolean;
  hasEnvApiToken: boolean;
  hasDbApiToken: boolean;
  dbApiTokenPrefix: string | null;
  activeSessions: number;
  mode: string;
}

export interface AuthSetupRequest {
  username: string;
  password: string;
  apiToken?: string;
  rememberMe?: boolean;
}

export interface AuthLoginRequest {
  username?: string;
  password?: string;
  apiToken?: string;
  rememberMe?: boolean;
}

export interface AuthChangePasswordRequest {
  currentPassword?: string;
  newPassword: string;
  newUsername?: string;
}

export interface AuthActionResponse {
  ok: boolean;
  message: string;
  status: AuthStatusResponse;
}

export interface AuthRotateApiTokenResponse {
  token: string;
  prefix: string;
  createdAt: string;
  hasEnvApiToken: boolean;
}
