use crate::api_types::{BlobCheckRequest, BlobCheckResponse};
use crate::image_meta::content_type_for_path;
use crate::service::{ApiError, AppState};
use crate::sync_client::{
    apply_remote_auth, detect_cloudflare_access_block, preview_utf8, same_origin_redirect_policy,
    RemoteAuthHeaders,
};
use crate::transfer_telemetry::{wire_size_delta, CountingDownloadReader};
use crate::v2_downloads::build_content_disposition;
use crate::v2_mirror::resolve_remote_tool_endpoint;
use crate::v2_streaming::body_from_blocking_reader;
use crate::v2_tools::normalize_and_check_safe_dir_str;
use axum::extract::{DefaultBodyLimit, Path as AxumPath, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use chrono::Local;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;
use vault_core::{
    classify_project_file_role, is_valid_project_ref_name, is_valid_project_slug,
    is_valid_project_status, normalize_rel_path, CasStore, CompressionKind, CreateProjectRefInput,
    ProjectDependencyReport, ProjectDetail, ProjectFileEntry, ProjectFileRefInput,
    ProjectReferenceRecord, ProjectRevisionDiff, ProjectSummary, PruneProjectRevisionsInput,
    PruneProjectRevisionsResult, RollbackProjectRevisionInput, UpdateProjectRevisionInput,
    UpsertProjectMetaInput, UpsertProjectReferenceInput, UpsertProjectRevisionInput, VaultError,
    PROJECT_STATUSES,
};
use zip::{ZipArchive, ZipWriter};

const PROJECT_MANIFEST_BODY_LIMIT: usize = 64 * 1024 * 1024; // 64 MiB
const PROJECT_UPLOAD_BUNDLE_BODY_LIMIT: usize = 128 * 1024 * 1024; // 128 MiB
const PROJECT_UPLOAD_BATCH_MAX_RAW_BYTES: u64 = 48 * 1024 * 1024; // 48 MiB
const PROJECT_UPLOAD_BATCH_MAX_FILES: usize = 1024;
// Matches http_server::MAX_BLOB_PACK_ENTRY_BYTES (32 MiB) so single blobs > 32 MiB stream directly via PUT.
const PROJECT_UPLOAD_BUNDLE_MAX_SINGLE_ENTRY_BYTES: u64 = 32 * 1024 * 1024; // 32 MiB
const PROJECT_UPLOAD_SINGLE_STREAM_THRESHOLD: u64 = 64 * 1024 * 1024; // 64 MiB
const PROJECT_DOWNLOAD_BATCH_MAX_HASHES: usize = 1024;
// Matches http_server::MAX_BLOB_DOWNLOAD_BUNDLE_UNCOMPRESSED_BYTES (48 MiB) to avoid server-side omissions.
const PROJECT_DOWNLOAD_BATCH_MAX_RAW_BYTES: u64 = 48 * 1024 * 1024; // 48 MiB
const PROJECT_DOWNLOAD_BUNDLE_MAX_UNCOMPRESSED_BYTES: u64 = 64 * 1024 * 1024; // 64 MiB
const PROJECT_DOWNLOAD_BUNDLE_MAX_ENTRY_BYTES: u64 = 128 * 1024 * 1024; // 128 MiB
const PROJECT_DOWNLOAD_BUNDLE_MAX_WIRE_BYTES: u64 =
    PROJECT_DOWNLOAD_BUNDLE_MAX_UNCOMPRESSED_BYTES + 16 * 1024 * 1024;
const PROJECT_UPLOAD_FALLBACK_CONCURRENCY: usize = 4;
const PROJECT_STREAM_IO_BUF_SIZE: usize = 64 * 1024; // 64 KiB
const PROJECT_PIN_BATCH_SIZE: usize = 512;
const BLOB_CHECK_BATCH_SIZE: usize = 500;
const DIFF_SAMPLE_LIMIT: usize = 20;
const BACKUP_DIR_PREFIX: &str = ".mv-project-backup-";
const CANCEL_UPLOAD_MSG: &str = "已取消工程快照上传";
const CANCEL_RESTORE_MSG: &str = "已取消工程恢复";

fn default_project_type() -> String {
    "general".to_string()
}

fn default_project_status() -> String {
    "in_progress".to_string()
}

// -----------------------------------------------------------------------------
// Axum Router
// -----------------------------------------------------------------------------

pub fn project_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/v2/projects",
            get(handle_list_projects).post(handle_upsert_project_meta),
        )
        .route(
            "/api/v2/projects/local/pack-and-upload",
            post(handle_local_pack_and_upload),
        )
        .route(
            "/api/v2/projects/local/preview-restore",
            post(handle_local_preview_restore),
        )
        .route(
            "/api/v2/projects/local/apply-restore",
            post(handle_local_apply_restore),
        )
        .route(
            "/api/v2/projects/:slug",
            get(handle_get_project)
                .put(handle_upsert_project_revision)
                .delete(handle_delete_project),
        )
        .route(
            "/api/v2/projects/:slug/references",
            post(handle_upsert_project_reference),
        )
        .route(
            "/api/v2/projects/:slug/references/:ref_id",
            delete(handle_delete_project_reference),
        )
        .route(
            "/api/v2/projects/:slug/dependencies",
            get(handle_check_project_dependencies),
        )
        .route(
            "/api/v2/projects/:slug/compare",
            get(handle_compare_project_revisions),
        )
        .route(
            "/api/v2/projects/:slug/refs",
            post(handle_create_project_ref).delete(handle_delete_project_ref),
        )
        .route(
            "/api/v2/projects/:slug/switch-branch",
            post(handle_switch_project_branch),
        )
        .route(
            "/api/v2/projects/:slug/revisions/:rev_no",
            patch(handle_update_project_revision),
        )
        .route(
            "/api/v2/projects/:slug/rollback",
            post(handle_rollback_project_revision),
        )
        .route(
            "/api/v2/projects/:slug/prune",
            post(handle_prune_project_revisions),
        )
        .route(
            "/api/v2/projects/:slug/files/*rel_path",
            get(handle_get_project_file),
        )
        .layer(DefaultBodyLimit::max(PROJECT_MANIFEST_BODY_LIMIT))
}

// -----------------------------------------------------------------------------
// DTOs (camelCase matching frontend contract)
// -----------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListProjectsQuery {
    #[serde(default, alias = "type", alias = "project_type")]
    pub project_type: Option<String>,
    pub status: Option<String>,
    pub q: Option<String>,
    #[serde(default, alias = "include_deleted")]
    pub include_deleted: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectListResponse {
    pub projects: Vec<ProjectSummary>,
    pub total: usize,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetProjectQuery {
    #[serde(default, alias = "revision_no")]
    pub revision_no: Option<u64>,
    #[serde(default, alias = "include_deleted")]
    pub include_deleted: Option<bool>,
    #[serde(default, alias = "include_files")]
    pub include_files: Option<bool>,
    #[serde(default, alias = "files_offset")]
    pub files_offset: Option<usize>,
    #[serde(default, alias = "files_limit")]
    pub files_limit: Option<usize>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetProjectFileQuery {
    #[serde(default, alias = "revision_no")]
    pub revision_no: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareProjectRevisionsQuery {
    #[serde(alias = "fromRevisionNo", alias = "from_revision_no")]
    pub from: u64,
    #[serde(alias = "toRevisionNo", alias = "to_revision_no")]
    pub to: u64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteProjectRefQuery {
    pub kind: String,
    pub name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwitchProjectBranchRequest {
    #[serde(alias = "branch_name")]
    pub branch_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteProjectResponse {
    pub ok: bool,
    pub slug: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertProjectReferenceResponse {
    pub ok: bool,
    pub reference: ProjectReferenceRecord,
    pub project: ProjectDetail,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteProjectReferenceResponse {
    pub ok: bool,
    pub slug: String,
    pub ref_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackUploadProjectRequest {
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub project_type: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    pub source_dir: String,
    #[serde(default)]
    pub cover_path: Option<String>,
    #[serde(default)]
    pub changelog: Option<String>,
    #[serde(default)]
    pub push_to_nas: Option<bool>,
    #[serde(default)]
    pub branch_name: Option<String>,
    #[serde(default)]
    pub parent_revision_no: Option<u64>,
    #[serde(default)]
    pub version_label: Option<String>,
    #[serde(default)]
    pub is_release: Option<bool>,
    #[serde(default)]
    pub force_new_revision: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackUploadProjectResult {
    pub ok: bool,
    pub local_project: ProjectDetail,
    pub remote_synced: bool,
    pub remote_error: Option<String>,
    pub uploaded_blobs: usize,
    pub skipped_blobs: usize,
    pub uploaded_bytes: u64,
    #[serde(default)]
    pub previous_revision_no: Option<u64>,
    #[serde(default)]
    pub is_update: bool,
    #[serde(default)]
    pub packed_archive_bytes: u64,
    #[serde(default)]
    pub packed_batch_count: usize,
    pub message: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRestoreRequest {
    pub slug: String,
    #[serde(default)]
    pub revision_no: Option<u64>,
    pub target_dir: String,
    #[serde(default)]
    pub source: Option<String>, // "auto" | "nas" | "local"
    #[serde(default)]
    pub exact_mirror: Option<bool>,
    #[serde(default)]
    pub backup_before_overwrite: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRestorePreview {
    pub slug: String,
    pub revision_no: u64,
    pub target_dir: String,
    pub target_exists: bool,
    pub to_add_count: usize,
    pub to_add_bytes: u64,
    pub to_update_count: usize,
    pub to_update_bytes: u64,
    pub unchanged_count: usize,
    pub local_only_count: usize,
    pub sample_add: Vec<String>,
    pub sample_update: Vec<String>,
    pub sample_local_only: Vec<String>,
    pub source_used: String, // "nas" | "local"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRestoreApplyResult {
    pub ok: bool,
    pub slug: String,
    pub revision_no: u64,
    pub target_dir: String,
    pub added_files: usize,
    pub updated_files: usize,
    pub unchanged_files: usize,
    pub removed_files: usize,
    pub downloaded_blobs: usize,
    pub downloaded_bytes: u64,
    pub backup_dir: Option<String>,
    pub message: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HttpUpsertProjectRevisionRequest {
    #[serde(default)]
    slug: Option<String>,
    name: String,
    #[serde(default = "default_project_type")]
    project_type: String,
    #[serde(default = "default_project_status")]
    status: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    local_dir: String,
    #[serde(default)]
    cover_path: String,
    #[serde(default)]
    source_node: String,
    #[serde(default)]
    metadata: Option<serde_json::Value>,
    #[serde(default)]
    changelog: String,
    #[serde(default)]
    expected_revision_no: Option<u64>,
    files: Vec<ProjectFileRefInput>,
    #[serde(default)]
    references: Option<Vec<UpsertProjectReferenceInput>>,
    #[serde(default)]
    branch_name: Option<String>,
    #[serde(default)]
    parent_revision_no: Option<u64>,
    #[serde(default)]
    version_label: Option<String>,
    #[serde(default)]
    is_release: Option<bool>,
    #[serde(default)]
    force_new_revision: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct BlobDownloadBundleRequest {
    hashes: Vec<String>,
    accept_zstd_entries: bool,
}

// -----------------------------------------------------------------------------
// Guards & Error Mapping
// -----------------------------------------------------------------------------

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

struct TransferTaskGuard {
    state: Arc<AppState>,
    id: String,
    cancel_flag: Arc<AtomicBool>,
    cancel_notify: Arc<tokio::sync::Notify>,
    finished: bool,
}

impl TransferTaskGuard {
    fn start_cancellable(
        state: Arc<AppState>,
        kind: &str,
        title: String,
        direction: &str,
        total_bytes: Option<u64>,
        total_items: Option<u64>,
    ) -> Self {
        let id = format!("{kind}:{}", Uuid::new_v4());
        let (task_id, cancel_flag) = state.transfers.start_cancellable_task(
            id,
            kind,
            title,
            direction,
            total_bytes,
            total_items,
            None,
        );
        let cancel_notify = state
            .transfers
            .cancel_notify_for_task(&task_id)
            .unwrap_or_else(|| Arc::new(tokio::sync::Notify::new()));
        Self {
            state,
            id: task_id,
            cancel_flag,
            cancel_notify,
            finished: false,
        }
    }

    fn id(&self) -> &str {
        &self.id
    }

    fn cancel_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel_flag)
    }

    fn cancel_notify(&self) -> Arc<tokio::sync::Notify> {
        Arc::clone(&self.cancel_notify)
    }

    fn finish(&mut self, status: &str, message: impl Into<String>) {
        if !self.finished {
            self.finished = true;
            self.state.transfers.finish_task(&self.id, status, message);
        }
    }
}

impl Drop for TransferTaskGuard {
    fn drop(&mut self) {
        if !self.finished {
            self.finished = true;
            if self.cancel_flag.load(Ordering::SeqCst) {
                self.state
                    .transfers
                    .finish_task(&self.id, "cancelled", "任务已取消");
            } else {
                self.state
                    .transfers
                    .finish_task(&self.id, "failed", "任务异常中止");
            }
        }
    }
}

fn cancelled_error(msg: &str) -> ApiError {
    ApiError::conflict_code("TASK_CANCELLED", msg, None)
}

fn check_cancelled(cancel_flag: &AtomicBool, msg: &str) -> Result<(), ApiError> {
    if cancel_flag.load(Ordering::SeqCst) {
        Err(cancelled_error(msg))
    } else {
        Ok(())
    }
}

async fn await_cancellable<F, T>(
    fut: F,
    cancel_flag: &AtomicBool,
    cancel_notify: &tokio::sync::Notify,
) -> Option<T>
where
    F: std::future::Future<Output = T>,
{
    let notified = cancel_notify.notified();
    tokio::pin!(notified);
    notified.as_mut().enable();
    if cancel_flag.load(Ordering::SeqCst) {
        return None;
    }
    tokio::select! {
        res = fut => Some(res),
        _ = notified => None,
    }
}

fn ensure_not_docker(state: &AppState) -> Result<(), ApiError> {
    if state.runtime_mode() == "docker" {
        return Err(ApiError::forbidden(
            "Docker 服务端模式不支持本机工程打包、快照上传或本地恢复操作，请在桌面客户端执行。",
        ));
    }
    Ok(())
}

fn map_project_error(err: VaultError) -> ApiError {
    match err {
        VaultError::BlobMissing { hash, .. } => {
            let mut extra = serde_json::Map::new();
            extra.insert("blake3Hash".to_string(), serde_json::json!(hash));
            ApiError {
                status: StatusCode::UNPROCESSABLE_ENTITY,
                message: format!("Project references missing blob: {hash}"),
                error_code: Some("BLOB_MISSING"),
                extra: Some(extra),
            }
        }
        VaultError::Conflict(msg) => ApiError::conflict_code("PROJECT_CONFLICT", msg, None),
        other => ApiError::from(other),
    }
}

fn build_project_http_client() -> Result<reqwest::Client, ApiError> {
    reqwest::Client::builder()
        .redirect(same_origin_redirect_policy())
        .connect_timeout(Duration::from_secs(30))
        .tcp_keepalive(Some(Duration::from_secs(30)))
        .build()
        .map_err(|e| ApiError::internal(format!("Failed to build HTTP client: {e}")))
}

fn build_project_download_http_client() -> Result<reqwest::Client, ApiError> {
    reqwest::Client::builder()
        .redirect(same_origin_redirect_policy())
        .connect_timeout(Duration::from_secs(30))
        .read_timeout(Duration::from_secs(180))
        .tcp_keepalive(Some(Duration::from_secs(30)))
        .build()
        .map_err(|e| ApiError::internal(format!("Failed to build HTTP download client: {e}")))
}

async fn run_blocking_project<F, T>(f: F) -> Result<T, ApiError>
where
    F: FnOnce() -> Result<T, ApiError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::internal(format!("Project worker task join error: {e}")))?
}

// -----------------------------------------------------------------------------
// Path Safety, Symlink / Reparse Point Checks & File Filtering
// -----------------------------------------------------------------------------

fn is_symlink_or_reparse_point(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

fn check_ancestors_and_self_no_reparse(path: &Path, label: &str) -> Result<(), ApiError> {
    let mut cur = PathBuf::new();
    for comp in path.components() {
        cur.push(comp.as_os_str());
        if matches!(comp, Component::Prefix(_) | Component::RootDir) {
            continue;
        }
        #[cfg(target_os = "macos")]
        {
            if cur == Path::new("/var") || cur == Path::new("/tmp") {
                continue;
            }
        }
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if is_symlink_or_reparse_point(&meta) {
                    return Err(ApiError::bad_request(format!(
                        "拒绝操作符号链接或重解析点 ({label}): {}",
                        cur.display()
                    )));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => break,
            Err(err) => {
                return Err(ApiError::bad_request(format!(
                    "无法检查路径 ({label}): {}: {err}",
                    cur.display()
                )));
            }
        }
    }
    Ok(())
}

fn validate_safe_dir_path(raw: &str, label: &str) -> Result<PathBuf, ApiError> {
    normalize_and_check_safe_dir_str(raw, label)?;
    let trimmed = raw.trim();
    let path = PathBuf::from(trimmed);
    if !path.is_absolute() {
        return Err(ApiError::bad_request(format!(
            "{label} 必须是绝对路径: {trimmed}"
        )));
    }
    for comp in path.components() {
        match comp {
            Component::CurDir | Component::ParentDir => {
                return Err(ApiError::bad_request(format!(
                    "{label} 不允许包含 '.' 或 '..' 路径分量: {trimmed}"
                )));
            }
            #[cfg(windows)]
            Component::Prefix(p) => {
                use std::path::Prefix;
                if matches!(
                    p.kind(),
                    Prefix::Verbatim(_)
                        | Prefix::VerbatimUNC(_, _)
                        | Prefix::VerbatimDisk(_)
                        | Prefix::DeviceNS(_)
                        | Prefix::UNC(_, _)
                ) {
                    return Err(ApiError::bad_request(format!(
                        "拒绝操作 Verbatim、设备或 UNC 路径 ({label}): {trimmed}"
                    )));
                }
            }
            _ => {}
        }
    }
    check_ancestors_and_self_no_reparse(&path, label)?;
    Ok(path)
}

fn check_no_reparse_under_root(root: &Path, rel_path: &str) -> Result<PathBuf, ApiError> {
    let mut cur = root.to_path_buf();
    for seg in rel_path.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." || seg.contains('\\') || seg.contains(':') {
            return Err(ApiError::bad_request(format!(
                "Invalid relative path component in '{rel_path}'"
            )));
        }
        cur.push(seg);
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if is_symlink_or_reparse_point(&meta) {
                    return Err(ApiError::bad_request(format!(
                        "拒绝穿过符号链接或重解析点: {}",
                        cur.display()
                    )));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(ApiError::internal(format!(
                    "无法检查目标子路径 {}: {err}",
                    cur.display()
                )));
            }
        }
    }
    Ok(cur)
}

fn should_skip_dir_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == ".git" || lower == "__pycache__" || lower.starts_with(BACKUP_DIR_PREFIX)
}

fn should_skip_file_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == ".ds_store" || lower == "thumbs.db" || lower.ends_with(".tmp")
}

fn rel_path_match_key(rel_path: &str) -> String {
    if cfg!(windows) {
        rel_path.to_ascii_lowercase()
    } else {
        rel_path.to_string()
    }
}

fn is_executable_file(path: &Path, meta: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = path;
        (meta.permissions().mode() & 0o111) != 0
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| {
                matches!(
                    e.to_ascii_lowercase().as_str(),
                    "exe" | "bat" | "cmd" | "ps1" | "com"
                )
            })
            .unwrap_or(false)
    }
}

#[derive(Debug)]
struct ScannedProjectFile {
    rel_path: String,
    abs_path: PathBuf,
    raw_size: u64,
    is_executable: bool,
}

fn scan_source_dir_for_pack(
    source_dir: &Path,
    cancel_flag: Option<&AtomicBool>,
) -> Result<Vec<ScannedProjectFile>, ApiError> {
    let meta = fs::symlink_metadata(source_dir).map_err(|e| {
        ApiError::bad_request(format!("无法访问 sourceDir {}: {e}", source_dir.display()))
    })?;
    if is_symlink_or_reparse_point(&meta) {
        return Err(ApiError::bad_request(format!(
            "sourceDir 不允许是符号链接或重解析点: {}",
            source_dir.display()
        )));
    }
    if !meta.is_dir() {
        return Err(ApiError::bad_request(format!(
            "sourceDir 不是目录: {}",
            source_dir.display()
        )));
    }

    let mut stack: Vec<(PathBuf, String)> = vec![(source_dir.to_path_buf(), String::new())];
    let mut files = Vec::new();
    let mut total_bytes: u64 = 0;
    let mut visited_entries: usize = 0;

    while let Some((dir_path, rel_prefix)) = stack.pop() {
        if let Some(flag) = cancel_flag {
            check_cancelled(flag, CANCEL_UPLOAD_MSG)?;
        }
        let entries = fs::read_dir(&dir_path).map_err(|e| {
            ApiError::bad_request(format!("读取目录失败 {}: {e}", dir_path.display()))
        })?;
        for entry_res in entries {
            visited_entries += 1;
            if visited_entries % 64 == 0 {
                if let Some(flag) = cancel_flag {
                    check_cancelled(flag, CANCEL_UPLOAD_MSG)?;
                }
            }
            let entry = entry_res.map_err(|e| {
                ApiError::bad_request(format!("遍历目录项失败 {}: {e}", dir_path.display()))
            })?;
            let name = entry.file_name().to_string_lossy().to_string();
            if name.is_empty() {
                continue;
            }
            let path = entry.path();
            let entry_meta = fs::symlink_metadata(&path).map_err(|e| {
                ApiError::bad_request(format!("读取文件元数据失败 {}: {e}", path.display()))
            })?;

            // Skip auto-ignored names before symlink refusal so unrelated `.git/` or backup entries
            // do not block valid project snapshots.
            if should_skip_dir_name(&name)
                || (!entry_meta.is_dir() && should_skip_file_name(&name))
            {
                continue;
            }
            if is_symlink_or_reparse_point(&entry_meta) {
                return Err(ApiError::bad_request(format!(
                    "拒绝打包符号链接或重解析点: {}",
                    path.display()
                )));
            }

            let rel_path = if rel_prefix.is_empty() {
                name.clone()
            } else {
                format!("{rel_prefix}/{name}")
            };

            if entry_meta.is_dir() {
                stack.push((path, rel_path));
                continue;
            }
            if !entry_meta.is_file() {
                continue;
            }

            let normalized = normalize_rel_path(&rel_path)
                .map_err(|e| ApiError::bad_request(format!("文件名不合法 '{rel_path}': {e}")))?;
            let size = entry_meta.len();
            total_bytes = total_bytes
                .checked_add(size)
                .ok_or_else(|| ApiError::bad_request("工程总大小溢出"))?;
            i64::try_from(total_bytes)
                .map_err(|_| ApiError::bad_request("工程总大小超过 SQLite 范围上限"))?;
            files.push(ScannedProjectFile {
                rel_path: normalized,
                abs_path: path,
                raw_size: size,
                is_executable: is_executable_file(&entry.path(), &entry_meta),
            });
        }
    }

    files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    Ok(files)
}

fn scan_existing_files_for_restore(
    target_dir: &Path,
) -> Result<HashMap<String, (String, PathBuf, u64)>, ApiError> {
    let mut out = HashMap::new();
    if !target_dir.exists() {
        return Ok(out);
    }
    let root_meta = fs::symlink_metadata(target_dir).map_err(|e| {
        ApiError::bad_request(format!("无法读取目标目录 {}: {e}", target_dir.display()))
    })?;
    if is_symlink_or_reparse_point(&root_meta) {
        return Err(ApiError::bad_request(format!(
            "targetDir 不允许是符号链接或重解析点: {}",
            target_dir.display()
        )));
    }
    if !root_meta.is_dir() {
        return Err(ApiError::bad_request(format!(
            "targetDir 不是目录: {}",
            target_dir.display()
        )));
    }

    let mut stack: Vec<(PathBuf, String)> = vec![(target_dir.to_path_buf(), String::new())];
    while let Some((dir_path, rel_prefix)) = stack.pop() {
        let entries = fs::read_dir(&dir_path).map_err(|e| {
            ApiError::bad_request(format!("读取目标目录失败 {}: {e}", dir_path.display()))
        })?;
        for entry_res in entries {
            let entry = entry_res.map_err(|e| {
                ApiError::bad_request(format!("遍历目标目录失败 {}: {e}", dir_path.display()))
            })?;
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if is_symlink_or_reparse_point(&meta) {
                continue;
            }
            if meta.is_dir() {
                if should_skip_dir_name(&name) {
                    continue;
                }
                let rel_path = if rel_prefix.is_empty() {
                    name
                } else {
                    format!("{rel_prefix}/{name}")
                };
                stack.push((path, rel_path));
                continue;
            }
            if !meta.is_file() || should_skip_file_name(&name) {
                continue;
            }
            let rel_path = if rel_prefix.is_empty() {
                name
            } else {
                format!("{rel_prefix}/{name}")
            };
            let key = rel_path_match_key(&rel_path);
            out.insert(key, (rel_path, path, meta.len()));
        }
    }
    Ok(out)
}

// -----------------------------------------------------------------------------
// Shared Vault CRUD Operations (reused by HTTP, IPC, and MCP)
// -----------------------------------------------------------------------------

pub(crate) fn list_projects_sync(
    state: &AppState,
    project_type: Option<&str>,
    status: Option<&str>,
    query: Option<&str>,
    include_deleted: bool,
) -> Result<ProjectListResponse, ApiError> {
    let pt_clean = project_type.map(str::trim).filter(|s| !s.is_empty());
    let st_clean = status.map(str::trim).filter(|s| !s.is_empty());
    if let Some(st) = st_clean {
        if !is_valid_project_status(st) {
            return Err(ApiError::bad_request(format!(
                "Invalid project status '{st}': expected one of {}",
                PROJECT_STATUSES.join(", ")
            )));
        }
    }
    let q_clean = query.map(str::trim).filter(|s| !s.is_empty());
    let engine = state.lock_engine()?;
    let projects = engine
        .list_projects(pt_clean, st_clean, q_clean, include_deleted)
        .map_err(map_project_error)?;
    let total = projects.len();
    Ok(ProjectListResponse { projects, total })
}

pub(crate) fn get_project_sync(
    state: &AppState,
    slug: &str,
    revision_no: Option<u64>,
    include_deleted: bool,
) -> Result<ProjectDetail, ApiError> {
    get_project_with_options_sync(state, slug, revision_no, include_deleted, true, None, None)
}

pub(crate) fn get_project_with_options_sync(
    state: &AppState,
    slug: &str,
    revision_no: Option<u64>,
    include_deleted: bool,
    include_files: bool,
    files_offset: Option<usize>,
    files_limit: Option<usize>,
) -> Result<ProjectDetail, ApiError> {
    let slug_clean = slug.trim();
    if !is_valid_project_slug(slug_clean) {
        return Err(ApiError::bad_request(format!(
            "Invalid project slug '{slug_clean}'"
        )));
    }
    let engine = state.lock_engine()?;
    engine
        .get_project_with_options(
            slug_clean,
            revision_no,
            None,
            include_deleted,
            include_files,
            files_offset,
            files_limit,
        )
        .map_err(map_project_error)
}

pub(crate) fn upsert_project_meta_sync(
    state: &AppState,
    input: UpsertProjectMetaInput,
) -> Result<ProjectDetail, ApiError> {
    let engine = state.lock_engine()?;
    let summary = engine
        .upsert_project_meta(input)
        .map_err(map_project_error)?;
    engine
        .get_project(&summary.slug, None, false)
        .map_err(map_project_error)
}

pub(crate) fn delete_project_sync(
    state: &AppState,
    slug: &str,
) -> Result<DeleteProjectResponse, ApiError> {
    let slug_clean = slug.trim();
    if !is_valid_project_slug(slug_clean) {
        return Err(ApiError::bad_request(format!(
            "Invalid project slug '{slug_clean}'"
        )));
    }
    let engine = state.lock_engine()?;
    let deleted = engine.delete_project(slug_clean).map_err(map_project_error)?;
    if !deleted {
        return Err(ApiError::not_found(format!(
            "Project not found: {slug_clean}"
        )));
    }
    Ok(DeleteProjectResponse {
        ok: true,
        slug: slug_clean.to_string(),
    })
}

pub(crate) fn upsert_project_reference_sync(
    state: &AppState,
    slug: &str,
    mut input: UpsertProjectReferenceInput,
) -> Result<UpsertProjectReferenceResponse, ApiError> {
    let slug_clean = slug.trim();
    if !is_valid_project_slug(slug_clean) {
        return Err(ApiError::bad_request(format!(
            "Invalid project slug '{slug_clean}'"
        )));
    }
    let body_slug = input.project_slug.trim();
    if !body_slug.is_empty() && body_slug != slug_clean {
        return Err(ApiError::bad_request(format!(
            "Reference projectSlug '{body_slug}' does not match path slug '{slug_clean}'"
        )));
    }
    input.project_slug = slug_clean.to_string();

    let engine = state.lock_engine()?;
    let reference = engine
        .upsert_project_reference(input)
        .map_err(map_project_error)?;
    let project = engine
        .get_project(slug_clean, None, false)
        .map_err(map_project_error)?;
    Ok(UpsertProjectReferenceResponse {
        ok: true,
        reference,
        project,
    })
}

pub(crate) fn delete_project_reference_sync(
    state: &AppState,
    slug: &str,
    ref_id: &str,
) -> Result<DeleteProjectReferenceResponse, ApiError> {
    let slug_clean = slug.trim();
    if !is_valid_project_slug(slug_clean) {
        return Err(ApiError::bad_request(format!(
            "Invalid project slug '{slug_clean}'"
        )));
    }
    let id_clean = ref_id.trim();
    if id_clean.is_empty() {
        return Err(ApiError::bad_request("Reference id must not be empty"));
    }
    let engine = state.lock_engine()?;
    let deleted = engine
        .delete_project_reference(slug_clean, id_clean)
        .map_err(map_project_error)?;
    if !deleted {
        return Err(ApiError::not_found(format!(
            "Project reference '{id_clean}' not found in project '{slug_clean}'"
        )));
    }
    Ok(DeleteProjectReferenceResponse {
        ok: true,
        slug: slug_clean.to_string(),
        ref_id: id_clean.to_string(),
    })
}

pub(crate) fn check_project_dependencies_sync(
    state: &AppState,
    slug: &str,
) -> Result<ProjectDependencyReport, ApiError> {
    let slug_clean = slug.trim();
    if !is_valid_project_slug(slug_clean) {
        return Err(ApiError::bad_request(format!(
            "Invalid project slug '{slug_clean}'"
        )));
    }
    let engine = state.lock_engine()?;
    engine
        .check_project_dependencies(slug_clean)
        .map_err(map_project_error)
}

pub(crate) fn compare_project_revisions_sync(
    state: &AppState,
    slug: &str,
    from_rev_no: u64,
    to_rev_no: u64,
) -> Result<ProjectRevisionDiff, ApiError> {
    let slug_clean = slug.trim();
    if !is_valid_project_slug(slug_clean) {
        return Err(ApiError::bad_request(format!(
            "Invalid project slug '{slug_clean}'"
        )));
    }
    let engine = state.lock_engine()?;
    engine
        .compare_project_revisions(slug_clean, from_rev_no, to_rev_no)
        .map_err(map_project_error)
}

pub(crate) fn create_project_ref_sync(
    state: &AppState,
    slug: &str,
    input: CreateProjectRefInput,
) -> Result<ProjectDetail, ApiError> {
    let slug_clean = slug.trim();
    if !is_valid_project_slug(slug_clean) {
        return Err(ApiError::bad_request(format!(
            "Invalid project slug '{slug_clean}'"
        )));
    }
    let engine = state.lock_engine()?;
    engine
        .create_project_ref(slug_clean, input)
        .map_err(map_project_error)
}

pub(crate) fn delete_project_ref_sync(
    state: &AppState,
    slug: &str,
    kind: &str,
    name: &str,
) -> Result<ProjectDetail, ApiError> {
    let slug_clean = slug.trim();
    if !is_valid_project_slug(slug_clean) {
        return Err(ApiError::bad_request(format!(
            "Invalid project slug '{slug_clean}'"
        )));
    }
    let engine = state.lock_engine()?;
    engine
        .delete_project_ref(slug_clean, kind, name)
        .map_err(map_project_error)
}

pub(crate) fn switch_project_branch_sync(
    state: &AppState,
    slug: &str,
    branch_name: &str,
) -> Result<ProjectDetail, ApiError> {
    let slug_clean = slug.trim();
    if !is_valid_project_slug(slug_clean) {
        return Err(ApiError::bad_request(format!(
            "Invalid project slug '{slug_clean}'"
        )));
    }
    let engine = state.lock_engine()?;
    engine
        .switch_project_branch(slug_clean, branch_name)
        .map_err(map_project_error)
}

pub(crate) fn update_project_revision_sync(
    state: &AppState,
    slug: &str,
    rev_no: u64,
    input: UpdateProjectRevisionInput,
) -> Result<ProjectDetail, ApiError> {
    let slug_clean = slug.trim();
    if !is_valid_project_slug(slug_clean) {
        return Err(ApiError::bad_request(format!(
            "Invalid project slug '{slug_clean}'"
        )));
    }
    let engine = state.lock_engine()?;
    engine
        .update_project_revision(slug_clean, rev_no, input)
        .map_err(map_project_error)
}

pub(crate) fn rollback_project_revision_sync(
    state: &AppState,
    slug: &str,
    mut input: RollbackProjectRevisionInput,
) -> Result<ProjectDetail, ApiError> {
    let slug_clean = slug.trim();
    if !is_valid_project_slug(slug_clean) {
        return Err(ApiError::bad_request(format!(
            "Invalid project slug '{slug_clean}'"
        )));
    }
    let needs_node = input
        .source_node
        .as_deref()
        .map(str::trim)
        .map(str::is_empty)
        .unwrap_or(true);
    if needs_node {
        // Resolve local node label BEFORE acquiring engine mutex to avoid self-deadlock.
        let (_, _, local_node) = resolve_remote_tool_endpoint(state);
        input.source_node = Some(local_node);
    }
    let engine = state.lock_engine()?;
    engine
        .rollback_project_revision(slug_clean, input)
        .map_err(map_project_error)
}

pub(crate) fn prune_project_revisions_sync(
    state: &AppState,
    slug: &str,
    input: PruneProjectRevisionsInput,
) -> Result<PruneProjectRevisionsResult, ApiError> {
    let slug_clean = slug.trim();
    if !is_valid_project_slug(slug_clean) {
        return Err(ApiError::bad_request(format!(
            "Invalid project slug '{slug_clean}'"
        )));
    }
    let engine = state.lock_engine()?;
    engine
        .prune_project_revisions(slug_clean, input)
        .map_err(map_project_error)
}

// -----------------------------------------------------------------------------
// Remote HTTP Helpers (Unified Auth + Same-Origin Redirect Guard)
// -----------------------------------------------------------------------------

async fn fetch_remote_project(
    client: &reqwest::Client,
    base_url: &str,
    auth: &RemoteAuthHeaders,
    slug: &str,
    revision_no: Option<u64>,
) -> Result<(Option<ProjectDetail>, Option<String>), ApiError> {
    let mut url = format!("{base_url}/api/v2/projects/{slug}");
    if let Some(rev) = revision_no {
        url.push_str(&format!("?revisionNo={rev}"));
    }
    let resp = apply_remote_auth(client.get(&url), auth).send().await;
    let resp = match resp {
        Ok(r) => r,
        Err(e) => return Ok((None, Some(format!("连接远端 NAS 失败: {e}")))),
    };
    let status = resp.status();
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let final_url = resp.url().as_str().to_string();
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| ApiError::internal(format!("读取远端响应失败: {e}")))?;
    let preview = preview_utf8(&bytes, 1024);
    if let Some(cf_err) =
        detect_cloudflare_access_block(status.as_u16(), &content_type, &final_url, &preview)
    {
        return Ok((None, Some(cf_err)));
    }
    if status == reqwest::StatusCode::NOT_FOUND {
        return Ok((None, Some(format!("远端 NAS 未找到工程 '{slug}'"))));
    }
    if !status.is_success() {
        return Ok((
            None,
            Some(format!(
                "远端 GET /api/v2/projects/{slug} 失败 (HTTP {}): {}",
                status.as_u16(),
                preview
            )),
        ));
    }
    let detail: ProjectDetail = serde_json::from_slice(&bytes)
        .map_err(|e| ApiError::internal(format!("解析远端工程响应失败: {e}")))?;
    Ok((Some(detail), None))
}

async fn resolve_project_for_restore(
    state: &Arc<AppState>,
    slug: &str,
    revision_no: Option<u64>,
    source_mode: &str,
) -> Result<(ProjectDetail, String, String, RemoteAuthHeaders), ApiError> {
    let (base_url, auth, _node) = resolve_remote_tool_endpoint(state);
    let mode = source_mode.trim().to_ascii_lowercase();
    let mode = if mode.is_empty() { "auto" } else { mode.as_str() };
    if !matches!(mode, "auto" | "nas" | "local") {
        return Err(ApiError::bad_request(format!(
            "Invalid restore source '{mode}' (expected auto|nas|local)"
        )));
    }

    if mode == "local" {
        let st = Arc::clone(state);
        let slug_owned = slug.to_string();
        let detail = run_blocking_project(move || {
            get_project_sync(&st, &slug_owned, revision_no, false)
        })
        .await?;
        return Ok((detail, "local".to_string(), base_url, auth));
    }

    if mode == "nas" {
        if base_url.is_empty() {
            return Err(ApiError::bad_request(
                "未配置 NAS 远端地址，无法从 NAS 拉取工程快照。",
            ));
        }
        let client = build_project_download_http_client()?;
        let (detail_opt, err_opt) =
            fetch_remote_project(&client, &base_url, &auth, slug, revision_no).await?;
        let detail = detail_opt.ok_or_else(|| {
            ApiError::not_found(err_opt.unwrap_or_else(|| "远端工程不存在".to_string()))
        })?;
        return Ok((detail, "nas".to_string(), base_url, auth));
    }

    // "auto": prefer NAS when configured, fall back cleanly to local cache.
    let mut remote_err: Option<String> = None;
    if !base_url.is_empty() {
        if let Ok(client) = build_project_download_http_client() {
            match fetch_remote_project(&client, &base_url, &auth, slug, revision_no).await {
                Ok((Some(detail), _)) => {
                    return Ok((detail, "nas".to_string(), base_url, auth));
                }
                Ok((None, err)) => {
                    remote_err = err;
                }
                Err(e) => {
                    remote_err = Some(e.message);
                }
            }
        }
    }
    let st = Arc::clone(state);
    let slug_owned = slug.to_string();
    match run_blocking_project(move || get_project_sync(&st, &slug_owned, revision_no, false)).await
    {
        Ok(detail) => Ok((detail, "local".to_string(), base_url, auth)),
        Err(local_err) => {
            if let Some(re) = remote_err {
                Err(ApiError::not_found(format!(
                    "未能获取工程 '{slug}'（远端: {re}；本机: {}）",
                    local_err.message
                )))
            } else {
                Err(local_err)
            }
        }
    }
}

enum PushNasError {
    Cancelled,
    Failed(String),
}

struct PushNasOutcome {
    uploaded_blobs: usize,
    skipped_blobs: usize,
    uploaded_bytes: u64,
    packed_archive_bytes: u64,
    packed_batch_count: usize,
    remote_project: Option<ProjectDetail>,
}

fn ref_record_to_input(r: ProjectReferenceRecord) -> UpsertProjectReferenceInput {
    UpsertProjectReferenceInput {
        id: Some(r.id),
        project_slug: r.project_slug,
        ref_kind: r.ref_kind,
        role_label: r.role_label,
        target_type: r.target_type,
        target_id: r.target_id,
        target_commit_id: r.target_commit_id,
        target_branch: r.target_branch,
        display_name: r.display_name,
        notes: r.notes,
        required: r.required,
    }
}

fn merge_remote_and_local_refs(
    remote_refs: Vec<ProjectReferenceRecord>,
    local_refs: Vec<UpsertProjectReferenceInput>,
) -> Vec<UpsertProjectReferenceInput> {
    let mut merged: Vec<UpsertProjectReferenceInput> =
        remote_refs.into_iter().map(ref_record_to_input).collect();
    let mut id_positions: HashMap<String, usize> = merged
        .iter()
        .enumerate()
        .filter_map(|(idx, r)| r.id.clone().map(|id| (id, idx)))
        .collect();
    for local in local_refs {
        if let Some(ref lid) = local.id {
            if let Some(&pos) = id_positions.get(lid) {
                merged[pos] = local;
                continue;
            }
            id_positions.insert(lid.clone(), merged.len());
        }
        merged.push(local);
    }
    merged
}

fn estimate_missing_wire_sizes(state: &AppState, items: &[(String, u64)]) -> HashMap<String, u64> {
    let mut map = HashMap::with_capacity(items.len());
    let cas = state.cas_snapshot().ok();
    for (hash, raw_size) in items {
        let est = cas
            .as_ref()
            .and_then(|c| c.locate_existing_blob(hash).ok().flatten())
            .map(|(_, _, stored_size)| stored_size)
            .unwrap_or(*raw_size);
        map.insert(hash.clone(), est);
    }
    map
}

enum UploadBlobSource {
    DiskFile(File),
    StreamReader(vault_core::ArchivedStreamReader),
}

impl Read for UploadBlobSource {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::DiskFile(f) => f.read(buf),
            Self::StreamReader(r) => r.read(buf),
        }
    }
}

struct TempZipFileReader {
    file: File,
    _guard: TempFileGuard,
}

impl Read for TempZipFileReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.file.read(buf)
    }
}

#[allow(clippy::too_many_arguments)]
async fn push_single_blob_to_nas(
    state: &Arc<AppState>,
    client: &reqwest::Client,
    base_url: &str,
    auth: &RemoteAuthHeaders,
    hash: &str,
    raw_size: u64,
    est_wire_size: u64,
    task_id: &str,
    cancel_flag: &AtomicBool,
    cancel_notify: &tokio::sync::Notify,
) -> Result<u64, PushNasError> {
    if cancel_flag.load(Ordering::SeqCst) {
        return Err(PushNasError::Cancelled);
    }
    let h_read = hash.to_string();
    let st_read = Arc::clone(state);
    let (reader, wire_len, is_zstd) =
        tokio::task::spawn_blocking(move || -> Result<(UploadBlobSource, u64, bool), String> {
            let _io = st_read.acquire_storage_read().map_err(|e| e.message)?;
            st_read.pin_cas_hashes([h_read.as_str()]);
            let cas = st_read.cas_snapshot().map_err(|e| e.message)?;
            if let Some((path, comp, stored_size)) =
                cas.locate_existing_blob(&h_read).map_err(|e| e.to_string())?
            {
                let file = File::open(&path)
                    .map_err(|e| format!("打开本地 CAS 块文件失败 ({}): {e}", path.display()))?;
                let actual_len = file.metadata().map(|m| m.len()).unwrap_or(stored_size);
                return Ok((
                    UploadBlobSource::DiskFile(file),
                    actual_len,
                    comp == CompressionKind::Zstd,
                ));
            }
            let handle = st_read.open_blob_handle(&h_read).map_err(|e| e.message)?;
            let wire_len = handle.raw_size;
            let stream_reader = handle.open_stream_reader().map_err(|e| e.to_string())?;
            Ok((UploadBlobSource::StreamReader(stream_reader), wire_len, false))
        })
        .await
        .map_err(|e| PushNasError::Failed(format!("打开本地 CAS 块失败: {e}")))?
        .map_err(PushNasError::Failed)?;

    if cancel_flag.load(Ordering::SeqCst) {
        return Err(PushNasError::Cancelled);
    }

    if wire_len != est_wire_size {
        state
            .transfers
            .adjust_task_total_bytes(task_id, wire_size_delta(wire_len, est_wire_size));
    }
    let reported_raw = if raw_size > 0 { raw_size } else { wire_len };
    let mut req_builder = client
        .put(format!("{base_url}/api/blobs/{hash}"))
        .header("Content-Type", "application/octet-stream");
    if is_zstd {
        req_builder = req_builder
            .header("X-Vault-Codec", "zstd")
            .header("X-Vault-Raw-Size", reported_raw.to_string());
    }
    let (stream_req, _sent_wire) = crate::transfer_telemetry::with_counting_upload_reader_tracked(
        apply_remote_auth(req_builder, auth),
        reader,
        wire_len,
        Arc::clone(&state.transfers),
        Some(task_id.to_string()),
    );
    let resp = await_cancellable(stream_req.send(), cancel_flag, cancel_notify)
        .await
        .ok_or(PushNasError::Cancelled)?
        .map_err(|e| PushNasError::Failed(format!("上传文件块 {hash} 失败: {e}")))?;

    let status = resp.status();
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let final_url = resp.url().as_str().to_string();
    let bytes = await_cancellable(resp.bytes(), cancel_flag, cancel_notify)
        .await
        .ok_or(PushNasError::Cancelled)?
        .map_err(|e| PushNasError::Failed(format!("读取上传响应失败: {e}")))?;
    let preview = preview_utf8(&bytes, 1024);
    if let Some(cf_err) =
        detect_cloudflare_access_block(status.as_u16(), &content_type, &final_url, &preview)
    {
        return Err(PushNasError::Failed(cf_err));
    }
    if !status.is_success() {
        return Err(PushNasError::Failed(format!(
            "NAS PUT /api/blobs/{hash} 失败 (HTTP {}): {}",
            status.as_u16(),
            preview
        )));
    }
    Ok(wire_len)
}

#[allow(clippy::too_many_arguments)]
async fn push_blobs_concurrent_fallback(
    state: &Arc<AppState>,
    client: &reqwest::Client,
    base_url: &str,
    auth: &RemoteAuthHeaders,
    hashes: Vec<String>,
    unique_map: &HashMap<String, (u64, String)>,
    est_wire_map: &HashMap<String, u64>,
    task_id: &str,
    total_missing_count: usize,
    completed_so_far: &mut usize,
    uploaded_bytes: &mut u64,
    cancel_flag: &Arc<AtomicBool>,
    cancel_notify: &Arc<tokio::sync::Notify>,
) -> Result<(), PushNasError> {
    if hashes.is_empty() {
        return Ok(());
    }
    let sem = Arc::new(tokio::sync::Semaphore::new(PROJECT_UPLOAD_FALLBACK_CONCURRENCY));
    let mut join_set = tokio::task::JoinSet::new();

    for hash in hashes {
        if cancel_flag.load(Ordering::SeqCst) {
            join_set.abort_all();
            return Err(PushNasError::Cancelled);
        }
        let (raw_size, label) = unique_map
            .get(&hash)
            .cloned()
            .unwrap_or((0, hash.clone()));
        let est_wire_size = est_wire_map.get(&hash).copied().unwrap_or(raw_size);
        // Serialize single files > 64 MiB by acquiring all concurrency permits to cap peak RAM.
        let permits_needed = if raw_size > PROJECT_UPLOAD_SINGLE_STREAM_THRESHOLD {
            PROJECT_UPLOAD_FALLBACK_CONCURRENCY as u32
        } else {
            1
        };
        let permit = await_cancellable(
            Arc::clone(&sem).acquire_many_owned(permits_needed),
            cancel_flag,
            cancel_notify,
        )
        .await
        .ok_or_else(|| {
            join_set.abort_all();
            PushNasError::Cancelled
        })?
        .map_err(|_| PushNasError::Cancelled)?;

        let st = Arc::clone(state);
        let cli = client.clone();
        let burl = base_url.to_string();
        let a = auth.clone();
        let tid = task_id.to_string();
        let cf = Arc::clone(cancel_flag);
        let cn = Arc::clone(cancel_notify);

        join_set.spawn(async move {
            let _permit = permit;
            let res = push_single_blob_to_nas(
                &st,
                &cli,
                &burl,
                &a,
                &hash,
                raw_size,
                est_wire_size,
                &tid,
                &cf,
                &cn,
            )
            .await;
            (label, res)
        });
    }

    let mut first_err: Option<PushNasError> = None;
    while let Some(joined) = await_cancellable(join_set.join_next(), cancel_flag, cancel_notify).await
    {
        let Some(res) = joined else {
            break;
        };
        match res {
            Ok((label, Ok(wire_len))) => {
                *completed_so_far += 1;
                *uploaded_bytes = uploaded_bytes.saturating_add(wire_len);
                let prog =
                    0.45 + 0.45 * (*completed_so_far as f64 / total_missing_count.max(1) as f64);
                state.transfers.update_task(
                    task_id,
                    Some("uploading"),
                    Some(&format!(
                        "正在上传 {}/{} · {}",
                        *completed_so_far, total_missing_count, label
                    )),
                    Some(prog),
                    None,
                    None,
                    Some(*completed_so_far as u64),
                    None,
                );
            }
            Ok((_, Err(PushNasError::Cancelled))) => {
                join_set.abort_all();
                return Err(PushNasError::Cancelled);
            }
            Ok((_, Err(err))) => {
                if first_err.is_none() {
                    first_err = Some(err);
                    join_set.abort_all();
                }
            }
            Err(join_err) => {
                if !join_err.is_cancelled() && first_err.is_none() {
                    first_err = Some(PushNasError::Failed(format!("并发上传任务异常: {join_err}")));
                    join_set.abort_all();
                }
            }
        }
    }

    if cancel_flag.load(Ordering::SeqCst) {
        join_set.abort_all();
        return Err(PushNasError::Cancelled);
    }
    if let Some(err) = first_err {
        return Err(err);
    }
    Ok(())
}

fn build_packed_upload_zip(
    state: &Arc<AppState>,
    batch_hashes: &[String],
    cancel_flag: &AtomicBool,
) -> Result<(TempZipFileReader, u64, bool), PushNasError> {
    let io_read = state
        .acquire_storage_read()
        .map_err(|e| PushNasError::Failed(e.message))?;
    let cas = state
        .cas_snapshot()
        .map_err(|e| PushNasError::Failed(e.message))?;
    let staging_dir = cas.staging_dir();
    fs::create_dir_all(&staging_dir)
        .map_err(|e| PushNasError::Failed(format!("创建打包临时目录失败: {e}")))?;

    let tmp_path = staging_dir.join(format!(".tmp-project-push-batch-{}.zip", Uuid::new_v4()));
    let tmp_guard = TempFileGuard(tmp_path.clone());

    let out_file = File::create(&tmp_path)
        .map_err(|e| PushNasError::Failed(format!("创建打包临时 ZIP 失败: {e}")))?;
    let mut zip = ZipWriter::new(BufWriter::with_capacity(128 * 1024, out_file));
    let mut has_zstd_entry = false;

    for (idx, hash) in batch_hashes.iter().enumerate() {
        if idx % 16 == 0 && cancel_flag.load(Ordering::SeqCst) {
            return Err(PushNasError::Cancelled);
        }
        let handle = state.open_blob_handle(hash).map_err(|e| {
            PushNasError::Failed(format!("打开本地 CAS 块 {hash} 失败: {}", e.message))
        })?;
        let emitted_zstd =
            crate::http_server::write_blob_handle_to_zip(&mut zip, &cas, hash, &handle, true)
                .map_err(|e| {
                    PushNasError::Failed(format!("写入压缩包条目失败 ({hash}): {}", e.message))
                })?;
        has_zstd_entry |= emitted_zstd;
    }

    let mut writer = zip
        .finish()
        .map_err(|e| PushNasError::Failed(format!("完成压缩包写入失败: {e}")))?;
    writer
        .flush()
        .map_err(|e| PushNasError::Failed(format!("刷新压缩包缓冲失败: {e}")))?;
    drop(writer);
    drop(io_read);

    if cancel_flag.load(Ordering::SeqCst) {
        return Err(PushNasError::Cancelled);
    }

    let read_file = File::open(&tmp_path)
        .map_err(|e| PushNasError::Failed(format!("读取打包临时 ZIP 失败: {e}")))?;
    let zip_len = read_file
        .metadata()
        .map_err(|e| PushNasError::Failed(format!("获取打包临时 ZIP 大小失败: {e}")))?
        .len();
    if zip_len > PROJECT_UPLOAD_BUNDLE_BODY_LIMIT as u64 {
        return Err(PushNasError::Failed(format!(
            "单批压缩包超过 128 MiB 上限 ({zip_len} bytes)"
        )));
    }
    Ok((
        TempZipFileReader {
            file: read_file,
            _guard: tmp_guard,
        },
        zip_len,
        has_zstd_entry,
    ))
}

struct AbortOnDrop(Option<tokio::task::JoinHandle<()>>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            handle.abort();
        }
    }
}

const UPLOAD_PIN_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(180);

async fn push_project_to_remote_nas(
    state: &Arc<AppState>,
    base_url: &str,
    auth: &RemoteAuthHeaders,
    input: &UpsertProjectRevisionInput,
    task_id: &str,
    cancel_flag: &Arc<AtomicBool>,
    cancel_notify: &Arc<tokio::sync::Notify>,
) -> Result<PushNasOutcome, PushNasError> {
    if cancel_flag.load(Ordering::SeqCst) {
        return Err(PushNasError::Cancelled);
    }
    let client = build_project_http_client().map_err(|e| PushNasError::Failed(e.message))?;

    let mut unique_map: HashMap<String, (u64, String)> = HashMap::new();
    for f in &input.files {
        unique_map
            .entry(f.blake3_hash.to_ascii_lowercase())
            .or_insert_with(|| (f.raw_size, f.rel_path.clone()));
    }
    let mut all_hashes: Vec<String> = unique_map.keys().cloned().collect();
    all_hashes.sort();
    // Immediately pin all project hashes and refresh every 3 minutes for the entire Phase 3 push
    // so multi-hour multi-GB uploads cannot lose local staged blobs/chunks to GC.
    let _pin_heartbeat = if !all_hashes.is_empty() {
        state.pin_cas_hashes(all_hashes.iter().map(String::as_str));
        let st_pin = Arc::clone(state);
        let pin_hashes = Arc::new(all_hashes.clone());
        let handle = tokio::spawn(async move {
            let mut interval = tokio::time::interval(UPLOAD_PIN_HEARTBEAT_INTERVAL);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            interval.tick().await;
            loop {
                interval.tick().await;
                let st_inner = Arc::clone(&st_pin);
                let hashes_inner = Arc::clone(&pin_hashes);
                let _ = tokio::task::spawn_blocking(move || {
                    st_inner.pin_cas_hashes(hashes_inner.iter().map(String::as_str));
                })
                .await;
            }
        });
        AbortOnDrop(Some(handle))
    } else {
        AbortOnDrop(None)
    };
    let mut missing_hashes: Vec<String> = Vec::new();

    for chunk in all_hashes.chunks(BLOB_CHECK_BATCH_SIZE) {
        if cancel_flag.load(Ordering::SeqCst) {
            return Err(PushNasError::Cancelled);
        }
        let req_body = BlobCheckRequest {
            hashes: chunk.to_vec(),
        };
        let resp = await_cancellable(
            apply_remote_auth(
                client
                    .post(format!("{base_url}/api/blobs/check"))
                    .timeout(Duration::from_secs(60))
                    .json(&req_body),
                auth,
            )
            .send(),
            cancel_flag,
            cancel_notify,
        )
        .await
        .ok_or(PushNasError::Cancelled)?
        .map_err(|e| PushNasError::Failed(format!("检查 NAS 已有块失败: {e}")))?;

        let status = resp.status();
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let final_url = resp.url().as_str().to_string();
        let bytes = await_cancellable(resp.bytes(), cancel_flag, cancel_notify)
            .await
            .ok_or(PushNasError::Cancelled)?
            .map_err(|e| PushNasError::Failed(format!("读取 /api/blobs/check 响应失败: {e}")))?;
        let preview = preview_utf8(&bytes, 1024);
        if let Some(cf_err) =
            detect_cloudflare_access_block(status.as_u16(), &content_type, &final_url, &preview)
        {
            return Err(PushNasError::Failed(cf_err));
        }
        if !status.is_success() {
            return Err(PushNasError::Failed(format!(
                "NAS /api/blobs/check 失败 (HTTP {}): {}",
                status.as_u16(),
                preview
            )));
        }
        let check: BlobCheckResponse = serde_json::from_slice(&bytes)
            .map_err(|e| PushNasError::Failed(format!("解析 /api/blobs/check 响应失败: {e}")))?;
        for h in check.missing {
            let clean = h.trim().to_ascii_lowercase();
            if !clean.is_empty() {
                missing_hashes.push(clean);
            }
        }
    }

    let skipped_blobs = all_hashes.len().saturating_sub(missing_hashes.len());
    let est_wire_map: HashMap<String, u64> = if missing_hashes.is_empty() {
        HashMap::new()
    } else {
        let st_est = Arc::clone(state);
        let items: Vec<(String, u64)> = missing_hashes
            .iter()
            .map(|h| (h.clone(), unique_map.get(h).map(|(sz, _)| *sz).unwrap_or(0)))
            .collect();
        tokio::task::spawn_blocking(move || estimate_missing_wire_sizes(&st_est, &items))
            .await
            .map_err(|e| PushNasError::Failed(format!("估算待上传字节数异常: {e}")))?
    };
    let total_est_wire_bytes: u64 = missing_hashes
        .iter()
        .map(|h| est_wire_map.get(h).copied().unwrap_or(0))
        .sum();
    let total_missing_count = missing_hashes.len();
    state.transfers.update_task(
        task_id,
        Some("uploading"),
        Some(&format!(
            "待增量上传 {total_missing_count} 个新文件块（跳过 {skipped_blobs} 个已存在块）"
        )),
        Some(if missing_hashes.is_empty() { 0.9 } else { 0.45 }),
        Some(0),
        Some(Some(total_est_wire_bytes)),
        Some(0),
        Some(Some(total_missing_count as u64)),
    );

    // Partition missing blobs: single entries > 32 MiB stream directly via PUT /api/blobs/:hash
    // to match /api/blobs/upload-bundle's per-entry limit; everything else packs into
    // zero-recompress .zst Stored / Deflated(1) batches (<= 48 MiB raw, <= 1024 files).
    let mut single_large_hashes: Vec<String> = Vec::new();
    let mut pack_batches: Vec<Vec<String>> = Vec::new();
    let mut cur_batch: Vec<String> = Vec::new();
    let mut cur_batch_raw: u64 = 0;

    for hash in missing_hashes {
        let raw_size = unique_map.get(&hash).map(|(sz, _)| *sz).unwrap_or(0);
        if raw_size > PROJECT_UPLOAD_BUNDLE_MAX_SINGLE_ENTRY_BYTES {
            single_large_hashes.push(hash);
            continue;
        }
        if !cur_batch.is_empty()
            && (cur_batch.len() >= PROJECT_UPLOAD_BATCH_MAX_FILES
                || cur_batch_raw.saturating_add(raw_size) > PROJECT_UPLOAD_BATCH_MAX_RAW_BYTES)
        {
            pack_batches.push(std::mem::take(&mut cur_batch));
            cur_batch_raw = 0;
        }
        cur_batch_raw = cur_batch_raw.saturating_add(raw_size);
        cur_batch.push(hash);
    }
    if !cur_batch.is_empty() {
        pack_batches.push(cur_batch);
    }

    let mut uploaded_blobs = 0usize;
    let mut uploaded_bytes = 0u64;
    let mut packed_archive_bytes = 0u64;
    let mut packed_batch_count = 0usize;
    let mut fallback_hashes: Vec<String> = Vec::new();
    let total_batches = pack_batches.len();

    for (batch_idx, batch_hashes) in pack_batches.into_iter().enumerate() {
        if cancel_flag.load(Ordering::SeqCst) {
            return Err(PushNasError::Cancelled);
        }
        if !fallback_hashes.is_empty() {
            fallback_hashes.extend(batch_hashes);
            continue;
        }

        let batch_count = batch_hashes.len();
        state.transfers.update_task(
            task_id,
            Some("packing"),
            Some(&format!(
                "正在打包压缩第 {}/{} 批（{batch_count} 个文件）...",
                batch_idx + 1,
                total_batches
            )),
            None,
            None,
            None,
            Some(uploaded_blobs as u64),
            None,
        );

        let st_zip = Arc::clone(state);
        let bh_zip = batch_hashes.clone();
        let cf_zip = Arc::clone(cancel_flag);
        let (zip_reader, zip_len, has_zstd_entry) =
            tokio::task::spawn_blocking(move || build_packed_upload_zip(&st_zip, &bh_zip, &cf_zip))
                .await
                .map_err(|e| PushNasError::Failed(format!("打包线程异常: {e}")))??;

        if cancel_flag.load(Ordering::SeqCst) {
            return Err(PushNasError::Cancelled);
        }

        let batch_est_wire: u64 = batch_hashes
            .iter()
            .map(|h| est_wire_map.get(h).copied().unwrap_or(0))
            .sum();
        state
            .transfers
            .adjust_task_total_bytes(task_id, wire_size_delta(zip_len, batch_est_wire));

        state.transfers.update_task(
            task_id,
            Some("uploading"),
            Some(&format!(
                "正在上传压缩包第 {}/{} 批（{batch_count} 个文件）...",
                batch_idx + 1,
                total_batches
            )),
            None,
            None,
            None,
            Some(uploaded_blobs as u64),
            None,
        );

        let (req_builder, sent_wire) =
            crate::transfer_telemetry::with_counting_upload_reader_tracked(
                apply_remote_auth(
                    client
                        .post(format!("{base_url}/api/blobs/upload-bundle"))
                        .header("Content-Type", "application/zip"),
                    auth,
                ),
                zip_reader,
                zip_len,
                Arc::clone(&state.transfers),
                Some(task_id.to_string()),
            );
        let resp = await_cancellable(req_builder.send(), cancel_flag, cancel_notify)
            .await
            .ok_or(PushNasError::Cancelled)?
            .map_err(|e| PushNasError::Failed(format!("上传工程压缩包失败: {e}")))?;

        let status = resp.status();
        if status == reqwest::StatusCode::NOT_FOUND
            || status == reqwest::StatusCode::METHOD_NOT_ALLOWED
            || status == reqwest::StatusCode::PAYLOAD_TOO_LARGE
        {
            drop(resp);
            let actual_sent = sent_wire.load(Ordering::Relaxed);
            state.transfers.adjust_task_total_bytes(
                task_id,
                wire_size_delta(batch_est_wire.saturating_add(actual_sent), zip_len),
            );
            fallback_hashes.extend(batch_hashes);
            continue;
        }

        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let final_url = resp.url().as_str().to_string();
        let bytes = await_cancellable(resp.bytes(), cancel_flag, cancel_notify)
            .await
            .ok_or(PushNasError::Cancelled)?
            .map_err(|e| PushNasError::Failed(format!("读取 upload-bundle 响应失败: {e}")))?;
        let preview = preview_utf8(&bytes, 1024);
        if let Some(cf_err) =
            detect_cloudflare_access_block(status.as_u16(), &content_type, &final_url, &preview)
        {
            return Err(PushNasError::Failed(cf_err));
        }
        if !status.is_success() {
            let is_legacy_zst_reject = has_zstd_entry
                && status == reqwest::StatusCode::BAD_REQUEST
                && preview.contains(".zst")
                && (preview.contains("Invalid blob hash entry name")
                    || preview.contains("Invalid blake3 hash entry name"));
            if is_legacy_zst_reject {
                let actual_sent = sent_wire.load(Ordering::Relaxed);
                state.transfers.adjust_task_total_bytes(
                    task_id,
                    wire_size_delta(batch_est_wire.saturating_add(actual_sent), zip_len),
                );
                fallback_hashes.extend(batch_hashes);
                continue;
            }
            return Err(PushNasError::Failed(format!(
                "NAS POST /api/blobs/upload-bundle 失败 (HTTP {}): {}",
                status.as_u16(),
                preview
            )));
        }

        packed_archive_bytes = packed_archive_bytes.saturating_add(zip_len);
        packed_batch_count += 1;
        uploaded_blobs += batch_count;
        uploaded_bytes = uploaded_bytes.saturating_add(zip_len);
        let prog = 0.45 + 0.45 * (uploaded_blobs as f64 / total_missing_count.max(1) as f64);
        state.transfers.update_task(
            task_id,
            Some("uploading"),
            Some(&format!(
                "已上传压缩包第 {}/{} 批（{uploaded_blobs}/{total_missing_count} 个文件块）",
                batch_idx + 1,
                total_batches
            )),
            Some(prog),
            None,
            None,
            Some(uploaded_blobs as u64),
            None,
        );
    }

    fallback_hashes.extend(single_large_hashes);
    if !fallback_hashes.is_empty() {
        push_blobs_concurrent_fallback(
            state,
            &client,
            base_url,
            auth,
            fallback_hashes,
            &unique_map,
            &est_wire_map,
            task_id,
            total_missing_count,
            &mut uploaded_blobs,
            &mut uploaded_bytes,
            cancel_flag,
            cancel_notify,
        )
        .await?;
    }

    if cancel_flag.load(Ordering::SeqCst) {
        return Err(PushNasError::Cancelled);
    }

    state.transfers.update_task(
        task_id,
        Some("committing"),
        Some("正在提交工程快照与引用清单到 NAS..."),
        Some(0.95),
        None,
        None,
        None,
        None,
    );
    let resp = await_cancellable(
        apply_remote_auth(
            client
                .put(format!("{base_url}/api/v2/projects/{}", input.slug))
                .json(input),
            auth,
        )
        .send(),
        cancel_flag,
        cancel_notify,
    )
    .await
    .ok_or(PushNasError::Cancelled)?
    .map_err(|e| PushNasError::Failed(format!("提交工程清单到 NAS 失败: {e}")))?;
    let status = resp.status();
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let final_url = resp.url().as_str().to_string();
    let bytes = await_cancellable(resp.bytes(), cancel_flag, cancel_notify)
        .await
        .ok_or(PushNasError::Cancelled)?
        .map_err(|e| PushNasError::Failed(format!("读取 NAS 清单提交响应失败: {e}")))?;
    let preview = preview_utf8(&bytes, 1024);
    if let Some(cf_err) =
        detect_cloudflare_access_block(status.as_u16(), &content_type, &final_url, &preview)
    {
        return Err(PushNasError::Failed(cf_err));
    }
    if !status.is_success() {
        return Err(PushNasError::Failed(format!(
            "NAS PUT /api/v2/projects/{} 失败 (HTTP {}): {}",
            input.slug,
            status.as_u16(),
            preview
        )));
    }

    let remote_project: Option<ProjectDetail> = serde_json::from_slice(&bytes).ok();

    Ok(PushNasOutcome {
        uploaded_blobs,
        skipped_blobs,
        uploaded_bytes,
        packed_archive_bytes,
        packed_batch_count,
        remote_project,
    })
}

fn extract_verified_project_bundle_zip(
    state: &Arc<AppState>,
    zip_path: &Path,
    expected_sizes: &HashMap<String, u64>,
    cancel_flag: &AtomicBool,
) -> Result<(Vec<String>, u64), ApiError> {
    let staging_dir = state.cas_snapshot()?.staging_dir();
    fs::create_dir_all(&staging_dir)
        .map_err(|e| ApiError::internal(format!("创建解压临时目录失败: {e}")))?;

    let file = File::open(zip_path)
        .map_err(|e| ApiError::internal(format!("打开下载压缩包失败: {e}")))?;
    let mut archive = ZipArchive::new(BufReader::with_capacity(PROJECT_STREAM_IO_BUF_SIZE, file))
        .map_err(|e| ApiError::bad_request(format!("下载的工程压缩包格式无效: {e}")))?;

    let mut remaining_expected: HashMap<String, u64> = expected_sizes
        .iter()
        .map(|(h, sz)| (h.to_ascii_lowercase(), *sz))
        .collect();
    let mut extracted_hashes = Vec::new();
    let mut total_extracted: u64 = 0;
    let mut total_decompressed: u64 = 0;
    let mut total_verified_bytes: u64 = 0;

    for i in 0..archive.len() {
        check_cancelled(cancel_flag, CANCEL_RESTORE_MSG)?;
        if remaining_expected.is_empty() {
            break;
        }
        let remaining_budget =
            PROJECT_DOWNLOAD_BUNDLE_MAX_UNCOMPRESSED_BYTES.saturating_sub(total_extracted);
        if remaining_budget == 0 {
            break;
        }

        let entry = match archive.by_index(i) {
            Ok(e) => e,
            Err(_) => continue,
        };
        if entry.is_dir() {
            continue;
        }
        let Some((name, is_zstd)) =
            crate::http_server::parse_bundle_entry_hash(entry.name(), false)
        else {
            continue;
        };
        let Some(expected_raw_size) = remaining_expected.remove(&name) else {
            continue;
        };

        let max_entry_wire = if is_zstd {
            expected_raw_size
                .saturating_add(1024)
                .min(PROJECT_DOWNLOAD_BUNDLE_MAX_ENTRY_BYTES)
        } else {
            expected_raw_size.min(PROJECT_DOWNLOAD_BUNDLE_MAX_ENTRY_BYTES)
        };
        let read_limit = remaining_budget.min(max_entry_wire).saturating_add(1);
        let part_path = staging_dir.join(format!(".tmp-project-dl-part-{}.part", Uuid::new_v4()));
        let _part_guard = TempFileGuard(part_path.clone());

        let mut limited = entry.take(read_limit);
        let mut entry_written: u64 = 0;
        let mut buf = [0u8; PROJECT_STREAM_IO_BUF_SIZE];
        let mut exceeded = false;
        {
            let part_file = File::create(&part_path)
                .map_err(|e| ApiError::internal(format!("创建解压临时文件失败: {e}")))?;
            let mut writer = BufWriter::with_capacity(PROJECT_STREAM_IO_BUF_SIZE, part_file);
            let mut chunk_idx = 0usize;
            loop {
                if chunk_idx % 16 == 0 {
                    check_cancelled(cancel_flag, CANCEL_RESTORE_MSG)?;
                }
                chunk_idx += 1;
                let n = match limited.read(&mut buf) {
                    Ok(n) => n,
                    Err(_) => {
                        exceeded = true;
                        break;
                    }
                };
                if n == 0 {
                    break;
                }
                entry_written = entry_written.saturating_add(n as u64);
                total_extracted = total_extracted.saturating_add(n as u64);
                if entry_written > max_entry_wire
                    || entry_written > PROJECT_DOWNLOAD_BUNDLE_MAX_ENTRY_BYTES
                    || total_extracted > PROJECT_DOWNLOAD_BUNDLE_MAX_UNCOMPRESSED_BYTES
                {
                    exceeded = true;
                    break;
                }
                writer
                    .write_all(&buf[..n])
                    .map_err(|e| ApiError::internal(format!("写入解压临时文件失败: {e}")))?;
            }
            writer
                .flush()
                .map_err(|e| ApiError::internal(format!("刷新解压临时文件失败: {e}")))?;
        }

        if exceeded || (!is_zstd && entry_written != expected_raw_size) {
            if total_extracted >= PROJECT_DOWNLOAD_BUNDLE_MAX_UNCOMPRESSED_BYTES {
                break;
            }
            continue;
        }

        let remaining_decompressed =
            PROJECT_DOWNLOAD_BUNDLE_MAX_UNCOMPRESSED_BYTES.saturating_sub(total_decompressed);
        let zstd_max_raw = if is_zstd {
            Some(
                remaining_decompressed
                    .min(expected_raw_size)
                    .min(PROJECT_DOWNLOAD_BUNDLE_MAX_ENTRY_BYTES),
            )
        } else {
            Some(expected_raw_size.min(PROJECT_DOWNLOAD_BUNDLE_MAX_ENTRY_BYTES))
        };

        // Fail-closed BLAKE3 & raw-size verification into CAS + SQLite index.
        if let Ok(put_res) = state.put_verified_blob_file_with_codec_capped(
            &name,
            &part_path,
            is_zstd,
            Some(expected_raw_size),
            zstd_max_raw,
        ) {
            total_decompressed = total_decompressed.saturating_add(put_res.raw_size);
            extracted_hashes.push(name);
            total_verified_bytes = total_verified_bytes.saturating_add(expected_raw_size);
        }

        if total_extracted >= PROJECT_DOWNLOAD_BUNDLE_MAX_UNCOMPRESSED_BYTES
            || total_decompressed >= PROJECT_DOWNLOAD_BUNDLE_MAX_UNCOMPRESSED_BYTES
        {
            break;
        }
    }

    Ok((extracted_hashes, total_verified_bytes))
}

#[allow(clippy::too_many_arguments)]
async fn download_project_bundle_batch(
    state: &Arc<AppState>,
    client: &reqwest::Client,
    base_url: &str,
    auth: &RemoteAuthHeaders,
    batch: &[(String, u64)],
    task_id: &str,
    cancel_flag: &Arc<AtomicBool>,
    cancel_notify: &Arc<tokio::sync::Notify>,
) -> Result<(Option<HashSet<String>>, u64, bool), ApiError> {
    if base_url.trim().is_empty() {
        return Err(ApiError::bad_request(
            "本地缺少工程文件块，且未配置远端 NAS 地址。",
        ));
    }
    check_cancelled(cancel_flag, CANCEL_RESTORE_MSG)?;

    let req_body = BlobDownloadBundleRequest {
        hashes: batch.iter().map(|(h, _)| h.clone()).collect(),
        accept_zstd_entries: true,
    };
    let mut resp = await_cancellable(
        apply_remote_auth(
            client
                .post(format!("{base_url}/api/blobs/download-bundle"))
                .header(crate::http_server::ACCEPT_ZSTD_BUNDLE_HEADER, "1")
                .json(&req_body),
            auth,
        )
        .send(),
        cancel_flag,
        cancel_notify,
    )
    .await
    .ok_or_else(|| cancelled_error(CANCEL_RESTORE_MSG))?
    .map_err(|e| ApiError::internal(format!("从 NAS 批量下载工程压缩包失败: {e}")))?;

    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND
        || status == reqwest::StatusCode::METHOD_NOT_ALLOWED
    {
        return Ok((None, 0, true));
    }
    if !status.is_success() {
        return Ok((None, 0, false));
    }

    let final_url = resp.url().as_str().to_string();
    if crate::sync_client::is_cf_access_url(&final_url) {
        return Err(ApiError::cf_access_required(
            "请求被 Cloudflare Access 拦截，请检查 CF-Access 服务令牌配置。",
        ));
    }
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();

    let staging_dir = {
        let st = Arc::clone(state);
        run_blocking_project(move || Ok(st.cas_snapshot()?.staging_dir())).await?
    };
    let tmp_path = staging_dir.join(format!(".tmp-project-dl-bundle-{}.zip", Uuid::new_v4()));
    let tmp_guard = Arc::new(TempFileGuard(tmp_path.clone()));

    let mut first_chunk_opt: Option<axum::body::Bytes> = None;
    if content_type.to_ascii_lowercase().contains("text/html") {
        if let Some(first) = await_cancellable(resp.chunk(), cancel_flag, cancel_notify)
            .await
            .ok_or_else(|| cancelled_error(CANCEL_RESTORE_MSG))?
            .map_err(|e| ApiError::internal(format!("读取压缩包首包失败: {e}")))?
        {
            let preview = preview_utf8(&first, 1024);
            if let Some(cf_err) = detect_cloudflare_access_block(
                status.as_u16(),
                &content_type,
                &final_url,
                &preview,
            ) {
                return Err(ApiError::cf_access_required(cf_err));
            }
            if !first.is_empty() {
                first_chunk_opt = Some(first);
            }
        }
    }

    let (tx, mut rx) = tokio::sync::mpsc::channel::<axum::body::Bytes>(4);
    let writer_path = tmp_path.clone();
    let writer_guard = Arc::clone(&tmp_guard);
    let writer_task = tokio::task::spawn_blocking(move || -> Result<(), ApiError> {
        let _guard = writer_guard;
        if let Some(parent) = writer_path.parent() {
            fs::create_dir_all(parent).map_err(|e| ApiError::internal(e.to_string()))?;
        }
        let file = File::create(&writer_path)
            .map_err(|e| ApiError::internal(format!("创建下载压缩包临时文件失败: {e}")))?;
        let mut writer = BufWriter::with_capacity(128 * 1024, file);
        while let Some(chunk) = rx.blocking_recv() {
            writer
                .write_all(&chunk)
                .map_err(|e| ApiError::internal(format!("写入下载压缩包临时文件失败: {e}")))?;
        }
        writer
            .flush()
            .map_err(|e| ApiError::internal(format!("刷新下载压缩包临时文件失败: {e}")))?;
        Ok(())
    });

    let mut wire_bytes = 0u64;
    let mut stream_err: Option<ApiError> = None;
    if let Some(first) = first_chunk_opt {
        let len = first.len() as u64;
        wire_bytes = wire_bytes.saturating_add(len);
        if wire_bytes > PROJECT_DOWNLOAD_BUNDLE_MAX_WIRE_BYTES {
            stream_err = Some(ApiError::bad_request("下载的工程压缩包超出大小上限"));
        } else {
            state.transfers.record_task_download_bytes(task_id, len);
            let _ = tx.send(first).await;
        }
    }
    if stream_err.is_none() {
        loop {
            if cancel_flag.load(Ordering::SeqCst) {
                stream_err = Some(cancelled_error(CANCEL_RESTORE_MSG));
                break;
            }
            let next = match await_cancellable(resp.chunk(), cancel_flag, cancel_notify).await {
                Some(Ok(chunk)) => chunk,
                Some(Err(err)) => {
                    stream_err = Some(ApiError::internal(format!("下载工程压缩包中断: {err}")));
                    break;
                }
                None => {
                    stream_err = Some(cancelled_error(CANCEL_RESTORE_MSG));
                    break;
                }
            };
            let Some(chunk) = next else {
                break;
            };
            if !chunk.is_empty() {
                let len = chunk.len() as u64;
                wire_bytes = wire_bytes.saturating_add(len);
                if wire_bytes > PROJECT_DOWNLOAD_BUNDLE_MAX_WIRE_BYTES {
                    stream_err = Some(ApiError::bad_request("下载的工程压缩包超出大小上限"));
                    break;
                }
                state.transfers.record_task_download_bytes(task_id, len);
                if tx.send(chunk).await.is_err() {
                    break;
                }
            }
        }
    }
    drop(tx);
    let writer_res = writer_task
        .await
        .map_err(|e| ApiError::internal(format!("压缩包下载写入线程异常: {e}")))?;
    if let Some(err) = stream_err {
        return Err(err);
    }
    writer_res?;

    let expected_sizes: HashMap<String, u64> = batch.iter().cloned().collect();
    let st_ex = Arc::clone(state);
    let zip_path = tmp_path.clone();
    let cf_ex = Arc::clone(cancel_flag);
    let extract_guard = Arc::clone(&tmp_guard);
    let extract_res = run_blocking_project(move || {
        let _guard = extract_guard;
        extract_verified_project_bundle_zip(&st_ex, &zip_path, &expected_sizes, &cf_ex)
    })
    .await;

    match extract_res {
        Ok((hashes, _verified_bytes)) => Ok((Some(hashes.into_iter().collect()), wire_bytes, false)),
        Err(e) if e.error_code == Some("TASK_CANCELLED") => Err(e),
        Err(_) => Ok((None, 0, false)),
    }
}

#[allow(clippy::too_many_arguments)]
async fn download_remote_blob_into_cas(
    state: &Arc<AppState>,
    client: &reqwest::Client,
    base_url: &str,
    auth: &RemoteAuthHeaders,
    hash: &str,
    expected_raw_size: u64,
    task_id: &str,
    cancel_flag: &AtomicBool,
    cancel_notify: &tokio::sync::Notify,
) -> Result<u64, ApiError> {
    if base_url.trim().is_empty() {
        return Err(ApiError::bad_request(format!(
            "本地缺少文件块 {hash}，且未配置远端 NAS 地址。"
        )));
    }
    check_cancelled(cancel_flag, CANCEL_RESTORE_MSG)?;
    let staging_dir = {
        let st = Arc::clone(state);
        run_blocking_project(move || Ok(st.cas_snapshot()?.staging_dir())).await?
    };
    let tmp_path = staging_dir.join(format!(".tmp-project-dl-{}.part", Uuid::new_v4()));
    let tmp_guard = Arc::new(TempFileGuard(tmp_path.clone()));

    let mut resp = await_cancellable(
        apply_remote_auth(client.get(format!("{base_url}/api/blobs/{hash}")), auth).send(),
        cancel_flag,
        cancel_notify,
    )
    .await
    .ok_or_else(|| cancelled_error(CANCEL_RESTORE_MSG))?
    .map_err(|e| ApiError::internal(format!("从 NAS 下载文件块 {hash} 失败: {e}")))?;

    let status = resp.status();
    if !status.is_success() {
        let text = resp.text().await.unwrap_or_default();
        return Err(ApiError::internal(format!(
            "NAS GET /api/blobs/{hash} 失败 (HTTP {}): {text}",
            status.as_u16()
        )));
    }
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let final_url = resp.url().as_str().to_string();
    if crate::sync_client::is_cf_access_url(&final_url) {
        return Err(ApiError::cf_access_required(
            "请求被 Cloudflare Access 拦截，请检查 CF-Access 服务令牌配置。",
        ));
    }

    let mut first_chunk_opt: Option<axum::body::Bytes> = None;
    if content_type.to_ascii_lowercase().contains("text/html") {
        match await_cancellable(resp.chunk(), cancel_flag, cancel_notify).await {
            Some(Ok(Some(first))) => {
                let preview = preview_utf8(&first, 1024);
                if let Some(cf_err) = detect_cloudflare_access_block(
                    status.as_u16(),
                    &content_type,
                    &final_url,
                    &preview,
                ) {
                    return Err(ApiError::cf_access_required(cf_err));
                }
                if !first.is_empty() {
                    first_chunk_opt = Some(first);
                }
            }
            Some(Ok(None)) => {}
            Some(Err(err)) => {
                return Err(ApiError::internal(format!(
                    "下载文件块 {hash} 首包读取失败: {err}"
                )));
            }
            None => return Err(cancelled_error(CANCEL_RESTORE_MSG)),
        }
    }

    let (tx, mut rx) = tokio::sync::mpsc::channel::<axum::body::Bytes>(4);
    let writer_path = tmp_path.clone();
    let writer_guard = Arc::clone(&tmp_guard);
    let writer_task = tokio::task::spawn_blocking(move || -> Result<(), ApiError> {
        let _guard = writer_guard;
        if let Some(parent) = writer_path.parent() {
            fs::create_dir_all(parent).map_err(|e| ApiError::internal(e.to_string()))?;
        }
        let file = File::create(&writer_path)
            .map_err(|e| ApiError::internal(format!("创建下载临时文件失败: {e}")))?;
        let mut writer = BufWriter::with_capacity(128 * 1024, file);
        while let Some(chunk) = rx.blocking_recv() {
            writer
                .write_all(&chunk)
                .map_err(|e| ApiError::internal(format!("写入下载临时文件失败: {e}")))?;
        }
        writer
            .flush()
            .map_err(|e| ApiError::internal(format!("刷新下载临时文件失败: {e}")))?;
        Ok(())
    });

    let mut downloaded = 0u64;
    let mut stream_err: Option<ApiError> = None;
    if let Some(first) = first_chunk_opt {
        let len = first.len() as u64;
        downloaded = downloaded.saturating_add(len);
        if downloaded > expected_raw_size {
            stream_err = Some(ApiError::bad_request(format!(
                "远端文件块 {hash} 体积超出清单声明 ({downloaded} > {expected_raw_size})"
            )));
        } else {
            state.transfers.record_task_download_bytes(task_id, len);
            let _ = tx.send(first).await;
        }
    }
    if stream_err.is_none() {
        loop {
            if cancel_flag.load(Ordering::SeqCst) {
                stream_err = Some(cancelled_error(CANCEL_RESTORE_MSG));
                break;
            }
            match await_cancellable(resp.chunk(), cancel_flag, cancel_notify).await {
                Some(Ok(Some(chunk))) => {
                    if !chunk.is_empty() {
                        let len = chunk.len() as u64;
                        downloaded = downloaded.saturating_add(len);
                        if downloaded > expected_raw_size {
                            stream_err = Some(ApiError::bad_request(format!(
                                "远端文件块 {hash} 体积超出清单声明 ({downloaded} > {expected_raw_size})"
                            )));
                            break;
                        }
                        state.transfers.record_task_download_bytes(task_id, len);
                        if tx.send(chunk).await.is_err() {
                            break;
                        }
                    }
                }
                Some(Ok(None)) => break,
                Some(Err(err)) => {
                    stream_err = Some(ApiError::internal(format!(
                        "下载文件块 {hash} 中断: {err}"
                    )));
                    break;
                }
                None => {
                    stream_err = Some(cancelled_error(CANCEL_RESTORE_MSG));
                    break;
                }
            }
        }
    }
    drop(tx);
    let writer_res = writer_task
        .await
        .map_err(|e| ApiError::internal(format!("下载写入线程异常: {e}")))?;
    if let Some(err) = stream_err {
        return Err(err);
    }
    writer_res?;

    check_cancelled(cancel_flag, CANCEL_RESTORE_MSG)?;

    let st_put = Arc::clone(state);
    let hash_owned = hash.to_string();
    let verify_path = tmp_path.clone();
    let verify_guard = Arc::clone(&tmp_guard);
    run_blocking_project(move || {
        let _guard = verify_guard;
        st_put
            .put_verified_blob_file_with_codec_capped(
                &hash_owned,
                &verify_path,
                false,
                Some(expected_raw_size),
                Some(expected_raw_size),
            )
            .map(|_| ())
    })
    .await?;

    Ok(downloaded)
}

// -----------------------------------------------------------------------------
// Pack & Incremental NAS Upload
// -----------------------------------------------------------------------------

pub async fn pack_and_upload_project(
    state: Arc<AppState>,
    req: PackUploadProjectRequest,
) -> Result<PackUploadProjectResult, ApiError> {
    ensure_not_docker(&state)?;

    let slug = req.slug.trim().to_string();
    if !is_valid_project_slug(&slug) {
        return Err(ApiError::bad_request(format!(
            "Invalid project slug '{slug}': must be 1..=64 ASCII chars matching ^[a-z0-9][a-z0-9._-]*$ with no '..'"
        )));
    }
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err(ApiError::bad_request("工程名称 (name) 不能为空"));
    }
    let project_type = req
        .project_type
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("general")
        .to_string();
    if project_type.chars().count() > 64 || project_type.chars().any(|c| c.is_control()) {
        return Err(ApiError::bad_request(format!(
            "Invalid projectType '{project_type}': must be 1..=64 non-control chars"
        )));
    }
    let status = req
        .status
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("in_progress")
        .to_string();
    if !is_valid_project_status(&status) {
        return Err(ApiError::bad_request(format!(
            "Invalid project status '{status}': expected one of {}",
            PROJECT_STATUSES.join(", ")
        )));
    }
    let source_dir = validate_safe_dir_path(&req.source_dir, "sourceDir")?;
    let source_dir_str = req.source_dir.trim().to_string();
    let changelog = req.changelog.unwrap_or_default().trim().to_string();
    let push_to_nas = req.push_to_nas.unwrap_or(true);
    let branch_name_clean = req
        .branch_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    if let Some(ref b) = branch_name_clean {
        if !is_valid_project_ref_name(b) {
            return Err(ApiError::bad_request(format!(
                "Invalid branchName '{b}': must be 1..=64 ASCII chars matching ^[A-Za-z0-9][A-Za-z0-9._/-]*$, no '..', no '//', and cannot end with '.' or '/'"
            )));
        }
    }
    let version_label_clean = req
        .version_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    if let Some(ref lbl) = version_label_clean {
        if lbl.chars().count() > 64 || lbl.chars().any(|c| c.is_control()) {
            return Err(ApiError::bad_request(format!(
                "Invalid versionLabel '{lbl}': must be <= 64 non-control chars"
            )));
        }
    }
    let requested_parent_rev_no = req.parent_revision_no;
    // Never pass Some(false) on pack/upload so no-op re-uploads cannot strip an existing release flag;
    // new revisions still default to false in vault-core and explicit unrelease belongs in PATCH /revisions/:rev_no.
    let requested_is_release = req.is_release.filter(|&v| v);
    let force_new_revision = req.force_new_revision.unwrap_or(false);

    let (base_url, auth, node_label) = resolve_remote_tool_endpoint(&state);

    let mut task_guard = TransferTaskGuard::start_cancellable(
        Arc::clone(&state),
        "project_upload",
        format!("打包工程：{name}"),
        "upload",
        None,
        None,
    );
    let task_id = task_guard.id().to_string();
    let cancel_flag = task_guard.cancel_flag();
    let cancel_notify = task_guard.cancel_notify();
    state.transfers.update_task(
        &task_id,
        Some("scanning"),
        Some("正在扫描本机工程目录..."),
        Some(-1.0),
        None,
        None,
        None,
        None,
    );

    // Inspect existing local project before staging so we preserve revision info, metadata, and refs.
    let (previous_revision_no, existing_meta, local_refs, effective_target_branch): (
        Option<u64>,
        Option<(String, Vec<String>, String)>,
        Vec<UpsertProjectReferenceInput>,
        String,
    ) = {
        let st_prev = Arc::clone(&state);
        let slug_prev = slug.clone();
        let req_branch_prev = branch_name_clean.clone();
        run_blocking_project(move || {
            let engine = st_prev.lock_engine()?;
            match engine.get_project(&slug_prev, None, false) {
                Ok(detail) => {
                    let target_branch = req_branch_prev
                        .clone()
                        .unwrap_or_else(|| detail.project.active_branch.clone());
                    let branch_prev_rev = detail
                        .refs
                        .iter()
                        .find(|r| r.kind == "branch" && r.name == target_branch)
                        .map(|r| r.target_revision_no);
                    let prev_rev = branch_prev_rev.unwrap_or(detail.project.current_revision_no);
                    let meta = (
                        detail.project.description,
                        detail.project.tags,
                        detail.project.cover_path,
                    );
                    let refs = detail
                        .references
                        .into_iter()
                        .map(ref_record_to_input)
                        .collect();
                    Ok((Some(prev_rev), Some(meta), refs, target_branch))
                }
                Err(VaultError::NotFound(_)) => Ok((
                    None,
                    None,
                    Vec::new(),
                    req_branch_prev.unwrap_or_else(|| vault_core::DEFAULT_BRANCH.to_string()),
                )),
                Err(e) => Err(map_project_error(e)),
            }
        })
        .await?
    };
    let is_update = previous_revision_no.is_some();
    let description = match req.description {
        Some(d) => d.trim().to_string(),
        None => existing_meta
            .as_ref()
            .map(|m| m.0.clone())
            .unwrap_or_default(),
    };
    let tags = match req.tags {
        Some(t) => t,
        None => existing_meta
            .as_ref()
            .map(|m| m.1.clone())
            .unwrap_or_default(),
    };
    let cover_path = match req.cover_path {
        Some(c) => c.trim().to_string(),
        None => existing_meta
            .as_ref()
            .map(|m| m.2.clone())
            .unwrap_or_default(),
    };

    // Phase 1 & 2: Scan + stage into local CAS + ensure_blob_present (NO revision committed yet).
    let st_pack = Arc::clone(&state);
    let slug_c = slug.clone();
    let name_c = name.clone();
    let pt_c = project_type.clone();
    let st_c = status.clone();
    let desc_c = description.clone();
    let tags_c = tags.clone();
    let cover_c = cover_path.clone();
    let changelog_c = changelog.clone();
    let node_c = node_label.clone();
    let tid_c = task_id.clone();
    let cf_pack = Arc::clone(&cancel_flag);
    let source_dir_meta = source_dir_str.clone();
    // Always transmit the resolved effective target branch to both local SQLite and NAS so
    // omitted `branchName` never diverges when PC and NAS have different `activeBranch`.
    let branch_c = Some(effective_target_branch.clone());
    let label_c = version_label_clean.clone();

    let stage_res = run_blocking_project(move || {
        check_cancelled(&cf_pack, CANCEL_UPLOAD_MSG)?;
        let scanned = scan_source_dir_for_pack(&source_dir, Some(&cf_pack))?;
        if scanned.is_empty() {
            return Err(ApiError::bad_request(
                "所选工程目录下没有可入库的文件。",
            ));
        }

        let total_files = scanned.len() as u64;
        let total_bytes: u64 = scanned
            .iter()
            .try_fold(0u64, |acc, f| acc.checked_add(f.raw_size))
            .ok_or_else(|| ApiError::bad_request("工程总大小溢出"))?;
        i64::try_from(total_bytes)
            .map_err(|_| ApiError::bad_request("工程总大小超过 SQLite 范围上限"))?;
        st_pack.transfers.update_task(
            &tid_c,
            Some("hashing"),
            Some(&format!("正在写入本地 CAS（0/{total_files}）...")),
            Some(0.05),
            Some(0),
            Some(Some(total_bytes)),
            Some(0),
            Some(Some(total_files)),
        );

        let _io_read = st_pack.acquire_storage_read()?;
        let cas = st_pack.cas_snapshot()?;
        let mut staged_blobs = Vec::with_capacity(scanned.len());
        let mut pending_pins: Vec<String> = Vec::with_capacity(PROJECT_PIN_BATCH_SIZE);
        let mut file_refs: Vec<ProjectFileRefInput> = Vec::with_capacity(scanned.len());
        let mut processed_bytes = 0u64;

        for (idx, item) in scanned.into_iter().enumerate() {
            check_cancelled(&cf_pack, CANCEL_UPLOAD_MSG)?;
            let info = cas.put_file(&item.abs_path).map_err(ApiError::from)?;
            pending_pins.push(info.blake3_hash.clone());
            if pending_pins.len() >= PROJECT_PIN_BATCH_SIZE {
                st_pack.pin_cas_hashes(pending_pins.iter().map(String::as_str));
                pending_pins.clear();
            }
            processed_bytes = processed_bytes.saturating_add(item.raw_size);
            let file_role = classify_project_file_role(&item.rel_path).to_string();
            file_refs.push(ProjectFileRefInput {
                rel_path: item.rel_path,
                blake3_hash: info.blake3_hash.clone(),
                raw_size: info.raw_size,
                file_role: Some(file_role),
                is_executable: item.is_executable,
            });
            staged_blobs.push(info);
            if idx % 16 == 15 || idx + 1 == total_files as usize {
                let prog = 0.05 + 0.35 * ((idx + 1) as f64 / total_files.max(1) as f64);
                st_pack.transfers.update_task(
                    &tid_c,
                    Some("hashing"),
                    Some(&format!("正在写入本地 CAS（{}/{total_files}）...", idx + 1)),
                    Some(prog),
                    Some(processed_bytes),
                    None,
                    Some((idx + 1) as u64),
                    None,
                );
            }
        }
        if !pending_pins.is_empty() {
            st_pack.pin_cas_hashes(pending_pins.iter().map(String::as_str));
        }

        let input = UpsertProjectRevisionInput {
            slug: slug_c,
            name: name_c,
            project_type: pt_c,
            status: st_c,
            description: desc_c,
            tags: tags_c,
            local_dir: source_dir_meta,
            cover_path: cover_c,
            source_node: node_c,
            metadata: None,
            changelog: changelog_c,
            expected_revision_no: None,
            files: file_refs,
            references: None,
            branch_name: branch_c,
            parent_revision_no: requested_parent_rev_no,
            version_label: label_c,
            is_release: requested_is_release,
            force_new_revision,
        };

        check_cancelled(&cf_pack, CANCEL_UPLOAD_MSG)?;
        let blob_items: Vec<(String, u64, u64, CompressionKind)> = staged_blobs
            .into_iter()
            .map(|blob| (blob.blake3_hash, blob.raw_size, blob.stored_size, blob.compression))
            .collect();
        let engine = st_pack.lock_engine()?;
        engine.db().ensure_blobs_present_batch(&blob_items)?;
        Ok(input)
    })
    .await;

    let mut local_input = match stage_res {
        Ok(input) => input,
        Err(err) if err.error_code == Some("TASK_CANCELLED") => {
            task_guard.finish("cancelled", err.message.clone());
            return Err(err);
        }
        Err(err) => {
            task_guard.finish("failed", err.message.clone());
            return Err(err);
        }
    };

    // Phase 3: Optional packed incremental push to remote NAS (never wiping NAS references!).
    let mut remote_synced = false;
    let mut remote_error: Option<String> = None;
    let mut uploaded_blobs = 0usize;
    let mut skipped_blobs = 0usize;
    let mut uploaded_bytes = 0u64;
    let mut packed_archive_bytes = 0u64;
    let mut packed_batch_count = 0usize;

    if push_to_nas && !base_url.trim().is_empty() {
        if cancel_flag.load(Ordering::SeqCst) {
            task_guard.finish("cancelled", CANCEL_UPLOAD_MSG);
            return Err(cancelled_error(CANCEL_UPLOAD_MSG));
        }
        state.transfers.update_task(
            &task_id,
            Some("checking_remote"),
            Some("正在对比 NAS 已有文件块..."),
            Some(0.42),
            None,
            None,
            None,
            None,
        );
        let mut remote_input = local_input.clone();
        // Do NOT blindly forward a local `parentRevisionNo` that may not exist on NAS;
        // let NAS resolve parent from its own branch head / active HEAD for safe multi-PC sync.
        remote_input.parent_revision_no = None;
        // Keep `references = None` when local has no references so NAS references added via
        // Web UI / CLI / MCP are never wiped on subsequent packs. When local has references,
        // merge them with remote references by `id` (preserving remote-only refs).
        if !local_refs.is_empty() {
            let mut merged_refs = local_refs;
            if let Ok(client) = build_project_download_http_client() {
                match await_cancellable(
                    fetch_remote_project(&client, &base_url, &auth, &slug, None),
                    &cancel_flag,
                    &cancel_notify,
                )
                .await
                {
                    None => {
                        task_guard.finish("cancelled", CANCEL_UPLOAD_MSG);
                        return Err(cancelled_error(CANCEL_UPLOAD_MSG));
                    }
                    Some(Ok((Some(remote_detail), _))) => {
                        merged_refs =
                            merge_remote_and_local_refs(remote_detail.references, merged_refs);
                    }
                    Some(_) => {}
                }
            }
            remote_input.references = Some(merged_refs);
        } else {
            remote_input.references = None;
        }

        match push_project_to_remote_nas(
            &state,
            &base_url,
            &auth,
            &remote_input,
            &task_id,
            &cancel_flag,
            &cancel_notify,
        )
        .await
        {
            Ok(outcome) => {
                remote_synced = true;
                uploaded_blobs = outcome.uploaded_blobs;
                skipped_blobs = outcome.skipped_blobs;
                uploaded_bytes = outcome.uploaded_bytes;
                packed_archive_bytes = outcome.packed_archive_bytes;
                packed_batch_count = outcome.packed_batch_count;
                if let Some(remote_detail) = outcome.remote_project {
                    local_input.references = Some(
                        remote_detail
                            .references
                            .into_iter()
                            .map(ref_record_to_input)
                            .collect(),
                    );
                }
            }
            Err(PushNasError::Cancelled) => {
                task_guard.finish("cancelled", CANCEL_UPLOAD_MSG);
                return Err(cancelled_error(CANCEL_UPLOAD_MSG));
            }
            Err(PushNasError::Failed(err_msg)) => {
                tracing::warn!(
                    "Project '{slug}' NAS push failed (committing local copy): {err_msg}"
                );
                remote_error = Some(err_msg);
            }
        }
    }

    // Phase 4: Commit revision locally ONLY if not cancelled.
    if cancel_flag.load(Ordering::SeqCst) {
        task_guard.finish("cancelled", CANCEL_UPLOAD_MSG);
        return Err(cancelled_error(CANCEL_UPLOAD_MSG));
    }
    let st_commit = Arc::clone(&state);
    let cf_commit = Arc::clone(&cancel_flag);
    let local_project = match run_blocking_project(move || {
        check_cancelled(&cf_commit, CANCEL_UPLOAD_MSG)?;
        let engine = st_commit.lock_engine()?;
        engine
            .upsert_project_revision(local_input)
            .map_err(map_project_error)
    })
    .await
    {
        Ok(detail) => detail,
        Err(err) if err.error_code == Some("TASK_CANCELLED") => {
            task_guard.finish("cancelled", err.message.clone());
            return Err(err);
        }
        Err(err) => {
            task_guard.finish("failed", err.message.clone());
            return Err(err);
        }
    };

    let rev_no = local_project.project.current_revision_no;
    let file_count = local_project.project.file_count;
    let branch_suffix = if effective_target_branch != vault_core::DEFAULT_BRANCH {
        format!(" [{effective_target_branch}]")
    } else {
        String::new()
    };
    let action_label = if let Some(prev) = previous_revision_no {
        if prev > 0 && rev_no > prev {
            format!("已更新工程 {slug}{branch_suffix} r{prev} → r{rev_no}")
        } else {
            format!("已入库工程 {slug}{branch_suffix} r{rev_no}")
        }
    } else {
        format!("已入库工程 {slug}{branch_suffix} r{rev_no}")
    };
    let message = if remote_synced {
        if packed_batch_count > 0 {
            format!(
                "{action_label}（{file_count} 个文件），已压缩打包 {packed_batch_count} 批并增量推送至 NAS（新上传 {uploaded_blobs} 块，跳过 {skipped_blobs} 块）。"
            )
        } else {
            format!(
                "{action_label}（{file_count} 个文件）并增量推送至 NAS（新上传 {uploaded_blobs} 块，跳过 {skipped_blobs} 块）。"
            )
        }
    } else if let Some(ref re) = remote_error {
        format!("{action_label}（{file_count} 个文件），已保存本地，但推送 NAS 失败：{re}")
    } else if push_to_nas {
        format!("{action_label}（{file_count} 个文件）；未配置 NAS 远端地址，跳过远端推送。")
    } else {
        format!("{action_label}（{file_count} 个文件）。")
    };

    if remote_error.is_some() {
        // Avoid finish_task("succeeded") clamping transferred_bytes up to unsent total_bytes.
        state
            .transfers
            .update_task(&task_id, None, None, None, None, Some(None), None, None);
    }
    task_guard.finish("succeeded", message.clone());

    Ok(PackUploadProjectResult {
        ok: true,
        local_project,
        remote_synced,
        remote_error,
        uploaded_blobs,
        skipped_blobs,
        uploaded_bytes,
        previous_revision_no,
        is_update,
        packed_archive_bytes,
        packed_batch_count,
        message,
    })
}

// -----------------------------------------------------------------------------
// Diff Preview & Safe Backup-Before-Overwrite Restore
// -----------------------------------------------------------------------------

#[derive(Debug)]
struct ComputedRestorePlan {
    revision_no: u64,
    target_exists: bool,
    to_add: Vec<ProjectFileEntry>,
    to_update: Vec<(ProjectFileEntry, PathBuf)>,
    unchanged_count: usize,
    local_only: Vec<(String, PathBuf)>,
}

fn compute_restore_plan(
    detail: &ProjectDetail,
    requested_rev: Option<u64>,
    target_dir: &Path,
) -> Result<ComputedRestorePlan, ApiError> {
    let revision_no = requested_rev.unwrap_or(detail.project.current_revision_no);
    let target_exists = target_dir.exists();
    let existing_map = scan_existing_files_for_restore(target_dir)?;
    let mut matched_keys = HashSet::with_capacity(detail.files.len());

    let mut to_add = Vec::new();
    let mut to_update = Vec::new();
    let mut unchanged_count = 0usize;

    for entry in &detail.files {
        let rel = normalize_rel_path(&entry.rel_path).map_err(|e| {
            ApiError::bad_request(format!("清单包含非法相对路径 '{}': {e}", entry.rel_path))
        })?;
        let dest = check_no_reparse_under_root(target_dir, &rel)?;
        let key = rel_path_match_key(&rel);
        matched_keys.insert(key.clone());

        let clean_entry = ProjectFileEntry {
            rel_path: rel,
            blake3_hash: entry.blake3_hash.trim().to_ascii_lowercase(),
            raw_size: entry.raw_size,
            file_role: entry.file_role.clone(),
            is_executable: entry.is_executable,
        };

        match existing_map.get(&key) {
            None => match fs::symlink_metadata(&dest) {
                Ok(meta) => {
                    if is_symlink_or_reparse_point(&meta) {
                        return Err(ApiError::bad_request(format!(
                            "拒绝覆盖符号链接或重解析点: {}",
                            dest.display()
                        )));
                    }
                    if !meta.is_file() {
                        return Err(ApiError::bad_request(format!(
                            "目标路径已存在但不是普通文件: {}",
                            dest.display()
                        )));
                    }
                    if meta.len() == clean_entry.raw_size {
                        let (actual_hash, _) = CasStore::hash_file(&dest)?;
                        if actual_hash.eq_ignore_ascii_case(&clean_entry.blake3_hash) {
                            unchanged_count += 1;
                            continue;
                        }
                    }
                    to_update.push((clean_entry, dest));
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    to_add.push(clean_entry);
                }
                Err(e) => {
                    return Err(ApiError::internal(format!(
                        "读取目标文件状态失败 {}: {e}",
                        dest.display()
                    )));
                }
            },
            Some((_orig_rel, local_path, local_size)) => {
                if *local_size == clean_entry.raw_size {
                    let (actual_hash, _) = CasStore::hash_file(local_path)?;
                    if actual_hash.eq_ignore_ascii_case(&clean_entry.blake3_hash) {
                        unchanged_count += 1;
                        continue;
                    }
                }
                to_update.push((clean_entry, local_path.clone()));
            }
        }
    }

    let mut local_only: Vec<(String, PathBuf)> = existing_map
        .into_iter()
        .filter(|(key, _)| !matched_keys.contains(key))
        .map(|(_, (orig_rel, path, _))| (orig_rel, path))
        .collect();
    local_only.sort_by(|a, b| a.0.cmp(&b.0));

    Ok(ComputedRestorePlan {
        revision_no,
        target_exists,
        to_add,
        to_update,
        unchanged_count,
        local_only,
    })
}

pub async fn preview_project_restore(
    state: Arc<AppState>,
    req: ProjectRestoreRequest,
) -> Result<ProjectRestorePreview, ApiError> {
    ensure_not_docker(&state)?;

    let slug = req.slug.trim().to_string();
    if !is_valid_project_slug(&slug) {
        return Err(ApiError::bad_request(format!("Invalid project slug '{slug}'")));
    }
    let target_dir = validate_safe_dir_path(&req.target_dir, "targetDir")?;
    let source_mode = req.source.as_deref().unwrap_or("auto");

    let (detail, source_used, _base_url, _auth) =
        resolve_project_for_restore(&state, &slug, req.revision_no, source_mode).await?;

    let target_dir_c = target_dir.clone();
    let req_rev = req.revision_no;
    let plan =
        run_blocking_project(move || compute_restore_plan(&detail, req_rev, &target_dir_c)).await?;

    let to_add_bytes: u64 = plan.to_add.iter().map(|f| f.raw_size).sum();
    let to_update_bytes: u64 = plan.to_update.iter().map(|(f, _)| f.raw_size).sum();
    let sample_add: Vec<String> = plan
        .to_add
        .iter()
        .take(DIFF_SAMPLE_LIMIT)
        .map(|f| f.rel_path.clone())
        .collect();
    let sample_update: Vec<String> = plan
        .to_update
        .iter()
        .take(DIFF_SAMPLE_LIMIT)
        .map(|(f, _)| f.rel_path.clone())
        .collect();
    let sample_local_only: Vec<String> = plan
        .local_only
        .iter()
        .take(DIFF_SAMPLE_LIMIT)
        .map(|(rel, _)| rel.clone())
        .collect();

    Ok(ProjectRestorePreview {
        slug,
        revision_no: plan.revision_no,
        target_dir: target_dir.to_string_lossy().to_string(),
        target_exists: plan.target_exists,
        to_add_count: plan.to_add.len(),
        to_add_bytes,
        to_update_count: plan.to_update.len(),
        to_update_bytes,
        unchanged_count: plan.unchanged_count,
        local_only_count: plan.local_only.len(),
        sample_add,
        sample_update,
        sample_local_only,
        source_used,
    })
}

fn create_unique_backup_dir(target_dir: &Path) -> PathBuf {
    let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
    let candidate = target_dir.join(format!("{BACKUP_DIR_PREFIX}{stamp}"));
    if fs::symlink_metadata(&candidate).is_err() {
        return candidate;
    }
    for i in 1..1000u32 {
        let numbered = target_dir.join(format!("{BACKUP_DIR_PREFIX}{stamp}-{i}"));
        if fs::symlink_metadata(&numbered).is_err() {
            return numbered;
        }
    }
    target_dir.join(format!("{BACKUP_DIR_PREFIX}{stamp}-{}", Uuid::new_v4()))
}

fn backup_existing_file(backup_dir: &Path, rel_path: &str, src_path: &Path) -> Result<(), ApiError> {
    check_ancestors_and_self_no_reparse(backup_dir, "backupDir")?;
    let backup_dest = check_no_reparse_under_root(backup_dir, rel_path)?;
    if let Some(parent) = backup_dest.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            ApiError::internal(format!("创建备份目录失败 {}: {e}", parent.display()))
        })?;
    }
    fs::copy(src_path, &backup_dest).map_err(|e| {
        ApiError::internal(format!(
            "备份原文件失败 {} -> {}: {e}",
            src_path.display(),
            backup_dest.display()
        ))
    })?;
    Ok(())
}

#[cfg(unix)]
fn apply_exec_bit(path: &Path, is_executable: bool) {
    if is_executable {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = fs::metadata(path) {
            let mut perms = meta.permissions();
            perms.set_mode(perms.mode() | 0o111);
            let _ = fs::set_permissions(path, perms);
        }
    }
}

#[cfg(not(unix))]
fn apply_exec_bit(_path: &Path, _is_executable: bool) {}

pub async fn apply_project_restore(
    state: Arc<AppState>,
    req: ProjectRestoreRequest,
) -> Result<ProjectRestoreApplyResult, ApiError> {
    ensure_not_docker(&state)?;

    let slug = req.slug.trim().to_string();
    if !is_valid_project_slug(&slug) {
        return Err(ApiError::bad_request(format!("Invalid project slug '{slug}'")));
    }
    let target_dir = validate_safe_dir_path(&req.target_dir, "targetDir")?;
    let source_mode = req.source.as_deref().unwrap_or("auto");
    let exact_mirror = req.exact_mirror.unwrap_or(false);
    let backup_before_overwrite = req.backup_before_overwrite.unwrap_or(true);

    let (detail, source_used, base_url, auth) =
        resolve_project_for_restore(&state, &slug, req.revision_no, source_mode).await?;

    let mut task_guard = TransferTaskGuard::start_cancellable(
        Arc::clone(&state),
        "project_restore",
        format!("恢复工程：{slug}"),
        "download",
        None,
        None,
    );
    let task_id = task_guard.id().to_string();
    let cancel_flag = task_guard.cancel_flag();
    let cancel_notify = task_guard.cancel_notify();

    let target_dir_c = target_dir.clone();
    let detail_c = detail.clone();
    let req_rev = req.revision_no;
    let cf_plan = Arc::clone(&cancel_flag);
    let plan = match run_blocking_project(move || {
        check_cancelled(&cf_plan, CANCEL_RESTORE_MSG)?;
        compute_restore_plan(&detail_c, req_rev, &target_dir_c)
    })
    .await
    {
        Ok(p) => p,
        Err(err) if err.error_code == Some("TASK_CANCELLED") => {
            task_guard.finish("cancelled", err.message.clone());
            return Err(err);
        }
        Err(err) => {
            task_guard.finish("failed", err.message.clone());
            return Err(err);
        }
    };

    let total_write_items = (plan.to_add.len() + plan.to_update.len()) as u64;
    let total_write_bytes: u64 = plan
        .to_add
        .iter()
        .map(|f| f.raw_size)
        .chain(plan.to_update.iter().map(|(f, _)| f.raw_size))
        .try_fold(0u64, u64::checked_add)
        .ok_or_else(|| ApiError::bad_request("恢复工程总大小溢出"))?;
    state.transfers.update_task(
        &task_id,
        Some("restoring"),
        Some(&format!(
            "准备写入 {} 个文件（来源：{source_used}）...",
            total_write_items
        )),
        Some(0.05),
        Some(0),
        Some(Some(total_write_bytes)),
        Some(0),
        Some(Some(total_write_items)),
    );

    // Ensure all required blobs exist in local CAS before touching any destination file.
    let mut needed_blobs: HashMap<String, u64> = HashMap::new();
    for f in plan.to_add.iter().chain(plan.to_update.iter().map(|(f, _)| f)) {
        needed_blobs
            .entry(f.blake3_hash.clone())
            .or_insert(f.raw_size);
    }

    let missing_blobs: Vec<(String, u64)> = {
        let st_chk = Arc::clone(&state);
        let cf_chk = Arc::clone(&cancel_flag);
        match run_blocking_project(move || {
            check_cancelled(&cf_chk, CANCEL_RESTORE_MSG)?;
            let _io = st_chk.acquire_storage_read()?;
            let cas = st_chk.cas_snapshot()?;
            let mut missing = Vec::new();
            for (h, sz) in needed_blobs {
                if cas.locate_existing_blob(&h)?.is_none() {
                    missing.push((h, sz));
                }
            }
            missing.sort_by(|a, b| a.0.cmp(&b.0));
            Ok(missing)
        })
        .await
        {
            Ok(m) => m,
            Err(err) if err.error_code == Some("TASK_CANCELLED") => {
                task_guard.finish("cancelled", err.message.clone());
                return Err(err);
            }
            Err(err) => {
                task_guard.finish("failed", err.message.clone());
                return Err(err);
            }
        }
    };

    let mut downloaded_blobs = 0usize;
    let mut downloaded_bytes = 0u64;
    if !missing_blobs.is_empty() {
        let client = build_project_download_http_client()?;
        let total_missing = missing_blobs.len();

        let mut pack_batches: Vec<Vec<(String, u64)>> = Vec::new();
        let mut cur_batch: Vec<(String, u64)> = Vec::new();
        let mut cur_bytes: u64 = 0;
        let mut fallback_singles: Vec<(String, u64)> = Vec::new();

        for item in missing_blobs {
            if item.1 > PROJECT_DOWNLOAD_BATCH_MAX_RAW_BYTES {
                fallback_singles.push(item);
                continue;
            }
            if !cur_batch.is_empty()
                && (cur_batch.len() >= PROJECT_DOWNLOAD_BATCH_MAX_HASHES
                    || cur_bytes.saturating_add(item.1) > PROJECT_DOWNLOAD_BATCH_MAX_RAW_BYTES)
            {
                pack_batches.push(std::mem::take(&mut cur_batch));
                cur_bytes = 0;
            }
            cur_bytes = cur_bytes.saturating_add(item.1);
            cur_batch.push(item);
        }
        if !cur_batch.is_empty() {
            pack_batches.push(cur_batch);
        }

        let mut bundle_unsupported = false;
        for batch in pack_batches {
            if cancel_flag.load(Ordering::SeqCst) {
                task_guard.finish("cancelled", CANCEL_RESTORE_MSG);
                return Err(cancelled_error(CANCEL_RESTORE_MSG));
            }
            if bundle_unsupported {
                fallback_singles.extend(batch);
                continue;
            }
            state.transfers.update_task(
                &task_id,
                Some("downloading"),
                Some(&format!(
                    "正在批量下载压缩包（已就绪 {downloaded_blobs}/{total_missing} 块）..."
                )),
                None,
                None,
                None,
                None,
                None,
            );
            let batch_res = download_project_bundle_batch(
                &state,
                &client,
                &base_url,
                &auth,
                &batch,
                &task_id,
                &cancel_flag,
                &cancel_notify,
            )
            .await;
            match batch_res {
                Ok((Some(extracted), wire_bytes, _)) => {
                    downloaded_bytes = downloaded_bytes.saturating_add(wire_bytes);
                    downloaded_blobs += extracted.len();
                    for item in batch {
                        if !extracted.contains(&item.0.to_ascii_lowercase()) {
                            fallback_singles.push(item);
                        }
                    }
                    let prog =
                        0.05 + 0.55 * (downloaded_blobs as f64 / total_missing.max(1) as f64);
                    state.transfers.update_task(
                        &task_id,
                        Some("downloading"),
                        Some(&format!(
                            "已从 NAS 批量下载 {downloaded_blobs}/{total_missing} 个文件块..."
                        )),
                        Some(prog),
                        None,
                        None,
                        None,
                        None,
                    );
                }
                Ok((None, _, unsupported)) => {
                    if unsupported {
                        bundle_unsupported = true;
                    }
                    fallback_singles.extend(batch);
                }
                Err(err) if err.error_code == Some("TASK_CANCELLED") => {
                    task_guard.finish("cancelled", err.message.clone());
                    return Err(err);
                }
                Err(err) => {
                    task_guard.finish("failed", err.message.clone());
                    return Err(err);
                }
            }
        }

        for (hash, raw_size) in fallback_singles {
            let got = match download_remote_blob_into_cas(
                &state,
                &client,
                &base_url,
                &auth,
                &hash,
                raw_size,
                &task_id,
                &cancel_flag,
                &cancel_notify,
            )
            .await
            {
                Ok(n) => n,
                Err(err) if err.error_code == Some("TASK_CANCELLED") => {
                    task_guard.finish("cancelled", err.message.clone());
                    return Err(err);
                }
                Err(err) => {
                    task_guard.finish("failed", err.message.clone());
                    return Err(err);
                }
            };
            downloaded_blobs += 1;
            downloaded_bytes = downloaded_bytes.saturating_add(got);
            let prog = 0.05 + 0.55 * (downloaded_blobs as f64 / total_missing.max(1) as f64);
            state.transfers.update_task(
                &task_id,
                Some("downloading"),
                Some(&format!(
                    "已从 NAS 下载 {downloaded_blobs}/{total_missing} 个文件块..."
                )),
                Some(prog),
                None,
                None,
                None,
                None,
            );
        }
    }

    if cancel_flag.load(Ordering::SeqCst) {
        task_guard.finish("cancelled", CANCEL_RESTORE_MSG);
        return Err(cancelled_error(CANCEL_RESTORE_MSG));
    }

    let st_apply = Arc::clone(&state);
    let target_dir_apply = target_dir.clone();
    let tid_apply = task_id.clone();
    let cf_apply = Arc::clone(&cancel_flag);
    let (added_files, updated_files, removed_files, backup_dir_opt) = match run_blocking_project(
        move || {
            check_cancelled(&cf_apply, CANCEL_RESTORE_MSG)?;
            fs::create_dir_all(&target_dir_apply).map_err(|e| {
                ApiError::internal(format!(
                    "创建目标目录失败 {}: {e}",
                    target_dir_apply.display()
                ))
            })?;
            check_ancestors_and_self_no_reparse(&target_dir_apply, "targetDir")?;

            let _io = st_apply.acquire_storage_read()?;
            let cas = st_apply.cas_snapshot()?;
            let backup_root = create_unique_backup_dir(&target_dir_apply);
            let mut backup_created = false;

            let mut added = 0usize;
            let mut updated = 0usize;
            let mut removed = 0usize;
            let mut done_items = 0u64;

            for entry in &plan.to_add {
                check_cancelled(&cf_apply, CANCEL_RESTORE_MSG)?;
                let dest = check_no_reparse_under_root(&target_dir_apply, &entry.rel_path)?;
                cas.extract_blob_to_file(&entry.blake3_hash, None, &dest)
                    .map_err(ApiError::from)?;
                apply_exec_bit(&dest, entry.is_executable);
                added += 1;
                done_items += 1;
                let prog = 0.6 + 0.35 * (done_items as f64 / total_write_items.max(1) as f64);
                st_apply.transfers.update_task(
                    &tid_apply,
                    Some("writing"),
                    Some(&format!(
                        "正在写入 {done_items}/{total_write_items} · {}",
                        entry.rel_path
                    )),
                    Some(prog),
                    None,
                    None,
                    Some(done_items),
                    None,
                );
            }

            for (entry, existing_path) in &plan.to_update {
                check_cancelled(&cf_apply, CANCEL_RESTORE_MSG)?;
                let dest = check_no_reparse_under_root(&target_dir_apply, &entry.rel_path)?;
                if backup_before_overwrite {
                    let meta = fs::symlink_metadata(existing_path).map_err(|e| {
                        ApiError::internal(format!(
                            "读取待覆盖文件状态失败 {}: {e}",
                            existing_path.display()
                        ))
                    })?;
                    if is_symlink_or_reparse_point(&meta) {
                        return Err(ApiError::bad_request(format!(
                            "拒绝备份或覆盖符号链接: {}",
                            existing_path.display()
                        )));
                    }
                    backup_existing_file(&backup_root, &entry.rel_path, existing_path)?;
                    backup_created = true;
                }
                cas.extract_blob_to_file(&entry.blake3_hash, None, &dest)
                    .map_err(ApiError::from)?;
                apply_exec_bit(&dest, entry.is_executable);
                updated += 1;
                done_items += 1;
                let prog = 0.6 + 0.35 * (done_items as f64 / total_write_items.max(1) as f64);
                st_apply.transfers.update_task(
                    &tid_apply,
                    Some("writing"),
                    Some(&format!(
                        "正在更新 {done_items}/{total_write_items} · {}",
                        entry.rel_path
                    )),
                    Some(prog),
                    None,
                    None,
                    Some(done_items),
                    None,
                );
            }

            if exact_mirror {
                for (rel, _path) in &plan.local_only {
                    check_cancelled(&cf_apply, CANCEL_RESTORE_MSG)?;
                    let checked = check_no_reparse_under_root(&target_dir_apply, rel)?;
                    if let Ok(meta) = fs::symlink_metadata(&checked) {
                        if is_symlink_or_reparse_point(&meta) || !meta.is_file() {
                            continue;
                        }
                        if backup_before_overwrite {
                            backup_existing_file(&backup_root, rel, &checked)?;
                            backup_created = true;
                        }
                        fs::remove_file(&checked).map_err(|e| {
                            ApiError::internal(format!(
                                "清理多余文件失败 {}: {e}",
                                checked.display()
                            ))
                        })?;
                        removed += 1;
                    }
                }
            }

            let backup_dir_str = if backup_created {
                Some(backup_root.to_string_lossy().to_string())
            } else {
                None
            };
            Ok((added, updated, removed, backup_dir_str))
        },
    )
    .await
    {
        Ok(res) => res,
        Err(err) if err.error_code == Some("TASK_CANCELLED") => {
            task_guard.finish("cancelled", err.message.clone());
            return Err(err);
        }
        Err(err) => {
            task_guard.finish("failed", err.message.clone());
            return Err(err);
        }
    };

    let message = format!(
        "已恢复工程 {slug} r{}（新增 {added_files}，更新 {updated_files}，一致 {}，清理 {removed_files}）。",
        plan.revision_no, plan.unchanged_count
    );
    task_guard.finish("succeeded", message.clone());

    Ok(ProjectRestoreApplyResult {
        ok: true,
        slug,
        revision_no: plan.revision_no,
        target_dir: target_dir.to_string_lossy().to_string(),
        added_files,
        updated_files,
        unchanged_files: plan.unchanged_count,
        removed_files,
        downloaded_blobs,
        downloaded_bytes,
        backup_dir: backup_dir_opt,
        message,
    })
}

// -----------------------------------------------------------------------------
// Axum HTTP Handlers
// -----------------------------------------------------------------------------

async fn handle_list_projects(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ListProjectsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let include_deleted = query.include_deleted.unwrap_or(false);
    let res = run_blocking_project(move || {
        list_projects_sync(
            &state,
            query.project_type.as_deref(),
            query.status.as_deref(),
            query.q.as_deref(),
            include_deleted,
        )
    })
    .await?;
    Ok(Json(res))
}

async fn handle_upsert_project_meta(
    State(state): State<Arc<AppState>>,
    Json(body): Json<UpsertProjectMetaInput>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking_project(move || upsert_project_meta_sync(&state, body)).await?;
    Ok(Json(res))
}

async fn handle_get_project(
    State(state): State<Arc<AppState>>,
    AxumPath(slug): AxumPath<String>,
    Query(query): Query<GetProjectQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let include_deleted = query.include_deleted.unwrap_or(false);
    let include_files = query.include_files.unwrap_or(true);
    let files_offset = query.files_offset;
    let files_limit = query.files_limit;
    let res = run_blocking_project(move || {
        get_project_with_options_sync(
            &state,
            &slug,
            query.revision_no,
            include_deleted,
            include_files,
            files_offset,
            files_limit,
        )
    })
    .await?;
    Ok(Json(res))
}

async fn handle_upsert_project_revision(
    State(state): State<Arc<AppState>>,
    AxumPath(slug): AxumPath<String>,
    Json(body): Json<HttpUpsertProjectRevisionRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let slug_clean = slug.trim().to_string();
    if !is_valid_project_slug(&slug_clean) {
        return Err(ApiError::bad_request(format!(
            "Invalid project slug '{slug_clean}'"
        )));
    }
    if let Some(existing) = body.slug.as_deref().map(str::trim) {
        if !existing.is_empty() && existing != slug_clean {
            return Err(ApiError::bad_request(format!(
                "Body slug '{existing}' does not match path slug '{slug_clean}'"
            )));
        }
    }
    let total_bytes: u64 = body
        .files
        .iter()
        .try_fold(0u64, |acc, f| acc.checked_add(f.raw_size))
        .ok_or_else(|| ApiError::bad_request("Project total byte size overflows u64"))?;
    i64::try_from(total_bytes)
        .map_err(|_| ApiError::bad_request("Project total byte size exceeds i64 limit"))?;
    let input = UpsertProjectRevisionInput {
        slug: slug_clean,
        name: body.name,
        project_type: body.project_type,
        status: body.status,
        description: body.description,
        tags: body.tags,
        local_dir: body.local_dir,
        cover_path: body.cover_path,
        source_node: body.source_node,
        metadata: body.metadata,
        changelog: body.changelog,
        expected_revision_no: body.expected_revision_no,
        files: body.files,
        references: body.references,
        branch_name: body.branch_name,
        parent_revision_no: body.parent_revision_no,
        version_label: body.version_label,
        is_release: body.is_release,
        force_new_revision: body.force_new_revision.unwrap_or(false),
    };

    let res = run_blocking_project(move || {
        let engine = state.lock_engine()?;
        engine
            .upsert_project_revision(input)
            .map_err(map_project_error)
    })
    .await?;
    Ok(Json(res))
}

async fn handle_delete_project(
    State(state): State<Arc<AppState>>,
    AxumPath(slug): AxumPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking_project(move || delete_project_sync(&state, &slug)).await?;
    Ok(Json(res))
}

async fn handle_upsert_project_reference(
    State(state): State<Arc<AppState>>,
    AxumPath(slug): AxumPath<String>,
    Json(body): Json<UpsertProjectReferenceInput>,
) -> Result<impl IntoResponse, ApiError> {
    let res =
        run_blocking_project(move || upsert_project_reference_sync(&state, &slug, body)).await?;
    Ok(Json(res))
}

async fn handle_delete_project_reference(
    State(state): State<Arc<AppState>>,
    AxumPath((slug, ref_id)): AxumPath<(String, String)>,
) -> Result<impl IntoResponse, ApiError> {
    let res =
        run_blocking_project(move || delete_project_reference_sync(&state, &slug, &ref_id)).await?;
    Ok(Json(res))
}

async fn handle_check_project_dependencies(
    State(state): State<Arc<AppState>>,
    AxumPath(slug): AxumPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking_project(move || check_project_dependencies_sync(&state, &slug)).await?;
    Ok(Json(res))
}

async fn handle_compare_project_revisions(
    State(state): State<Arc<AppState>>,
    AxumPath(slug): AxumPath<String>,
    Query(query): Query<CompareProjectRevisionsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking_project(move || {
        compare_project_revisions_sync(&state, &slug, query.from, query.to)
    })
    .await?;
    Ok(Json(res))
}

async fn handle_create_project_ref(
    State(state): State<Arc<AppState>>,
    AxumPath(slug): AxumPath<String>,
    Json(body): Json<CreateProjectRefInput>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking_project(move || create_project_ref_sync(&state, &slug, body)).await?;
    Ok(Json(res))
}

async fn handle_delete_project_ref(
    State(state): State<Arc<AppState>>,
    AxumPath(slug): AxumPath<String>,
    Query(query): Query<DeleteProjectRefQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking_project(move || {
        delete_project_ref_sync(&state, &slug, &query.kind, &query.name)
    })
    .await?;
    Ok(Json(res))
}

async fn handle_switch_project_branch(
    State(state): State<Arc<AppState>>,
    AxumPath(slug): AxumPath<String>,
    Json(body): Json<SwitchProjectBranchRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking_project(move || {
        switch_project_branch_sync(&state, &slug, &body.branch_name)
    })
    .await?;
    Ok(Json(res))
}

async fn handle_update_project_revision(
    State(state): State<Arc<AppState>>,
    AxumPath((slug, rev_no)): AxumPath<(String, u64)>,
    Json(body): Json<UpdateProjectRevisionInput>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking_project(move || {
        update_project_revision_sync(&state, &slug, rev_no, body)
    })
    .await?;
    Ok(Json(res))
}

async fn handle_rollback_project_revision(
    State(state): State<Arc<AppState>>,
    AxumPath(slug): AxumPath<String>,
    Json(body): Json<RollbackProjectRevisionInput>,
) -> Result<impl IntoResponse, ApiError> {
    let res =
        run_blocking_project(move || rollback_project_revision_sync(&state, &slug, body)).await?;
    Ok(Json(res))
}

async fn handle_prune_project_revisions(
    State(state): State<Arc<AppState>>,
    AxumPath(slug): AxumPath<String>,
    Json(body): Json<PruneProjectRevisionsInput>,
) -> Result<impl IntoResponse, ApiError> {
    let res =
        run_blocking_project(move || prune_project_revisions_sync(&state, &slug, body)).await?;
    Ok(Json(res))
}

async fn handle_get_project_file(
    State(state): State<Arc<AppState>>,
    AxumPath((slug, raw_rel_path)): AxumPath<(String, String)>,
    Query(query): Query<GetProjectFileQuery>,
) -> Result<Response, ApiError> {
    let trimmed = raw_rel_path.trim().trim_start_matches('/');
    let rel_norm = normalize_rel_path(trimmed)
        .map_err(|e| ApiError::bad_request(format!("Invalid project file path '{trimmed}': {e}")))?;

    let st_open = Arc::clone(&state);
    let slug_owned = slug.clone();
    let rel_owned = rel_norm.clone();
    let (entry, handle) = run_blocking_project(move || {
        let detail = get_project_sync(&st_open, &slug_owned, query.revision_no, false)?;
        let entry = detail
            .files
            .into_iter()
            .find(|f| f.rel_path == rel_owned)
            .ok_or_else(|| {
                ApiError::not_found(format!(
                    "File '{rel_owned}' not found in project '{slug_owned}'"
                ))
            })?;
        let handle = st_open.open_blob_handle(&entry.blake3_hash)?;
        Ok((entry, handle))
    })
    .await?;

    let total_len = handle.raw_size;
    let file_name = Path::new(&entry.rel_path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "file.bin".to_string());
    let mime = content_type_for_path(&file_name);
    let etag = format!("\"{}\"", entry.blake3_hash);
    let disposition = build_content_disposition(&file_name);

    let reader = run_blocking_project(move || handle.open_stream_reader().map_err(ApiError::from))
        .await?;
    let body = body_from_blocking_reader(CountingDownloadReader::new(
        reader,
        Arc::clone(&state.transfers),
    ));

    let cache_control = if query.revision_no.is_some() {
        HeaderValue::from_static("private, max-age=31536000, immutable")
    } else {
        HeaderValue::from_static("private, no-cache")
    };

    Ok((
        [
            (header::CONTENT_TYPE, HeaderValue::from_static(mime)),
            (
                header::CONTENT_LENGTH,
                HeaderValue::from_str(&total_len.to_string())
                    .unwrap_or_else(|_| HeaderValue::from_static("0")),
            ),
            (
                header::ETAG,
                HeaderValue::from_str(&etag).unwrap_or_else(|_| HeaderValue::from_static("\"\"")),
            ),
            (
                header::CONTENT_DISPOSITION,
                HeaderValue::from_str(&disposition)
                    .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
            ),
            (header::CACHE_CONTROL, cache_control),
        ],
        body,
    )
        .into_response())
}

async fn handle_local_pack_and_upload(
    State(state): State<Arc<AppState>>,
    Json(req): Json<PackUploadProjectRequest>,
) -> Result<impl IntoResponse, ApiError> {
    ensure_not_docker(&state)?;
    let res = pack_and_upload_project(state, req).await?;
    Ok(Json(res))
}

async fn handle_local_preview_restore(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ProjectRestoreRequest>,
) -> Result<impl IntoResponse, ApiError> {
    ensure_not_docker(&state)?;
    let res = preview_project_restore(state, req).await?;
    Ok(Json(res))
}

async fn handle_local_apply_restore(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ProjectRestoreRequest>,
) -> Result<impl IntoResponse, ApiError> {
    ensure_not_docker(&state)?;
    let res = apply_project_restore(state, req).await?;
    Ok(Json(res))
}

// -----------------------------------------------------------------------------
// Unit Tests
// -----------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{to_bytes, Body};
    use axum::http::Request;
    use tempfile::TempDir;
    use tower::ServiceExt;

    async fn json_req(
        app: &Router,
        method: &str,
        uri: &str,
        body: Option<serde_json::Value>,
    ) -> (StatusCode, serde_json::Value) {
        let mut b = Request::builder().method(method).uri(uri);
        let req_body = if let Some(v) = body {
            b = b.header(header::CONTENT_TYPE, "application/json");
            Body::from(v.to_string())
        } else {
            Body::empty()
        };
        let resp = app
            .clone()
            .oneshot(b.body(req_body).unwrap())
            .await
            .unwrap();
        let status = resp.status();
        let bytes = to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
        let val = if bytes.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_slice(&bytes)
                .unwrap_or_else(|_| serde_json::json!(String::from_utf8_lossy(&bytes).to_string()))
        };
        (status, val)
    }

    #[tokio::test]
    async fn project_http_crud_refs_deps_file_stream_and_docker_guard() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let workspace = tmp.path().join("workspace");
        fs::create_dir_all(&workspace).unwrap();
        let state = Arc::new(
            AppState::initialize_with_options(Some(&vault_root), Some(&workspace), None, "docker")
                .unwrap(),
        );
        let app = crate::http_server::build_router(Arc::clone(&state), None);

        // 1. Docker mode rejects local pack/restore endpoints with 403
        for path in [
            "/api/v2/projects/local/pack-and-upload",
            "/api/v2/projects/local/preview-restore",
            "/api/v2/projects/local/apply-restore",
        ] {
            let (st, _) = json_req(
                &app,
                "POST",
                path,
                Some(serde_json::json!({
                    "slug": "demo",
                    "name": "Demo",
                    "sourceDir": tmp.path().to_string_lossy(),
                    "targetDir": tmp.path().to_string_lossy()
                })),
            )
            .await;
            assert_eq!(st, StatusCode::FORBIDDEN, "expected 403 for {path}");
        }

        // 2. Create project metadata
        let (st, meta_res) = json_req(
            &app,
            "POST",
            "/api/v2/projects",
            Some(serde_json::json!({
                "slug": "summer-pv",
                "name": "Summer PV",
                "projectType": "mmd_pv",
                "status": "planning",
                "description": "Initial concept",
                "tags": ["mmd", "pv"]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "meta upsert failed: {meta_res}");
        assert_eq!(meta_res["project"]["slug"], "summer-pv");
        assert_eq!(meta_res["project"]["currentRevisionNo"], 0);

        // 3. Stage two blobs and commit r1 (mismatched slug rejected first)
        let pmm_bytes = b"PMM_DATA_V1_HEADER_12345";
        let readme_bytes = b"# Summer PV Notes\n";
        let h_pmm = CasStore::hash_bytes(pmm_bytes);
        let h_readme = CasStore::hash_bytes(readme_bytes);
        state.put_verified_blob(&h_pmm, pmm_bytes).unwrap();
        state.put_verified_blob(&h_readme, readme_bytes).unwrap();

        let (st_mismatch, _) = json_req(
            &app,
            "PUT",
            "/api/v2/projects/summer-pv",
            Some(serde_json::json!({
                "slug": "other-slug",
                "name": "Bad",
                "files": []
            })),
        )
        .await;
        assert_eq!(st_mismatch, StatusCode::BAD_REQUEST);

        let (st_r1, r1) = json_req(
            &app,
            "PUT",
            "/api/v2/projects/summer-pv",
            Some(serde_json::json!({
                "name": "Summer PV",
                "projectType": "mmd_pv",
                "status": "in_progress",
                "changelog": "r1 scene",
                "files": [
                    { "relPath": "scene/main.pmm", "blake3Hash": h_pmm, "rawSize": pmm_bytes.len() },
                    { "relPath": "README.md", "blake3Hash": h_readme, "rawSize": readme_bytes.len() }
                ]
            })),
        )
        .await;
        assert_eq!(st_r1, StatusCode::OK, "put r1 failed: {r1}");
        assert_eq!(r1["project"]["currentRevisionNo"], 1);
        assert_eq!(r1["files"].as_array().unwrap().len(), 2);

        // 4. List with alias `type` + status + query
        let (st_list, list_res) = json_req(
            &app,
            "GET",
            "/api/v2/projects?type=mmd_pv&status=in_progress&q=summer",
            None,
        )
        .await;
        assert_eq!(st_list, StatusCode::OK);
        assert_eq!(list_res["total"], 1);
        assert_eq!(list_res["projects"][0]["slug"], "summer-pv");

        // 5. Add external + missing references, check dependencies, then delete one
        let (st_ref1, ref1) = json_req(
            &app,
            "POST",
            "/api/v2/projects/summer-pv/references",
            Some(serde_json::json!({
                "refKind": "lut",
                "targetType": "external",
                "targetId": "D:/luts/summer.cube",
                "displayName": "Summer LUT",
                "required": false
            })),
        )
        .await;
        assert_eq!(st_ref1, StatusCode::OK, "upsert ref1 failed: {ref1}");
        assert_eq!(ref1["ok"], true);
        let ref1_id = ref1["reference"]["id"].as_str().unwrap().to_string();
        assert_eq!(ref1["project"]["project"]["referenceCount"], 1);

        let (st_ref_bad, _) = json_req(
            &app,
            "POST",
            "/api/v2/projects/summer-pv/references",
            Some(serde_json::json!({
                "projectSlug": "wrong-project",
                "refKind": "pmx",
                "targetType": "asset",
                "targetId": "missing"
            })),
        )
        .await;
        assert_eq!(st_ref_bad, StatusCode::BAD_REQUEST);

        let (st_ref2, ref2) = json_req(
            &app,
            "POST",
            "/api/v2/projects/summer-pv/references",
            Some(serde_json::json!({
                "refKind": "hero_model",
                "targetType": "asset",
                "targetId": "missing-asset",
                "required": true
            })),
        )
        .await;
        assert_eq!(st_ref2, StatusCode::OK);
        let ref2_id = ref2["reference"]["id"].as_str().unwrap().to_string();

        let (st_dep, dep) = json_req(&app, "GET", "/api/v2/projects/summer-pv/dependencies", None).await;
        assert_eq!(st_dep, StatusCode::OK);
        assert_eq!(dep["totalRefs"], 2);
        assert_eq!(dep["externalCount"], 1);
        assert_eq!(dep["missingCount"], 1);

        let (st_del_ref, del_ref) = json_req(
            &app,
            "DELETE",
            &format!("/api/v2/projects/summer-pv/references/{ref2_id}"),
            None,
        )
        .await;
        assert_eq!(st_del_ref, StatusCode::OK);
        assert_eq!(del_ref["ok"], true);
        assert_eq!(del_ref["refId"], ref2_id);

        // 6. Stream file content from project revision
        let file_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v2/projects/summer-pv/files/scene/main.pmm?revisionNo=1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(file_resp.status(), StatusCode::OK);
        assert_eq!(
            file_resp.headers().get(header::ETAG).unwrap().to_str().unwrap(),
            format!("\"{h_pmm}\"")
        );
        assert_eq!(
            file_resp.headers().get(header::CACHE_CONTROL).unwrap().to_str().unwrap(),
            "private, max-age=31536000, immutable"
        );
        let got_bytes = to_bytes(file_resp.into_body(), 1024 * 1024).await.unwrap();
        assert_eq!(&got_bytes[..], pmm_bytes);

        // 7. Soft delete project and confirm hidden unless includeDeleted=true
        let (st_del, del_res) = json_req(&app, "DELETE", "/api/v2/projects/summer-pv", None).await;
        assert_eq!(st_del, StatusCode::OK);
        assert_eq!(del_res["ok"], true);
        let (st_404, _) = json_req(&app, "GET", "/api/v2/projects/summer-pv", None).await;
        assert_eq!(st_404, StatusCode::NOT_FOUND);
        let (st_inc, inc_res) = json_req(
            &app,
            "GET",
            "/api/v2/projects/summer-pv?includeDeleted=true",
            None,
        )
        .await;
        assert_eq!(st_inc, StatusCode::OK);
        assert_eq!(inc_res["references"][0]["id"], ref1_id);
    }

    #[tokio::test]
    async fn pack_upload_incremental_sync_and_safe_restore_with_backup() {
        let tmp = TempDir::new().unwrap();

        // Start in-process NAS server
        let nas_state = Arc::new(
            AppState::initialize_with_options(
                Some(&tmp.path().join("nas_vault")),
                Some(&tmp.path().join("nas_ws")),
                None,
                "docker",
            )
            .unwrap(),
        );
        let nas_router = crate::http_server::build_router(Arc::clone(&nas_state), None);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let nas_url = format!("http://{}", listener.local_addr().unwrap());
        let nas_task = tokio::spawn(async move {
            let _ = axum::serve(listener, nas_router).await;
        });

        // Desktop PC node pointed at NAS
        let pc_state = Arc::new(
            AppState::initialize_with_options(
                Some(&tmp.path().join("pc_vault")),
                Some(&tmp.path().join("pc_ws")),
                None,
                "desktop",
            )
            .unwrap(),
        );
        let mut settings = pc_state.get_settings().unwrap();
        settings.remote_vault_url = nas_url.clone();
        pc_state.update_settings(settings).unwrap();

        // Create local project dir with real files AND ignored noise files
        let src_dir = tmp.path().join("my_project");
        fs::create_dir_all(src_dir.join("scenes")).unwrap();
        fs::create_dir_all(src_dir.join(".git")).unwrap();
        fs::create_dir_all(src_dir.join("__pycache__")).unwrap();
        fs::create_dir_all(src_dir.join(".mv-project-backup-20260101")).unwrap();
        let pmm_v1 = b"PMM_CONTENT_REPEATED_".repeat(80); // compresses nicely with zstd
        let tex_v1 = b"PNG_DUMMY_DATA_1234567890".to_vec();
        fs::write(src_dir.join("scenes").join("shot1.pmm"), &pmm_v1).unwrap();
        fs::write(src_dir.join("cover.png"), &tex_v1).unwrap();
        fs::write(src_dir.join(".git").join("HEAD"), b"ref: refs/heads/main").unwrap();
        fs::write(src_dir.join("__pycache__").join("a.pyc"), b"pyc").unwrap();
        fs::write(src_dir.join(".mv-project-backup-20260101").join("old.pmm"), b"old").unwrap();
        fs::write(src_dir.join(".DS_Store"), b"ds").unwrap();
        fs::write(src_dir.join("Thumbs.db"), b"th").unwrap();
        fs::write(src_dir.join("wip.tmp"), b"tmp").unwrap();

        // Pre-create local project meta + reference so push syncs references to NAS too!
        upsert_project_meta_sync(
            &pc_state,
            UpsertProjectMetaInput {
                slug: "pv-sync".into(),
                name: "PV Sync".into(),
                project_type: "mmd_pv".into(),
                status: "in_progress".into(),
                description: "Sync test".into(),
                tags: vec!["sync".into()],
                local_dir: src_dir.to_string_lossy().to_string(),
                cover_path: "cover.png".into(),
                source_node: "pc-a".into(),
                metadata: None,
            },
        )
        .unwrap();
        upsert_project_reference_sync(
            &pc_state,
            "pv-sync",
            UpsertProjectReferenceInput {
                id: Some("ref-lut-1".into()),
                project_slug: String::new(),
                ref_kind: "lut".into(),
                role_label: "color".into(),
                target_type: "external".into(),
                target_id: "F:/luts/cool.cube".into(),
                target_commit_id: String::new(),
                target_branch: String::new(),
                display_name: "Cool LUT".into(),
                notes: String::new(),
                required: false,
            },
        )
        .unwrap();

        // 1. First pack & push uploads both real blobs (ignores noise!) and syncs reference
        let res1 = pack_and_upload_project(
            Arc::clone(&pc_state),
            PackUploadProjectRequest {
                slug: "pv-sync".into(),
                name: "PV Sync".into(),
                project_type: Some("mmd_pv".into()),
                status: Some("in_progress".into()),
                description: Some("Sync test".into()),
                tags: Some(vec!["sync".into()]),
                source_dir: src_dir.to_string_lossy().to_string(),
                cover_path: Some("cover.png".into()),
                changelog: Some("v1".into()),
                push_to_nas: Some(true),
                branch_name: None,
                parent_revision_no: None,
                version_label: None,
                is_release: None,
                force_new_revision: None,
            },
        )
        .await
        .unwrap();
        assert!(res1.ok);
        assert!(res1.remote_synced, "remote error: {:?}", res1.remote_error);
        assert_eq!(res1.uploaded_blobs, 2);
        assert_eq!(res1.skipped_blobs, 0);
        assert_eq!(res1.packed_batch_count, 1);
        assert_eq!(res1.local_project.project.file_count, 2);
        assert_eq!(res1.local_project.project.current_revision_no, 1);

        // Verify NAS received BOTH files AND reference
        let nas_proj = get_project_sync(&nas_state, "pv-sync", None, false).unwrap();
        assert_eq!(nas_proj.project.current_revision_no, 1);
        assert_eq!(nas_proj.files.len(), 2);
        assert_eq!(nas_proj.references.len(), 1);
        assert_eq!(nas_proj.references[0].id, "ref-lut-1");

        // 2. Second push after editing only one file skips unchanged blob!
        let pmm_v2 = b"PMM_CONTENT_UPDATED_V2_".repeat(80);
        fs::write(src_dir.join("scenes").join("shot1.pmm"), &pmm_v2).unwrap();
        let res2 = pack_and_upload_project(
            Arc::clone(&pc_state),
            PackUploadProjectRequest {
                slug: "pv-sync".into(),
                name: "PV Sync".into(),
                project_type: Some("mmd_pv".into()),
                status: Some("rendering".into()),
                description: None,
                tags: None,
                source_dir: src_dir.to_string_lossy().to_string(),
                cover_path: None,
                changelog: Some("v2".into()),
                push_to_nas: Some(true),
                branch_name: None,
                parent_revision_no: None,
                version_label: None,
                is_release: None,
                force_new_revision: None,
            },
        )
        .await
        .unwrap();
        assert!(res2.remote_synced);
        assert_eq!(res2.uploaded_blobs, 1);
        assert_eq!(res2.skipped_blobs, 1);
        assert_eq!(res2.previous_revision_no, Some(1));
        assert_eq!(res2.local_project.project.current_revision_no, 2);

        // 3. Second clean desktop node restores r2 from NAS (via download-bundle + backup-before-overwrite + exactMirror!)
        let pc2_state = Arc::new(
            AppState::initialize_with_options(
                Some(&tmp.path().join("pc2_vault")),
                Some(&tmp.path().join("pc2_ws")),
                None,
                "desktop",
            )
            .unwrap(),
        );
        let mut s2 = pc2_state.get_settings().unwrap();
        s2.remote_vault_url = nas_url.clone();
        pc2_state.update_settings(s2).unwrap();

        let restore_dir = tmp.path().join("restored_pc2");
        fs::create_dir_all(restore_dir.join("scenes")).unwrap();
        fs::write(restore_dir.join("scenes").join("shot1.pmm"), b"STALE_LOCAL").unwrap();
        fs::write(restore_dir.join("extra_local.txt"), b"LOCAL_ONLY").unwrap();

        let preview = preview_project_restore(
            Arc::clone(&pc2_state),
            ProjectRestoreRequest {
                slug: "pv-sync".into(),
                revision_no: None,
                target_dir: restore_dir.to_string_lossy().to_string(),
                source: Some("auto".into()),
                exact_mirror: Some(true),
                backup_before_overwrite: Some(true),
            },
        )
        .await
        .unwrap();
        assert_eq!(preview.source_used, "nas");
        assert_eq!(preview.revision_no, 2);
        assert_eq!(preview.to_add_count, 1); // cover.png
        assert_eq!(preview.to_update_count, 1); // scenes/shot1.pmm
        assert_eq!(preview.local_only_count, 1); // extra_local.txt

        let applied = apply_project_restore(
            Arc::clone(&pc2_state),
            ProjectRestoreRequest {
                slug: "pv-sync".into(),
                revision_no: None,
                target_dir: restore_dir.to_string_lossy().to_string(),
                source: Some("auto".into()),
                exact_mirror: Some(true),
                backup_before_overwrite: Some(true),
            },
        )
        .await
        .unwrap();
        assert!(applied.ok);
        assert_eq!(applied.added_files, 1);
        assert_eq!(applied.updated_files, 1);
        assert_eq!(applied.removed_files, 1);
        assert_eq!(applied.downloaded_blobs, 2);
        assert!(applied.backup_dir.is_some());
        let backup_dir = PathBuf::from(applied.backup_dir.unwrap());
        assert_eq!(
            fs::read(backup_dir.join("scenes").join("shot1.pmm")).unwrap(),
            b"STALE_LOCAL"
        );
        assert_eq!(
            fs::read(backup_dir.join("extra_local.txt")).unwrap(),
            b"LOCAL_ONLY"
        );
        assert_eq!(
            fs::read(restore_dir.join("scenes").join("shot1.pmm")).unwrap(),
            pmm_v2
        );
        assert_eq!(fs::read(restore_dir.join("cover.png")).unwrap(), tex_v1);
        assert!(!restore_dir.join("extra_local.txt").exists());

        nas_task.abort();
    }

    #[tokio::test]
    async fn project_pack_and_upload_cancellation_leaves_zero_committed_revision() {
        let tmp = TempDir::new().unwrap();
        let state = Arc::new(
            AppState::initialize_with_options(
                Some(&tmp.path().join("client_vault")),
                Some(&tmp.path().join("client_ws")),
                None,
                "desktop",
            )
            .unwrap(),
        );

        let hang_app = Router::new().route(
            "/api/blobs/check",
            post(|| async {
                tokio::time::sleep(Duration::from_secs(30)).await;
                Json(serde_json::json!({ "missing": [] }))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server_task = tokio::spawn(async move {
            let _ = axum::serve(listener, hang_app).await;
        });

        let mut settings = state.get_settings().unwrap();
        settings.remote_vault_url = format!("http://{addr}");
        state.update_settings(settings).unwrap();

        let src_dir = tmp.path().join("cancel_proj");
        fs::create_dir_all(&src_dir).unwrap();
        fs::write(src_dir.join("main.pmm"), b"PMM").unwrap();

        let st_run = Arc::clone(&state);
        let src_str = src_dir.to_string_lossy().to_string();
        let pack_task = tokio::spawn(async move {
            pack_and_upload_project(
                st_run,
                PackUploadProjectRequest {
                    slug: "cancel-proj".into(),
                    name: "Cancel Proj".into(),
                    project_type: Some("mmd_pv".into()),
                    status: Some("in_progress".into()),
                    description: None,
                    tags: None,
                    source_dir: src_str,
                    cover_path: None,
                    changelog: Some("should not commit".into()),
                    push_to_nas: Some(true),
                    branch_name: None,
                    parent_revision_no: None,
                    version_label: None,
                    is_release: None,
                    force_new_revision: None,
                },
            )
            .await
        });

        let mut cancelled_id = None;
        for _ in 0..100 {
            let snap = state.live_transfer_status();
            if let Some(t) = snap.tasks.iter().find(|t| {
                t.kind == "project_upload"
                    && t.status == "running"
                    && t.stage == "checking_remote"
            }) {
                let res = crate::v2_tools::cancel_transfer_task_by_id(&state, &t.id)
                    .await
                    .unwrap();
                assert!(res.ok && res.cancelled);
                cancelled_id = Some(t.id.clone());
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let cancelled_id = cancelled_id.expect("project_upload task should reach checking_remote");

        let pack_err = pack_task.await.unwrap().unwrap_err();
        assert_eq!(pack_err.status, StatusCode::CONFLICT);
        assert_eq!(pack_err.error_code, Some("TASK_CANCELLED"));
        assert_eq!(pack_err.message, CANCEL_UPLOAD_MSG);

        let final_snap = state.live_transfer_status();
        let task_after = final_snap
            .tasks
            .iter()
            .find(|t| t.id == cancelled_id)
            .unwrap();
        assert_eq!(task_after.status, "cancelled");
        assert!(!task_after.cancellable);

        assert!(get_project_sync(&state, "cancel-proj", None, true).is_err());

        server_task.abort();
    }

    #[tokio::test]
    async fn pack_upload_second_push_preserves_nas_references_and_syncs_back() {
        let tmp = TempDir::new().unwrap();

        let nas_state = Arc::new(
            AppState::initialize_with_options(
                Some(&tmp.path().join("nas_vault")),
                Some(&tmp.path().join("nas_ws")),
                None,
                "docker",
            )
            .unwrap(),
        );
        let nas_router = crate::http_server::build_router(Arc::clone(&nas_state), None);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let nas_url = format!("http://{}", listener.local_addr().unwrap());
        let nas_task = tokio::spawn(async move {
            let _ = axum::serve(listener, nas_router).await;
        });

        let pc_state = Arc::new(
            AppState::initialize_with_options(
                Some(&tmp.path().join("pc_vault")),
                Some(&tmp.path().join("pc_ws")),
                None,
                "desktop",
            )
            .unwrap(),
        );
        let mut settings = pc_state.get_settings().unwrap();
        settings.remote_vault_url = nas_url.clone();
        pc_state.update_settings(settings).unwrap();

        let src_dir = tmp.path().join("preserve_refs_proj");
        fs::create_dir_all(&src_dir).unwrap();
        fs::write(src_dir.join("main.pmm"), b"PMM_V1").unwrap();

        // Reject invalid control-char projectType upfront before scanning
        let bad_type = pack_and_upload_project(
            Arc::clone(&pc_state),
            PackUploadProjectRequest {
                slug: "preserve-refs".into(),
                name: "Preserve Refs".into(),
                project_type: Some("bad\ntype".into()),
                status: Some("in_progress".into()),
                description: None,
                tags: None,
                source_dir: src_dir.to_string_lossy().to_string(),
                cover_path: None,
                changelog: None,
                push_to_nas: Some(false),
                branch_name: None,
                parent_revision_no: None,
                version_label: None,
                is_release: None,
                force_new_revision: None,
            },
        )
        .await
        .unwrap_err();
        assert_eq!(bad_type.status, StatusCode::BAD_REQUEST);

        // Run #1: pack from PC with 0 refs (establishes local_existed = true)
        let r1 = pack_and_upload_project(
            Arc::clone(&pc_state),
            PackUploadProjectRequest {
                slug: "preserve-refs".into(),
                name: "Preserve Refs".into(),
                project_type: Some("mmd_pv".into()),
                status: Some("in_progress".into()),
                description: Some("Original desc".into()),
                tags: Some(vec!["tag-a".into()]),
                source_dir: src_dir.to_string_lossy().to_string(),
                cover_path: Some("cover.png".into()),
                changelog: Some("r1".into()),
                push_to_nas: Some(true),
                branch_name: None,
                parent_revision_no: None,
                version_label: None,
                is_release: None,
                force_new_revision: None,
            },
        )
        .await
        .unwrap();
        assert!(r1.remote_synced);
        assert!(r1.local_project.references.is_empty());

        // Add reference on NAS only (simulating Web UI / CLI / MCP write-through)
        upsert_project_reference_sync(
            &nas_state,
            "preserve-refs",
            UpsertProjectReferenceInput {
                id: Some("nas-ref-1".into()),
                project_slug: String::new(),
                ref_kind: "lut".into(),
                role_label: "grade".into(),
                target_type: "external".into(),
                target_id: "D:/luts/nas.cube".into(),
                target_commit_id: String::new(),
                target_branch: String::new(),
                display_name: "NAS LUT".into(),
                notes: String::new(),
                required: false,
            },
        )
        .unwrap();

        // Run #2: local SQLite still has 0 refs; description/tags/coverPath are None
        fs::write(src_dir.join("main.pmm"), b"PMM_V2").unwrap();
        let r2 = pack_and_upload_project(
            Arc::clone(&pc_state),
            PackUploadProjectRequest {
                slug: "preserve-refs".into(),
                name: "Preserve Refs".into(),
                project_type: Some("mmd_pv".into()),
                status: Some("rendering".into()),
                description: None,
                tags: None,
                source_dir: src_dir.to_string_lossy().to_string(),
                cover_path: None,
                changelog: Some("r2".into()),
                push_to_nas: Some(true),
                branch_name: None,
                parent_revision_no: None,
                version_label: None,
                is_release: None,
                force_new_revision: None,
            },
        )
        .await
        .unwrap();
        assert!(r2.remote_synced);
        // Existing metadata preserved when request fields are None
        assert_eq!(r2.local_project.project.description, "Original desc");
        assert_eq!(r2.local_project.project.tags, vec!["tag-a"]);
        assert_eq!(r2.local_project.project.cover_path, "cover.png");
        // NAS ref survived AND synced back into local SQLite / result!
        let nas_after_r2 = get_project_sync(&nas_state, "preserve-refs", None, false).unwrap();
        assert_eq!(nas_after_r2.references.len(), 1);
        assert_eq!(nas_after_r2.references[0].id, "nas-ref-1");
        assert_eq!(r2.local_project.references.len(), 1);
        assert_eq!(r2.local_project.references[0].id, "nas-ref-1");

        // Add a local-only ref on PC and a second remote-only ref on NAS
        upsert_project_reference_sync(
            &pc_state,
            "preserve-refs",
            UpsertProjectReferenceInput {
                id: Some("local-ref-2".into()),
                project_slug: String::new(),
                ref_kind: "audio".into(),
                role_label: "bgm".into(),
                target_type: "external".into(),
                target_id: "F:/audio/bgm.wav".into(),
                target_commit_id: String::new(),
                target_branch: String::new(),
                display_name: "BGM".into(),
                notes: String::new(),
                required: true,
            },
        )
        .unwrap();
        upsert_project_reference_sync(
            &nas_state,
            "preserve-refs",
            UpsertProjectReferenceInput {
                id: Some("nas-ref-3".into()),
                project_slug: String::new(),
                ref_kind: "doc".into(),
                role_label: "notes".into(),
                target_type: "external".into(),
                target_id: "D:/docs/script.md".into(),
                target_commit_id: String::new(),
                target_branch: String::new(),
                display_name: "Script".into(),
                notes: String::new(),
                required: false,
            },
        )
        .unwrap();

        // Run #3: merge preserves nas-ref-1 & nas-ref-3 while upserting local-ref-2
        fs::write(src_dir.join("main.pmm"), b"PMM_V3").unwrap();
        let r3 = pack_and_upload_project(
            Arc::clone(&pc_state),
            PackUploadProjectRequest {
                slug: "preserve-refs".into(),
                name: "Preserve Refs".into(),
                project_type: Some("mmd_pv".into()),
                status: Some("completed".into()),
                description: None,
                tags: None,
                source_dir: src_dir.to_string_lossy().to_string(),
                cover_path: None,
                changelog: Some("r3".into()),
                push_to_nas: Some(true),
                branch_name: None,
                parent_revision_no: None,
                version_label: None,
                is_release: None,
                force_new_revision: None,
            },
        )
        .await
        .unwrap();
        assert!(r3.remote_synced);
        let nas_after_r3 = get_project_sync(&nas_state, "preserve-refs", None, false).unwrap();
        let nas_ids: HashSet<String> = nas_after_r3
            .references
            .into_iter()
            .map(|r| r.id)
            .collect();
        let local_ids: HashSet<String> = r3
            .local_project
            .references
            .into_iter()
            .map(|r| r.id)
            .collect();
        for expected in ["nas-ref-1", "local-ref-2", "nas-ref-3"] {
            assert!(nas_ids.contains(expected), "NAS missing {expected}: {nas_ids:?}");
            assert!(local_ids.contains(expected), "local missing {expected}: {local_ids:?}");
        }

        nas_task.abort();
    }

    #[tokio::test]
    async fn project_version_http_endpoints_compare_refs_branch_rollback_prune() {
        let tmp = TempDir::new().unwrap();
        let state = Arc::new(
            AppState::initialize_with_options(
                Some(&tmp.path().join("vault")),
                Some(&tmp.path().join("ws")),
                None,
                "docker",
            )
            .unwrap(),
        );
        let app = crate::http_server::build_router(Arc::clone(&state), None);

        let a_v1 = b"A_V1_DATA";
        let a_v2 = b"A_V2_LONGER_DATA";
        let b_v1 = b"B_V1_OLD";
        let c_v2 = b"C_V2_NEW";
        let h_a1 = CasStore::hash_bytes(a_v1);
        let h_a2 = CasStore::hash_bytes(a_v2);
        let h_b1 = CasStore::hash_bytes(b_v1);
        let h_c2 = CasStore::hash_bytes(c_v2);
        state.put_verified_blob(&h_a1, a_v1).unwrap();
        state.put_verified_blob(&h_a2, a_v2).unwrap();
        state.put_verified_blob(&h_b1, b_v1).unwrap();
        state.put_verified_blob(&h_c2, c_v2).unwrap();

        // Commit r1 on main with versionLabel & isRelease & one reference
        let (st1, r1) = json_req(
            &app,
            "PUT",
            "/api/v2/projects/ver-http",
            Some(serde_json::json!({
                "name": "Version HTTP",
                "projectType": "mmd_pv",
                "status": "in_progress",
                "changelog": "initial",
                "branchName": "main",
                "versionLabel": "v1.0",
                "isRelease": true,
                "files": [
                    { "relPath": "a.pmm", "blake3Hash": h_a1, "rawSize": a_v1.len() },
                    { "relPath": "b.txt", "blake3Hash": h_b1, "rawSize": b_v1.len() }
                ],
                "references": [
                    {
                        "id": "ref-r1",
                        "refKind": "lut",
                        "targetType": "external",
                        "targetId": "D:/v1.cube",
                        "displayName": "LUT v1"
                    }
                ]
            })),
        )
        .await;
        assert_eq!(st1, StatusCode::OK, "r1 failed: {r1}");
        assert_eq!(r1["project"]["currentRevisionNo"], 1);
        assert_eq!(r1["project"]["activeBranch"], "main");
        assert_eq!(r1["revisions"][0]["versionLabel"], "v1.0");
        assert_eq!(r1["revisions"][0]["isRelease"], true);

        // Commit r2 on main: modify a.pmm, remove b.txt, add c.txt, change ref
        let (st2, r2) = json_req(
            &app,
            "PUT",
            "/api/v2/projects/ver-http",
            Some(serde_json::json!({
                "name": "Version HTTP",
                "projectType": "mmd_pv",
                "status": "in_progress",
                "changelog": "rev2",
                "files": [
                    { "relPath": "a.pmm", "blake3Hash": h_a2, "rawSize": a_v2.len() },
                    { "relPath": "c.txt", "blake3Hash": h_c2, "rawSize": c_v2.len() }
                ],
                "references": [
                    {
                        "id": "ref-r1",
                        "refKind": "lut",
                        "targetType": "external",
                        "targetId": "D:/v2.cube",
                        "displayName": "LUT v2"
                    }
                ]
            })),
        )
        .await;
        assert_eq!(st2, StatusCode::OK, "r2 failed: {r2}");
        assert_eq!(r2["project"]["currentRevisionNo"], 2);

        // 1. GET /compare?from=1&to=2
        let (st_cmp, cmp) = json_req(
            &app,
            "GET",
            "/api/v2/projects/ver-http/compare?from=1&to=2",
            None,
        )
        .await;
        assert_eq!(st_cmp, StatusCode::OK, "compare failed: {cmp}");
        assert_eq!(cmp["fromLabel"], "v1.0");
        assert_eq!(cmp["addedFiles"].as_array().unwrap().len(), 1);
        assert_eq!(cmp["modifiedFiles"].as_array().unwrap().len(), 1);
        assert_eq!(cmp["removedFiles"].as_array().unwrap().len(), 1);
        assert_eq!(cmp["refDiffs"].as_array().unwrap().len(), 1);

        // 2. POST /refs create branch `feat/cam` (with `/`) and tag `rel-1`, duplicate -> 409
        let (st_br, br) = json_req(
            &app,
            "POST",
            "/api/v2/projects/ver-http/refs",
            Some(serde_json::json!({
                "kind": "branch",
                "name": "feat/cam",
                "targetRevisionNo": 1
            })),
        )
        .await;
        assert_eq!(st_br, StatusCode::OK, "create branch failed: {br}");

        let (st_dup, dup) = json_req(
            &app,
            "POST",
            "/api/v2/projects/ver-http/refs",
            Some(serde_json::json!({
                "kind": "branch",
                "name": "feat/cam",
                "targetRevisionNo": 2
            })),
        )
        .await;
        assert_eq!(st_dup, StatusCode::CONFLICT, "expected 409: {dup}");
        assert_eq!(dup["errorCode"], "PROJECT_CONFLICT");

        let (st_tag, _) = json_req(
            &app,
            "POST",
            "/api/v2/projects/ver-http/refs",
            Some(serde_json::json!({
                "kind": "tag",
                "name": "rel-1",
                "targetRevisionNo": 1
            })),
        )
        .await;
        assert_eq!(st_tag, StatusCode::OK);

        // 3. POST /switch-branch to `feat/cam`, commit r3 with forceNewRevision=true and parentRevisionNo=1
        let (st_sw, sw) = json_req(
            &app,
            "POST",
            "/api/v2/projects/ver-http/switch-branch",
            Some(serde_json::json!({ "branchName": "feat/cam" })),
        )
        .await;
        assert_eq!(st_sw, StatusCode::OK, "switch failed: {sw}");
        assert_eq!(sw["project"]["activeBranch"], "feat/cam");
        assert_eq!(sw["project"]["currentRevisionNo"], 1);

        let (st_r3, r3) = json_req(
            &app,
            "PUT",
            "/api/v2/projects/ver-http",
            Some(serde_json::json!({
                "name": "Version HTTP",
                "projectType": "mmd_pv",
                "status": "in_progress",
                "changelog": "branch commit",
                "branchName": "feat/cam",
                "parentRevisionNo": 1,
                "forceNewRevision": true,
                "files": [
                    { "relPath": "a.pmm", "blake3Hash": h_a1, "rawSize": a_v1.len() },
                    { "relPath": "b.txt", "blake3Hash": h_b1, "rawSize": b_v1.len() }
                ]
            })),
        )
        .await;
        assert_eq!(st_r3, StatusCode::OK, "r3 failed: {r3}");
        assert_eq!(r3["project"]["currentRevisionNo"], 3);
        assert_eq!(r3["project"]["activeBranch"], "feat/cam");

        // 4. PATCH /revisions/3
        let (st_patch, patched) = json_req(
            &app,
            "PATCH",
            "/api/v2/projects/ver-http/revisions/3",
            Some(serde_json::json!({
                "versionLabel": "cam-wip",
                "changelog": "camera tweak",
                "isRelease": false
            })),
        )
        .await;
        assert_eq!(st_patch, StatusCode::OK, "patch failed: {patched}");
        let rev3 = patched["revisions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["revisionNo"] == 3)
            .unwrap();
        assert_eq!(rev3["versionLabel"], "cam-wip");
        assert_eq!(rev3["changelog"], "camera tweak");

        // 5. POST /rollback (omitting sourceNode verifies auto-population)
        let (st_rb, rb) = json_req(
            &app,
            "POST",
            "/api/v2/projects/ver-http/rollback",
            Some(serde_json::json!({
                "targetRevisionNo": 1,
                "branchName": "feat/cam",
                "restoreReferences": true,
                "versionLabel": "rb-v1"
            })),
        )
        .await;
        assert_eq!(st_rb, StatusCode::OK, "rollback failed: {rb}");
        assert_eq!(rb["project"]["currentRevisionNo"], 4);
        assert!(!rb["project"]["sourceNode"].as_str().unwrap().is_empty());
        assert_eq!(rb["references"][0]["targetId"], "D:/v1.cube");

        // 6. DELETE /refs?kind=branch&name=feat/cam while active -> 409; switch to main then delete -> 200
        let (st_del_active, _) = json_req(
            &app,
            "DELETE",
            "/api/v2/projects/ver-http/refs?kind=branch&name=feat%2Fcam",
            None,
        )
        .await;
        assert_eq!(st_del_active, StatusCode::CONFLICT);

        let (st_sw_main, _) = json_req(
            &app,
            "POST",
            "/api/v2/projects/ver-http/switch-branch",
            Some(serde_json::json!({ "branchName": "main" })),
        )
        .await;
        assert_eq!(st_sw_main, StatusCode::OK);

        let (st_del_main, _) = json_req(
            &app,
            "DELETE",
            "/api/v2/projects/ver-http/refs?kind=branch&name=main",
            None,
        )
        .await;
        assert_eq!(st_del_main, StatusCode::CONFLICT);

        let (st_del_feat, del_feat) = json_req(
            &app,
            "DELETE",
            "/api/v2/projects/ver-http/refs?kind=branch&name=feat/cam",
            None,
        )
        .await;
        assert_eq!(st_del_feat, StatusCode::OK, "delete feat/cam failed: {del_feat}");
        assert!(!del_feat["refs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["kind"] == "branch" && r["name"] == "feat/cam"));

        // 7. POST /prune: r3 and r4 are unprotected, r1 is release+tag, r2 is main+current
        let (st_prune, prune) = json_req(
            &app,
            "POST",
            "/api/v2/projects/ver-http/prune",
            Some(serde_json::json!({ "revisionNos": [1, 2, 3, 4] })),
        )
        .await;
        assert_eq!(st_prune, StatusCode::OK, "prune failed: {prune}");
        assert_eq!(prune["deletedRevisionNos"], serde_json::json!([3, 4]));
        assert_eq!(prune["skippedProtected"].as_array().unwrap().len(), 2);

        // Invalid slug -> 400
        let (st_bad_slug, _) = json_req(
            &app,
            "GET",
            "/api/v2/projects/BAD%20SLUG/compare?from=1&to=2",
            None,
        )
        .await;
        assert_eq!(st_bad_slug, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn pack_upload_branch_label_release_and_omits_local_parent_on_nas() {
        let tmp = TempDir::new().unwrap();

        let nas_state = Arc::new(
            AppState::initialize_with_options(
                Some(&tmp.path().join("nas_vault")),
                Some(&tmp.path().join("nas_ws")),
                None,
                "docker",
            )
            .unwrap(),
        );
        let nas_router = crate::http_server::build_router(Arc::clone(&nas_state), None);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let nas_url = format!("http://{}", listener.local_addr().unwrap());
        let nas_task = tokio::spawn(async move {
            let _ = axum::serve(listener, nas_router).await;
        });

        let pc_state = Arc::new(
            AppState::initialize_with_options(
                Some(&tmp.path().join("pc_vault")),
                Some(&tmp.path().join("pc_ws")),
                None,
                "desktop",
            )
            .unwrap(),
        );
        let mut settings = pc_state.get_settings().unwrap();
        settings.remote_vault_url = nas_url;
        pc_state.update_settings(settings).unwrap();

        let src_dir = tmp.path().join("branch_proj");
        fs::create_dir_all(&src_dir).unwrap();
        fs::write(src_dir.join("main.pmm"), b"PMM_V1").unwrap();

        // First push creates r1 on both PC and NAS
        let r1 = pack_and_upload_project(
            Arc::clone(&pc_state),
            PackUploadProjectRequest {
                slug: "branch-sync".into(),
                name: "Branch Sync".into(),
                project_type: Some("mmd_pv".into()),
                status: Some("in_progress".into()),
                description: None,
                tags: None,
                source_dir: src_dir.to_string_lossy().to_string(),
                cover_path: None,
                changelog: Some("r1 main".into()),
                push_to_nas: Some(true),
                branch_name: Some("main".into()),
                parent_revision_no: None,
                version_label: Some("v1.0".into()),
                is_release: Some(true),
                force_new_revision: None,
            },
        )
        .await
        .unwrap();
        assert!(r1.remote_synced, "r1 remote error: {:?}", r1.remote_error);
        assert_eq!(r1.local_project.revisions[0].version_label, "v1.0");
        assert!(r1.local_project.revisions[0].is_release);

        // Local-only r2 (push_to_nas = false) so local has r2 while NAS only has r1
        let r2_local = pack_and_upload_project(
            Arc::clone(&pc_state),
            PackUploadProjectRequest {
                slug: "branch-sync".into(),
                name: "Branch Sync".into(),
                project_type: Some("mmd_pv".into()),
                status: Some("in_progress".into()),
                description: None,
                tags: None,
                source_dir: src_dir.to_string_lossy().to_string(),
                cover_path: None,
                changelog: Some("local only force".into()),
                push_to_nas: Some(false),
                branch_name: Some("main".into()),
                parent_revision_no: Some(1),
                version_label: None,
                is_release: None,
                force_new_revision: Some(true),
            },
        )
        .await
        .unwrap();
        assert!(!r2_local.remote_synced);
        assert_eq!(r2_local.local_project.project.current_revision_no, 2);

        // Push on branch feat/lighting specifying local parent_revision_no = 2 (which does NOT exist on NAS!)
        fs::write(src_dir.join("main.pmm"), b"PMM_LIGHTING").unwrap();
        let r3 = pack_and_upload_project(
            Arc::clone(&pc_state),
            PackUploadProjectRequest {
                slug: "branch-sync".into(),
                name: "Branch Sync".into(),
                project_type: Some("mmd_pv".into()),
                status: Some("rendering".into()),
                description: None,
                tags: None,
                source_dir: src_dir.to_string_lossy().to_string(),
                cover_path: None,
                changelog: Some("lighting branch".into()),
                push_to_nas: Some(true),
                branch_name: Some("feat/lighting".into()),
                parent_revision_no: Some(2),
                version_label: Some("light-v1".into()),
                is_release: Some(false),
                force_new_revision: Some(false),
            },
        )
        .await
        .unwrap();
        assert!(r3.remote_synced, "NAS must succeed without local parent_revision_no: {:?}", r3.remote_error);
        assert_eq!(r3.local_project.project.active_branch, "feat/lighting");
        assert_eq!(r3.local_project.project.current_revision_no, 3);
        let nas_proj = get_project_sync(&nas_state, "branch-sync", None, false).unwrap();
        assert_eq!(nas_proj.project.active_branch, "feat/lighting");
        assert_eq!(nas_proj.project.current_revision_no, 2);
        let nas_rev = nas_proj
            .revisions
            .iter()
            .find(|r| r.revision_no == 2)
            .unwrap();
        assert_eq!(nas_rev.branch_name, "feat/lighting");
        assert_eq!(nas_rev.version_label, "light-v1");

        nas_task.abort();
    }

    #[tokio::test]
    async fn pack_upload_omitted_branch_targets_local_active_branch_and_preserves_release_flag() {
        let tmp = TempDir::new().unwrap();

        let nas_state = Arc::new(
            AppState::initialize_with_options(
                Some(&tmp.path().join("nas_vault")),
                Some(&tmp.path().join("nas_ws")),
                None,
                "docker",
            )
            .unwrap(),
        );
        let nas_router = crate::http_server::build_router(Arc::clone(&nas_state), None);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let nas_url = format!("http://{}", listener.local_addr().unwrap());
        let nas_task = tokio::spawn(async move {
            let _ = axum::serve(listener, nas_router).await;
        });

        let pc_state = Arc::new(
            AppState::initialize_with_options(
                Some(&tmp.path().join("pc_vault")),
                Some(&tmp.path().join("pc_ws")),
                None,
                "desktop",
            )
            .unwrap(),
        );
        let mut settings = pc_state.get_settings().unwrap();
        settings.remote_vault_url = nas_url;
        pc_state.update_settings(settings).unwrap();

        let src_dir = tmp.path().join("div_proj");
        fs::create_dir_all(&src_dir).unwrap();
        fs::write(src_dir.join("main.pmm"), b"PMM_MAIN_V1").unwrap();

        // 1. Seed r1 on main (marked release + version label) on both PC and NAS
        let r1 = pack_and_upload_project(
            Arc::clone(&pc_state),
            PackUploadProjectRequest {
                slug: "div-sync".into(),
                name: "Div Sync".into(),
                project_type: Some("mmd_pv".into()),
                status: Some("in_progress".into()),
                description: None,
                tags: None,
                source_dir: src_dir.to_string_lossy().to_string(),
                cover_path: None,
                changelog: Some("r1".into()),
                push_to_nas: Some(true),
                branch_name: Some("main".into()),
                parent_revision_no: None,
                version_label: Some("v1.0".into()),
                is_release: Some(true),
                force_new_revision: None,
            },
        )
        .await
        .unwrap();
        assert!(r1.remote_synced, "r1 remote error: {:?}", r1.remote_error);
        let main_r1_hash = r1.local_project.project.content_hash.clone();

        // 2. No-op re-upload with explicit is_release: Some(false) must NOT strip release flag on PC or NAS
        let noop = pack_and_upload_project(
            Arc::clone(&pc_state),
            PackUploadProjectRequest {
                slug: "div-sync".into(),
                name: "Div Sync".into(),
                project_type: Some("mmd_pv".into()),
                status: Some("in_progress".into()),
                description: None,
                tags: None,
                source_dir: src_dir.to_string_lossy().to_string(),
                cover_path: None,
                changelog: Some("noop".into()),
                push_to_nas: Some(true),
                branch_name: None,
                parent_revision_no: None,
                version_label: Some("".into()),
                is_release: Some(false),
                force_new_revision: Some(false),
            },
        )
        .await
        .unwrap();
        assert!(noop.remote_synced);
        assert_eq!(noop.local_project.project.current_revision_no, 1);
        assert!(noop.local_project.revisions[0].is_release);
        assert_eq!(noop.local_project.revisions[0].version_label, "v1.0");
        let nas_after_noop = get_project_sync(&nas_state, "div-sync", None, false).unwrap();
        assert!(nas_after_noop.revisions[0].is_release);
        assert_eq!(nas_after_noop.revisions[0].version_label, "v1.0");

        // 3. Diverged activeBranch: PC switches to feat/lighting while NAS remains on main
        create_project_ref_sync(
            &pc_state,
            "div-sync",
            CreateProjectRefInput {
                kind: "branch".into(),
                name: "feat/lighting".into(),
                target_revision_no: 1,
                force: false,
            },
        )
        .unwrap();
        switch_project_branch_sync(&pc_state, "div-sync", "feat/lighting").unwrap();

        fs::write(src_dir.join("main.pmm"), b"PMM_LIGHTING_V2").unwrap();
        let r2 = pack_and_upload_project(
            Arc::clone(&pc_state),
            PackUploadProjectRequest {
                slug: "div-sync".into(),
                name: "Div Sync".into(),
                project_type: Some("mmd_pv".into()),
                status: Some("rendering".into()),
                description: None,
                tags: None,
                source_dir: src_dir.to_string_lossy().to_string(),
                cover_path: None,
                changelog: Some("lighting edit".into()),
                push_to_nas: Some(true),
                branch_name: None, // Omitted! Must resolve to PC's activeBranch (feat/lighting) on NAS too
                parent_revision_no: None,
                version_label: None,
                is_release: Some(false),
                force_new_revision: Some(false),
            },
        )
        .await
        .unwrap();
        assert!(r2.remote_synced, "r2 remote error: {:?}", r2.remote_error);
        assert_eq!(r2.local_project.project.active_branch, "feat/lighting");
        let nas_after_r2 = get_project_sync(&nas_state, "div-sync", None, false).unwrap();
        assert_eq!(nas_after_r2.project.active_branch, "feat/lighting");
        let nas_main_ref = nas_after_r2
            .refs
            .iter()
            .find(|r| r.kind == "branch" && r.name == "main")
            .unwrap();
        assert_eq!(nas_main_ref.target_revision_no, 1, "NAS main branch must NOT be overwritten");
        let nas_main_rev = get_project_sync(&nas_state, "div-sync", Some(1), false).unwrap();
        assert_eq!(nas_main_rev.viewed_revision_no, Some(1));
        let rev1_meta = nas_main_rev
            .revisions
            .iter()
            .find(|r| r.revision_no == 1)
            .unwrap();
        assert_eq!(rev1_meta.content_hash, main_r1_hash);
        assert_eq!(
            nas_main_rev.files[0].blake3_hash,
            CasStore::hash_bytes(b"PMM_MAIN_V1")
        );
        let nas_feat_ref = nas_after_r2
            .refs
            .iter()
            .find(|r| r.kind == "branch" && r.name == "feat/lighting")
            .unwrap();
        assert_eq!(nas_feat_ref.target_revision_no, 2);

        nas_task.abort();
    }

    #[tokio::test]
    async fn pack_upload_streams_exact_wire_bytes_without_inflation_or_double_counting() {
        let tmp = TempDir::new().unwrap();

        let nas_state = Arc::new(
            AppState::initialize_with_options(
                Some(&tmp.path().join("nas_vault")),
                Some(&tmp.path().join("nas_ws")),
                None,
                "docker",
            )
            .unwrap(),
        );
        let nas_router = crate::http_server::build_router(Arc::clone(&nas_state), None);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let nas_url = format!("http://{}", listener.local_addr().unwrap());
        let nas_task = tokio::spawn(async move {
            let _ = axum::serve(listener, nas_router).await;
        });

        let pc_state = Arc::new(
            AppState::initialize_with_options(
                Some(&tmp.path().join("pc_vault")),
                Some(&tmp.path().join("pc_ws")),
                None,
                "desktop",
            )
            .unwrap(),
        );
        let mut settings = pc_state.get_settings().unwrap();
        settings.remote_vault_url = nas_url;
        pc_state.update_settings(settings).unwrap();

        let src_dir = tmp.path().join("compressible_proj");
        fs::create_dir_all(&src_dir).unwrap();
        let raw_payload = "PROJECT_COMPRESSIBLE_PAYLOAD_0123456789ABCDEF\n".repeat(12_000);
        let raw_size = raw_payload.len() as u64;
        fs::write(src_dir.join("scene.txt"), raw_payload.as_bytes()).unwrap();

        let res = pack_and_upload_project(
            Arc::clone(&pc_state),
            PackUploadProjectRequest {
                slug: "wire-telemetry-proj".into(),
                name: "Wire Telemetry Proj".into(),
                project_type: Some("general".into()),
                status: Some("in_progress".into()),
                description: None,
                tags: None,
                source_dir: src_dir.to_string_lossy().to_string(),
                cover_path: None,
                changelog: Some("compressible upload".into()),
                push_to_nas: Some(true),
                branch_name: Some("main".into()),
                parent_revision_no: None,
                version_label: None,
                is_release: None,
                force_new_revision: None,
            },
        )
        .await
        .unwrap();

        assert!(res.remote_synced, "remote error: {:?}", res.remote_error);
        assert_eq!(res.packed_batch_count, 1);
        assert!(res.packed_archive_bytes > 0);
        assert_eq!(res.uploaded_bytes, res.packed_archive_bytes);
        assert!(
            res.packed_archive_bytes * 5 < raw_size,
            "expected compressed wire bytes ({}) to be much smaller than raw ({raw_size})",
            res.packed_archive_bytes
        );

        let snap = pc_state.live_transfer_status();
        let task = snap
            .tasks
            .iter()
            .find(|t| t.kind == "project_upload")
            .expect("project_upload task should exist");
        assert_eq!(task.status, "succeeded");
        assert_eq!(task.total_bytes, Some(res.packed_archive_bytes));
        assert_eq!(task.transferred_bytes, res.packed_archive_bytes);

        nas_task.abort();

        // Fallback path: upload-bundle returns 404 after draining body, then single PUT sends raw/zst.
        use std::sync::atomic::AtomicU64;
        let bundle_wire = Arc::new(AtomicU64::new(0));
        let put_wire = Arc::new(AtomicU64::new(0));
        let bw = Arc::clone(&bundle_wire);
        let pw = Arc::clone(&put_wire);
        let fb_router = Router::new()
            .route(
                "/api/blobs/check",
                post(|Json(req): Json<BlobCheckRequest>| async move {
                    Json(BlobCheckResponse {
                        existing: Vec::new(),
                        missing: req.hashes,
                    })
                }),
            )
            .route(
                "/api/blobs/upload-bundle",
                post(move |body: axum::body::Bytes| {
                    let bw = Arc::clone(&bw);
                    async move {
                        bw.fetch_add(body.len() as u64, Ordering::SeqCst);
                        (StatusCode::NOT_FOUND, "not supported")
                    }
                }),
            )
            .route(
                "/api/blobs/:hash",
                axum::routing::put(move |body: axum::body::Bytes| {
                    let pw = Arc::clone(&pw);
                    async move {
                        pw.fetch_add(body.len() as u64, Ordering::SeqCst);
                        Json(serde_json::json!({ "ok": true }))
                    }
                }),
            )
            .route(
                "/api/v2/projects/:slug",
                axum::routing::put(|| async {
                    Json(serde_json::json!({ "ok": true }))
                }),
            );

        let fb_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let fb_url = format!("http://{}", fb_listener.local_addr().unwrap());
        let fb_task = tokio::spawn(async move {
            let _ = axum::serve(fb_listener, fb_router).await;
        });

        let fb_pc_state = Arc::new(
            AppState::initialize_with_options(
                Some(&tmp.path().join("fb_pc_vault")),
                Some(&tmp.path().join("fb_pc_ws")),
                None,
                "desktop",
            )
            .unwrap(),
        );
        let mut fb_settings = fb_pc_state.get_settings().unwrap();
        fb_settings.remote_vault_url = fb_url;
        fb_pc_state.update_settings(fb_settings).unwrap();

        let fb_res = pack_and_upload_project(
            Arc::clone(&fb_pc_state),
            PackUploadProjectRequest {
                slug: "wire-telemetry-fb".into(),
                name: "Wire Telemetry FB".into(),
                project_type: Some("general".into()),
                status: Some("in_progress".into()),
                description: None,
                tags: None,
                source_dir: src_dir.to_string_lossy().to_string(),
                cover_path: None,
                changelog: Some("fallback upload".into()),
                push_to_nas: Some(true),
                branch_name: Some("main".into()),
                parent_revision_no: None,
                version_label: None,
                is_release: None,
                force_new_revision: None,
            },
        )
        .await
        .unwrap();

        assert!(fb_res.remote_synced, "fb remote error: {:?}", fb_res.remote_error);
        assert_eq!(fb_res.packed_batch_count, 0);
        let zip_sent = bundle_wire.load(Ordering::SeqCst);
        let put_sent = put_wire.load(Ordering::SeqCst);
        assert!(zip_sent > 0 && put_sent > 0);
        assert_eq!(fb_res.uploaded_bytes, put_sent);
        assert!(put_sent * 5 < raw_size);

        let fb_snap = fb_pc_state.live_transfer_status();
        let fb_task_item = fb_snap
            .tasks
            .iter()
            .find(|t| t.kind == "project_upload")
            .expect("fallback project_upload task should exist");
        assert_eq!(fb_task_item.status, "succeeded");
        assert_eq!(fb_task_item.total_bytes, Some(zip_sent + put_sent));
        assert_eq!(fb_task_item.transferred_bytes, zip_sent + put_sent);

        fb_task.abort();
    }

    #[tokio::test]
    async fn project_accepts_over_20k_files_over_8gib_and_supports_file_pagination() {
        let tmp = TempDir::new().unwrap();
        let state = Arc::new(
            AppState::initialize_with_options(
                Some(&tmp.path().join("vault")),
                Some(&tmp.path().join("ws")),
                None,
                "server",
            )
            .unwrap(),
        );
        let app = crate::http_server::build_router(Arc::clone(&state), None);

        let fake_hash = CasStore::hash_bytes(b"huge-blob-placeholder");
        let giant_raw_size: u64 = 9 * 1024 * 1024 * 1024; // 9 GiB (> old 8 GiB cap)
        {
            let engine = state.lock_engine().unwrap();
            engine
                .db()
                .ensure_blobs_present_batch(&[(
                    fake_hash.clone(),
                    giant_raw_size,
                    16,
                    CompressionKind::None,
                )])
                .unwrap();
        }

        // 1. Rejects i64 overflow safely even without file count/size caps
        let (st_overflow, _) = json_req(
            &app,
            "PUT",
            "/api/v2/projects/overflow-proj",
            Some(serde_json::json!({
                "name": "Overflow",
                "files": [
                    { "relPath": "a.bin", "blake3Hash": fake_hash, "rawSize": (i64::MAX as u64) },
                    { "relPath": "b.bin", "blake3Hash": fake_hash, "rawSize": 1u64 }
                ]
            })),
        )
        .await;
        assert_eq!(st_overflow, StatusCode::BAD_REQUEST);

        // 2. Accepts > 20,000 files and > 8 GiB total size without rejection
        let file_count = 20_005usize;
        let files: Vec<serde_json::Value> = (0..file_count)
            .map(|i| {
                serde_json::json!({
                    "relPath": format!("assets/f_{i:05}.bin"),
                    "blake3Hash": fake_hash,
                    "rawSize": giant_raw_size
                })
            })
            .collect();
        let body = serde_json::json!({
            "name": "Huge Project",
            "projectType": "general",
            "status": "in_progress",
            "files": files
        });
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v2/projects/huge-proj")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let put_bytes = to_bytes(resp.into_body(), 16 * 1024 * 1024).await.unwrap();
        let put_val: serde_json::Value = serde_json::from_slice(&put_bytes).unwrap();
        assert_eq!(put_val["project"]["fileCount"], file_count);
        assert_eq!(put_val["files"].as_array().unwrap().len(), file_count);

        // 3. GET with includeFiles=false skips loading file rows
        let (st_no_files, no_files) = json_req(
            &app,
            "GET",
            "/api/v2/projects/huge-proj?includeFiles=false",
            None,
        )
        .await;
        assert_eq!(st_no_files, StatusCode::OK);
        assert_eq!(no_files["project"]["fileCount"], file_count);
        assert_eq!(no_files["files"].as_array().unwrap().len(), 0);

        // 4. GET with filesOffset & filesLimit returns exact sorted slice
        let (st_page, page) = json_req(
            &app,
            "GET",
            "/api/v2/projects/huge-proj?filesOffset=10&filesLimit=25",
            None,
        )
        .await;
        assert_eq!(st_page, StatusCode::OK);
        let page_files = page["files"].as_array().unwrap();
        assert_eq!(page_files.len(), 25);
        assert_eq!(page_files[0]["relPath"], "assets/f_00010.bin");
        assert_eq!(page_files[24]["relPath"], "assets/f_00034.bin");
    }
}
