use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FileRole {
    Blend,
    Pmx,
    Texture,
    Md,
    Vmd,
    Thumbnail,
    Other,
}

impl FileRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            FileRole::Blend => "blend",
            FileRole::Pmx => "pmx",
            FileRole::Texture => "texture",
            FileRole::Md => "md",
            FileRole::Vmd => "vmd",
            FileRole::Thumbnail => "thumbnail",
            FileRole::Other => "other",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "blend" => FileRole::Blend,
            "pmx" => FileRole::Pmx,
            "texture" => FileRole::Texture,
            "md" => FileRole::Md,
            "vmd" => FileRole::Vmd,
            "thumbnail" => FileRole::Thumbnail,
            _ => FileRole::Other,
        }
    }

    /// Classifies a file path into a FileRole based on extension and filename heuristics.
    pub fn classify_path(path: &Path) -> Self {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();

        match ext.as_str() {
            "blend" | "blend1" => FileRole::Blend,
            "pmx" | "pmd" => FileRole::Pmx,
            "zprj" | "zpac" => FileRole::Md,
            "vmd" | "vpd" => FileRole::Vmd,
            "png" | "jpg" | "jpeg" | "webp" | "tga" | "dds" | "bmp" | "spa" | "sph" | "tif"
            | "tiff" | "hdr" | "exr" => {
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp")
                    && (stem.contains("preview")
                        || stem.contains("thumb")
                        || stem.contains("render")
                        || stem.contains("cover")
                        || stem.contains("预览")
                        || stem.contains("封面")
                        || stem.contains("渲染"))
                {
                    FileRole::Thumbnail
                } else {
                    FileRole::Texture
                }
            }
            _ => FileRole::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SourceType {
    Snapshot,
    Savepoints,
    Import,
}

impl SourceType {
    pub fn as_str(&self) -> &'static str {
        match self {
            SourceType::Snapshot => "snapshot",
            SourceType::Savepoints => "savepoints",
            SourceType::Import => "import",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "savepoints" => SourceType::Savepoints,
            "import" => SourceType::Import,
            _ => SourceType::Snapshot,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CompressionKind {
    Zstd,
    None,
}

impl CompressionKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            CompressionKind::Zstd => "zstd",
            CompressionKind::None => "none",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "zstd" => CompressionKind::Zstd,
            _ => CompressionKind::None,
        }
    }

    pub fn file_ext(&self) -> &'static str {
        match self {
            CompressionKind::Zstd => "zst",
            CompressionKind::None => "raw",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxQuickStats {
    pub vertex_count: u64,
    pub material_count: u64,
    pub bone_count: u64,
    pub morph_count: u64,
    pub rigid_body_count: u64,
    pub joint_count: u64,
    pub texture_count: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileRoleCounts {
    pub blend: u64,
    pub pmx: u64,
    pub texture: u64,
    pub md: u64,
    pub vmd: u64,
    pub thumbnail: u64,
    pub other: u64,
}

impl FileRoleCounts {
    pub fn increment(&mut self, role: FileRole) {
        match role {
            FileRole::Blend => self.blend += 1,
            FileRole::Pmx => self.pmx += 1,
            FileRole::Texture => self.texture += 1,
            FileRole::Md => self.md += 1,
            FileRole::Vmd => self.vmd += 1,
            FileRole::Thumbnail => self.thumbnail += 1,
            FileRole::Other => self.other += 1,
        }
    }

    pub fn total(&self) -> u64 {
        self.blend + self.pmx + self.texture + self.md + self.vmd + self.thumbnail + self.other
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Character {
    pub id: String,
    pub name: String,
    pub sort_order: i64,
    pub notes: String,
    pub cover_path: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Skin {
    pub id: String,
    pub character_id: String,
    pub name: String,
    pub description: String,
    pub sort_order: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Variant {
    pub id: String,
    pub skin_id: String,
    pub name: String,
    pub work_dir: String,
    pub active_version_id: Option<String>,
    pub thumbnail_path: Option<String>,
    #[serde(default)]
    pub secondary_thumbnail_path: Option<String>,
    pub tags: Vec<String>,
    pub pmx_stats: Option<PmxQuickStats>,
    pub file_counts: FileRoleCounts,
    pub savepoints_count: u64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VariantSummary {
    pub id: String,
    pub skin_id: String,
    pub character_id: String,
    pub character_name: String,
    pub skin_name: String,
    pub name: String,
    pub work_dir: String,
    pub active_version_id: Option<String>,
    pub current_version_label: Option<String>,
    pub is_release: bool,
    pub has_release: bool,
    pub version_count: u64,
    pub thumbnail_path: Option<String>,
    #[serde(default)]
    pub secondary_thumbnail_path: Option<String>,
    #[serde(default)]
    pub preview_images: Vec<String>,
    pub tags: Vec<String>,
    pub pmx_stats: Option<PmxQuickStats>,
    pub file_counts: FileRoleCounts,
    pub has_save_points: bool,
    pub save_points_count: u64,
    pub latest_message: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkinNode {
    pub id: String,
    pub character_id: String,
    pub name: String,
    pub description: String,
    pub sort_order: i64,
    pub variants: Vec<VariantSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterNode {
    pub id: String,
    pub name: String,
    pub sort_order: i64,
    pub notes: String,
    pub cover_path: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub skins: Vec<SkinNode>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommitSyncState {
    #[default]
    Complete,
    Placeholder,
    Uploading,
    RemoteStub,
}

impl CommitSyncState {
    pub fn as_str(&self) -> &'static str {
        match self {
            CommitSyncState::Complete => "complete",
            CommitSyncState::Placeholder => "placeholder",
            CommitSyncState::Uploading => "uploading",
            CommitSyncState::RemoteStub => "remote_stub",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "placeholder" => CommitSyncState::Placeholder,
            "uploading" => CommitSyncState::Uploading,
            "remote_stub" => CommitSyncState::RemoteStub,
            _ => CommitSyncState::Complete,
        }
    }

    pub fn is_complete(&self) -> bool {
        *self == CommitSyncState::Complete
    }

    pub fn is_incomplete(&self) -> bool {
        matches!(self, CommitSyncState::Placeholder | CommitSyncState::Uploading)
    }
}

pub type SyncState = CommitSyncState;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    pub id: String,
    pub variant_id: String,
    pub parent_version_id: Option<String>,
    pub branch_name: String,
    pub version_label: String,
    pub message: String,
    pub is_release: bool,
    pub source_type: SourceType,
    pub source_ref: Option<String>,
    pub thumbnail_path: Option<String>,
    pub total_raw_size: u64,
    pub total_stored_size: u64,
    pub file_count: u64,
    pub pmx_stats: Option<PmxQuickStats>,
    pub created_at: String,
    #[serde(default)]
    pub sync_state: CommitSyncState,
    #[serde(default)]
    pub origin_node_id: String,
    #[serde(default)]
    pub origin_node_name: String,
    #[serde(default)]
    pub uploaded_files: u64,
    #[serde(default)]
    pub total_files: u64,
    #[serde(default)]
    pub uploaded_bytes: u64,
    #[serde(default)]
    pub total_bytes: u64,
    #[serde(default)]
    pub sync_updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionFile {
    pub id: String,
    pub version_id: String,
    pub rel_path: String,
    pub abs_source_path: String,
    pub role: FileRole,
    pub blake3_hash: String,
    pub raw_size: u64,
    pub stored_size: u64,
    pub mtime: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlobRecord {
    pub blake3_hash: String,
    pub raw_size: u64,
    pub stored_size: u64,
    pub compression: CompressionKind,
    pub ref_count: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestRun {
    pub id: String,
    pub version_id: String,
    pub kind: String,
    pub status: String,
    pub summary: String,
    pub metrics: Option<serde_json::Value>,
    pub artifact_path: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultStats {
    pub total_blobs: u64,
    pub total_logical_bytes: u64,
    pub total_stored_bytes: u64,
    pub saved_bytes: u64,
    pub dedup_ratio: f64,
    pub total_characters: u64,
    pub total_skins: u64,
    pub total_variants: u64,
    pub total_versions: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryTree {
    pub characters: Vec<CharacterNode>,
    pub stats: VaultStats,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotFileInput {
    pub rel_path: String,
    pub abs_source_path: String,
    pub role: FileRole,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateVersionInput {
    pub variant_id: String,
    pub parent_version_id: Option<String>,
    pub branch_name: Option<String>,
    pub version_label: Option<String>,
    pub message: String,
    pub is_release: bool,
    pub source_type: SourceType,
    pub source_ref: Option<String>,
    pub thumbnail_path: Option<String>,
    pub pmx_stats: Option<PmxQuickStats>,
    pub files: Vec<SnapshotFileInput>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModifiedFileDiff {
    pub rel_path: String,
    pub role: FileRole,
    pub before_hash: String,
    pub after_hash: String,
    pub before_size: u64,
    pub after_size: u64,
    pub size_delta: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestDiff {
    pub from_version_id: String,
    pub to_version_id: String,
    pub added: Vec<VersionFile>,
    pub removed: Vec<VersionFile>,
    pub modified: Vec<ModifiedFileDiff>,
    pub unchanged_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreOptions {
    pub target_dir: Option<String>,
    pub create_safety_backup: bool,
    pub backup_message: Option<String>,
}

impl Default for RestoreOptions {
    fn default() -> Self {
        Self {
            target_dir: None,
            create_safety_backup: true,
            backup_message: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreReport {
    pub version_id: String,
    pub version_label: String,
    pub target_dir: String,
    pub safety_backup_version_id: Option<String>,
    pub safety_backup_label: Option<String>,
    pub restored_files: u64,
    pub restored_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CorruptedBlob {
    pub blake3_hash: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultVerifyReport {
    pub ok: bool,
    pub checked_blobs: u64,
    pub valid_blobs: u64,
    pub missing_blobs: Vec<String>,
    pub corrupted_blobs: Vec<CorruptedBlob>,
    pub total_bytes_verified: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CommitVerifyMode {
    Full,
    Fast,
}

impl Default for CommitVerifyMode {
    fn default() -> Self {
        Self::Full
    }
}

impl CommitVerifyMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            CommitVerifyMode::Full => "full",
            CommitVerifyMode::Fast => "fast",
        }
    }

    pub fn from_str_opt(raw: Option<&str>) -> Self {
        match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("fast") | Some("quick") => CommitVerifyMode::Fast,
            _ => CommitVerifyMode::Full,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CommitVerifyFileStatus {
    Ok,
    Missing,
    Corrupted,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitVerifyFileReport {
    pub file_id: String,
    pub rel_path: String,
    pub role: FileRole,
    pub expected_blake3: String,
    pub actual_blake3: Option<String>,
    pub raw_size: u64,
    pub verified_size: u64,
    pub layout_kind: LayoutKind,
    pub status: CommitVerifyFileStatus,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitVerifyReport {
    pub ok: bool,
    pub hash_verified: bool,
    pub mode: CommitVerifyMode,
    pub commit_id: String,
    pub variant_id: String,
    pub version_label: String,
    pub branch_name: String,
    pub parents: Vec<String>,
    pub message: String,
    pub manifest_digest: Option<String>,
    pub total_files: u64,
    pub verified_files: u64,
    pub missing_files: u64,
    pub corrupted_files: u64,
    pub unique_objects_checked: u64,
    pub deduplicated_reads_skipped: u64,
    pub total_bytes_verified: u64,
    pub concurrency: usize,
    pub elapsed_ms: u64,
    pub files: Vec<CommitVerifyFileReport>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GcReport {
    pub removed_blobs: u64,
    pub reclaimed_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub workspace_root: String,
    pub vault_root: String,
    pub blender_path: String,
    pub pmx_editor_path: String,
    pub md_path: String,
    pub python_path: String,
    #[serde(default = "default_true_bool")]
    pub auto_safety_backup: bool,
    #[serde(default = "default_true_bool")]
    pub auto_generate_thumbnails: bool,
    #[serde(default)]
    pub remote_vault_url: String,
    #[serde(default)]
    pub remote_api_token: String,
    #[serde(default)]
    pub auto_push_to_nas: bool,
    #[serde(default)]
    pub extra: HashMap<String, String>,
}

fn default_true_bool() -> bool {
    true
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            workspace_root: String::new(),
            vault_root: String::new(),
            blender_path: String::new(),
            pmx_editor_path: String::new(),
            md_path: String::new(),
            python_path: "python".to_string(),
            auto_safety_backup: true,
            auto_generate_thumbnails: true,
            remote_vault_url: String::new(),
            remote_api_token: String::new(),
            auto_push_to_nas: false,
            extra: HashMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncVersionFilePayload {
    pub rel_path: String,
    #[serde(default)]
    pub abs_source_path: String,
    pub role: FileRole,
    pub blake3_hash: String,
    pub raw_size: u64,
    #[serde(default)]
    pub mtime: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncReceiveVersionPayload {
    pub character_name: String,
    #[serde(default)]
    pub character_notes: String,
    pub skin_name: String,
    #[serde(default)]
    pub skin_description: String,
    pub variant_name: String,
    #[serde(default)]
    pub variant_work_dir: String,
    #[serde(default)]
    pub variant_tags: Vec<String>,
    #[serde(default)]
    pub asset_kind: Option<String>,
    #[serde(default)]
    pub thumbnail_path: Option<String>,
    pub version_id: String,
    pub parent_version_id: Option<String>,
    #[serde(default = "default_main_branch")]
    pub branch_name: String,
    pub version_label: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub is_release: bool,
    #[serde(default = "default_snapshot_source")]
    pub source_type: SourceType,
    pub source_ref: Option<String>,
    pub pmx_stats: Option<PmxQuickStats>,
    pub created_at: Option<String>,
    pub files: Vec<SyncVersionFilePayload>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateVariantInput {
    pub name: Option<String>,
    pub character_name: Option<String>,
    pub skin_name: Option<String>,
    pub work_dir: Option<String>,
    pub tags: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PruneEmptyReport {
    pub pruned_variants: u64,
    pub pruned_skins: u64,
    pub pruned_characters: u64,
}

// -----------------------------------------------------------------------------
// M1 / M2 v2 Domain Models (Assets, Categories, Refs, DAG, Merge, File Layouts)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutKind {
    WholeBlob,
    Chunked,
}

impl LayoutKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            LayoutKind::WholeBlob => "whole_blob",
            LayoutKind::Chunked => "chunked",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "chunked" => LayoutKind::Chunked,
            _ => LayoutKind::WholeBlob,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileLayoutRecord {
    pub file_hash: String,
    pub raw_size: u64,
    pub layout_kind: LayoutKind,
    pub legacy_blob_hash: Option<String>,
    pub chunker_id: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetRecord {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub legacy_variant_id: Option<String>,
    pub origin: String,
    pub status: String,
    pub workspace_id: Option<String>,
    pub character_name: Option<String>,
    pub skin_name: Option<String>,
    pub work_dir: Option<String>,
    pub thumbnail_path: Option<String>,
    #[serde(default)]
    pub secondary_thumbnail_path: Option<String>,
    #[serde(default)]
    pub preview_images: Vec<String>,
    pub tags: Vec<String>,
    pub pmx_stats: Option<PmxQuickStats>,
    pub version_count: u64,
    pub branch_count: u64,
    pub tag_count: u64,
    pub availability: String,
    #[serde(default)]
    pub category_ids: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceMetaRecord {
    pub asset_id: String,
    pub ref_type: String,
    pub character_name: String,
    #[serde(default)]
    pub skin_name: String,
    pub notes: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryRecord {
    pub id: String,
    pub parent_id: Option<String>,
    pub name: String,
    pub kind: String,
    pub color: String,
    pub icon: String,
    pub sort_order: i64,
    pub asset_count: u64,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateCategoryInput {
    pub name: String,
    pub parent_id: Option<String>,
    pub kind: Option<String>,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub sort_order: Option<i64>,
}

fn deserialize_optional_nullable<'de, D>(deserializer: D) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Some(Option::<String>::deserialize(deserializer)?))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCategoryInput {
    pub name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_nullable")]
    pub parent_id: Option<Option<String>>,
    pub kind: Option<String>,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub sort_order: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoriesListResponse {
    pub categories: Vec<CategoryRecord>,
    pub asset_categories: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub asset_kinds: HashMap<String, String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetAssetCategoriesInput {
    #[serde(default)]
    pub category_ids: Vec<String>,
    pub asset_kind: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchAssignCategoryInput {
    pub asset_ids: Vec<String>,
    pub category_id: String,
    pub mode: String, // "add" | "remove"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchAssignCategoryResponse {
    pub updated_count: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RefKind {
    Branch,
    Tag,
}

impl RefKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            RefKind::Branch => "branch",
            RefKind::Tag => "tag",
        }
    }

    pub fn from_db_str(s: &str) -> VaultResultFallback<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "branch" => Ok(RefKind::Branch),
            "tag" => Ok(RefKind::Tag),
            other => Err(format!("Invalid ref kind '{other}'; expected 'branch' or 'tag'")),
        }
    }
}

pub type VaultResultFallback<T> = Result<T, String>;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefRecord {
    pub id: String,
    pub asset_id: String,
    pub kind: RefKind,
    pub name: String,
    pub target_version_id: String,
    pub generation: i64,
    pub is_protected: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefLogRecord {
    pub id: String,
    pub asset_id: String,
    pub kind: RefKind,
    pub name: String,
    pub old_target_version_id: Option<String>,
    pub new_target_version_id: Option<String>,
    pub generation: i64,
    pub reason: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitGraphNode {
    pub id: String,
    pub asset_id: String,
    pub variant_id: String,
    pub parents: Vec<String>,
    pub branch_name: String,
    pub version_label: String,
    pub message: String,
    pub is_release: bool,
    pub source_type: SourceType,
    pub source_ref: Option<String>,
    pub thumbnail_path: Option<String>,
    pub total_raw_size: u64,
    pub total_stored_size: u64,
    pub file_count: u64,
    pub pmx_stats: Option<PmxQuickStats>,
    pub branch_pins: Vec<String>,
    pub tag_pins: Vec<String>,
    pub availability: String,
    pub created_at: String,
    #[serde(default)]
    pub sync_state: CommitSyncState,
    #[serde(default)]
    pub origin_node_id: String,
    #[serde(default)]
    pub origin_node_name: String,
    #[serde(default)]
    pub uploaded_files: u64,
    #[serde(default)]
    pub total_files: u64,
    #[serde(default)]
    pub uploaded_bytes: u64,
    #[serde(default)]
    pub total_bytes: u64,
    #[serde(default)]
    pub sync_updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetGraphResponse {
    pub asset: AssetRecord,
    pub refs: Vec<RefRecord>,
    pub commits: Vec<CommitGraphNode>,
    #[serde(default)]
    pub branch_compositions: Vec<BranchCompositionSummary>,
    #[serde(default)]
    pub dependent_branches: Vec<DependentBranchSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateCommitV2Input {
    pub asset_id: String,
    pub branch_name: String,
    pub expected_head_id: Option<String>,
    pub idempotency_key: Option<String>,
    pub version_label: Option<String>,
    pub message: String,
    pub is_release: bool,
    pub source_type: SourceType,
    pub source_ref: Option<String>,
    pub thumbnail_path: Option<String>,
    pub pmx_stats: Option<PmxQuickStats>,
    pub files: Vec<SnapshotFileInput>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateCommitV2Result {
    pub commit: CommitGraphNode,
    pub branch_ref: RefRecord,
    pub idempotent_replay: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub propagation_summary: Option<PropagateSyncResponse>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeAutoFileItem {
    pub rel_path: String,
    pub role: FileRole,
    pub action: String, // "added" | "modified" | "deleted" | "kept_ours"
    pub source: String, // "ours" | "theirs"
    pub blake3_hash: Option<String>,
    pub raw_size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeConflictItem {
    pub rel_path: String,
    pub role: FileRole,
    pub kind: String, // "both_modified" | "modify_delete" | "delete_modify" | "both_added"
    pub reason: String,
    pub base_hash: Option<String>,
    pub ours_hash: Option<String>,
    pub theirs_hash: Option<String>,
    pub ours_size: Option<u64>,
    pub theirs_size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergePreviewResponse {
    pub asset_id: String,
    pub base_commit_id: Option<String>,
    pub source_ref_or_commit: String,
    pub source_commit_id: String,
    pub source_label: String,
    pub target_branch: String,
    pub target_commit_id: String,
    pub target_head_id: String,
    pub target_label: String,
    pub can_auto_merge: bool,
    pub auto_merged_files: Vec<MergeAutoFileItem>,
    pub conflicts: Vec<MergeConflictItem>,
    pub unchanged_count: u64,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeCommitInput {
    pub asset_id: String,
    pub source_ref_or_commit: String,
    pub target_branch: String,
    pub expected_target_head_id: Option<String>,
    #[serde(default)]
    pub resolutions: HashMap<String, String>, // relPath -> "ours" | "theirs"
    pub message: Option<String>,
    pub version_label: Option<String>,
    #[serde(default)]
    pub is_release: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeCommitResult {
    pub version_id: String,
    pub version_label: String,
    pub parents: Vec<String>,
    pub target_branch: String,
    pub conflict_count: u64,
    pub commit: CommitGraphNode,
    pub branch_ref: RefRecord,
    pub base_commit_id: Option<String>,
    pub merged_file_count: u64,
    pub resolved_conflicts: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestFileEntry {
    pub file_id: String,
    pub rel_path: String,
    pub role: FileRole,
    pub blake3_hash: String,
    pub raw_size: u64,
    pub is_primary: bool,
    pub available_in_vault: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitManifestResponse {
    pub schema_version: u32,
    pub asset_id: String,
    pub commit_id: String,
    pub version_label: String,
    pub branch_name: String,
    pub message: String,
    pub is_release: bool,
    pub created_at: String,
    pub manifest_hash: String,
    pub total_raw_size: u64,
    pub file_count: u64,
    pub all_available_in_vault: bool,
    pub files: Vec<ManifestFileEntry>,
}

fn default_main_branch() -> String {
    "main".to_string()
}

fn default_snapshot_source() -> SourceType {
    SourceType::Snapshot
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncReceiveVersionResult {
    pub version_id: String,
    pub variant_id: String,
    pub synced: bool,
    pub already_existed: bool,
}

// -----------------------------------------------------------------------------
// M3 / M3G Chunked Storage, Global Dedup Stats & Root-Tracing GC Models
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChunkRecord {
    pub chunk_hash: String,
    pub raw_size: u64,
    pub stored_size: u64,
    pub codec: CompressionKind,
    pub ref_count: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChunkRef {
    pub file_hash: String,
    pub ordinal: u32,
    pub offset: u64,
    pub chunk_hash: String,
    pub raw_size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterStorageBreakdown {
    pub character_id: String,
    pub character_name: String,
    pub logical_bytes: u64,
    pub unique_file_bytes: u64,
    pub version_count: u64,
    pub file_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageStatsResponse {
    pub total_logical_bytes: u64,
    pub per_character_unique_bytes: u64,
    pub global_unique_file_bytes: u64,
    pub cross_character_saved_bytes: u64,
    pub global_unique_chunk_raw_bytes: u64,
    pub compressed_payload_bytes: u64,
    pub whole_blob_stored_bytes: u64,
    pub chunked_stored_bytes: u64,
    pub db_bytes: u64,
    pub cache_bytes: u64,
    pub exports_bytes: u64,
    pub total_vault_disk_bytes: u64,
    pub total_files: u64,
    pub unique_files: u64,
    pub unique_chunks: u64,
    pub whole_blob_files: u64,
    pub chunked_files: u64,
    pub dedup_ratio: f64,
    pub per_character_breakdown: Vec<CharacterStorageBreakdown>,
    pub note: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageEstimateFileInput {
    pub rel_path: String,
    pub blake3_hash: String,
    pub raw_size: u64,
    #[serde(default)]
    pub chunk_hashes: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageEstimateRequest {
    #[serde(default)]
    pub files: Vec<StorageEstimateFileInput>,
    #[serde(default)]
    pub commit_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageEstimateResponse {
    pub total_logical_bytes: u64,
    pub already_stored_bytes: u64,
    pub new_bytes_to_upload: u64,
    pub already_existing_files: u64,
    pub missing_files: u64,
    pub already_existing_chunks: u64,
    pub missing_chunks: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GcV2Report {
    pub dry_run: bool,
    pub root_commits: u64,
    pub reachable_commits: u64,
    pub reachable_files: u64,
    pub reachable_chunks: u64,
    #[serde(default)]
    pub candidate_versions: u64,
    #[serde(default)]
    pub removed_versions: u64,
    pub candidate_blobs: u64,
    pub candidate_chunks: u64,
    pub removed_blobs: u64,
    pub removed_chunks: u64,
    #[serde(default)]
    pub orphan_disk_files: u64,
    #[serde(default)]
    pub orphan_disk_bytes: u64,
    #[serde(default)]
    pub expired_export_files: u64,
    #[serde(default)]
    pub expired_export_bytes: u64,
    #[serde(default)]
    pub orphan_thumbnail_files: u64,
    #[serde(default)]
    pub orphan_thumbnail_bytes: u64,
    pub reclaimable_bytes: u64,
    pub reclaimed_bytes: u64,
    pub retained_reasons: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReclaimSummary {
    pub removed_blobs: u64,
    pub removed_chunks: u64,
    pub reclaimed_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteVersionsInput {
    pub asset_id: String,
    pub version_ids: Vec<String>,
    #[serde(default = "default_true_bool")]
    pub dry_run: bool,
    #[serde(default)]
    pub skip_protected: bool,
    #[serde(default = "default_true_bool")]
    pub run_gc: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionDeletionCandidate {
    pub version_id: String,
    pub version_label: String,
    pub branch_name: String,
    pub message: String,
    pub created_at: String,
    pub file_count: u64,
    pub raw_size: u64,
    pub exclusive_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtectedVersionInfo {
    pub version_id: String,
    pub version_label: String,
    pub branch_name: String,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReparentedCommitInfo {
    pub commit_id: String,
    pub version_label: String,
    pub old_parents: Vec<String>,
    pub new_parents: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteVersionsReport {
    pub asset_id: String,
    pub dry_run: bool,
    pub requested_count: u64,
    pub deletable: Vec<VersionDeletionCandidate>,
    pub protected: Vec<ProtectedVersionInfo>,
    pub deleted_version_ids: Vec<String>,
    pub reparented_commits: Vec<ReparentedCommitInfo>,
    pub estimated_reclaimable_bytes: u64,
    pub reclaimable_blobs: u64,
    pub reclaimable_chunks: u64,
    pub shared_protected_files: u64,
    pub shared_protected_chunks: u64,
    pub removed_blobs: u64,
    pub removed_chunks: u64,
    pub reclaimed_bytes: u64,
    pub remaining_versions: u64,
}

// -----------------------------------------------------------------------------
// M2W Personal P4-Style Workspace Models
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceRecord {
    pub id: String,
    pub name: String,
    pub local_root: String,
    pub vault_id: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkingCopyRecord {
    pub id: String,
    pub workspace_id: String,
    pub asset_id: String,
    pub asset_name: String,
    pub branch_name: String,
    pub base_commit_id: Option<String>,
    pub base_version_label: Option<String>,
    pub last_remote_head: Option<String>,
    pub local_dir: String,
    pub managed: bool,
    pub scope_json: String,
    pub status: String,
    pub last_verified_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileRecord {
    pub copy_id: String,
    pub rel_path: String,
    pub base_hash: Option<String>,
    pub materialized_state: String, // "materialized" | "not_fetched" | "released" | "missing_confirm"
    pub observed_hash: Option<String>,
    pub observed_size: u64,
    pub observed_mtime: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspacePendingFile {
    pub rel_path: String,
    pub role: FileRole,
    pub state: String, // "unchanged" | "added" | "modified" | "missing_confirm" | "renamed" | "untracked" | "mtime_only" | "not_fetched" | "released"
    pub materialized_state: String,
    pub base_hash: Option<String>,
    pub observed_hash: Option<String>,
    pub base_size: u64,
    pub observed_size: u64,
    pub renamed_from: Option<String>,
    pub selectable_for_commit: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShelfFileEntry {
    pub rel_path: String,
    pub role: FileRole,
    pub blake3_hash: String,
    pub raw_size: u64,
    pub change_kind: String, // "added" | "modified" | "deleted"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShelfRecord {
    pub id: String,
    pub copy_id: String,
    pub asset_id: String,
    pub base_commit_id: Option<String>,
    pub branch_name: String,
    pub name: String,
    pub message: String,
    pub files: Vec<ShelfFileEntry>,
    pub synced_to_nas: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutboxRecord {
    pub id: String,
    pub copy_id: String,
    pub asset_id: String,
    pub commit_id: String,
    pub parent_commit_id: Option<String>,
    pub branch_name: String,
    pub expected_head_id: Option<String>,
    pub idempotency_key: String,
    pub status: String, // "pending" | "pushing" | "confirmed" | "conflict" | "failed"
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub attempts: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceCopyStatusResponse {
    pub copy: WorkingCopyRecord,
    pub visible_status: String, // "nas_only" | "local_only" | "synced" | "modified" | "nas_ahead" | "conflict" | "offline"
    pub remote_head_id: Option<String>,
    pub remote_reachable: bool,
    pub local_disk_bytes: u64,
    pub releasable_bytes: u64,
    pub pending_change_count: u64,
    pub pending_outbox_count: u64,
    pub shelf_count: u64,
    pub files: Vec<WorkspacePendingFile>,
    pub outbox: Vec<OutboxRecord>,
    pub shelves: Vec<ShelfRecord>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceActionPlanItem {
    pub rel_path: String,
    pub action: String, // "write" | "overwrite" | "revert" | "release" | "skip"
    pub blake3_hash: Option<String>,
    pub raw_size: u64,
    pub reason: Option<String>,
    pub nas_verified: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceActionPlanResponse {
    pub plan_id: String,
    pub copy_id: String,
    pub action: String, // "fetch" | "switch" | "revert" | "release"
    pub target_branch: Option<String>,
    pub target_commit_id: Option<String>,
    pub can_execute: bool,
    pub nas_verified: bool,
    pub net_free_bytes: u64,
    pub bytes_to_write: u64,
    pub items: Vec<WorkspaceActionPlanItem>,
    pub skipped: Vec<WorkspaceActionPlanItem>,
    pub blocked_reasons: Vec<String>,
    pub warnings: Vec<String>,
    pub expires_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceApplyResult {
    pub plan_id: String,
    pub copy_id: String,
    pub action: String,
    pub applied_files: u64,
    pub skipped_files: u64,
    pub bytes_written: u64,
    pub net_bytes_freed: u64,
    pub new_base_commit_id: Option<String>,
    pub new_branch_name: String,
    pub status: WorkspaceCopyStatusResponse,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceRenameInput {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSubmitInput {
    #[serde(default)]
    pub selected_paths: Vec<String>,
    #[serde(default)]
    pub deleted_paths: Vec<String>,
    #[serde(default)]
    pub renamed_paths: Vec<WorkspaceRenameInput>,
    pub branch_name: Option<String>,
    #[serde(default)]
    pub message: String,
    pub version_label: Option<String>,
    #[serde(default)]
    pub is_release: bool,
    pub idempotency_key: Option<String>,
    #[serde(default = "default_true_bool")]
    pub push_to_nas: bool,
    pub remote_url: Option<String>,
    pub api_token: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSubmitResult {
    pub commit: CommitGraphNode,
    pub branch_ref: RefRecord,
    pub outbox: OutboxRecord,
    pub idempotent_replay: bool,
    pub pushed_to_nas: bool,
    pub remaining_modified_count: u64,
    pub status: WorkspaceCopyStatusResponse,
}

// -----------------------------------------------------------------------------
// M4L Cached Analysis & Compatibility Records
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedAnalysisRecord {
    pub file_hash: String,
    pub parser_build: String,
    pub schema_version: u32,
    pub format: String,
    pub status: String,
    pub result_json: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedCompatibilityRecord {
    pub pmx_hash: String,
    pub vmd_hash: String,
    pub parser_build: String,
    pub schema_version: u32,
    pub result_json: String,
    pub created_at: String,
}

// -----------------------------------------------------------------------------
// Wave 3 (M4–M9): Parts Wardrobe, Dependencies, Assembly Slots, Media Tracks, Jobs & Leases
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartOccurrenceRecord {
    pub id: String,
    pub asset_id: String,
    pub commit_id: String,
    pub file_id: String,
    pub file_hash: String,
    pub source_format: String, // "pmx" | "blend"
    pub name: String,
    pub slot: String, // "body" | "hair" | "top" | "bottom" | "outfit" | "shoes" | "accessory" | "other"
    pub locator_json: String,
    pub fingerprint: String,
    pub vertex_count: u64,
    pub face_count: u64,
    pub materials: Vec<String>,
    pub textures: Vec<String>,
    pub bones: Vec<String>,
    pub dependencies: Vec<String>,
    pub confidence: f64,
    pub needs_review: bool,
    pub warnings: Vec<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartBindingRecord {
    pub id: String,
    pub occurrence_id: String,
    pub part_asset_id: Option<String>,
    pub display_name: Option<String>,
    pub slot: Option<String>,
    pub group_key: Option<String>,
    pub excluded: bool,
    pub review_state: String, // "auto" | "confirmed" | "excluded" | "needs_rebind"
    pub compatible_chars: Vec<String>,
    pub tags: Vec<String>,
    pub notes: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePartBindingInput {
    pub part_asset_id: Option<String>,
    pub display_name: Option<String>,
    pub slot: Option<String>,
    pub group_key: Option<String>,
    pub excluded: Option<bool>,
    pub review_state: Option<String>,
    pub compatible_chars: Option<Vec<String>>,
    pub tags: Option<Vec<String>>,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartWardrobeItem {
    pub id: String,
    pub occurrence_id: String,
    pub asset_id: String,
    pub asset_name: String,
    pub character_name: Option<String>,
    pub commit_id: String,
    pub version_label: String,
    pub file_id: String,
    pub file_hash: String,
    pub source_format: String,
    pub name: String,
    pub display_name: String,
    pub slot: String,
    pub level: String, // "L1" | "L2" | "L3"
    pub part_asset_id: Option<String>,
    pub part_commit_id: Option<String>,
    pub group_key: Option<String>,
    pub excluded: bool,
    pub review_state: String,
    pub locator: serde_json::Value,
    pub fingerprint: String,
    pub vertex_count: u64,
    pub face_count: u64,
    pub materials: Vec<String>,
    pub textures: Vec<String>,
    pub bones: Vec<String>,
    pub dependencies: Vec<String>,
    pub compatible_chars: Vec<String>,
    pub tags: Vec<String>,
    pub notes: String,
    pub confidence: f64,
    pub needs_review: bool,
    pub warnings: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DependencyRecord {
    pub id: String,
    pub owner_commit_id: String,
    pub target_asset_id: String,
    pub target_commit_id: String,
    pub role: String,
    pub required: bool,
    pub rel_path_override: Option<String>,
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssemblySlotRecord {
    pub id: String,
    pub owner_commit_id: String,
    pub slot: String,
    pub ordinal: i64,
    pub target_asset_id: String,
    pub target_commit_id: String,
    pub parameters: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaTrackRecord {
    pub id: String,
    pub project_commit_id: String,
    pub track_kind: String, // "motion" | "camera" | "morph" | "light" | "audio" | "dancer"
    pub track_name: String,
    pub target_asset_id: Option<String>,
    pub target_commit_id: Option<String>,
    pub file_id: Option<String>,
    pub offset_us: i64,
    pub fps_num: i64,
    pub fps_den: i64,
    pub in_us: i64,
    pub out_us: Option<i64>,
    pub speed: f64,
    pub loop_flag: bool,
    pub metadata: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobRecord {
    pub id: String,
    pub kind: String,
    pub input_hash: String,
    pub status: String, // "queued" | "running" | "succeeded" | "failed" | "cancelled"
    pub progress: f64,
    pub stage: String,
    pub message: String,
    pub error_code: Option<String>,
    pub error_detail: Option<String>,
    pub result: Option<serde_json::Value>,
    pub artifact_path: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeaseRecord {
    pub id: String,
    pub job_id: String,
    pub commit_id: Option<String>,
    pub file_hash: Option<String>,
    pub expires_at: String,
    pub created_at: String,
}

// -----------------------------------------------------------------------------
// Parts-Driven Composable Branches & Auto-Propagation Models
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BranchComposeMode {
    #[default]
    Auto,
    FileOverlay,
    PmxAssemble,
    BlendAssemble,
}

impl BranchComposeMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            BranchComposeMode::Auto => "auto",
            BranchComposeMode::FileOverlay => "file_overlay",
            BranchComposeMode::PmxAssemble => "pmx_assemble",
            BranchComposeMode::BlendAssemble => "blend_assemble",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "file_overlay" => BranchComposeMode::FileOverlay,
            "pmx_assemble" => BranchComposeMode::PmxAssemble,
            "blend_assemble" => BranchComposeMode::BlendAssemble,
            _ => BranchComposeMode::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BranchDriftStatus {
    #[default]
    UpToDate,
    BaseUpdated,
    PartUpdated,
    BothUpdated,
    Conflict,
    NeedsDesktopRebuild,
    UpstreamMissing,
}

impl BranchDriftStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            BranchDriftStatus::UpToDate => "up_to_date",
            BranchDriftStatus::BaseUpdated => "base_updated",
            BranchDriftStatus::PartUpdated => "part_updated",
            BranchDriftStatus::BothUpdated => "both_updated",
            BranchDriftStatus::Conflict => "conflict",
            BranchDriftStatus::NeedsDesktopRebuild => "needs_desktop_rebuild",
            BranchDriftStatus::UpstreamMissing => "upstream_missing",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "base_updated" => BranchDriftStatus::BaseUpdated,
            "part_updated" => BranchDriftStatus::PartUpdated,
            "both_updated" => BranchDriftStatus::BothUpdated,
            "conflict" => BranchDriftStatus::Conflict,
            "needs_desktop_rebuild" => BranchDriftStatus::NeedsDesktopRebuild,
            "upstream_missing" => BranchDriftStatus::UpstreamMissing,
            _ => BranchDriftStatus::UpToDate,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BranchSlotSourceKind {
    #[default]
    PartAsset,
    PartOccurrence,
    BranchOverlay,
}

impl BranchSlotSourceKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            BranchSlotSourceKind::PartAsset => "part_asset",
            BranchSlotSourceKind::PartOccurrence => "part_occurrence",
            BranchSlotSourceKind::BranchOverlay => "branch_overlay",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "part_occurrence" => BranchSlotSourceKind::PartOccurrence,
            "branch_overlay" => BranchSlotSourceKind::BranchOverlay,
            _ => BranchSlotSourceKind::PartAsset,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BranchSlotTrackingMode {
    #[default]
    FollowBranch,
    PinnedCommit,
}

impl BranchSlotTrackingMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            BranchSlotTrackingMode::FollowBranch => "follow_branch",
            BranchSlotTrackingMode::PinnedCommit => "pinned_commit",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "pinned_commit" => BranchSlotTrackingMode::PinnedCommit,
            _ => BranchSlotTrackingMode::FollowBranch,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BranchRole {
    #[default]
    Source,
    ExportShadow,
}

impl BranchRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            BranchRole::Source => "source",
            BranchRole::ExportShadow => "export_shadow",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "export_shadow" => BranchRole::ExportShadow,
            _ => BranchRole::Source,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchCompositionRecord {
    pub id: String,
    pub asset_id: String,
    pub branch_name: String,
    pub base_asset_id: String,
    pub base_branch_name: String,
    #[serde(default)]
    pub branch_role: BranchRole,
    pub compose_mode: BranchComposeMode,
    pub auto_sync: bool,
    pub preserve_local_overlays: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipe: Option<AssemblyRecipeV1>,
    pub last_synced_base_commit_id: Option<String>,
    pub last_synced_branch_commit_id: Option<String>,
    pub last_sync_status: String,
    pub last_sync_message: String,
    pub last_sync_report: Option<serde_json::Value>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchCompositionSlotRecord {
    pub id: String,
    pub composition_id: String,
    pub slot: String,
    pub ordinal: i64,
    pub source_kind: BranchSlotSourceKind,
    pub target_asset_id: Option<String>,
    pub target_branch_name: Option<String>,
    pub pinned_commit_id: Option<String>,
    pub tracking_mode: BranchSlotTrackingMode,
    pub part_occurrence_id: Option<String>,
    pub overlay_paths: Vec<String>,
    pub strip_base_materials: Vec<String>,
    pub allow_texture_rewrite: bool,
    pub enabled: bool,
    pub notes: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchCompositionSlotInput {
    pub slot: String,
    #[serde(default)]
    pub ordinal: i64,
    #[serde(default)]
    pub source_kind: BranchSlotSourceKind,
    #[serde(default)]
    pub target_asset_id: Option<String>,
    #[serde(default)]
    pub target_branch_name: Option<String>,
    #[serde(default)]
    pub pinned_commit_id: Option<String>,
    #[serde(default)]
    pub tracking_mode: BranchSlotTrackingMode,
    #[serde(default)]
    pub part_occurrence_id: Option<String>,
    #[serde(default)]
    pub overlay_paths: Vec<String>,
    #[serde(default)]
    pub strip_base_materials: Vec<String>,
    #[serde(default = "default_true_bool")]
    pub allow_texture_rewrite: bool,
    #[serde(default = "default_true_bool")]
    pub enabled: bool,
    #[serde(default)]
    pub notes: String,
}

impl Default for BranchCompositionSlotInput {
    fn default() -> Self {
        Self {
            slot: String::new(),
            ordinal: 0,
            source_kind: BranchSlotSourceKind::default(),
            target_asset_id: None,
            target_branch_name: None,
            pinned_commit_id: None,
            tracking_mode: BranchSlotTrackingMode::default(),
            part_occurrence_id: None,
            overlay_paths: Vec::new(),
            strip_base_materials: Vec::new(),
            allow_texture_rewrite: true,
            enabled: true,
            notes: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertBranchCompositionInput {
    pub branch_name: String,
    #[serde(default)]
    pub base_asset_id: Option<String>,
    #[serde(default = "default_main_branch")]
    pub base_branch_name: String,
    #[serde(default)]
    pub branch_role: BranchRole,
    #[serde(default)]
    pub source_commit_id: Option<String>,
    #[serde(default)]
    pub compose_mode: BranchComposeMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipe: Option<AssemblyRecipeV1>,
    #[serde(default)]
    pub auto_sync: bool,
    #[serde(default = "default_true_bool")]
    pub preserve_local_overlays: bool,
    #[serde(default)]
    pub slots: Vec<BranchCompositionSlotInput>,
    #[serde(default)]
    pub create_branch_from_base: bool,
    #[serde(default)]
    pub from_commit_id: Option<String>,
    #[serde(default)]
    pub auto_extract_l1: bool,
    #[serde(default)]
    pub run_initial_sync: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchCompositionSlotSummary {
    pub id: String,
    pub slot: String,
    pub ordinal: i64,
    pub source_kind: BranchSlotSourceKind,
    pub target_asset_id: Option<String>,
    pub target_asset_name: Option<String>,
    pub target_branch_name: Option<String>,
    pub tracking_mode: BranchSlotTrackingMode,
    pub pinned_commit_id: Option<String>,
    pub current_head_commit_id: Option<String>,
    pub current_head_label: Option<String>,
    pub last_synced_commit_id: Option<String>,
    pub part_occurrence_id: Option<String>,
    pub overlay_paths: Vec<String>,
    pub strip_base_materials: Vec<String>,
    pub allow_texture_rewrite: bool,
    pub enabled: bool,
    pub notes: String,
    pub outdated: bool,
    pub missing: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchCompositionSummary {
    pub id: String,
    pub asset_id: String,
    pub branch_name: String,
    pub branch_head_commit_id: Option<String>,
    pub branch_head_label: Option<String>,
    pub base_asset_id: String,
    pub base_asset_name: String,
    pub base_branch_name: String,
    pub base_head_commit_id: Option<String>,
    pub base_head_label: Option<String>,
    pub last_synced_base_commit_id: Option<String>,
    pub last_synced_base_label: Option<String>,
    pub last_synced_branch_commit_id: Option<String>,
    #[serde(default)]
    pub branch_role: BranchRole,
    pub compose_mode: BranchComposeMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipe: Option<AssemblyRecipeV1>,
    pub auto_sync: bool,
    pub preserve_local_overlays: bool,
    pub drift_status: BranchDriftStatus,
    pub outdated_slots: Vec<String>,
    pub last_sync_status: String,
    pub last_sync_message: String,
    pub last_sync_report: Option<serde_json::Value>,
    pub slots: Vec<BranchCompositionSlotSummary>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DependentBranchSummary {
    pub composition_id: String,
    pub asset_id: String,
    pub asset_name: String,
    pub branch_name: String,
    pub branch_head_commit_id: Option<String>,
    pub branch_head_label: Option<String>,
    pub base_asset_id: String,
    pub base_branch_name: String,
    pub last_synced_base_commit_id: Option<String>,
    pub last_synced_base_label: Option<String>,
    #[serde(default)]
    pub branch_role: BranchRole,
    pub compose_mode: BranchComposeMode,
    pub auto_sync: bool,
    pub drift_status: BranchDriftStatus,
    pub outdated_slots: Vec<String>,
    pub slot_count: u64,
    pub last_sync_status: String,
    pub last_sync_message: String,
    pub is_cross_asset: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchSyncConflictItem {
    pub rel_path: String,
    pub role: FileRole,
    pub kind: String,
    pub reason: String,
    pub base_old_hash: Option<String>,
    pub base_new_hash: Option<String>,
    pub branch_hash: Option<String>,
    pub base_new_size: Option<u64>,
    pub branch_size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchSyncFileChange {
    pub rel_path: String,
    pub role: FileRole,
    pub action: String,
    pub source: String,
    pub blake3_hash: Option<String>,
    pub raw_size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchSyncPreviewResponse {
    pub composition_id: String,
    pub asset_id: String,
    pub branch_name: String,
    pub base_asset_id: String,
    pub base_branch_name: String,
    pub old_base_commit_id: Option<String>,
    pub old_base_label: Option<String>,
    pub new_base_commit_id: Option<String>,
    pub new_base_label: Option<String>,
    pub effective_compose_mode: BranchComposeMode,
    pub can_sync: bool,
    pub requires_desktop_rebuild: bool,
    pub drift_status: BranchDriftStatus,
    pub file_changes: Vec<BranchSyncFileChange>,
    pub conflicts: Vec<BranchSyncConflictItem>,
    pub slot_updates: Vec<BranchCompositionSlotSummary>,
    pub unchanged_count: u64,
    pub warnings: Vec<String>,
    pub pmx_compatibility: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchSyncResult {
    pub composition_id: String,
    pub asset_id: String,
    pub branch_name: String,
    pub status: String,
    pub effective_compose_mode: BranchComposeMode,
    pub commit: Option<CommitGraphNode>,
    pub branch_ref: Option<RefRecord>,
    pub requires_desktop_rebuild: bool,
    pub conflict_count: u64,
    pub warnings: Vec<String>,
    pub message: String,
    pub cascaded_outcomes: Vec<PropagateSyncItemOutcome>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PropagateSyncItemOutcome {
    pub composition_id: String,
    pub asset_id: String,
    pub asset_name: String,
    pub branch_name: String,
    pub status: String,
    pub new_commit_id: Option<String>,
    pub new_version_label: Option<String>,
    pub conflict_count: u64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PropagateSyncResponse {
    pub base_asset_id: String,
    pub base_branch_name: String,
    pub base_commit_id: Option<String>,
    pub total_dependents: u64,
    pub synced_count: u64,
    pub skipped_count: u64,
    pub conflict_count: u64,
    pub needs_desktop_count: u64,
    pub error_count: u64,
    pub outcomes: Vec<PropagateSyncItemOutcome>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedAssemblySummary {
    pub asset_id: String,
    pub name: String,
    pub kind: String,
    pub origin: String,
    pub latest_commit_id: Option<String>,
    pub latest_version_label: Option<String>,
    pub branch_name: Option<String>,
    pub thumbnail_path: Option<String>,
    pub tags: Vec<String>,
    pub file_count: u64,
    pub total_raw_size: u64,
    pub slots: Vec<AssemblySlotRecord>,
    pub dependencies: Vec<DependencyRecord>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlobImageMetaRecord {
    pub blake3_hash: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub format: Option<String>,
    pub mime: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlobPreviewGlbRecord {
    pub source_blake3_hash: String,
    pub glb_blake3_hash: String,
    pub vertex_count: u64,
    pub face_count: u64,
    pub file_size: u64,
    pub generator: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Default)]
pub struct PartWardrobeFilter<'a> {
    pub query: Option<&'a str>,
    pub slot_filter: Option<&'a str>,
    pub character_filter: Option<&'a str>,
    pub format_filter: Option<&'a str>,
    pub level_filter: Option<&'a str>,
    pub asset_id: Option<&'a str>,
    pub commit_id: Option<&'a str>,
    pub include_excluded: bool,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

// -----------------------------------------------------------------------------
// Extensible Part Slot Registry
// -----------------------------------------------------------------------------

pub const MAX_PART_SLOTS: usize = 64;
pub const MAX_PART_SLOT_LABEL_CHARS: usize = 64;
pub const MAX_PART_SLOT_KEYWORDS: usize = 64;
pub const MAX_PART_SLOT_KEYWORD_CHARS: usize = 48;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartSlotRole {
    Base,
    Exclusive,
    Multi,
}

impl PartSlotRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            PartSlotRole::Base => "base",
            PartSlotRole::Exclusive => "exclusive",
            PartSlotRole::Multi => "multi",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "base" => PartSlotRole::Base,
            "exclusive" => PartSlotRole::Exclusive,
            _ => PartSlotRole::Multi,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartSlotDefinition {
    pub key: String,
    pub label: String,
    pub role: PartSlotRole,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub default_draw_order: i32,
    #[serde(default)]
    pub builtin: bool,
}

fn svec(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

/// Returns the canonical 11 built-in part slot definitions (`head` split from `body`).
pub fn default_part_slot_definitions() -> Vec<PartSlotDefinition> {
    vec![
        PartSlotDefinition {
            key: "body".to_string(),
            label: "素体".to_string(),
            role: PartSlotRole::Base,
            keywords: svec(&[
                "body", "base", "skin", "nail", "hand", "arm", "leg", "foot", "素体", "身体",
                "体", "肌", "爪", "指甲", "乳头", "肩头", "指头", "脚趾", "趾甲", "骨头",
                "锁骨", "躯干", "乳", "臀", "腰", "背", "腹", "局部结构", "体毛",
            ]),
            default_draw_order: 10,
            builtin: true,
        },
        PartSlotDefinition {
            key: "head".to_string(),
            label: "头/脸".to_string(),
            role: PartSlotRole::Exclusive,
            keywords: svec(&[
                "head", "face", "eye", "iris", "pupil", "eyelash", "lash", "brow", "mouth",
                "tooth", "teeth", "tongue", "blush", "cheek", "原头", "头部", "头模", "头皮",
                "头顶", "素头", "裸头", "头骨", "脸", "顔", "目", "眼", "瞳", "睫", "眉",
                "口", "齿", "歯", "舌", "白目", "ハイライト", "含泪", "泪", "潮红", "浅绯",
                "红晕", "頬", "まつげ", "まゆ",
            ]),
            default_draw_order: 20,
            builtin: true,
        },
        PartSlotDefinition {
            key: "top".to_string(),
            label: "上装".to_string(),
            role: PartSlotRole::Exclusive,
            keywords: svec(&[
                "shirt", "top", "blouse", "coat", "jacket", "sweater", "hoodie", "cardigan",
                "vest", "sleeve", "bra", "camisole", "shawl", "cape", "cloak", "上衣", "内衣",
                "睡衣", "毛衣", "卫衣", "衬衫", "外套", "外衫", "马甲", "内搭", "吊带",
                "披肩", "斗篷", "袖", "胸衣", "衫", "胸",
            ]),
            default_draw_order: 30,
            builtin: true,
        },
        PartSlotDefinition {
            key: "bottom".to_string(),
            label: "下装".to_string(),
            role: PartSlotRole::Exclusive,
            keywords: svec(&[
                "skirt", "pant", "pants", "short", "shorts", "trouser", "trousers", "jeans",
                "underwear", "panty", "brief", "sock", "stocking", "tight", "legging", "garter",
                "下装", "裙", "裤", "安全裤", "内裤", "短裤", "袜", "丝袜", "腿环",
            ]),
            default_draw_order: 35,
            builtin: true,
        },
        PartSlotDefinition {
            key: "outfit".to_string(),
            label: "整套服装".to_string(),
            role: PartSlotRole::Exclusive,
            keywords: svec(&[
                "dress", "qipao", "cheongsam", "outfit", "costume", "suit", "uniform",
                "swimsuit", "bodysuit", "pajama", "sleepwear", "racing", "旗袍", "连衣裙",
                "衣装", "套装", "礼服", "赛车服", "制服", "衣裙", "服",
            ]),
            default_draw_order: 40,
            builtin: true,
        },
        PartSlotDefinition {
            key: "shoes".to_string(),
            label: "鞋履".to_string(),
            role: PartSlotRole::Exclusive,
            keywords: svec(&[
                "shoe", "boot", "heel", "sandal", "slipper", "footwear", "鞋", "靴", "履",
                "高跟",
            ]),
            default_draw_order: 45,
            builtin: true,
        },
        PartSlotDefinition {
            key: "hair".to_string(),
            label: "发型".to_string(),
            role: PartSlotRole::Exclusive,
            keywords: svec(&[
                "hair", "bangs", "ponytail", "braid", "ahoge", "twin", "髪", "发", "辮", "辫",
                "刘海", "前髪", "後髪", "后发", "鬓", "髻", "ツイン", "ポニテ",
            ]),
            default_draw_order: 60,
            builtin: true,
        },
        PartSlotDefinition {
            key: "accessory".to_string(),
            label: "配饰".to_string(),
            role: PartSlotRole::Multi,
            keywords: svec(&[
                "eye_mask", "eyemask", "eyepatch", "mask", "lace", "ribbon", "bow", "pin",
                "clip", "hat", "cap", "crown", "tiara", "glasses", "glove", "collar", "choker",
                "ear", "earring", "ring", "necklace", "bracelet", "badge", "buckle", "horn",
                "wing", "tail", "belt", "cuff", "flower", "petal", "bell", "chain", "acc",
                "眼罩", "蕾丝", "花边", "头饰", "发饰", "饰", "飾", "配饰", "飘带", "丝带",
                "蝴蝶结", "手套", "颈", "项链", "耳环", "挂件", "吊坠", "腰带", "腰封", "帯",
                "领", "扣", "镶边",
            ]),
            default_draw_order: 70,
            builtin: true,
        },
        PartSlotDefinition {
            key: "material".to_string(),
            label: "材质方案".to_string(),
            role: PartSlotRole::Multi,
            keywords: svec(&[
                "mat", "material", "shader", "toon", "spa", "sph", "材质", "着色",
            ]),
            default_draw_order: 80,
            builtin: true,
        },
        PartSlotDefinition {
            key: "physics".to_string(),
            label: "物理预设".to_string(),
            role: PartSlotRole::Multi,
            keywords: svec(&["physics", "rigid", "joint", "phys", "物理", "刚体"]),
            default_draw_order: 90,
            builtin: true,
        },
        PartSlotDefinition {
            key: "other".to_string(),
            label: "其他".to_string(),
            role: PartSlotRole::Multi,
            keywords: Vec::new(),
            default_draw_order: 100,
            builtin: true,
        },
    ]
}

/// Validates a normalized part slot key against `^[a-z0-9][a-z0-9_-]{0,31}$`.
pub fn is_valid_part_slot_key(key: &str) -> bool {
    let bytes = key.as_bytes();
    if bytes.is_empty() || bytes.len() > 32 {
        return false;
    }
    let first = bytes[0];
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    bytes[1..].iter().all(|&b| {
        b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-'
    })
}

/// Validates, normalizes, and guarantees built-in invariants for a part slot registry list.
///
/// Rules:
/// - `key` trimmed + ASCII lowercase, matching `^[a-z0-9][a-z0-9_-]{0,31}$`, unique.
/// - `label` trimmed non-empty, `<= 64` chars.
/// - `keywords` trimmed, lowercased, non-empty, deduplicated, `<= 64` items, `<= 48` chars each.
/// - Built-in slots cannot be removed (omitted built-ins are re-merged from defaults).
/// - `builtin` is forced `true` for the 11 built-in keys and `false` for custom keys.
/// - `body` remains `PartSlotRole::Base` unless another slot has `PartSlotRole::Base`.
/// - Total slots `<= 64`.
pub fn validate_part_slot_definitions(
    slots: &[PartSlotDefinition],
) -> Result<Vec<PartSlotDefinition>, String> {
    let defaults = default_part_slot_definitions();
    let builtin_keys: HashSet<&str> = defaults.iter().map(|d| d.key.as_str()).collect();

    let mut seen_keys = HashSet::new();
    let mut normalized = Vec::with_capacity(slots.len());

    for slot in slots {
        let key = slot.key.trim().to_ascii_lowercase();
        if !is_valid_part_slot_key(&key) {
            return Err(format!("INVALID_SLOT_KEY: invalid part slot key '{key}'"));
        }
        if !seen_keys.insert(key.clone()) {
            return Err(format!("INVALID_SLOT_KEY: duplicate part slot key '{key}'"));
        }

        let label = slot.label.trim().to_string();
        if label.is_empty() {
            return Err(format!("INVALID_SLOT_LABEL: label cannot be empty for slot '{key}'"));
        }
        if label.chars().count() > MAX_PART_SLOT_LABEL_CHARS {
            return Err(format!(
                "INVALID_SLOT_LABEL: label too long (max {MAX_PART_SLOT_LABEL_CHARS} chars) for slot '{key}'"
            ));
        }

        let mut seen_kw = HashSet::new();
        let mut keywords = Vec::new();
        for raw_kw in &slot.keywords {
            let kw = raw_kw.trim().to_lowercase();
            if kw.is_empty() {
                continue;
            }
            if kw.chars().count() > MAX_PART_SLOT_KEYWORD_CHARS {
                return Err(format!(
                    "INVALID_SLOT_KEYWORD: keyword too long (max {MAX_PART_SLOT_KEYWORD_CHARS} chars) in slot '{key}'"
                ));
            }
            if seen_kw.insert(kw.clone()) {
                keywords.push(kw);
            }
        }
        if keywords.len() > MAX_PART_SLOT_KEYWORDS {
            return Err(format!(
                "INVALID_SLOT_KEYWORD: too many keywords (max {MAX_PART_SLOT_KEYWORDS}) in slot '{key}'"
            ));
        }

        let is_builtin = builtin_keys.contains(key.as_str());
        normalized.push(PartSlotDefinition {
            key,
            label,
            role: slot.role,
            keywords,
            default_draw_order: slot.default_draw_order,
            builtin: is_builtin,
        });
    }

    for def in defaults {
        if !seen_keys.contains(&def.key) {
            seen_keys.insert(def.key.clone());
            normalized.push(def);
        }
    }

    if normalized.len() > MAX_PART_SLOTS {
        return Err(format!(
            "INVALID_SLOT_COUNT: total part slots ({}) exceeds maximum ({MAX_PART_SLOTS})",
            normalized.len()
        ));
    }

    let has_other_base = normalized
        .iter()
        .any(|s| s.key != "body" && s.role == PartSlotRole::Base);
    if !has_other_base {
        if let Some(body) = normalized.iter_mut().find(|s| s.key == "body") {
            body.role = PartSlotRole::Base;
        }
    }

    Ok(normalized)
}

// -----------------------------------------------------------------------------
// Declarative Assembly Recipe (`AssemblyRecipeV1`)
// -----------------------------------------------------------------------------

fn default_recipe_schema_version() -> u32 {
    1
}

fn default_base_slot() -> String {
    "body".to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssemblyRecipeMode {
    #[default]
    FreeCompose,
    ExactRestore,
    FileOverlay,
}

impl AssemblyRecipeMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            AssemblyRecipeMode::FreeCompose => "free_compose",
            AssemblyRecipeMode::ExactRestore => "exact_restore",
            AssemblyRecipeMode::FileOverlay => "file_overlay",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArmatureMergePolicy {
    #[default]
    MergeIncrementalBones,
    RebindOnly,
    KeepSeparate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PmxTexturePolicy {
    PreserveAliases,
    Dedup,
    #[default]
    RewriteOnCollision,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PmxDisplayFramePolicy {
    #[default]
    MergeByName,
    Prefix,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssemblyRecipeV1 {
    #[serde(default = "default_recipe_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub mode: AssemblyRecipeMode,
    #[serde(default = "default_base_slot")]
    pub base_slot: String,
    #[serde(default)]
    pub strict_exact_restore: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blender: Option<BlenderAssemblyRecipe>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pmx: Option<PmxAssemblyRecipe>,
    #[serde(default)]
    pub slots: BTreeMap<String, SlotAssemblyOverride>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hooks: Option<AssemblyHooksRecipe>,
}

impl Default for AssemblyRecipeV1 {
    fn default() -> Self {
        Self {
            schema_version: default_recipe_schema_version(),
            mode: AssemblyRecipeMode::default(),
            base_slot: default_base_slot(),
            strict_exact_restore: false,
            blender: None,
            pmx: None,
            slots: BTreeMap::new(),
            hooks: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlenderAssemblyRecipe {
    #[serde(default)]
    pub armature_merge_policy: ArmatureMergePolicy,
    #[serde(default)]
    pub hide_base_objects: Vec<String>,
    #[serde(default)]
    pub bone_remap_map: BTreeMap<String, String>,
    #[serde(default)]
    pub preserve_physics_helpers: bool,
    #[serde(default)]
    pub prune_unused_bones: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prune_orphan_physics_helpers: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify: Option<BlenderVerifyRecipe>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlenderVerifyRecipe {
    #[serde(default = "default_true_bool")]
    pub check_drivers: bool,
    #[serde(default = "default_true_bool")]
    pub check_shape_keys: bool,
    #[serde(default)]
    pub pose_test_bones: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_blend_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_vertex_delta: Option<f64>,
}

impl Default for BlenderVerifyRecipe {
    fn default() -> Self {
        Self {
            check_drivers: true,
            check_shape_keys: true,
            pose_test_bones: Vec::new(),
            reference_blend_path: None,
            max_vertex_delta: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxAssemblyRecipe {
    #[serde(default)]
    pub material_draw_order: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_info: Option<PmxModelInfoRecipe>,
    #[serde(default)]
    pub texture_policy: PmxTexturePolicy,
    #[serde(default)]
    pub display_frame_policy: PmxDisplayFramePolicy,
    #[serde(default)]
    pub extra_asset_paths: Vec<String>,
    #[serde(default = "default_true_bool")]
    pub include_doc_files: bool,
}

impl Default for PmxAssemblyRecipe {
    fn default() -> Self {
        Self {
            material_draw_order: Vec::new(),
            model_info: None,
            texture_policy: PmxTexturePolicy::default(),
            display_frame_policy: PmxDisplayFramePolicy::default(),
            extra_asset_paths: Vec::new(),
            include_doc_files: true,
        }
    }
}

/// Returns `true` when `rel_path` is a sibling author documentation file (`.txt`/`.md`/`.pdf`)
/// that should be preserved alongside model assets.
/// Excludes files under `tex/`, `textures/`, or `vmd/`, and excludes `.json`/manifest files.
pub fn is_author_doc_rel_path(rel_path: &str) -> bool {
    let normalized = rel_path.replace('\\', "/");
    let segments: Vec<&str> = normalized
        .split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    if segments.is_empty() {
        return false;
    }
    for dir in &segments[..segments.len() - 1] {
        let lower_dir = dir.to_ascii_lowercase();
        if matches!(lower_dir.as_str(), "tex" | "textures" | "vmd") {
            return false;
        }
    }
    let filename = segments[segments.len() - 1];
    let path = Path::new(filename);
    let ext = match path.extension().and_then(|e| e.to_str()) {
        Some(e) => e.to_ascii_lowercase(),
        None => return false,
    };
    if !matches!(ext.as_str(), "txt" | "md" | "pdf") {
        return false;
    }
    let stem = match path.file_stem().and_then(|s| s.to_str()) {
        Some(s) => s,
        None => return false,
    };
    let compact: String = stem
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '_' | '-' | '.' | '·' | '—' | '–'))
        .collect::<String>()
        .to_lowercase();
    if compact.is_empty() {
        return false;
    }
    const DOC_KEYWORDS: &[&str] = &[
        "readme",
        "使用说明",
        "使用须知",
        "使用规则",
        "说明",
        "规则",
        "利用規約",
        "規約",
        "license",
        "licence",
        "rules",
        "rule",
        "credit",
        "借物表",
        "配布",
        "注意",
        "terms",
        "notice",
        "作者",
        "授权",
    ];
    DOC_KEYWORDS.iter().any(|kw| compact.contains(kw))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxModelInfoRecipe {
    #[serde(default = "default_true_bool")]
    pub preserve_from_base: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_jp: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_en: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment_jp: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment_en: Option<String>,
}

impl Default for PmxModelInfoRecipe {
    fn default() -> Self {
        Self {
            preserve_from_base: true,
            name_jp: None,
            name_en: None,
            comment_jp: None,
            comment_en: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlotAssemblyOverride {
    #[serde(default)]
    pub hide_base_objects: Vec<String>,
    #[serde(default)]
    pub strip_base_materials: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub armature_merge_policy: Option<ArmatureMergePolicy>,
    #[serde(default)]
    pub bone_remap_map: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_texture_rewrite: Option<bool>,
    #[serde(default)]
    pub overlay_paths: Vec<String>,
    #[serde(default)]
    pub extra_options: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssemblyHooksRecipe {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_merge: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_merge: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_verify: Option<String>,
}

impl AssemblyHooksRecipe {
    pub fn has_any(&self) -> bool {
        [&self.pre_merge, &self.post_merge, &self.post_verify]
            .iter()
            .any(|opt| opt.as_deref().map(str::trim).is_some_and(|s| !s.is_empty()))
    }
}

/// Validates a bare hook filename against `^[A-Za-z0-9][A-Za-z0-9_-]{0,63}\.py$`.
/// Rejects path separators, `..`, drive letters, NUL bytes, whitespace, and non-`.py` names.
pub fn is_valid_assembly_hook_filename(name: &str) -> bool {
    if name.contains('\0')
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
        || name.contains(':')
    {
        return false;
    }
    let Some(stem) = name.strip_suffix(".py") else {
        return false;
    };
    let bytes = stem.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    let first = bytes[0];
    if !first.is_ascii_alphanumeric() {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|&b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Validates all configured hook filenames on an `AssemblyHooksRecipe`.
pub fn validate_assembly_hooks(hooks: &AssemblyHooksRecipe) -> Result<(), String> {
    for (stage, opt) in [
        ("preMerge", &hooks.pre_merge),
        ("postMerge", &hooks.post_merge),
        ("postVerify", &hooks.post_verify),
    ] {
        if let Some(name) = opt {
            if !is_valid_assembly_hook_filename(name) {
                return Err(format!(
                    "INVALID_HOOK_NAME: hook '{stage}' filename '{name}' must match ^[A-Za-z0-9][A-Za-z0-9_-]{{0,63}}\\.py$"
                ));
            }
        }
    }
    Ok(())
}

// -----------------------------------------------------------------------------
// Pass-2 Blender Assembly Consistency Verification DTOs
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssemblyConsistencySummary {
    #[serde(default)]
    pub mesh_count: u64,
    #[serde(default)]
    pub armature_count: u64,
    #[serde(default)]
    pub total_vertices: u64,
    #[serde(default)]
    pub total_faces: u64,
    #[serde(default)]
    pub total_shape_keys: u64,
    #[serde(default)]
    pub total_bones: u64,
    #[serde(default)]
    pub total_uv_layers: u64,
    #[serde(default)]
    pub total_vertex_groups: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssemblyMeshConsistencyItem {
    pub object_name: String,
    #[serde(default)]
    pub vertex_count: u64,
    #[serde(default)]
    pub face_count: u64,
    #[serde(default)]
    pub uv_layer_count: u64,
    #[serde(default)]
    pub uv_layers: Vec<String>,
    #[serde(default)]
    pub vertex_group_count: u64,
    #[serde(default)]
    pub unmatched_vertex_groups: Vec<String>,
    #[serde(default)]
    pub shape_key_count: u64,
    #[serde(default)]
    pub material_count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub armature_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrokenDriverItem {
    pub owner: String,
    pub data_path: String,
    #[serde(default)]
    pub expression: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShapeKeyErrorItem {
    pub object_name: String,
    pub shape_key: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PoseCheckResult {
    pub bone_name: String,
    #[serde(default)]
    pub angle_deg: f64,
    pub passed: bool,
    #[serde(default)]
    pub nan_vertices: u64,
    #[serde(default)]
    pub rest_radius: f64,
    #[serde(default)]
    pub posed_radius: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceParityReport {
    pub reference_path: String,
    pub vertex_count_match: bool,
    pub topology_match: bool,
    pub uv_match: bool,
    pub weight_match: bool,
    pub shape_key_match: bool,
    pub driver_match: bool,
    #[serde(default)]
    pub max_vertex_delta: f64,
    #[serde(default)]
    pub tolerance: f64,
    #[serde(default)]
    pub mismatches: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssemblyConsistencyReport {
    #[serde(default = "default_recipe_schema_version")]
    pub schema_version: u32,
    pub passed: bool,
    #[serde(default)]
    pub engine: String,
    #[serde(default)]
    pub blender_version: String,
    #[serde(default)]
    pub blend_path: String,
    #[serde(default)]
    pub summary: AssemblyConsistencySummary,
    #[serde(default)]
    pub meshes: Vec<AssemblyMeshConsistencyItem>,
    #[serde(default)]
    pub drivers_checked: u64,
    #[serde(default)]
    pub broken_drivers: Vec<BrokenDriverItem>,
    #[serde(default)]
    pub shape_key_errors: Vec<ShapeKeyErrorItem>,
    #[serde(default)]
    pub pose_checks: Vec<PoseCheckResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_parity: Option<ReferenceParityReport>,
    #[serde(default)]
    pub missing_objects: Vec<String>,
    #[serde(default)]
    pub missing_images: Vec<String>,
    #[serde(default)]
    pub missing_libraries: Vec<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub errors: Vec<String>,
}

// -----------------------------------------------------------------------------
// Composition Sync Persistence Input
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncedBranchCompositionInput {
    pub asset_id: String,
    pub branch_name: String,
    pub base_asset_id: String,
    pub base_branch_name: String,
    #[serde(default)]
    pub branch_role: BranchRole,
    #[serde(default)]
    pub compose_mode: BranchComposeMode,
    #[serde(default)]
    pub auto_sync: bool,
    #[serde(default = "default_true_bool")]
    pub preserve_local_overlays: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipe: Option<AssemblyRecipeV1>,
    #[serde(default)]
    pub last_synced_base_commit_id: Option<String>,
    #[serde(default)]
    pub last_synced_branch_commit_id: Option<String>,
    #[serde(default)]
    pub last_sync_status: String,
    #[serde(default)]
    pub last_sync_message: String,
    #[serde(default)]
    pub last_sync_report: Option<serde_json::Value>,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub slots: Vec<BranchCompositionSlotInput>,
    #[serde(default)]
    pub force_overwrite: bool,
}
