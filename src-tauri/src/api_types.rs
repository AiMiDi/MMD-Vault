use serde::{Deserialize, Serialize};
use vault_core::{Character, FileRole, Skin, Variant, VaultStats, Version, VersionFile};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanWorkspaceRequest {
    pub workspace_root: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanSummaryResponse {
    pub characters_found: u64,
    pub skins_found: u64,
    pub variants_found: u64,
    pub new_variants: u64,
    pub updated_variants: u64,
    pub save_points_detected: u64,
    pub files_indexed: u64,
    pub duration_ms: u64,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntryDto {
    pub id: String,
    pub version_id: Option<String>,
    pub rel_path: String,
    pub abs_source_path: Option<String>,
    pub role: FileRole,
    pub blake3_hash: Option<String>,
    pub raw_size: u64,
    pub stored_size: u64,
    pub mtime: Option<String>,
}

impl From<VersionFile> for FileEntryDto {
    fn from(vf: VersionFile) -> Self {
        let mtime_iso = if vf.mtime > 0 {
            chrono::DateTime::from_timestamp(vf.mtime, 0).map(|dt| dt.to_rfc3339())
        } else {
            None
        };
        Self {
            id: vf.id,
            version_id: Some(vf.version_id),
            rel_path: vf.rel_path,
            abs_source_path: if vf.abs_source_path.is_empty() {
                None
            } else {
                Some(vf.abs_source_path)
            },
            role: vf.role,
            blake3_hash: Some(vf.blake3_hash),
            raw_size: vf.raw_size,
            stored_size: vf.stored_size,
            mtime: mtime_iso,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateVersionHttpRequest {
    pub version_label: Option<String>,
    pub branch_name: Option<String>,
    pub message: Option<String>,
    pub is_release: Option<bool>,
    pub parent_version_id: Option<String>,
    #[serde(default)]
    pub auto_propagate_dependents: Option<bool>,
    #[serde(default)]
    pub auto_index_parts: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreVersionHttpRequest {
    pub create_safety_backup: Option<bool>,
    pub target_dir: Option<String>,
    pub backup_message: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetReleaseHttpRequest {
    pub is_release: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareVersionsRequest {
    pub from_version_id: String,
    pub to_version_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDiffEntryDto {
    pub rel_path: String,
    pub role: FileRole,
    pub status: &'static str,
    pub before_size: Option<u64>,
    pub after_size: Option<u64>,
    pub before_hash: Option<String>,
    pub after_hash: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDiffSummaryDto {
    pub added: u64,
    pub removed: u64,
    pub modified: u64,
    pub unchanged: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextureItemDto {
    pub rel_path: String,
    pub abs_source_path: Option<String>,
    pub blake3_hash: Option<String>,
    pub raw_size: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub format: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSavePointsResponse {
    pub imported_count: u64,
    pub skipped_count: u64,
    pub versions: Vec<Version>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchExternalRequest {
    pub app: String,
    #[serde(alias = "filePath")]
    pub target_path: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchExternalResponse {
    pub launched: bool,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportReleaseHttpRequest {
    pub output_dir: Option<String>,
    pub include_readme: Option<bool>,
    pub as_zip: Option<bool>,
    pub include_blend: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportReleaseResponse {
    pub output_path: String,
    pub file_count: u64,
    pub total_bytes: u64,
    pub is_zip: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultVerifyResponse {
    pub ok: bool,
    pub checked_blobs: u64,
    pub valid_blobs: u64,
    pub corrupted_blobs: Vec<String>,
    pub missing_blobs: Vec<String>,
    pub unreferenced_blobs: u64,
    pub total_bytes_verified: u64,
    pub stats: VaultStats,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateThumbnailsRequest {
    pub variant_id: Option<String>,
    pub mode: Option<String>,
    pub force: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateThumbnailsResponse {
    pub generated: u64,
    pub skipped: u64,
    pub failed: u64,
    pub updated_variants: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthResponse {
    pub ok: bool,
    pub version: String,
    pub platform: String,
    pub arch: String,
    pub mode: String,
    pub can_launch_desktop_apps: bool,
    pub auth_required: bool,
    pub vault_root: String,
    pub workspace_root: String,
}

// -----------------------------------------------------------------------------
// Git-style Deduplicated NAS Sync DTOs
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlobCheckRequest {
    pub hashes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlobCheckResponse {
    pub existing: Vec<String>,
    pub missing: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PutBlobResponse {
    pub blake3_hash: String,
    pub raw_size: u64,
    pub stored_size: u64,
    pub existed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionBundleResponse {
    pub character: Character,
    pub skin: Skin,
    pub variant: Variant,
    pub version: Version,
    pub files: Vec<VersionFile>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncTestRequest {
    pub remote_url: Option<String>,
    pub api_token: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncTestResponse {
    pub ok: bool,
    pub latency_ms: u64,
    pub remote_stats: Option<VaultStats>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPushRequest {
    pub version_id: String,
    pub remote_url: Option<String>,
    pub api_token: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartAsyncPushResponse {
    pub job_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPushResponse {
    pub version_id: String,
    pub total_files: u64,
    pub uploaded_blobs: u64,
    pub skipped_blobs: u64,
    pub uploaded_bytes: u64,
    pub saved_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPullRequest {
    pub remote_version_id: String,
    pub remote_url: Option<String>,
    pub api_token: Option<String>,
    pub target_dir: Option<String>,
    #[serde(default = "default_true_bool")]
    pub create_safety_backup: bool,
}

fn default_true_bool() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPullResponse {
    pub version_id: String,
    pub variant_id: String,
    pub downloaded_blobs: u64,
    pub skipped_blobs: u64,
    pub restored_files: u64,
    pub target_dir: Option<String>,
    pub safety_backup_version_id: Option<String>,
}

// -----------------------------------------------------------------------------
// Variant Organization & Thumbnail Upload DTOs
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateVariantHttpRequest {
    pub name: Option<String>,
    pub character_name: Option<String>,
    pub skin_name: Option<String>,
    pub work_dir: Option<String>,
    pub tags: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadThumbnailResponse {
    pub variant_id: String,
    pub slot: u8,
    pub thumbnail_path: String,
    pub preview_images: Vec<String>,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteThumbnailResponse {
    pub deleted: bool,
    pub variant_id: String,
    pub slot: u8,
    pub preview_images: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteVariantResponse {
    pub deleted: bool,
    pub variant_id: String,
    #[serde(default)]
    pub reclaimed_bytes: u64,
    #[serde(default)]
    pub removed_blobs: u64,
    #[serde(default)]
    pub removed_chunks: u64,
}

// -----------------------------------------------------------------------------
// M1 / M2 /api/v2 HTTP & IPC DTOs
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilitiesV2Response {
    pub api_version: u32,
    pub storage_layouts: Vec<String>,
    pub supports_branch_graph: bool,
    pub supports_merge: bool,
    pub supports_range_download: bool,
    pub supports_zip64: bool,
    pub workspace_write: bool,
    pub chunked_read: bool,
    pub chunked_write: bool,
    pub mmd_analysis: String,
    pub supports_parts_index: bool,
    pub supports_media_studio: bool,
    pub supports_3d_preview: bool,
    #[serde(default)]
    pub client_preview_only: bool,
    pub supports_outfit_assembly: bool,
    pub supports_blend_assembly: bool,
    pub supports_references: bool,
    #[serde(default)]
    pub supports_history_prune: bool,
    #[serde(default)]
    pub supports_commit_verify: bool,
    #[serde(default)]
    pub supports_branch_compose: bool,
    pub can_launch_desktop_apps: bool,
    pub mode: String,
    pub platform: String,
    pub arch: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitVerifyV2Request {
    pub mode: Option<String>,
    pub concurrency: Option<usize>,
    pub only_paths: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateRefV2Request {
    pub kind: String, // "branch" | "tag"
    pub name: String,
    pub from_commit_id: String,
    #[serde(default)]
    pub is_protected: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteRefV2Response {
    pub deleted: bool,
    pub asset_id: String,
    pub kind: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateCommitV2HttpRequest {
    #[serde(default = "default_main_branch_req")]
    pub branch_name: String,
    pub expected_head_id: Option<String>,
    pub idempotency_key: Option<String>,
    #[serde(default)]
    pub message: String,
    pub version_label: Option<String>,
    #[serde(default)]
    pub is_release: bool,
    pub include_paths: Option<Vec<String>>,
    pub source_dir: Option<String>,
    #[serde(default)]
    pub auto_propagate_dependents: Option<bool>,
    #[serde(default)]
    pub auto_index_parts: Option<bool>,
}

fn default_main_branch_req() -> String {
    "main".to_string()
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergePreviewV2Request {
    pub asset_id: String,
    pub source_ref_or_commit: String,
    pub target_branch: String,
}

// -----------------------------------------------------------------------------
// M3 / M3G Chunk, Storage Stats, Estimate & GC HTTP DTOs
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChunkCheckRequest {
    pub hashes: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChunkCheckResponse {
    pub existing: Vec<String>,
    pub missing: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PutChunkResponse {
    pub chunk_hash: String,
    pub raw_size: u64,
    pub stored_size: u64,
    pub codec: String,
    pub existed: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GcV2HttpRequest {
    #[serde(default = "default_true_gc")]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteVersionsV2HttpRequest {
    #[serde(default)]
    pub version_ids: Vec<String>,
    #[serde(default = "default_true_gc")]
    pub dry_run: bool,
    #[serde(default)]
    pub skip_protected: bool,
    #[serde(default = "default_true_gc")]
    pub run_gc: bool,
}

fn default_true_gc() -> bool {
    true
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageCharacterBreakdownDto {
    pub character_id: String,
    pub character_name: String,
    pub variant_count: u64,
    pub version_count: u64,
    pub file_count: u64,
    pub logical_bytes: u64,
    pub unique_bytes: u64,
    pub unique_file_bytes: u64,
    pub stored_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageStatsHttpResponse {
    pub total_logical_bytes: u64,
    pub per_character_unique_sum_bytes: u64,
    pub per_character_unique_bytes: u64,
    pub global_unique_file_bytes: u64,
    pub cross_character_saved_bytes: u64,
    pub global_unique_chunk_bytes: u64,
    pub global_unique_chunk_raw_bytes: u64,
    pub compressed_payload_bytes: u64,
    pub whole_blob_stored_bytes: u64,
    pub chunked_stored_bytes: u64,
    pub db_and_index_bytes: u64,
    pub db_bytes: u64,
    pub cache_bytes: u64,
    pub exports_bytes: u64,
    pub workspace_copies_bytes: u64,
    pub total_vault_disk_bytes: u64,
    pub total_files: u64,
    pub unique_files: u64,
    pub total_chunks: u64,
    pub unique_chunks: u64,
    pub whole_blob_files: u64,
    pub chunked_files: u64,
    pub dedup_ratio: f64,
    pub per_character: Vec<StorageCharacterBreakdownDto>,
    pub per_character_breakdown: Vec<StorageCharacterBreakdownDto>,
    pub measured_at: String,
    pub note: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageEstimateHttpRequest {
    #[serde(default)]
    pub files: Vec<vault_core::StorageEstimateFileInput>,
    #[serde(default)]
    pub commit_ids: Vec<String>,
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub hashes: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageEstimateHttpResponse {
    pub file_count: u64,
    pub logical_bytes: u64,
    pub estimated_new_bytes: u64,
    pub dedup_ratio: f64,
    pub total_logical_bytes: u64,
    pub already_stored_bytes: u64,
    pub new_bytes_to_upload: u64,
    pub already_existing_files: u64,
    pub missing_files: u64,
    pub already_existing_chunks: u64,
    pub missing_chunks: u64,
}

// -----------------------------------------------------------------------------
// Custom Library Groups / Categories (#108)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteCategoryHttpResponse {
    pub deleted: bool,
    pub category_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetAssetCategoriesHttpResponse {
    pub asset_id: String,
    pub category_ids: Vec<String>,
    pub asset_kind: String,
    pub asset: vault_core::AssetRecord,
}
