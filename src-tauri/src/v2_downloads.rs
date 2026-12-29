use crate::service::ApiError;
use chrono::{DateTime, Duration, Utc};
use scanner_pmx::pmx::{diff_pmx_with_texture_hashes, normalize_pmx_rel_path, parse_pmx_bytes};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use tempfile::TempDir;
use uuid::Uuid;
use vault_core::{
    collect_directory_files, normalize_rel_path, CasStore, CommitSyncState, CreateVersionInput,
    FileRole, SourceType, VaultEngine, Version, VersionFile, SAFETY_BACKUP_BRANCH,
};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const WINDOWS_RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

// -----------------------------------------------------------------------------
// M2 Download Plan / Execute / Restore Plan DTOs
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadPlanItemRequest {
    pub asset_id: String,
    pub commit_id: String,
    #[serde(default)]
    pub file_ids: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadPlanRequest {
    pub items: Vec<DownloadPlanItemRequest>,
    #[serde(default = "default_scope")]
    pub scope: String, // "single" | "with_dependencies" | "full_project" | "compare_ab" | "release_package"
    pub compare_with_commit_id: Option<String>,
    #[serde(default = "default_format")]
    pub format: String, // "raw" | "zip"
    #[serde(default = "default_true")]
    pub include_manifest: bool,
}

fn default_scope() -> String {
    "full_project".to_string()
}

fn default_format() -> String {
    "zip".to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadPlanEntry {
    pub rel_path: String,
    pub archive_path: String,
    pub source_rel_path: String,
    pub asset_id: String,
    pub commit_id: String,
    pub file_id: String,
    pub role: FileRole,
    pub blake3_hash: String,
    pub raw_size: u64,
    pub available_in_vault: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadPlanResponse {
    pub plan_id: String,
    pub expires_at: String,
    pub scope: String,
    pub format: String,
    pub include_manifest: bool,
    pub suggested_file_name: String,
    pub total_files: u64,
    pub total_bytes: u64,
    pub missing_dependencies: Vec<String>,
    pub collisions: Vec<String>,
    pub warnings: Vec<String>,
    pub can_execute: bool,
    pub entries: Vec<DownloadPlanEntry>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecuteDownloadRequest {
    pub plan_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecuteDownloadResponse {
    pub download_id: String,
    pub plan_id: String,
    pub status: String,
    pub file_name: String,
    pub format: String,
    pub total_files: u64,
    pub total_bytes: u64,
    pub blake3_hash: String,
    pub download_url: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestorePlanRequest {
    pub asset_id: Option<String>,
    pub commit_id: String,
    pub target_dir: Option<String>,
    #[serde(default)]
    pub mode: Option<String>, // "new_dir" | "in_place"
    #[serde(default)]
    pub in_place: Option<bool>,
    #[serde(default = "default_true")]
    pub create_safety_backup: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestorePlanEntry {
    pub rel_path: String,
    pub action: String, // "create" | "overwrite" | "unchanged"
    pub raw_size: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestorePlanResponse {
    pub plan_id: String,
    pub asset_id: String,
    pub commit_id: String,
    pub version_label: String,
    pub target_dir: String,
    pub mode: String,
    pub is_new_dir: bool,
    pub is_in_place: bool,
    pub requires_safety_backup: bool,
    pub create_safety_backup: bool,
    pub files_to_write: u64,
    pub files_to_overwrite: u64,
    pub untracked_preserved: u64,
    pub to_write: Vec<String>,
    pub to_overwrite: Vec<String>,
    pub unchanged: Vec<String>,
    pub untracked_preserved_paths: Vec<String>,
    pub missing_blobs: Vec<String>,
    pub total_files: u64,
    pub total_bytes: u64,
    pub warnings: Vec<String>,
    pub can_execute: bool,
    pub entries: Vec<RestorePlanEntry>,
    pub expires_at: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecuteRestoreV2Request {
    pub plan_id: Option<String>,
    pub asset_id: Option<String>,
    pub commit_id: Option<String>,
    pub target_dir: Option<String>,
    pub mode: Option<String>,
    pub in_place: Option<bool>,
    pub create_safety_backup: Option<bool>,
    pub backup_message: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecuteRestoreV2Response {
    pub commit_id: String,
    pub version_label: String,
    pub target_dir: String,
    pub mode: String,
    pub safety_backup_version_id: Option<String>,
    pub safety_backup_label: Option<String>,
    pub restored_files: u64,
    pub restored_bytes: u64,
    pub verified_blake3: bool,
}

// -----------------------------------------------------------------------------
// Internal Frozen Plan & Artifact Registry
// -----------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct FrozenDownloadPlan {
    pub response: DownloadPlanResponse,
    pub expires_at_dt: DateTime<Utc>,
    pub compare_report_json: Option<String>,
    pub readme_text: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ReadyDownloadArtifact {
    pub download_id: String,
    pub file_path: PathBuf,
    pub file_name: String,
    pub content_type: &'static str,
    pub total_bytes: u64,
    pub blake3_hash: String,
    pub expires_at_dt: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct FrozenRestorePlan {
    pub response: RestorePlanResponse,
    pub expires_at_dt: DateTime<Utc>,
}

#[derive(Default)]
pub struct DownloadAndRestoreRegistry {
    pub download_plans: Mutex<HashMap<String, FrozenDownloadPlan>>,
    pub artifacts: Mutex<HashMap<String, ReadyDownloadArtifact>>,
    pub restore_plans: Mutex<HashMap<String, FrozenRestorePlan>>,
}

impl DownloadAndRestoreRegistry {
    pub fn store_download_plan(&self, plan: FrozenDownloadPlan) {
        if let Ok(mut guard) = self.download_plans.lock() {
            let now = Utc::now();
            guard.retain(|_, p| p.expires_at_dt > now);
            guard.insert(plan.response.plan_id.clone(), plan);
        }
    }

    pub fn get_download_plan(&self, plan_id: &str) -> Result<FrozenDownloadPlan, ApiError> {
        let guard = self
            .download_plans
            .lock()
            .map_err(|_| ApiError::internal("Download plan mutex poisoned"))?;
        let plan = guard
            .get(plan_id)
            .ok_or_else(|| ApiError::not_found(format!("Download plan not found: {plan_id}")))?;
        if plan.expires_at_dt <= Utc::now() {
            return Err(ApiError::bad_request(
                "Download plan has expired; please re-run /api/v2/downloads/plan",
            ));
        }
        Ok(plan.clone())
    }

    pub fn store_artifact(&self, artifact: ReadyDownloadArtifact) {
        let mut expired_paths: Vec<PathBuf> = Vec::new();
        if let Ok(mut guard) = self.artifacts.lock() {
            let now = Utc::now();
            guard.retain(|_, existing| {
                if existing.expires_at_dt <= now {
                    expired_paths.push(existing.file_path.clone());
                    false
                } else {
                    true
                }
            });
            guard.insert(artifact.download_id.clone(), artifact);
        }
        for path in expired_paths {
            let _ = fs::remove_file(path);
        }
    }

    pub fn get_artifact(&self, download_id: &str) -> Result<ReadyDownloadArtifact, ApiError> {
        let guard = self
            .artifacts
            .lock()
            .map_err(|_| ApiError::internal("Download artifact mutex poisoned"))?;
        let art = guard
            .get(download_id)
            .ok_or_else(|| ApiError::not_found(format!("Download artifact not found: {download_id}")))?;
        if !art.file_path.is_file() {
            return Err(ApiError::not_found("Download artifact file no longer exists"));
        }
        Ok(art.clone())
    }

    pub fn store_restore_plan(&self, plan: FrozenRestorePlan) {
        if let Ok(mut guard) = self.restore_plans.lock() {
            let now = Utc::now();
            guard.retain(|_, p| p.expires_at_dt > now);
            guard.insert(plan.response.plan_id.clone(), plan);
        }
    }

    pub fn get_restore_plan(&self, plan_id: &str) -> Result<FrozenRestorePlan, ApiError> {
        let guard = self
            .restore_plans
            .lock()
            .map_err(|_| ApiError::internal("Restore plan mutex poisoned"))?;
        let plan = guard
            .get(plan_id)
            .ok_or_else(|| ApiError::not_found(format!("Restore plan not found: {plan_id}")))?;
        if plan.expires_at_dt <= Utc::now() {
            return Err(ApiError::bad_request(
                "Restore plan has expired; please re-run /api/v2/restores/plan",
            ));
        }
        Ok(plan.clone())
    }
}

// -----------------------------------------------------------------------------
// HTTP Byte-Range & UTF-8 Content-Disposition Helpers
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParsedRange {
    Full,
    Partial { start: u64, end_inclusive: u64 },
    Unsatisfiable,
}

/// Parses an HTTP `Range: bytes=...` header value against `total_len`.
pub fn parse_http_byte_range(range_header: Option<&str>, total_len: u64) -> ParsedRange {
    let Some(raw) = range_header else {
        return ParsedRange::Full;
    };
    let trimmed = raw.trim();
    let Some(spec) = trimmed
        .strip_prefix("bytes=")
        .or_else(|| trimmed.strip_prefix("BYTES="))
    else {
        return ParsedRange::Full;
    };
    // Only single range supported; ignore multi-range by taking first cleanly or falling back
    let first = spec.split(',').next().unwrap_or("").trim();
    let Some((start_s, end_s)) = first.split_once('-') else {
        return ParsedRange::Unsatisfiable;
    };
    if total_len == 0 {
        return ParsedRange::Unsatisfiable;
    }

    if start_s.is_empty() {
        // Suffix range: bytes=-N
        let Ok(suffix) = end_s.trim().parse::<u64>() else {
            return ParsedRange::Unsatisfiable;
        };
        if suffix == 0 {
            return ParsedRange::Unsatisfiable;
        }
        let start = total_len.saturating_sub(suffix);
        return ParsedRange::Partial {
            start,
            end_inclusive: total_len - 1,
        };
    }

    let Ok(start) = start_s.trim().parse::<u64>() else {
        return ParsedRange::Unsatisfiable;
    };
    if start >= total_len {
        return ParsedRange::Unsatisfiable;
    }

    let end_inclusive = if end_s.trim().is_empty() {
        total_len - 1
    } else {
        let Ok(end) = end_s.trim().parse::<u64>() else {
            return ParsedRange::Unsatisfiable;
        };
        if end < start {
            return ParsedRange::Unsatisfiable;
        }
        end.min(total_len - 1)
    };

    ParsedRange::Partial {
        start,
        end_inclusive,
    }
}

/// Builds RFC 5987 UTF-8 `Content-Disposition` header supporting Chinese filenames safely.
pub fn build_content_disposition(file_name: &str) -> String {
    let ascii_fallback: String = file_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let fallback = if ascii_fallback.trim_matches('_').is_empty() {
        "download.bin".to_string()
    } else {
        ascii_fallback
    };
    let encoded = percent_encode_utf8(file_name);
    format!("attachment; filename=\"{fallback}\"; filename*=UTF-8''{encoded}")
}

fn percent_encode_utf8(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 3);
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// Reads an exact inclusive byte range from an immutable file on disk (for `/api/v2/downloads/:id/content`).
pub fn read_file_slice(path: &Path, start: u64, end_inclusive: u64) -> Result<Vec<u8>, ApiError> {
    let mut file = File::open(path).map_err(|e| ApiError::internal(e.to_string()))?;
    file.seek(SeekFrom::Start(start))
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let wanted = (end_inclusive - start + 1) as usize;
    let mut buf = vec![0u8; wanted];
    file.read_exact(&mut buf)
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(buf)
}

// -----------------------------------------------------------------------------
// Path Safety & Validation
// -----------------------------------------------------------------------------

pub fn validate_archive_path(rel_path: &str) -> Result<String, String> {
    let norm = normalize_rel_path(rel_path).map_err(|e| e.to_string())?;
    for comp in Path::new(&norm).components() {
        if let Component::Normal(os) = comp {
            let seg = os.to_string_lossy();
            let stem = seg.split('.').next().unwrap_or(&seg).to_ascii_uppercase();
            if WINDOWS_RESERVED_NAMES.contains(&stem.as_str()) {
                return Err(format!("Windows reserved filename not allowed: {norm}"));
            }
            if seg.ends_with(' ') || seg.ends_with('.') {
                return Err(format!(
                    "Trailing space or dot in Windows path segment: {norm}"
                ));
            }
        }
    }
    Ok(norm)
}

fn sanitize_filename_component(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "model".to_string()
    } else {
        trimmed.to_string()
    }
}

// -----------------------------------------------------------------------------
// Download Plan Builder & ZIP64 Execution
// -----------------------------------------------------------------------------

/// Ensures a commit's files are fully materialized locally before preview, download, or restore.
/// Returns structured HTTP `409 Conflict` (`COMMIT_INCOMPLETE` or `REMOTE_STUB_NOT_HYDRATED`) otherwise.
pub fn ensure_commit_materialized(version: &Version) -> Result<(), ApiError> {
    match version.sync_state {
        CommitSyncState::Complete => Ok(()),
        CommitSyncState::Placeholder | CommitSyncState::Uploading => {
            let mut extra = serde_json::Map::new();
            extra.insert("commitId".to_string(), serde_json::json!(version.id));
            extra.insert(
                "syncState".to_string(),
                serde_json::json!(version.sync_state.as_str()),
            );
            extra.insert(
                "originNodeName".to_string(),
                serde_json::json!(version.origin_node_name),
            );
            extra.insert(
                "uploadedFiles".to_string(),
                serde_json::json!(version.uploaded_files),
            );
            extra.insert(
                "totalFiles".to_string(),
                serde_json::json!(version.total_files),
            );
            extra.insert(
                "uploadedBytes".to_string(),
                serde_json::json!(version.uploaded_bytes),
            );
            extra.insert(
                "totalBytes".to_string(),
                serde_json::json!(version.total_bytes),
            );
            let origin_hint = if version.origin_node_name.trim().is_empty() {
                String::new()
            } else {
                format!("（来源：{}）", version.origin_node_name)
            };
            Err(ApiError::conflict_code(
                "COMMIT_INCOMPLETE",
                format!(
                    "该提交仍在上传占位中（{}/{} 文件）{}，请等待上传完成后再下载或预览。",
                    version.uploaded_files, version.total_files, origin_hint
                ),
                Some(extra),
            ))
        }
        CommitSyncState::RemoteStub => {
            let mut extra = serde_json::Map::new();
            extra.insert("commitId".to_string(), serde_json::json!(version.id));
            extra.insert(
                "originNodeName".to_string(),
                serde_json::json!(version.origin_node_name),
            );
            extra.insert(
                "totalFiles".to_string(),
                serde_json::json!(version.total_files),
            );
            extra.insert(
                "totalBytes".to_string(),
                serde_json::json!(version.total_bytes),
            );
            extra.insert(
                "hydrateEndpoint".to_string(),
                serde_json::json!(format!("/api/v2/mirror/hydrate/{}", version.id)),
            );
            let origin_hint = if version.origin_node_name.trim().is_empty() {
                String::new()
            } else {
                format!("（来源：{}）", version.origin_node_name)
            };
            Err(ApiError::conflict_code(
                "REMOTE_STUB_NOT_HYDRATED",
                format!(
                    "该提交当前仅为远端元数据{}，本地尚未拉取文件本体，请先按需拉取（Hydrate）。",
                    origin_hint
                ),
                Some(extra),
            ))
        }
    }
}

pub fn build_download_plan(
    engine: &VaultEngine,
    req: DownloadPlanRequest,
) -> Result<FrozenDownloadPlan, ApiError> {
    if req.items.is_empty() {
        return Err(ApiError::bad_request(
            "Download plan requires at least one item",
        ));
    }

    let scope = req.scope.trim().to_ascii_lowercase();
    if !matches!(
        scope.as_str(),
        "single" | "with_dependencies" | "full_project" | "compare_ab" | "release_package"
    ) {
        return Err(ApiError::bad_request(format!(
            "Unsupported download scope '{}'",
            req.scope
        )));
    }

    let format = req.format.trim().to_ascii_lowercase();
    if !matches!(format.as_str(), "raw" | "zip") {
        return Err(ApiError::bad_request(format!(
            "Unsupported download format '{}'; expected 'raw' or 'zip'",
            req.format
        )));
    }

    let mut entries: Vec<DownloadPlanEntry> = Vec::new();
    let mut missing_dependencies: Vec<String> = Vec::new();
    let mut collisions: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut seen_archive_paths_ci: HashMap<String, String> = HashMap::new();
    let mut compare_report_json: Option<String> = None;
    let mut readme_text: Option<String> = None;

    let multi_item = req.items.len() > 1;

    if scope == "compare_ab" {
        let first = &req.items[0];
        let commit_b_id = req
            .compare_with_commit_id
            .clone()
            .or_else(|| req.items.get(1).map(|i| i.commit_id.clone()))
            .ok_or_else(|| {
                ApiError::bad_request(
                    "compare_ab scope requires compareWithCommitId or 2 items",
                )
            })?;

        let ver_a = engine.db().get_version(&first.commit_id)?;
        ensure_commit_materialized(&ver_a)?;
        let ver_b = engine.db().get_version(&commit_b_id)?;
        ensure_commit_materialized(&ver_b)?;
        let files_a = engine.db().list_version_files(&ver_a.id)?;
        let files_b = engine.db().list_version_files(&ver_b.id)?;
        let (asset_id_a, _) = engine.db().resolve_asset_ids(&ver_a.variant_id)?;
        let (asset_id_b, _) = engine.db().resolve_asset_ids(&ver_b.variant_id)?;

        let dir_a = format!("A_{}", sanitize_filename_component(&ver_a.version_label));
        let dir_b = format!("B_{}", sanitize_filename_component(&ver_b.version_label));

        for vf in &files_a {
            let archive_path = format!("{dir_a}/{}", vf.rel_path);
            push_checked_entry(
                engine,
                &asset_id_a,
                &ver_a.id,
                vf,
                &archive_path,
                &mut entries,
                &mut seen_archive_paths_ci,
                &mut collisions,
                &mut missing_dependencies,
            )?;
        }
        for vf in &files_b {
            let archive_path = format!("{dir_b}/{}", vf.rel_path);
            push_checked_entry(
                engine,
                &asset_id_b,
                &ver_b.id,
                vf,
                &archive_path,
                &mut entries,
                &mut seen_archive_paths_ci,
                &mut collisions,
                &mut missing_dependencies,
            )?;
        }

        // Attach PMX + manifest diff JSON report inside compare_ab archive
        let manifest_diff = engine.diff_versions(&ver_a.id, &ver_b.id)?;
        let pmx_diff = compute_optional_pmx_diff(engine, &files_a, &files_b);
        let report_val = serde_json::json!({
            "fromCommit": { "id": ver_a.id, "label": ver_a.version_label, "branch": ver_a.branch_name },
            "toCommit": { "id": ver_b.id, "label": ver_b.version_label, "branch": ver_b.branch_name },
            "manifestDiff": manifest_diff,
            "pmxDiff": pmx_diff,
        });
        compare_report_json = Some(
            serde_json::to_string_pretty(&report_val)
                .map_err(|e| ApiError::internal(e.to_string()))?,
        );
    } else {
        for item in &req.items {
            let version = engine.db().get_version(&item.commit_id)?;
            ensure_commit_materialized(&version)?;
            let (asset_id, variant_id) = engine.db().resolve_asset_ids(&item.asset_id)?;
            if variant_id.as_deref() != Some(version.variant_id.as_str()) {
                return Err(ApiError::bad_request(format!(
                    "Commit {} does not belong to asset {}",
                    item.commit_id, item.asset_id
                )));
            }
            let asset = engine.db().get_asset_record(&asset_id)?;
            let all_files = engine.db().list_version_files(&version.id)?;

            let selected_files = select_files_for_scope(
                engine,
                &all_files,
                &scope,
                item.file_ids.as_deref(),
                &mut missing_dependencies,
                &mut warnings,
            )?;

            let prefix = if multi_item {
                format!(
                    "{}_{}/",
                    sanitize_filename_component(&asset.name),
                    sanitize_filename_component(&version.version_label)
                )
            } else {
                String::new()
            };

            for vf in &selected_files {
                let archive_path = format!("{prefix}{}", vf.rel_path);
                push_checked_entry(
                    engine,
                    &asset_id,
                    &version.id,
                    vf,
                    &archive_path,
                    &mut entries,
                    &mut seen_archive_paths_ci,
                    &mut collisions,
                    &mut missing_dependencies,
                )?;
            }

            if scope == "release_package" && !multi_item {
                readme_text = Some(format!(
                    "模型名称: {}\n版本标签: {}\n分支: {}\n说明: {}\n文件数: {}\n生成时间: {}\n",
                    asset.name,
                    version.version_label,
                    version.branch_name,
                    version.message,
                    selected_files.len(),
                    Utc::now().to_rfc3339()
                ));
            }
        }
    }

    if format == "raw" && entries.len() != 1 {
        return Err(ApiError::bad_request(format!(
            "format='raw' requires exactly 1 file (plan selected {} files); use format='zip'",
            entries.len()
        )));
    }

    let total_files = entries.len() as u64;
    let total_bytes: u64 = entries.iter().map(|e| e.raw_size).sum();

    let suggested_file_name = if format == "raw" && entries.len() == 1 {
        Path::new(&entries[0].source_rel_path)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "file.bin".to_string())
    } else {
        let first = &req.items[0];
        let ver = engine.db().get_version(&first.commit_id)?;
        let asset = engine.db().get_asset_record(&first.asset_id)?;
        let suffix = match scope.as_str() {
            "compare_ab" => "对比包",
            "release_package" => "发布包",
            "with_dependencies" => "含依赖包",
            "single" => "单文件包",
            _ => "完整工程",
        };
        format!(
            "{}_{}_{}.zip",
            sanitize_filename_component(&asset.name),
            sanitize_filename_component(&ver.version_label),
            suffix
        )
    };

    let can_execute = collisions.is_empty() && entries.iter().all(|e| e.available_in_vault);
    if !missing_dependencies.is_empty() {
        warnings.push(format!(
            "检测到 {} 项缺失依赖或归档块，下载包将标注不完整。",
            missing_dependencies.len()
        ));
    }

    let expires_at_dt = Utc::now() + Duration::minutes(30);
    let plan_id = Uuid::new_v4().to_string();
    let response = DownloadPlanResponse {
        plan_id,
        expires_at: expires_at_dt.to_rfc3339(),
        scope,
        format,
        include_manifest: req.include_manifest,
        suggested_file_name,
        total_files,
        total_bytes,
        missing_dependencies,
        collisions,
        warnings,
        can_execute,
        entries,
    };

    Ok(FrozenDownloadPlan {
        response,
        expires_at_dt,
        compare_report_json,
        readme_text,
    })
}

/// Executes a frozen download plan, building an immutable ZIP64 archive (or raw file) in `<vault_root>/exports/`.
/// Strictly reads from CAS via unified `archive_reader` (works 100% offline when source workspace is deleted)
/// and NEVER mutates any branch head!
pub fn execute_download_plan(
    engine: &VaultEngine,
    plan: &FrozenDownloadPlan,
) -> Result<ReadyDownloadArtifact, ApiError> {
    let mut handles = HashMap::new();
    for entry in &plan.response.entries {
        if !handles.contains_key(&entry.blake3_hash) {
            let h = engine.open_archived_file(&entry.blake3_hash)?;
            handles.insert(entry.blake3_hash.clone(), h);
        }
    }
    execute_download_plan_with_handles(engine.vault_root(), plan, &handles)
}

/// Lock-free execution of a frozen download plan using pre-opened `ArchivedFileHandle`s.
/// Streams all CAS objects into the ZIP64 / raw export and hashes the output completely WITHOUT holding `VaultEngine`.
pub fn execute_download_plan_with_handles(
    vault_root: &Path,
    plan: &FrozenDownloadPlan,
    handles: &HashMap<String, vault_core::ArchivedFileHandle>,
) -> Result<ReadyDownloadArtifact, ApiError> {
    if !plan.response.collisions.is_empty() {
        return Err(ApiError::path_collision(plan.response.collisions.clone()));
    }
    let missing_blobs: Vec<String> = plan
        .response
        .entries
        .iter()
        .filter(|e| !e.available_in_vault)
        .map(|e| format!("{} ({})", e.source_rel_path, e.blake3_hash))
        .collect();
    if !missing_blobs.is_empty() {
        return Err(ApiError::missing_dependency(missing_blobs));
    }

    let exports_dir = vault_root.join("exports");
    fs::create_dir_all(&exports_dir).map_err(|e| ApiError::internal(e.to_string()))?;
    let download_id = Uuid::new_v4().to_string();

    if plan.response.format == "raw" {
        let entry = &plan.response.entries[0];
        let dest_path = exports_dir.join(format!("dl-{download_id}.raw"));
        let tmp_path = exports_dir.join(format!(".tmp-dl-{download_id}.raw"));
        let handle = handles.get(&entry.blake3_hash).ok_or_else(|| {
            ApiError::missing_dependency(vec![format!(
                "{} ({})",
                entry.source_rel_path, entry.blake3_hash
            )])
        })?;
        let (total_bytes, blake3_hash) = {
            let mut writer = BufWriter::new(
                File::create(&tmp_path).map_err(|e| ApiError::internal(e.to_string()))?,
            );
            let res = handle.stream_to_writer(&mut writer)?;
            writer.flush().map_err(|e| ApiError::internal(e.to_string()))?;
            res
        };
        fs::rename(&tmp_path, &dest_path).map_err(|e| {
            let _ = fs::remove_file(&tmp_path);
            ApiError::internal(e.to_string())
        })?;
        return Ok(ReadyDownloadArtifact {
            download_id,
            file_path: dest_path,
            file_name: plan.response.suggested_file_name.clone(),
            content_type: crate::image_meta::content_type_for_path(&plan.response.suggested_file_name),
            total_bytes,
            blake3_hash,
            expires_at_dt: Utc::now() + Duration::hours(2),
        });
    }

    // Build immutable ZIP64 archive (large_file(true) + UTF-8 Chinese paths)
    let zip_path = exports_dir.join(format!("dl-{download_id}.zip"));
    let tmp_zip = exports_dir.join(format!(".tmp-dl-{download_id}.zip"));

    let build_res: Result<(), ApiError> = (|| {
        let file = File::create(&tmp_zip).map_err(|e| ApiError::internal(e.to_string()))?;
        let mut zip = ZipWriter::new(BufWriter::new(file));

        for entry in &plan.response.entries {
            let method = if CasStore::should_skip_compression(Path::new(&entry.archive_path)) {
                CompressionMethod::Stored
            } else {
                CompressionMethod::Deflated
            };
            let opts = SimpleFileOptions::default()
                .compression_method(method)
                .large_file(true);
            zip.start_file(&entry.archive_path, opts)
                .map_err(|e| ApiError::internal(format!("ZIP start_file error: {e}")))?;

            let handle = handles.get(&entry.blake3_hash).ok_or_else(|| {
                ApiError::missing_dependency(vec![format!(
                    "{} ({})",
                    entry.source_rel_path, entry.blake3_hash
                )])
            })?;
            handle.stream_to_writer(&mut zip)?;
        }

        if let Some(ref diff_json) = plan.compare_report_json {
            let opts = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Deflated)
                .large_file(true);
            zip.start_file("diff_report.json", opts)
                .map_err(|e| ApiError::internal(e.to_string()))?;
            zip.write_all(diff_json.as_bytes())
                .map_err(|e| ApiError::internal(e.to_string()))?;
        }

        if let Some(ref readme) = plan.readme_text {
            let opts = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Deflated)
                .large_file(true);
            zip.start_file("README.txt", opts)
                .map_err(|e| ApiError::internal(e.to_string()))?;
            zip.write_all(readme.as_bytes())
                .map_err(|e| ApiError::internal(e.to_string()))?;
        }

        if plan.response.include_manifest {
            let manifest_doc = serde_json::json!({
                "schemaVersion": 1,
                "planId": plan.response.plan_id,
                "scope": plan.response.scope,
                "generatedAt": Utc::now().to_rfc3339(),
                "totalFiles": plan.response.total_files,
                "totalBytes": plan.response.total_bytes,
                "missingDependencies": plan.response.missing_dependencies,
                "entries": plan.response.entries,
            });
            let manifest_bytes = serde_json::to_vec_pretty(&manifest_doc)
                .map_err(|e| ApiError::internal(e.to_string()))?;
            let opts = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Deflated)
                .large_file(true);
            zip.start_file("manifest.json", opts)
                .map_err(|e| ApiError::internal(e.to_string()))?;
            zip.write_all(&manifest_bytes)
                .map_err(|e| ApiError::internal(e.to_string()))?;
        }

        let mut inner = zip
            .finish()
            .map_err(|e| ApiError::internal(format!("ZIP finish error: {e}")))?;
        inner.flush().map_err(|e| ApiError::internal(e.to_string()))?;
        Ok(())
    })();

    if let Err(err) = build_res {
        let _ = fs::remove_file(&tmp_zip);
        return Err(err);
    }

    fs::rename(&tmp_zip, &zip_path).map_err(|e| {
        let _ = fs::remove_file(&tmp_zip);
        ApiError::internal(e.to_string())
    })?;

    let (blake3_hash, total_bytes) = CasStore::hash_file(&zip_path)?;
    Ok(ReadyDownloadArtifact {
        download_id,
        file_path: zip_path,
        file_name: plan.response.suggested_file_name.clone(),
        content_type: "application/zip",
        total_bytes,
        blake3_hash,
        expires_at_dt: Utc::now() + Duration::hours(2),
    })
}

// -----------------------------------------------------------------------------
// M2 Safe Restore Plan & Staging-Verified Atomic Restore
// -----------------------------------------------------------------------------

pub fn build_restore_plan(
    engine: &VaultEngine,
    req: RestorePlanRequest,
) -> Result<FrozenRestorePlan, ApiError> {
    let version = engine.db().get_version(&req.commit_id)?;
    ensure_commit_materialized(&version)?;
    let (asset_id, variant_id) = match req.asset_id.as_deref() {
        Some(aid) if !aid.trim().is_empty() => engine.db().resolve_asset_ids(aid)?,
        _ => engine.db().resolve_asset_ids(&version.variant_id)?,
    };
    if let Some(vid) = variant_id {
        if vid != version.variant_id {
            return Err(ApiError::bad_request(format!(
                "Commit {} does not belong to asset {asset_id}",
                req.commit_id
            )));
        }
    }
    let variant = engine.db().get_variant(&version.variant_id)?;
    let files = engine.db().list_version_files(&version.id)?;

    let is_in_place = req.in_place.unwrap_or_else(|| {
        req.mode
            .as_deref()
            .map(|m| m.trim().eq_ignore_ascii_case("in_place"))
            .unwrap_or(false)
    });
    let mode = if is_in_place {
        "in_place".to_string()
    } else {
        "new_dir".to_string()
    };

    let target_dir_path = match req.target_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(custom) => PathBuf::from(custom),
        None => {
            if mode == "in_place" {
                PathBuf::from(&variant.work_dir)
            } else {
                let base = PathBuf::from(&variant.work_dir);
                let parent = base.parent().unwrap_or_else(|| Path::new("."));
                parent.join(format!(
                    "{}_restore_{}",
                    sanitize_filename_component(&variant.name),
                    sanitize_filename_component(&version.version_label)
                ))
            }
        }
    };

    let mut to_write = Vec::new();
    let mut to_overwrite = Vec::new();
    let mut unchanged = Vec::new();
    let mut plan_entries = Vec::with_capacity(files.len());
    let mut missing_blobs = Vec::new();
    let mut warnings = Vec::new();
    let mut commit_rels: HashSet<String> = HashSet::new();

    for vf in &files {
        let safe_rel = validate_archive_path(&vf.rel_path).map_err(ApiError::forbidden)?;
        commit_rels.insert(safe_rel.to_ascii_lowercase());

        if !vault_core::is_archived_file_available(engine.db(), engine.cas(), &vf.blake3_hash) {
            missing_blobs.push(format!("{} ({})", safe_rel, vf.blake3_hash));
        }

        let dest = target_dir_path.join(Path::new(&safe_rel));
        if dest.is_file() {
            if let Ok((existing_hash, _)) = CasStore::hash_file(&dest) {
                if existing_hash == vf.blake3_hash {
                    plan_entries.push(RestorePlanEntry {
                        rel_path: safe_rel.clone(),
                        action: "unchanged".to_string(),
                        raw_size: vf.raw_size,
                    });
                    unchanged.push(safe_rel);
                } else {
                    plan_entries.push(RestorePlanEntry {
                        rel_path: safe_rel.clone(),
                        action: "overwrite".to_string(),
                        raw_size: vf.raw_size,
                    });
                    to_overwrite.push(safe_rel);
                }
            } else {
                plan_entries.push(RestorePlanEntry {
                    rel_path: safe_rel.clone(),
                    action: "overwrite".to_string(),
                    raw_size: vf.raw_size,
                });
                to_overwrite.push(safe_rel);
            }
        } else {
            plan_entries.push(RestorePlanEntry {
                rel_path: safe_rel.clone(),
                action: "create".to_string(),
                raw_size: vf.raw_size,
            });
            to_write.push(safe_rel);
        }
    }

    let mut untracked_preserved_paths = Vec::new();
    if target_dir_path.is_dir() {
        if let Ok(existing_disk) = collect_directory_files(&target_dir_path) {
            for f in existing_disk {
                if !commit_rels.contains(&f.rel_path.to_ascii_lowercase()) {
                    untracked_preserved_paths.push(f.rel_path);
                }
            }
        }
    }

    let target_has_files =
        !to_overwrite.is_empty() || !unchanged.is_empty() || !untracked_preserved_paths.is_empty();
    let requires_safety_backup = is_in_place && target_has_files;

    if requires_safety_backup && !req.create_safety_backup {
        warnings.push("原位恢复到已有文件的目录必须启用安全备份 (createSafetyBackup=true)。".to_string());
    }
    if is_in_place {
        warnings.push("原位恢复将覆盖工作目录中的冲突文件；未跟踪文件默认保留，不会修改 main 分支头。".to_string());
    }

    let total_bytes: u64 = files.iter().map(|f| f.raw_size).sum();
    let can_execute = missing_blobs.is_empty() && (!requires_safety_backup || req.create_safety_backup);

    let expires_at_dt = Utc::now() + Duration::minutes(30);
    let plan_id = Uuid::new_v4().to_string();
    let files_to_write = (to_write.len() + to_overwrite.len()) as u64;
    let files_to_overwrite = to_overwrite.len() as u64;
    let untracked_preserved = untracked_preserved_paths.len() as u64;

    Ok(FrozenRestorePlan {
        response: RestorePlanResponse {
            plan_id,
            asset_id,
            commit_id: version.id,
            version_label: version.version_label,
            target_dir: target_dir_path.to_string_lossy().to_string(),
            mode,
            is_new_dir: !is_in_place,
            is_in_place,
            requires_safety_backup,
            create_safety_backup: req.create_safety_backup,
            files_to_write,
            files_to_overwrite,
            untracked_preserved,
            to_write,
            to_overwrite,
            unchanged,
            untracked_preserved_paths,
            missing_blobs,
            total_files: files.len() as u64,
            total_bytes,
            warnings,
            can_execute,
            entries: plan_entries,
            expires_at: expires_at_dt.to_rfc3339(),
        },
        expires_at_dt,
    })
}

/// Executes a safe restore following §3.2 #5:
/// 1. Reconstruct every file from CAS into a temp staging dir via unified `archive_reader`
/// 2. Verify full BLAKE3 hashes on EVERY reconstructed staging file before touching target_dir
/// 3. For `in_place` mode into non-empty target_dir, create & verify safety backup first
/// 4. Replace target files with rollback tracking so a locked/unwritable file restores original state cleanly
/// 5. NEVER rewinds `main` branch head!
pub fn execute_safe_restore(
    engine: &VaultEngine,
    plan: &RestorePlanResponse,
    backup_message: Option<String>,
) -> Result<ExecuteRestoreV2Response, ApiError> {
    if !plan.missing_blobs.is_empty() {
        return Err(ApiError::missing_dependency(plan.missing_blobs.clone()));
    }
    if plan.requires_safety_backup && !plan.create_safety_backup {
        return Err(ApiError::bad_request(
            "In-place restore into a non-empty directory requires createSafetyBackup=true",
        ));
    }

    let version = engine.db().get_version(&plan.commit_id)?;
    let variant = engine.db().get_variant(&version.variant_id)?;
    let files = engine.db().list_version_files(&version.id)?;
    let target_dir = PathBuf::from(&plan.target_dir);

    // Phase 1 & 2: Reconstruct ALL files in isolated staging dir and verify full BLAKE3 hashes!
    let staging = TempDir::new().map_err(|e| ApiError::internal(e.to_string()))?;
    let mut staged_pairs: Vec<(PathBuf, PathBuf, String, u64)> = Vec::with_capacity(files.len());

    for vf in &files {
        let safe_rel = validate_archive_path(&vf.rel_path).map_err(ApiError::forbidden)?;
        let staged_path = staging.path().join(Path::new(&safe_rel));
        if let Some(parent) = staged_path.parent() {
            fs::create_dir_all(parent).map_err(|e| ApiError::internal(e.to_string()))?;
        }

        let handle = engine.open_archived_file(&vf.blake3_hash)?;
        let (written, actual_hash) = {
            let mut writer = BufWriter::new(
                File::create(&staged_path).map_err(|e| ApiError::internal(e.to_string()))?,
            );
            let res = handle.stream_to_writer(&mut writer)?;
            writer.flush().map_err(|e| ApiError::internal(e.to_string()))?;
            res
        };
        if actual_hash != vf.blake3_hash {
            return Err(ApiError::internal(format!(
                "Staging BLAKE3 verification failed for {}",
                vf.rel_path
            )));
        }

        let final_dest = target_dir.join(Path::new(&safe_rel));
        staged_pairs.push((staged_path, final_dest, safe_rel, written));
    }

    // Phase 3: If in-place (or create_safety_backup enabled on existing non-empty target),
    // create AND verify a safety backup BEFORE mutating target_dir!
    let mut safety_backup_version_id = None;
    let mut safety_backup_label = None;

    if plan.create_safety_backup && target_dir.is_dir() {
        let existing_files = collect_directory_files(&target_dir)?;
        if !existing_files.is_empty() {
            let msg = backup_message.unwrap_or_else(|| {
                format!("恢复 {} ({}) 前的自动安全备份", variant.name, version.version_label)
            });
            // Does NOT advance `main` branch or overwrite active_version_id!
            let (backup_ver, backup_vf) = vault_core::versioning::create_version(
                engine.db(),
                engine.cas(),
                CreateVersionInput {
                    variant_id: variant.id.clone(),
                    parent_version_id: variant.active_version_id.clone(),
                    branch_name: Some(SAFETY_BACKUP_BRANCH.to_string()),
                    version_label: None,
                    message: msg,
                    is_release: false,
                    source_type: SourceType::Snapshot,
                    source_ref: Some(format!("pre-restore-v2:{}", version.id)),
                    thumbnail_path: variant.thumbnail_path.clone(),
                    pmx_stats: variant.pmx_stats.clone(),
                    files: existing_files,
                },
                false,
            )?;
            // Verify every safety-backup blob is physically readable in CAS before continuing!
            for bf in &backup_vf {
                if !vault_core::is_archived_file_available(engine.db(), engine.cas(), &bf.blake3_hash) {
                    return Err(ApiError::internal(format!(
                        "Safety backup verification failed for {}; aborting restore without modifying workspace",
                        bf.rel_path
                    )));
                }
            }
            safety_backup_version_id = Some(backup_ver.id);
            safety_backup_label = Some(backup_ver.version_label);
        }
    }

    // Phase 4: Copy verified staging files into target_dir with rollback support!
    fs::create_dir_all(&target_dir).map_err(|e| ApiError::internal(e.to_string()))?;
    let rollback_dir = TempDir::new().map_err(|e| ApiError::internal(e.to_string()))?;
    let mut backed_up_originals: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
    let mut restored_files: u64 = 0;
    let mut restored_bytes: u64 = 0;

    let apply_res: Result<(), ApiError> = (|| {
        for (staged_path, final_dest, safe_rel, written) in &staged_pairs {
            if let Some(parent) = final_dest.parent() {
                fs::create_dir_all(parent).map_err(|e| ApiError::internal(e.to_string()))?;
            }
            if final_dest.exists() {
                let rb_path = rollback_dir.path().join(Path::new(safe_rel));
                if let Some(parent) = rb_path.parent() {
                    fs::create_dir_all(parent).map_err(|e| ApiError::internal(e.to_string()))?;
                }
                fs::copy(final_dest, &rb_path).map_err(|e| {
                    ApiError::internal(format!(
                        "Target file locked or unreadable ({}): {e}",
                        final_dest.display()
                    ))
                })?;
                backed_up_originals.push((final_dest.clone(), Some(rb_path)));
            } else {
                backed_up_originals.push((final_dest.clone(), None));
            }

            fs::copy(staged_path, final_dest).map_err(|e| {
                ApiError::internal(format!(
                    "Failed writing target file ({}): {e}",
                    final_dest.display()
                ))
            })?;
            restored_files += 1;
            restored_bytes += *written;
        }
        Ok(())
    })();

    if let Err(err) = apply_res {
        // Roll back already-modified files to preserve original working directory cleanly!
        for (dest, maybe_orig) in backed_up_originals.into_iter().rev() {
            match maybe_orig {
                Some(rb) => {
                    let _ = fs::copy(&rb, &dest);
                }
                None => {
                    let _ = fs::remove_file(&dest);
                }
            }
        }
        return Err(err);
    }

    Ok(ExecuteRestoreV2Response {
        commit_id: version.id,
        version_label: version.version_label,
        target_dir: plan.target_dir.clone(),
        mode: plan.mode.clone(),
        safety_backup_version_id,
        safety_backup_label,
        restored_files,
        restored_bytes,
        verified_blake3: true,
    })
}

// -----------------------------------------------------------------------------
// Helpers
// -----------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn push_checked_entry(
    engine: &VaultEngine,
    asset_id: &str,
    commit_id: &str,
    vf: &VersionFile,
    archive_path: &str,
    entries: &mut Vec<DownloadPlanEntry>,
    seen_ci: &mut HashMap<String, String>,
    collisions: &mut Vec<String>,
    missing_dependencies: &mut Vec<String>,
) -> Result<(), ApiError> {
    let valid_path = validate_archive_path(archive_path).map_err(ApiError::forbidden)?;
    let ci_key = valid_path.to_ascii_lowercase();
    if let Some(prev) = seen_ci.get(&ci_key) {
        collisions.push(format!("{prev} <-> {valid_path}"));
    } else {
        seen_ci.insert(ci_key, valid_path.clone());
    }

    let available = vault_core::is_archived_file_available(engine.db(), engine.cas(), &vf.blake3_hash);
    if !available {
        missing_dependencies.push(format!("缺失归档对象: {} ({})", vf.rel_path, vf.blake3_hash));
    }

    entries.push(DownloadPlanEntry {
        rel_path: vf.rel_path.clone(),
        archive_path: valid_path,
        source_rel_path: vf.rel_path.clone(),
        asset_id: asset_id.to_string(),
        commit_id: commit_id.to_string(),
        file_id: vf.id.clone(),
        role: vf.role,
        blake3_hash: vf.blake3_hash.clone(),
        raw_size: vf.raw_size,
        available_in_vault: available,
    });
    Ok(())
}

fn select_files_for_scope(
    engine: &VaultEngine,
    all_files: &[VersionFile],
    scope: &str,
    explicit_file_ids: Option<&[String]>,
    missing_dependencies: &mut Vec<String>,
    warnings: &mut Vec<String>,
) -> Result<Vec<VersionFile>, ApiError> {
    match scope {
        "full_project" => Ok(all_files.to_vec()),
        "single" => {
            if let Some(ids) = explicit_file_ids {
                if !ids.is_empty() {
                    let id_set: HashSet<&str> = ids.iter().map(String::as_str).collect();
                    let found: Vec<VersionFile> = all_files
                        .iter()
                        .filter(|f| id_set.contains(f.id.as_str()) || id_set.contains(f.rel_path.as_str()))
                        .cloned()
                        .collect();
                    if found.is_empty() {
                        return Err(ApiError::not_found("None of the requested fileIds exist in this commit"));
                    }
                    return Ok(found);
                }
            }
            // Pick primary PMX or primary Blend
            let primary = pick_primary_file(all_files)
                .ok_or_else(|| ApiError::not_found("Commit contains no files"))?;
            Ok(vec![primary.clone()])
        }
        "with_dependencies" | "release_package" => {
            let mut chosen_ids: HashSet<String> = HashSet::new();
            let mut seeds: Vec<&VersionFile> = Vec::new();

            if let Some(ids) = explicit_file_ids {
                if !ids.is_empty() {
                    let id_set: HashSet<&str> = ids.iter().map(String::as_str).collect();
                    for f in all_files {
                        if id_set.contains(f.id.as_str()) || id_set.contains(f.rel_path.as_str()) {
                            seeds.push(f);
                        }
                    }
                }
            }

            if seeds.is_empty() {
                if scope == "release_package" {
                    // Release package includes all PMX files (and excludes private .blend unless explicitly selected)
                    for f in all_files {
                        if f.role == FileRole::Pmx {
                            seeds.push(f);
                        }
                    }
                }
                if seeds.is_empty() {
                    if let Some(p) = pick_primary_file(all_files) {
                        seeds.push(p);
                    }
                }
            }

            let by_rel_ci: BTreeMap<String, &VersionFile> = all_files
                .iter()
                .map(|f| (normalize_pmx_rel_path(&f.rel_path).to_ascii_lowercase(), f))
                .collect();

            for seed in &seeds {
                chosen_ids.insert(seed.id.clone());

                if seed.role == FileRole::Pmx {
                    // Parse PMX strictly from CAS to find every exact referenced texture!
                    if let Ok(bytes) = engine.read_blob(&seed.blake3_hash) {
                        if let Ok(doc) = parse_pmx_bytes(&bytes) {
                            let pmx_parent = Path::new(&seed.rel_path)
                                .parent()
                                .map(|p| p.to_string_lossy().replace('\\', "/"))
                                .unwrap_or_default();
                            for tex_rel in doc.referenced_textures() {
                                let candidate = if pmx_parent.is_empty() {
                                    normalize_pmx_rel_path(&tex_rel)
                                } else {
                                    normalize_pmx_rel_path(&format!("{pmx_parent}/{tex_rel}"))
                                };
                                let key = candidate.to_ascii_lowercase();
                                let fallback_key = normalize_pmx_rel_path(&tex_rel).to_ascii_lowercase();
                                if let Some(tf) = by_rel_ci.get(&key).or_else(|| by_rel_ci.get(&fallback_key)) {
                                    chosen_ids.insert(tf.id.clone());
                                } else {
                                    missing_dependencies.push(format!(
                                        "{} 引用的贴图缺失: {}",
                                        seed.rel_path, candidate
                                    ));
                                }
                            }
                        } else {
                            warnings.push(format!("无法解析 {} 的贴图依赖表，改为附带同版本全部贴图", seed.rel_path));
                            for f in all_files {
                                if f.role == FileRole::Texture {
                                    chosen_ids.insert(f.id.clone());
                                }
                            }
                        }
                    }
                } else if seed.role == FileRole::Blend {
                    // Include companion textures from the same commit
                    for f in all_files {
                        if f.role == FileRole::Texture {
                            chosen_ids.insert(f.id.clone());
                        }
                    }
                }
            }

            Ok(all_files
                .iter()
                .filter(|f| chosen_ids.contains(&f.id))
                .cloned()
                .collect())
        }
        _ => Ok(all_files.to_vec()),
    }
}

fn pick_primary_file(files: &[VersionFile]) -> Option<&VersionFile> {
    files
        .iter()
        .filter(|f| f.role == FileRole::Pmx)
        .max_by_key(|f| {
            let is_lite = f.rel_path.to_ascii_lowercase().contains("lite");
            (if is_lite { 0 } else { 1 }, f.raw_size)
        })
        .or_else(|| {
            files
                .iter()
                .filter(|f| f.role == FileRole::Blend)
                .max_by_key(|f| f.raw_size)
        })
        .or_else(|| files.first())
}

fn compute_optional_pmx_diff(
    engine: &VaultEngine,
    from_files: &[VersionFile],
    to_files: &[VersionFile],
) -> Option<scanner_pmx::pmx::PmxDiffReport> {
    let from_pmx = from_files
        .iter()
        .filter(|f| f.role == FileRole::Pmx)
        .max_by_key(|f| f.raw_size)?;
    let to_pmx = to_files
        .iter()
        .filter(|f| f.role == FileRole::Pmx)
        .max_by_key(|f| f.raw_size)?;
    let b1 = engine.read_blob(&from_pmx.blake3_hash).ok()?;
    let b2 = engine.read_blob(&to_pmx.blake3_hash).ok()?;
    let d1 = parse_pmx_bytes(&b1).ok()?;
    let d2 = parse_pmx_bytes(&b2).ok()?;
    Some(diff_pmx_with_texture_hashes(
        &d1,
        &d2,
        &from_pmx.rel_path,
        &to_pmx.rel_path,
        None,
        None,
    ))
}
