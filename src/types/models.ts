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
  tags: string[];
  pmxStats: PmxQuickStats | null;
  fileCounts: FileCounts;
  latestMessage: string | null;
  availability?: AssetAvailability;
  sourceExists?: boolean;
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
  createdAt: string;
}

export interface AssetGraphResponse {
  asset: AssetRecord;
  refs: AssetRef[];
  commits: GraphCommitNode[];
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

export type QuickFilterKey = 'all' | 'hasPmx' | 'hasBlend' | 'releaseOnly' | 'hasSavePoints';
export type SortKey = 'updatedAt' | 'name' | 'versionCount';
export type CardSizeKey = 'compact' | 'medium' | 'large';
