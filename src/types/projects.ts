export type ProjectStatus =
  | 'planning'
  | 'in_progress'
  | 'rendering'
  | 'completed'
  | 'archived';

export type ProjectRefKind = 'branch' | 'tag';

export type ProjectRefTargetType =
  | 'asset'
  | 'version'
  | 'tool_bundle'
  | 'reference_set'
  | 'external';

export type ProjectDependencyStatus =
  | 'ok'
  | 'outdated'
  | 'missing_metadata'
  | 'not_hydrated'
  | 'external';

export interface ProjectSummary {
  slug: string;
  name: string;
  projectType: string;
  status: ProjectStatus | string;
  description: string;
  tags: string[];
  localDir: string;
  coverPath: string;
  activeBranch?: string;
  currentRevisionId?: string | null;
  currentRevisionNo: number;
  contentHash: string;
  fileCount: number;
  totalBytes: number;
  referenceCount: number;
  sourceNode: string;
  metadata: Record<string, unknown>;
  createdAt: string;
  updatedAt: string;
  deletedAt?: string | null;
}

export interface ProjectRevision {
  id: string;
  projectSlug: string;
  revisionNo: number;
  parentRevisionId?: string | null;
  branchName?: string;
  versionLabel?: string;
  isRelease?: boolean;
  referencesSnapshotJson?: string;
  branches?: string[];
  tags?: string[];
  contentHash: string;
  changelog: string;
  sourceNode: string;
  fileCount: number;
  totalBytes: number;
  changedFilesJson: string;
  createdAt: string;
}

export interface ProjectRefRecord {
  id: string;
  projectSlug: string;
  kind: ProjectRefKind | string;
  name: string;
  targetRevisionId: string;
  targetRevisionNo: number;
  isProtected: boolean;
  createdAt: string;
  updatedAt: string;
}

export interface ProjectFileEntry {
  relPath: string;
  blake3Hash: string;
  rawSize: number;
  fileRole: string;
  isExecutable: boolean;
}

export interface ProjectReferenceRecord {
  id: string;
  projectSlug: string;
  refKind: string;
  roleLabel: string;
  targetType: ProjectRefTargetType | string;
  targetId: string;
  targetCommitId: string;
  targetBranch: string;
  displayName: string;
  notes: string;
  required: boolean;
  createdAt: string;
  updatedAt: string;
}

export interface ProjectDetail {
  project: ProjectSummary;
  files: ProjectFileEntry[];
  revisions: ProjectRevision[];
  references: ProjectReferenceRecord[];
  refs?: ProjectRefRecord[];
  viewedRevisionNo?: number | null;
  viewedReferences?: ProjectReferenceRecord[];
}

export interface ProjectListResponse {
  projects: ProjectSummary[];
  total: number;
}

export interface UpsertProjectMetaInput {
  slug: string;
  name: string;
  projectType?: string;
  status?: ProjectStatus | string;
  description?: string;
  tags?: string[];
  localDir?: string;
  coverPath?: string;
  sourceNode?: string;
  metadata?: Record<string, unknown>;
}

export interface UpsertProjectReferenceInput {
  id?: string;
  projectSlug?: string;
  refKind: string;
  roleLabel?: string;
  targetType: ProjectRefTargetType | string;
  targetId?: string;
  targetCommitId?: string;
  targetBranch?: string;
  displayName?: string;
  notes?: string;
  required?: boolean;
}

export interface UpsertProjectReferenceResponse {
  ok: boolean;
  reference: ProjectReferenceRecord;
  project: ProjectDetail;
}

export interface DeleteProjectResponse {
  ok: boolean;
  slug: string;
}

export interface DeleteProjectReferenceResponse {
  ok: boolean;
  slug: string;
  refId: string;
}

export interface ProjectReferenceCheckItem {
  refId: string;
  refKind: string;
  roleLabel: string;
  targetType: ProjectRefTargetType | string;
  targetId: string;
  targetCommitId: string;
  targetBranch: string;
  displayName: string;
  required: boolean;
  status: ProjectDependencyStatus | string;
  message: string;
  resolvedName?: string | null;
  latestCommitId?: string | null;
  latestRevisionNo?: number | null;
  missingBlobCount: number;
}

export interface ProjectDependencyReport {
  projectSlug: string;
  totalRefs: number;
  okCount: number;
  outdatedCount: number;
  missingCount: number;
  notHydratedCount: number;
  externalCount: number;
  items: ProjectReferenceCheckItem[];
}

export interface PackUploadProjectRequest {
  slug: string;
  name: string;
  projectType?: string;
  status?: ProjectStatus | string;
  description?: string;
  tags?: string[];
  sourceDir: string;
  coverPath?: string;
  changelog?: string;
  pushToNas?: boolean;
  branchName?: string;
  parentRevisionNo?: number;
  versionLabel?: string;
  isRelease?: boolean;
  forceNewRevision?: boolean;
}

export interface PackUploadProjectResult {
  ok: boolean;
  localProject: ProjectDetail;
  remoteSynced: boolean;
  remoteError?: string | null;
  uploadedBlobs: number;
  skippedBlobs: number;
  uploadedBytes: number;
  previousRevisionNo?: number | null;
  isUpdate?: boolean;
  packedArchiveBytes?: number;
  packedBatchCount?: number;
  message: string;
}

export interface ProjectRestoreRequest {
  slug: string;
  revisionNo?: number;
  targetDir: string;
  source?: 'auto' | 'nas' | 'local';
  exactMirror?: boolean;
  backupBeforeOverwrite?: boolean;
}

export interface ProjectRestorePreview {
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
  sourceUsed: string;
}

export interface ProjectRestoreApplyResult {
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
  message: string;
}

export interface CreateProjectRefInput {
  kind: ProjectRefKind;
  name: string;
  targetRevisionNo: number;
  force?: boolean;
}

export interface UpdateProjectRevisionInput {
  versionLabel?: string;
  changelog?: string;
  isRelease?: boolean;
}

export interface RollbackProjectRevisionInput {
  targetRevisionNo: number;
  branchName?: string;
  restoreReferences?: boolean;
  changelog?: string;
  versionLabel?: string;
}

export interface PruneProjectRevisionsInput {
  revisionNos?: number[];
  keepLatestPerBranch?: number;
}

export interface PruneProjectRevisionsResult {
  ok: boolean;
  slug: string;
  deletedRevisionNos: number[];
  skippedProtected: string[];
  freedBlobCandidates: number;
}

export interface ProjectFileDiffItem {
  relPath: string;
  fileRole: string;
  oldHash?: string | null;
  newHash?: string | null;
  oldSize?: number | null;
  newSize?: number | null;
  sizeDelta: number;
}

export interface ProjectRefDiffItem {
  key: string;
  refKind: string;
  displayName: string;
  roleLabel: string;
  change: 'added' | 'modified' | 'removed' | string;
  oldTarget?: string | null;
  newTarget?: string | null;
  oldCommit?: string | null;
  newCommit?: string | null;
  oldBranch?: string | null;
  newBranch?: string | null;
}

export interface ProjectRevisionDiff {
  projectSlug: string;
  fromRevisionNo: number;
  toRevisionNo: number;
  fromBranch: string;
  toBranch: string;
  fromLabel: string;
  toLabel: string;
  addedFiles: ProjectFileDiffItem[];
  modifiedFiles: ProjectFileDiffItem[];
  removedFiles: ProjectFileDiffItem[];
  unchangedCount: number;
  totalSizeDelta: number;
  refDiffs: ProjectRefDiffItem[];
}
