use crate::service::{ApiError, AppState};
use crate::transfer_telemetry::CountingDownloadReader;
use crate::v2_preview3d::is_valid_blake3_hex;
use crate::v2_streaming::body_from_blocking_reader;
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{BufWriter, Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use vault_core::{
    is_valid_skill_slug, normalize_rel_path, parse_skill_conflict_error, redact_secrets,
    CreateSkillRatingInput, LessonCandidateStatus, LessonReviewAction, LessonStatus, LessonTier,
    RecordLessonInput, RecordLessonResult, ReviewLessonCandidateInput, ReviewLessonCandidateResult,
    SkillBudgetSummary, SkillDetail, SkillFileInput, SkillLessonCandidateRecord,
    SkillLessonRecord, SkillManifestResponse, SkillPushResult, SkillRatingRecord,
    SkillRevisionFileRecord, SkillSummary, SkillUpdatesSummary, UpsertSkillRevisionInput,
    VaultError, SKILL_FILE_BYTE_LIMIT,
};
use zip::ZipWriter;

const SKILL_JSON_BODY_LIMIT: usize = 64 * 1024 * 1024;
const SKILL_SYNC_BUNDLE_MAX_HASHES: usize = 1024;
const SKILL_SYNC_BUNDLE_MAX_UNCOMPRESSED_BYTES: u64 = 32 * 1024 * 1024;
const MAX_SKILL_ITERATE_FILE_BYTES: usize = 2 * 1024 * 1024;

pub fn skill_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v2/skills", get(handle_list_skills))
        .route("/api/v2/skills/manifest", get(handle_skills_manifest))
        .route("/api/v2/skills/updates", get(handle_list_skill_updates))
        .route("/api/v2/skills/sync/push", post(handle_push_skills))
        .route("/api/v2/skills/sync/bundle", post(handle_skill_sync_bundle))
        .route(
            "/api/v2/skills/:slug",
            get(handle_get_skill)
                .put(handle_upsert_skill)
                .delete(handle_delete_skill),
        )
        .route(
            "/api/v2/skills/:slug/ratings",
            get(handle_list_skill_ratings).post(handle_create_skill_rating),
        )
        .route("/api/v2/skills/:slug/iterate", post(handle_iterate_skill))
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillSyncBundleRequest {
    pub hashes: Vec<String>,
    #[serde(default)]
    pub accept_zstd_entries: bool,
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

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillUpdatesQuery {
    pub scope: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListSkillRatingsQuery {
    pub revision_no: Option<u64>,
    pub limit: Option<usize>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListSkillRatingsResponseDto {
    pub ratings: Vec<SkillRatingRecord>,
    pub total: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSkillRatingHttpRequest {
    #[serde(default)]
    pub revision_no: Option<u64>,
    pub score: u8,
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub rater_kind: Option<String>,
    #[serde(default)]
    pub rater_name: Option<String>,
    #[serde(default)]
    pub feedback: Option<String>,
    #[serde(default)]
    pub suggested_changes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSkillRatingResponseDto {
    pub ok: bool,
    pub rating: SkillRatingRecord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill: Option<SkillSummary>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IterateSkillPatchFile {
    pub rel_path: String,
    pub content: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IterateSkillRequest {
    pub changelog: String,
    #[serde(default)]
    pub expected_revision_no: Option<u64>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub skill_md_body: Option<String>,
    #[serde(default)]
    pub patch_files: Option<Vec<IterateSkillPatchFile>>,
    #[serde(default)]
    pub remove_paths: Option<Vec<String>>,
    #[serde(default)]
    pub source_node: Option<String>,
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
    let (skill, revisions, files, skill_md_blob, recent_ratings) = {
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
        let recent_ratings = db
            .list_skill_ratings(slug_clean, None, 20)
            .unwrap_or_default();
        (skill, revisions, files, skill_md_blob, recent_ratings)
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
        recent_ratings,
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

pub(crate) fn list_skill_updates_sync(
    state: &AppState,
    scope: Option<&str>,
    limit: usize,
) -> Result<SkillUpdatesSummary, ApiError> {
    let engine = state.lock_engine()?;
    engine
        .list_skill_updates(scope, limit.clamp(1, 100))
        .map_err(map_skill_error)
}

pub(crate) fn list_skill_ratings_sync(
    state: &AppState,
    slug: &str,
    revision_no: Option<u64>,
    limit: usize,
) -> Result<Vec<SkillRatingRecord>, ApiError> {
    let slug_clean = slug.trim();
    if !is_valid_skill_slug(slug_clean) {
        return Err(ApiError::bad_request(format!(
            "Invalid skill slug '{slug_clean}'"
        )));
    }
    let engine = state.lock_engine()?;
    engine
        .list_skill_ratings(slug_clean, revision_no, limit.clamp(1, 100))
        .map_err(map_skill_error)
}

pub(crate) fn create_skill_rating_sync(
    state: &AppState,
    slug: &str,
    req: CreateSkillRatingHttpRequest,
) -> Result<CreateSkillRatingResponseDto, ApiError> {
    let slug_clean = slug.trim().to_string();
    if !is_valid_skill_slug(&slug_clean) {
        return Err(ApiError::bad_request(format!(
            "Invalid skill slug '{slug_clean}'"
        )));
    }
    let engine = state.lock_engine()?;
    let rating = engine
        .create_skill_rating(CreateSkillRatingInput {
            slug: slug_clean.clone(),
            revision_no: req.revision_no,
            score: req.score,
            outcome: req.outcome,
            rater_kind: req.rater_kind,
            rater_name: req.rater_name,
            feedback: req.feedback,
            suggested_changes: req.suggested_changes,
        })
        .map_err(map_skill_error)?;
    let skill = engine
        .db()
        .get_skill_summary(&slug_clean, false)
        .ok()
        .flatten();
    Ok(CreateSkillRatingResponseDto {
        ok: true,
        rating,
        skill,
    })
}

fn apply_frontmatter_tags_override(markdown: &str, tags: &[String]) -> String {
    let clean_tags: Vec<String> = tags
        .iter()
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
        .map(|t| t.replace(['\r', '\n', '[', ']', '"'], ""))
        .filter(|t| !t.is_empty())
        .collect();
    let tags_line = format!("tags: [{}]", clean_tags.join(", "));
    let trimmed = markdown.strip_prefix('\u{feff}').unwrap_or(markdown);

    if let Some(after_open) = trimmed
        .strip_prefix("---\r\n")
        .or_else(|| trimmed.strip_prefix("---\n"))
    {
        let newline = if trimmed.starts_with("---\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let close_pos = after_open
            .find("\n---\n")
            .map(|i| (i, 5))
            .or_else(|| after_open.find("\n---\r\n").map(|i| (i, 6)))
            .or_else(|| {
                if after_open.ends_with("\n---") {
                    Some((after_open.len() - 4, 4))
                } else {
                    None
                }
            });
        if let Some((end_idx, delim_len)) = close_pos {
            let fm_text = &after_open[..end_idx];
            let body = &after_open[end_idx + delim_len..];
            let mut lines = Vec::new();
            let mut replaced = false;
            let mut skipping_tag_items = false;
            for line in fm_text.lines() {
                if skipping_tag_items {
                    if line.trim_start().starts_with("- ") {
                        continue;
                    }
                    skipping_tag_items = false;
                }
                if let Some((k, v)) = line.split_once(':') {
                    if k.trim() == "tags" {
                        lines.push(tags_line.clone());
                        replaced = true;
                        if v.trim().is_empty() {
                            skipping_tag_items = true;
                        }
                        continue;
                    }
                }
                lines.push(line.to_string());
            }
            if !replaced {
                lines.push(tags_line);
            }
            return format!("---{newline}{}{newline}---{newline}{body}", lines.join(newline));
        }
    }

    format!("---\n{tags_line}\n---\n\n{trimmed}")
}

pub(crate) fn iterate_skill_sync(
    state: &AppState,
    slug: &str,
    req: IterateSkillRequest,
) -> Result<SkillDetail, ApiError> {
    let slug_clean = slug.trim().to_string();
    if !is_valid_skill_slug(&slug_clean) {
        return Err(ApiError::bad_request(format!(
            "Invalid skill slug '{slug_clean}'"
        )));
    }
    let changelog = redact_secrets(req.changelog.trim());
    if changelog.trim().is_empty() {
        return Err(ApiError::bad_request("changelog 不能为空"));
    }
    if let Some(ref raw_md) = req.skill_md_body {
        if raw_md.trim().is_empty() {
            return Err(ApiError::bad_request("skillMdBody 不能为空"));
        }
    }

    let has_md = req.skill_md_body.is_some();
    let patch_files = req.patch_files.unwrap_or_default();
    let remove_paths = req.remove_paths.unwrap_or_default();
    let has_meta = req.name.is_some()
        || req.description.is_some()
        || req.scope.is_some()
        || req.tags.is_some();
    if !has_md && patch_files.is_empty() && remove_paths.is_empty() && !has_meta {
        return Err(ApiError::bad_request(
            "迭代请求至少需要提供 skillMdBody、patchFiles、removePaths 或元数据变更之一",
        ));
    }

    // Load active existing skill + companion files + current SKILL.md.
    let existing = get_skill_detail_sync(state, &slug_clean, None, false)?;
    let current_rev = existing.skill.current_revision_no;
    if let Some(exp) = req.expected_revision_no {
        if exp != current_rev {
            let mut extra = serde_json::Map::new();
            extra.insert("slug".to_string(), serde_json::json!(slug_clean));
            extra.insert("currentRevisionNo".to_string(), serde_json::json!(current_rev));
            extra.insert(
                "currentContentHash".to_string(),
                serde_json::json!(existing.skill.content_hash),
            );
            return Err(ApiError {
                status: StatusCode::CONFLICT,
                message: format!(
                    "技能 '{slug_clean}' 存在并发修订冲突（期望 r{exp}，当前为 r{current_rev}）"
                ),
                error_code: Some("SKILL_CONFLICT"),
                extra: Some(extra),
            });
        }
    }

    let mut merged: BTreeMap<String, SkillFileInput> = BTreeMap::new();
    for f in &existing.files {
        merged.insert(
            f.rel_path.clone(),
            SkillFileInput {
                rel_path: f.rel_path.clone(),
                blake3_hash: Some(f.blake3_hash.clone()),
                raw_size: Some(f.raw_size),
                content_text: None,
                content_bytes: None,
                mime_type: Some(f.mime_type.clone()),
                is_text: Some(f.is_text),
                is_executable: f.is_executable,
            },
        );
    }

    for raw_rm in remove_paths {
        let rel = normalize_skill_query_rel_path(&raw_rm)?;
        if rel.eq_ignore_ascii_case("SKILL.md") {
            return Err(ApiError::bad_request("禁止通过 removePaths 删除 SKILL.md"));
        }
        merged.remove(&rel);
    }

    let _io_read = state.acquire_storage_read()?;
    let cas = state.cas_snapshot()?;
    let mut staged_blobs = Vec::new();

    let mut patch_skill_md_override: Option<String> = None;
    for pf in patch_files {
        let rel = normalize_skill_query_rel_path(&pf.rel_path)?;
        let redacted = redact_secrets(&pf.content);
        if rel.eq_ignore_ascii_case("SKILL.md") {
            if redacted.trim().is_empty() {
                return Err(ApiError::bad_request("SKILL.md 内容不能为空"));
            }
            if redacted.len() as u64 > SKILL_FILE_BYTE_LIMIT {
                return Err(ApiError::bad_request(format!(
                    "SKILL.md 脱敏后体积 {} 字节超过上限 {SKILL_FILE_BYTE_LIMIT} 字节",
                    redacted.len()
                )));
            }
            patch_skill_md_override = Some(redacted);
            continue;
        }
        if redacted.len() > MAX_SKILL_ITERATE_FILE_BYTES {
            return Err(ApiError::bad_request(format!(
                "文件 '{rel}' 体积 {} 字节超过迭代单文件上限 ({MAX_SKILL_ITERATE_FILE_BYTES} 字节)",
                redacted.len()
            )));
        }
        let info = cas
            .put_bytes(redacted.as_bytes(), Some(&rel))
            .map_err(map_skill_error)?;
        let existing_exec = merged
            .get(&rel)
            .map(|e| e.is_executable)
            .unwrap_or(false);
        merged.insert(
            rel.clone(),
            SkillFileInput {
                rel_path: rel,
                blake3_hash: Some(info.blake3_hash.clone()),
                raw_size: Some(info.raw_size),
                content_text: None,
                content_bytes: None,
                mime_type: None,
                is_text: Some(true),
                is_executable: existing_exec,
            },
        );
        staged_blobs.push(info);
    }

    let effective_skill_md: Option<String> = if let Some(body) = req.skill_md_body {
        Some(redact_secrets(&body))
    } else if let Some(patched) = patch_skill_md_override {
        Some(patched)
    } else if req.tags.is_some() {
        Some(redact_secrets(&existing.skill_md))
    } else {
        None
    };

    let parsed_effective_md = effective_skill_md
        .as_deref()
        .or(Some(existing.skill_md.as_str()))
        .map(vault_core::parse_skill_frontmatter);

    if let Some(mut md_text) = effective_skill_md {
        if let Some(ref tags) = req.tags {
            md_text = apply_frontmatter_tags_override(&md_text, tags);
        }
        if md_text.trim().is_empty() {
            return Err(ApiError::bad_request("SKILL.md 内容不能为空"));
        }
        if md_text.len() as u64 > SKILL_FILE_BYTE_LIMIT {
            return Err(ApiError::bad_request(format!(
                "SKILL.md 脱敏后体积 {} 字节超过上限 {SKILL_FILE_BYTE_LIMIT} 字节",
                md_text.len()
            )));
        }
        let info = cas
            .put_bytes(md_text.as_bytes(), Some("SKILL.md"))
            .map_err(map_skill_error)?;
        merged.retain(|k, _| !k.eq_ignore_ascii_case("SKILL.md"));
        merged.insert(
            "SKILL.md".to_string(),
            SkillFileInput {
                rel_path: "SKILL.md".to_string(),
                blake3_hash: Some(info.blake3_hash.clone()),
                raw_size: Some(info.raw_size),
                content_text: None,
                content_bytes: None,
                mime_type: Some("text/markdown; charset=utf-8".to_string()),
                is_text: Some(true),
                is_executable: false,
            },
        );
        staged_blobs.push(info);
    }

    if !staged_blobs.is_empty() {
        state.pin_upload_hashes(staged_blobs.iter().map(|b| b.blake3_hash.as_str()));
    }

    let name_opt = req
        .name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| parsed_effective_md.as_ref().and_then(|p| p.name.clone()))
        .or_else(|| {
            let cur = existing.skill.name.trim();
            if cur.is_empty() {
                None
            } else {
                Some(cur.to_string())
            }
        });
    let desc_opt = req
        .description
        .map(|s| redact_secrets(s.trim()))
        .filter(|s| !s.is_empty())
        .or_else(|| {
            parsed_effective_md
                .as_ref()
                .and_then(|p| p.description.as_deref())
                .map(redact_secrets)
                .filter(|s| !s.trim().is_empty())
        })
        .or_else(|| {
            let cur = existing.skill.description.trim();
            if cur.is_empty() {
                None
            } else {
                Some(cur.to_string())
            }
        });
    let scope_opt = req
        .scope
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| Some(existing.skill.scope.clone()));
    let source_node = req
        .source_node
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "api".to_string());

    {
        let engine = state.lock_engine()?;
        let db = engine.db();
        for info in &staged_blobs {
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
                slug: slug_clean.clone(),
                scope: scope_opt,
                name: name_opt,
                description: desc_opt,
                changelog: Some(changelog),
                expected_revision_no: Some(current_rev),
                expected_content_hash: None,
                force: false,
                source_node: Some(source_node),
                files: merged.into_values().collect(),
            })
            .map_err(map_skill_error)?;
    }

    drop(_io_read);
    get_skill_detail_sync(state, &slug_clean, None, false)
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

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

struct GuardedFileReader {
    file: File,
    // Declared after `file` so the OS handle closes before TempFileGuard removes the file (Windows).
    _guard: TempFileGuard,
}

impl Read for GuardedFileReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.file.read(buf)
    }
}

async fn handle_skill_sync_bundle(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<SkillSyncBundleRequest>,
) -> Result<Response, ApiError> {
    if body.hashes.is_empty() {
        return Err(ApiError::bad_request("hashes must not be empty"));
    }
    if body.hashes.len() > SKILL_SYNC_BUNDLE_MAX_HASHES {
        return Err(ApiError::bad_request(format!(
            "Too many hashes requested ({}); max {}",
            body.hashes.len(),
            SKILL_SYNC_BUNDLE_MAX_HASHES
        )));
    }
    let allow_zstd_entry =
        crate::http_server::request_accepts_zstd_bundle(&headers, body.accept_zstd_entries);

    let mut seen = HashSet::with_capacity(body.hashes.len());
    let mut requested = Vec::with_capacity(body.hashes.len());
    for raw in body.hashes {
        let norm = raw.trim().to_ascii_lowercase();
        if !is_valid_blake3_hex(&norm) {
            return Err(ApiError::bad_request(format!(
                "Invalid blake3 hash in bundle request: '{raw}'"
            )));
        }
        if seen.insert(norm.clone()) {
            requested.push(norm);
        }
    }

    let st_build = Arc::clone(&state);
    let (file, tmp_guard, zip_len, included_count, omitted_count) =
        run_blocking_skill(move || {
            let io_read = st_build.acquire_storage_read()?;
            let cas = st_build.cas_snapshot()?;
            let staging_dir = cas.staging_dir();
            let allowed_hashes: HashSet<String> = {
                let engine = st_build.lock_engine()?;
                engine
                    .db()
                    .list_all_skill_protected_blob_hashes()
                    .map_err(map_skill_error)?
                    .into_iter()
                    .map(|h| h.to_ascii_lowercase())
                    .collect()
            };

            fs::create_dir_all(&staging_dir)
                .map_err(|e| ApiError::internal(format!("Create staging dir failed: {e}")))?;
            let tmp_path = staging_dir
                .join(format!(".tmp-skill-bundle-{}.zip", uuid::Uuid::new_v4()));
            let tmp_guard = TempFileGuard(tmp_path.clone());

            let out_file = File::create(&tmp_path)
                .map_err(|e| ApiError::internal(format!("Create skill bundle temp zip failed: {e}")))?;
            let mut zip = ZipWriter::new(BufWriter::with_capacity(128 * 1024, out_file));

            let mut total_uncompressed: u64 = 0;
            let mut included_count: usize = 0;
            let mut omitted_count: usize = 0;

            for hash in requested {
                // Security: ONLY serve blobs referenced by skill_revision_files.
                if !allowed_hashes.contains(&hash) {
                    omitted_count += 1;
                    continue;
                }
                let handle = match st_build.open_blob_handle(&hash) {
                    Ok(h) => h,
                    Err(e) if e.status == StatusCode::NOT_FOUND => {
                        omitted_count += 1;
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                if total_uncompressed.saturating_add(handle.raw_size)
                    > SKILL_SYNC_BUNDLE_MAX_UNCOMPRESSED_BYTES
                {
                    omitted_count += 1;
                    continue;
                }
                crate::http_server::write_blob_handle_to_zip(
                    &mut zip,
                    &cas,
                    &hash,
                    &handle,
                    allow_zstd_entry,
                )?;
                total_uncompressed = total_uncompressed.saturating_add(handle.raw_size);
                included_count += 1;
            }

            let mut buf_writer = zip
                .finish()
                .map_err(|e| ApiError::internal(format!("Skill bundle ZIP finish failed: {e}")))?;
            buf_writer
                .flush()
                .map_err(|e| ApiError::internal(format!("Skill bundle ZIP flush failed: {e}")))?;
            drop(buf_writer);
            drop(io_read);

            let read_file = File::open(&tmp_path)
                .map_err(|e| ApiError::internal(format!("Open skill bundle temp zip failed: {e}")))?;
            let zip_len = read_file
                .metadata()
                .map_err(|e| ApiError::internal(format!("Stat skill bundle temp zip failed: {e}")))?
                .len();
            Ok((read_file, tmp_guard, zip_len, included_count, omitted_count))
        })
        .await?;

    let reader = CountingDownloadReader::new(
        GuardedFileReader {
            file,
            _guard: tmp_guard,
        },
        Arc::clone(&state.transfers),
    );
    let body = body_from_blocking_reader(reader);

    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/zip")
        .header(header::CACHE_CONTROL, "no-store");
    if let Ok(val) = HeaderValue::from_str(&zip_len.to_string()) {
        builder = builder.header(header::CONTENT_LENGTH, val);
    }
    if let Ok(val) = HeaderValue::from_str(&included_count.to_string()) {
        builder = builder.header("x-skill-bundle-count", val);
    }
    if let Ok(val) = HeaderValue::from_str(&omitted_count.to_string()) {
        builder = builder.header("x-skill-bundle-omitted", val);
    }
    builder
        .body(body)
        .map_err(|e| ApiError::internal(format!("Failed to build skill bundle response: {e}")))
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

async fn handle_list_skill_updates(
    State(state): State<Arc<AppState>>,
    Query(query): Query<SkillUpdatesQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let limit = query.limit.unwrap_or(20).clamp(1, 100);
    let summary = run_blocking_skill(move || {
        list_skill_updates_sync(&state, query.scope.as_deref(), limit)
    })
    .await?;
    Ok(Json(summary))
}

async fn handle_list_skill_ratings(
    State(state): State<Arc<AppState>>,
    Path(slug): Path<String>,
    Query(query): Query<ListSkillRatingsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let limit = query.limit.unwrap_or(30).clamp(1, 100);
    let ratings = run_blocking_skill(move || {
        list_skill_ratings_sync(&state, &slug, query.revision_no, limit)
    })
    .await?;
    let total = ratings.len();
    Ok(Json(ListSkillRatingsResponseDto { ratings, total }))
}

async fn handle_create_skill_rating(
    State(state): State<Arc<AppState>>,
    Path(slug): Path<String>,
    Json(body): Json<CreateSkillRatingHttpRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking_skill(move || create_skill_rating_sync(&state, &slug, body)).await?;
    Ok(Json(res))
}

async fn handle_iterate_skill(
    State(state): State<Arc<AppState>>,
    Path(slug): Path<String>,
    Json(body): Json<IterateSkillRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let detail = run_blocking_skill(move || iterate_skill_sync(&state, &slug, body)).await?;
    Ok(Json(detail))
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::CompressionMethod;
    use axum::body::to_bytes;
    use axum::http::Request;
    use std::collections::HashMap;
    use tempfile::TempDir;
    use tower::ServiceExt;
    use zip::ZipArchive;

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

    #[tokio::test]
    async fn skill_sync_bundle_serves_only_skill_blobs_compresses_and_validates() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let workspace = tmp.path().join("workspace");
        fs::create_dir_all(&workspace).unwrap();

        let state = Arc::new(
            AppState::initialize_with_full_auth_options(
                Some(&vault_root),
                Some(&workspace),
                None,
                "server",
                false,
                false,
                None,
            )
            .unwrap(),
        );
        let app = crate::http_server::build_router(Arc::clone(&state), None);

        let md_text = format!(
            "---\nname: Bundle Test\ndescription: compression test\n---\n{}",
            "Reusable workflow instructions for anime rigging.\n".repeat(40)
        );
        let bin_bytes: Vec<u8> = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4];

        let push_body = serde_json::json!({
            "sourceNode": "pc-a",
            "skills": [{
                "slug": "bundle-test-skill",
                "scope": "global",
                "files": [
                    { "relPath": "SKILL.md", "contentText": md_text, "isText": true },
                    { "relPath": "assets/icon.png", "contentBase64": encode_base64(&bin_bytes), "isText": false }
                ]
            }]
        });
        let push_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/skills/sync/push")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(push_body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(push_resp.status(), StatusCode::OK);

        // Insert a non-skill blob directly into CAS + DB blobs table
        let secret_model_bytes = b"NON_SKILL_MODEL_DATA_SHOULD_NEVER_LEAK";
        let secret_hash = vault_core::CasStore::hash_bytes(secret_model_bytes);
        state
            .put_verified_blob(&secret_hash, secret_model_bytes)
            .unwrap();

        let md_hash = vault_core::CasStore::hash_bytes(md_text.as_bytes());
        let bin_hash = vault_core::CasStore::hash_bytes(&bin_bytes);

        // Reject empty list
        let resp_empty = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/skills/sync/bundle")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"hashes":[]}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_empty.status(), StatusCode::BAD_REQUEST);

        // Reject invalid hash
        let resp_bad = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/skills/sync/bundle")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"hashes":["not-a-hash"]}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_bad.status(), StatusCode::BAD_REQUEST);

        // Reject oversized hash list (>1024)
        let too_many: Vec<String> = (0..1025).map(|i| format!("{i:064x}")).collect();
        let resp_over = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/skills/sync/bundle")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(serde_json::json!({ "hashes": too_many }).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_over.status(), StatusCode::BAD_REQUEST);

        // Valid mixed request (legacy mode): skill blobs returned, non-skill blob refused/omitted, text compressed
        let req_body = serde_json::json!({
            "hashes": [md_hash.to_ascii_uppercase(), bin_hash, secret_hash, md_hash]
        });
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/skills/sync/bundle")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(req_body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(resp.headers().get("x-skill-bundle-count").unwrap(), "2");
        assert_eq!(resp.headers().get("x-skill-bundle-omitted").unwrap(), "1");
        let zip_bytes = to_bytes(resp.into_body(), 10 * 1024 * 1024).await.unwrap();
        assert!(
            zip_bytes.len() < md_text.len(),
            "expected Deflated ZIP ({}) to compress repetitive SKILL.md ({})",
            zip_bytes.len(),
            md_text.len()
        );

        let mut archive = ZipArchive::new(std::io::Cursor::new(&zip_bytes)).unwrap();
        assert_eq!(archive.len(), 2);
        let mut extracted: HashMap<String, Vec<u8>> = HashMap::new();
        for i in 0..archive.len() {
            let mut f = archive.by_index(i).unwrap();
            assert_eq!(f.compression(), CompressionMethod::Deflated);
            let mut buf = Vec::new();
            f.read_to_end(&mut buf).unwrap();
            extracted.insert(f.name().to_string(), buf);
        }
        assert_eq!(extracted.get(&md_hash).unwrap().as_slice(), md_text.as_bytes());
        assert_eq!(extracted.get(&bin_hash).unwrap().as_slice(), bin_bytes.as_slice());
        assert!(!extracted.contains_key(&secret_hash));

        // Opt-in zero-recompress mode: returns `{md_hash}.zst` Stored and omits secret_hash
        let resp_z = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/skills/sync/bundle")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(crate::http_server::ACCEPT_ZSTD_BUNDLE_HEADER, "1")
                    .body(Body::from(
                        serde_json::json!({ "hashes": [md_hash, bin_hash, secret_hash] }).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_z.status(), StatusCode::OK);
        assert_eq!(resp_z.headers().get("x-skill-bundle-count").unwrap(), "2");
        assert_eq!(resp_z.headers().get("x-skill-bundle-omitted").unwrap(), "1");
        let zip_z_bytes = to_bytes(resp_z.into_body(), 10 * 1024 * 1024).await.unwrap();
        let mut arch_z = ZipArchive::new(std::io::Cursor::new(&zip_z_bytes)).unwrap();
        let mut raw_zst = Vec::new();
        {
            let mut fm = arch_z.by_name(&format!("{md_hash}.zst")).unwrap();
            assert_eq!(fm.compression(), CompressionMethod::Stored);
            fm.read_to_end(&mut raw_zst).unwrap();
        }
        let (disk_zst, disk_comp) = state.read_raw_blob_on_disk(&md_hash).unwrap().unwrap();
        assert_eq!(disk_comp, vault_core::CompressionKind::Zstd);
        assert_eq!(raw_zst, disk_zst);
        assert!(arch_z.by_name(&bin_hash).is_ok());
        assert!(arch_z.by_name(&secret_hash).is_err());
    }

    #[tokio::test]
    async fn skill_ratings_updates_and_safe_iteration_end_to_end() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let workspace = tmp.path().join("workspace");
        fs::create_dir_all(&workspace).unwrap();

        let state = Arc::new(
            AppState::initialize_with_options(Some(&vault_root), Some(&workspace), None, "docker")
                .unwrap(),
        );
        let app = crate::http_server::build_router(Arc::clone(&state), None);

        // Seed v1 with SKILL.md + companion script + reference file
        let push_body = serde_json::json!({
            "sourceNode": "pc-a",
            "skills": [{
                "slug": "rig-qa",
                "scope": "global",
                "files": [
                    {
                        "relPath": "SKILL.md",
                        "contentText": "---\nname: Rig QA\ndescription: Rig check guide\ntags: [rig]\n---\nInitial instructions.",
                        "isText": true
                    },
                    {
                        "relPath": "scripts/check.py",
                        "contentText": "print('keep me')",
                        "isText": true,
                        "isExecutable": true
                    },
                    {
                        "relPath": "references/old.md",
                        "contentText": "old ref",
                        "isText": true
                    }
                ]
            }]
        });
        let push_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/skills/sync/push")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(push_body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(push_resp.status(), StatusCode::OK);

        // Rate r1 poorly -> needsIteration becomes true
        let rate_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/skills/rig-qa/ratings")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "score": 2,
                            "outcome": "outdated",
                            "raterKind": "ai",
                            "raterName": "codex",
                            "feedback": "Old API token=sk-secret1234567890abcdef",
                            "suggestedChanges": "Update steps"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(rate_resp.status(), StatusCode::OK);
        let rate_json: serde_json::Value =
            serde_json::from_slice(&to_bytes(rate_resp.into_body(), 1024 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(rate_json["ok"], true);
        assert_eq!(rate_json["skill"]["needsIteration"], true);
        assert!(!rate_json["rating"]["feedback"]
            .as_str()
            .unwrap()
            .contains("sk-secret1234567890abcdef"));

        // GET ratings list
        let list_ratings_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v2/skills/rig-qa/ratings?limit=10")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(list_ratings_resp.status(), StatusCode::OK);
        let ratings_json: serde_json::Value = serde_json::from_slice(
            &to_bytes(list_ratings_resp.into_body(), 1024 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(ratings_json["total"], 1);

        // GET updates feed lists lowScoreSkills
        let upd_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v2/skills/updates?limit=10")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(upd_resp.status(), StatusCode::OK);
        let upd_json: serde_json::Value =
            serde_json::from_slice(&to_bytes(upd_resp.into_body(), 1024 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(upd_json["needsIterationCount"], 1);
        assert_eq!(upd_json["lowScoreSkills"][0]["slug"], "rig-qa");

        // Reject removing SKILL.md
        let rm_md_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/skills/rig-qa/iterate")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "changelog": "bad rm",
                            "removePaths": ["SKILL.md"]
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(rm_md_resp.status(), StatusCode::BAD_REQUEST);

        // Reject >24 KB SKILL.md
        let huge_md = format!("---\nname: Rig QA\n---\n{}", "a".repeat(25_000));
        let huge_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/skills/rig-qa/iterate")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "changelog": "too big",
                            "skillMdBody": huge_md
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(huge_resp.status(), StatusCode::BAD_REQUEST);

        // Reject stale expectedRevisionNo with 409
        let conflict_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/skills/rig-qa/iterate")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "changelog": "stale",
                            "expectedRevisionNo": 99,
                            "skillMdBody": "---\nname: Rig QA\n---\nNew"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(conflict_resp.status(), StatusCode::CONFLICT);

        // Valid iterate: updates SKILL.md + patches companion + removes old.md + redacts secrets + preserves scripts/check.py
        let iter_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/skills/rig-qa/iterate")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "changelog": "Refresh steps and drop old ref",
                            "expectedRevisionNo": 1,
                            "skillMdBody": "---\nname: Rig QA\ndescription: Updated guide\ntags: [rig]\n---\nUpdated with api_key=sk-1234567890abcdef1234",
                            "patchFiles": [{ "relPath": "references/new.md", "content": "new ref password=supersecretvalue" }],
                            "removePaths": ["references/old.md"],
                            "sourceNode": "codex"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(iter_resp.status(), StatusCode::OK);
        let detail: SkillDetail =
            serde_json::from_slice(&to_bytes(iter_resp.into_body(), 1024 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(detail.skill.current_revision_no, 2);
        assert!(!detail.skill.needs_iteration);
        assert!(!detail.skill_md.contains("sk-1234567890abcdef1234"));
        assert!(detail.skill_md.contains("[REDACTED]"));
        assert_eq!(detail.recent_ratings.len(), 1);
        assert!(detail.files.iter().any(|f| f.rel_path == "scripts/check.py" && f.is_executable));
        assert!(detail.files.iter().any(|f| f.rel_path == "references/new.md"));
        assert!(!detail.files.iter().any(|f| f.rel_path == "references/old.md"));

        let (_, new_ref_bytes, _, _) =
            read_skill_file_sync(&state, "rig-qa", "references/new.md", None).unwrap();
        let new_ref_text = String::from_utf8(new_ref_bytes).unwrap();
        assert!(!new_ref_text.contains("supersecretvalue"));
        assert!(new_ref_text.contains("[REDACTED]"));

        // Reject future nonexistent revisionNo in rating
        let future_rate = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/skills/rig-qa/ratings")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({ "revisionNo": 99, "score": 1 }).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(future_rate.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn iterate_preserves_non_global_scope_and_persists_metadata_only_updates() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let workspace = tmp.path().join("workspace");
        fs::create_dir_all(&workspace).unwrap();
        let state = Arc::new(
            AppState::initialize_with_options(Some(&vault_root), Some(&workspace), None, "docker")
                .unwrap(),
        );

        push_single_skill_sync(
            &state,
            HttpSkillPushItem {
                slug: "ws-scoped-skill".into(),
                scope: Some("blender-workspace".into()),
                name: Some("Original Name".into()),
                description: Some("Original Description".into()),
                changelog: Some("init".into()),
                expected_revision_no: None,
                expected_content_hash: None,
                force: Some(false),
                source_node: Some("pc-a".into()),
                files: vec![HttpSkillFileInput {
                    rel_path: "SKILL.md".into(),
                    blake3_hash: None,
                    raw_size: None,
                    content_text: Some("Body without frontmatter.".into()),
                    content_base64: None,
                    mime_type: Some("text/markdown; charset=utf-8".into()),
                    is_text: Some(true),
                    is_executable: false,
                }],
            },
            None,
            false,
        )
        .unwrap();

        // 1. Reject blank skillMdBody
        let blank_err = iterate_skill_sync(
            &state,
            "ws-scoped-skill",
            IterateSkillRequest {
                changelog: "blank".into(),
                skill_md_body: Some("   ".into()),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert_eq!(blank_err.status, StatusCode::BAD_REQUEST);

        // 2. Patch companion file without scope/name/description -> must preserve all three!
        let d2 = iterate_skill_sync(
            &state,
            "ws-scoped-skill",
            IterateSkillRequest {
                changelog: "Fix note with token=sk-secret9876543210abcdef".into(),
                patch_files: Some(vec![IterateSkillPatchFile {
                    rel_path: "references/notes.md".into(),
                    content: "helpful note".into(),
                }]),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(d2.skill.current_revision_no, 2);
        assert_eq!(d2.skill.scope, "blender-workspace");
        assert_eq!(d2.skill.name, "Original Name");
        assert_eq!(d2.skill.description, "Original Description");
        assert!(!d2.revisions[0].changelog.contains("sk-secret9876543210abcdef"));
        assert!(d2.revisions[0].changelog.contains("[REDACTED]"));

        // 3. Metadata-only name/description update must NOT be dropped as Unchanged!
        let d3 = iterate_skill_sync(
            &state,
            "ws-scoped-skill",
            IterateSkillRequest {
                changelog: "Update display metadata".into(),
                name: Some("Renamed Skill".into()),
                description: Some("Updated desc api_key=sk-abcdef0123456789".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(d3.skill.current_revision_no, 3);
        assert_eq!(d3.skill.scope, "blender-workspace");
        assert_eq!(d3.skill.name, "Renamed Skill");
        assert!(!d3.skill.description.contains("sk-abcdef0123456789"));
        assert!(d3.skill.description.contains("[REDACTED]"));
    }
}
