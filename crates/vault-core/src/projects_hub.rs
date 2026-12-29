use crate::archive_reader::is_archived_file_available;
use crate::cas::CasStore;
use crate::db::VaultDb;
use crate::error::{VaultError, VaultResult};
use crate::models::{CommitSyncState, RefKind, Version};
use crate::versioning::{normalize_rel_path, DEFAULT_BRANCH};
use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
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

fn default_project_type() -> String {
    "general".to_string()
}

fn default_project_status() -> String {
    "in_progress".to_string()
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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ChangedFilesDiff {
    #[serde(default)]
    added: Vec<String>,
    #[serde(default)]
    modified: Vec<String>,
    #[serde(default)]
    removed: Vec<String>,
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
        return ChangedFilesDiff {
            added,
            modified: Vec::new(),
            removed: Vec::new(),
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
    ChangedFilesDiff {
        added,
        modified,
        removed,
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
    })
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
           (SELECT COUNT(*) FROM project_references pr WHERE pr.project_slug = p.slug) AS reference_count
    FROM projects p";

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
        let mut stmt = self.connection().prepare(
            "SELECT id, project_slug, revision_no, parent_revision_id, content_hash,
                    changelog, source_node, file_count, total_bytes, changed_files_json, created_at
             FROM project_revisions
             WHERE project_slug = ?1
             ORDER BY revision_no DESC",
        )?;
        let rows = stmt.query_map(params![slug], map_project_revision)?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    fn list_project_files_raw(&self, revision_id: &str) -> VaultResult<Vec<ProjectFileEntry>> {
        let mut stmt = self.connection().prepare(
            "SELECT rel_path, blake3_hash, raw_size, file_role, is_executable
             FROM project_revision_files
             WHERE revision_id = ?1
             ORDER BY rel_path ASC",
        )?;
        let rows = stmt.query_map(params![revision_id], map_project_file_entry)?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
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

    pub fn get_project(
        &self,
        slug: &str,
        revision_no: Option<u64>,
        include_deleted: bool,
    ) -> VaultResult<ProjectDetail> {
        let slug_clean = slug.trim();
        let project = self
            .get_project_summary_raw(slug_clean, include_deleted)?
            .ok_or_else(|| VaultError::NotFound(format!("Project not found: {slug_clean}")))?;
        let revisions = self.list_project_revisions_raw(slug_clean)?;
        let target_revision_id = match revision_no {
            Some(rev_no) => {
                let rev = revisions
                    .iter()
                    .find(|r| r.revision_no == rev_no)
                    .ok_or_else(|| {
                        VaultError::NotFound(format!(
                            "Revision {rev_no} not found for project '{slug_clean}'"
                        ))
                    })?;
                Some(rev.id.clone())
            }
            None => project.current_revision_id.clone(),
        };
        let files = match target_revision_id {
            Some(ref rev_id) => self.list_project_files_raw(rev_id)?,
            None => Vec::new(),
        };
        let references = self.list_project_references_raw(slug_clean)?;
        Ok(ProjectDetail {
            project,
            files,
            revisions,
            references,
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
            for f in &prepared_files {
                let blob = self
                    .get_blob(&f.blake3_hash)?
                    .ok_or_else(|| VaultError::BlobMissing {
                        path: PathBuf::from(format!("blobs/{}", f.blake3_hash)),
                        hash: f.blake3_hash.clone(),
                    })?;
                if blob.raw_size != f.raw_size {
                    return Err(VaultError::InvalidArgument(format!(
                        "raw_size mismatch for '{}' ({}): manifest declared {}, blob has {}",
                        f.rel_path, f.blake3_hash, f.raw_size, blob.raw_size
                    )));
                }
            }

            let existing = self.get_project_summary_raw(&meta.slug, true)?;
            let active_rev_no = existing
                .as_ref()
                .filter(|p| p.deleted_at.is_none())
                .map(|p| p.current_revision_no)
                .unwrap_or(0);

            if let Some(expected) = input.expected_revision_no {
                if expected != active_rev_no {
                    let actual_hash = existing
                        .as_ref()
                        .filter(|p| p.deleted_at.is_none())
                        .map(|p| p.content_hash.as_str())
                        .unwrap_or("");
                    return Err(VaultError::Conflict(format!(
                        "PROJECT_CONFLICT:{}:{active_rev_no}:{actual_hash}: expected revision {expected}, actual {active_rev_no}",
                        meta.slug
                    )));
                }
            }

            let metadata_value = meta.metadata.unwrap_or_else(|| {
                existing
                    .as_ref()
                    .map(|p| p.metadata.clone())
                    .unwrap_or_else(|| serde_json::json!({}))
            });
            let metadata_json = serde_json::to_string(&metadata_value)?;
            let now = Utc::now().to_rfc3339();

            let mut skip_new_revision = false;
            if let Some(ref cur) = existing {
                if cur.deleted_at.is_none()
                    && cur.current_revision_id.is_some()
                    && cur.content_hash == content_hash
                {
                    if let Some(ref rev_id) = cur.current_revision_id {
                        let cur_files = self.list_project_files_raw(rev_id)?;
                        skip_new_revision = cur_files.len() == prepared_files.len()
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
            } else {
                let next_rev_no = existing
                    .as_ref()
                    .map(|p| p.current_revision_no)
                    .unwrap_or(0)
                    + 1;
                let parent_revision_id = existing
                    .as_ref()
                    .and_then(|p| p.current_revision_id.clone());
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

                conn.execute(
                    "INSERT INTO project_revisions (
                        id, project_slug, revision_no, parent_revision_id, content_hash,
                        changelog, source_node, file_count, total_bytes, changed_files_json,
                        created_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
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
                    ],
                )?;

                for f in &prepared_files {
                    conn.execute(
                        "INSERT INTO project_revision_files (
                            revision_id, rel_path, blake3_hash, raw_size, file_role, is_executable
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                        params![
                            rev_id,
                            f.rel_path,
                            f.blake3_hash,
                            f.raw_size as i64,
                            f.file_role,
                            if f.is_executable { 1 } else { 0 },
                        ],
                    )?;
                }

                conn.execute(
                    "INSERT INTO projects (
                        slug, name, project_type, status, description, tags_json,
                        local_dir, cover_path, current_revision_id, current_revision_no,
                        content_hash, file_count, total_bytes, source_node, metadata_json,
                        created_at, updated_at, deleted_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, NULL)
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
                        rev_id,
                        next_rev_no as i64,
                        content_hash,
                        file_count as i64,
                        total_bytes_i64,
                        meta.source_node,
                        metadata_json,
                        created_at,
                        now,
                    ],
                )?;

                let _ = self.recompute_blob_ref_counts()?;
            }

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
            Ok(())
        })();

        if let Err(err) = tx_res {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(err);
        }
        conn.execute_batch("COMMIT")?;

        self.get_project(&meta.slug, None, false)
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
    use crate::models::{CreateVersionInput, FileRole, SnapshotFileInput, SourceType};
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
}
