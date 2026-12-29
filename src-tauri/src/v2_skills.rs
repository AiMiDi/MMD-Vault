use crate::service::{ApiError, AppState};
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
use vault_core::{
    is_valid_skill_slug, normalize_rel_path, parse_skill_conflict_error, LessonCandidateStatus,
    LessonReviewAction, LessonStatus, LessonTier, RecordLessonInput, RecordLessonResult,
    ReviewLessonCandidateInput, ReviewLessonCandidateResult, SkillBudgetSummary, SkillDetail,
    SkillFileInput, SkillLessonCandidateRecord, SkillLessonRecord, SkillManifestResponse,
    SkillPushResult, SkillRevisionFileRecord, SkillSummary, UpsertSkillRevisionInput, VaultError,
};

const SKILL_JSON_BODY_LIMIT: usize = 64 * 1024 * 1024;

pub fn skill_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v2/skills", get(handle_list_skills))
        .route("/api/v2/skills/manifest", get(handle_skills_manifest))
        .route("/api/v2/skills/sync/push", post(handle_push_skills))
        .route(
            "/api/v2/skills/:slug",
            get(handle_get_skill)
                .put(handle_upsert_skill)
                .delete(handle_delete_skill),
        )
        .route("/api/v2/skills/:slug/file", get(handle_get_skill_file_query))
        .route(
            "/api/v2/skills/:slug/files/*rel_path",
            get(handle_get_skill_file_wildcard),
        )
        .route(
            "/api/v2/skill-lessons",
            get(handle_list_lessons).post(handle_record_lesson),
        )
        .route(
            "/api/v2/skill-lessons/candidates",
            get(handle_list_candidates),
        )
        .route(
            "/api/v2/skill-lessons/candidates/:id/review",
            post(handle_review_candidate),
        )
        .route("/api/v2/skill-lessons/budget", get(handle_skill_budget))
        .layer(DefaultBodyLimit::max(SKILL_JSON_BODY_LIMIT))
}

// -----------------------------------------------------------------------------
// DTOs
// -----------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListSkillsQuery {
    pub q: Option<String>,
    pub scope: Option<String>,
    #[serde(default)]
    pub include_deleted: Option<bool>,
    pub limit: Option<usize>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillListResponseDto {
    pub skills: Vec<SkillSummary>,
    pub total: usize,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestQuery {
    pub scope: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetSkillQuery {
    pub revision_no: Option<u64>,
    #[serde(default)]
    pub include_deleted: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillFileQuery {
    pub path: Option<String>,
    pub revision_no: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillFileRevisionQuery {
    pub revision_no: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpSkillFileInput {
    pub rel_path: String,
    #[serde(default)]
    pub blake3_hash: Option<String>,
    #[serde(default)]
    pub raw_size: Option<u64>,
    #[serde(default)]
    pub content_text: Option<String>,
    #[serde(default)]
    pub content_base64: Option<String>,
    #[serde(default)]
    pub mime_type: Option<String>,
    #[serde(default)]
    pub is_text: Option<bool>,
    #[serde(default)]
    pub is_executable: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpSkillPushItem {
    pub slug: String,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub changelog: Option<String>,
    #[serde(default)]
    pub expected_revision_no: Option<u64>,
    #[serde(default)]
    pub expected_content_hash: Option<String>,
    #[serde(default)]
    pub force: Option<bool>,
    #[serde(default)]
    pub source_node: Option<String>,
    #[serde(default)]
    pub files: Vec<HttpSkillFileInput>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PushSkillsRequest {
    #[serde(default)]
    pub source_node: Option<String>,
    #[serde(default)]
    pub force: bool,
    #[serde(default)]
    pub skills: Vec<HttpSkillPushItem>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PushSkillsResponse {
    pub results: Vec<SkillPushResult>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertSkillHttpRequest {
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub changelog: Option<String>,
    #[serde(default)]
    pub expected_revision_no: Option<u64>,
    #[serde(default)]
    pub expected_content_hash: Option<String>,
    #[serde(default)]
    pub force: bool,
    #[serde(default)]
    pub source_node: Option<String>,
    #[serde(default)]
    pub skill_md: Option<String>,
    #[serde(default)]
    pub files: Option<Vec<HttpSkillFileInput>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteSkillQuery {
    pub actor_node: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteSkillResponseDto {
    pub deleted: bool,
    pub slug: String,
    pub deleted_at: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListLessonsQuery {
    pub q: Option<String>,
    pub scope: Option<String>,
    pub tier: Option<String>,
    pub status: Option<String>,
    pub include_global: Option<bool>,
    pub limit: Option<usize>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListLessonsResponseDto {
    pub lessons: Vec<SkillLessonRecord>,
    pub total: usize,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordLessonHttpRequest {
    pub title: String,
    pub problem: String,
    pub solution: String,
    #[serde(default)]
    pub error_signature: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub tier: Option<String>,
    #[serde(default)]
    pub signal_type: Option<String>,
    #[serde(default)]
    pub confidence: Option<f64>,
    #[serde(default)]
    pub slug: Option<String>,
    #[serde(default)]
    pub target_path: Option<String>,
    #[serde(default)]
    pub evidence: Option<serde_json::Value>,
    #[serde(default)]
    pub source_node: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListCandidatesQuery {
    pub scope: Option<String>,
    pub status: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListCandidatesResponseDto {
    pub candidates: Vec<SkillLessonCandidateRecord>,
    pub total: usize,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewCandidateHttpRequest {
    pub action: String,
    #[serde(default)]
    pub target_tier: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub actor_node: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillBudgetQuery {
    pub scope: Option<String>,
    #[serde(default)]
    pub include_global: Option<bool>,
}

// -----------------------------------------------------------------------------
// Error mapping & pure-Rust Base64 codec (no extra Cargo deps)
// -----------------------------------------------------------------------------

pub(crate) fn map_skill_error(err: VaultError) -> ApiError {
    if let Some(conflict) = parse_skill_conflict_error(&err) {
        let mut extra = serde_json::Map::new();
        extra.insert("slug".to_string(), serde_json::json!(conflict.slug));
        extra.insert(
            "currentRevisionNo".to_string(),
            serde_json::json!(conflict.current_revision_no),
        );
        extra.insert(
            "currentContentHash".to_string(),
            serde_json::json!(conflict.current_content_hash),
        );
        extra.insert("conflict".to_string(), serde_json::json!(conflict));
        return ApiError {
            status: StatusCode::CONFLICT,
            message: format!(
                "技能 '{}' 存在并发修订冲突（服务端当前为 r{}）",
                extra["slug"].as_str().unwrap_or(""),
                extra["currentRevisionNo"].as_u64().unwrap_or(0)
            ),
            error_code: Some("SKILL_CONFLICT"),
            extra: Some(extra),
        };
    }
    ApiError::from(err)
}

pub(crate) fn decode_base64(input: &str) -> Result<Vec<u8>, ApiError> {
    let mut cleaned = Vec::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        cleaned.push(b);
    }
    if cleaned.is_empty() {
        return Ok(Vec::new());
    }
    if cleaned.len() % 4 != 0 {
        return Err(ApiError::bad_request("Invalid base64 length"));
    }

    let val = |b: u8| -> Result<u8, ApiError> {
        match b {
            b'A'..=b'Z' => Ok(b - b'A'),
            b'a'..=b'z' => Ok(b - b'a' + 26),
            b'0'..=b'9' => Ok(b - b'0' + 52),
            b'+' | b'-' => Ok(62),
            b'/' | b'_' => Ok(63),
            _ => Err(ApiError::bad_request(format!(
                "Invalid base64 byte: 0x{b:02x}"
            ))),
        }
    };

    let mut out = Vec::with_capacity(cleaned.len() / 4 * 3);
    for chunk in cleaned.chunks_exact(4) {
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' {
            let c = val(chunk[2])?;
            out.push((b << 4) | (c >> 2));
            if chunk[3] != b'=' {
                let d = val(chunk[3])?;
                out.push((c << 6) | d);
            }
        } else if chunk[3] != b'=' {
            return Err(ApiError::bad_request("Invalid base64 padding"));
        }
    }
    Ok(out)
}

pub(crate) fn encode_base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    let mut i = 0;
    while i + 3 <= data.len() {
        let n = ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8) | (data[i + 2] as u32);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        out.push(TABLE[(n & 0x3f) as usize] as char);
        i += 3;
    }
    let rem = data.len() - i;
    if rem == 1 {
        let n = (data[i] as u32) << 16;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push('=');
        out.push('=');
    } else if rem == 2 {
        let n = ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        out.push('=');
    }
    out
}

fn parse_tier_opt(raw: Option<&str>) -> Result<Option<LessonTier>, ApiError> {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    match s.to_ascii_lowercase().as_str() {
        "memory" => Ok(Some(LessonTier::Memory)),
        "rule" => Ok(Some(LessonTier::Rule)),
        "skill" => Ok(Some(LessonTier::Skill)),
        other => Err(ApiError::bad_request(format!(
            "Invalid lesson tier '{other}' (expected memory|rule|skill)"
        ))),
    }
}

fn parse_status_opt(raw: Option<&str>) -> Result<Option<LessonStatus>, ApiError> {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    match s.to_ascii_lowercase().as_str() {
        "active" => Ok(Some(LessonStatus::Active)),
        "archived" => Ok(Some(LessonStatus::Archived)),
        "superseded" => Ok(Some(LessonStatus::Superseded)),
        other => Err(ApiError::bad_request(format!(
            "Invalid lesson status '{other}' (expected active|archived|superseded)"
        ))),
    }
}

fn parse_candidate_status_opt(
    raw: Option<&str>,
) -> Result<Option<LessonCandidateStatus>, ApiError> {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    match s.to_ascii_lowercase().as_str() {
        "all" => Ok(None),
        "pending" => Ok(Some(LessonCandidateStatus::Pending)),
        "approved_memory" => Ok(Some(LessonCandidateStatus::ApprovedMemory)),
        "approved_rule" => Ok(Some(LessonCandidateStatus::ApprovedRule)),
        "approved_skill" => Ok(Some(LessonCandidateStatus::ApprovedSkill)),
        "rejected" => Ok(Some(LessonCandidateStatus::Rejected)),
        other => Err(ApiError::bad_request(format!(
            "Invalid candidate status '{other}'"
        ))),
    }
}

fn parse_review_action(raw: &str) -> Result<LessonReviewAction, ApiError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "approve" => Ok(LessonReviewAction::Approve),
        "reject" => Ok(LessonReviewAction::Reject),
        other => Err(ApiError::bad_request(format!(
            "Invalid review action '{other}' (expected approve|reject)"
        ))),
    }
}

fn normalize_skill_query_rel_path(raw: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim().trim_start_matches('/');
    if trimmed.is_empty() {
        return Err(ApiError::bad_request("File path is required"));
    }
    normalize_rel_path(trimmed).map_err(|e| ApiError::bad_request(e.to_string()))
}

// -----------------------------------------------------------------------------
// Shared Core Operations (reused by HTTP handlers and MCP Streamable HTTP)
// -----------------------------------------------------------------------------

pub(crate) fn run_blocking_skill<F, T>(f: F) -> impl std::future::Future<Output = Result<T, ApiError>>
where
    F: FnOnce() -> Result<T, ApiError> + Send + 'static,
    T: Send + 'static,
{
    async move {
        tokio::task::spawn_blocking(f)
            .await
            .map_err(|e| ApiError::internal(format!("Skill worker task join error: {e}")))?
    }
}

pub(crate) fn list_skills_sync(
    state: &AppState,
    query: Option<&str>,
    scope: Option<&str>,
    include_deleted: bool,
    limit: Option<usize>,
) -> Result<Vec<SkillSummary>, ApiError> {
    let engine = state.lock_engine()?;
    let mut skills = engine
        .list_skills(query, scope, include_deleted)
        .map_err(map_skill_error)?;
    if let Some(max_items) = limit {
        skills.truncate(max_items.clamp(1, 500));
    }
    Ok(skills)
}

pub(crate) fn get_skill_detail_sync(
    state: &AppState,
    slug: &str,
    revision_no: Option<u64>,
    include_deleted: bool,
) -> Result<SkillDetail, ApiError> {
    let slug_clean = slug.trim();
    if !is_valid_skill_slug(slug_clean) {
        return Err(ApiError::bad_request(format!(
            "Invalid skill slug '{slug_clean}'"
        )));
    }
    let cas = state.cas_snapshot()?;
    let (skill, revisions, files, skill_md_blob) = {
        let engine = state.lock_engine()?;
        let db = engine.db();
        let skill = db
            .get_skill_summary(slug_clean, include_deleted)
            .map_err(map_skill_error)?
            .ok_or_else(|| ApiError::not_found(format!("Skill not found: {slug_clean}")))?;
        let revisions = db
            .list_skill_revisions(slug_clean)
            .map_err(map_skill_error)?;
        let target_rev_id = if let Some(req_rev_no) = revision_no {
            Some(
                revisions
                    .iter()
                    .find(|r| r.revision_no == req_rev_no)
                    .ok_or_else(|| {
                        ApiError::not_found(format!(
                            "Revision r{req_rev_no} not found for skill '{slug_clean}'"
                        ))
                    })?
                    .id
                    .clone(),
            )
        } else {
            skill.current_revision_id.clone()
        };
        let files = match target_rev_id {
            Some(ref rid) => db
                .list_skill_revision_files(rid)
                .map_err(map_skill_error)?,
            None => Vec::new(),
        };
        let skill_md_blob = files
            .iter()
            .find(|f| f.rel_path.eq_ignore_ascii_case("SKILL.md"))
            .map(|f| {
                let comp = db
                    .get_blob(&f.blake3_hash)
                    .ok()
                    .flatten()
                    .map(|b| b.compression);
                (f.blake3_hash.clone(), comp)
            });
        (skill, revisions, files, skill_md_blob)
    };

    // Read SKILL.md bytes lock-free from CAS
    let skill_md = skill_md_blob
        .and_then(|(hash, comp)| cas.read_blob_bytes(&hash, comp).ok())
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_default();

    Ok(SkillDetail {
        skill,
        skill_md,
        files,
        revisions,
    })
}

pub(crate) fn read_skill_file_sync(
    state: &AppState,
    slug: &str,
    rel_path: &str,
    revision_no: Option<u64>,
) -> Result<(SkillRevisionFileRecord, Vec<u8>, u64, String), ApiError> {
    let slug_clean = slug.trim();
    if !is_valid_skill_slug(slug_clean) {
        return Err(ApiError::bad_request(format!(
            "Invalid skill slug '{slug_clean}'"
        )));
    }
    let clean_path = normalize_skill_query_rel_path(rel_path)?;
    let cas = state.cas_snapshot()?;

    let (file_rec, rev_no, skill_hash, comp) = {
        let engine = state.lock_engine()?;
        let db = engine.db();
        let skill = db
            .get_skill_summary(slug_clean, false)
            .map_err(map_skill_error)?
            .ok_or_else(|| ApiError::not_found(format!("Skill not found: {slug_clean}")))?;

        let (rec, target_rev_no, target_hash) = if let Some(req_rev_no) = revision_no {
            let revs = db
                .list_skill_revisions(slug_clean)
                .map_err(map_skill_error)?;
            let rev = revs
                .iter()
                .find(|r| r.revision_no == req_rev_no)
                .ok_or_else(|| {
                    ApiError::not_found(format!(
                        "Revision r{req_rev_no} not found for skill '{slug_clean}'"
                    ))
                })?;
            let files = db
                .list_skill_revision_files(&rev.id)
                .map_err(map_skill_error)?;
            let rec = files
                .into_iter()
                .find(|f| f.rel_path == clean_path)
                .ok_or_else(|| {
                    ApiError::not_found(format!(
                        "File '{clean_path}' not found in skill '{slug_clean}' r{req_rev_no}"
                    ))
                })?;
            (rec, rev.revision_no, rev.content_hash.clone())
        } else {
            let rec = db
                .get_skill_file_record(slug_clean, &clean_path)
                .map_err(map_skill_error)?
                .ok_or_else(|| {
                    ApiError::not_found(format!(
                        "File '{clean_path}' not found in skill '{slug_clean}'"
                    ))
                })?;
            (rec, skill.current_revision_no, skill.content_hash)
        };
        let comp = db
            .get_blob(&rec.blake3_hash)
            .map_err(map_skill_error)?
            .map(|b| b.compression);
        (rec, target_rev_no, target_hash, comp)
    };

    // Read file bytes lock-free from CAS
    let bytes = cas
        .read_blob_bytes(&file_rec.blake3_hash, comp)
        .map_err(map_skill_error)?;
    Ok((file_rec, bytes, rev_no, skill_hash))
}

/// Lock-free CAS write phase followed by brief SQLite commit phase.
pub(crate) fn push_single_skill_sync(
    state: &AppState,
    item: HttpSkillPushItem,
    default_source_node: Option<&str>,
    default_force: bool,
) -> Result<SkillPushResult, ApiError> {
    let slug = item.slug.trim().to_string();
    if !is_valid_skill_slug(&slug) {
        return Err(ApiError::bad_request(format!(
            "Invalid skill slug '{slug}': must match ^[a-z0-9][a-z0-9-]{{1,62}}$"
        )));
    }
    if item.files.is_empty() {
        return Err(ApiError::bad_request(format!(
            "Skill '{slug}' must include at least one file"
        )));
    }

    let _io_read = state.acquire_storage_read()?;
    let cas = state.cas_snapshot()?;
    let mut stored_inline_blobs = Vec::new();
    let mut core_files = Vec::with_capacity(item.files.len());

    for f in item.files {
        let rel_path = normalize_skill_query_rel_path(&f.rel_path)?;
        let inline_bytes: Option<Vec<u8>> = if let Some(b64) = f.content_base64 {
            Some(decode_base64(&b64)?)
        } else {
            f.content_text.map(|t| t.into_bytes())
        };

        if let Some(bytes) = inline_bytes {
            // Heavy BLAKE3 + Zstd + disk I/O runs 100% outside `state.lock_engine()`!
            let info = cas
                .put_bytes(&bytes, Some(&rel_path))
                .map_err(map_skill_error)?;
            let is_text = f.is_text.unwrap_or_else(|| std::str::from_utf8(&bytes).is_ok());
            core_files.push(SkillFileInput {
                rel_path,
                blake3_hash: Some(info.blake3_hash.clone()),
                raw_size: Some(info.raw_size),
                content_text: None,
                content_bytes: None,
                mime_type: f.mime_type,
                is_text: Some(is_text),
                is_executable: f.is_executable,
            });
            stored_inline_blobs.push(info);
        } else {
            core_files.push(SkillFileInput {
                rel_path,
                blake3_hash: f.blake3_hash,
                raw_size: f.raw_size,
                content_text: None,
                content_bytes: None,
                mime_type: f.mime_type,
                is_text: f.is_text,
                is_executable: f.is_executable,
            });
        }
    }

    if !stored_inline_blobs.is_empty() {
        state.pin_upload_hashes(stored_inline_blobs.iter().map(|b| b.blake3_hash.as_str()));
    }

    let source_node = item
        .source_node
        .or_else(|| default_source_node.map(ToOwned::to_owned));
    let force = item.force.unwrap_or(default_force);

    let engine = state.lock_engine()?;
    let db = engine.db();
    for info in &stored_inline_blobs {
        db.ensure_blob_present(
            &info.blake3_hash,
            info.raw_size,
            info.stored_size,
            info.compression,
        )
        .map_err(map_skill_error)?;
    }

    engine
        .upsert_skill_revision(UpsertSkillRevisionInput {
            slug,
            scope: item.scope,
            name: item.name,
            description: item.description,
            changelog: item.changelog,
            expected_revision_no: item.expected_revision_no,
            expected_content_hash: item.expected_content_hash,
            force,
            source_node,
            files: core_files,
        })
        .map_err(map_skill_error)
}

pub(crate) fn upsert_skill_detail_sync(
    state: &AppState,
    slug: &str,
    req: UpsertSkillHttpRequest,
) -> Result<SkillDetail, ApiError> {
    let slug_clean = slug.trim().to_string();
    if !is_valid_skill_slug(&slug_clean) {
        return Err(ApiError::bad_request(format!(
            "Invalid skill slug '{slug_clean}'"
        )));
    }

    let mut merged: BTreeMap<String, HttpSkillFileInput> = BTreeMap::new();

    // When only `skillMd` is provided, keep existing companion files from current revision.
    let explicit_files = req.files.unwrap_or_default();
    if explicit_files.is_empty() && req.skill_md.is_some() {
        let engine = state.lock_engine()?;
        let db = engine.db();
        if let Some(existing) = db
            .get_skill_summary(&slug_clean, true)
            .map_err(map_skill_error)?
        {
            if let Some(rev_id) = existing.current_revision_id {
                for f in db
                    .list_skill_revision_files(&rev_id)
                    .map_err(map_skill_error)?
                {
                    merged.insert(
                        f.rel_path.clone(),
                        HttpSkillFileInput {
                            rel_path: f.rel_path,
                            blake3_hash: Some(f.blake3_hash),
                            raw_size: Some(f.raw_size),
                            content_text: None,
                            content_base64: None,
                            mime_type: Some(f.mime_type),
                            is_text: Some(f.is_text),
                            is_executable: f.is_executable,
                        },
                    );
                }
            }
        }
    }

    for f in explicit_files {
        let rel = normalize_skill_query_rel_path(&f.rel_path)?;
        merged.insert(
            rel.clone(),
            HttpSkillFileInput {
                rel_path: rel,
                ..f
            },
        );
    }

    if let Some(md) = req.skill_md {
        merged.insert(
            "SKILL.md".to_string(),
            HttpSkillFileInput {
                rel_path: "SKILL.md".to_string(),
                blake3_hash: None,
                raw_size: None,
                content_text: Some(md),
                content_base64: None,
                mime_type: Some("text/markdown; charset=utf-8".to_string()),
                is_text: Some(true),
                is_executable: false,
            },
        );
    }

    let push_res = push_single_skill_sync(
        state,
        HttpSkillPushItem {
            slug: slug_clean.clone(),
            scope: req.scope,
            name: req.name,
            description: req.description,
            changelog: req.changelog,
            expected_revision_no: req.expected_revision_no,
            expected_content_hash: req.expected_content_hash,
            force: Some(req.force),
            source_node: req.source_node,
            files: merged.into_values().collect(),
        },
        None,
        req.force,
    )?;

    if !push_res.missing_blobs.is_empty() {
        let mut extra = serde_json::Map::new();
        extra.insert(
            "missingBlobs".to_string(),
            serde_json::json!(push_res.missing_blobs),
        );
        return Err(ApiError {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            message: format!("技能 '{}' 缺少引用的 CAS 文件对象", slug_clean),
            error_code: Some("NEEDS_BLOBS"),
            extra: Some(extra),
        });
    }

    get_skill_detail_sync(state, &slug_clean, None, false)
}

pub(crate) fn get_skills_manifest_sync(
    state: &AppState,
    scope: Option<&str>,
) -> Result<SkillManifestResponse, ApiError> {
    let engine = state.lock_engine()?;
    engine.get_skills_manifest(scope).map_err(map_skill_error)
}

pub(crate) fn record_lesson_sync(
    state: &AppState,
    req: RecordLessonHttpRequest,
) -> Result<RecordLessonResult, ApiError> {
    let tier = parse_tier_opt(req.tier.as_deref())?.unwrap_or(LessonTier::Memory);
    let engine = state.lock_engine()?;
    engine
        .record_lesson(RecordLessonInput {
            title: req.title,
            problem: req.problem,
            solution: req.solution,
            error_signature: req.error_signature.unwrap_or_default(),
            tags: req.tags.unwrap_or_default(),
            scope: req.scope,
            tier,
            signal_type: req.signal_type.unwrap_or_default(),
            confidence: req.confidence.unwrap_or(0.8),
            slug: req.slug.unwrap_or_default(),
            target_path: req.target_path.unwrap_or_default(),
            evidence: req.evidence,
            source_node: req.source_node.unwrap_or_default(),
        })
        .map_err(map_skill_error)
}

pub(crate) fn list_lessons_sync(
    state: &AppState,
    q: Option<&str>,
    scope: Option<&str>,
    tier: Option<&str>,
    status: Option<&str>,
    include_global: bool,
    limit: usize,
) -> Result<Vec<SkillLessonRecord>, ApiError> {
    let tier_enum = parse_tier_opt(tier)?;
    let status_enum = parse_status_opt(status)?;
    let engine = state.lock_engine()?;
    engine
        .list_skill_lessons(q, scope, tier_enum, status_enum, include_global, limit)
        .map_err(map_skill_error)
}

pub(crate) fn list_candidates_sync(
    state: &AppState,
    scope: Option<&str>,
    status: Option<&str>,
    limit: Option<usize>,
) -> Result<Vec<SkillLessonCandidateRecord>, ApiError> {
    let status_enum = parse_candidate_status_opt(status)?;
    let engine = state.lock_engine()?;
    let mut items = engine
        .list_lesson_candidates(scope, status_enum)
        .map_err(map_skill_error)?;
    if let Some(max_items) = limit {
        items.truncate(max_items.clamp(1, 500));
    }
    Ok(items)
}

pub(crate) fn review_candidate_sync(
    state: &AppState,
    candidate_id: &str,
    req: ReviewCandidateHttpRequest,
) -> Result<ReviewLessonCandidateResult, ApiError> {
    let action = parse_review_action(&req.action)?;
    let target_tier = parse_tier_opt(req.target_tier.as_deref())?;
    let engine = state.lock_engine()?;
    engine
        .review_lesson_candidate(
            candidate_id,
            ReviewLessonCandidateInput {
                action,
                target_tier,
                note: req.note.unwrap_or_default(),
                actor_node: req.actor_node.unwrap_or_default(),
            },
        )
        .map_err(map_skill_error)
}

pub(crate) fn compute_budget_sync(
    state: &AppState,
    scope: Option<&str>,
) -> Result<SkillBudgetSummary, ApiError> {
    let engine = state.lock_engine()?;
    engine.compute_skill_budget(scope).map_err(map_skill_error)
}

// -----------------------------------------------------------------------------
// HTTP Route Handlers
// -----------------------------------------------------------------------------

async fn handle_list_skills(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ListSkillsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let skills = run_blocking_skill(move || {
        list_skills_sync(
            &state,
            query.q.as_deref(),
            query.scope.as_deref(),
            query.include_deleted.unwrap_or(false),
            query.limit,
        )
    })
    .await?;
    let total = skills.len();
    Ok(Json(SkillListResponseDto { skills, total }))
}

async fn handle_skills_manifest(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ManifestQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let manifest =
        run_blocking_skill(move || get_skills_manifest_sync(&state, query.scope.as_deref())).await?;
    Ok(Json(manifest))
}

async fn handle_push_skills(
    State(state): State<Arc<AppState>>,
    Json(body): Json<PushSkillsRequest>,
) -> Result<impl IntoResponse, ApiError> {
    if body.skills.is_empty() {
        return Ok(Json(PushSkillsResponse {
            results: Vec::new(),
        }));
    }
    let results = run_blocking_skill(move || {
        let mut out = Vec::with_capacity(body.skills.len());
        for item in body.skills {
            let res = push_single_skill_sync(
                &state,
                item,
                body.source_node.as_deref(),
                body.force,
            )?;
            out.push(res);
        }
        Ok(out)
    })
    .await?;
    Ok(Json(PushSkillsResponse { results }))
}

async fn handle_get_skill(
    State(state): State<Arc<AppState>>,
    Path(slug): Path<String>,
    Query(query): Query<GetSkillQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let detail = run_blocking_skill(move || {
        get_skill_detail_sync(
            &state,
            &slug,
            query.revision_no,
            query.include_deleted.unwrap_or(false),
        )
    })
    .await?;
    Ok(Json(detail))
}

async fn handle_upsert_skill(
    State(state): State<Arc<AppState>>,
    Path(slug): Path<String>,
    Json(body): Json<UpsertSkillHttpRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let detail = run_blocking_skill(move || upsert_skill_detail_sync(&state, &slug, body)).await?;
    Ok(Json(detail))
}

async fn handle_delete_skill(
    State(state): State<Arc<AppState>>,
    Path(slug): Path<String>,
    Query(query): Query<DeleteSkillQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let slug_for_resp = slug.clone();
    let deleted_at = run_blocking_skill(move || {
        let actor = query.actor_node.unwrap_or_default();
        let engine = state.lock_engine()?;
        engine
            .soft_delete_skill(slug.trim(), actor.trim())
            .map_err(map_skill_error)
    })
    .await?;
    Ok(Json(DeleteSkillResponseDto {
        deleted: true,
        slug: slug_for_resp,
        deleted_at,
    }))
}

fn build_skill_file_response(
    file_rec: SkillRevisionFileRecord,
    bytes: Vec<u8>,
    rev_no: u64,
    skill_hash: String,
) -> Response {
    let mut ctype = file_rec.mime_type.clone();
    if ctype.trim().is_empty() {
        ctype = if file_rec.is_text {
            "text/plain; charset=utf-8".to_string()
        } else {
            "application/octet-stream".to_string()
        };
    } else if file_rec.is_text && ctype.starts_with("text/") && !ctype.contains("charset=") {
        ctype.push_str("; charset=utf-8");
    }

    let mut builder = Response::builder().status(StatusCode::OK);
    if let Ok(val) = HeaderValue::from_str(&ctype) {
        builder = builder.header(header::CONTENT_TYPE, val);
    }
    let etag = format!("\"{}\"", file_rec.blake3_hash);
    if let Ok(val) = HeaderValue::from_str(&etag) {
        builder = builder.header(header::ETAG, val);
    }
    if let Ok(val) = HeaderValue::from_str(&rev_no.to_string()) {
        builder = builder.header("x-skill-revision-no", val);
    }
    if let Ok(val) = HeaderValue::from_str(&skill_hash) {
        builder = builder.header("x-skill-hash", val);
    }
    builder = builder.header(header::CACHE_CONTROL, "no-cache");
    builder
        .body(Body::from(bytes))
        .unwrap_or_else(|e| ApiError::internal(format!("Failed to build response: {e}")).into_response())
}

async fn handle_get_skill_file_query(
    State(state): State<Arc<AppState>>,
    Path(slug): Path<String>,
    Query(query): Query<SkillFileQuery>,
) -> Result<Response, ApiError> {
    let rel_path = query
        .path
        .ok_or_else(|| ApiError::bad_request("Query parameter 'path' is required"))?;
    let (file_rec, bytes, rev_no, skill_hash) = run_blocking_skill(move || {
        read_skill_file_sync(&state, &slug, &rel_path, query.revision_no)
    })
    .await?;
    Ok(build_skill_file_response(file_rec, bytes, rev_no, skill_hash))
}

async fn handle_get_skill_file_wildcard(
    State(state): State<Arc<AppState>>,
    Path((slug, rel_path)): Path<(String, String)>,
    Query(query): Query<SkillFileRevisionQuery>,
) -> Result<Response, ApiError> {
    let (file_rec, bytes, rev_no, skill_hash) = run_blocking_skill(move || {
        read_skill_file_sync(&state, &slug, &rel_path, query.revision_no)
    })
    .await?;
    Ok(build_skill_file_response(file_rec, bytes, rev_no, skill_hash))
}

async fn handle_list_lessons(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ListLessonsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let lessons = run_blocking_skill(move || {
        list_lessons_sync(
            &state,
            query.q.as_deref(),
            query.scope.as_deref(),
            query.tier.as_deref(),
            query.status.as_deref(),
            query.include_global.unwrap_or(true),
            query.limit.unwrap_or(20).clamp(1, 200),
        )
    })
    .await?;
    let total = lessons.len();
    Ok(Json(ListLessonsResponseDto { lessons, total }))
}

async fn handle_record_lesson(
    State(state): State<Arc<AppState>>,
    Json(body): Json<RecordLessonHttpRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking_skill(move || record_lesson_sync(&state, body)).await?;
    Ok(Json(res))
}

async fn handle_list_candidates(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ListCandidatesQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let candidates = run_blocking_skill(move || {
        list_candidates_sync(
            &state,
            query.scope.as_deref(),
            query.status.as_deref().or(Some("pending")),
            query.limit,
        )
    })
    .await?;
    let total = candidates.len();
    Ok(Json(ListCandidatesResponseDto { candidates, total }))
}

async fn handle_review_candidate(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<ReviewCandidateHttpRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking_skill(move || review_candidate_sync(&state, &id, body)).await?;
    Ok(Json(res))
}

async fn handle_skill_budget(
    State(state): State<Arc<AppState>>,
    Query(query): Query<SkillBudgetQuery>,
) -> Result<impl IntoResponse, ApiError> {
    // Note: vault_core::compute_skill_budget already includes requested scope + 'global'
    let _ = query.include_global;
    let summary =
        run_blocking_skill(move || compute_budget_sync(&state, query.scope.as_deref())).await?;
    Ok(Json(summary))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trip() {
        for sample in [
            b"".as_slice(),
            b"a".as_slice(),
            b"ab".as_slice(),
            b"abc".as_slice(),
            b"hello world!\x00\xff\xfe".as_slice(),
        ] {
            let enc = encode_base64(sample);
            let dec = decode_base64(&enc).unwrap();
            assert_eq!(dec, sample);
        }
        let with_ws = "aGVs\nbG8g d29ybGQ=";
        assert_eq!(decode_base64(with_ws).unwrap(), b"hello world");
        assert!(decode_base64("abc").is_err());
    }
}
