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

export interface VariantSummary {
  id: string;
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
