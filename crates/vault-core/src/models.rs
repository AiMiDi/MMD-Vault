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
    pub tags: Vec<String>,
    pub pmx_stats: Option<PmxQuickStats>,
    pub version_count: u64,
    pub branch_count: u64,
    pub tag_count: u64,
    pub availability: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryRecord {
    pub id: String,
    pub parent_id: Option<String>,
    pub name: String,
    pub sort_order: i64,
    pub created_at: String,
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
