import type { CommitSyncState } from './models';

export type { CommitSyncState };

export type SkillMatchType = 'fts' | 'like' | 'fts+like';

export type SkillLessonTier = 'memory' | 'rule' | 'skill';

export type SkillLessonStatus = 'active' | 'archived' | 'superseded';

export type SkillCandidateStatus =
  | 'pending'
  | 'approved_memory'
  | 'approved_rule'
  | 'approved_skill'
  | 'rejected';

export type SkillCliTarget = 'antigravity' | 'claude' | 'codex' | 'cursor' | 'custom';

export interface SkillSummary {
  slug: string;
  name: string;
  description: string;
  scope: string;
  currentRevisionId: string | null;
  currentRevisionNo: number;
  contentHash: string;
  fileCount: number;
  totalBytes: number;
  tags: string[];
  frontmatter: Record<string, unknown>;
  sourceNode: string;
  matchType?: SkillMatchType;
  score?: number;
  avgScore?: number;
  ratingCount?: number;
  latestRevisionAvgScore?: number;
  latestRevisionRatingCount?: number;
  needsIteration?: boolean;
  createdAt: string;
  updatedAt: string;
  deletedAt?: string | null;
}

export type SkillRatingOutcome = 'success' | 'partial' | 'failed' | 'outdated';

export interface SkillRatingRecord {
  id: string;
  skillSlug: string;
  revisionNo: number;
  score: number;
  outcome: SkillRatingOutcome | string;
  raterKind: 'ai' | 'human' | string;
  raterName: string;
  feedback: string;
  suggestedChanges: string;
  createdAt: string;
}

export interface CreateSkillRatingRequest {
  revisionNo?: number;
  score: number;
  outcome?: SkillRatingOutcome;
  raterKind?: 'ai' | 'human';
  raterName?: string;
  feedback?: string;
  suggestedChanges?: string;
}

export interface CreateSkillRatingResponse {
  ok: boolean;
  rating: SkillRatingRecord;
  skill?: SkillSummary;
}

export interface SkillUpdateItem {
  slug: string;
  name: string;
  scope: string;
  revisionNo: number;
  previousRevisionNo?: number | null;
  changelog: string;
  changedFilesSummary: string;
  addedFiles: string[];
  modifiedFiles: string[];
  removedFiles: string[];
  sourceNode: string;
  updatedAt: string;
  avgScore: number;
  ratingCount: number;
  needsIteration: boolean;
}

export interface LowScoreSkillItem {
  slug: string;
  name: string;
  scope: string;
  revisionNo: number;
  avgScore: number;
  ratingCount: number;
  latestOutcome: string;
  latestFeedback: string;
  suggestedChanges: string;
  updatedAt: string;
}

export interface SkillUpdatesSummary {
  updates: SkillUpdateItem[];
  lowScoreSkills: LowScoreSkillItem[];
  totalSkills: number;
  ratedSkills: number;
  needsIterationCount: number;
}

export interface IterateSkillRequest {
  changelog: string;
  expectedRevisionNo?: number;
  name?: string;
  description?: string;
  scope?: string;
  tags?: string[];
  skillMdBody?: string;
  patchFiles?: Array<{ relPath: string; content: string }>;
  removePaths?: string[];
  sourceNode?: string;
}

export interface SkillFileEntry {
  relPath: string;
  blake3Hash: string;
  rawSize: number;
  mimeType: string;
  isText: boolean;
  isExecutable: boolean;
}

export interface SkillRevision {
  id: string;
  skillSlug: string;
  revisionNo: number;
  parentRevisionId?: string | null;
  contentHash: string;
  changelog: string;
  sourceNode: string;
  fileCount: number;
  totalBytes: number;
  createdAt: string;
}

export interface SkillDetail {
  skill: SkillSummary;
  skillMd: string;
  files: SkillFileEntry[];
  revisions: SkillRevision[];
  recentRatings?: SkillRatingRecord[];
}

export interface SkillManifestEntry {
  slug: string;
  scope: string;
  currentRevisionNo: number;
  contentHash: string;
  updatedAt: string;
  files: SkillFileEntry[];
}

export interface SkillManifestResponse {
  generatedAt: string;
  skills: SkillManifestEntry[];
}

export interface SkillListResponse {
  skills: SkillSummary[];
  total: number;
}

export interface SkillUploadFile {
  relPath: string;
  contentText?: string;
  contentBase64?: string;
  blake3Hash?: string;
  rawSize?: number;
  mimeType?: string;
  isText?: boolean;
  isExecutable?: boolean;
}

export interface UpsertSkillRequest {
  scope?: string;
  name?: string;
  description?: string;
  changelog?: string;
  expectedRevisionNo?: number;
  expectedContentHash?: string;
  force?: boolean;
  sourceNode?: string;
  skillMd?: string;
  files?: SkillUploadFile[];
}

export interface DeleteSkillResponse {
  deleted: boolean;
  slug: string;
  deletedAt: string;
}

export interface SkillLesson {
  id: string;
  scope: string;
  tier: SkillLessonTier;
  slug: string;
  title: string;
  problem: string;
  errorSignature: string;
  solution: string;
  tags: string[];
  targetPath: string;
  contentHash: string;
  sourceCandidateId?: string | null;
  sourceNode: string;
  hitCount: number;
  lastHitAt?: string | null;
  status: SkillLessonStatus;
  matchType?: SkillMatchType;
  score?: number;
  createdAt: string;
  updatedAt: string;
}

export interface SkillLessonCandidate {
  id: string;
  scope: string;
  signalType: string;
  recommendedTier: SkillLessonTier;
  confidence: number;
  fingerprint: string;
  title: string;
  problemSummary: string;
  errorSignature: string;
  resolutionSummary: string;
  tags: string[];
  draftMarkdown: string;
  evidence: Record<string, unknown>;
  status: SkillCandidateStatus;
  occurrenceCount: number;
  sourceNode: string;
  createdAt: string;
  updatedAt: string;
}

export interface RecordLessonRequest {
  title: string;
  problem: string;
  solution: string;
  errorSignature?: string;
  tags?: string[];
  scope?: string;
  tier?: SkillLessonTier;
  signalType?: string;
  confidence?: number;
  sourceNode?: string;
}

export interface RecordLessonResponse {
  writtenDirectly: boolean;
  writtenToDisk: boolean;
  lesson: SkillLesson | null;
  candidate: SkillLessonCandidate | null;
}

export interface ReviewLessonCandidateRequest {
  action: 'approve' | 'reject';
  targetTier?: SkillLessonTier;
  note?: string;
  actorNode?: string;
}

export interface ReviewLessonCandidateResponse {
  candidate: SkillLessonCandidate;
  lesson?: SkillLesson | null;
}

export interface SkillBudgetItem {
  kind: 'skill' | 'rule';
  slug: string;
  title: string;
  bytes: number;
  estimatedTokens: number;
  overFileLimit: boolean;
  onDemandBytes?: number;
  onDemandTokens?: number;
}

export interface SkillBudgetSummary {
  scope: string;
  fileByteLimit: number;
  aggregateTokenLimit: number;
  warnRatio: number;
  totalBytes: number;
  totalEstimatedTokens: number;
  onDemandTotalBytes?: number;
  onDemandTotalTokens?: number;
  warn: boolean;
  overBudget: boolean;
  items: SkillBudgetItem[];
}

export interface PlaceholderCommitSummary {
  commitId: string;
  assetId: string;
  variantId: string;
  characterName: string;
  skinName: string;
  variantName: string;
  branchName: string;
  versionLabel: string;
  syncState: CommitSyncState;
  originNodeId: string;
  originNodeName: string;
  uploadedFiles: number;
  totalFiles: number;
  uploadedBytes: number;
  totalBytes: number;
  syncUpdatedAt: string;
  createdAt: string;
}

export interface CancelPlaceholderResponse {
  deleted: boolean;
  commitId: string;
  restoredHeadId?: string | null;
}

export type EdgeMirrorMode = 'standalone' | 'primary' | 'edge_mirror';

export type MirrorUploadMode = 'placeholder_first' | 'direct';

export type MirrorSyncMode = 'manual' | 'scheduled';

export interface MirrorPinTarget {
  assetId: string;
  branchName?: string;
  label?: string;
}

export interface SkillSyncTarget {
  client: SkillCliTarget;
  dir: string;
  enabled: boolean;
}

export interface EdgeMirrorConfig {
  nodeId: string;
  nodeName: string;
  mode: EdgeMirrorMode;
  enabled: boolean;
  remoteUrl: string;
  remoteToken: string;
  remoteTokenSet?: boolean;
  remoteTokenMask?: string;
  clearRemoteToken?: boolean;
  effectiveRemoteUrl?: string;
  inheritedRemoteTokenSet?: boolean;
  remoteSessionActive?: boolean;
  cfAccessClientId?: string;
  cfAccessClientSecret?: string;
  hasCfAccessSecret?: boolean;
  cfAccessClientSecretMask?: string;
  cfAccessConfigured?: boolean;
  clearCfAccessSecret?: boolean;
  syncIntervalMins: number;
  maxCacheBytes: number;
  autoHydrateOnDemand: boolean;
  syncSkills: boolean;
  syncThumbnails: boolean;
  syncGlbPreviews: boolean;
  syncReferences: boolean;
  pinnedAssetIds: string[];
  pinnedCharacters?: string[];
  pinnedBranches: string[];
  // Optional UI workflow preferences
  uploadMode?: MirrorUploadMode;
  syncMode?: MirrorSyncMode;
  skillSyncTargets?: SkillSyncTarget[];
  pinnedTargets?: MirrorPinTarget[];
}

export interface MirrorSkillSyncSummary {
  totalSkills: number;
  lastPushed: number;
  lastPulled: number;
}

export interface MirrorLogEntry {
  timestamp: string;
  level: string;
  message: string;
}

export interface EdgeLocalEnvInfo {
  vaultRoot: string;
  vaultRootExists: boolean;
  workspaceRoot: string;
  workspaceRootExists: boolean;
  blenderPath: string;
  blenderExists: boolean;
  pmxEditorPath: string;
  pmxEditorExists: boolean;
  mdPath: string;
  mdExists: boolean;
  pythonPath: string;
  pythonExists: boolean;
  autoSafetyBackup: boolean;
  autoGenerateThumbnails: boolean;
}

export interface DetectedSoftwarePaths {
  blenderPath?: string | null;
  pmxEditorPath?: string | null;
  mdPath?: string | null;
  pythonPath?: string | null;
}

export interface KnownMirrorNode {
  nodeId: string;
  nodeName: string;
  mode: string;
  platform?: string;
  arch?: string;
  version?: string;
  lastSeenAt: string;
  lastSyncAt?: string | null;
  lastAction?: string | null;
  cacheBytes?: number | null;
  pendingPlaceholders?: number | null;
  online: boolean;
  isSelf?: boolean;
}

export interface EdgeMirrorStatus {
  nodeId: string;
  nodeName: string;
  mode: EdgeMirrorMode;
  enabled: boolean;
  running: boolean;
  remoteUrl: string;
  syncIntervalMins: number;
  lastSyncAt?: string | null;
  lastSyncOk?: boolean | null;
  lastSyncError?: string | null;
  nextSyncAt?: string | null;
  pendingPlaceholders: number;
  remoteStubs: number;
  cachedBlobs: number;
  cacheBytes: number;
  maxCacheBytes: number;
  pinnedCount: number;
  vaultRoot?: string;
  workspaceRoot?: string;
  runtimeMode?: string;
  skillTargetDirs?: string[];
  localEnv?: EdgeLocalEnvInfo;
  skillSyncSummary: MirrorSkillSyncSummary;
  recentLog: MirrorLogEntry[];
  knownNodes?: KnownMirrorNode[];
}

export interface MirrorSyncRequest {
  direction?: 'both' | 'push' | 'pull';
  includeSkills?: boolean;
  hydratePinned?: boolean;
}

export interface MirrorSyncResult {
  ok?: boolean;
  direction?: string;
  pulledCommits?: number;
  pushedCommits?: number;
  hydratedCommits?: number;
  hydratedReferences?: number;
  cachedReferenceBlobs?: number;
  pulledSkills?: number;
  pushedSkills?: number;
  materializedSkills?: number;
  materializedDirs?: string[];
  message?: string;
  status?: EdgeMirrorStatus;
}

export interface MirrorHydrateResult {
  commitId: string;
  hydratedFiles: number;
  downloadedBlobs: number;
  downloadedChunks: number;
  downloadedBytes: number;
  syncState: CommitSyncState;
}

export interface MirrorEvictRequest {
  targetBytes?: number;
  dryRun?: boolean;
}

export interface MirrorEvictResult {
  dryRun: boolean;
  evictedBlobs: number;
  evictedChunks: number;
  demotedCommits: number;
  freedBytes: number;
  remainingCacheBytes: number;
}

export interface PinCacheRequest {
  action: 'pin' | 'unpin';
  characterNames?: string[];
  assetIds?: string[];
  commitIds?: string[];
  label?: string;
  hydrateNow?: boolean;
}

export interface PinCacheResponse {
  ok: boolean;
  action: 'pin' | 'unpin';
  pinnedAssetIds: string[];
  pinnedCharacters: string[];
  queued: boolean;
  taskId?: string | null;
  message: string;
}

export interface McpToolDescriptor {
  name: string;
  description: string;
  inputSchema?: Record<string, unknown>;
}

// =============================================================================
// Client Releases & NAS Latency / Bandwidth Speedtest
// =============================================================================

export interface ClientReleaseLocalFile {
  fileName: string;
  sizeBytes: number;
  updatedAt?: string | null;
  downloadUrl: string;
  platform?: string;
  kind?: string;
  sha256?: string | null;
}

export interface ClientReleaseGithubAsset {
  name: string;
  sizeBytes: number;
  downloadUrl: string;
  contentType?: string | null;
  downloadCount?: number | null;
}

export interface ClientReleaseGithubInfo {
  tagName: string;
  name: string;
  publishedAt?: string | null;
  htmlUrl: string;
  body?: string | null;
  prerelease?: boolean;
  assets: ClientReleaseGithubAsset[];
}

export interface ClientReleasesResponse {
  serverVersion: string;
  repo: string;
  githubReleasesPageUrl: string;
  recommendedDownloadUrl?: string | null;
  recommendedSource?: string | null;
  localReleasesDir?: string | null;
  localFiles: ClientReleaseLocalFile[];
  githubRelease?: ClientReleaseGithubInfo | null;
  githubError?: string | null;
  cachedAt?: string | null;
}

export type NasSpeedtestNetworkTier = 'lan' | 'good' | 'remote_slow';

export interface NasSpeedtestRequest {
  remoteUrl?: string;
  apiToken?: string;
  cfAccessClientId?: string;
  cfAccessClientSecret?: string;
  probeCount?: number;
  downloadBytes?: number;
  uploadBytes?: number;
}

export interface NasSpeedtestResult {
  ok: boolean;
  targetUrl: string;
  latencySupported?: boolean;
  bandwidthSupported?: boolean;
  minMs: number;
  avgMs: number;
  maxMs: number;
  jitterMs: number;
  samplesMs: number[];
  downloadBytes?: number | null;
  downloadElapsedMs?: number | null;
  downloadMbps?: number | null;
  downloadMbytesPerSec?: number | null;
  uploadBytes?: number | null;
  uploadElapsedMs?: number | null;
  uploadMbps?: number | null;
  uploadMbytesPerSec?: number | null;
  networkTier: NasSpeedtestNetworkTier;
  recommendedUploadMode: MirrorUploadMode;
  note?: string | null;
  error?: string | null;
}

// =============================================================================
// Windows Desktop Client In-Place Self-Upgrade
// =============================================================================

export type DesktopUpdateSourcePreference = 'auto' | 'nas' | 'github';

export type DesktopUpdateInstallMode =
  | 'installed_nsis'
  | 'portable'
  | 'installed_system'
  | 'dev';

export type DesktopUpdateStage =
  | 'idle'
  | 'checking'
  | 'downloading'
  | 'verifying'
  | 'extracting'
  | 'installing'
  | 'restarting'
  | 'error';

export interface DesktopUpdateAssetInfo {
  name: string;
  kind: string;
  sizeBytes: number;
  downloadUrl: string;
  sha256?: string | null;
  source: 'nas' | 'github' | string;
}

export interface DesktopUpdateCheckResult {
  currentVersion: string;
  currentCommit: string;
  currentCommitFull: string;
  currentBuildTime: string;
  installMode: DesktopUpdateInstallMode | string;
  exePath: string;
  canSelfUpdate: boolean;
  cannotUpdateReason?: string | null;
  updateAvailable: boolean;
  latestVersion?: string | null;
  latestTag?: string | null;
  latestCommit?: string | null;
  latestCommitFull?: string | null;
  publishedAt?: string | null;
  releaseNotes?: string | null;
  releasePageUrl: string;
  selectedAsset?: DesktopUpdateAssetInfo | null;
  checksumVerifiedSource?: string | null;
  sourceUsed: 'nas' | 'github' | 'none' | string;
  checkedAt: string;
  error?: string | null;
}

export interface DesktopUpdateProgress {
  stage: DesktopUpdateStage;
  message: string;
  downloadedBytes: number;
  totalBytes?: number | null;
  percent?: number | null;
  targetAssetName?: string | null;
  targetCommit?: string | null;
  error?: string | null;
  updatedAt: string;
}

export interface DesktopUpdateStartRequest {
  preferSource?: DesktopUpdateSourcePreference;
  allowSameVersionReinstall?: boolean;
}

// =============================================================================
// Live Upload/Download Speed & Task Progress Hub
// =============================================================================

export type TransferDirection = 'upload' | 'download' | 'sync' | 'task';

export type TransferTaskStatus = 'running' | 'succeeded' | 'failed' | 'cancelled';

export interface TransferTaskItem {
  id: string;
  kind: string;
  title: string;
  direction: TransferDirection;
  status: TransferTaskStatus;
  stage: string;
  message: string;
  progress: number;
  transferredBytes: number;
  totalBytes?: number | null;
  uploadBytesPerSec: number;
  downloadBytesPerSec: number;
  etaSeconds?: number | null;
  completedItems?: number | null;
  totalItems?: number | null;
  startedAt: string;
  updatedAt: string;
  cancellable: boolean;
  jobId?: string | null;
}

export interface LiveTransferStatus {
  uploadBytesPerSec: number;
  downloadBytesPerSec: number;
  activeCount: number;
  tasks: TransferTaskItem[];
  serverTime: string;
}

// =============================================================================
// PE & Blender Tool/Plugin Vault Alignment
// =============================================================================

export type ToolBundleKind =
  | 'pmxeditor_full'
  | 'pmxeditor_plugins'
  | 'blender_addons'
  | 'custom_tool';

export interface ToolBundleSummary {
  slug: string;
  name: string;
  kind: ToolBundleKind | string;
  targetApp: string;
  targetVersion: string;
  description: string;
  currentRevisionId?: string | null;
  currentRevisionNo: number;
  contentHash: string;
  fileCount: number;
  totalBytes: number;
  sourceNode: string;
  defaultInstallSubdir: string;
  metadata?: Record<string, unknown>;
  createdAt: string;
  updatedAt: string;
  deletedAt?: string | null;
}

export interface ToolBundleRevision {
  id: string;
  bundleSlug: string;
  revisionNo: number;
  parentRevisionId?: string | null;
  contentHash: string;
  changelog: string;
  sourceNode: string;
  fileCount: number;
  totalBytes: number;
  createdAt: string;
}

export interface ToolBundleFileEntry {
  relPath: string;
  blake3Hash: string;
  rawSize: number;
  isExecutable: boolean;
}

export interface ToolBundleDetail {
  bundle: ToolBundleSummary;
  files: ToolBundleFileEntry[];
  revisions: ToolBundleRevision[];
}

export interface LocalPmxEditorSource {
  detected: boolean;
  exePath: string;
  rootDir: string;
  hasPluginDir: boolean;
  hasDataDir: boolean;
  hasPmxAgent: boolean;
  pluginCount: number;
  estimatedFullFiles: number;
  estimatedPluginFiles: number;
}

export interface LocalBlenderAddonItem {
  name: string;
  relPath: string; // e.g. 'scripts/addons/blender_mcp.py' or 'extensions/user_default/blender_mmd_tool'
  isDir: boolean;
  kind: 'addon' | 'extension';
}

export interface LocalBlenderVersionSource {
  version: string; // e.g. '5.3'
  baseDir: string;
  addonsDir: string;
  addonsExists: boolean;
  addonItems: LocalBlenderAddonItem[];
  extensionsDir: string;
  extensionsExists: boolean;
  extensionItems: LocalBlenderAddonItem[];
  configDir: string;
  hasUserpref: boolean;
  hasStartup: boolean;
  isPortable?: boolean;
  configDirExists?: boolean;
}

export interface LocalToolDiscoveryResult {
  pmxEditor: LocalPmxEditorSource;
  blenderVersions: LocalBlenderVersionSource[];
  platform: string;
  defaultBlenderConfigRoot?: string;
  configuredBlenderExe?: string;
}

export interface PackUploadToolRequest {
  slug: string;
  name: string;
  kind: ToolBundleKind;
  targetApp: string;
  targetVersion?: string;
  description?: string;
  changelog?: string;
  sourceDir: string;
  selectedItems?: string[];
  includeBlenderConfig?: boolean;
  pushToNas?: boolean;
}

export interface PackUploadToolResult {
  ok: boolean;
  localBundle: ToolBundleDetail;
  remoteSynced: boolean;
  remoteError?: string | null;
  uploadedBlobs: number;
  skippedBlobs: number;
  uploadedBytes: number;
  message: string;
  previousRevisionNo?: number | null;
  isUpdate?: boolean;
  packedArchiveBytes?: number;
  packedBatchCount?: number;
}

export interface CancelTransferTaskResponse {
  ok: boolean;
  cancelled: boolean;
  taskId: string;
}

export interface ToolAlignRequest {
  slug: string;
  revisionNo?: number;
  targetDir: string;
  source?: 'auto' | 'nas' | 'local';
  exactMirror?: boolean;
  backupBeforeOverwrite?: boolean;
}

export interface ToolAlignPreview {
  slug: string;
  revisionNo: number;
  targetDir: string;
  targetExists: boolean;
  toAddCount: number;
  toAddBytes: number;
  toUpdateCount: number;
  toUpdateBytes: number;
  unchangedCount: number;
  localOnlyCount: number;
  sampleAdd: string[];
  sampleUpdate: string[];
  sampleLocalOnly: string[];
  sourceUsed: 'nas' | 'local';
}

export interface ToolAlignApplyResult {
  ok: boolean;
  slug: string;
  revisionNo: number;
  targetDir: string;
  addedFiles: number;
  updatedFiles: number;
  unchangedFiles: number;
  removedFiles: number;
  downloadedBlobs: number;
  downloadedBytes: number;
  backupDir?: string | null;
  autoConfiguredExePath?: string | null;
  message: string;
}
