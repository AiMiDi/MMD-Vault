use serde::{Deserialize, Serialize};
use std::collections::HashMap;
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
