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
  createdAt: string;
  updatedAt: string;
  deletedAt?: string | null;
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
}

export interface SkillBudgetSummary {
  scope: string;
  fileByteLimit: number;
  aggregateTokenLimit: number;
  warnRatio: number;
  totalBytes: number;
  totalEstimatedTokens: number;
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
  pinnedAssetIds: string[];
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
  skillSyncSummary: MirrorSkillSyncSummary;
  recentLog: MirrorLogEntry[];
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
  pulledSkills?: number;
  pushedSkills?: number;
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
