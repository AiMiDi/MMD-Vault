use crate::archive_reader::is_archived_file_available;
use crate::cas::CasStore;
use crate::db::VaultDb;
use crate::error::{VaultError, VaultResult};
use crate::models::{CommitSyncState, RefKind, Version};
use crate::versioning::{normalize_rel_path, DEFAULT_BRANCH};
use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub const PROJECT_STATUSES: &[&str] = &[
    "planning",
    "in_progress",
    "rendering",
    "completed",
    "archived",
];

pub const PROJECT_REF_TARGET_TYPES: &[&str] = &[
    "asset",
    "version",
    "tool_bundle",
    "reference_set",
    "external",
];

pub const PROJECT_REF_KINDS: &[&str] = &["branch", "tag"];

fn default_project_type() -> String {
    "general".to_string()
}

fn default_project_status() -> String {
    "in_progress".to_string()
}

fn default_branch_name() -> String {
    DEFAULT_BRANCH.to_string()
}

fn default_ref_target_type() -> String {
    "asset".to_string()
}

fn default_true() -> bool {
    true
}

// -----------------------------------------------------------------------------
// Validation, Classification & Hashing Helpers
// -----------------------------------------------------------------------------

/// Validates a project slug: 1..=64 ASCII chars, starts with `[a-z0-9]`,
/// remaining chars `[a-z0-9._-]`, contains no `..`, and does not end with `.`.
pub fn is_valid_project_slug(slug: &str) -> bool {
    let bytes = slug.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    if !(bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit()) {
        return false;
    }
    if slug.contains("..") || slug.ends_with('.') {
        return false;
    }
    bytes.iter().all(|b| {
        b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'.' || *b == b'_' || *b == b'-'
    })
}

/// Validates a project lifecycle status.
pub fn is_valid_project_status(status: &str) -> bool {
    PROJECT_STATUSES.contains(&status)
}

/// Validates a project reference target type.
pub fn is_valid_project_ref_target_type(target_type: &str) -> bool {
    PROJECT_REF_TARGET_TYPES.contains(&target_type)
}

/// Validates a project ref kind (`branch` or `tag`).
pub fn is_valid_project_ref_kind(kind: &str) -> bool {
    PROJECT_REF_KINDS.contains(&kind)
}

/// Validates a project branch or tag name: 1..=64 ASCII chars, starts with `[A-Za-z0-9]`,
/// remaining chars `[A-Za-z0-9._/-]`, must not end with `.` or `/`, no `..`, no `//`,
/// and no whitespace or control characters.
pub fn is_valid_project_ref_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    if !bytes[0].is_ascii_alphanumeric() {
        return false;
    }
    let last = bytes[bytes.len() - 1];
    if last == b'.' || last == b'/' {
        return false;
    }
    if name.contains("..") || name.contains("//") {
        return false;
    }
    bytes.iter().all(|b| {
        b.is_ascii_alphanumeric() || *b == b'.' || *b == b'_' || *b == b'/' || *b == b'-'
    })
}

fn validate_ref_kind(kind_raw: &str) -> VaultResult<String> {
    let kind = kind_raw.trim();
    if !is_valid_project_ref_kind(kind) {
        return Err(VaultError::InvalidArgument(format!(
            "Invalid project ref kind '{kind}': expected one of {}",
            PROJECT_REF_KINDS.join(", ")
        )));
    }
    Ok(kind.to_string())
}

fn validate_ref_name(name_raw: &str) -> VaultResult<String> {
    let name = name_raw.trim();
    if !is_valid_project_ref_name(name) {
        return Err(VaultError::InvalidArgument(format!(
            "Invalid project ref name '{name}': must be 1..=64 ASCII chars matching ^[A-Za-z0-9][A-Za-z0-9._/-]*$, no '..', no '//', and cannot end with '.' or '/'"
        )));
    }
    Ok(name.to_string())
}

fn validate_version_label(label_raw: &str) -> VaultResult<String> {
    let label = label_raw.trim();
    if !label.is_empty() && !is_valid_short_label(label, 64) {
        return Err(VaultError::InvalidArgument(format!(
            "Invalid version_label '{label}': must be <= 64 non-control chars"
        )));
    }
    Ok(label.to_string())
}

fn is_valid_short_label(value: &str, max_chars: usize) -> bool {
    !value.is_empty()
        && value.chars().count() <= max_chars
        && !value.chars().any(|c| c.is_control())
}

fn is_valid_blake3_hex(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

fn clean_tags(tags: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in tags {
        let t = raw.trim();
        if !t.is_empty() && seen.insert(t.to_string()) {
            out.push(t.to_string());
        }
    }
    out
}

fn escape_like_pattern(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

/// Classifies a project file's role by extension.
pub fn classify_project_file_role(rel_path: &str) -> &'static str {
    let ext = Path::new(rel_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some("pmm") => "pmm",
        Some("emm") => "emm",
        Some("pmx") => "pmx",
        Some("pmd") => "pmd",
        Some("blend" | "blend1" | "blend2") => "blend",
        Some("zprj" | "zpac") => "zprj",
        Some("vmd") => "vmd",
        Some("vpd") => "vpd",
        Some("wav" | "mp3" | "flac" | "ogg" | "aac" | "m4a" | "wma" | "opus") => "audio",
        Some("mp4" | "mov" | "mkv" | "avi" | "webm" | "wmv") => "video",
        Some(
            "png" | "jpg" | "jpeg" | "webp" | "tga" | "bmp" | "dds" | "hdr" | "exr" | "tif"
            | "tiff" | "psd" | "spa" | "sph",
        ) => "image",
        Some(
            "fx" | "fxsub" | "x" | "obj" | "fbx" | "glb" | "gltf" | "dae" | "usd" | "usda"
            | "usdc" | "usdz" | "abc",
        ) => "scene",
        Some("py" | "ps1" | "sh" | "bat" | "cmd" | "js" | "ts" | "lua" | "cs") => "script",
        Some(
            "md" | "txt" | "pdf" | "doc" | "docx" | "rtf" | "json" | "yaml" | "yml" | "toml"
            | "csv",
        ) => "doc",
        _ => "other",
    }
}

/// Deterministic BLAKE3 content hash over sorted `rel_path\0blake3_hash\0raw_size\n`.
pub fn compute_project_content_hash(files: &[(String, String, u64)]) -> String {
    let mut sorted: Vec<(&str, &str, u64)> = files
        .iter()
        .map(|(p, h, sz)| (p.as_str(), h.as_str(), *sz))
        .collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));

    let mut hasher = blake3::Hasher::new();
    for (rel_path, blake3_hash, raw_size) in sorted {
        hasher.update(rel_path.as_bytes());
        hasher.update(b"\0");
        hasher.update(blake3_hash.to_ascii_lowercase().as_bytes());
        hasher.update(b"\0");
        hasher.update(raw_size.to_string().as_bytes());
        hasher.update(b"\n");
    }
    hasher.finalize().to_hex().to_string()
}

// -----------------------------------------------------------------------------
// Public DTOs (camelCase JSON)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummary {
    pub slug: String,
    pub name: String,
    pub project_type: String,
    pub status: String,
    pub description: String,
    pub tags: Vec<String>,
    pub local_dir: String,
    pub cover_path: String,
    pub current_revision_id: Option<String>,
    pub current_revision_no: u64,
    pub content_hash: String,
    pub file_count: u64,
    pub total_bytes: u64,
    pub reference_count: u64,
    pub source_node: String,
    pub metadata: serde_json::Value,
    pub created_at: String,
    pub updated_at: String,
    pub deleted_at: Option<String>,
    #[serde(default = "default_branch_name")]
    pub active_branch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRevision {
    pub id: String,
    pub project_slug: String,
    pub revision_no: u64,
    pub parent_revision_id: Option<String>,
    pub content_hash: String,
    pub changelog: String,
    pub source_node: String,
    pub file_count: u64,
    pub total_bytes: u64,
    pub changed_files_json: String,
    pub created_at: String,
    #[serde(default = "default_branch_name")]
    pub branch_name: String,
    #[serde(default)]
    pub version_label: String,
    #[serde(default)]
    pub is_release: bool,
    #[serde(default)]
    pub references_snapshot_json: String,
    #[serde(default)]
    pub branches: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRefRecord {
    pub id: String,
    pub project_slug: String,
    pub kind: String,
    pub name: String,
    pub target_revision_id: String,
    pub target_revision_no: u64,
    pub is_protected: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectFileEntry {
    pub rel_path: String,
    pub blake3_hash: String,
    pub raw_size: u64,
    pub file_role: String,
    pub is_executable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectReferenceRecord {
    pub id: String,
    pub project_slug: String,
    pub ref_kind: String,
    pub role_label: String,
    pub target_type: String,
    pub target_id: String,
    pub target_commit_id: String,
    pub target_branch: String,
    pub display_name: String,
    pub notes: String,
    pub required: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectDetail {
    pub project: ProjectSummary,
    pub files: Vec<ProjectFileEntry>,
    pub revisions: Vec<ProjectRevision>,
    pub references: Vec<ProjectReferenceRecord>,
    #[serde(default)]
    pub refs: Vec<ProjectRefRecord>,
    #[serde(default)]
    pub viewed_revision_no: Option<u64>,
    #[serde(default)]
    pub viewed_references: Vec<ProjectReferenceRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertProjectMetaInput {
    pub slug: String,
    pub name: String,
    #[serde(default = "default_project_type")]
    pub project_type: String,
    #[serde(default = "default_project_status")]
    pub status: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub local_dir: String,
    #[serde(default)]
    pub cover_path: String,
    #[serde(default)]
    pub source_node: String,
    #[serde(default)]
    pub metadata: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectFileRefInput {
    pub rel_path: String,
    pub blake3_hash: String,
    pub raw_size: u64,
    #[serde(default)]
    pub file_role: Option<String>,
    #[serde(default)]
    pub is_executable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertProjectRevisionInput {
    pub slug: String,
    pub name: String,
    #[serde(default = "default_project_type")]
    pub project_type: String,
    #[serde(default = "default_project_status")]
    pub status: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub local_dir: String,
    #[serde(default)]
    pub cover_path: String,
    #[serde(default)]
    pub source_node: String,
    #[serde(default)]
    pub metadata: Option<serde_json::Value>,
    #[serde(default)]
    pub changelog: String,
    #[serde(default)]
    pub expected_revision_no: Option<u64>,
    pub files: Vec<ProjectFileRefInput>,
    #[serde(default)]
    pub references: Option<Vec<UpsertProjectReferenceInput>>,
    #[serde(default)]
    pub branch_name: Option<String>,
    #[serde(default)]
    pub parent_revision_no: Option<u64>,
    #[serde(default)]
    pub version_label: Option<String>,
    #[serde(default)]
    pub is_release: Option<bool>,
    #[serde(default)]
    pub force_new_revision: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateProjectRefInput {
    pub kind: String,
    pub name: String,
    pub target_revision_no: u64,
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProjectRevisionInput {
    #[serde(default)]
    pub version_label: Option<String>,
    #[serde(default)]
    pub changelog: Option<String>,
    #[serde(default)]
    pub is_release: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RollbackProjectRevisionInput {
    pub target_revision_no: u64,
    #[serde(default)]
    pub branch_name: Option<String>,
    #[serde(default = "default_true")]
    pub restore_references: bool,
    #[serde(default)]
    pub changelog: Option<String>,
    #[serde(default)]
    pub version_label: Option<String>,
    #[serde(default)]
    pub source_node: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PruneProjectRevisionsInput {
    #[serde(default)]
    pub revision_nos: Vec<u64>,
    #[serde(default)]
    pub keep_latest_per_branch: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PruneProjectRevisionsResult {
    pub ok: bool,
    pub slug: String,
    pub deleted_revision_nos: Vec<u64>,
    pub skipped_protected: Vec<String>,
    pub freed_blob_candidates: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectFileDiffItem {
    pub rel_path: String,
    pub file_role: String,
    pub old_hash: Option<String>,
    pub new_hash: Option<String>,
    pub old_size: Option<u64>,
    pub new_size: Option<u64>,
    pub size_delta: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRefDiffItem {
    pub key: String,
    pub ref_kind: String,
    pub display_name: String,
    pub role_label: String,
    pub change: String,
    pub old_target: Option<String>,
    pub new_target: Option<String>,
    pub old_commit: Option<String>,
    pub new_commit: Option<String>,
    pub old_branch: Option<String>,
    pub new_branch: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRevisionDiff {
    pub project_slug: String,
    pub from_revision_no: u64,
    pub to_revision_no: u64,
    pub from_branch: String,
    pub to_branch: String,
    pub from_label: String,
    pub to_label: String,
    pub added_files: Vec<ProjectFileDiffItem>,
    pub modified_files: Vec<ProjectFileDiffItem>,
    pub removed_files: Vec<ProjectFileDiffItem>,
    pub unchanged_count: u64,
    pub total_size_delta: i64,
    pub ref_diffs: Vec<ProjectRefDiffItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertProjectReferenceInput {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub project_slug: String,
    pub ref_kind: String,
    #[serde(default)]
    pub role_label: String,
    #[serde(default = "default_ref_target_type")]
    pub target_type: String,
    #[serde(default)]
    pub target_id: String,
    #[serde(default)]
    pub target_commit_id: String,
    #[serde(default)]
    pub target_branch: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default = "default_true")]
    pub required: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectReferenceCheckItem {
    pub ref_id: String,
    pub ref_kind: String,
    pub role_label: String,
    pub target_type: String,
    pub target_id: String,
    pub target_commit_id: String,
    pub target_branch: String,
    pub display_name: String,
    pub required: bool,
    pub status: String,
    pub message: String,
    pub resolved_name: Option<String>,
    pub latest_commit_id: Option<String>,
    pub latest_revision_no: Option<u64>,
    pub missing_blob_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectDependencyReport {
    pub project_slug: String,
    pub total_refs: u64,
    pub ok_count: u64,
    pub outdated_count: u64,
    pub missing_count: u64,
    pub not_hydrated_count: u64,
    pub external_count: u64,
    pub items: Vec<ProjectReferenceCheckItem>,
}

// -----------------------------------------------------------------------------
// Internal Helpers & Row Mappers
// -----------------------------------------------------------------------------

const MAX_CHANGED_FILES_SAMPLE: usize = 2_000;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangedFilesDiff {
    #[serde(default)]
    added: Vec<String>,
    #[serde(default)]
    modified: Vec<String>,
    #[serde(default)]
    removed: Vec<String>,
    #[serde(default)]
    added_count: usize,
    #[serde(default)]
    modified_count: usize,
    #[serde(default)]
    removed_count: usize,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    truncated: bool,
}

struct PreparedProjectMeta {
    slug: String,
    name: String,
    project_type: String,
    status: String,
    description: String,
    tags: Vec<String>,
    local_dir: String,
    cover_path: String,
    source_node: String,
    metadata: Option<serde_json::Value>,
}

struct PreparedProjectReference {
    id: Option<String>,
    project_slug: String,
    ref_kind: String,
    role_label: String,
    target_type: String,
    target_id: String,
    target_commit_id: String,
    target_branch: String,
    display_name: String,
    notes: String,
    required: bool,
}

#[allow(clippy::too_many_arguments)]
fn validate_project_meta_fields(
    slug_raw: &str,
    name_raw: &str,
    project_type_raw: &str,
    status_raw: &str,
    description_raw: &str,
    tags_raw: &[String],
    local_dir_raw: &str,
    cover_path_raw: &str,
    source_node_raw: &str,
    metadata: Option<serde_json::Value>,
) -> VaultResult<PreparedProjectMeta> {
    let slug = slug_raw.trim();
    if !is_valid_project_slug(slug) {
        return Err(VaultError::InvalidArgument(format!(
            "Invalid project slug '{slug}': must be 1..=64 ASCII chars matching ^[a-z0-9][a-z0-9._-]*$ with no '..'"
        )));
    }
    let name = name_raw.trim();
    if name.is_empty() {
        return Err(VaultError::InvalidArgument(
            "Project name must not be empty".to_string(),
        ));
    }
    let pt_trimmed = project_type_raw.trim();
    let project_type = if pt_trimmed.is_empty() {
        "general"
    } else {
        pt_trimmed
    };
    if !is_valid_short_label(project_type, 64) {
        return Err(VaultError::InvalidArgument(format!(
            "Invalid project_type '{project_type}': must be 1..=64 non-control chars"
        )));
    }
    let st_trimmed = status_raw.trim();
    let status = if st_trimmed.is_empty() {
        "in_progress"
    } else {
        st_trimmed
    };
    if !is_valid_project_status(status) {
        return Err(VaultError::InvalidArgument(format!(
            "Invalid project status '{status}': expected one of {}",
            PROJECT_STATUSES.join(", ")
        )));
    }
    Ok(PreparedProjectMeta {
        slug: slug.to_string(),
        name: name.to_string(),
        project_type: project_type.to_string(),
        status: status.to_string(),
        description: description_raw.trim().to_string(),
        tags: clean_tags(tags_raw),
        local_dir: local_dir_raw.trim().to_string(),
        cover_path: cover_path_raw.trim().to_string(),
        source_node: source_node_raw.trim().to_string(),
        metadata,
    })
}

fn validate_reference_input(
    input: UpsertProjectReferenceInput,
    fallback_slug: Option<&str>,
) -> VaultResult<PreparedProjectReference> {
    let raw_slug = input.project_slug.trim();
    let project_slug = match (raw_slug.is_empty(), fallback_slug) {
        (true, Some(fb)) => fb.to_string(),
        (false, Some(fb)) if raw_slug != fb => {
            return Err(VaultError::InvalidArgument(format!(
                "Reference project_slug '{raw_slug}' does not match parent project '{fb}'"
            )));
        }
        (false, _) => raw_slug.to_string(),
        (true, None) => {
            return Err(VaultError::InvalidArgument(
                "Reference project_slug must not be empty".to_string(),
            ));
        }
    };
    if !is_valid_project_slug(&project_slug) {
        return Err(VaultError::InvalidArgument(format!(
            "Invalid project slug '{project_slug}'"
        )));
    }
    let ref_kind = input.ref_kind.trim();
    if !is_valid_short_label(ref_kind, 64) {
        return Err(VaultError::InvalidArgument(format!(
            "Invalid ref_kind '{ref_kind}': must be 1..=64 non-control chars"
        )));
    }
    let target_type = input.target_type.trim();
    if !is_valid_project_ref_target_type(target_type) {
        return Err(VaultError::InvalidArgument(format!(
            "Invalid target_type '{target_type}': expected one of {}",
            PROJECT_REF_TARGET_TYPES.join(", ")
        )));
    }
    let id = input
        .id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    Ok(PreparedProjectReference {
        id,
        project_slug,
        ref_kind: ref_kind.to_string(),
        role_label: input.role_label.trim().to_string(),
        target_type: target_type.to_string(),
        target_id: input.target_id.trim().to_string(),
        target_commit_id: input.target_commit_id.trim().to_string(),
        target_branch: input.target_branch.trim().to_string(),
        display_name: input.display_name.trim().to_string(),
        notes: input.notes.trim().to_string(),
        required: input.required,
    })
}

fn compute_changed_files_diff(
    parent_files: Option<&[(String, String)]>,
    current_files: &[ProjectFileEntry],
) -> ChangedFilesDiff {
    let Some(parent) = parent_files else {
        let mut added: Vec<String> = current_files.iter().map(|f| f.rel_path.clone()).collect();
        added.sort();
        let added_count = added.len();
        let truncated = added_count > MAX_CHANGED_FILES_SAMPLE;
        added.truncate(MAX_CHANGED_FILES_SAMPLE);
        return ChangedFilesDiff {
            added,
            modified: Vec::new(),
            removed: Vec::new(),
            added_count,
            modified_count: 0,
            removed_count: 0,
            truncated,
        };
    };

    let parent_map: HashMap<&str, &str> = parent
        .iter()
        .map(|(p, h)| (p.as_str(), h.as_str()))
        .collect();
    let cur_map: HashMap<&str, &str> = current_files
        .iter()
        .map(|f| (f.rel_path.as_str(), f.blake3_hash.as_str()))
        .collect();

    let mut added = Vec::new();
    let mut modified = Vec::new();
    let mut removed = Vec::new();

    for (path, cur_hash) in &cur_map {
        match parent_map.get(path) {
            None => added.push((*path).to_string()),
            Some(parent_hash) => {
                if !cur_hash.eq_ignore_ascii_case(parent_hash) {
                    modified.push((*path).to_string());
                }
            }
        }
    }
    for path in parent_map.keys() {
        if !cur_map.contains_key(path) {
            removed.push((*path).to_string());
        }
    }
    added.sort();
    modified.sort();
    removed.sort();
    let added_count = added.len();
    let modified_count = modified.len();
    let removed_count = removed.len();
    let truncated = added_count > MAX_CHANGED_FILES_SAMPLE
        || modified_count > MAX_CHANGED_FILES_SAMPLE
        || removed_count > MAX_CHANGED_FILES_SAMPLE;
    added.truncate(MAX_CHANGED_FILES_SAMPLE);
    modified.truncate(MAX_CHANGED_FILES_SAMPLE);
    removed.truncate(MAX_CHANGED_FILES_SAMPLE);
    ChangedFilesDiff {
        added,
        modified,
        removed,
        added_count,
        modified_count,
        removed_count,
        truncated,
    }
}

fn parse_tool_revision_no(raw: &str) -> Option<u64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let digits = s
        .strip_prefix('r')
        .or_else(|| s.strip_prefix('R'))
        .unwrap_or(s);
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        digits.parse::<u64>().ok()
    } else {
        None
    }
}

fn map_project_summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectSummary> {
    let tags_raw: String = row.get(5)?;
    let tags: Vec<String> = serde_json::from_str(&tags_raw).unwrap_or_default();
    let metadata_raw: String = row.get(14)?;
    let metadata: serde_json::Value =
        serde_json::from_str(&metadata_raw).unwrap_or_else(|_| serde_json::json!({}));
    Ok(ProjectSummary {
        slug: row.get(0)?,
        name: row.get(1)?,
        project_type: row.get(2)?,
        status: row.get(3)?,
        description: row.get(4)?,
        tags,
        local_dir: row.get(6)?,
        cover_path: row.get(7)?,
        current_revision_id: row.get(8)?,
        current_revision_no: row.get::<_, i64>(9)?.max(0) as u64,
        content_hash: row.get(10)?,
        file_count: row.get::<_, i64>(11)?.max(0) as u64,
        total_bytes: row.get::<_, i64>(12)?.max(0) as u64,
        source_node: row.get(13)?,
        metadata,
        created_at: row.get(15)?,
        updated_at: row.get(16)?,
        deleted_at: row.get(17)?,
        reference_count: row.get::<_, i64>(18)?.max(0) as u64,
        active_branch: row
            .get::<_, Option<String>>(19)?
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(default_branch_name),
    })
}

fn map_project_revision(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectRevision> {
    Ok(ProjectRevision {
        id: row.get(0)?,
        project_slug: row.get(1)?,
        revision_no: row.get::<_, i64>(2)?.max(0) as u64,
        parent_revision_id: row.get(3)?,
        content_hash: row.get(4)?,
        changelog: row.get(5)?,
        source_node: row.get(6)?,
        file_count: row.get::<_, i64>(7)?.max(0) as u64,
        total_bytes: row.get::<_, i64>(8)?.max(0) as u64,
        changed_files_json: row.get(9)?,
        created_at: row.get(10)?,
        branch_name: row
            .get::<_, Option<String>>(11)?
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(default_branch_name),
        version_label: row.get::<_, Option<String>>(12)?.unwrap_or_default(),
        is_release: row.get::<_, i64>(13).unwrap_or(0) != 0,
        references_snapshot_json: row.get::<_, Option<String>>(14)?.unwrap_or_default(),
        branches: Vec::new(),
        tags: Vec::new(),
    })
}

fn map_project_ref_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectRefRecord> {
    Ok(ProjectRefRecord {
        id: row.get(0)?,
        project_slug: row.get(1)?,
        kind: row.get(2)?,
        name: row.get(3)?,
        target_revision_id: row.get(4)?,
        target_revision_no: row.get::<_, i64>(5)?.max(0) as u64,
        is_protected: row.get::<_, i64>(6)? != 0,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
    })
}

fn sort_references_for_snapshot(refs: &mut [ProjectReferenceRecord]) {
    refs.sort_by(|a, b| {
        (
            a.ref_kind.as_str(),
            a.target_type.as_str(),
            a.target_id.as_str(),
            a.role_label.as_str(),
            a.id.as_str(),
        )
            .cmp(&(
                b.ref_kind.as_str(),
                b.target_type.as_str(),
                b.target_id.as_str(),
                b.role_label.as_str(),
                b.id.as_str(),
            ))
    });
}

fn reference_semantic_tuple(
    r: &ProjectReferenceRecord,
) -> (&str, &str, &str, &str, &str, &str, &str, &str, bool) {
    (
        r.ref_kind.as_str(),
        r.role_label.as_str(),
        r.target_type.as_str(),
        r.target_id.as_str(),
        r.target_commit_id.as_str(),
        r.target_branch.as_str(),
        r.display_name.as_str(),
        r.notes.as_str(),
        r.required,
    )
}

fn references_semantically_equal(
    a: &[ProjectReferenceRecord],
    b: &[ProjectReferenceRecord],
) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut ta: Vec<_> = a.iter().map(reference_semantic_tuple).collect();
    let mut tb: Vec<_> = b.iter().map(reference_semantic_tuple).collect();
    ta.sort_unstable();
    tb.sort_unstable();
    ta == tb
}

fn parse_references_snapshot(raw: &str) -> VaultResult<Option<Vec<ProjectReferenceRecord>>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let parsed: Vec<ProjectReferenceRecord> = serde_json::from_str(trimmed).map_err(|e| {
        VaultError::InvalidArgument(format!("Corrupted references_snapshot_json: {e}"))
    })?;
    Ok(Some(parsed))
}

fn hydrate_revision_refs(revisions: &mut [ProjectRevision], refs: &[ProjectRefRecord]) {
    let mut branch_map: HashMap<&str, Vec<String>> = HashMap::new();
    let mut tag_map: HashMap<&str, Vec<String>> = HashMap::new();
    for r in refs {
        match r.kind.as_str() {
            "branch" => branch_map
                .entry(r.target_revision_id.as_str())
                .or_default()
                .push(r.name.clone()),
            "tag" => tag_map
                .entry(r.target_revision_id.as_str())
                .or_default()
                .push(r.name.clone()),
            _ => {}
        }
    }
    for rev in revisions {
        let mut branches = branch_map.remove(rev.id.as_str()).unwrap_or_default();
        branches.sort();
        let mut tags = tag_map.remove(rev.id.as_str()).unwrap_or_default();
        tags.sort();
        rev.branches = branches;
        rev.tags = tags;
    }
}

fn non_empty_opt(s: &str) -> Option<String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn make_ref_diff_item(
    key: String,
    change: &str,
    old: Option<&ProjectReferenceRecord>,
    new: Option<&ProjectReferenceRecord>,
) -> ProjectRefDiffItem {
    let ref_kind = new
        .map(|r| r.ref_kind.clone())
        .or_else(|| old.map(|r| r.ref_kind.clone()))
        .unwrap_or_default();
    let display_name = new
        .and_then(|r| non_empty_opt(&r.display_name))
        .or_else(|| old.and_then(|r| non_empty_opt(&r.display_name)))
        .or_else(|| new.and_then(|r| non_empty_opt(&r.target_id)))
        .or_else(|| old.and_then(|r| non_empty_opt(&r.target_id)))
        .unwrap_or_default();
    let role_label = new
        .and_then(|r| non_empty_opt(&r.role_label))
        .or_else(|| old.and_then(|r| non_empty_opt(&r.role_label)))
        .unwrap_or_default();
    ProjectRefDiffItem {
        key,
        ref_kind,
        display_name,
        role_label,
        change: change.to_string(),
        old_target: old.and_then(|r| non_empty_opt(&r.target_id)),
        new_target: new.and_then(|r| non_empty_opt(&r.target_id)),
        old_commit: old.and_then(|r| non_empty_opt(&r.target_commit_id)),
        new_commit: new.and_then(|r| non_empty_opt(&r.target_commit_id)),
        old_branch: old.and_then(|r| non_empty_opt(&r.target_branch)),
        new_branch: new.and_then(|r| non_empty_opt(&r.target_branch)),
    }
}

fn ref_fallback_key(r: &ProjectReferenceRecord) -> (String, String, String, String) {
    (
        r.ref_kind.clone(),
        r.target_type.clone(),
        r.target_id.clone(),
        r.role_label.clone(),
    )
}

fn compute_reference_diffs(
    from_refs: &[ProjectReferenceRecord],
    to_refs: &[ProjectReferenceRecord],
) -> Vec<ProjectRefDiffItem> {
    let mut diffs = Vec::new();
    let mut to_by_id: HashMap<&str, usize> = HashMap::new();
    for (idx, r) in to_refs.iter().enumerate() {
        if !r.id.trim().is_empty() {
            to_by_id.insert(r.id.trim(), idx);
        }
    }

    let mut matched_to = vec![false; to_refs.len()];
    let mut unmatched_from: Vec<&ProjectReferenceRecord> = Vec::new();

    // Pass 1: match by non-empty id
    for old in from_refs {
        let oid = old.id.trim();
        if !oid.is_empty() {
            if let Some(&to_idx) = to_by_id.get(oid) {
                if !matched_to[to_idx] {
                    matched_to[to_idx] = true;
                    let new = &to_refs[to_idx];
                    if reference_semantic_tuple(old) != reference_semantic_tuple(new) {
                        diffs.push(make_ref_diff_item(
                            oid.to_string(),
                            "modified",
                            Some(old),
                            Some(new),
                        ));
                    }
                    continue;
                }
            }
        }
        unmatched_from.push(old);
    }

    // Pass 2: match remaining by (ref_kind, target_type, target_id, role_label)
    let mut to_fallback: HashMap<(String, String, String, String), VecDeque<usize>> =
        HashMap::new();
    for (idx, r) in to_refs.iter().enumerate() {
        if !matched_to[idx] {
            to_fallback.entry(ref_fallback_key(r)).or_default().push_back(idx);
        }
    }

    for old in unmatched_from {
        let fk = ref_fallback_key(old);
        if let Some(queue) = to_fallback.get_mut(&fk) {
            if let Some(to_idx) = queue.pop_front() {
                matched_to[to_idx] = true;
                let new = &to_refs[to_idx];
                if reference_semantic_tuple(old) != reference_semantic_tuple(new) {
                    let key = if !new.id.trim().is_empty() {
                        new.id.trim().to_string()
                    } else if !old.id.trim().is_empty() {
                        old.id.trim().to_string()
                    } else {
                        format!("{}:{}:{}:{}", fk.0, fk.1, fk.2, fk.3)
                    };
                    diffs.push(make_ref_diff_item(key, "modified", Some(old), Some(new)));
                }
                continue;
            }
        }
        let key = if !old.id.trim().is_empty() {
            old.id.trim().to_string()
        } else {
            format!("{}:{}:{}:{}", fk.0, fk.1, fk.2, fk.3)
        };
        diffs.push(make_ref_diff_item(key, "removed", Some(old), None));
    }

    for (idx, new) in to_refs.iter().enumerate() {
        if !matched_to[idx] {
            let fk = ref_fallback_key(new);
            let key = if !new.id.trim().is_empty() {
                new.id.trim().to_string()
            } else {
                format!("{}:{}:{}:{}", fk.0, fk.1, fk.2, fk.3)
            };
            diffs.push(make_ref_diff_item(key, "added", None, Some(new)));
        }
    }

    diffs.sort_by(|a, b| {
        (a.change.as_str(), a.ref_kind.as_str(), a.key.as_str()).cmp(&(
            b.change.as_str(),
            b.ref_kind.as_str(),
            b.key.as_str(),
        ))
    });
    diffs
}

fn map_project_file_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectFileEntry> {
    Ok(ProjectFileEntry {
        rel_path: row.get(0)?,
        blake3_hash: row.get(1)?,
        raw_size: row.get::<_, i64>(2)?.max(0) as u64,
        file_role: row.get(3)?,
        is_executable: row.get::<_, i64>(4)? != 0,
    })
}

fn map_project_reference(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectReferenceRecord> {
    Ok(ProjectReferenceRecord {
        id: row.get(0)?,
        project_slug: row.get(1)?,
        ref_kind: row.get(2)?,
        role_label: row.get(3)?,
        target_type: row.get(4)?,
        target_id: row.get(5)?,
        target_commit_id: row.get(6)?,
        target_branch: row.get(7)?,
        display_name: row.get(8)?,
        notes: row.get(9)?,
        required: row.get::<_, i64>(10)? != 0,
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
    })
}

const PROJECT_SUMMARY_SELECT: &str = "
    SELECT p.slug, p.name, p.project_type, p.status, p.description, p.tags_json,
           p.local_dir, p.cover_path, p.current_revision_id, p.current_revision_no,
           p.content_hash, p.file_count, p.total_bytes, p.source_node, p.metadata_json,
           p.created_at, p.updated_at, p.deleted_at,
           (SELECT COUNT(*) FROM project_references pr WHERE pr.project_slug = p.slug) AS reference_count,
           COALESCE(NULLIF(p.active_branch, ''), 'main') AS active_branch
    FROM projects p";

const PROJECT_REVISION_SELECT: &str = "
    SELECT id, project_slug, revision_no, parent_revision_id, content_hash,
           changelog, source_node, file_count, total_bytes, changed_files_json, created_at,
           COALESCE(NULLIF(branch_name, ''), 'main'), version_label, is_release,
           references_snapshot_json
    FROM project_revisions";

// -----------------------------------------------------------------------------
// VaultDb Methods
// -----------------------------------------------------------------------------

impl VaultDb {
    fn get_project_summary_raw(
        &self,
        slug: &str,
        include_deleted: bool,
    ) -> VaultResult<Option<ProjectSummary>> {
        let sql = if include_deleted {
            format!("{PROJECT_SUMMARY_SELECT} WHERE p.slug = ?1")
        } else {
            format!("{PROJECT_SUMMARY_SELECT} WHERE p.slug = ?1 AND p.deleted_at IS NULL")
        };
        self.connection()
            .query_row(&sql, params![slug], map_project_summary)
            .optional()
            .map_err(Into::into)
    }

    fn list_project_revisions_raw(&self, slug: &str) -> VaultResult<Vec<ProjectRevision>> {
        let sql = format!(
            "{PROJECT_REVISION_SELECT} WHERE project_slug = ?1 ORDER BY revision_no DESC"
        );
        let mut stmt = self.connection().prepare(&sql)?;
        let rows = stmt.query_map(params![slug], map_project_revision)?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    fn get_project_revision_by_no_raw(
        &self,
        slug: &str,
        revision_no: u64,
    ) -> VaultResult<Option<ProjectRevision>> {
        let sql = format!(
            "{PROJECT_REVISION_SELECT} WHERE project_slug = ?1 AND revision_no = ?2"
        );
        self.connection()
            .query_row(&sql, params![slug, revision_no as i64], map_project_revision)
            .optional()
            .map_err(Into::into)
    }

    fn get_project_revision_by_id_raw(
        &self,
        revision_id: &str,
    ) -> VaultResult<Option<ProjectRevision>> {
        let sql = format!("{PROJECT_REVISION_SELECT} WHERE id = ?1");
        self.connection()
            .query_row(&sql, params![revision_id], map_project_revision)
            .optional()
            .map_err(Into::into)
    }

    fn next_project_revision_no_raw(&self, slug: &str) -> VaultResult<u64> {
        let max_no: i64 = self.connection().query_row(
            "SELECT COALESCE(MAX(revision_no), 0) FROM project_revisions WHERE project_slug = ?1",
            params![slug],
            |row| row.get(0),
        )?;
        Ok(max_no.max(0) as u64 + 1)
    }

    fn list_project_refs_raw(&self, slug: &str) -> VaultResult<Vec<ProjectRefRecord>> {
        let mut stmt = self.connection().prepare(
            "SELECT r.id, r.project_slug, r.kind, r.name, r.target_revision_id,
                    pr.revision_no, r.is_protected, r.created_at, r.updated_at
             FROM project_refs r
             JOIN project_revisions pr ON pr.id = r.target_revision_id
             WHERE r.project_slug = ?1
             ORDER BY r.kind ASC, r.is_protected DESC, r.name ASC",
        )?;
        let rows = stmt.query_map(params![slug], map_project_ref_record)?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    fn get_project_ref_raw(
        &self,
        slug: &str,
        kind: &str,
        name: &str,
    ) -> VaultResult<Option<ProjectRefRecord>> {
        self.connection()
            .query_row(
                "SELECT r.id, r.project_slug, r.kind, r.name, r.target_revision_id,
                        pr.revision_no, r.is_protected, r.created_at, r.updated_at
                 FROM project_refs r
                 JOIN project_revisions pr ON pr.id = r.target_revision_id
                 WHERE r.project_slug = ?1 AND r.kind = ?2 AND r.name = ?3",
                params![slug, kind, name],
                map_project_ref_record,
            )
            .optional()
            .map_err(Into::into)
    }

    fn upsert_project_ref_in_tx(
        &self,
        slug: &str,
        kind: &str,
        name: &str,
        target_revision_id: &str,
        is_protected: bool,
        now: &str,
    ) -> VaultResult<()> {
        let ref_id = Uuid::new_v4().to_string();
        self.connection().execute(
            "INSERT INTO project_refs (
                id, project_slug, kind, name, target_revision_id, is_protected, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(project_slug, kind, name) DO UPDATE SET
                target_revision_id = excluded.target_revision_id,
                is_protected = CASE WHEN project_refs.is_protected != 0 THEN 1 ELSE excluded.is_protected END,
                updated_at = excluded.updated_at",
            params![
                ref_id,
                slug,
                kind,
                name,
                target_revision_id,
                if is_protected { 1 } else { 0 },
                now,
                now,
            ],
        )?;
        Ok(())
    }

    fn sync_project_head_in_tx(
        &self,
        slug: &str,
        active_branch: &str,
        rev: &ProjectRevision,
        now: &str,
    ) -> VaultResult<()> {
        self.connection().execute(
            "UPDATE projects
             SET active_branch = ?1,
                 current_revision_id = ?2,
                 current_revision_no = ?3,
                 content_hash = ?4,
                 file_count = ?5,
                 total_bytes = ?6,
                 updated_at = ?7
             WHERE slug = ?8",
            params![
                active_branch,
                rev.id,
                rev.revision_no as i64,
                rev.content_hash,
                rev.file_count as i64,
                rev.total_bytes as i64,
                now,
                slug,
            ],
        )?;
        Ok(())
    }

    fn list_project_references_sorted_raw(
        &self,
        slug: &str,
    ) -> VaultResult<Vec<ProjectReferenceRecord>> {
        let mut refs = self.list_project_references_raw(slug)?;
        sort_references_for_snapshot(&mut refs);
        Ok(refs)
    }

    fn list_project_files_raw(&self, revision_id: &str) -> VaultResult<Vec<ProjectFileEntry>> {
        self.list_project_files_paginated_raw(revision_id, None, None)
    }

    fn list_project_files_paginated_raw(
        &self,
        revision_id: &str,
        offset: Option<usize>,
        limit: Option<usize>,
    ) -> VaultResult<Vec<ProjectFileEntry>> {
        let conn = self.connection();
        match (limit, offset) {
            (None, None) => {
                let mut stmt = conn.prepare_cached(
                    "SELECT rel_path, blake3_hash, raw_size, file_role, is_executable
                     FROM project_revision_files
                     WHERE revision_id = ?1
                     ORDER BY rel_path ASC",
                )?;
                let rows = stmt.query_map(params![revision_id], map_project_file_entry)?;
                rows.collect::<Result<_, _>>().map_err(Into::into)
            }
            (Some(lim), off_opt) => {
                let lim_i64 = i64::try_from(lim).unwrap_or(i64::MAX);
                let off_i64 = i64::try_from(off_opt.unwrap_or(0)).unwrap_or(i64::MAX);
                let mut stmt = conn.prepare_cached(
                    "SELECT rel_path, blake3_hash, raw_size, file_role, is_executable
                     FROM project_revision_files
                     WHERE revision_id = ?1
                     ORDER BY rel_path ASC
                     LIMIT ?2 OFFSET ?3",
                )?;
                let rows =
                    stmt.query_map(params![revision_id, lim_i64, off_i64], map_project_file_entry)?;
                rows.collect::<Result<_, _>>().map_err(Into::into)
            }
            (None, Some(off)) => {
                let off_i64 = i64::try_from(off).unwrap_or(i64::MAX);
                let mut stmt = conn.prepare_cached(
                    "SELECT rel_path, blake3_hash, raw_size, file_role, is_executable
                     FROM project_revision_files
                     WHERE revision_id = ?1
                     ORDER BY rel_path ASC
                     LIMIT -1 OFFSET ?2",
                )?;
                let rows = stmt.query_map(params![revision_id, off_i64], map_project_file_entry)?;
                rows.collect::<Result<_, _>>().map_err(Into::into)
            }
        }
    }

    fn list_project_references_raw(
        &self,
        slug: &str,
    ) -> VaultResult<Vec<ProjectReferenceRecord>> {
        let mut stmt = self.connection().prepare(
            "SELECT id, project_slug, ref_kind, role_label, target_type, target_id,
                    target_commit_id, target_branch, display_name, notes, required,
                    created_at, updated_at
             FROM project_references
             WHERE project_slug = ?1
             ORDER BY updated_at DESC, id ASC",
        )?;
        let rows = stmt.query_map(params![slug], map_project_reference)?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    fn upsert_reference_in_tx(
        &self,
        prep: &PreparedProjectReference,
        now: &str,
    ) -> VaultResult<ProjectReferenceRecord> {
        let conn = self.connection();
        let ref_id = prep
            .id
            .clone()
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let existing_owner: Option<(String, String)> = conn
            .query_row(
                "SELECT project_slug, created_at FROM project_references WHERE id = ?1",
                params![ref_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let created_at = match existing_owner {
            Some((owner_slug, _old_created)) if owner_slug != prep.project_slug => {
                return Err(VaultError::Conflict(format!(
                    "Project reference id '{ref_id}' already belongs to project '{owner_slug}'"
                )));
            }
            Some((_, old_created)) => old_created,
            None => now.to_string(),
        };

        conn.execute(
            "INSERT INTO project_references (
                id, project_slug, ref_kind, role_label, target_type, target_id,
                target_commit_id, target_branch, display_name, notes, required,
                created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             ON CONFLICT(id) DO UPDATE SET
                ref_kind = excluded.ref_kind,
                role_label = excluded.role_label,
                target_type = excluded.target_type,
                target_id = excluded.target_id,
                target_commit_id = excluded.target_commit_id,
                target_branch = excluded.target_branch,
                display_name = excluded.display_name,
                notes = excluded.notes,
                required = excluded.required,
                updated_at = excluded.updated_at",
            params![
                ref_id,
                prep.project_slug,
                prep.ref_kind,
                prep.role_label,
                prep.target_type,
                prep.target_id,
                prep.target_commit_id,
                prep.target_branch,
                prep.display_name,
                prep.notes,
                if prep.required { 1 } else { 0 },
                created_at,
                now,
            ],
        )?;

        Ok(ProjectReferenceRecord {
            id: ref_id,
            project_slug: prep.project_slug.clone(),
            ref_kind: prep.ref_kind.clone(),
            role_label: prep.role_label.clone(),
            target_type: prep.target_type.clone(),
            target_id: prep.target_id.clone(),
            target_commit_id: prep.target_commit_id.clone(),
            target_branch: prep.target_branch.clone(),
            display_name: prep.display_name.clone(),
            notes: prep.notes.clone(),
            required: prep.required,
            created_at,
            updated_at: now.to_string(),
        })
    }

    pub fn list_projects(
        &self,
        project_type_filter: Option<&str>,
        status_filter: Option<&str>,
        query: Option<&str>,
        include_deleted: bool,
    ) -> VaultResult<Vec<ProjectSummary>> {
        let mut sql = format!("{PROJECT_SUMMARY_SELECT} WHERE 1=1");
        let mut bind_values: Vec<String> = Vec::new();

        if !include_deleted {
            sql.push_str(" AND p.deleted_at IS NULL");
        }
        if let Some(pt) = project_type_filter.map(str::trim).filter(|s| !s.is_empty()) {
            bind_values.push(pt.to_string());
            sql.push_str(&format!(" AND p.project_type = ?{}", bind_values.len()));
        }
        if let Some(st) = status_filter.map(str::trim).filter(|s| !s.is_empty()) {
            bind_values.push(st.to_string());
            sql.push_str(&format!(" AND p.status = ?{}", bind_values.len()));
        }
        if let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) {
            let escaped = format!("%{}%", escape_like_pattern(&q.to_lowercase()));
            bind_values.push(escaped);
            let idx = bind_values.len();
            sql.push_str(&format!(
                " AND (LOWER(p.slug) LIKE ?{idx} ESCAPE '\\'
                   OR LOWER(p.name) LIKE ?{idx} ESCAPE '\\'
                   OR LOWER(p.description) LIKE ?{idx} ESCAPE '\\'
                   OR LOWER(p.tags_json) LIKE ?{idx} ESCAPE '\\')"
            ));
        }
        sql.push_str(" ORDER BY p.updated_at DESC, p.slug ASC");

        let mut stmt = self.connection().prepare(&sql)?;
        let rows = stmt.query_map(
            rusqlite::params_from_iter(bind_values.iter()),
            map_project_summary,
        )?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn list_project_refs_by_slug(&self, slug: &str) -> VaultResult<Vec<ProjectRefRecord>> {
        let slug_clean = slug.trim();
        let exists: Option<i64> = self
            .connection()
            .query_row(
                "SELECT 1 FROM projects WHERE slug = ?1 AND deleted_at IS NULL",
                params![slug_clean],
                |row| row.get(0),
            )
            .optional()?;
        if exists.is_none() {
            return Err(VaultError::NotFound(format!(
                "Project not found: {slug_clean}"
            )));
        }
        self.list_project_refs_raw(slug_clean)
    }

    pub fn get_project(
        &self,
        slug: &str,
        revision_no: Option<u64>,
        include_deleted: bool,
    ) -> VaultResult<ProjectDetail> {
        self.get_project_inner(slug, revision_no, None, include_deleted, true, None, None)
    }

    pub fn get_project_detail(
        &self,
        slug: &str,
        revision_id: Option<&str>,
    ) -> VaultResult<ProjectDetail> {
        self.get_project_detail_with_options(slug, revision_id, true, None, None)
    }

    pub fn get_project_detail_with_options(
        &self,
        slug: &str,
        revision_id: Option<&str>,
        include_files: bool,
        files_offset: Option<usize>,
        files_limit: Option<usize>,
    ) -> VaultResult<ProjectDetail> {
        self.get_project_inner(
            slug,
            None,
            revision_id,
            false,
            include_files,
            files_offset,
            files_limit,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn get_project_with_options(
        &self,
        slug: &str,
        revision_no: Option<u64>,
        revision_id: Option<&str>,
        include_deleted: bool,
        include_files: bool,
        files_offset: Option<usize>,
        files_limit: Option<usize>,
    ) -> VaultResult<ProjectDetail> {
        self.get_project_inner(
            slug,
            revision_no,
            revision_id,
            include_deleted,
            include_files,
            files_offset,
            files_limit,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn get_project_inner(
        &self,
        slug: &str,
        revision_no: Option<u64>,
        revision_id: Option<&str>,
        include_deleted: bool,
        include_files: bool,
        files_offset: Option<usize>,
        files_limit: Option<usize>,
    ) -> VaultResult<ProjectDetail> {
        let slug_clean = slug.trim();
        let project = self
            .get_project_summary_raw(slug_clean, include_deleted)?
            .ok_or_else(|| VaultError::NotFound(format!("Project not found: {slug_clean}")))?;
        let mut revisions = self.list_project_revisions_raw(slug_clean)?;
        let refs = self.list_project_refs_raw(slug_clean)?;
        hydrate_revision_refs(&mut revisions, &refs);

        let target_rev = if let Some(rev_no) = revision_no {
            let rev = revisions
                .iter()
                .find(|r| r.revision_no == rev_no)
                .ok_or_else(|| {
                    VaultError::NotFound(format!(
                        "Revision {rev_no} not found for project '{slug_clean}'"
                    ))
                })?;
            Some(rev)
        } else if let Some(rev_id) = revision_id.map(str::trim).filter(|s| !s.is_empty()) {
            let rev = revisions
                .iter()
                .find(|r| r.id == rev_id)
                .or_else(|| {
                    rev_id
                        .parse::<u64>()
                        .ok()
                        .and_then(|n| revisions.iter().find(|r| r.revision_no == n))
                })
                .ok_or_else(|| {
                    VaultError::NotFound(format!(
                        "Revision '{rev_id}' not found for project '{slug_clean}'"
                    ))
                })?;
            Some(rev)
        } else {
            project
                .current_revision_id
                .as_deref()
                .and_then(|cid| revisions.iter().find(|r| r.id == cid))
        };
        let files = if include_files {
            match target_rev {
                Some(rev) => {
                    self.list_project_files_paginated_raw(&rev.id, files_offset, files_limit)?
                }
                None => Vec::new(),
            }
        } else {
            Vec::new()
        };
        let references = self.list_project_references_raw(slug_clean)?;
        let viewed_revision_no = target_rev.map(|r| r.revision_no);
        let viewed_references = match target_rev {
            Some(rev) => match parse_references_snapshot(&rev.references_snapshot_json) {
                Ok(Some(snap)) => snap,
                _ => references.clone(),
            },
            None => references.clone(),
        };
        Ok(ProjectDetail {
            project,
            files,
            revisions,
            references,
            refs,
            viewed_revision_no,
            viewed_references,
        })
    }

    pub fn upsert_project_meta(
        &self,
        input: UpsertProjectMetaInput,
    ) -> VaultResult<ProjectSummary> {
        let meta = validate_project_meta_fields(
            &input.slug,
            &input.name,
            &input.project_type,
            &input.status,
            &input.description,
            &input.tags,
            &input.local_dir,
            &input.cover_path,
            &input.source_node,
            input.metadata,
        )?;
        let tags_json = serde_json::to_string(&meta.tags)?;
        let conn = self.connection();
        conn.execute_batch("BEGIN IMMEDIATE")?;
        let tx_res: VaultResult<()> = (|| {
            let existing = self.get_project_summary_raw(&meta.slug, true)?;
            let metadata_value = meta.metadata.unwrap_or_else(|| {
                existing
                    .as_ref()
                    .map(|p| p.metadata.clone())
                    .unwrap_or_else(|| serde_json::json!({}))
            });
            let metadata_json = serde_json::to_string(&metadata_value)?;
            let now = Utc::now().to_rfc3339();
            let created_at = existing
                .as_ref()
                .map(|p| p.created_at.clone())
                .unwrap_or_else(|| now.clone());

            conn.execute(
                "INSERT INTO projects (
                    slug, name, project_type, status, description, tags_json,
                    local_dir, cover_path, source_node, metadata_json,
                    created_at, updated_at, deleted_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, NULL)
                 ON CONFLICT(slug) DO UPDATE SET
                    name = excluded.name,
                    project_type = excluded.project_type,
                    status = excluded.status,
                    description = excluded.description,
                    tags_json = excluded.tags_json,
                    local_dir = excluded.local_dir,
                    cover_path = excluded.cover_path,
                    source_node = excluded.source_node,
                    metadata_json = excluded.metadata_json,
                    updated_at = excluded.updated_at,
                    deleted_at = NULL",
                params![
                    meta.slug,
                    meta.name,
                    meta.project_type,
                    meta.status,
                    meta.description,
                    tags_json,
                    meta.local_dir,
                    meta.cover_path,
                    meta.source_node,
                    metadata_json,
                    created_at,
                    now,
                ],
            )?;
            if existing.as_ref().and_then(|p| p.deleted_at.as_ref()).is_some() {
                let _ = self.recompute_blob_ref_counts()?;
            }
            Ok(())
        })();

        if let Err(err) = tx_res {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(err);
        }
        conn.execute_batch("COMMIT")?;

        self.get_project_summary_raw(&meta.slug, false)?
            .ok_or_else(|| VaultError::NotFound(format!("Project not found: {}", meta.slug)))
    }

    pub fn upsert_project_revision(
        &self,
        input: UpsertProjectRevisionInput,
    ) -> VaultResult<ProjectDetail> {
        let meta = validate_project_meta_fields(
            &input.slug,
            &input.name,
            &input.project_type,
            &input.status,
            &input.description,
            &input.tags,
            &input.local_dir,
            &input.cover_path,
            &input.source_node,
            input.metadata,
        )?;
        let tags_json = serde_json::to_string(&meta.tags)?;
        let changelog = input.changelog.trim();
        let requested_branch: Option<String> = match input.branch_name.as_deref().map(str::trim) {
            Some(b) if !b.is_empty() => Some(validate_ref_name(b)?),
            _ => None,
        };
        let version_label_opt: Option<String> = input
            .version_label
            .as_deref()
            .map(validate_version_label)
            .transpose()?;
        let force_new_revision = input.force_new_revision;
        let requested_parent_rev_no = input.parent_revision_no;
        let requested_is_release = input.is_release;

        // Validate, normalize, and deduplicate every file entry before starting transaction.
        let mut seen_paths = HashSet::with_capacity(input.files.len());
        let mut prepared_files: Vec<ProjectFileEntry> = Vec::with_capacity(input.files.len());
        let mut total_bytes: u64 = 0;

        for f in input.files {
            if f.rel_path.contains('\0') {
                return Err(VaultError::PathViolation(format!(
                    "NUL byte not allowed in rel_path for project '{}'",
                    meta.slug
                )));
            }
            let rel_path = normalize_rel_path(&f.rel_path)?;
            if !seen_paths.insert(rel_path.clone()) {
                return Err(VaultError::InvalidArgument(format!(
                    "Duplicate rel_path in project '{}': {rel_path}",
                    meta.slug
                )));
            }
            let blake3_hash = f.blake3_hash.trim().to_ascii_lowercase();
            if !is_valid_blake3_hex(&blake3_hash) {
                return Err(VaultError::InvalidArgument(format!(
                    "Invalid blake3 hash for '{rel_path}': expected 64 hex characters"
                )));
            }
            let _ = i64::try_from(f.raw_size).map_err(|_| {
                VaultError::InvalidArgument(format!("raw_size exceeds i64 range for '{rel_path}'"))
            })?;
            total_bytes = total_bytes.checked_add(f.raw_size).ok_or_else(|| {
                VaultError::InvalidArgument("Project total_bytes overflow".to_string())
            })?;
            let file_role = match f.file_role.as_deref().map(str::trim) {
                Some(r) if !r.is_empty() => {
                    if !is_valid_short_label(r, 32) {
                        return Err(VaultError::InvalidArgument(format!(
                            "Invalid file_role '{r}' for '{rel_path}'"
                        )));
                    }
                    r.to_string()
                }
                _ => classify_project_file_role(&rel_path).to_string(),
            };
            prepared_files.push(ProjectFileEntry {
                rel_path,
                blake3_hash,
                raw_size: f.raw_size,
                file_role,
                is_executable: f.is_executable,
            });
        }
        let total_bytes_i64 = i64::try_from(total_bytes).map_err(|_| {
            VaultError::InvalidArgument("Project total_bytes exceeds i64 range".to_string())
        })?;
        prepared_files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));

        let prepared_refs: Option<Vec<PreparedProjectReference>> = match input.references {
            Some(refs) => {
                let mut seen_ref_ids = HashSet::new();
                let mut out = Vec::with_capacity(refs.len());
                for r in refs {
                    let pr = validate_reference_input(r, Some(&meta.slug))?;
                    if let Some(ref rid) = pr.id {
                        if !seen_ref_ids.insert(rid.clone()) {
                            return Err(VaultError::InvalidArgument(format!(
                                "Duplicate reference id '{rid}' in project '{}'",
                                meta.slug
                            )));
                        }
                    }
                    out.push(pr);
                }
                Some(out)
            }
            None => None,
        };

        let hash_inputs: Vec<(String, String, u64)> = prepared_files
            .iter()
            .map(|f| (f.rel_path.clone(), f.blake3_hash.clone(), f.raw_size))
            .collect();
        let content_hash = compute_project_content_hash(&hash_inputs);
        let file_count = prepared_files.len() as u64;

        let conn = self.connection();
        conn.execute_batch("BEGIN IMMEDIATE")?;
        let tx_res: VaultResult<()> = (|| {
            // Re-verify blob existence and exact raw_size inside BEGIN IMMEDIATE to prevent
            // TOCTOU races with GC/sweep and reject spoofed manifest sizes.
            {
                let mut blob_stmt =
                    conn.prepare_cached("SELECT raw_size FROM blobs WHERE blake3_hash = ?1")?;
                for f in &prepared_files {
                    let blob_raw_size: Option<i64> = blob_stmt
                        .query_row(params![&f.blake3_hash], |row| row.get(0))
                        .optional()?;
                    let blob_raw_size = blob_raw_size
                        .map(|v| v.max(0) as u64)
                        .ok_or_else(|| VaultError::BlobMissing {
                            path: PathBuf::from(format!("blobs/{}", f.blake3_hash)),
                            hash: f.blake3_hash.clone(),
                        })?;
                    if blob_raw_size != f.raw_size {
                        return Err(VaultError::InvalidArgument(format!(
                            "raw_size mismatch for '{}' ({}): manifest declared {}, blob has {}",
                            f.rel_path, f.blake3_hash, f.raw_size, blob_raw_size
                        )));
                    }
                }
            }

            let existing = self.get_project_summary_raw(&meta.slug, true)?;
            let existing_active = existing.as_ref().filter(|p| p.deleted_at.is_none());
            let active_rev_no = existing_active
                .map(|p| p.current_revision_no)
                .unwrap_or(0);
            let existing_active_branch = existing_active
                .map(|p| p.active_branch.as_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(DEFAULT_BRANCH)
                .to_string();
            let target_branch = requested_branch
                .clone()
                .unwrap_or_else(|| existing_active_branch.clone());
            let existing_branch_ref = if existing_active.is_some() {
                self.get_project_ref_raw(&meta.slug, "branch", &target_branch)?
            } else {
                None
            };

            if let Some(expected) = input.expected_revision_no {
                let (actual_rev_no, actual_hash) = if requested_branch.is_none()
                    || target_branch == existing_active_branch
                {
                    let h = existing_active
                        .map(|p| p.content_hash.as_str())
                        .unwrap_or("")
                        .to_string();
                    (active_rev_no, h)
                } else if let Some(ref bref) = existing_branch_ref {
                    let h = self
                        .get_project_revision_by_id_raw(&bref.target_revision_id)?
                        .map(|r| r.content_hash)
                        .unwrap_or_default();
                    (bref.target_revision_no, h)
                } else {
                    let h = existing_active
                        .map(|p| p.content_hash.as_str())
                        .unwrap_or("")
                        .to_string();
                    (active_rev_no, h)
                };
                if expected != actual_rev_no {
                    return Err(VaultError::Conflict(format!(
                        "PROJECT_CONFLICT:{}:{actual_rev_no}:{actual_hash}: expected revision {expected}, actual {actual_rev_no}",
                        meta.slug
                    )));
                }
            }

            let parent_revision_id: Option<String> = if let Some(pno) = requested_parent_rev_no {
                let parent_rev = self
                    .get_project_revision_by_no_raw(&meta.slug, pno)?
                    .ok_or_else(|| {
                        VaultError::NotFound(format!(
                            "Parent revision {pno} not found for project '{}'",
                            meta.slug
                        ))
                    })?;
                Some(parent_rev.id)
            } else if let Some(ref bref) = existing_branch_ref {
                Some(bref.target_revision_id.clone())
            } else {
                existing
                    .as_ref()
                    .and_then(|p| p.current_revision_id.clone())
            };

            let metadata_value = meta.metadata.unwrap_or_else(|| {
                existing
                    .as_ref()
                    .map(|p| p.metadata.clone())
                    .unwrap_or_else(|| serde_json::json!({}))
            });
            let metadata_json = serde_json::to_string(&metadata_value)?;
            let now = Utc::now().to_rfc3339();

            let pre_update_refs = self.list_project_references_sorted_raw(&meta.slug)?;
            if let Some(ref refs) = prepared_refs {
                let existing_created: HashMap<String, String> = conn
                    .prepare("SELECT id, created_at FROM project_references WHERE project_slug = ?1")?
                    .query_map(params![meta.slug], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect::<Result<_, _>>()?;
                conn.execute(
                    "DELETE FROM project_references WHERE project_slug = ?1",
                    params![meta.slug],
                )?;
                for pr in refs {
                    let mut created_override = None;
                    if let Some(ref rid) = pr.id {
                        created_override = existing_created.get(rid).cloned();
                    }
                    let inserted = self.upsert_reference_in_tx(pr, &now)?;
                    if let Some(old_created) = created_override {
                        conn.execute(
                            "UPDATE project_references SET created_at = ?1 WHERE id = ?2",
                            params![old_created, inserted.id],
                        )?;
                    }
                }
            }
            let current_refs_sorted = self.list_project_references_sorted_raw(&meta.slug)?;
            let references_snapshot_json = serde_json::to_string(&current_refs_sorted)?;

            let mut skip_new_revision = false;
            if !force_new_revision {
                if let (Some(cur), Some(bref), Some(ref pid)) = (
                    existing_active,
                    existing_branch_ref.as_ref(),
                    parent_revision_id.as_ref(),
                ) {
                    if cur.active_branch == target_branch
                        && cur.current_revision_id.as_deref() == Some(bref.target_revision_id.as_str())
                        && bref.target_revision_id.as_str() == pid.as_str()
                        && cur.content_hash == content_hash
                    {
                        let cur_files = self.list_project_files_raw(pid)?;
                        let files_match = cur_files.len() == prepared_files.len()
                            && cur_files
                                .iter()
                                .zip(prepared_files.iter())
                                .all(|(a, b)| {
                                    a.rel_path == b.rel_path
                                        && a.blake3_hash == b.blake3_hash
                                        && a.raw_size == b.raw_size
                                        && a.file_role == b.file_role
                                        && a.is_executable == b.is_executable
                                });
                        if files_match {
                            let parent_rev = self.get_project_revision_by_id_raw(pid)?;
                            let refs_match = match parent_rev
                                .as_ref()
                                .map(|r| r.references_snapshot_json.trim())
                            {
                                Some(s) if !s.is_empty() => match parse_references_snapshot(s)? {
                                    Some(prev_snap) => {
                                        references_semantically_equal(
                                            &prev_snap,
                                            &current_refs_sorted,
                                        )
                                    }
                                    None => true,
                                },
                                _ => {
                                    prepared_refs.is_none()
                                        || references_semantically_equal(
                                            &pre_update_refs,
                                            &current_refs_sorted,
                                        )
                                }
                            };
                            skip_new_revision = refs_match;
                        }
                    }
                }
            }

            if skip_new_revision {
                conn.execute(
                    "UPDATE projects
                     SET name = ?1,
                         project_type = ?2,
                         status = ?3,
                         description = ?4,
                         tags_json = ?5,
                         local_dir = ?6,
                         cover_path = ?7,
                         source_node = ?8,
                         metadata_json = ?9,
                         updated_at = ?10
                     WHERE slug = ?11",
                    params![
                        meta.name,
                        meta.project_type,
                        meta.status,
                        meta.description,
                        tags_json,
                        meta.local_dir,
                        meta.cover_path,
                        meta.source_node,
                        metadata_json,
                        now,
                        meta.slug,
                    ],
                )?;
                if let Some(cur_rev_id) = existing_active.and_then(|p| p.current_revision_id.as_deref()) {
                    // On a no-op re-upload, never wipe an existing label or strip release protection;
                    // explicit clearing/unreleasing belongs in update_project_revision.
                    if let Some(lbl) = version_label_opt.as_deref().filter(|s| !s.is_empty()) {
                        conn.execute(
                            "UPDATE project_revisions SET version_label = ?1 WHERE id = ?2",
                            params![lbl, cur_rev_id],
                        )?;
                    }
                    if requested_is_release == Some(true) {
                        conn.execute(
                            "UPDATE project_revisions SET is_release = 1 WHERE id = ?1",
                            params![cur_rev_id],
                        )?;
                    }
                }
            } else {
                let next_rev_no = self.next_project_revision_no_raw(&meta.slug)?;
                let parent_files: Option<Vec<(String, String)>> = match parent_revision_id {
                    Some(ref pid) => Some(
                        self.list_project_files_raw(pid)?
                            .into_iter()
                            .map(|f| (f.rel_path, f.blake3_hash))
                            .collect(),
                    ),
                    None => None,
                };
                let changed_diff =
                    compute_changed_files_diff(parent_files.as_deref(), &prepared_files);
                let changed_files_json = serde_json::to_string(&changed_diff)?;
                let created_at = existing
                    .as_ref()
                    .map(|p| p.created_at.clone())
                    .unwrap_or_else(|| now.clone());
                let rev_id = Uuid::new_v4().to_string();
                let new_version_label = version_label_opt.clone().unwrap_or_default();
                let new_is_release = requested_is_release.unwrap_or(false);

                conn.execute(
                    "INSERT INTO project_revisions (
                        id, project_slug, revision_no, parent_revision_id, content_hash,
                        changelog, source_node, file_count, total_bytes, changed_files_json,
                        created_at, branch_name, version_label, is_release, references_snapshot_json
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                    params![
                        rev_id,
                        meta.slug,
                        next_rev_no as i64,
                        parent_revision_id,
                        content_hash,
                        changelog,
                        meta.source_node,
                        file_count as i64,
                        total_bytes_i64,
                        changed_files_json,
                        now,
                        target_branch,
                        new_version_label,
                        if new_is_release { 1 } else { 0 },
                        references_snapshot_json,
                    ],
                )?;

                {
                    let mut insert_file_stmt = conn.prepare_cached(
                        "INSERT INTO project_revision_files (
                            revision_id, rel_path, blake3_hash, raw_size, file_role, is_executable
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    )?;
                    for f in &prepared_files {
                        insert_file_stmt.execute(params![
                            rev_id,
                            f.rel_path,
                            f.blake3_hash,
                            f.raw_size as i64,
                            f.file_role,
                            if f.is_executable { 1 } else { 0 },
                        ])?;
                    }
                }

                conn.execute(
                    "INSERT INTO projects (
                        slug, name, project_type, status, description, tags_json,
                        local_dir, cover_path, current_revision_id, current_revision_no,
                        content_hash, file_count, total_bytes, source_node, metadata_json,
                        created_at, updated_at, deleted_at, active_branch
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, NULL, ?18)
                     ON CONFLICT(slug) DO UPDATE SET
                        name = excluded.name,
                        project_type = excluded.project_type,
                        status = excluded.status,
                        description = excluded.description,
                        tags_json = excluded.tags_json,
                        local_dir = excluded.local_dir,
                        cover_path = excluded.cover_path,
                        current_revision_id = excluded.current_revision_id,
                        current_revision_no = excluded.current_revision_no,
                        content_hash = excluded.content_hash,
                        file_count = excluded.file_count,
                        total_bytes = excluded.total_bytes,
                        source_node = excluded.source_node,
                        metadata_json = excluded.metadata_json,
                        updated_at = excluded.updated_at,
                        deleted_at = NULL,
                        active_branch = excluded.active_branch",
                    params![
                        meta.slug,
                        meta.name,
                        meta.project_type,
                        meta.status,
                        meta.description,
                        tags_json,
                        meta.local_dir,
                        meta.cover_path,
                        rev_id,
                        next_rev_no as i64,
                        content_hash,
                        file_count as i64,
                        total_bytes_i64,
                        meta.source_node,
                        metadata_json,
                        created_at,
                        now,
                        target_branch,
                    ],
                )?;

                self.upsert_project_ref_in_tx(
                    &meta.slug,
                    "branch",
                    &target_branch,
                    &rev_id,
                    target_branch == DEFAULT_BRANCH,
                    &now,
                )?;

                let _ = self.recompute_blob_ref_counts()?;
            }
            Ok(())
        })();

        if let Err(err) = tx_res {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(err);
        }
        conn.execute_batch("COMMIT")?;

        self.get_project(&meta.slug, None, false)
    }

    // -------------------------------------------------------------------------
    // Project Version Management (v0.4.0)
    // -------------------------------------------------------------------------

    pub fn create_project_ref(
        &self,
        slug: &str,
        input: CreateProjectRefInput,
    ) -> VaultResult<ProjectDetail> {
        let slug_clean = slug.trim();
        let kind = validate_ref_kind(&input.kind)?;
        let name = validate_ref_name(&input.name)?;
        let now = Utc::now().to_rfc3339();

        let conn = self.connection();
        conn.execute_batch("BEGIN IMMEDIATE")?;
        let tx_res: VaultResult<()> = (|| {
            let project = self
                .get_project_summary_raw(slug_clean, false)?
                .ok_or_else(|| VaultError::NotFound(format!("Project not found: {slug_clean}")))?;
            let target_rev = self
                .get_project_revision_by_no_raw(slug_clean, input.target_revision_no)?
                .ok_or_else(|| {
                    VaultError::NotFound(format!(
                        "Revision {} not found for project '{slug_clean}'",
                        input.target_revision_no
                    ))
                })?;

            let existing = self.get_project_ref_raw(slug_clean, &kind, &name)?;
            if existing.is_some() && !input.force {
                return Err(VaultError::Conflict(format!(
                    "Project ref '{kind}/{name}' already exists for '{slug_clean}'"
                )));
            }

            let is_protected = kind == "branch" && name == DEFAULT_BRANCH;
            self.upsert_project_ref_in_tx(
                slug_clean,
                &kind,
                &name,
                &target_rev.id,
                is_protected,
                &now,
            )?;

            if kind == "branch" && name == project.active_branch {
                self.sync_project_head_in_tx(slug_clean, &name, &target_rev, &now)?;
            } else {
                conn.execute(
                    "UPDATE projects SET updated_at = ?1 WHERE slug = ?2",
                    params![now, slug_clean],
                )?;
            }
            Ok(())
        })();

        if let Err(err) = tx_res {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(err);
        }
        conn.execute_batch("COMMIT")?;

        self.get_project(slug_clean, None, false)
    }

    pub fn delete_project_ref(
        &self,
        slug: &str,
        kind: &str,
        name: &str,
    ) -> VaultResult<ProjectDetail> {
        let slug_clean = slug.trim();
        let kind_clean = validate_ref_kind(kind)?;
        let name_clean = name.trim();
        if name_clean.is_empty() {
            return Err(VaultError::InvalidArgument(
                "Project ref name must not be empty".to_string(),
            ));
        }
        let now = Utc::now().to_rfc3339();

        let conn = self.connection();
        conn.execute_batch("BEGIN IMMEDIATE")?;
        let tx_res: VaultResult<()> = (|| {
            let project = self
                .get_project_summary_raw(slug_clean, false)?
                .ok_or_else(|| VaultError::NotFound(format!("Project not found: {slug_clean}")))?;
            let existing = self
                .get_project_ref_raw(slug_clean, &kind_clean, name_clean)?
                .ok_or_else(|| {
                    VaultError::NotFound(format!(
                        "Project ref '{kind_clean}/{name_clean}' not found for '{slug_clean}'"
                    ))
                })?;

            if kind_clean == "branch" && name_clean == DEFAULT_BRANCH {
                return Err(VaultError::Conflict(
                    "Cannot delete protected default branch 'main'".to_string(),
                ));
            }
            if existing.is_protected {
                return Err(VaultError::Conflict(format!(
                    "Cannot delete protected ref '{kind_clean}/{name_clean}'"
                )));
            }
            if kind_clean == "branch" && name_clean == project.active_branch {
                return Err(VaultError::Conflict(format!(
                    "Cannot delete currently active branch '{name_clean}'; switch branch first"
                )));
            }

            conn.execute(
                "DELETE FROM project_refs WHERE project_slug = ?1 AND kind = ?2 AND name = ?3",
                params![slug_clean, kind_clean, name_clean],
            )?;
            conn.execute(
                "UPDATE projects SET updated_at = ?1 WHERE slug = ?2",
                params![now, slug_clean],
            )?;
            Ok(())
        })();

        if let Err(err) = tx_res {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(err);
        }
        conn.execute_batch("COMMIT")?;

        self.get_project(slug_clean, None, false)
    }

    pub fn switch_project_branch(
        &self,
        slug: &str,
        branch_name: &str,
    ) -> VaultResult<ProjectDetail> {
        let slug_clean = slug.trim();
        let branch = validate_ref_name(branch_name)?;
        let now = Utc::now().to_rfc3339();

        let conn = self.connection();
        conn.execute_batch("BEGIN IMMEDIATE")?;
        let tx_res: VaultResult<()> = (|| {
            let _project = self
                .get_project_summary_raw(slug_clean, false)?
                .ok_or_else(|| VaultError::NotFound(format!("Project not found: {slug_clean}")))?;
            let bref = self
                .get_project_ref_raw(slug_clean, "branch", &branch)?
                .ok_or_else(|| {
                    VaultError::NotFound(format!(
                        "Branch '{branch}' not found for project '{slug_clean}'"
                    ))
                })?;
            let target_rev = self
                .get_project_revision_by_id_raw(&bref.target_revision_id)?
                .ok_or_else(|| {
                    VaultError::NotFound(format!(
                        "Target revision '{}' for branch '{branch}' not found",
                        bref.target_revision_id
                    ))
                })?;
            self.sync_project_head_in_tx(slug_clean, &branch, &target_rev, &now)?;
            Ok(())
        })();

        if let Err(err) = tx_res {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(err);
        }
        conn.execute_batch("COMMIT")?;

        self.get_project(slug_clean, None, false)
    }

    pub fn update_project_revision(
        &self,
        slug: &str,
        revision_no: u64,
        input: UpdateProjectRevisionInput,
    ) -> VaultResult<ProjectDetail> {
        let slug_clean = slug.trim();
        let new_label = input
            .version_label
            .as_deref()
            .map(validate_version_label)
            .transpose()?;
        let new_changelog = input.changelog.as_deref().map(|s| s.trim().to_string());
        let now = Utc::now().to_rfc3339();

        let conn = self.connection();
        conn.execute_batch("BEGIN IMMEDIATE")?;
        let tx_res: VaultResult<()> = (|| {
            let _project = self
                .get_project_summary_raw(slug_clean, false)?
                .ok_or_else(|| VaultError::NotFound(format!("Project not found: {slug_clean}")))?;
            let rev = self
                .get_project_revision_by_no_raw(slug_clean, revision_no)?
                .ok_or_else(|| {
                    VaultError::NotFound(format!(
                        "Revision {revision_no} not found for project '{slug_clean}'"
                    ))
                })?;

            let final_label = new_label.unwrap_or(rev.version_label);
            let final_changelog = new_changelog.unwrap_or(rev.changelog);
            let final_is_release = input.is_release.unwrap_or(rev.is_release);

            conn.execute(
                "UPDATE project_revisions
                 SET version_label = ?1,
                     changelog = ?2,
                     is_release = ?3
                 WHERE id = ?4",
                params![
                    final_label,
                    final_changelog,
                    if final_is_release { 1 } else { 0 },
                    rev.id,
                ],
            )?;
            conn.execute(
                "UPDATE projects SET updated_at = ?1 WHERE slug = ?2",
                params![now, slug_clean],
            )?;
            Ok(())
        })();

        if let Err(err) = tx_res {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(err);
        }
        conn.execute_batch("COMMIT")?;

        self.get_project(slug_clean, None, false)
    }

    pub fn compare_project_revisions(
        &self,
        slug: &str,
        from_rev_no: u64,
        to_rev_no: u64,
    ) -> VaultResult<ProjectRevisionDiff> {
        let slug_clean = slug.trim();
        let _project = self
            .get_project_summary_raw(slug_clean, false)?
            .ok_or_else(|| VaultError::NotFound(format!("Project not found: {slug_clean}")))?;
        let from_rev = self
            .get_project_revision_by_no_raw(slug_clean, from_rev_no)?
            .ok_or_else(|| {
                VaultError::NotFound(format!(
                    "Revision {from_rev_no} not found for project '{slug_clean}'"
                ))
            })?;
        let to_rev = self
            .get_project_revision_by_no_raw(slug_clean, to_rev_no)?
            .ok_or_else(|| {
                VaultError::NotFound(format!(
                    "Revision {to_rev_no} not found for project '{slug_clean}'"
                ))
            })?;

        let from_files = self.list_project_files_raw(&from_rev.id)?;
        let to_files = self.list_project_files_raw(&to_rev.id)?;
        let from_map: HashMap<&str, &ProjectFileEntry> = from_files
            .iter()
            .map(|f| (f.rel_path.as_str(), f))
            .collect();
        let to_map: HashMap<&str, &ProjectFileEntry> =
            to_files.iter().map(|f| (f.rel_path.as_str(), f)).collect();

        let mut added_files = Vec::new();
        let mut modified_files = Vec::new();
        let mut removed_files = Vec::new();
        let mut unchanged_count = 0u64;
        let mut total_size_delta = 0i64;

        for (path, tf) in &to_map {
            match from_map.get(path) {
                None => {
                    let delta = i64::try_from(tf.raw_size).unwrap_or(i64::MAX);
                    total_size_delta = total_size_delta.saturating_add(delta);
                    added_files.push(ProjectFileDiffItem {
                        rel_path: (*path).to_string(),
                        file_role: tf.file_role.clone(),
                        old_hash: None,
                        new_hash: Some(tf.blake3_hash.clone()),
                        old_size: None,
                        new_size: Some(tf.raw_size),
                        size_delta: delta,
                    });
                }
                Some(ff) => {
                    if !ff.blake3_hash.eq_ignore_ascii_case(&tf.blake3_hash)
                        || ff.raw_size != tf.raw_size
                    {
                        let delta = (tf.raw_size as i128 - ff.raw_size as i128)
                            .clamp(i64::MIN as i128, i64::MAX as i128)
                            as i64;
                        total_size_delta = total_size_delta.saturating_add(delta);
                        modified_files.push(ProjectFileDiffItem {
                            rel_path: (*path).to_string(),
                            file_role: tf.file_role.clone(),
                            old_hash: Some(ff.blake3_hash.clone()),
                            new_hash: Some(tf.blake3_hash.clone()),
                            old_size: Some(ff.raw_size),
                            new_size: Some(tf.raw_size),
                            size_delta: delta,
                        });
                    } else {
                        unchanged_count += 1;
                    }
                }
            }
        }
        for (path, ff) in &from_map {
            if !to_map.contains_key(path) {
                let delta = -i64::try_from(ff.raw_size).unwrap_or(i64::MAX);
                total_size_delta = total_size_delta.saturating_add(delta);
                removed_files.push(ProjectFileDiffItem {
                    rel_path: (*path).to_string(),
                    file_role: ff.file_role.clone(),
                    old_hash: Some(ff.blake3_hash.clone()),
                    new_hash: None,
                    old_size: Some(ff.raw_size),
                    new_size: None,
                    size_delta: delta,
                });
            }
        }

        added_files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
        modified_files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
        removed_files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));

        let from_refs = parse_references_snapshot(&from_rev.references_snapshot_json)?
            .unwrap_or_default();
        let to_refs =
            parse_references_snapshot(&to_rev.references_snapshot_json)?.unwrap_or_default();
        let ref_diffs = compute_reference_diffs(&from_refs, &to_refs);

        Ok(ProjectRevisionDiff {
            project_slug: slug_clean.to_string(),
            from_revision_no: from_rev.revision_no,
            to_revision_no: to_rev.revision_no,
            from_branch: from_rev.branch_name,
            to_branch: to_rev.branch_name,
            from_label: from_rev.version_label,
            to_label: to_rev.version_label,
            added_files,
            modified_files,
            removed_files,
            unchanged_count,
            total_size_delta,
            ref_diffs,
        })
    }

    pub fn rollback_project_revision(
        &self,
        slug: &str,
        input: RollbackProjectRevisionInput,
    ) -> VaultResult<ProjectDetail> {
        let slug_clean = slug.trim();
        let requested_branch = match input.branch_name.as_deref().map(str::trim) {
            Some(b) if !b.is_empty() => Some(validate_ref_name(b)?),
            _ => None,
        };
        let version_label = input
            .version_label
            .as_deref()
            .map(validate_version_label)
            .transpose()?
            .unwrap_or_default();
        let changelog = input
            .changelog
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("回滚至 r{}", input.target_revision_no));
        let now = Utc::now().to_rfc3339();

        let conn = self.connection();
        conn.execute_batch("BEGIN IMMEDIATE")?;
        let tx_res: VaultResult<()> = (|| {
            let project = self
                .get_project_summary_raw(slug_clean, false)?
                .ok_or_else(|| VaultError::NotFound(format!("Project not found: {slug_clean}")))?;
            let target_branch = requested_branch.unwrap_or_else(|| {
                if project.active_branch.trim().is_empty() {
                    DEFAULT_BRANCH.to_string()
                } else {
                    project.active_branch.clone()
                }
            });
            let target_rev = self
                .get_project_revision_by_no_raw(slug_clean, input.target_revision_no)?
                .ok_or_else(|| {
                    VaultError::NotFound(format!(
                        "Revision {} not found for project '{slug_clean}'",
                        input.target_revision_no
                    ))
                })?;
            let target_files = self.list_project_files_raw(&target_rev.id)?;

            // Verify all target blobs exist with exact sizes before writing the rollback revision.
            {
                let mut blob_stmt =
                    conn.prepare_cached("SELECT raw_size FROM blobs WHERE blake3_hash = ?1")?;
                for f in &target_files {
                    let blob_raw_size: Option<i64> = blob_stmt
                        .query_row(params![&f.blake3_hash], |row| row.get(0))
                        .optional()?;
                    let blob_raw_size = blob_raw_size
                        .map(|v| v.max(0) as u64)
                        .ok_or_else(|| VaultError::BlobMissing {
                            path: PathBuf::from(format!("blobs/{}", f.blake3_hash)),
                            hash: f.blake3_hash.clone(),
                        })?;
                    if blob_raw_size != f.raw_size {
                        return Err(VaultError::InvalidArgument(format!(
                            "raw_size mismatch for '{}' ({}): manifest declared {}, blob has {}",
                            f.rel_path, f.blake3_hash, f.raw_size, blob_raw_size
                        )));
                    }
                }
            }

            let parent_revision_id = self
                .get_project_ref_raw(slug_clean, "branch", &target_branch)?
                .map(|r| r.target_revision_id)
                .or_else(|| project.current_revision_id.clone());

            if input.restore_references {
                if let Some(snap_refs) =
                    parse_references_snapshot(&target_rev.references_snapshot_json)?
                {
                    conn.execute(
                        "DELETE FROM project_references WHERE project_slug = ?1",
                        params![slug_clean],
                    )?;
                    for sr in &snap_refs {
                        let ref_id = if sr.id.trim().is_empty() {
                            Uuid::new_v4().to_string()
                        } else {
                            sr.id.trim().to_string()
                        };
                        let created_at = if sr.created_at.trim().is_empty() {
                            now.clone()
                        } else {
                            sr.created_at.clone()
                        };
                        conn.execute(
                            "INSERT INTO project_references (
                                id, project_slug, ref_kind, role_label, target_type, target_id,
                                target_commit_id, target_branch, display_name, notes, required,
                                created_at, updated_at
                             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                            params![
                                ref_id,
                                slug_clean,
                                sr.ref_kind,
                                sr.role_label,
                                sr.target_type,
                                sr.target_id,
                                sr.target_commit_id,
                                sr.target_branch,
                                sr.display_name,
                                sr.notes,
                                if sr.required { 1 } else { 0 },
                                created_at,
                                now,
                            ],
                        )?;
                    }
                }
            }

            let current_refs_sorted = self.list_project_references_sorted_raw(slug_clean)?;
            let references_snapshot_json = serde_json::to_string(&current_refs_sorted)?;

            let next_rev_no = self.next_project_revision_no_raw(slug_clean)?;
            let parent_files: Option<Vec<(String, String)>> = match parent_revision_id {
                Some(ref pid) => Some(
                    self.list_project_files_raw(pid)?
                        .into_iter()
                        .map(|f| (f.rel_path, f.blake3_hash))
                        .collect(),
                ),
                None => None,
            };
            let changed_diff = compute_changed_files_diff(parent_files.as_deref(), &target_files);
            let changed_files_json = serde_json::to_string(&changed_diff)?;
            let source_node = input
                .source_node
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&project.source_node)
                .to_string();
            let total_bytes: u64 = target_files
                .iter()
                .try_fold(0u64, |acc, f| acc.checked_add(f.raw_size))
                .ok_or_else(|| {
                    VaultError::InvalidArgument("Project total_bytes overflow".to_string())
                })?;
            let total_bytes_i64 = i64::try_from(total_bytes).map_err(|_| {
                VaultError::InvalidArgument("Project total_bytes exceeds i64 range".to_string())
            })?;
            let hash_inputs: Vec<(String, String, u64)> = target_files
                .iter()
                .map(|f| (f.rel_path.clone(), f.blake3_hash.clone(), f.raw_size))
                .collect();
            let content_hash = compute_project_content_hash(&hash_inputs);
            let rev_id = Uuid::new_v4().to_string();

            conn.execute(
                "INSERT INTO project_revisions (
                    id, project_slug, revision_no, parent_revision_id, content_hash,
                    changelog, source_node, file_count, total_bytes, changed_files_json,
                    created_at, branch_name, version_label, is_release, references_snapshot_json
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, 0, ?14)",
                params![
                    rev_id,
                    slug_clean,
                    next_rev_no as i64,
                    parent_revision_id,
                    content_hash,
                    changelog,
                    source_node,
                    target_files.len() as i64,
                    total_bytes_i64,
                    changed_files_json,
                    now,
                    target_branch,
                    version_label,
                    references_snapshot_json,
                ],
            )?;

            {
                let mut insert_file_stmt = conn.prepare_cached(
                    "INSERT INTO project_revision_files (
                        revision_id, rel_path, blake3_hash, raw_size, file_role, is_executable
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )?;
                for f in &target_files {
                    insert_file_stmt.execute(params![
                        rev_id,
                        f.rel_path,
                        f.blake3_hash,
                        f.raw_size as i64,
                        f.file_role,
                        if f.is_executable { 1 } else { 0 },
                    ])?;
                }
            }

            self.upsert_project_ref_in_tx(
                slug_clean,
                "branch",
                &target_branch,
                &rev_id,
                target_branch == DEFAULT_BRANCH,
                &now,
            )?;

            conn.execute(
                "UPDATE projects
                 SET active_branch = ?1,
                     current_revision_id = ?2,
                     current_revision_no = ?3,
                     content_hash = ?4,
                     file_count = ?5,
                     total_bytes = ?6,
                     source_node = ?7,
                     updated_at = ?8
                 WHERE slug = ?9",
                params![
                    target_branch,
                    rev_id,
                    next_rev_no as i64,
                    content_hash,
                    target_files.len() as i64,
                    total_bytes_i64,
                    source_node,
                    now,
                    slug_clean,
                ],
            )?;

            let _ = self.recompute_blob_ref_counts()?;
            Ok(())
        })();

        if let Err(err) = tx_res {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(err);
        }
        conn.execute_batch("COMMIT")?;

        self.get_project(slug_clean, None, false)
    }

    pub fn prune_project_revisions(
        &self,
        slug: &str,
        input: PruneProjectRevisionsInput,
    ) -> VaultResult<PruneProjectRevisionsResult> {
        let slug_clean = slug.trim();
        if input.revision_nos.is_empty() && input.keep_latest_per_branch.is_none() {
            return Err(VaultError::InvalidArgument(
                "prune_project_revisions requires either revisionNos or keepLatestPerBranch"
                    .to_string(),
            ));
        }
        let now = Utc::now().to_rfc3339();

        let conn = self.connection();
        conn.execute_batch("BEGIN IMMEDIATE")?;
        let tx_res: VaultResult<PruneProjectRevisionsResult> = (|| {
            let project = self
                .get_project_summary_raw(slug_clean, false)?
                .ok_or_else(|| VaultError::NotFound(format!("Project not found: {slug_clean}")))?;
            let revisions = self.list_project_revisions_raw(slug_clean)?;
            let refs = self.list_project_refs_raw(slug_clean)?;

            let mut protected_reasons: HashMap<String, Vec<String>> = HashMap::new();
            if let Some(ref cur_id) = project.current_revision_id {
                protected_reasons
                    .entry(cur_id.clone())
                    .or_default()
                    .push("current".to_string());
            }
            for r in &refs {
                protected_reasons
                    .entry(r.target_revision_id.clone())
                    .or_default()
                    .push(format!("{}:{}", r.kind, r.name));
            }
            for rev in &revisions {
                if rev.is_release {
                    protected_reasons
                        .entry(rev.id.clone())
                        .or_default()
                        .push("release".to_string());
                }
            }

            let mut candidate_nos: HashSet<u64> = input.revision_nos.iter().copied().collect();
            if let Some(keep_latest) = input.keep_latest_per_branch {
                let mut by_branch: HashMap<&str, Vec<&ProjectRevision>> = HashMap::new();
                for rev in &revisions {
                    by_branch
                        .entry(rev.branch_name.as_str())
                        .or_default()
                        .push(rev);
                }
                for (_branch, mut revs) in by_branch {
                    revs.sort_by(|a, b| b.revision_no.cmp(&a.revision_no));
                    for rev in revs.into_iter().skip(keep_latest) {
                        candidate_nos.insert(rev.revision_no);
                    }
                }
            }

            let mut delete_ids: HashSet<String> = HashSet::new();
            let mut deleted_revision_nos: Vec<u64> = Vec::new();
            let mut skipped_protected: Vec<String> = Vec::new();

            let mut revs_asc: Vec<&ProjectRevision> = revisions.iter().collect();
            revs_asc.sort_by_key(|r| r.revision_no);
            for rev in revs_asc {
                if !candidate_nos.contains(&rev.revision_no) {
                    continue;
                }
                if let Some(reasons) = protected_reasons.get(&rev.id) {
                    let mut uniq = reasons.clone();
                    uniq.sort();
                    uniq.dedup();
                    skipped_protected.push(format!("r{} ({})", rev.revision_no, uniq.join(", ")));
                } else {
                    delete_ids.insert(rev.id.clone());
                    deleted_revision_nos.push(rev.revision_no);
                }
            }

            if delete_ids.is_empty() {
                return Ok(PruneProjectRevisionsResult {
                    ok: true,
                    slug: slug_clean.to_string(),
                    deleted_revision_nos,
                    skipped_protected,
                    freed_blob_candidates: 0,
                });
            }

            // Ensure ref counts are exact before deletion, and capture hashes referenced by deleted revisions.
            let _ = self.recompute_blob_ref_counts()?;
            let mut candidate_hashes_prev_positive: HashSet<String> = HashSet::new();
            for del_id in &delete_ids {
                let mut stmt = conn.prepare(
                    "SELECT DISTINCT prf.blake3_hash, b.ref_count
                     FROM project_revision_files prf
                     JOIN blobs b ON b.blake3_hash = prf.blake3_hash
                     WHERE prf.revision_id = ?1",
                )?;
                let rows = stmt.query_map(params![del_id], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
                })?;
                for row in rows {
                    let (h, rc) = row?;
                    if rc > 0 {
                        candidate_hashes_prev_positive.insert(h.trim().to_ascii_lowercase());
                    }
                }
            }

            // Re-parent surviving children to nearest surviving ancestor so the DAG remains connected.
            let parent_map: HashMap<String, Option<String>> = revisions
                .iter()
                .map(|r| (r.id.clone(), r.parent_revision_id.clone()))
                .collect();
            for rev in &revisions {
                if delete_ids.contains(&rev.id) {
                    continue;
                }
                let Some(ref immediate_parent) = rev.parent_revision_id else {
                    continue;
                };
                if !delete_ids.contains(immediate_parent) {
                    continue;
                }
                let mut cursor: Option<String> = Some(immediate_parent.clone());
                let mut visited: HashSet<String> = HashSet::new();
                while let Some(pid) = cursor {
                    if !delete_ids.contains(&pid) {
                        cursor = Some(pid);
                        break;
                    }
                    if !visited.insert(pid.clone()) {
                        cursor = None;
                        break;
                    }
                    cursor = parent_map.get(&pid).cloned().flatten();
                }
                conn.execute(
                    "UPDATE project_revisions SET parent_revision_id = ?1 WHERE id = ?2",
                    params![cursor, rev.id],
                )?;
            }

            for del_id in &delete_ids {
                conn.execute(
                    "DELETE FROM project_revision_files WHERE revision_id = ?1",
                    params![del_id],
                )?;
                conn.execute(
                    "DELETE FROM project_revisions WHERE id = ?1",
                    params![del_id],
                )?;
            }
            conn.execute(
                "UPDATE projects SET updated_at = ?1 WHERE slug = ?2",
                params![now, slug_clean],
            )?;

            let unref_after = self.recompute_blob_ref_counts()?;
            let freed_blob_candidates = unref_after
                .iter()
                .filter(|b| {
                    candidate_hashes_prev_positive.contains(&b.blake3_hash.trim().to_ascii_lowercase())
                })
                .count() as u64;

            Ok(PruneProjectRevisionsResult {
                ok: true,
                slug: slug_clean.to_string(),
                deleted_revision_nos,
                skipped_protected,
                freed_blob_candidates,
            })
        })();

        match tx_res {
            Ok(result) => {
                conn.execute_batch("COMMIT")?;
                Ok(result)
            }
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    pub fn delete_project(&self, slug: &str) -> VaultResult<bool> {
        let slug_clean = slug.trim();
        if slug_clean.is_empty() {
            return Ok(false);
        }
        let now = Utc::now().to_rfc3339();
        let conn = self.connection();
        conn.execute_batch("BEGIN IMMEDIATE")?;
        let tx_res: VaultResult<bool> = (|| {
            let affected = conn.execute(
                "UPDATE projects
                 SET deleted_at = ?1, updated_at = ?1
                 WHERE slug = ?2 AND deleted_at IS NULL",
                params![now, slug_clean],
            )?;
            if affected > 0 {
                let _ = self.recompute_blob_ref_counts()?;
            }
            Ok(affected > 0)
        })();

        match tx_res {
            Ok(deleted) => {
                conn.execute_batch("COMMIT")?;
                Ok(deleted)
            }
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    pub fn upsert_project_reference(
        &self,
        input: UpsertProjectReferenceInput,
    ) -> VaultResult<ProjectReferenceRecord> {
        let prep = validate_reference_input(input, None)?;
        let now = Utc::now().to_rfc3339();
        let conn = self.connection();
        conn.execute_batch("BEGIN IMMEDIATE")?;
        let tx_res: VaultResult<ProjectReferenceRecord> = (|| {
            let exists = self
                .get_project_summary_raw(&prep.project_slug, false)?
                .is_some();
            if !exists {
                return Err(VaultError::NotFound(format!(
                    "Project not found: {}",
                    prep.project_slug
                )));
            }
            let record = self.upsert_reference_in_tx(&prep, &now)?;
            conn.execute(
                "UPDATE projects SET updated_at = ?1 WHERE slug = ?2",
                params![now, prep.project_slug],
            )?;
            Ok(record)
        })();

        match tx_res {
            Ok(rec) => {
                conn.execute_batch("COMMIT")?;
                Ok(rec)
            }
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    pub fn delete_project_reference(&self, project_slug: &str, ref_id: &str) -> VaultResult<bool> {
        let slug_clean = project_slug.trim();
        let id_clean = ref_id.trim();
        if slug_clean.is_empty() || id_clean.is_empty() {
            return Ok(false);
        }
        let now = Utc::now().to_rfc3339();
        let conn = self.connection();
        conn.execute_batch("BEGIN IMMEDIATE")?;
        let tx_res: VaultResult<bool> = (|| {
            let affected = conn.execute(
                "DELETE FROM project_references WHERE project_slug = ?1 AND id = ?2",
                params![slug_clean, id_clean],
            )?;
            if affected > 0 {
                conn.execute(
                    "UPDATE projects SET updated_at = ?1 WHERE slug = ?2",
                    params![now, slug_clean],
                )?;
            }
            Ok(affected > 0)
        })();

        match tx_res {
            Ok(deleted) => {
                conn.execute_batch("COMMIT")?;
                Ok(deleted)
            }
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    /// Returns all distinct BLAKE3 hashes referenced by any revision of an active
    /// (non-deleted) project so GC, history deletion, and edge-mirror LRU never evict them.
    pub fn list_project_referenced_hashes(&self) -> VaultResult<HashSet<String>> {
        let mut stmt = self.connection().prepare(
            "SELECT DISTINCT prf.blake3_hash
             FROM project_revision_files prf
             JOIN project_revisions pr ON pr.id = prf.revision_id
             JOIN projects p ON p.slug = pr.project_slug
             WHERE p.deleted_at IS NULL",
        )?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut set = HashSet::new();
        for r in rows {
            let h = r?.trim().to_ascii_lowercase();
            if !h.is_empty() {
                set.insert(h);
            }
        }
        Ok(set)
    }

    fn count_missing_version_blobs(
        &self,
        version: &Version,
        cas: &CasStore,
    ) -> VaultResult<(bool, u64)> {
        let files = self.list_version_files(&version.id)?;
        let mut checked = HashSet::new();
        let mut missing_blobs: u64 = 0;
        for vf in &files {
            let h = vf.blake3_hash.trim().to_ascii_lowercase();
            if h.is_empty() || !checked.insert(h.clone()) {
                continue;
            }
            if !is_archived_file_available(self, cas, &h) {
                missing_blobs += 1;
            }
        }
        if version.sync_state != CommitSyncState::Complete {
            let unuploaded = version.total_files.saturating_sub(version.uploaded_files);
            return Ok((false, missing_blobs.max(unuploaded)));
        }
        Ok((missing_blobs == 0, missing_blobs))
    }

    fn latest_commit_id_for_branch(
        &self,
        asset_id: Option<&str>,
        variant_id: &str,
        branch: &str,
    ) -> VaultResult<Option<String>> {
        if let Some(aid) = asset_id {
            if let Some(ref_rec) = self.get_ref(aid, RefKind::Branch, branch)? {
                return Ok(Some(ref_rec.target_version_id));
            }
        }
        Ok(self
            .list_versions_on_branch(variant_id, branch)?
            .into_iter()
            .next()
            .map(|v| v.id))
    }

    fn evaluate_version_reference(
        &self,
        cas: &CasStore,
        mut item: ProjectReferenceCheckItem,
        asset_id: Option<String>,
        variant_id: String,
        target_version: Version,
        is_pinned: bool,
        branch_hint: &str,
    ) -> VaultResult<ProjectReferenceCheckItem> {
        let branch = if branch_hint.is_empty() {
            target_version.branch_name.as_str()
        } else {
            branch_hint
        };
        let latest_commit_id =
            self.latest_commit_id_for_branch(asset_id.as_deref(), &variant_id, branch)?;
        item.latest_commit_id = latest_commit_id.clone().or_else(|| Some(target_version.id.clone()));

        let (hydrated, missing_count) = self.count_missing_version_blobs(&target_version, cas)?;
        if !hydrated {
            item.status = "not_hydrated".to_string();
            item.missing_blob_count = missing_count;
            item.message = if target_version.sync_state != CommitSyncState::Complete {
                format!(
                    "版本 {} 尚未完整同步到本地 (state={}, missing={missing_count})",
                    target_version.id,
                    target_version.sync_state.as_str()
                )
            } else {
                format!(
                    "版本 {} 有 {missing_count} 个本地 CAS 对象缺失",
                    target_version.id
                )
            };
            return Ok(item);
        }

        if is_pinned {
            if let Some(ref latest) = latest_commit_id {
                if latest != &target_version.id {
                    item.status = "outdated".to_string();
                    item.message = format!(
                        "当前固定版本 {}，分支 '{branch}' 已有新版本 {latest}",
                        target_version.id
                    );
                    return Ok(item);
                }
            }
        }

        item.status = "ok".to_string();
        item.message = "依赖元数据完整且本地 CAS 已就绪".to_string();
        Ok(item)
    }

    fn resolve_asset_variant_name(
        &self,
        id_or_variant: &str,
    ) -> VaultResult<Option<(Option<String>, String, String)>> {
        let asset_row: Option<(String, Option<String>, String)> = self
            .connection()
            .query_row(
                "SELECT id, legacy_variant_id, name FROM assets WHERE id = ?1 OR legacy_variant_id = ?1 LIMIT 1",
                params![id_or_variant],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        if let Some((aid, legacy_vid, name)) = asset_row {
            let vid = legacy_vid.unwrap_or_else(|| aid.clone());
            return Ok(Some((Some(aid), vid, name)));
        }
        let variant_row: Option<(String, String)> = self
            .connection()
            .query_row(
                "SELECT id, name FROM variants WHERE id = ?1 LIMIT 1",
                params![id_or_variant],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some((vid, name)) = variant_row {
            let aid: Option<String> = self
                .connection()
                .query_row(
                    "SELECT id FROM assets WHERE legacy_variant_id = ?1 LIMIT 1",
                    params![vid],
                    |row| row.get(0),
                )
                .optional()?;
            return Ok(Some((aid, vid, name)));
        }
        Ok(None)
    }

    fn check_tool_bundle_reference(
        &self,
        cas: &CasStore,
        mut item: ProjectReferenceCheckItem,
    ) -> VaultResult<ProjectReferenceCheckItem> {
        let target_slug = item.target_id.trim().to_string();
        if target_slug.is_empty() {
            item.status = "missing_metadata".to_string();
            item.message = "tool_bundle 引用缺少 targetId".to_string();
            return Ok(item);
        }
        let bundle = self
            .connection()
            .query_row(
                "SELECT name, current_revision_id, current_revision_no
                 FROM tool_bundles WHERE slug = ?1 AND deleted_at IS NULL",
                params![target_slug],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, i64>(2)?.max(0) as u64,
                    ))
                },
            )
            .optional()?;
        let Some((bundle_name, current_rev_id, current_rev_no)) = bundle else {
            item.status = "missing_metadata".to_string();
            item.message = format!("工具包 '{target_slug}' 不存在或已删除");
            return Ok(item);
        };
        item.resolved_name = Some(bundle_name);
        item.latest_revision_no = Some(current_rev_no);
        if current_rev_no > 0 {
            item.latest_commit_id = Some(format!("r{current_rev_no}"));
        }

        let target_rev_str = item.target_commit_id.trim().to_string();
        let (check_rev_id, check_rev_no, is_pinned): (Option<String>, u64, bool) =
            if target_rev_str.is_empty() {
                (current_rev_id, current_rev_no, false)
            } else if let Some(pinned_no) = parse_tool_revision_no(&target_rev_str) {
                let row: Option<(String, i64)> = self
                    .connection()
                    .query_row(
                        "SELECT id, revision_no FROM tool_bundle_revisions
                         WHERE bundle_slug = ?1 AND revision_no = ?2",
                        params![target_slug, pinned_no as i64],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let Some((rid, rno)) = row else {
                    item.status = "missing_metadata".to_string();
                    item.message = format!("工具包 '{target_slug}' 缺少版本 r{pinned_no}");
                    return Ok(item);
                };
                (Some(rid), rno.max(0) as u64, true)
            } else {
                let row: Option<(String, i64)> = self
                    .connection()
                    .query_row(
                        "SELECT id, revision_no FROM tool_bundle_revisions
                         WHERE bundle_slug = ?1 AND id = ?2",
                        params![target_slug, target_rev_str],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let Some((rid, rno)) = row else {
                    item.status = "missing_metadata".to_string();
                    item.message = format!("工具包 '{target_slug}' 缺少版本 '{target_rev_str}'");
                    return Ok(item);
                };
                (Some(rid), rno.max(0) as u64, true)
            };

        if let Some(ref rev_id) = check_rev_id {
            let mut stmt = self
                .connection()
                .prepare("SELECT DISTINCT blake3_hash FROM tool_bundle_files WHERE revision_id = ?1")?;
            let hashes: Vec<String> = stmt
                .query_map(params![rev_id], |r| r.get::<_, String>(0))?
                .collect::<Result<_, _>>()?;
            let missing_blobs = hashes
                .iter()
                .filter(|h| !is_archived_file_available(self, cas, h))
                .count() as u64;
            if missing_blobs > 0 {
                item.status = "not_hydrated".to_string();
                item.missing_blob_count = missing_blobs;
                item.message = format!(
                    "工具包 '{target_slug}' r{check_rev_no} 有 {missing_blobs} 个本地 CAS 对象缺失"
                );
                return Ok(item);
            }
        }

        if is_pinned && check_rev_no < current_rev_no {
            item.status = "outdated".to_string();
            item.message = format!(
                "工具包 '{target_slug}' 固定于 r{check_rev_no}，最新版本为 r{current_rev_no}"
            );
            return Ok(item);
        }

        item.status = "ok".to_string();
        item.message = format!("工具包 '{target_slug}' r{check_rev_no} 就绪");
        Ok(item)
    }

    fn check_reference_set_reference(
        &self,
        cas: &CasStore,
        mut item: ProjectReferenceCheckItem,
    ) -> VaultResult<ProjectReferenceCheckItem> {
        let target_id = item.target_id.trim().to_string();
        if target_id.is_empty() {
            item.status = "missing_metadata".to_string();
            item.message = "reference_set 引用缺少 targetId".to_string();
            return Ok(item);
        }
        let row: Option<(String, Option<String>, String)> = self
            .connection()
            .query_row(
                "SELECT a.id, a.legacy_variant_id, a.name
                 FROM assets a
                 LEFT JOIN reference_meta rm ON rm.asset_id = a.id
                 WHERE a.kind = 'reference'
                   AND (a.id = ?1 OR a.legacy_variant_id = ?1 OR rm.asset_id = ?1)
                 LIMIT 1",
                params![target_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((asset_id, legacy_vid, name)) = row else {
            item.status = "missing_metadata".to_string();
            item.message = format!("参考图集 '{target_id}' 不存在");
            return Ok(item);
        };
        item.resolved_name = Some(name);
        let variant_id = legacy_vid.unwrap_or_else(|| asset_id.clone());

        let pinned_commit = item.target_commit_id.trim().to_string();
        if !pinned_commit.is_empty() {
            let ver = match self.get_version(&pinned_commit) {
                Ok(v) if v.variant_id == variant_id => v,
                _ => {
                    item.status = "missing_metadata".to_string();
                    item.message = format!("参考图集 '{target_id}' 缺少版本 '{pinned_commit}'");
                    return Ok(item);
                }
            };
            let branch_hint = item.target_branch.trim().to_string();
            return self.evaluate_version_reference(
                cas,
                item,
                Some(asset_id),
                variant_id,
                ver,
                true,
                &branch_hint,
            );
        }

        let explicit_branch = !item.target_branch.trim().is_empty();
        let branch = if explicit_branch {
            item.target_branch.trim().to_string()
        } else {
            DEFAULT_BRANCH.to_string()
        };
        if let Some(latest_id) =
            self.latest_commit_id_for_branch(Some(&asset_id), &variant_id, &branch)?
        {
            if let Ok(ver) = self.get_version(&latest_id) {
                return self.evaluate_version_reference(
                    cas,
                    item,
                    Some(asset_id),
                    variant_id,
                    ver,
                    false,
                    &branch,
                );
            }
            item.status = "missing_metadata".to_string();
            item.message = format!("参考图集 '{target_id}' 分支 '{branch}' 指向的版本 '{latest_id}' 不存在");
            return Ok(item);
        }
        if explicit_branch {
            item.status = "missing_metadata".to_string();
            item.message = format!("参考图集 '{target_id}' 在分支 '{branch}' 上尚无版本");
            return Ok(item);
        }
        item.status = "ok".to_string();
        item.message = "参考图集已登记".to_string();
        Ok(item)
    }

    fn check_asset_or_version_reference(
        &self,
        cas: &CasStore,
        mut item: ProjectReferenceCheckItem,
    ) -> VaultResult<ProjectReferenceCheckItem> {
        let target_id = item.target_id.trim().to_string();
        let target_commit_id = item.target_commit_id.trim().to_string();
        let target_branch = item.target_branch.trim().to_string();

        if !target_commit_id.is_empty() {
            let ver = match self.get_version(&target_commit_id) {
                Ok(v) => v,
                Err(VaultError::NotFound(_)) => {
                    item.status = "missing_metadata".to_string();
                    item.message = format!("版本 '{target_commit_id}' 不存在");
                    return Ok(item);
                }
                Err(e) => return Err(e),
            };
            let (asset_id, variant_id, resolved_name) = if !target_id.is_empty() {
                match self.resolve_asset_variant_name(&target_id)? {
                    Some((aid, vid, name)) => {
                        if vid != ver.variant_id {
                            item.status = "missing_metadata".to_string();
                            item.message = format!(
                                "版本 '{target_commit_id}' 不属于目标资产 '{target_id}'"
                            );
                            return Ok(item);
                        }
                        (aid, vid, name)
                    }
                    None => {
                        item.status = "missing_metadata".to_string();
                        item.message = format!("资产 '{target_id}' 不存在");
                        return Ok(item);
                    }
                }
            } else {
                let resolved = self.resolve_asset_variant_name(&ver.variant_id)?;
                match resolved {
                    Some((aid, vid, name)) => (aid, vid, name),
                    None => (None, ver.variant_id.clone(), ver.variant_id.clone()),
                }
            };
            item.resolved_name = Some(resolved_name);
            return self.evaluate_version_reference(
                cas,
                item,
                asset_id,
                variant_id,
                ver,
                true,
                &target_branch,
            );
        }

        if target_id.is_empty() {
            item.status = "missing_metadata".to_string();
            item.message = "引用缺少 targetId 与 targetCommitId".to_string();
            return Ok(item);
        }

        if let Some((asset_id, variant_id, resolved_name)) =
            self.resolve_asset_variant_name(&target_id)?
        {
            item.resolved_name = Some(resolved_name);
            let branch_to_check = if !target_branch.is_empty() {
                Some(target_branch.clone())
            } else {
                None
            };
            let target_ver: Option<Version> = if let Some(ref br) = branch_to_check {
                match self.latest_commit_id_for_branch(asset_id.as_deref(), &variant_id, br)? {
                    Some(cid) => match self.get_version(&cid) {
                        Ok(v) => Some(v),
                        Err(VaultError::NotFound(_)) => {
                            item.status = "missing_metadata".to_string();
                            item.message =
                                format!("资产 '{target_id}' 分支 '{br}' 指向的版本 '{cid}' 不存在");
                            return Ok(item);
                        }
                        Err(e) => return Err(e),
                    },
                    None => {
                        item.status = "missing_metadata".to_string();
                        item.message = format!("资产 '{target_id}' 在分支 '{br}' 上尚无版本");
                        return Ok(item);
                    }
                }
            } else if let Some(cid) = self.latest_commit_id_for_branch(
                asset_id.as_deref(),
                &variant_id,
                DEFAULT_BRANCH,
            )? {
                match self.get_version(&cid) {
                    Ok(v) => Some(v),
                    Err(VaultError::NotFound(_)) => {
                        item.status = "missing_metadata".to_string();
                        item.message = format!(
                            "资产 '{target_id}' 分支 '{DEFAULT_BRANCH}' 指向的版本 '{cid}' 不存在"
                        );
                        return Ok(item);
                    }
                    Err(e) => return Err(e),
                }
            } else {
                let active_vid: Option<String> = self
                    .connection()
                    .query_row(
                        "SELECT active_version_id FROM variants WHERE id = ?1",
                        params![variant_id],
                        |r| r.get(0),
                    )
                    .optional()?
                    .flatten();
                match active_vid {
                    Some(cid) => self.get_version(&cid).ok(),
                    None => self.list_versions(&variant_id)?.into_iter().next(),
                }
            };
            if let Some(ver) = target_ver {
                return self.evaluate_version_reference(
                    cas,
                    item,
                    asset_id,
                    variant_id,
                    ver,
                    false,
                    &target_branch,
                );
            }
            item.status = "ok".to_string();
            item.message = "资产已登记（尚无提交版本）".to_string();
            return Ok(item);
        }

        // Convenience fallback: when target_type == "version", targetId may carry a version ID.
        if item.target_type == "version" {
            if let Ok(ver) = self.get_version(&target_id) {
                let (asset_id, variant_id, resolved_name) =
                    match self.resolve_asset_variant_name(&ver.variant_id)? {
                        Some((aid, vid, name)) => (aid, vid, name),
                        None => (None, ver.variant_id.clone(), ver.variant_id.clone()),
                    };
                item.resolved_name = Some(resolved_name);
                return self.evaluate_version_reference(
                    cas,
                    item,
                    asset_id,
                    variant_id,
                    ver,
                    true,
                    &target_branch,
                );
            }
        }

        item.status = "missing_metadata".to_string();
        item.message = format!("目标资产或版本 '{target_id}' 不存在");
        Ok(item)
    }

    pub fn check_project_dependencies(
        &self,
        slug: &str,
        cas: &CasStore,
    ) -> VaultResult<ProjectDependencyReport> {
        let slug_clean = slug.trim();
        let exists = self
            .get_project_summary_raw(slug_clean, false)?
            .is_some();
        if !exists {
            return Err(VaultError::NotFound(format!(
                "Project not found: {slug_clean}"
            )));
        }

        let refs = self.list_project_references_raw(slug_clean)?;
        let mut items = Vec::with_capacity(refs.len());
        let mut ok_count = 0u64;
        let mut outdated_count = 0u64;
        let mut missing_count = 0u64;
        let mut not_hydrated_count = 0u64;
        let mut external_count = 0u64;

        for r in refs {
            let base = ProjectReferenceCheckItem {
                ref_id: r.id,
                ref_kind: r.ref_kind,
                role_label: r.role_label,
                target_type: r.target_type.clone(),
                target_id: r.target_id,
                target_commit_id: r.target_commit_id,
                target_branch: r.target_branch,
                display_name: r.display_name,
                required: r.required,
                status: String::new(),
                message: String::new(),
                resolved_name: None,
                latest_commit_id: None,
                latest_revision_no: None,
                missing_blob_count: 0,
            };

            let checked = match r.target_type.as_str() {
                "external" => ProjectReferenceCheckItem {
                    status: "external".to_string(),
                    message: "外部引用（不纳入库内校验）".to_string(),
                    ..base
                },
                "tool_bundle" => self.check_tool_bundle_reference(cas, base)?,
                "reference_set" => self.check_reference_set_reference(cas, base)?,
                "asset" | "version" => self.check_asset_or_version_reference(cas, base)?,
                other => ProjectReferenceCheckItem {
                    status: "missing_metadata".to_string(),
                    message: format!("未知 targetType: '{other}'"),
                    ..base
                },
            };

            match checked.status.as_str() {
                "ok" => ok_count += 1,
                "outdated" => outdated_count += 1,
                "missing_metadata" => missing_count += 1,
                "not_hydrated" => not_hydrated_count += 1,
                "external" => external_count += 1,
                _ => missing_count += 1,
            }
            items.push(checked);
        }

        Ok(ProjectDependencyReport {
            project_slug: slug_clean.to_string(),
            total_refs: items.len() as u64,
            ok_count,
            outdated_count,
            missing_count,
            not_hydrated_count,
            external_count,
            items,
        })
    }
}

// -----------------------------------------------------------------------------
// Unit Tests
// -----------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{
        CompressionKind, CreateVersionInput, FileRole, SnapshotFileInput, SourceType,
        UpdateVariantInput,
    };
    use crate::tools_hub::{ToolBundleFileRefInput, UpsertToolBundleRevisionInput};
    use crate::VaultEngine;
    use std::fs;
    use tempfile::tempdir;

    fn stage_blob(engine: &VaultEngine, bytes: &[u8], hint: &str) -> (String, u64) {
        let stored = engine.cas().put_bytes(bytes, Some(hint)).unwrap();
        engine
            .db()
            .ensure_blob_present(
                &stored.blake3_hash,
                stored.raw_size,
                stored.stored_size,
                stored.compression,
            )
            .unwrap();
        (stored.blake3_hash, stored.raw_size)
    }

    fn write_file(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn validators_and_file_role_classifier() {
        assert!(is_valid_project_slug("a"));
        assert!(is_valid_project_slug("summer-pv_2026.01"));
        assert!(is_valid_project_slug(&"x".repeat(64)));
        assert!(!is_valid_project_slug(""));
        assert!(!is_valid_project_slug(&"x".repeat(65)));
        assert!(!is_valid_project_slug("-bad"));
        assert!(!is_valid_project_slug(".bad"));
        assert!(!is_valid_project_slug("Upper"));
        assert!(!is_valid_project_slug("a..b"));
        assert!(!is_valid_project_slug("foo."));

        for st in PROJECT_STATUSES {
            assert!(is_valid_project_status(st));
        }
        assert!(!is_valid_project_status("unknown"));

        for tt in PROJECT_REF_TARGET_TYPES {
            assert!(is_valid_project_ref_target_type(tt));
        }
        assert!(!is_valid_project_ref_target_type("invalid"));

        assert_eq!(classify_project_file_role("scene/main.PMM"), "pmm");
        assert_eq!(classify_project_file_role("scene/main.emm"), "emm");
        assert_eq!(classify_project_file_role("models/char.pmx"), "pmx");
        assert_eq!(classify_project_file_role("models/old.pmd"), "pmd");
        assert_eq!(classify_project_file_role("work/shot.blend"), "blend");
        assert_eq!(classify_project_file_role("cloth/dress.zprj"), "zprj");
        assert_eq!(classify_project_file_role("motion/dance.vmd"), "vmd");
        assert_eq!(classify_project_file_role("pose/smile.vpd"), "vpd");
        assert_eq!(classify_project_file_role("bgm/track.wav"), "audio");
        assert_eq!(classify_project_file_role("out/render.mp4"), "video");
        assert_eq!(classify_project_file_role("tex/cover.PNG"), "image");
        assert_eq!(classify_project_file_role("fx/ray.fx"), "scene");
        assert_eq!(classify_project_file_role("scripts/render.py"), "script");
        assert_eq!(classify_project_file_role("README.md"), "doc");
        assert_eq!(classify_project_file_role("blob.bin"), "other");
    }

    #[test]
    fn meta_revision_diff_conflict_and_reference_sync() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        let created = engine
            .upsert_project_meta(UpsertProjectMetaInput {
                slug: "summer-pv".into(),
                name: "Summer PV".into(),
                project_type: "mmd_pv".into(),
                status: "planning".into(),
                description: "Opening shot".into(),
                tags: vec!["pv".into(), "mmd".into(), "pv".into()],
                local_dir: "F:/projects/summer-pv".into(),
                cover_path: "cover.png".into(),
                source_node: "node-a".into(),
                metadata: Some(serde_json::json!({"fps": 60})),
            })
            .unwrap();
        assert_eq!(created.current_revision_no, 0);
        assert_eq!(created.tags, vec!["pv", "mmd"]);
        assert_eq!(created.reference_count, 0);

        let (h_pmm_v1, s_pmm_v1) = stage_blob(&engine, b"pmm-v1", "main.pmm");
        let (h_vmd, s_vmd) = stage_blob(&engine, b"vmd-data", "dance.vmd");
        let (h_pmm_v2, s_pmm_v2) = stage_blob(&engine, b"pmm-v2-edited", "main.pmm");
        let (h_note, s_note) = stage_blob(&engine, b"credits", "README.md");

        // r1
        let r1 = engine
            .upsert_project_revision(UpsertProjectRevisionInput {
                slug: "summer-pv".into(),
                name: "Summer PV".into(),
                project_type: "mmd_pv".into(),
                status: "in_progress".into(),
                description: "Draft".into(),
                tags: vec!["pv".into()],
                local_dir: "F:/projects/summer-pv".into(),
                cover_path: "cover.png".into(),
                source_node: "node-a".into(),
                metadata: None,
                changelog: "initial snapshot".into(),
                expected_revision_no: Some(0),
                files: vec![
                    ProjectFileRefInput {
                        rel_path: "main.pmm".into(),
                        blake3_hash: h_pmm_v1.clone(),
                        raw_size: s_pmm_v1,
                        file_role: None,
                        is_executable: false,
                    },
                    ProjectFileRefInput {
                        rel_path: "motion/dance.vmd".into(),
                        blake3_hash: h_vmd.clone(),
                        raw_size: s_vmd,
                        file_role: None,
                        is_executable: false,
                    },
                ],
                references: None,
                branch_name: None,
                parent_revision_no: None,
                version_label: None,
                is_release: None,
                force_new_revision: false,
            })
            .unwrap();
        assert_eq!(r1.project.current_revision_no, 1);
        assert_eq!(r1.project.file_count, 2);
        assert_eq!(r1.project.metadata, serde_json::json!({"fps": 60}));
        let diff1: ChangedFilesDiff =
            serde_json::from_str(&r1.revisions[0].changed_files_json).unwrap();
        assert_eq!(diff1.added, vec!["main.pmm", "motion/dance.vmd"]);
        assert!(diff1.modified.is_empty());
        assert!(diff1.removed.is_empty());

        // Optimistic conflict when expected_revision_no is stale
        let conflict = engine
            .upsert_project_revision(UpsertProjectRevisionInput {
                slug: "summer-pv".into(),
                name: "Summer PV".into(),
                project_type: "mmd_pv".into(),
                status: "in_progress".into(),
                description: "Stale".into(),
                tags: vec![],
                local_dir: String::new(),
                cover_path: String::new(),
                source_node: "node-b".into(),
                metadata: None,
                changelog: "stale write".into(),
                expected_revision_no: Some(0),
                files: vec![],
                references: None,
                branch_name: None,
                parent_revision_no: None,
                version_label: None,
                is_release: None,
                force_new_revision: false,
            })
            .unwrap_err();
        assert!(matches!(conflict, VaultError::Conflict(_)));

        // Identical files update metadata in place without bumping revision_no
        let r1_meta = engine
            .upsert_project_revision(UpsertProjectRevisionInput {
                slug: "summer-pv".into(),
                name: "Summer PV Renamed".into(),
                project_type: "mmd_pv".into(),
                status: "rendering".into(),
                description: "Rendering".into(),
                tags: vec!["pv".into(), "wip".into()],
                local_dir: "F:/projects/summer-pv".into(),
                cover_path: "cover.png".into(),
                source_node: "node-a".into(),
                metadata: None,
                changelog: "no-op content".into(),
                expected_revision_no: Some(1),
                files: vec![
                    ProjectFileRefInput {
                        rel_path: "motion/dance.vmd".into(),
                        blake3_hash: h_vmd,
                        raw_size: s_vmd,
                        file_role: None,
                        is_executable: false,
                    },
                    ProjectFileRefInput {
                        rel_path: "main.pmm".into(),
                        blake3_hash: h_pmm_v1,
                        raw_size: s_pmm_v1,
                        file_role: None,
                        is_executable: false,
                    },
                ],
                references: None,
                branch_name: None,
                parent_revision_no: None,
                version_label: None,
                is_release: None,
                force_new_revision: false,
            })
            .unwrap();
        assert_eq!(r1_meta.project.current_revision_no, 1);
        assert_eq!(r1_meta.project.name, "Summer PV Renamed");
        assert_eq!(r1_meta.project.status, "rendering");

        // r2: modify main.pmm, remove motion/dance.vmd, add README.md, and full-sync references
        let r2 = engine
            .upsert_project_revision(UpsertProjectRevisionInput {
                slug: "summer-pv".into(),
                name: "Summer PV Renamed".into(),
                project_type: "mmd_pv".into(),
                status: "completed".into(),
                description: "Done".into(),
                tags: vec!["pv".into()],
                local_dir: "F:/projects/summer-pv".into(),
                cover_path: "cover.png".into(),
                source_node: "node-b".into(),
                metadata: None,
                changelog: "swap scene, add readme".into(),
                expected_revision_no: Some(1),
                files: vec![
                    ProjectFileRefInput {
                        rel_path: "main.pmm".into(),
                        blake3_hash: h_pmm_v2,
                        raw_size: s_pmm_v2,
                        file_role: None,
                        is_executable: false,
                    },
                    ProjectFileRefInput {
                        rel_path: "README.md".into(),
                        blake3_hash: h_note,
                        raw_size: s_note,
                        file_role: None,
                        is_executable: false,
                    },
                ],
                references: Some(vec![UpsertProjectReferenceInput {
                    id: Some("ref-ext-1".into()),
                    project_slug: String::new(),
                    ref_kind: "custom_lut".into(),
                    role_label: "color grading".into(),
                    target_type: "external".into(),
                    target_id: "D:/luts/film.cube".into(),
                    target_commit_id: String::new(),
                    target_branch: String::new(),
                    display_name: "Film LUT".into(),
                    notes: "external lut".into(),
                    required: false,
                }]),
                branch_name: None,
                parent_revision_no: None,
                version_label: None,
                is_release: None,
                force_new_revision: false,
            })
            .unwrap();
        assert_eq!(r2.project.current_revision_no, 2);
        assert_eq!(r2.project.reference_count, 1);
        assert_eq!(r2.revisions.len(), 2);
        let diff2: ChangedFilesDiff =
            serde_json::from_str(&r2.revisions[0].changed_files_json).unwrap();
        assert_eq!(diff2.added, vec!["README.md"]);
        assert_eq!(diff2.modified, vec!["main.pmm"]);
        assert_eq!(diff2.removed, vec!["motion/dance.vmd"]);

        // Read historical r1
        let r1_hist = engine.get_project("summer-pv", Some(1), false).unwrap();
        assert_eq!(r1_hist.files.len(), 2);

        // Filters & query
        let filtered = engine
            .list_projects(Some("mmd_pv"), Some("completed"), Some("renamed"), false)
            .unwrap();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].reference_count, 1);
        assert!(engine
            .list_projects(Some("mmd_pv"), Some("planning"), None, false)
            .unwrap()
            .is_empty());

        // Soft delete hides project unless include_deleted = true
        assert!(engine.delete_project("summer-pv").unwrap());
        assert!(engine.list_projects(None, None, None, false).unwrap().is_empty());
        assert_eq!(
            engine.list_projects(None, None, None, true).unwrap().len(),
            1
        );
    }

    #[test]
    fn references_and_dependency_checks_cover_all_statuses() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();
        let src_dir = dir.path().join("src");

        engine
            .upsert_project_meta(UpsertProjectMetaInput {
                slug: "dep-demo".into(),
                name: "Dependency Demo".into(),
                project_type: "blender_film".into(),
                status: "in_progress".into(),
                description: String::new(),
                tags: vec![],
                local_dir: String::new(),
                cover_path: String::new(),
                source_node: "node-a".into(),
                metadata: None,
            })
            .unwrap();

        // Character asset with v1 -> v2 on main
        let ch = engine.db().upsert_character("Hero", Some(1), None, None).unwrap();
        let sk = engine.db().upsert_skin(&ch.id, "Default", None, None).unwrap();
        let var = engine
            .db()
            .upsert_variant(&sk.id, "Hero_PMX", "work/hero", None, None, None, None, None)
            .unwrap();
        let f_v1 = write_file(&src_dir, "hero_v1.pmx", b"hero-v1");
        let (v1, _) = engine
            .create_version(CreateVersionInput {
                variant_id: var.id.clone(),
                parent_version_id: None,
                branch_name: Some("main".into()),
                version_label: Some("v1".into()),
                message: "v1".into(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: vec![SnapshotFileInput {
                    rel_path: "hero.pmx".into(),
                    abs_source_path: f_v1.to_string_lossy().into(),
                    role: FileRole::Pmx,
                }],
            })
            .unwrap();
        let f_v2 = write_file(&src_dir, "hero_v2.pmx", b"hero-v2");
        let (v2, _) = engine
            .create_version(CreateVersionInput {
                variant_id: var.id.clone(),
                parent_version_id: Some(v1.id.clone()),
                branch_name: Some("main".into()),
                version_label: Some("v2".into()),
                message: "v2".into(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: vec![SnapshotFileInput {
                    rel_path: "hero.pmx".into(),
                    abs_source_path: f_v2.to_string_lossy().into(),
                    role: FileRole::Pmx,
                }],
            })
            .unwrap();

        // Unhydrated remote_stub version (CAS blob missing)
        let f_stub = write_file(&src_dir, "stub.blend", b"stub-blend-never-stored");
        let (v_stub, stub_files) = engine
            .create_version(CreateVersionInput {
                variant_id: var.id.clone(),
                parent_version_id: Some(v2.id.clone()),
                branch_name: Some("wip".into()),
                version_label: Some("stub".into()),
                message: "stub".into(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: vec![SnapshotFileInput {
                    rel_path: "hero.blend".into(),
                    abs_source_path: f_stub.to_string_lossy().into(),
                    role: FileRole::Blend,
                }],
            })
            .unwrap();
        engine.cas().remove_blob_files(&stub_files[0].blake3_hash).unwrap();

        // Reference set stored as assets(kind='reference') + reference_meta
        let (ref_asset_id, _) = engine
            .db()
            .create_reference_asset(
                "Hero Turnaround",
                "references/hero",
                "reference",
                &[],
                Some("turnaround"),
                "Hero",
                "Default",
                "",
            )
            .unwrap();

        // Tool bundle r1 -> r2
        let (tb_h1, tb_s1) = stage_blob(&engine, b"plugin-v1", "plug.py");
        let (tb_h2, tb_s2) = stage_blob(&engine, b"plugin-v2", "plug.py");
        engine
            .upsert_tool_bundle_revision(UpsertToolBundleRevisionInput {
                slug: "blender-tools".into(),
                name: "Blender Tools".into(),
                kind: "blender_addons".into(),
                target_app: "blender".into(),
                target_version: "5.3".into(),
                description: String::new(),
                changelog: "r1".into(),
                source_node: "node-a".into(),
                default_install_subdir: String::new(),
                metadata: None,
                expected_revision_no: None,
                files: vec![ToolBundleFileRefInput {
                    rel_path: "plug.py".into(),
                    blake3_hash: tb_h1,
                    raw_size: tb_s1,
                    is_executable: false,
                }],
            })
            .unwrap();
        engine
            .upsert_tool_bundle_revision(UpsertToolBundleRevisionInput {
                slug: "blender-tools".into(),
                name: "Blender Tools".into(),
                kind: "blender_addons".into(),
                target_app: "blender".into(),
                target_version: "5.3".into(),
                description: String::new(),
                changelog: "r2".into(),
                source_node: "node-a".into(),
                default_install_subdir: String::new(),
                metadata: None,
                expected_revision_no: Some(1),
                files: vec![ToolBundleFileRefInput {
                    rel_path: "plug.py".into(),
                    blake3_hash: tb_h2,
                    raw_size: tb_s2,
                    is_executable: false,
                }],
            })
            .unwrap();

        let add_ref = |id: &str, kind: &str, ttype: &str, tid: &str, cid: &str, br: &str| {
            engine
                .upsert_project_reference(UpsertProjectReferenceInput {
                    id: Some(id.into()),
                    project_slug: "dep-demo".into(),
                    ref_kind: kind.into(),
                    role_label: kind.into(),
                    target_type: ttype.into(),
                    target_id: tid.into(),
                    target_commit_id: cid.into(),
                    target_branch: br.into(),
                    display_name: id.into(),
                    notes: String::new(),
                    required: true,
                })
                .unwrap()
        };

        let _r_ok = add_ref("r-ok", "pmx", "version", &var.id, &v2.id, "main");
        let _r_outdated = add_ref("r-outdated", "pmx", "version", &var.id, &v1.id, "main");
        let _r_missing = add_ref("r-missing", "vmd", "asset", "nonexistent-asset", "", "");
        let _r_unhyd = add_ref("r-unhyd", "blend", "version", &var.id, &v_stub.id, "wip");
        let _r_tb_drift = add_ref("r-tb-drift", "tool_bundle", "tool_bundle", "blender-tools", "r1", "");
        let _r_refset = add_ref("r-refset", "reference", "reference_set", &ref_asset_id, "", "");
        let _r_custom = add_ref("r-custom", "custom_lut", "external", "C:/luts/a.cube", "", "");
        let r_temp = add_ref("r-temp", "audio", "external", "C:/tmp.wav", "", "");
        assert!(engine.delete_project_reference("dep-demo", &r_temp.id).unwrap());

        let report = engine.check_project_dependencies("dep-demo").unwrap();
        assert_eq!(report.total_refs, 7);
        assert_eq!(report.ok_count, 2); // r-ok + r-refset
        assert_eq!(report.outdated_count, 2); // r-outdated + r-tb-drift
        assert_eq!(report.missing_count, 1); // r-missing
        assert_eq!(report.not_hydrated_count, 1); // r-unhyd
        assert_eq!(report.external_count, 1); // r-custom

        let status_of = |id: &str| {
            report
                .items
                .iter()
                .find(|i| i.ref_id == id)
                .map(|i| i.status.as_str())
                .unwrap()
        };
        assert_eq!(status_of("r-ok"), "ok");
        assert_eq!(status_of("r-outdated"), "outdated");
        assert_eq!(status_of("r-missing"), "missing_metadata");
        assert_eq!(status_of("r-unhyd"), "not_hydrated");
        assert_eq!(status_of("r-tb-drift"), "outdated");
        assert_eq!(status_of("r-refset"), "ok");
        assert_eq!(status_of("r-custom"), "external");
    }

    #[test]
    fn project_referenced_hashes_protect_blobs_from_gc_and_lru() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        let (h_proj, s_proj) = stage_blob(&engine, b"unique-project-only-blend", "shot.blend");
        engine
            .upsert_project_revision(UpsertProjectRevisionInput {
                slug: "gc-guard".into(),
                name: "GC Guard".into(),
                project_type: "blender_film".into(),
                status: "in_progress".into(),
                description: String::new(),
                tags: vec![],
                local_dir: String::new(),
                cover_path: String::new(),
                source_node: "node-a".into(),
                metadata: None,
                changelog: "r1".into(),
                expected_revision_no: None,
                files: vec![ProjectFileRefInput {
                    rel_path: "shot.blend".into(),
                    blake3_hash: h_proj.clone(),
                    raw_size: s_proj,
                    file_role: None,
                    is_executable: false,
                }],
                references: None,
                branch_name: None,
                parent_revision_no: None,
                version_label: None,
                is_release: None,
                force_new_revision: false,
            })
            .unwrap();

        // 1. Referenced hash set contains h_proj
        let hashes = engine.list_project_referenced_hashes().unwrap();
        assert!(hashes.contains(&h_proj));

        // 2. recompute_blob_ref_counts counts project_revision_files
        let unref = engine.db().recompute_blob_ref_counts().unwrap();
        assert!(!unref.iter().any(|b| b.blake3_hash == h_proj));

        // 3. delete_blob_record_if_unreferenced refuses to delete h_proj
        assert!(!engine
            .db()
            .delete_blob_record_if_unreferenced(&h_proj)
            .unwrap());

        // 4. GC keeps h_proj on disk and in SQLite
        let gc = engine.garbage_collect().unwrap();
        assert_eq!(gc.removed_blobs, 0);
        assert!(engine.db().get_blob(&h_proj).unwrap().is_some());
        assert!(engine.cas().locate_existing_blob(&h_proj).unwrap().is_some());

        // 5. Edge-Mirror LRU never lists h_proj as evictable
        engine.db().touch_blob_lru(&h_proj, Some(false)).unwrap();
        let evictable = engine
            .db()
            .list_evictable_blobs_lru("node-a", &[], &[])
            .unwrap();
        assert!(!evictable.iter().any(|e| e.blake3_hash == h_proj));

        // 6. After soft-deleting project, h_proj is no longer protected and GC reclaims it
        assert!(engine.delete_project("gc-guard").unwrap());
        assert!(!engine
            .list_project_referenced_hashes()
            .unwrap()
            .contains(&h_proj));
        let gc_after = engine.garbage_collect().unwrap();
        assert!(gc_after.removed_blobs >= 1);
        assert!(engine.db().get_blob(&h_proj).unwrap().is_none());
    }

    fn make_rev_input(
        slug: &str,
        changelog: &str,
        files: Vec<ProjectFileRefInput>,
        references: Option<Vec<UpsertProjectReferenceInput>>,
        branch_name: Option<&str>,
        parent_revision_no: Option<u64>,
        version_label: Option<&str>,
        is_release: Option<bool>,
        force_new_revision: bool,
    ) -> UpsertProjectRevisionInput {
        UpsertProjectRevisionInput {
            slug: slug.into(),
            name: format!("Project {slug}"),
            project_type: "mmd_pv".into(),
            status: "in_progress".into(),
            description: String::new(),
            tags: vec![],
            local_dir: String::new(),
            cover_path: String::new(),
            source_node: "node-a".into(),
            metadata: None,
            changelog: changelog.into(),
            expected_revision_no: None,
            files,
            references,
            branch_name: branch_name.map(str::to_string),
            parent_revision_no,
            version_label: version_label.map(str::to_string),
            is_release,
            force_new_revision,
        }
    }

    #[test]
    fn ref_name_and_kind_validators() {
        assert!(is_valid_project_ref_kind("branch"));
        assert!(is_valid_project_ref_kind("tag"));
        assert!(!is_valid_project_ref_kind("commit"));

        assert!(is_valid_project_ref_name("main"));
        assert!(is_valid_project_ref_name("feat/lighting_v2.1-rc1"));
        assert!(is_valid_project_ref_name("V1.0"));
        assert!(is_valid_project_ref_name(&"a".repeat(64)));

        assert!(!is_valid_project_ref_name(""));
        assert!(!is_valid_project_ref_name(&"a".repeat(65)));
        assert!(!is_valid_project_ref_name("-bad"));
        assert!(!is_valid_project_ref_name(".bad"));
        assert!(!is_valid_project_ref_name("/bad"));
        assert!(!is_valid_project_ref_name("bad."));
        assert!(!is_valid_project_ref_name("bad/"));
        assert!(!is_valid_project_ref_name("a..b"));
        assert!(!is_valid_project_ref_name("a//b"));
        assert!(!is_valid_project_ref_name("has space"));
        assert!(!is_valid_project_ref_name("bad\nline"));
        assert!(!is_valid_project_ref_name("中文"));
    }

    #[test]
    fn legacy_backfill_creates_main_branch_ref_idempotently() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("vault.db");
        {
            let engine = VaultEngine::open(dir.path()).unwrap();
            let (h, s) = stage_blob(&engine, b"legacy-pmm", "legacy.pmm");
            let rev_id = "legacy-rev-1";
            let now = Utc::now().to_rfc3339();
            let conn = engine.db().connection();
            conn.execute(
                "INSERT INTO projects (
                    slug, name, project_type, status, description, tags_json,
                    local_dir, cover_path, current_revision_id, current_revision_no,
                    content_hash, file_count, total_bytes, source_node, metadata_json,
                    created_at, updated_at, deleted_at, active_branch
                 ) VALUES ('legacy-pv', 'Legacy PV', 'mmd_pv', 'in_progress', '', '[]',
                           '', '', ?1, 1, 'hash1', 1, ?2, 'node-a', '{}', ?3, ?3, NULL, 'main')",
                params![rev_id, s as i64, now],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO project_revisions (
                    id, project_slug, revision_no, parent_revision_id, content_hash,
                    changelog, source_node, file_count, total_bytes, changed_files_json,
                    created_at, branch_name, version_label, is_release, references_snapshot_json
                 ) VALUES (?1, 'legacy-pv', 1, NULL, 'hash1', 'old v0.3.0', 'node-a', 1, ?2,
                           '{\"added\":[\"legacy.pmm\"]}', ?3, 'main', '', 0, '')",
                params![rev_id, s as i64, now],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO project_revision_files (revision_id, rel_path, blake3_hash, raw_size, file_role, is_executable)
                 VALUES (?1, 'legacy.pmm', ?2, ?3, 'pmm', 0)",
                params![rev_id, h, s as i64],
            )
            .unwrap();
            // Confirm no project_refs row yet
            let count: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM project_refs WHERE project_slug = 'legacy-pv'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(count, 0);
        }

        // Re-open triggers idempotent backfill
        assert!(db_path.exists());
        let engine = VaultEngine::open(dir.path()).unwrap();
        let detail = engine.get_project("legacy-pv", None, false).unwrap();
        assert_eq!(detail.project.active_branch, "main");
        assert_eq!(detail.refs.len(), 1);
        assert_eq!(detail.refs[0].kind, "branch");
        assert_eq!(detail.refs[0].name, "main");
        assert_eq!(detail.refs[0].target_revision_no, 1);
        assert!(detail.refs[0].is_protected);
        assert_eq!(detail.revisions[0].branches, vec!["main"]);

        // Re-open a second time stays idempotent (still 1 ref)
        drop(engine);
        let engine2 = VaultEngine::open(dir.path()).unwrap();
        let detail2 = engine2.get_project("legacy-pv", None, false).unwrap();
        assert_eq!(detail2.refs.len(), 1);
    }

    #[test]
    fn branching_monotonic_rev_no_tags_force_move_and_protections() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        let (h1, s1) = stage_blob(&engine, b"v1-scene", "scene.pmm");
        let (h2, s2) = stage_blob(&engine, b"v2-exp-scene", "scene.pmm");
        let (h3, s3) = stage_blob(&engine, b"v3-main-scene", "scene.pmm");

        // r1 on main
        let d1 = engine
            .upsert_project_revision(make_rev_input(
                "pv-br",
                "r1 main",
                vec![ProjectFileRefInput {
                    rel_path: "scene.pmm".into(),
                    blake3_hash: h1.clone(),
                    raw_size: s1,
                    file_role: None,
                    is_executable: false,
                }],
                None,
                None,
                None,
                Some("v0.1"),
                Some(true),
                false,
            ))
            .unwrap();
        assert_eq!(d1.project.active_branch, "main");
        assert_eq!(d1.project.current_revision_no, 1);
        assert_eq!(d1.revisions[0].version_label, "v0.1");
        assert!(d1.revisions[0].is_release);
        assert_eq!(d1.revisions[0].references_snapshot_json, "[]");
        assert_eq!(d1.revisions[0].branches, vec!["main"]);

        // Create branch 'feat/lighting' at r1 and tag 'milestone-1'
        let d_br = engine
            .create_project_ref(
                "pv-br",
                CreateProjectRefInput {
                    kind: "branch".into(),
                    name: "feat/lighting".into(),
                    target_revision_no: 1,
                    force: false,
                },
            )
            .unwrap();
        assert!(d_br.refs.iter().any(|r| r.kind == "branch" && r.name == "feat/lighting"));

        // Duplicate without force returns Conflict
        let dup_err = engine
            .create_project_ref(
                "pv-br",
                CreateProjectRefInput {
                    kind: "branch".into(),
                    name: "feat/lighting".into(),
                    target_revision_no: 1,
                    force: false,
                },
            )
            .unwrap_err();
        assert!(matches!(dup_err, VaultError::Conflict(_)));

        engine
            .create_project_ref(
                "pv-br",
                CreateProjectRefInput {
                    kind: "tag".into(),
                    name: "milestone-1".into(),
                    target_revision_no: 1,
                    force: false,
                },
            )
            .unwrap();

        // Commit r2 on 'feat/lighting'
        let d2 = engine
            .upsert_project_revision(make_rev_input(
                "pv-br",
                "r2 exp",
                vec![ProjectFileRefInput {
                    rel_path: "scene.pmm".into(),
                    blake3_hash: h2,
                    raw_size: s2,
                    file_role: None,
                    is_executable: false,
                }],
                None,
                Some("feat/lighting"),
                None,
                None,
                None,
                false,
            ))
            .unwrap();
        assert_eq!(d2.project.active_branch, "feat/lighting");
        assert_eq!(d2.project.current_revision_no, 2);

        // Cannot delete active branch or protected 'main'
        assert!(matches!(
            engine.delete_project_ref("pv-br", "branch", "main"),
            Err(VaultError::Conflict(_))
        ));
        assert!(matches!(
            engine.delete_project_ref("pv-br", "branch", "feat/lighting"),
            Err(VaultError::Conflict(_))
        ));

        // Switch back to older 'main' (HEAD = r1) and commit -> MUST become r3 (MAX+1), NOT r2!
        let d_sw = engine.switch_project_branch("pv-br", "main").unwrap();
        assert_eq!(d_sw.project.active_branch, "main");
        assert_eq!(d_sw.project.current_revision_no, 1);

        let d3 = engine
            .upsert_project_revision(make_rev_input(
                "pv-br",
                "r3 main",
                vec![ProjectFileRefInput {
                    rel_path: "scene.pmm".into(),
                    blake3_hash: h3,
                    raw_size: s3,
                    file_role: None,
                    is_executable: false,
                }],
                None,
                None,
                None,
                None,
                None,
                false,
            ))
            .unwrap();
        assert_eq!(d3.project.current_revision_no, 3);
        let r3 = d3.revisions.iter().find(|r| r.revision_no == 3).unwrap();
        let r1_id = d3.revisions.iter().find(|r| r.revision_no == 1).unwrap().id.clone();
        assert_eq!(r3.parent_revision_id.as_deref(), Some(r1_id.as_str()));

        // Force-move active branch 'main' back to r1 updates project HEAD fields
        let d_moved = engine
            .create_project_ref(
                "pv-br",
                CreateProjectRefInput {
                    kind: "branch".into(),
                    name: "main".into(),
                    target_revision_no: 1,
                    force: true,
                },
            )
            .unwrap();
        assert_eq!(d_moved.project.current_revision_no, 1);
        assert_eq!(d_moved.project.content_hash, d1.project.content_hash);

        // Force-move tag 'milestone-1' to r3, then delete tag and inactive branch
        engine
            .create_project_ref(
                "pv-br",
                CreateProjectRefInput {
                    kind: "tag".into(),
                    name: "milestone-1".into(),
                    target_revision_no: 3,
                    force: true,
                },
            )
            .unwrap();
        let d_del = engine.delete_project_ref("pv-br", "tag", "milestone-1").unwrap();
        assert!(!d_del.refs.iter().any(|r| r.name == "milestone-1"));
        let d_del_br = engine
            .delete_project_ref("pv-br", "branch", "feat/lighting")
            .unwrap();
        assert!(!d_del_br.refs.iter().any(|r| r.name == "feat/lighting"));
    }

    #[test]
    fn update_revision_compare_diff_and_reference_snapshot_diff() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        let (h_a1, s_a1) = stage_blob(&engine, b"aaa", "a.pmm");
        let (h_a2, s_a2) = stage_blob(&engine, b"aaaaaaa", "a.pmm");
        let (h_rem, s_rem) = stage_blob(&engine, b"remove-me", "old.vmd");
        let (h_add, s_add) = stage_blob(&engine, b"new-file-1234", "new.png");
        let (h_same, s_same) = stage_blob(&engine, b"same", "keep.txt");

        let ref_keep = UpsertProjectReferenceInput {
            id: Some("ref-1".into()),
            project_slug: String::new(),
            ref_kind: "pmx".into(),
            role_label: "lead".into(),
            target_type: "asset".into(),
            target_id: "asset-hero".into(),
            target_commit_id: "c1".into(),
            target_branch: "main".into(),
            display_name: "Hero".into(),
            notes: String::new(),
            required: true,
        };
        let ref_removed = UpsertProjectReferenceInput {
            id: Some("ref-old".into()),
            project_slug: String::new(),
            ref_kind: "vmd".into(),
            role_label: "dance".into(),
            target_type: "asset".into(),
            target_id: "asset-vmd".into(),
            target_commit_id: String::new(),
            target_branch: "main".into(),
            display_name: "Old Dance".into(),
            notes: String::new(),
            required: false,
        };

        engine
            .upsert_project_revision(make_rev_input(
                "pv-diff",
                "r1",
                vec![
                    ProjectFileRefInput {
                        rel_path: "a.pmm".into(),
                        blake3_hash: h_a1,
                        raw_size: s_a1,
                        file_role: None,
                        is_executable: false,
                    },
                    ProjectFileRefInput {
                        rel_path: "old.vmd".into(),
                        blake3_hash: h_rem,
                        raw_size: s_rem,
                        file_role: None,
                        is_executable: false,
                    },
                    ProjectFileRefInput {
                        rel_path: "keep.txt".into(),
                        blake3_hash: h_same.clone(),
                        raw_size: s_same,
                        file_role: None,
                        is_executable: false,
                    },
                ],
                Some(vec![ref_keep, ref_removed]),
                None,
                None,
                Some("alpha"),
                Some(false),
                false,
            ))
            .unwrap();

        let ref_modified = UpsertProjectReferenceInput {
            id: Some("ref-1".into()),
            project_slug: String::new(),
            ref_kind: "pmx".into(),
            role_label: "lead".into(),
            target_type: "asset".into(),
            target_id: "asset-hero".into(),
            target_commit_id: "c2".into(),
            target_branch: "main".into(),
            display_name: "Hero".into(),
            notes: "updated".into(),
            required: true,
        };
        let ref_added = UpsertProjectReferenceInput {
            id: Some("ref-new".into()),
            project_slug: String::new(),
            ref_kind: "blend".into(),
            role_label: "stage".into(),
            target_type: "asset".into(),
            target_id: "asset-stage".into(),
            target_commit_id: "s1".into(),
            target_branch: "main".into(),
            display_name: "Stage".into(),
            notes: String::new(),
            required: true,
        };

        engine
            .upsert_project_revision(make_rev_input(
                "pv-diff",
                "r2",
                vec![
                    ProjectFileRefInput {
                        rel_path: "a.pmm".into(),
                        blake3_hash: h_a2,
                        raw_size: s_a2,
                        file_role: None,
                        is_executable: false,
                    },
                    ProjectFileRefInput {
                        rel_path: "new.png".into(),
                        blake3_hash: h_add,
                        raw_size: s_add,
                        file_role: None,
                        is_executable: false,
                    },
                    ProjectFileRefInput {
                        rel_path: "keep.txt".into(),
                        blake3_hash: h_same,
                        raw_size: s_same,
                        file_role: None,
                        is_executable: false,
                    },
                ],
                Some(vec![ref_modified, ref_added]),
                None,
                None,
                Some("beta"),
                Some(false),
                false,
            ))
            .unwrap();

        let edited = engine
            .update_project_revision(
                "pv-diff",
                2,
                UpdateProjectRevisionInput {
                    version_label: Some("v1.0-final".into()),
                    changelog: Some("edited changelog".into()),
                    is_release: Some(true),
                },
            )
            .unwrap();
        let rev2 = edited.revisions.iter().find(|r| r.revision_no == 2).unwrap();
        assert_eq!(rev2.version_label, "v1.0-final");
        assert_eq!(rev2.changelog, "edited changelog");
        assert!(rev2.is_release);

        let diff = engine.compare_project_revisions("pv-diff", 1, 2).unwrap();
        assert_eq!(diff.from_label, "alpha");
        assert_eq!(diff.to_label, "v1.0-final");
        assert_eq!(diff.added_files.len(), 1);
        assert_eq!(diff.added_files[0].rel_path, "new.png");
        assert_eq!(diff.modified_files.len(), 1);
        assert_eq!(diff.modified_files[0].rel_path, "a.pmm");
        assert_eq!(diff.modified_files[0].size_delta, (s_a2 - s_a1) as i64);
        assert_eq!(diff.removed_files.len(), 1);
        assert_eq!(diff.removed_files[0].rel_path, "old.vmd");
        assert_eq!(diff.unchanged_count, 1);
        assert_eq!(
            diff.total_size_delta,
            (s_a2 as i64 - s_a1 as i64) + s_add as i64 - s_rem as i64
        );

        assert_eq!(diff.ref_diffs.len(), 3);
        let added_ref = diff.ref_diffs.iter().find(|d| d.change == "added").unwrap();
        assert_eq!(added_ref.key, "ref-new");
        let mod_ref = diff.ref_diffs.iter().find(|d| d.change == "modified").unwrap();
        assert_eq!(mod_ref.old_commit.as_deref(), Some("c1"));
        assert_eq!(mod_ref.new_commit.as_deref(), Some("c2"));
        let rem_ref = diff.ref_diffs.iter().find(|d| d.change == "removed").unwrap();
        assert_eq!(rem_ref.key, "ref-old");

        // Viewing historical r1 exposes r1's snapshot references in viewed_references
        let view_r1 = engine.get_project("pv-diff", Some(1), false).unwrap();
        assert_eq!(view_r1.viewed_revision_no, Some(1));
        assert_eq!(view_r1.viewed_references.len(), 2);
        assert!(view_r1.viewed_references.iter().any(|r| r.id == "ref-old"));
    }

    #[test]
    fn rollback_restores_files_and_refs_and_guards_legacy_empty_snapshot() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        let (h1, s1) = stage_blob(&engine, b"file-r1", "shot.blend");
        let (h2, s2) = stage_blob(&engine, b"file-r2", "shot.blend");

        engine
            .upsert_project_revision(make_rev_input(
                "pv-rb",
                "r1",
                vec![ProjectFileRefInput {
                    rel_path: "shot.blend".into(),
                    blake3_hash: h1.clone(),
                    raw_size: s1,
                    file_role: None,
                    is_executable: false,
                }],
                Some(vec![UpsertProjectReferenceInput {
                    id: Some("ref-r1".into()),
                    project_slug: String::new(),
                    ref_kind: "pmx".into(),
                    role_label: "hero".into(),
                    target_type: "external".into(),
                    target_id: "D:/hero_v1.pmx".into(),
                    target_commit_id: String::new(),
                    target_branch: String::new(),
                    display_name: "Hero v1".into(),
                    notes: String::new(),
                    required: true,
                }]),
                None,
                None,
                None,
                None,
                false,
            ))
            .unwrap();

        engine
            .upsert_project_revision(make_rev_input(
                "pv-rb",
                "r2",
                vec![ProjectFileRefInput {
                    rel_path: "shot.blend".into(),
                    blake3_hash: h2,
                    raw_size: s2,
                    file_role: None,
                    is_executable: false,
                }],
                Some(vec![UpsertProjectReferenceInput {
                    id: Some("ref-r2".into()),
                    project_slug: String::new(),
                    ref_kind: "pmx".into(),
                    role_label: "hero".into(),
                    target_type: "external".into(),
                    target_id: "D:/hero_v2.pmx".into(),
                    target_commit_id: String::new(),
                    target_branch: String::new(),
                    display_name: "Hero v2".into(),
                    notes: String::new(),
                    required: true,
                }]),
                None,
                None,
                None,
                None,
                false,
            ))
            .unwrap();

        // Rollback to r1 creates non-destructive r3 with r1 files + references
        let r3 = engine
            .rollback_project_revision(
                "pv-rb",
                RollbackProjectRevisionInput {
                    target_revision_no: 1,
                    branch_name: None,
                    restore_references: true,
                    changelog: None,
                    version_label: Some("rb-to-r1".into()),
                    source_node: Some("node-b".into()),
                },
            )
            .unwrap();
        assert_eq!(r3.project.current_revision_no, 3);
        assert_eq!(r3.revisions.len(), 3);
        assert_eq!(r3.files[0].blake3_hash, h1);
        assert_eq!(r3.references.len(), 1);
        assert_eq!(r3.references[0].id, "ref-r1");
        let rev3 = r3.revisions.iter().find(|r| r.revision_no == 3).unwrap();
        assert_eq!(rev3.changelog, "回滚至 r1");
        assert_eq!(rev3.version_label, "rb-to-r1");

        // Simulate legacy empty references_snapshot_json on r2 and roll back to it:
        // current references (ref-r1) must NOT be wiped!
        engine
            .db()
            .connection()
            .execute(
                "UPDATE project_revisions SET references_snapshot_json = '' WHERE project_slug = 'pv-rb' AND revision_no = 2",
                [],
            )
            .unwrap();
        let legacy_view = engine.get_project("pv-rb", Some(2), false).unwrap();
        assert_eq!(legacy_view.viewed_references.len(), 1);
        assert_eq!(legacy_view.viewed_references[0].id, "ref-r1");

        let r4 = engine
            .rollback_project_revision(
                "pv-rb",
                RollbackProjectRevisionInput {
                    target_revision_no: 2,
                    branch_name: None,
                    restore_references: true,
                    changelog: None,
                    version_label: None,
                    source_node: None,
                },
            )
            .unwrap();
        assert_eq!(r4.project.current_revision_no, 4);
        assert_eq!(r4.references.len(), 1);
        assert_eq!(r4.references[0].id, "ref-r1");
    }

    #[test]
    fn prune_protects_heads_tags_releases_reparents_and_counts_freed_blobs() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        let (h1, s1) = stage_blob(&engine, b"blob-r1-rel", "s.pmm");
        let (h2, s2) = stage_blob(&engine, b"blob-r2-orphan", "s.pmm");
        let (h3, s3) = stage_blob(&engine, b"blob-r3-tagged", "s.pmm");
        let (h4, s4) = stage_blob(&engine, b"blob-r4-orphan", "s.pmm");
        let (h5, s5) = stage_blob(&engine, b"blob-r5-head", "s.pmm");

        for (i, (h, s, rel)) in [
            (h1, s1, true),
            (h2.clone(), s2, false),
            (h3, s3, false),
            (h4.clone(), s4, false),
            (h5, s5, false),
        ]
        .into_iter()
        .enumerate()
        {
            engine
                .upsert_project_revision(make_rev_input(
                    "pv-prune",
                    &format!("r{}", i + 1),
                    vec![ProjectFileRefInput {
                        rel_path: "s.pmm".into(),
                        blake3_hash: h,
                        raw_size: s,
                        file_role: None,
                        is_executable: false,
                    }],
                    None,
                    None,
                    None,
                    None,
                    Some(rel),
                    false,
                ))
                .unwrap();
        }

        // Tag r3 so it is protected
        engine
            .create_project_ref(
                "pv-prune",
                CreateProjectRefInput {
                    kind: "tag".into(),
                    name: "keep-r3".into(),
                    target_revision_no: 3,
                    force: false,
                },
            )
            .unwrap();

        // Both inputs empty -> InvalidArgument
        assert!(matches!(
            engine.prune_project_revisions(
                "pv-prune",
                PruneProjectRevisionsInput {
                    revision_nos: vec![],
                    keep_latest_per_branch: None,
                },
            ),
            Err(VaultError::InvalidArgument(_))
        ));

        // Explicit prune requesting all revisions 1..=5: only r2 & r4 should be deleted
        let res = engine
            .prune_project_revisions(
                "pv-prune",
                PruneProjectRevisionsInput {
                    revision_nos: vec![1, 2, 3, 4, 5],
                    keep_latest_per_branch: None,
                },
            )
            .unwrap();
        assert!(res.ok);
        assert_eq!(res.deleted_revision_nos, vec![2, 4]);
        assert_eq!(res.freed_blob_candidates, 2);
        assert_eq!(res.skipped_protected.len(), 3);

        // Verify surviving DAG is re-parented: r5 -> r3 -> r1 -> None
        let after = engine.get_project("pv-prune", None, false).unwrap();
        let rev_id = |no: u64| {
            after
                .revisions
                .iter()
                .find(|r| r.revision_no == no)
                .unwrap()
                .id
                .clone()
        };
        let r1 = after.revisions.iter().find(|r| r.revision_no == 1).unwrap();
        let r3 = after.revisions.iter().find(|r| r.revision_no == 3).unwrap();
        let r5 = after.revisions.iter().find(|r| r.revision_no == 5).unwrap();
        assert_eq!(r1.parent_revision_id, None);
        assert_eq!(r3.parent_revision_id.as_deref(), Some(rev_id(1).as_str()));
        assert_eq!(r5.parent_revision_id.as_deref(), Some(rev_id(3).as_str()));

        // Deleted revision blobs dropped to ref_count == 0
        assert_eq!(engine.db().get_blob(&h2).unwrap().unwrap().ref_count, 0);
        assert_eq!(engine.db().get_blob(&h4).unwrap().unwrap().ref_count, 0);

        // keep_latest_per_branch = 1 skips protected r1 (release) and r3 (tag)
        let res2 = engine
            .prune_project_revisions(
                "pv-prune",
                PruneProjectRevisionsInput {
                    revision_nos: vec![],
                    keep_latest_per_branch: Some(1),
                },
            )
            .unwrap();
        assert!(res2.deleted_revision_nos.is_empty());
        assert_eq!(res2.skipped_protected.len(), 2);
    }

    #[test]
    fn noop_upsert_preserves_release_and_label_but_allows_promotion() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();
        let (h1, s1) = stage_blob(&engine, b"release-scene", "scene.pmm");
        let file = || {
            vec![ProjectFileRefInput {
                rel_path: "scene.pmm".into(),
                blake3_hash: h1.clone(),
                raw_size: s1,
                file_role: None,
                is_executable: false,
            }]
        };

        // Initial r1: non-release, empty label
        let d1 = engine
            .upsert_project_revision(make_rev_input(
                "pv-noop-rel",
                "r1",
                file(),
                None,
                None,
                None,
                None,
                Some(false),
                false,
            ))
            .unwrap();
        assert_eq!(d1.project.current_revision_no, 1);
        assert!(!d1.revisions[0].is_release);
        assert_eq!(d1.revisions[0].version_label, "");

        // Promote in place via no-op upsert with is_release: Some(true) and non-empty label
        let d_prom = engine
            .upsert_project_revision(make_rev_input(
                "pv-noop-rel",
                "promote",
                file(),
                None,
                None,
                None,
                Some("v1.0-rc1"),
                Some(true),
                false,
            ))
            .unwrap();
        assert_eq!(d_prom.project.current_revision_no, 1);
        assert!(d_prom.revisions[0].is_release);
        assert_eq!(d_prom.revisions[0].version_label, "v1.0-rc1");

        // No-op re-upload passing is_release: Some(false) and version_label: Some("") must NOT strip them
        let d_noop = engine
            .upsert_project_revision(make_rev_input(
                "pv-noop-rel",
                "noop re-upload",
                file(),
                None,
                None,
                None,
                Some(""),
                Some(false),
                false,
            ))
            .unwrap();
        assert_eq!(d_noop.project.current_revision_no, 1);
        assert!(d_noop.revisions[0].is_release);
        assert_eq!(d_noop.revisions[0].version_label, "v1.0-rc1");

        // Non-empty version_label on no-op re-upload can still update the label while keeping is_release = true
        let d_relabel = engine
            .upsert_project_revision(make_rev_input(
                "pv-noop-rel",
                "relabel",
                file(),
                None,
                None,
                None,
                Some("v1.0-final"),
                Some(false),
                false,
            ))
            .unwrap();
        assert_eq!(d_relabel.project.current_revision_no, 1);
        assert!(d_relabel.revisions[0].is_release);
        assert_eq!(d_relabel.revisions[0].version_label, "v1.0-final");

        // Explicit unrelease & label clear belongs in update_project_revision
        let d_cleared = engine
            .update_project_revision(
                "pv-noop-rel",
                1,
                UpdateProjectRevisionInput {
                    version_label: Some("".into()),
                    changelog: None,
                    is_release: Some(false),
                },
            )
            .unwrap();
        assert!(!d_cleared.revisions[0].is_release);
        assert_eq!(d_cleared.revisions[0].version_label, "");
    }

    #[test]
    fn project_refs_and_detail_pagination_and_no_files() {
        let tmp = tempdir().unwrap();
        let engine = VaultEngine::open(tmp.path().join("vault")).unwrap();
        let (h1, s1) = stage_blob(&engine, b"file-1", "f1.txt");
        let (h2, s2) = stage_blob(&engine, b"file-2", "f2.txt");

        let files: Vec<ProjectFileRefInput> = (0..5)
            .map(|i| ProjectFileRefInput {
                rel_path: format!("dir/file_{i:02}.txt"),
                blake3_hash: if i % 2 == 0 { h1.clone() } else { h2.clone() },
                raw_size: if i % 2 == 0 { s1 } else { s2 },
                file_role: None,
                is_executable: false,
            })
            .collect();

        let d1 = engine
            .upsert_project_revision(UpsertProjectRevisionInput {
                slug: "paged-proj".into(),
                name: "Paged".into(),
                project_type: "general".into(),
                status: "in_progress".into(),
                description: String::new(),
                tags: vec![],
                local_dir: String::new(),
                cover_path: String::new(),
                source_node: "node-a".into(),
                metadata: None,
                changelog: "r1".into(),
                expected_revision_no: None,
                files,
                references: None,
                branch_name: None,
                parent_revision_no: None,
                version_label: None,
                is_release: None,
                force_new_revision: false,
            })
            .unwrap();
        let r1_id = d1.revisions[0].id.clone();

        engine
            .create_project_ref(
                "paged-proj",
                CreateProjectRefInput {
                    kind: "tag".into(),
                    name: "v1".into(),
                    target_revision_no: 1,
                    force: false,
                },
            )
            .unwrap();

        let refs = engine.list_project_refs_by_slug("paged-proj").unwrap();
        assert_eq!(refs.len(), 2);
        assert!(refs.iter().any(|r| r.kind == "branch" && r.name == "main"));
        assert!(refs.iter().any(|r| r.kind == "tag" && r.name == "v1"));
        assert!(matches!(
            engine.list_project_refs_by_slug("missing-proj"),
            Err(VaultError::NotFound(_))
        ));

        let no_files = engine
            .get_project_detail_with_options("paged-proj", Some(&r1_id), false, None, None)
            .unwrap();
        assert!(no_files.files.is_empty());
        assert_eq!(no_files.project.file_count, 5);
        assert_eq!(no_files.viewed_revision_no, Some(1));

        let page1 = engine
            .get_project_detail_with_options("paged-proj", None, true, Some(1), Some(2))
            .unwrap();
        let names1: Vec<&str> = page1.files.iter().map(|f| f.rel_path.as_str()).collect();
        assert_eq!(names1, vec!["dir/file_01.txt", "dir/file_02.txt"]);

        let tail = engine
            .get_project_detail_with_options("paged-proj", Some("1"), true, Some(3), None)
            .unwrap();
        let names_tail: Vec<&str> = tail.files.iter().map(|f| f.rel_path.as_str()).collect();
        assert_eq!(names_tail, vec!["dir/file_03.txt", "dir/file_04.txt"]);

        let full = engine
            .get_project_detail("paged-proj", Some(&r1_id))
            .unwrap();
        assert_eq!(full.files.len(), 5);
    }

    #[test]
    fn changed_files_json_caps_sample_and_keeps_exact_counts() {
        let total = MAX_CHANGED_FILES_SAMPLE + 250;
        let current: Vec<ProjectFileEntry> = (0..total)
            .map(|i| ProjectFileEntry {
                rel_path: format!("a/{i:05}.bin"),
                blake3_hash: "a".repeat(64),
                raw_size: 1,
                file_role: "other".into(),
                is_executable: false,
            })
            .collect();

        let init_diff = compute_changed_files_diff(None, &current);
        assert_eq!(init_diff.added.len(), MAX_CHANGED_FILES_SAMPLE);
        assert_eq!(init_diff.added_count, total);
        assert_eq!(init_diff.modified_count, 0);
        assert_eq!(init_diff.removed_count, 0);
        assert!(init_diff.truncated);

        let init_json: serde_json::Value = serde_json::to_value(&init_diff).unwrap();
        assert_eq!(init_json["addedCount"], total);
        assert_eq!(init_json["truncated"], true);

        let parent: Vec<(String, String)> = (0..total)
            .map(|i| (format!("old/{i:05}.bin"), "b".repeat(64)))
            .chain((0..total).map(|i| (format!("mod/{i:05}.bin"), "c".repeat(64))))
            .collect();
        let next: Vec<ProjectFileEntry> = (0..total)
            .map(|i| ProjectFileEntry {
                rel_path: format!("new/{i:05}.bin"),
                blake3_hash: "d".repeat(64),
                raw_size: 1,
                file_role: "other".into(),
                is_executable: false,
            })
            .chain((0..total).map(|i| ProjectFileEntry {
                rel_path: format!("mod/{i:05}.bin"),
                blake3_hash: "e".repeat(64),
                raw_size: 1,
                file_role: "other".into(),
                is_executable: false,
            }))
            .collect();

        let diff = compute_changed_files_diff(Some(&parent), &next);
        assert_eq!(diff.added.len(), MAX_CHANGED_FILES_SAMPLE);
        assert_eq!(diff.modified.len(), MAX_CHANGED_FILES_SAMPLE);
        assert_eq!(diff.removed.len(), MAX_CHANGED_FILES_SAMPLE);
        assert_eq!(diff.added_count, total);
        assert_eq!(diff.modified_count, total);
        assert_eq!(diff.removed_count, total);
        assert!(diff.truncated);

        let small_diff = compute_changed_files_diff(None, &current[..3]);
        assert!(!small_diff.truncated);
        let small_json: serde_json::Value = serde_json::to_value(&small_diff).unwrap();
        assert!(small_json.get("truncated").is_none());
        assert_eq!(small_json["addedCount"], 3);
    }

    #[test]
    fn ensure_blobs_present_batch_and_move_variant_pruning() {
        let tmp = tempdir().unwrap();
        let engine = VaultEngine::open(tmp.path().join("vault")).unwrap();
        let db = engine.db();

        // ensure_blobs_present_batch inserts new rows idempotently in a single transaction
        let h1 = "1".repeat(64);
        let h2 = "2".repeat(64);
        let batch = vec![
            (h1.clone(), 123, 100, CompressionKind::Zstd),
            (h2.clone(), 456, 456, CompressionKind::None),
            (h1.clone(), 999, 999, CompressionKind::None), // ignored duplicate
        ];
        db.ensure_blobs_present_batch(&batch).unwrap();
        db.ensure_blobs_present_batch(&[]).unwrap();

        let b1 = db.get_blob(&h1).unwrap().unwrap();
        assert_eq!(b1.raw_size, 123);
        assert_eq!(b1.stored_size, 100);
        assert_eq!(b1.compression, CompressionKind::Zstd);
        let b2 = db.get_blob(&h2).unwrap().unwrap();
        assert_eq!(b2.raw_size, 456);
        assert_eq!(b2.stored_size, 456);
        assert_eq!(b2.compression, CompressionKind::None);
        let layout_count: i64 = db
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM file_layouts WHERE file_hash IN (?1, ?2)",
                params![h1, h2],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(layout_count, 2);

        // Unrelated pre-existing empty character & empty skin must NEVER be pruned
        let unrelated_char = db
            .upsert_character("UnrelatedEmpty", None, None, None)
            .unwrap();
        let holder_char = db
            .upsert_character("HolderWithEmptySkin", None, None, None)
            .unwrap();
        let unrelated_skin = db
            .upsert_skin(&holder_char.id, "EmptySkin", None, None)
            .unwrap();

        // Case 1: moving the sole variant out prunes BOTH its vacated old skin and character
        let solo_char = db
            .upsert_character("SoloOld", None, None, Some("solo.png"))
            .unwrap();
        let solo_skin = db.upsert_skin(&solo_char.id, "Default", None, None).unwrap();
        let solo_var = db
            .upsert_variant(&solo_skin.id, "SoloVar", "D:/solo", Some("solo.png"), None, None, None, None)
            .unwrap();
        let moved_solo = db
            .update_variant_metadata(
                &solo_var.id,
                UpdateVariantInput {
                    character_name: Some("SilverPalace".into()),
                    skin_name: Some("SoloOld".into()),
                    name: None,
                    work_dir: None,
                    tags: None,
                },
            )
            .unwrap();
        assert_eq!(moved_solo.character_name, "SilverPalace");
        assert_eq!(moved_solo.skin_name, "SoloOld");

        let old_solo_char_exists: Option<String> = db
            .connection()
            .query_row(
                "SELECT id FROM characters WHERE id = ?1",
                params![solo_char.id],
                |row| row.get(0),
            )
            .optional()
            .unwrap();
        assert!(old_solo_char_exists.is_none());
        let old_solo_skin_exists: Option<String> = db
            .connection()
            .query_row(
                "SELECT id FROM skins WHERE id = ?1",
                params![solo_skin.id],
                |row| row.get(0),
            )
            .optional()
            .unwrap();
        assert!(old_solo_skin_exists.is_none());

        // Case 2: moving one variant out of a multi-variant character prunes only the vacated skin
        // and re-seeds the surviving character's cover_path from a surviving sibling variant.
        let shared_char = db
            .upsert_character("SharedOld", None, None, Some("moved_sec.png"))
            .unwrap();
        let s_moved = db.upsert_skin(&shared_char.id, "SkinA", None, None).unwrap();
        let s_stay = db.upsert_skin(&shared_char.id, "SkinB", None, None).unwrap();
        let v_moved = db
            .upsert_variant(&s_moved.id, "Moved", "D:/moved", Some("moved.png"), None, None, None, None)
            .unwrap();
        db.update_variant_secondary_thumbnail(&v_moved.id, Some("moved_sec.png"))
            .unwrap();
        let _v_stay = db
            .upsert_variant(&s_stay.id, "Stay", "D:/stay", Some("stay.png"), None, None, None, None)
            .unwrap();

        db.update_variant_metadata(
            &v_moved.id,
            UpdateVariantInput {
                character_name: Some("SilverPalace".into()),
                skin_name: Some("Moved".into()),
                name: None,
                work_dir: None,
                tags: None,
            },
        )
        .unwrap();

        let s_moved_exists: Option<String> = db
            .connection()
            .query_row(
                "SELECT id FROM skins WHERE id = ?1",
                params![s_moved.id],
                |row| row.get(0),
            )
            .optional()
            .unwrap();
        assert!(s_moved_exists.is_none());
        let shared_cover: Option<String> = db
            .connection()
            .query_row(
                "SELECT cover_path FROM characters WHERE id = ?1",
                params![shared_char.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(shared_cover.as_deref(), Some("stay.png"));

        // Unrelated empty character & skin remain untouched
        let unrelated_char_exists: Option<String> = db
            .connection()
            .query_row(
                "SELECT id FROM characters WHERE id = ?1",
                params![unrelated_char.id],
                |row| row.get(0),
            )
            .optional()
            .unwrap();
        assert!(unrelated_char_exists.is_some());
        let unrelated_skin_exists: Option<String> = db
            .connection()
            .query_row(
                "SELECT id FROM skins WHERE id = ?1",
                params![unrelated_skin.id],
                |row| row.get(0),
            )
            .optional()
            .unwrap();
        assert!(unrelated_skin_exists.is_some());
    }
}
