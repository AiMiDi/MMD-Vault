use crate::api_types::{BlobCheckRequest, BlobCheckResponse};
use crate::image_meta::content_type_for_path;
use crate::service::{ApiError, AppState};
use crate::sync_client::{
    apply_remote_auth, detect_cloudflare_access_block, preview_utf8, same_origin_redirect_policy,
    RemoteAuthHeaders,
};
use crate::transfer_telemetry::{wire_size_delta, CountingDownloadReader};
use crate::v2_downloads::build_content_disposition;
use crate::v2_mirror::{detect_local_software_paths_with_state, resolve_remote_tool_endpoint};
use crate::v2_streaming::body_from_blocking_reader;
use axum::extract::{DefaultBodyLimit, Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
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
    is_valid_tool_kind, is_valid_tool_slug, normalize_rel_path, CasStore, CompressionKind,
    ToolBundleDetail, ToolBundleFileEntry, ToolBundleFileRefInput, ToolBundleSummary,
    UpsertToolBundleRevisionInput, VaultError, TOOL_BUNDLE_KINDS,
};
use zip::{ZipArchive, ZipWriter};

const TOOL_MANIFEST_BODY_LIMIT: usize = 16 * 1024 * 1024;
const TOOL_BUNDLE_UPLOAD_BODY_LIMIT: usize = 128 * 1024 * 1024; // 128 MiB
const MAX_UPLOAD_BUNDLE_ENTRIES: usize = 4_096;
const MAX_UPLOAD_BUNDLE_ENTRY_BYTES: u64 = 128 * 1024 * 1024; // 128 MiB
const MAX_UPLOAD_BUNDLE_TOTAL_EXTRACTED_BYTES: u64 = 256 * 1024 * 1024; // 256 MiB
const TOOL_DOWNLOAD_BUNDLE_MAX_HASHES: usize = 1024;
const TOOL_DOWNLOAD_BUNDLE_MAX_UNCOMPRESSED_BYTES: u64 = 64 * 1024 * 1024; // 64 MiB
const TOOL_DOWNLOAD_BUNDLE_MAX_WIRE_BYTES: u64 =
    TOOL_DOWNLOAD_BUNDLE_MAX_UNCOMPRESSED_BYTES + 16 * 1024 * 1024;
const TOOL_UPLOAD_BATCH_MAX_RAW_BYTES: u64 = 48 * 1024 * 1024; // 48 MiB
const TOOL_UPLOAD_BATCH_MAX_FILES: usize = 1_000;
const TOOL_UPLOAD_SINGLE_STREAM_THRESHOLD: u64 = 64 * 1024 * 1024; // 64 MiB
const TOOL_DOWNLOAD_BATCH_MAX_HASHES: usize = 1024;
const TOOL_DOWNLOAD_BATCH_MAX_RAW_BYTES: u64 = 64 * 1024 * 1024; // 64 MiB
const TOOL_UPLOAD_FALLBACK_CONCURRENCY: usize = 4;
const TOOL_STREAM_IO_BUF_SIZE: usize = 64 * 1024; // 64 KiB
const MAX_TOOL_BUNDLE_FILES: usize = 20_000;
const MAX_TOOL_BUNDLE_BYTES: u64 = 2 * 1024 * 1024 * 1024; // 2 GiB
const BLOB_CHECK_BATCH_SIZE: usize = 500;
const DIFF_SAMPLE_LIMIT: usize = 20;
const DISCOVERY_SCAN_CAP: usize = 25_000;
const BACKUP_DIR_PREFIX: &str = ".mv-tool-backup-";

// -----------------------------------------------------------------------------
// Axum Router
// -----------------------------------------------------------------------------

pub fn tool_routes() -> Router<Arc<AppState>> {
    let manifest_routes = Router::new()
        .route("/api/v2/tools", get(handle_list_tools))
        .route(
            "/api/v2/tools/local/discover",
            post(handle_local_discover_tools),
        )
        .route(
            "/api/v2/tools/local/pack-and-upload",
            post(handle_local_pack_and_upload),
        )
        .route(
            "/api/v2/tools/local/preview-align",
            post(handle_local_preview_align),
        )
        .route(
            "/api/v2/tools/local/apply-align",
            post(handle_local_apply_align),
        )
        .route(
            "/api/v2/tools/blobs/download-bundle",
            post(handle_download_bundle),
        )
        .route(
            "/api/v2/tools/:slug",
            get(handle_get_tool)
                .put(handle_upsert_tool)
                .delete(handle_delete_tool),
        )
        .route(
            "/api/v2/tools/:slug/files/*rel_path",
            get(handle_get_tool_file),
        )
        .layer(DefaultBodyLimit::max(TOOL_MANIFEST_BODY_LIMIT));

    let upload_bundle_route = Router::new()
        .route(
            "/api/v2/tools/blobs/upload-bundle",
            post(handle_upload_bundle),
        )
        .layer(DefaultBodyLimit::max(TOOL_BUNDLE_UPLOAD_BODY_LIMIT));

    manifest_routes.merge(upload_bundle_route)
}

// -----------------------------------------------------------------------------
// DTOs (strict camelCase contract matching frontend #315)
// -----------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListToolsQuery {
    pub kind: Option<String>,
    #[serde(default, alias = "include_deleted")]
    pub include_deleted: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolListResponse {
    pub bundles: Vec<ToolBundleSummary>,
    pub total: usize,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetToolQuery {
    #[serde(default, alias = "revision_no")]
    pub revision_no: Option<u64>,
    #[serde(default, alias = "include_deleted")]
    pub include_deleted: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetToolFileQuery {
    #[serde(default, alias = "revision_no")]
    pub revision_no: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteToolResponse {
    pub ok: bool,
    pub slug: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalPmxEditorSource {
    pub detected: bool,
    pub exe_path: String,
    pub root_dir: String,
    pub has_plugin_dir: bool,
    pub has_data_dir: bool,
    pub has_pmx_agent: bool,
    pub plugin_count: usize,
    pub estimated_full_files: usize,
    pub estimated_plugin_files: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalBlenderAddonItem {
    pub name: String,
    pub rel_path: String,
    pub is_dir: bool,
    pub kind: String, // "addon" | "extension"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalBlenderVersionSource {
    pub version: String,
    pub base_dir: String,
    pub addons_dir: String,
    pub addons_exists: bool,
    pub addon_items: Vec<LocalBlenderAddonItem>,
    pub extensions_dir: String,
    pub extensions_exists: bool,
    pub extension_items: Vec<LocalBlenderAddonItem>,
    pub config_dir: String,
    pub has_userpref: bool,
    pub has_startup: bool,
    #[serde(default)]
    pub is_portable: bool,
    #[serde(default)]
    pub config_dir_exists: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalToolDiscoveryResult {
    pub pmx_editor: LocalPmxEditorSource,
    pub blender_versions: Vec<LocalBlenderVersionSource>,
    pub platform: String,
    #[serde(default)]
    pub default_blender_config_root: String,
    #[serde(default)]
    pub configured_blender_exe: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackUploadToolRequest {
    pub slug: String,
    pub name: String,
    pub kind: String,
    pub target_app: String,
    #[serde(default)]
    pub target_version: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub changelog: Option<String>,
    pub source_dir: String,
    #[serde(default)]
    pub selected_items: Option<Vec<String>>,
    #[serde(default)]
    pub include_blender_config: Option<bool>,
    #[serde(default)]
    pub push_to_nas: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackUploadToolResult {
    pub ok: bool,
    pub local_bundle: ToolBundleDetail,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolUploadBundleResponse {
    pub ok: bool,
    pub stored_blobs: usize,
    pub skipped_blobs: usize,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDownloadBundleRequest {
    pub hashes: Vec<String>,
    #[serde(default)]
    pub accept_zstd_entries: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelTransferTaskResponse {
    pub ok: bool,
    pub cancelled: bool,
    pub task_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolAlignRequest {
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
pub struct ToolAlignPreview {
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
pub struct ToolAlignApplyResult {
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
    pub auto_configured_exe_path: Option<String>,
    pub message: String,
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

fn is_valid_blake3_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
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

/// Cancels either an in-memory cancellable telemetry task (`tool_upload:*`, `tool_align:*`, etc.)
/// or a SQLite background job (accepting either `"job:<id>"` or raw `<id>`).
pub async fn cancel_transfer_task_by_id(
    state: &Arc<AppState>,
    task_id: &str,
) -> Result<CancelTransferTaskResponse, ApiError> {
    let clean = task_id.trim();
    if clean.is_empty() {
        return Err(ApiError::bad_request("taskId 不能为空"));
    }
    if state.transfers.cancel_task(clean) {
        return Ok(CancelTransferTaskResponse {
            ok: true,
            cancelled: true,
            task_id: clean.to_string(),
        });
    }
    let job_id = state
        .transfers
        .job_id_for_task(clean)
        .unwrap_or_else(|| clean.strip_prefix("job:").unwrap_or(clean).trim().to_string());
    let cancelled = if job_id.is_empty() {
        false
    } else {
        let st = Arc::clone(state);
        run_blocking_tool(move || match st.cancel_job_v2(&job_id) {
            Ok(_) => Ok(true),
            Err(e) if e.status == StatusCode::NOT_FOUND => Ok(false),
            Err(e) => Err(e),
        })
        .await?
    };
    Ok(CancelTransferTaskResponse {
        ok: true,
        cancelled,
        task_id: clean.to_string(),
    })
}

fn ensure_not_docker(state: &AppState) -> Result<(), ApiError> {
    if state.runtime_mode() == "docker" {
        return Err(ApiError::forbidden(
            "Docker 服务端模式不支持本机工具探测、打包或本地对齐操作，请在桌面客户端执行。",
        ));
    }
    Ok(())
}

fn map_tool_error(err: VaultError) -> ApiError {
    match err {
        VaultError::BlobMissing { hash, .. } => {
            let mut extra = serde_json::Map::new();
            extra.insert("blake3Hash".to_string(), serde_json::json!(hash));
            ApiError {
                status: StatusCode::UNPROCESSABLE_ENTITY,
                message: format!("Tool bundle references missing blob: {hash}"),
                error_code: Some("BLOB_MISSING"),
                extra: Some(extra),
            }
        }
        VaultError::Conflict(msg) => ApiError::conflict_code("TOOL_BUNDLE_CONFLICT", msg, None),
        other => ApiError::from(other),
    }
}

fn build_tool_http_client() -> Result<reqwest::Client, ApiError> {
    reqwest::Client::builder()
        .redirect(same_origin_redirect_policy())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(|e| ApiError::internal(format!("Failed to build HTTP client: {e}")))
}

async fn run_blocking_tool<F, T>(f: F) -> Result<T, ApiError>
where
    F: FnOnce() -> Result<T, ApiError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::internal(format!("Tool worker task join error: {e}")))?
}

// -----------------------------------------------------------------------------
// Path Safety, Symlink / Reparse Point Checks & Filtering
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

pub(crate) fn normalize_and_check_safe_dir_str(raw: &str, label: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ApiError::bad_request(format!("{label} 不能为空")));
    }
    if trimmed.contains('\0') {
        return Err(ApiError::bad_request(format!("{label} 包含非法空字节")));
    }
    if trimmed.starts_with(r"\\?\")
        || trimmed.starts_with(r"\\.\")
        || trimmed.starts_with("//?/")
        || trimmed.starts_with("//./")
    {
        return Err(ApiError::bad_request(format!(
            "拒绝操作 Verbatim 或设备命名空间路径 ({label}): {trimmed}"
        )));
    }

    let bytes = trimmed.as_bytes();
    let is_win_drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    let is_posix_abs = trimmed.starts_with('/');
    let is_unc = trimmed.starts_with(r"\\") || trimmed.starts_with("//");

    if !is_win_drive && !is_posix_abs && !is_unc {
        return Err(ApiError::bad_request(format!(
            "{label} 必须是绝对路径: {trimmed}"
        )));
    }

    let (prefix, rest) = if is_win_drive {
        let drive = (bytes[0] as char).to_ascii_lowercase();
        let after = &trimmed[2..];
        if !after.is_empty() && !after.starts_with('/') && !after.starts_with('\\') {
            return Err(ApiError::bad_request(format!(
                "{label} 必须是盘符绝对路径: {trimmed}"
            )));
        }
        (format!("{drive}:/"), after)
    } else if is_unc {
        return Err(ApiError::bad_request(format!(
            "拒绝操作网络共享/UNC 根路径 ({label}): {trimmed}"
        )));
    } else {
        ("/".to_string(), trimmed)
    };

    let mut segs: Vec<String> = Vec::new();
    for seg in rest.split(['/', '\\']) {
        if seg.is_empty() {
            continue;
        }
        if seg == "." || seg == ".." {
            return Err(ApiError::bad_request(format!(
                "{label} 不允许包含 '.' 或 '..' 路径分量: {trimmed}"
            )));
        }
        segs.push(seg.to_ascii_lowercase());
    }

    if segs.is_empty() {
        return Err(ApiError::bad_request(format!(
            "拒绝操作危险的根目录 ({label}): {trimmed}"
        )));
    }

    let norm = format!("{prefix}{}", segs.join("/"));

    if is_win_drive {
        let drive = &prefix[..1];
        let win_root = format!("{drive}:/windows");
        let users_root = format!("{drive}:/users");
        let pf = format!("{drive}:/program files");
        let pf86 = format!("{drive}:/program files (x86)");
        let pd = format!("{drive}:/programdata");
        if norm == win_root
            || norm.starts_with(&format!("{win_root}/"))
            || norm == users_root
            || norm == pf
            || norm == pf86
            || norm == pd
        {
            return Err(ApiError::bad_request(format!(
                "拒绝操作危险的系统或根目录 ({label}): {trimmed}"
            )));
        }
    } else {
        const BLOCKED_EXACT: &[&str] = &["/", "/home", "/root", "/tmp", "/var"];
        const BLOCKED_SUBTREE: &[&str] = &[
            "/etc", "/usr", "/bin", "/sbin", "/lib", "/lib64", "/boot", "/dev", "/proc", "/sys",
        ];
        if BLOCKED_EXACT.contains(&norm.as_str())
            || BLOCKED_SUBTREE
                .iter()
                .any(|d| norm == *d || norm.starts_with(&format!("{d}/")))
        {
            return Err(ApiError::bad_request(format!(
                "拒绝操作危险的系统或根目录 ({label}): {trimmed}"
            )));
        }
    }

    Ok(norm)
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

fn check_ancestors_and_self_no_reparse(path: &Path, label: &str) -> Result<(), ApiError> {
    let mut cur = PathBuf::new();
    for comp in path.components() {
        cur.push(comp.as_os_str());
        if matches!(comp, Component::Prefix(_) | Component::RootDir) {
            continue;
        }
        // On macOS, /var and /tmp are system symlinks to /private/{var,tmp}.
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
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                // Continue building the target path for remaining segments that don't exist yet.
            }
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

fn normalize_selected_item(raw: &str) -> Result<String, ApiError> {
    let replaced = raw.trim().replace('\\', "/");
    let trimmed = replaced.trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(ApiError::bad_request("selectedItems 包含空项"));
    }
    if trimmed.starts_with('/') || trimmed.contains(':') || trimmed.contains('\0') {
        return Err(ApiError::bad_request(format!(
            "selectedItems 含非法绝对路径或盘符: {raw}"
        )));
    }
    normalize_rel_path(trimmed)
        .map_err(|e| ApiError::bad_request(format!("selectedItems 路径非法 '{raw}': {e}")))
}

fn should_skip_dir_name(name: &str, is_top_level: bool, kind: &str) -> bool {
    if name.eq_ignore_ascii_case("__pycache__")
        || name.eq_ignore_ascii_case(".git")
        || name.eq_ignore_ascii_case(".blender_ext")
        || name.to_ascii_lowercase().starts_with(BACKUP_DIR_PREFIX)
    {
        return true;
    }
    if is_top_level
        && (kind == "pmxeditor_full" || kind == "pmxeditor_plugins")
        && name.eq_ignore_ascii_case("backup")
    {
        return true;
    }
    false
}

fn should_skip_file_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "recent-files.txt" | "recents.toml" | "platform_support.txt" | "thumbs.db" | ".ds_store"
    ) {
        return true;
    }
    if let Some(ext) = Path::new(&lower).extension().and_then(|e| e.to_str()) {
        if matches!(ext, "pyc" | "pyo" | "log" | "tmp") {
            return true;
        }
    }
    false
}

fn first_segment(rel_path: &str) -> &str {
    rel_path.split('/').next().unwrap_or(rel_path)
}

fn is_blender_config_rel(rel_path: &str) -> bool {
    rel_path.eq_ignore_ascii_case("config/userpref.blend")
        || rel_path.eq_ignore_ascii_case("config/startup.blend")
}

fn is_rel_in_pmx_plugin_scope(rel_path: &str) -> bool {
    let seg = first_segment(rel_path);
    seg.eq_ignore_ascii_case("_plugin")
        || seg.eq_ignore_ascii_case("_data")
        || seg.eq_ignore_ascii_case("pmxagent")
}

fn is_rel_in_blender_addon_scope(rel_path: &str) -> bool {
    let lower = rel_path.to_ascii_lowercase();
    lower.starts_with("scripts/addons/") || lower.starts_with("extensions/user_default/")
}

fn matches_selected_prefix(rel_path: &str, selected: &[String]) -> bool {
    selected.iter().any(|item| {
        rel_path.eq_ignore_ascii_case(item)
            || (rel_path.len() > item.len()
                && rel_path.as_bytes()[item.len()] == b'/'
                && rel_path[..item.len()].eq_ignore_ascii_case(item))
    })
}

fn should_include_for_pack(
    rel_path: &str,
    kind: &str,
    selected_items: &[String],
    include_blender_config: bool,
) -> bool {
    match kind {
        "pmxeditor_plugins" => {
            if is_rel_in_pmx_plugin_scope(rel_path) {
                return true;
            }
            if !rel_path.contains('/') {
                if let Some(ext) = Path::new(rel_path).extension().and_then(|e| e.to_str()) {
                    return matches!(
                        ext.to_ascii_lowercase().as_str(),
                        "config" | "xml" | "ini"
                    );
                }
            }
            false
        }
        "blender_addons" => {
            if include_blender_config && is_blender_config_rel(rel_path) {
                return true;
            }
            if !selected_items.is_empty() {
                return matches_selected_prefix(rel_path, selected_items);
            }
            is_rel_in_blender_addon_scope(rel_path)
        }
        _ => true,
    }
}

fn should_include_for_local_only(rel_path: &str, kind: &str) -> bool {
    match kind {
        "pmxeditor_plugins" => is_rel_in_pmx_plugin_scope(rel_path),
        "blender_addons" => is_rel_in_blender_addon_scope(rel_path),
        _ => true,
    }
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
struct ScannedToolFile {
    rel_path: String,
    abs_path: PathBuf,
    raw_size: u64,
    is_executable: bool,
}

fn scan_source_dir_for_pack(
    source_dir: &Path,
    kind: &str,
    selected_items: &[String],
    include_blender_config: bool,
    cancel_flag: Option<&AtomicBool>,
) -> Result<Vec<ScannedToolFile>, ApiError> {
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
            check_cancelled(flag, "已取消打包上传")?;
        }
        let entries = fs::read_dir(&dir_path).map_err(|e| {
            ApiError::bad_request(format!("读取目录失败 {}: {e}", dir_path.display()))
        })?;
        let is_top_level = rel_prefix.is_empty();

        for entry_res in entries {
            visited_entries += 1;
            if visited_entries % 64 == 0 {
                if let Some(flag) = cancel_flag {
                    check_cancelled(flag, "已取消打包上传")?;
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

            // Skip auto-ignored dirs before symlink refusal so unrelated Backup/ or .git/
            // entries don't block valid packs.
            let rel_path = if rel_prefix.is_empty() {
                name.clone()
            } else {
                format!("{rel_prefix}/{name}")
            };

            let dir_in_scope = |rp: &str| -> bool {
                if kind == "blender_addons" && !selected_items.is_empty() {
                    selected_items.iter().any(|sel| {
                        sel.eq_ignore_ascii_case(rp)
                            || (sel.len() > rp.len()
                                && sel.as_bytes()[rp.len()] == b'/'
                                && sel[..rp.len()].eq_ignore_ascii_case(rp))
                            || (rp.len() > sel.len()
                                && rp.as_bytes()[sel.len()] == b'/'
                                && rp[..sel.len()].eq_ignore_ascii_case(sel))
                    }) || (include_blender_config && rp.eq_ignore_ascii_case("config"))
                } else if kind == "blender_addons" {
                    let lower = rp.to_ascii_lowercase();
                    lower == "scripts"
                        || lower == "scripts/addons"
                        || lower.starts_with("scripts/addons/")
                        || lower == "extensions"
                        || lower == "extensions/user_default"
                        || lower.starts_with("extensions/user_default/")
                        || (include_blender_config && lower == "config")
                } else if kind == "pmxeditor_plugins" {
                    is_rel_in_pmx_plugin_scope(rp)
                } else {
                    true
                }
            };

            // Skip auto-ignored names and out-of-scope entries BEFORE symlink refusal so
            // unrelated sibling symlinks (e.g. dev addons outside selectedItems) don't block
            // selective packs, while strictly refusing ANY symlink/reparse point in scope.
            if should_skip_dir_name(&name, is_top_level, kind)
                || (!entry_meta.is_dir() && should_skip_file_name(&name))
            {
                continue;
            }
            if is_symlink_or_reparse_point(&entry_meta) {
                if !dir_in_scope(&rel_path)
                    && !should_include_for_pack(
                        &rel_path,
                        kind,
                        selected_items,
                        include_blender_config,
                    )
                {
                    continue;
                }
                return Err(ApiError::bad_request(format!(
                    "拒绝打包符号链接或重解析点: {}",
                    path.display()
                )));
            }
            if entry_meta.is_dir() {
                if !dir_in_scope(&rel_path) {
                    continue;
                }
                stack.push((path, rel_path));
                continue;
            }
            if !entry_meta.is_file() {
                continue;
            }
            if !should_include_for_pack(&rel_path, kind, selected_items, include_blender_config) {
                continue;
            }

            let normalized = normalize_rel_path(&rel_path).map_err(|e| {
                ApiError::bad_request(format!("文件名不合法 '{rel_path}': {e}"))
            })?;
            let size = entry_meta.len();
            if files.len() >= MAX_TOOL_BUNDLE_FILES {
                return Err(ApiError::bad_request(format!(
                    "工具包文件数超过上限 ({MAX_TOOL_BUNDLE_FILES})，请改用精简模式或分批打包。"
                )));
            }
            total_bytes = total_bytes.checked_add(size).ok_or_else(|| {
                ApiError::bad_request("工具包总大小溢出")
            })?;
            if total_bytes > MAX_TOOL_BUNDLE_BYTES {
                return Err(ApiError::bad_request(
                    "工具包总体积超过 2 GiB 上限，请缩减打包范围。",
                ));
            }
            files.push(ScannedToolFile {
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

fn scan_existing_files_for_align(
    target_dir: &Path,
    kind: &str,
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
        let is_top_level = rel_prefix.is_empty();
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
                if should_skip_dir_name(&name, is_top_level, kind) {
                    continue;
                }
                let rel_path = if rel_prefix.is_empty() {
                    name
                } else {
                    format!("{rel_prefix}/{name}")
                };
                if kind == "blender_addons" {
                    let lower = rel_path.to_ascii_lowercase();
                    let keep = lower == "scripts"
                        || lower == "scripts/addons"
                        || lower.starts_with("scripts/addons/")
                        || lower == "extensions"
                        || lower == "extensions/user_default"
                        || lower.starts_with("extensions/user_default/");
                    if !keep {
                        continue;
                    }
                } else if kind == "pmxeditor_plugins" && !is_rel_in_pmx_plugin_scope(&rel_path) {
                    continue;
                }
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
            if !should_include_for_local_only(&rel_path, kind) {
                continue;
            }
            let key = rel_path_match_key(&rel_path);
            out.insert(key, (rel_path, path, meta.len()));
        }
    }
    Ok(out)
}

// -----------------------------------------------------------------------------
// Shared Vault CRUD Operations (reused by HTTP, IPC, and MCP)
// -----------------------------------------------------------------------------

pub(crate) fn list_tool_bundles_sync(
    state: &AppState,
    kind: Option<&str>,
    include_deleted: bool,
) -> Result<ToolListResponse, ApiError> {
    let kind_clean = kind.map(str::trim).filter(|s| !s.is_empty());
    if let Some(k) = kind_clean {
        if !is_valid_tool_kind(k) {
            return Err(ApiError::bad_request(format!(
                "Invalid tool bundle kind '{k}': expected one of {}",
                TOOL_BUNDLE_KINDS.join(", ")
            )));
        }
    }
    let engine = state.lock_engine()?;
    let bundles = engine
        .list_tool_bundles(kind_clean, include_deleted)
        .map_err(map_tool_error)?;
    let total = bundles.len();
    Ok(ToolListResponse { bundles, total })
}

pub(crate) fn get_tool_bundle_sync(
    state: &AppState,
    slug: &str,
    revision_no: Option<u64>,
    include_deleted: bool,
) -> Result<ToolBundleDetail, ApiError> {
    let slug_clean = slug.trim();
    if !is_valid_tool_slug(slug_clean) {
        return Err(ApiError::bad_request(format!(
            "Invalid tool bundle slug '{slug_clean}'"
        )));
    }
    let engine = state.lock_engine()?;
    engine
        .get_tool_bundle(slug_clean, revision_no, include_deleted)
        .map_err(map_tool_error)
}

pub(crate) fn delete_tool_bundle_sync(
    state: &AppState,
    slug: &str,
) -> Result<DeleteToolResponse, ApiError> {
    let slug_clean = slug.trim();
    if !is_valid_tool_slug(slug_clean) {
        return Err(ApiError::bad_request(format!(
            "Invalid tool bundle slug '{slug_clean}'"
        )));
    }
    let engine = state.lock_engine()?;
    let deleted = engine
        .delete_tool_bundle(slug_clean)
        .map_err(map_tool_error)?;
    if !deleted {
        return Err(ApiError::not_found(format!(
            "Tool bundle not found: {slug_clean}"
        )));
    }
    Ok(DeleteToolResponse {
        ok: true,
        slug: slug_clean.to_string(),
    })
}

// -----------------------------------------------------------------------------
// Local PE & Blender Discovery
// -----------------------------------------------------------------------------

fn default_blender_config_root() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("APPDATA")
            .map(|p| PathBuf::from(p).join("Blender Foundation").join("Blender"))
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|p| {
            PathBuf::from(p)
                .join("Library")
                .join("Application Support")
                .join("Blender")
        })
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .filter(|s| !s.is_empty())
            .map(|p| PathBuf::from(p).join("blender"))
            .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".config").join("blender")))
    }
}

fn is_version_dir_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || !bytes[0].is_ascii_digit() {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_digit() || *b == b'.' || *b == b'-' || *b == b'_')
}

fn parse_version_sort_key(ver: &str) -> Vec<u64> {
    ver.split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<u64>().ok())
        .collect()
}

fn list_immediate_blender_items(dir: &Path, rel_prefix: &str, kind: &str) -> Vec<LocalBlenderAddonItem> {
    let mut items = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return items;
    };
    for entry_res in entries {
        let Ok(entry) = entry_res else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().to_string();
        if name.is_empty()
            || name.eq_ignore_ascii_case("__pycache__")
            || name.eq_ignore_ascii_case(".git")
            || name.eq_ignore_ascii_case(".blender_ext")
            || name.eq_ignore_ascii_case(".ds_store")
            || name.eq_ignore_ascii_case("thumbs.db")
            || should_skip_file_name(&name)
        {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if is_symlink_or_reparse_point(&meta) {
            continue;
        }
        let is_dir = meta.is_dir();
        if !is_dir && !meta.is_file() {
            continue;
        }
        items.push(LocalBlenderAddonItem {
            rel_path: format!("{rel_prefix}/{name}"),
            name,
            is_dir,
            kind: kind.to_string(),
        });
    }
    items.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
    items
}

fn count_pmx_plugins(plugin_dir: &Path) -> usize {
    if !plugin_dir.is_dir() {
        return 0;
    }
    let mut ext_count = 0usize;
    let mut direct_count = 0usize;
    if let Ok(entries) = fs::read_dir(plugin_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if should_skip_dir_name(&name, false, "pmxeditor_plugins") || should_skip_file_name(&name)
            {
                continue;
            }
            if let Ok(meta) = fs::symlink_metadata(entry.path()) {
                if !is_symlink_or_reparse_point(&meta) && (meta.is_file() || meta.is_dir()) {
                    direct_count += 1;
                }
            }
        }
    }

    let mut visited = 0usize;
    let mut stack = vec![plugin_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > 5_000 {
                return ext_count.max(direct_count);
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if is_symlink_or_reparse_point(&meta) {
                continue;
            }
            if meta.is_dir() {
                if !should_skip_dir_name(&name, false, "pmxeditor_plugins") {
                    stack.push(path);
                }
            } else if meta.is_file() && !should_skip_file_name(&name) {
                if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                    if matches!(ext.to_ascii_lowercase().as_str(), "dll" | "cs" | "dat") {
                        ext_count += 1;
                    }
                }
            }
        }
    }
    if ext_count > 0 {
        ext_count
    } else {
        direct_count
    }
}

fn estimate_pmx_file_counts(root_dir: &Path) -> (usize, usize) {
    let mut full_count = 0usize;
    let mut plugin_count = 0usize;
    let mut stack: Vec<(PathBuf, String)> = vec![(root_dir.to_path_buf(), String::new())];
    while let Some((dir, rel_prefix)) = stack.pop() {
        if full_count >= DISCOVERY_SCAN_CAP {
            break;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let is_top = rel_prefix.is_empty();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if is_symlink_or_reparse_point(&meta) {
                continue;
            }
            let rel_path = if rel_prefix.is_empty() {
                name.clone()
            } else {
                format!("{rel_prefix}/{name}")
            };
            if meta.is_dir() {
                if should_skip_dir_name(&name, is_top, "pmxeditor_full") {
                    continue;
                }
                stack.push((path, rel_path));
            } else if meta.is_file() && !should_skip_file_name(&name) {
                full_count += 1;
                if should_include_for_pack(&rel_path, "pmxeditor_plugins", &[], false) {
                    plugin_count += 1;
                }
                if full_count >= DISCOVERY_SCAN_CAP {
                    break;
                }
            }
        }
    }
    (full_count, plugin_count)
}

fn extract_blender_major_minor(name: &str) -> Option<String> {
    let bytes = name.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let maj_str = &name[start..i];
            if (1..=2).contains(&maj_str.len())
                && i < bytes.len()
                && bytes[i] == b'.'
                && i + 1 < bytes.len()
                && bytes[i + 1].is_ascii_digit()
            {
                let min_start = i + 1;
                let mut j = min_start;
                while j < bytes.len() && bytes[j].is_ascii_digit() {
                    j += 1;
                }
                let min_str = &name[min_start..j];
                if (1..=2).contains(&min_str.len()) {
                    let prev_ok = start == 0 || !bytes[start - 1].is_ascii_digit();
                    let next_ok = j >= bytes.len() || !bytes[j].is_ascii_digit();
                    if prev_ok && next_ok {
                        if let (Ok(maj), Ok(_min)) = (maj_str.parse::<u32>(), min_str.parse::<u32>())
                        {
                            if (2..=99).contains(&maj) {
                                return Some(format!("{maj_str}.{min_str}"));
                            }
                        }
                    }
                }
            }
        } else {
            i += 1;
        }
    }
    None
}

fn infer_blender_version_from_install(install_dir: &Path) -> Option<String> {
    let mut candidates = Vec::new();
    if let Ok(entries) = fs::read_dir(install_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !is_version_dir_name(&name) {
                continue;
            }
            let p = entry.path();
            if p.is_dir()
                && (p.join("scripts").is_dir()
                    || p.join("python").is_dir()
                    || p.join("datafiles").is_dir())
            {
                candidates.push(name);
            }
        }
    }
    if !candidates.is_empty() {
        candidates.sort_by(|a, b| {
            let ka = parse_version_sort_key(a);
            let kb = parse_version_sort_key(b);
            kb.cmp(&ka).then_with(|| b.cmp(a))
        });
        return candidates.into_iter().next();
    }
    install_dir
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(extract_blender_major_minor)
}

fn build_blender_version_source(
    ver: String,
    base_dir: PathBuf,
    is_portable: bool,
) -> LocalBlenderVersionSource {
    let config_dir_exists = base_dir.is_dir();
    let addons_dir = base_dir.join("scripts").join("addons");
    let addons_exists = addons_dir.is_dir();
    let addon_items = if addons_exists {
        list_immediate_blender_items(&addons_dir, "scripts/addons", "addon")
    } else {
        Vec::new()
    };
    let extensions_dir = base_dir.join("extensions").join("user_default");
    let extensions_exists = extensions_dir.is_dir();
    let extension_items = if extensions_exists {
        list_immediate_blender_items(&extensions_dir, "extensions/user_default", "extension")
    } else {
        Vec::new()
    };
    let config_dir = base_dir.join("config");
    let has_userpref = config_dir.join("userpref.blend").is_file();
    let has_startup = config_dir.join("startup.blend").is_file();

    LocalBlenderVersionSource {
        version: ver,
        base_dir: base_dir.to_string_lossy().to_string(),
        addons_dir: addons_dir.to_string_lossy().to_string(),
        addons_exists,
        addon_items,
        extensions_dir: extensions_dir.to_string_lossy().to_string(),
        extensions_exists,
        extension_items,
        config_dir: config_dir.to_string_lossy().to_string(),
        has_userpref,
        has_startup,
        is_portable,
        config_dir_exists,
    }
}

#[cfg(test)]
pub(crate) fn discover_local_tool_sources_from(
    configured_exe_path: Option<&str>,
    blender_root_override: Option<&Path>,
) -> LocalToolDiscoveryResult {
    discover_local_tool_sources_with_blender_exe(
        configured_exe_path,
        None,
        blender_root_override,
    )
}

pub(crate) fn discover_local_tool_sources_with_blender_exe(
    configured_exe_path: Option<&str>,
    configured_blender_exe: Option<&str>,
    blender_root_override: Option<&Path>,
) -> LocalToolDiscoveryResult {
    let mut pmx = LocalPmxEditorSource::default();
    if let Some(raw_exe) = configured_exe_path.map(str::trim).filter(|s| !s.is_empty()) {
        let candidate = PathBuf::from(raw_exe);
        let (exe_opt, root_opt) = if candidate.is_file() {
            (Some(candidate.clone()), candidate.parent().map(Path::to_path_buf))
        } else if candidate.is_dir() {
            let guessed_exe = ["PmxEditor_x64.exe", "PmxEditor.exe"]
                .into_iter()
                .map(|n| candidate.join(n))
                .find(|p| p.is_file());
            (guessed_exe, Some(candidate))
        } else if let Some(parent) = candidate.parent().filter(|p| p.is_dir()) {
            (None, Some(parent.to_path_buf()))
        } else {
            (None, None)
        };

        if let Some(root_dir) = root_opt {
            let plugin_dir = root_dir.join("_plugin");
            let data_dir = root_dir.join("_data");
            let pmx_agent_dir = root_dir.join("PmxAgent");
            let has_plugin_dir = plugin_dir.is_dir();
            let has_data_dir = data_dir.is_dir();
            let has_pmx_agent = pmx_agent_dir.is_dir();
            let plugin_count = count_pmx_plugins(&plugin_dir);
            let (estimated_full_files, estimated_plugin_files) =
                estimate_pmx_file_counts(&root_dir);
            pmx = LocalPmxEditorSource {
                detected: exe_opt.is_some() || has_plugin_dir || has_data_dir || has_pmx_agent,
                exe_path: exe_opt
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|| raw_exe.to_string()),
                root_dir: root_dir.to_string_lossy().to_string(),
                has_plugin_dir,
                has_data_dir,
                has_pmx_agent,
                plugin_count,
                estimated_full_files,
                estimated_plugin_files,
            };
        }
    }

    let mut blender_versions = Vec::new();
    let mut seen_base_dirs = HashSet::new();
    let blender_root = blender_root_override
        .map(Path::to_path_buf)
        .or_else(default_blender_config_root);
    let default_blender_config_root_str = blender_root
        .as_ref()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();

    if let Some(ref root) = blender_root {
        if root.is_dir() {
            if let Ok(entries) = fs::read_dir(root) {
                for entry in entries.flatten() {
                    let ver = entry.file_name().to_string_lossy().to_string();
                    if !is_version_dir_name(&ver) {
                        continue;
                    }
                    let base_dir = entry.path();
                    let Ok(meta) = fs::symlink_metadata(&base_dir) else {
                        continue;
                    };
                    if is_symlink_or_reparse_point(&meta) || !meta.is_dir() {
                        continue;
                    }
                    let key = base_dir.to_string_lossy().to_ascii_lowercase();
                    if seen_base_dirs.insert(key) {
                        blender_versions.push(build_blender_version_source(ver, base_dir, false));
                    }
                }
            }
        }
    }

    let blender_exe_clean = configured_blender_exe
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("");
    if !blender_exe_clean.is_empty() {
        let candidate = PathBuf::from(blender_exe_clean);
        let looks_like_user_config_dir = candidate.is_dir()
            && (candidate.join("scripts").join("addons").is_dir()
                || candidate.join("extensions").join("user_default").is_dir()
                || candidate.join("config").is_dir());
        if looks_like_user_config_dir {
            let ver = candidate
                .file_name()
                .and_then(|n| n.to_str())
                .map(|s| {
                    if is_version_dir_name(s) {
                        s.to_string()
                    } else {
                        extract_blender_major_minor(s).unwrap_or_else(|| "custom".to_string())
                    }
                })
                .unwrap_or_else(|| "custom".to_string());
            let key = candidate.to_string_lossy().to_ascii_lowercase();
            if seen_base_dirs.insert(key) {
                blender_versions.push(build_blender_version_source(ver, candidate, true));
            }
        } else {
            let install_dir = if candidate.is_file() {
                candidate.parent().map(Path::to_path_buf)
            } else if candidate.is_dir() {
                Some(candidate.clone())
            } else {
                candidate.parent().map(Path::to_path_buf)
            };
            if let Some(dir) = install_dir {
                if let Some(ver) = infer_blender_version_from_install(&dir) {
                    let portable_ver = dir.join(&ver).join("portable");
                    let portable_root = dir.join("portable");
                    let (base_dir, is_portable) = if portable_ver.is_dir() {
                        (portable_ver, true)
                    } else if portable_root.is_dir() {
                        (portable_root, true)
                    } else if let Some(ref root) = blender_root {
                        (root.join(&ver), false)
                    } else {
                        (dir.join(&ver), false)
                    };
                    let key = base_dir.to_string_lossy().to_ascii_lowercase();
                    let dup_non_portable = !is_portable
                        && blender_versions
                            .iter()
                            .any(|v| !v.is_portable && v.version == ver);
                    if !dup_non_portable && seen_base_dirs.insert(key) {
                        blender_versions.push(build_blender_version_source(
                            ver,
                            base_dir,
                            is_portable,
                        ));
                    }
                }
            }
        }
    }

    blender_versions.sort_by(|a, b| {
        let ka = parse_version_sort_key(&a.version);
        let kb = parse_version_sort_key(&b.version);
        kb.cmp(&ka)
            .then_with(|| b.version.cmp(&a.version))
            .then_with(|| b.is_portable.cmp(&a.is_portable))
    });

    LocalToolDiscoveryResult {
        pmx_editor: pmx,
        blender_versions,
        platform: std::env::consts::OS.to_string(),
        default_blender_config_root: default_blender_config_root_str,
        configured_blender_exe: blender_exe_clean.to_string(),
    }
}

pub fn discover_local_tool_sources(state: &AppState) -> Result<LocalToolDiscoveryResult, ApiError> {
    ensure_not_docker(state)?;
    let (configured_pe, configured_blender) = state
        .get_settings()
        .ok()
        .map(|s| {
            let pe = {
                let t = s.pmx_editor_path.trim().to_string();
                if t.is_empty() { None } else { Some(t) }
            };
            let bl = {
                let t = s.blender_path.trim().to_string();
                if t.is_empty() { None } else { Some(t) }
            };
            (pe, bl)
        })
        .unwrap_or((None, None));
    let detected = if configured_pe.is_none() || configured_blender.is_none() {
        Some(detect_local_software_paths_with_state(state))
    } else {
        None
    };
    let pe_path = configured_pe
        .or_else(|| detected.as_ref().and_then(|d| d.pmx_editor_path.clone()));
    let blender_path = configured_blender
        .or_else(|| detected.as_ref().and_then(|d| d.blender_path.clone()));
    Ok(discover_local_tool_sources_with_blender_exe(
        pe_path.as_deref(),
        blender_path.as_deref(),
        None,
    ))
}

// -----------------------------------------------------------------------------
// Remote HTTP Helpers (Unified Auth + Same-Origin Redirect Guard)
// -----------------------------------------------------------------------------

async fn fetch_remote_tool_bundle(
    client: &reqwest::Client,
    base_url: &str,
    auth: &RemoteAuthHeaders,
    slug: &str,
    revision_no: Option<u64>,
) -> Result<(Option<ToolBundleDetail>, Option<String>), ApiError> {
    let mut url = format!("{base_url}/api/v2/tools/{slug}");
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
        return Ok((None, Some(format!("远端 NAS 未找到工具套件 '{slug}'"))));
    }
    if !status.is_success() {
        return Ok((
            None,
            Some(format!(
                "远端 GET /api/v2/tools/{slug} 失败 (HTTP {}): {}",
                status.as_u16(),
                preview
            )),
        ));
    }
    let detail: ToolBundleDetail = serde_json::from_slice(&bytes).map_err(|e| {
        ApiError::internal(format!("解析远端工具套件响应失败: {e}"))
    })?;
    Ok((Some(detail), None))
}

async fn resolve_bundle_for_align(
    state: &Arc<AppState>,
    slug: &str,
    revision_no: Option<u64>,
    source_mode: &str,
) -> Result<(ToolBundleDetail, String, String, RemoteAuthHeaders), ApiError> {
    let (base_url, auth, _node) = resolve_remote_tool_endpoint(state);
    let mode = source_mode.trim().to_ascii_lowercase();
    let mode = if mode.is_empty() { "auto" } else { mode.as_str() };
    if !matches!(mode, "auto" | "nas" | "local") {
        return Err(ApiError::bad_request(format!(
            "Invalid align source '{mode}' (expected auto|nas|local)"
        )));
    }

    if mode == "local" {
        let st = Arc::clone(state);
        let slug_owned = slug.to_string();
        let detail = run_blocking_tool(move || {
            get_tool_bundle_sync(&st, &slug_owned, revision_no, false)
        })
        .await?;
        return Ok((detail, "local".to_string(), base_url, auth));
    }

    if mode == "nas" {
        if base_url.is_empty() {
            return Err(ApiError::bad_request(
                "未配置 NAS 远端地址，无法从 NAS 拉取工具套件。",
            ));
        }
        let client = build_tool_http_client()?;
        let (detail_opt, err_opt) =
            fetch_remote_tool_bundle(&client, &base_url, &auth, slug, revision_no).await?;
        let detail = detail_opt
            .ok_or_else(|| ApiError::not_found(err_opt.unwrap_or_else(|| "远端工具套件不存在".to_string())))?;
        return Ok((detail, "nas".to_string(), base_url, auth));
    }

    // "auto": prefer NAS when configured, fall back cleanly to local cache.
    let mut remote_err: Option<String> = None;
    if !base_url.is_empty() {
        if let Ok(client) = build_tool_http_client() {
            match fetch_remote_tool_bundle(&client, &base_url, &auth, slug, revision_no).await {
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
    match run_blocking_tool(move || get_tool_bundle_sync(&st, &slug_owned, revision_no, false)).await
    {
        Ok(detail) => Ok((detail, "local".to_string(), base_url, auth)),
        Err(local_err) => {
            if let Some(re) = remote_err {
                Err(ApiError::not_found(format!(
                    "未能获取工具套件 '{slug}'（远端: {re}；本机: {}）",
                    local_err.message
                )))
            } else {
                Err(local_err)
            }
        }
    }
}

fn select_revision_files(detail: &ToolBundleDetail, requested_rev: Option<u64>) -> u64 {
    requested_rev.unwrap_or(detail.bundle.current_revision_no)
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
    let (payload, is_zstd) =
        tokio::task::spawn_blocking(move || -> Result<(Vec<u8>, bool), String> {
            let _io = st_read.acquire_storage_read().map_err(|e| e.message)?;
            if let Some((raw_disk, comp)) = st_read
                .read_raw_blob_on_disk(&h_read)
                .map_err(|e| e.message)?
            {
                return Ok((raw_disk, comp == CompressionKind::Zstd));
            }
            let plain = st_read.read_blob_bytes(&h_read).map_err(|e| e.message)?;
            Ok((plain, false))
        })
        .await
        .map_err(|e| PushNasError::Failed(format!("读取本地 CAS 块失败: {e}")))?
        .map_err(PushNasError::Failed)?;

    if cancel_flag.load(Ordering::SeqCst) {
        return Err(PushNasError::Cancelled);
    }

    let wire_len = payload.len() as u64;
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
    let resp = await_cancellable(
        crate::transfer_telemetry::with_counting_upload_body(
            apply_remote_auth(req_builder, auth),
            payload,
            Arc::clone(&state.transfers),
            Some(task_id.to_string()),
        )
        .send(),
        cancel_flag,
        cancel_notify,
    )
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
    let sem = Arc::new(tokio::sync::Semaphore::new(TOOL_UPLOAD_FALLBACK_CONCURRENCY));
    let mut join_set = tokio::task::JoinSet::new();

    for hash in hashes {
        if cancel_flag.load(Ordering::SeqCst) {
            join_set.abort_all();
            return Err(PushNasError::Cancelled);
        }
        let permit = await_cancellable(Arc::clone(&sem).acquire_owned(), cancel_flag, cancel_notify)
            .await
            .ok_or_else(|| {
                join_set.abort_all();
                PushNasError::Cancelled
            })?
            .map_err(|_| PushNasError::Cancelled)?;

        let (raw_size, label) = unique_map
            .get(&hash)
            .cloned()
            .unwrap_or((0, hash.clone()));
        let est_wire_size = est_wire_map.get(&hash).copied().unwrap_or(raw_size);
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
                let prog = 0.45 + 0.45 * (*completed_so_far as f64 / total_missing_count.max(1) as f64);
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
) -> Result<(Vec<u8>, u64, bool), PushNasError> {
    let io_read = state
        .acquire_storage_read()
        .map_err(|e| PushNasError::Failed(e.message))?;
    let cas = state
        .cas_snapshot()
        .map_err(|e| PushNasError::Failed(e.message))?;
    let staging_dir = cas.staging_dir();
    fs::create_dir_all(&staging_dir)
        .map_err(|e| PushNasError::Failed(format!("创建打包临时目录失败: {e}")))?;

    let tmp_path = staging_dir.join(format!(".tmp-tool-push-batch-{}.zip", Uuid::new_v4()));
    let _tmp_guard = TempFileGuard(tmp_path.clone());

    let out_file = File::create(&tmp_path)
        .map_err(|e| PushNasError::Failed(format!("创建打包临时 ZIP 失败: {e}")))?;
    let mut zip = ZipWriter::new(BufWriter::with_capacity(128 * 1024, out_file));
    let mut has_zstd_entry = false;

    for (idx, hash) in batch_hashes.iter().enumerate() {
        if idx % 16 == 0 && cancel_flag.load(Ordering::SeqCst) {
            return Err(PushNasError::Cancelled);
        }
        let handle = state
            .open_blob_handle(hash)
            .map_err(|e| PushNasError::Failed(format!("打开本地 CAS 块 {hash} 失败: {}", e.message)))?;
        let emitted_zstd =
            crate::http_server::write_blob_handle_to_zip(&mut zip, &cas, hash, &handle, true)
                .map_err(|e| PushNasError::Failed(format!("写入压缩包条目失败 ({hash}): {}", e.message)))?;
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

    // Read the bounded compressed temp ZIP into memory in 64 KiB chunks checking cancel_flag.
    // (reqwest in this repo does not enable the "stream" feature, keeping Cargo.lock untouched.)
    let read_file = File::open(&tmp_path)
        .map_err(|e| PushNasError::Failed(format!("读取打包临时 ZIP 失败: {e}")))?;
    let zip_len = read_file
        .metadata()
        .map_err(|e| PushNasError::Failed(format!("获取打包临时 ZIP 大小失败: {e}")))?
        .len();
    if zip_len > TOOL_BUNDLE_UPLOAD_BODY_LIMIT as u64 {
        return Err(PushNasError::Failed(format!(
            "单批压缩包超过 128 MiB 上限 ({zip_len} bytes)"
        )));
    }
    let mut reader = BufReader::with_capacity(TOOL_STREAM_IO_BUF_SIZE, read_file);
    let mut zip_bytes = Vec::with_capacity(zip_len as usize);
    let mut buf = [0u8; TOOL_STREAM_IO_BUF_SIZE];
    loop {
        if cancel_flag.load(Ordering::SeqCst) {
            return Err(PushNasError::Cancelled);
        }
        let n = reader
            .read(&mut buf)
            .map_err(|e| PushNasError::Failed(format!("分块读取打包临时 ZIP 失败: {e}")))?;
        if n == 0 {
            break;
        }
        zip_bytes.extend_from_slice(&buf[..n]);
    }
    Ok((zip_bytes, zip_len, has_zstd_entry))
}

async fn push_bundle_to_remote_nas(
    state: &Arc<AppState>,
    base_url: &str,
    auth: &RemoteAuthHeaders,
    input: &UpsertToolBundleRevisionInput,
    task_id: &str,
    cancel_flag: &Arc<AtomicBool>,
    cancel_notify: &Arc<tokio::sync::Notify>,
) -> Result<PushNasOutcome, PushNasError> {
    if cancel_flag.load(Ordering::SeqCst) {
        return Err(PushNasError::Cancelled);
    }
    let client = build_tool_http_client().map_err(|e| PushNasError::Failed(e.message))?;

    let mut unique_map: HashMap<String, (u64, String)> = HashMap::new();
    for f in &input.files {
        unique_map
            .entry(f.blake3_hash.to_ascii_lowercase())
            .or_insert_with(|| (f.raw_size, f.rel_path.clone()));
    }
    let mut all_hashes: Vec<String> = unique_map.keys().cloned().collect();
    all_hashes.sort();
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

    // Partition missing blobs: very large single binaries (>64 MiB) upload directly;
    // everything else is packed into Deflated ZIP batches (<=48 MiB raw or <=1,000 files).
    let mut single_large_hashes: Vec<String> = Vec::new();
    let mut pack_batches: Vec<Vec<String>> = Vec::new();
    let mut cur_batch: Vec<String> = Vec::new();
    let mut cur_batch_raw: u64 = 0;

    for hash in missing_hashes {
        let raw_size = unique_map.get(&hash).map(|(sz, _)| *sz).unwrap_or(0);
        if raw_size > TOOL_UPLOAD_SINGLE_STREAM_THRESHOLD {
            single_large_hashes.push(hash);
            continue;
        }
        if !cur_batch.is_empty()
            && (cur_batch.len() >= TOOL_UPLOAD_BATCH_MAX_FILES
                || cur_batch_raw.saturating_add(raw_size) > TOOL_UPLOAD_BATCH_MAX_RAW_BYTES)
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
        let (zip_bytes, zip_len, has_zstd_entry) = tokio::task::spawn_blocking(move || {
            build_packed_upload_zip(&st_zip, &bh_zip, &cf_zip)
        })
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

        let (req_builder, sent_wire) = crate::transfer_telemetry::with_counting_upload_body_tracked(
            apply_remote_auth(
                client
                    .post(format!("{base_url}/api/v2/tools/blobs/upload-bundle"))
                    .header("Content-Type", "application/zip"),
                auth,
            ),
            zip_bytes,
            Arc::clone(&state.transfers),
            Some(task_id.to_string()),
        );
        let resp = await_cancellable(req_builder.send(), cancel_flag, cancel_notify)
            .await
            .ok_or(PushNasError::Cancelled)?
            .map_err(|e| PushNasError::Failed(format!("上传工具压缩包失败: {e}")))?;

        let status = resp.status();
        // Graceful fallback for older NAS without upload-bundle endpoint.
        if status == reqwest::StatusCode::NOT_FOUND
            || status == reqwest::StatusCode::METHOD_NOT_ALLOWED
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
            // Graceful fallback when an older NAS rejects `.zst` bundle entry names with HTTP 400.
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
                "NAS POST /api/v2/tools/blobs/upload-bundle 失败 (HTTP {}): {}",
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

    // Upload fallback (404/405) or oversized (>64 MiB) blobs via 4-way bounded concurrent PUT.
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
        Some("正在提交工具套件清单到 NAS..."),
        Some(0.95),
        None,
        None,
        None,
        None,
    );
    let resp = await_cancellable(
        apply_remote_auth(
            client
                .put(format!("{base_url}/api/v2/tools/{}", input.slug))
                .json(input),
            auth,
        )
        .send(),
        cancel_flag,
        cancel_notify,
    )
    .await
    .ok_or(PushNasError::Cancelled)?
    .map_err(|e| PushNasError::Failed(format!("提交工具套件清单到 NAS 失败: {e}")))?;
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
            "NAS PUT /api/v2/tools/{} 失败 (HTTP {}): {}",
            input.slug,
            status.as_u16(),
            preview
        )));
    }

    Ok(PushNasOutcome {
        uploaded_blobs,
        skipped_blobs,
        uploaded_bytes,
        packed_archive_bytes,
        packed_batch_count,
    })
}

fn extract_verified_tool_bundle_zip(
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
    let mut archive = ZipArchive::new(BufReader::with_capacity(TOOL_STREAM_IO_BUF_SIZE, file))
        .map_err(|e| ApiError::bad_request(format!("下载的工具压缩包格式无效: {e}")))?;

    let mut remaining_expected: HashMap<String, u64> = expected_sizes
        .iter()
        .map(|(h, sz)| (h.to_ascii_lowercase(), *sz))
        .collect();
    let mut extracted_hashes = Vec::new();
    let mut total_extracted: u64 = 0;
    let mut total_verified_bytes: u64 = 0;

    for i in 0..archive.len() {
        check_cancelled(cancel_flag, "已取消工具对齐")?;
        if remaining_expected.is_empty() {
            break;
        }
        let remaining_budget = TOOL_DOWNLOAD_BUNDLE_MAX_UNCOMPRESSED_BYTES.saturating_sub(total_extracted);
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
                .min(MAX_UPLOAD_BUNDLE_ENTRY_BYTES)
        } else {
            expected_raw_size.min(MAX_UPLOAD_BUNDLE_ENTRY_BYTES)
        };
        let read_limit = remaining_budget.min(max_entry_wire).saturating_add(1);
        let part_path = staging_dir.join(format!(".tmp-tool-dl-part-{}.part", Uuid::new_v4()));
        let _part_guard = TempFileGuard(part_path.clone());

        let mut limited = entry.take(read_limit);
        let mut entry_written: u64 = 0;
        let mut buf = [0u8; TOOL_STREAM_IO_BUF_SIZE];
        let mut exceeded = false;
        {
            let part_file = File::create(&part_path)
                .map_err(|e| ApiError::internal(format!("创建解压临时文件失败: {e}")))?;
            let mut writer = BufWriter::with_capacity(TOOL_STREAM_IO_BUF_SIZE, part_file);
            let mut chunk_idx = 0usize;
            loop {
                if chunk_idx % 16 == 0 {
                    check_cancelled(cancel_flag, "已取消工具对齐")?;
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
                    || entry_written > MAX_UPLOAD_BUNDLE_ENTRY_BYTES
                    || total_extracted > TOOL_DOWNLOAD_BUNDLE_MAX_UNCOMPRESSED_BYTES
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
            if total_extracted >= TOOL_DOWNLOAD_BUNDLE_MAX_UNCOMPRESSED_BYTES {
                break;
            }
            continue;
        }

        // Fail-closed BLAKE3 & raw size verification into CAS + SQLite index.
        if state
            .put_verified_blob_file_with_codec(&name, &part_path, is_zstd, Some(expected_raw_size))
            .is_ok()
        {
            extracted_hashes.push(name);
            total_verified_bytes = total_verified_bytes.saturating_add(expected_raw_size);
        }

        if total_extracted >= TOOL_DOWNLOAD_BUNDLE_MAX_UNCOMPRESSED_BYTES {
            break;
        }
    }

    Ok((extracted_hashes, total_verified_bytes))
}

async fn download_tool_bundle_batch(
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
        return Err(ApiError::bad_request("本地缺少工具文件块，且未配置远端 NAS 地址。"));
    }
    check_cancelled(cancel_flag, "已取消工具对齐")?;

    let req_body = ToolDownloadBundleRequest {
        hashes: batch.iter().map(|(h, _)| h.clone()).collect(),
        accept_zstd_entries: true,
    };
    let mut resp = await_cancellable(
        apply_remote_auth(
            client
                .post(format!("{base_url}/api/v2/tools/blobs/download-bundle"))
                .header(crate::http_server::ACCEPT_ZSTD_BUNDLE_HEADER, "1")
                .json(&req_body),
            auth,
        )
        .send(),
        cancel_flag,
        cancel_notify,
    )
    .await
    .ok_or_else(|| cancelled_error("已取消工具对齐"))?
    .map_err(|e| ApiError::internal(format!("从 NAS 批量下载工具压缩包失败: {e}")))?;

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
        run_blocking_tool(move || Ok(st.cas_snapshot()?.staging_dir())).await?
    };
    let tmp_path = staging_dir.join(format!(".tmp-tool-dl-bundle-{}.zip", Uuid::new_v4()));
    let tmp_guard = Arc::new(TempFileGuard(tmp_path.clone()));

    let mut first_chunk_opt: Option<axum::body::Bytes> = None;
    if content_type.to_ascii_lowercase().contains("text/html") {
        if let Some(first) = await_cancellable(resp.chunk(), cancel_flag, cancel_notify)
            .await
            .ok_or_else(|| cancelled_error("已取消工具对齐"))?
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
        if wire_bytes > TOOL_DOWNLOAD_BUNDLE_MAX_WIRE_BYTES {
            stream_err = Some(ApiError::bad_request("下载的工具压缩包超出大小上限"));
        } else {
            state.transfers.record_task_download_bytes(task_id, len);
            let _ = tx.send(first).await;
        }
    }
    if stream_err.is_none() {
        loop {
            if cancel_flag.load(Ordering::SeqCst) {
                stream_err = Some(cancelled_error("已取消工具对齐"));
                break;
            }
            let next = match await_cancellable(resp.chunk(), cancel_flag, cancel_notify).await {
                Some(Ok(chunk)) => chunk,
                Some(Err(err)) => {
                    stream_err = Some(ApiError::internal(format!("下载工具压缩包中断: {err}")));
                    break;
                }
                None => {
                    stream_err = Some(cancelled_error("已取消工具对齐"));
                    break;
                }
            };
            let Some(chunk) = next else {
                break;
            };
            if !chunk.is_empty() {
                let len = chunk.len() as u64;
                wire_bytes = wire_bytes.saturating_add(len);
                if wire_bytes > TOOL_DOWNLOAD_BUNDLE_MAX_WIRE_BYTES {
                    stream_err = Some(ApiError::bad_request("下载的工具压缩包超出大小上限"));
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
    let extract_res = run_blocking_tool(move || {
        let _guard = extract_guard;
        extract_verified_tool_bundle_zip(&st_ex, &zip_path, &expected_sizes, &cf_ex)
    })
    .await;

    match extract_res {
        Ok((hashes, _verified_bytes)) => Ok((Some(hashes.into_iter().collect()), wire_bytes, false)),
        Err(e) if e.error_code == Some("TASK_CANCELLED") => Err(e),
        Err(_) => Ok((None, 0, false)),
    }
}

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
    check_cancelled(cancel_flag, "已取消工具对齐")?;
    let staging_dir = {
        let st = Arc::clone(state);
        run_blocking_tool(move || Ok(st.cas_snapshot()?.staging_dir())).await?
    };
    let tmp_path = staging_dir.join(format!(".tmp-tool-dl-{}.part", Uuid::new_v4()));
    let tmp_guard = Arc::new(TempFileGuard(tmp_path.clone()));

    let mut resp = await_cancellable(
        apply_remote_auth(client.get(format!("{base_url}/api/blobs/{hash}")), auth).send(),
        cancel_flag,
        cancel_notify,
    )
    .await
    .ok_or_else(|| cancelled_error("已取消工具对齐"))?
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
            None => {
                return Err(cancelled_error("已取消工具对齐"));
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
                stream_err = Some(cancelled_error("已取消工具对齐"));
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
                    stream_err = Some(cancelled_error("已取消工具对齐"));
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

    check_cancelled(cancel_flag, "已取消工具对齐")?;

    // Fail-closed BLAKE3 & raw-size verification inside put_verified_blob_file_with_codec.
    let st_put = Arc::clone(state);
    let hash_owned = hash.to_string();
    let verify_path = tmp_path.clone();
    let verify_guard = Arc::clone(&tmp_guard);
    run_blocking_tool(move || {
        let _guard = verify_guard;
        st_put
            .put_verified_blob_file_with_codec(
                &hash_owned,
                &verify_path,
                false,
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

pub async fn pack_and_upload_tool_bundle(
    state: Arc<AppState>,
    req: PackUploadToolRequest,
) -> Result<PackUploadToolResult, ApiError> {
    ensure_not_docker(&state)?;

    let slug = req.slug.trim().to_string();
    if !is_valid_tool_slug(&slug) {
        return Err(ApiError::bad_request(format!(
            "Invalid tool bundle slug '{slug}': must be 1..=64 ASCII chars matching ^[a-z0-9][a-z0-9._-]*$ with no '..'"
        )));
    }
    let kind = req.kind.trim().to_string();
    if !is_valid_tool_kind(&kind) {
        return Err(ApiError::bad_request(format!(
            "Invalid tool bundle kind '{kind}': expected one of {}",
            TOOL_BUNDLE_KINDS.join(", ")
        )));
    }
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err(ApiError::bad_request("工具套件名称 (name) 不能为空"));
    }
    let target_app = req.target_app.trim().to_string();
    if target_app.is_empty() {
        return Err(ApiError::bad_request("目标应用 (targetApp) 不能为空"));
    }
    let source_dir = validate_safe_dir_path(&req.source_dir, "sourceDir")?;

    let mut selected_items = Vec::new();
    if let Some(items) = req.selected_items.as_ref() {
        for raw in items {
            if !raw.trim().is_empty() {
                selected_items.push(normalize_selected_item(raw)?);
            }
        }
    }
    let include_blender_config = req.include_blender_config.unwrap_or(false);
    let push_to_nas = req.push_to_nas.unwrap_or(true);
    let target_version = req.target_version.unwrap_or_default().trim().to_string();
    let description = req.description.unwrap_or_default().trim().to_string();
    let changelog = req.changelog.unwrap_or_default().trim().to_string();

    let (base_url, auth, node_label) = resolve_remote_tool_endpoint(&state);

    let mut task_guard = TransferTaskGuard::start_cancellable(
        Arc::clone(&state),
        "tool_upload",
        format!("打包入库：{name}"),
        "upload",
        None,
        None,
    );
    let task_id = task_guard.id().to_string();
    let cancel_flag = task_guard.cancel_flag();
    let cancel_notify = task_guard.cancel_notify();
    state
        .transfers
        .update_task(&task_id, Some("scanning"), Some("正在扫描本机目录..."), Some(-1.0), None, None, None, None);

    // Check existing local revision before staging so we can report update metadata cleanly.
    let previous_revision_no: Option<u64> = {
        let st_prev = Arc::clone(&state);
        let slug_prev = slug.clone();
        run_blocking_tool(move || {
            let engine = st_prev.lock_engine()?;
            match engine.get_tool_bundle(&slug_prev, None, false) {
                Ok(detail) => Ok(Some(detail.bundle.current_revision_no)),
                Err(VaultError::NotFound(_)) => Ok(None),
                Err(e) => Err(map_tool_error(e)),
            }
        })
        .await?
    };
    let is_update = previous_revision_no.is_some();

    // Phase 1 & 2: Scan + stage into local CAS + ensure_blob_present (NO revision commit yet so
    // user cancellation at ANY stage leaves zero unwanted revision locally or on NAS!).
    let st_pack = Arc::clone(&state);
    let slug_c = slug.clone();
    let name_c = name.clone();
    let kind_c = kind.clone();
    let target_app_c = target_app.clone();
    let target_version_c = target_version.clone();
    let description_c = description.clone();
    let changelog_c = changelog.clone();
    let node_c = node_label.clone();
    let tid_c = task_id.clone();
    let sel_for_meta = selected_items.clone();
    let source_dir_meta = req.source_dir.trim().to_string();
    let cf_pack = Arc::clone(&cancel_flag);

    let stage_res = run_blocking_tool(move || {
        check_cancelled(&cf_pack, "已取消打包上传")?;
        let scanned = scan_source_dir_for_pack(
            &source_dir,
            &kind_c,
            &selected_items,
            include_blender_config,
            Some(&cf_pack),
        )?;
        if scanned.is_empty() {
            return Err(ApiError::bad_request(
                "所选目录或勾选项下没有可入库的文件。",
            ));
        }

        let total_files = scanned.len() as u64;
        let total_bytes: u64 = scanned.iter().map(|f| f.raw_size).sum();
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
        let mut file_refs: Vec<ToolBundleFileRefInput> = Vec::with_capacity(scanned.len());
        let mut processed_bytes = 0u64;

        for (idx, item) in scanned.into_iter().enumerate() {
            check_cancelled(&cf_pack, "已取消打包上传")?;
            let info = cas.put_file(&item.abs_path).map_err(ApiError::from)?;
            st_pack.pin_cas_hashes([info.blake3_hash.as_str()]);
            processed_bytes = processed_bytes.saturating_add(item.raw_size);
            file_refs.push(ToolBundleFileRefInput {
                rel_path: item.rel_path,
                blake3_hash: info.blake3_hash.clone(),
                raw_size: info.raw_size,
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

        let mut meta = serde_json::json!({
            "sourceDir": source_dir_meta,
            "includeBlenderConfig": include_blender_config,
        });
        if !sel_for_meta.is_empty() {
            meta["selectedItems"] = serde_json::json!(sel_for_meta);
        }

        let input = UpsertToolBundleRevisionInput {
            slug: slug_c,
            name: name_c,
            kind: kind_c,
            target_app: target_app_c,
            target_version: target_version_c,
            description: description_c,
            changelog: changelog_c,
            source_node: node_c,
            default_install_subdir: String::new(),
            metadata: Some(meta),
            expected_revision_no: None,
            files: file_refs,
        };

        check_cancelled(&cf_pack, "已取消打包上传")?;
        let engine = st_pack.lock_engine()?;
        let db = engine.db();
        for blob in &staged_blobs {
            db.ensure_blob_present(
                &blob.blake3_hash,
                blob.raw_size,
                blob.stored_size,
                blob.compression,
            )?;
        }
        Ok(input)
    })
    .await;

    let upsert_input = match stage_res {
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

    // Phase 3: Optional packed incremental push to remote NAS.
    let mut remote_synced = false;
    let mut remote_error: Option<String> = None;
    let mut uploaded_blobs = 0usize;
    let mut skipped_blobs = 0usize;
    let mut uploaded_bytes = 0u64;
    let mut packed_archive_bytes = 0u64;
    let mut packed_batch_count = 0usize;

    if push_to_nas && !base_url.trim().is_empty() {
        if cancel_flag.load(Ordering::SeqCst) {
            task_guard.finish("cancelled", "已取消打包上传");
            return Err(cancelled_error("已取消打包上传"));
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
        match push_bundle_to_remote_nas(
            &state,
            &base_url,
            &auth,
            &upsert_input,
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
            }
            Err(PushNasError::Cancelled) => {
                task_guard.finish("cancelled", "已取消打包上传");
                return Err(cancelled_error("已取消打包上传"));
            }
            Err(PushNasError::Failed(err_msg)) => {
                tracing::warn!("Tool bundle '{slug}' NAS push failed (committing local copy): {err_msg}");
                remote_error = Some(err_msg);
            }
        }
    }

    // Phase 4: Commit revision locally ONLY if not cancelled.
    if cancel_flag.load(Ordering::SeqCst) {
        task_guard.finish("cancelled", "已取消打包上传");
        return Err(cancelled_error("已取消打包上传"));
    }
    let st_commit = Arc::clone(&state);
    let cf_commit = Arc::clone(&cancel_flag);
    let commit_input = upsert_input.clone();
    let local_bundle = match run_blocking_tool(move || {
        check_cancelled(&cf_commit, "已取消打包上传")?;
        let engine = st_commit.lock_engine()?;
        engine
            .upsert_tool_bundle_revision(commit_input)
            .map_err(map_tool_error)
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

    let rev_no = local_bundle.bundle.current_revision_no;
    let file_count = local_bundle.bundle.file_count;
    let action_label = if let Some(prev) = previous_revision_no {
        if rev_no > prev {
            format!("已更新 {slug} r{prev} → r{rev_no}")
        } else {
            format!("已入库 {slug} r{rev_no}")
        }
    } else {
        format!("已入库 {slug} r{rev_no}")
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
        format!(
            "{action_label}（{file_count} 个文件），已保存本地，但推送 NAS 失败：{re}"
        )
    } else if push_to_nas {
        format!(
            "{action_label}（{file_count} 个文件）；未配置 NAS 远端地址，跳过远端推送。"
        )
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

    Ok(PackUploadToolResult {
        ok: true,
        local_bundle,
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
// Diff Preview & Safe Backup-Before-Overwrite Align
// -----------------------------------------------------------------------------

#[derive(Debug)]
struct ComputedAlignPlan {
    revision_no: u64,
    target_exists: bool,
    to_add: Vec<ToolBundleFileEntry>,
    to_update: Vec<(ToolBundleFileEntry, PathBuf)>,
    unchanged_count: usize,
    local_only: Vec<(String, PathBuf)>,
}

fn compute_align_plan(
    detail: &ToolBundleDetail,
    requested_rev: Option<u64>,
    target_dir: &Path,
) -> Result<ComputedAlignPlan, ApiError> {
    let revision_no = select_revision_files(detail, requested_rev);
    let kind = detail.bundle.kind.as_str();
    let target_exists = target_dir.exists();
    let existing_map = scan_existing_files_for_align(target_dir, kind)?;
    let mut matched_keys = HashSet::with_capacity(detail.files.len());

    let mut to_add = Vec::new();
    let mut to_update = Vec::new();
    let mut unchanged_count = 0usize;

    for entry in &detail.files {
        let rel = normalize_rel_path(&entry.rel_path)
            .map_err(|e| ApiError::bad_request(format!("清单包含非法相对路径 '{}': {e}", entry.rel_path)))?;
        let dest = check_no_reparse_under_root(target_dir, &rel)?;
        let key = rel_path_match_key(&rel);
        matched_keys.insert(key.clone());

        let clean_entry = ToolBundleFileEntry {
            rel_path: rel,
            blake3_hash: entry.blake3_hash.trim().to_ascii_lowercase(),
            raw_size: entry.raw_size,
            is_executable: entry.is_executable,
        };

        match existing_map.get(&key) {
            None => {
                // Also double-check exact path outside scoped scan (e.g. blender config/userpref.blend)
                match fs::symlink_metadata(&dest) {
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
                }
            }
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

    Ok(ComputedAlignPlan {
        revision_no,
        target_exists,
        to_add,
        to_update,
        unchanged_count,
        local_only,
    })
}

pub async fn preview_tool_bundle_align(
    state: Arc<AppState>,
    req: ToolAlignRequest,
) -> Result<ToolAlignPreview, ApiError> {
    ensure_not_docker(&state)?;

    let slug = req.slug.trim().to_string();
    if !is_valid_tool_slug(&slug) {
        return Err(ApiError::bad_request(format!("Invalid tool bundle slug '{slug}'")));
    }
    let target_dir = validate_safe_dir_path(&req.target_dir, "targetDir")?;
    let source_mode = req.source.as_deref().unwrap_or("auto");

    let (detail, source_used, _base_url, _auth) =
        resolve_bundle_for_align(&state, &slug, req.revision_no, source_mode).await?;

    let target_dir_c = target_dir.clone();
    let req_rev = req.revision_no;
    let plan = run_blocking_tool(move || compute_align_plan(&detail, req_rev, &target_dir_c)).await?;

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

    Ok(ToolAlignPreview {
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

pub async fn apply_tool_bundle_align(
    state: Arc<AppState>,
    req: ToolAlignRequest,
) -> Result<ToolAlignApplyResult, ApiError> {
    ensure_not_docker(&state)?;

    let slug = req.slug.trim().to_string();
    if !is_valid_tool_slug(&slug) {
        return Err(ApiError::bad_request(format!("Invalid tool bundle slug '{slug}'")));
    }
    let target_dir = validate_safe_dir_path(&req.target_dir, "targetDir")?;
    let source_mode = req.source.as_deref().unwrap_or("auto");
    let exact_mirror = req.exact_mirror.unwrap_or(false);
    let backup_before_overwrite = req.backup_before_overwrite.unwrap_or(true);

    let (detail, source_used, base_url, auth) =
        resolve_bundle_for_align(&state, &slug, req.revision_no, source_mode).await?;

    let mut task_guard = TransferTaskGuard::start_cancellable(
        Arc::clone(&state),
        "tool_align",
        format!("对齐工具套件：{slug}"),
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
    let plan = match run_blocking_tool(move || {
        check_cancelled(&cf_plan, "已取消工具对齐")?;
        compute_align_plan(&detail_c, req_rev, &target_dir_c)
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
        .sum();
    state.transfers.update_task(
        &task_id,
        Some("aligning"),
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

    // Ensure all required blobs exist in local CAS (downloading missing ones from NAS first,
    // fail-closed BLAKE3 verified BEFORE touching any local destination file!).
    let mut needed_blobs: HashMap<String, u64> = HashMap::new();
    for f in plan.to_add.iter().chain(plan.to_update.iter().map(|(f, _)| f)) {
        needed_blobs
            .entry(f.blake3_hash.clone())
            .or_insert(f.raw_size);
    }

    let missing_blobs: Vec<(String, u64)> = {
        let st_chk = Arc::clone(&state);
        let cf_chk = Arc::clone(&cancel_flag);
        match run_blocking_tool(move || {
            check_cancelled(&cf_chk, "已取消工具对齐")?;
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
        let client = build_tool_http_client()?;
        let total_missing = missing_blobs.len();

        // Partition into packed download-bundle batches (<=1024 hashes, <=64 MiB raw) and large singles.
        let mut pack_batches: Vec<Vec<(String, u64)>> = Vec::new();
        let mut cur_batch: Vec<(String, u64)> = Vec::new();
        let mut cur_bytes: u64 = 0;
        let mut fallback_singles: Vec<(String, u64)> = Vec::new();

        for item in missing_blobs {
            if item.1 > TOOL_DOWNLOAD_BUNDLE_MAX_UNCOMPRESSED_BYTES {
                fallback_singles.push(item);
                continue;
            }
            if !cur_batch.is_empty()
                && (cur_batch.len() >= TOOL_DOWNLOAD_BATCH_MAX_HASHES
                    || cur_bytes.saturating_add(item.1) > TOOL_DOWNLOAD_BATCH_MAX_RAW_BYTES)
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
                task_guard.finish("cancelled", "已取消工具对齐");
                return Err(cancelled_error("已取消工具对齐"));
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
            let batch_res = download_tool_bundle_batch(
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
                    let prog = 0.05 + 0.55 * (downloaded_blobs as f64 / total_missing.max(1) as f64);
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

        // Single-blob fallback (404/405 older NAS, omitted blobs, or >64 MiB binaries).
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

    // Check cancellation before touching ANY destination file.
    if cancel_flag.load(Ordering::SeqCst) {
        task_guard.finish("cancelled", "已取消工具对齐");
        return Err(cancelled_error("已取消工具对齐"));
    }

    // Apply writes atomically with backup-before-overwrite.
    let st_apply = Arc::clone(&state);
    let target_dir_apply = target_dir.clone();
    let tid_apply = task_id.clone();
    let cf_apply = Arc::clone(&cancel_flag);
    let (added_files, updated_files, removed_files, backup_dir_opt) = match run_blocking_tool(
        move || {
            check_cancelled(&cf_apply, "已取消工具对齐")?;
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
                check_cancelled(&cf_apply, "已取消工具对齐")?;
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
                check_cancelled(&cf_apply, "已取消工具对齐")?;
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
                    check_cancelled(&cf_apply, "已取消工具对齐")?;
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

    // Auto-configure PmxEditor path when aligning pmxeditor_full onto a machine with empty setting.
    let mut auto_configured_exe_path: Option<String> = None;
    if detail.bundle.kind == "pmxeditor_full" {
        if let Ok(mut settings) = state.get_settings() {
            if settings.pmx_editor_path.trim().is_empty() {
                let exe_candidate = ["PmxEditor_x64.exe", "PmxEditor.exe"]
                    .into_iter()
                    .map(|n| target_dir.join(n))
                    .find(|p| p.is_file());
                if let Some(exe) = exe_candidate {
                    let exe_str = exe.to_string_lossy().to_string();
                    settings.pmx_editor_path = exe_str.clone();
                    if state.update_settings(settings).is_ok() {
                        auto_configured_exe_path = Some(exe_str);
                    }
                }
            }
        }
    }

    let message = format!(
        "已对齐 {slug} r{}（新增 {added_files}，更新 {updated_files}，一致 {}，清理 {removed_files}）。",
        plan.revision_no, plan.unchanged_count
    );
    task_guard.finish("succeeded", message.clone());

    Ok(ToolAlignApplyResult {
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
        auto_configured_exe_path,
        message,
    })
}

// -----------------------------------------------------------------------------
// Axum HTTP Handlers
// -----------------------------------------------------------------------------

async fn handle_list_tools(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ListToolsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let include_deleted = query.include_deleted.unwrap_or(false);
    let res = run_blocking_tool(move || {
        list_tool_bundles_sync(&state, query.kind.as_deref(), include_deleted)
    })
    .await?;
    Ok(Json(res))
}

async fn handle_get_tool(
    State(state): State<Arc<AppState>>,
    AxumPath(slug): AxumPath<String>,
    Query(query): Query<GetToolQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let include_deleted = query.include_deleted.unwrap_or(false);
    let res = run_blocking_tool(move || {
        get_tool_bundle_sync(&state, &slug, query.revision_no, include_deleted)
    })
    .await?;
    Ok(Json(res))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HttpUpsertToolBundleRequest {
    #[serde(default)]
    slug: Option<String>,
    name: String,
    kind: String,
    target_app: String,
    #[serde(default)]
    target_version: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    changelog: String,
    #[serde(default)]
    source_node: String,
    #[serde(default)]
    default_install_subdir: String,
    #[serde(default)]
    metadata: Option<serde_json::Value>,
    #[serde(default)]
    expected_revision_no: Option<u64>,
    files: Vec<ToolBundleFileRefInput>,
}

async fn handle_upsert_tool(
    State(state): State<Arc<AppState>>,
    AxumPath(slug): AxumPath<String>,
    Json(body): Json<HttpUpsertToolBundleRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let slug_clean = slug.trim().to_string();
    if !is_valid_tool_slug(&slug_clean) {
        return Err(ApiError::bad_request(format!(
            "Invalid tool bundle slug '{slug_clean}'"
        )));
    }
    if let Some(existing) = body.slug.as_deref().map(str::trim) {
        if !existing.is_empty() && existing != slug_clean {
            return Err(ApiError::bad_request(format!(
                "Body slug '{existing}' does not match path slug '{slug_clean}'"
            )));
        }
    }
    if body.files.len() > MAX_TOOL_BUNDLE_FILES {
        return Err(ApiError::bad_request(format!(
            "Tool bundle file count exceeds limit ({MAX_TOOL_BUNDLE_FILES})"
        )));
    }
    let input = UpsertToolBundleRevisionInput {
        slug: slug_clean,
        name: body.name,
        kind: body.kind,
        target_app: body.target_app,
        target_version: body.target_version,
        description: body.description,
        changelog: body.changelog,
        source_node: body.source_node,
        default_install_subdir: body.default_install_subdir,
        metadata: body.metadata,
        expected_revision_no: body.expected_revision_no,
        files: body.files,
    };

    let res = run_blocking_tool(move || {
        let engine = state.lock_engine()?;
        engine
            .upsert_tool_bundle_revision(input)
            .map_err(map_tool_error)
    })
    .await?;
    Ok(Json(res))
}

async fn handle_delete_tool(
    State(state): State<Arc<AppState>>,
    AxumPath(slug): AxumPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking_tool(move || delete_tool_bundle_sync(&state, &slug)).await?;
    Ok(Json(res))
}

async fn handle_get_tool_file(
    State(state): State<Arc<AppState>>,
    AxumPath((slug, raw_rel_path)): AxumPath<(String, String)>,
    Query(query): Query<GetToolFileQuery>,
) -> Result<Response, ApiError> {
    let trimmed = raw_rel_path.trim().trim_start_matches('/');
    let rel_norm = normalize_rel_path(trimmed)
        .map_err(|e| ApiError::bad_request(format!("Invalid tool file path '{trimmed}': {e}")))?;

    let st_open = Arc::clone(&state);
    let slug_owned = slug.clone();
    let rel_owned = rel_norm.clone();
    let (entry, handle) = run_blocking_tool(move || {
        let detail = get_tool_bundle_sync(&st_open, &slug_owned, query.revision_no, false)?;
        let entry = detail
            .files
            .into_iter()
            .find(|f| f.rel_path == rel_owned)
            .ok_or_else(|| {
                ApiError::not_found(format!(
                    "File '{rel_owned}' not found in tool bundle '{slug_owned}'"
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

    let reader = run_blocking_tool(move || handle.open_stream_reader().map_err(ApiError::from))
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

async fn handle_local_discover_tools(
    State(state): State<Arc<AppState>>,
) -> Result<impl IntoResponse, ApiError> {
    ensure_not_docker(&state)?;
    let res = run_blocking_tool(move || discover_local_tool_sources(&state)).await?;
    Ok(Json(res))
}

async fn handle_local_pack_and_upload(
    State(state): State<Arc<AppState>>,
    Json(req): Json<PackUploadToolRequest>,
) -> Result<impl IntoResponse, ApiError> {
    ensure_not_docker(&state)?;
    let res = pack_and_upload_tool_bundle(state, req).await?;
    Ok(Json(res))
}

async fn handle_local_preview_align(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ToolAlignRequest>,
) -> Result<impl IntoResponse, ApiError> {
    ensure_not_docker(&state)?;
    let res = preview_tool_bundle_align(state, req).await?;
    Ok(Json(res))
}

async fn handle_local_apply_align(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ToolAlignRequest>,
) -> Result<impl IntoResponse, ApiError> {
    ensure_not_docker(&state)?;
    let res = apply_tool_bundle_align(state, req).await?;
    Ok(Json(res))
}

fn unpack_and_store_upload_bundle_zip(
    state: &Arc<AppState>,
    zip_path: &Path,
) -> Result<ToolUploadBundleResponse, ApiError> {
    let staging_dir = state.cas_snapshot()?.staging_dir();
    fs::create_dir_all(&staging_dir)
        .map_err(|e| ApiError::internal(format!("Create staging dir failed: {e}")))?;

    let file = File::open(zip_path)
        .map_err(|e| ApiError::internal(format!("Open upload bundle temp zip failed: {e}")))?;
    let mut archive = ZipArchive::new(BufReader::with_capacity(TOOL_STREAM_IO_BUF_SIZE, file))
        .map_err(|e| ApiError::bad_request(format!("Invalid tool upload ZIP archive: {e}")))?;

    if archive.len() > MAX_UPLOAD_BUNDLE_ENTRIES {
        return Err(ApiError::bad_request(format!(
            "Upload bundle entry count ({}) exceeds limit ({MAX_UPLOAD_BUNDLE_ENTRIES})",
            archive.len()
        )));
    }

    let mut seen_names: HashSet<String> = HashSet::with_capacity(archive.len());
    let mut total_extracted: u64 = 0;
    let mut total_decompressed: u64 = 0;
    let mut stored_blobs: usize = 0;
    let mut skipped_blobs: usize = 0;
    let mut total_bytes: u64 = 0;

    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| ApiError::bad_request(format!("Corrupt ZIP entry at index {i}: {e}")))?;
        if entry.is_dir() {
            return Err(ApiError::bad_request(
                "Upload bundle must not contain directory entries",
            ));
        }
        let raw_name = entry.name().to_string();
        let Some((name, is_zstd)) =
            crate::http_server::parse_bundle_entry_hash(&raw_name, true)
        else {
            return Err(ApiError::bad_request(format!(
                "Invalid blob hash entry name in upload bundle: '{raw_name}'"
            )));
        };
        if !seen_names.insert(name.clone()) {
            return Err(ApiError::bad_request(format!(
                "Duplicate blob hash entry in upload bundle: '{name}'"
            )));
        }

        // Fast skip when already present in both CAS and SQLite blobs table (never nest storage_io_gate!).
        let exists_on_disk = {
            let _io_read = state.acquire_storage_read()?;
            state.cas_snapshot()?.locate_existing_blob(&name)?.is_some()
        };
        if exists_on_disk {
            let exists_in_db = {
                let engine = state.lock_engine()?;
                engine.db().get_blob(&name)?.is_some()
            };
            if exists_in_db {
                state.pin_cas_hashes([name.as_str()]);
                skipped_blobs += 1;
                continue;
            }
        }

        let remaining = MAX_UPLOAD_BUNDLE_TOTAL_EXTRACTED_BYTES.saturating_sub(total_extracted);
        if remaining == 0 {
            return Err(ApiError::bad_request(
                "Upload bundle total extracted size exceeds 256 MiB limit",
            ));
        }
        let read_limit = remaining
            .min(MAX_UPLOAD_BUNDLE_ENTRY_BYTES)
            .saturating_add(1);

        let part_path = staging_dir.join(format!(".tmp-tool-ub-{}.part", Uuid::new_v4()));
        let _part_guard = TempFileGuard(part_path.clone());

        let mut limited = entry.take(read_limit);
        let mut entry_written: u64 = 0;
        let mut buf = [0u8; TOOL_STREAM_IO_BUF_SIZE];
        {
            let part_file = File::create(&part_path)
                .map_err(|e| ApiError::internal(format!("Create temp blob file failed: {e}")))?;
            let mut writer = BufWriter::with_capacity(TOOL_STREAM_IO_BUF_SIZE, part_file);
            loop {
                let n = limited.read(&mut buf).map_err(|e| {
                    ApiError::bad_request(format!("Failed reading ZIP entry '{name}': {e}"))
                })?;
                if n == 0 {
                    break;
                }
                entry_written = entry_written.saturating_add(n as u64);
                total_extracted = total_extracted.saturating_add(n as u64);
                // Always increment counters BEFORE rejecting oversize so no zip-bomb bypass occurs.
                if entry_written > MAX_UPLOAD_BUNDLE_ENTRY_BYTES {
                    return Err(ApiError::bad_request(format!(
                        "ZIP entry '{name}' exceeds 128 MiB limit"
                    )));
                }
                if total_extracted > MAX_UPLOAD_BUNDLE_TOTAL_EXTRACTED_BYTES {
                    return Err(ApiError::bad_request(
                        "Upload bundle total extracted size exceeds 256 MiB limit",
                    ));
                }
                writer
                    .write_all(&buf[..n])
                    .map_err(|e| ApiError::internal(format!("Write temp blob file failed: {e}")))?;
            }
            writer
                .flush()
                .map_err(|e| ApiError::internal(format!("Flush temp blob file failed: {e}")))?;
        }

        let zstd_max_raw = if is_zstd {
            let remaining_decompressed =
                MAX_UPLOAD_BUNDLE_TOTAL_EXTRACTED_BYTES.saturating_sub(total_decompressed);
            if remaining_decompressed == 0 {
                return Err(ApiError {
                    status: StatusCode::PAYLOAD_TOO_LARGE,
                    message: "Upload bundle total decompressed size exceeds 256 MiB limit"
                        .to_string(),
                    error_code: Some("PAYLOAD_TOO_LARGE"),
                    extra: None,
                });
            }
            Some(remaining_decompressed.min(MAX_UPLOAD_BUNDLE_ENTRY_BYTES))
        } else {
            None
        };

        let put_res = state
            .put_verified_blob_file_with_codec_capped(
                &name,
                &part_path,
                is_zstd,
                None,
                zstd_max_raw,
            )
            .map_err(|err| {
                if err.message.contains("decompressed-size-exceeded>") {
                    ApiError {
                        status: StatusCode::PAYLOAD_TOO_LARGE,
                        message: format!(
                            "Zstd entry '{name}' decompressed size exceeds bundle limit"
                        ),
                        error_code: Some("PAYLOAD_TOO_LARGE"),
                        extra: None,
                    }
                } else {
                    err
                }
            })?;
        total_decompressed = total_decompressed.saturating_add(put_res.raw_size);
        if total_decompressed > MAX_UPLOAD_BUNDLE_TOTAL_EXTRACTED_BYTES {
            return Err(ApiError {
                status: StatusCode::PAYLOAD_TOO_LARGE,
                message: "Upload bundle total decompressed size exceeds 256 MiB limit".to_string(),
                error_code: Some("PAYLOAD_TOO_LARGE"),
                extra: None,
            });
        }
        if put_res.existed {
            skipped_blobs += 1;
        } else {
            stored_blobs += 1;
            total_bytes = total_bytes.saturating_add(put_res.raw_size);
        }
    }

    Ok(ToolUploadBundleResponse {
        ok: true,
        stored_blobs,
        skipped_blobs,
        total_bytes,
    })
}

async fn handle_upload_bundle(
    State(state): State<Arc<AppState>>,
    body: axum::body::Body,
) -> Result<impl IntoResponse, ApiError> {
    let staging_dir = {
        let st = Arc::clone(&state);
        run_blocking_tool(move || Ok(st.cas_snapshot()?.staging_dir())).await?
    };
    let tmp_path = staging_dir.join(format!(".tmp-tool-upload-bundle-{}.zip", Uuid::new_v4()));
    let tmp_guard = Arc::new(TempFileGuard(tmp_path.clone()));

    let (tx, mut rx) = tokio::sync::mpsc::channel::<axum::body::Bytes>(4);
    let writer_path = tmp_path.clone();
    let writer_guard = Arc::clone(&tmp_guard);
    let writer_task = tokio::task::spawn_blocking(move || -> Result<(), ApiError> {
        let _guard = writer_guard;
        if let Some(parent) = writer_path.parent() {
            fs::create_dir_all(parent).map_err(|e| ApiError::internal(e.to_string()))?;
        }
        let file = File::create(&writer_path)
            .map_err(|e| ApiError::internal(format!("Create upload bundle temp zip failed: {e}")))?;
        let mut writer = BufWriter::with_capacity(128 * 1024, file);
        while let Some(chunk) = rx.blocking_recv() {
            writer
                .write_all(&chunk)
                .map_err(|e| ApiError::internal(format!("Write upload bundle temp zip failed: {e}")))?;
        }
        writer
            .flush()
            .map_err(|e| ApiError::internal(format!("Flush upload bundle temp zip failed: {e}")))?;
        Ok(())
    });

    let mut received: u64 = 0;
    let max_bytes = TOOL_BUNDLE_UPLOAD_BODY_LIMIT as u64;
    let mut stream = std::pin::pin!(body.into_data_stream());
    let mut stream_err: Option<ApiError> = None;
    while let Some(next) = std::future::poll_fn(|cx| {
        futures_core::Stream::poll_next(stream.as_mut(), cx)
    })
    .await
    {
        match next {
            Ok(chunk) => {
                if !chunk.is_empty() {
                    received = received.saturating_add(chunk.len() as u64);
                    if received > max_bytes {
                        stream_err = Some(ApiError {
                            status: StatusCode::PAYLOAD_TOO_LARGE,
                            message: "Tool upload bundle exceeds 128 MiB limit".to_string(),
                            error_code: Some("PAYLOAD_TOO_LARGE"),
                            extra: None,
                        });
                        break;
                    }
                    state.transfers.record_upload_bytes(chunk.len() as u64);
                    if tx.send(chunk).await.is_err() {
                        break;
                    }
                }
            }
            Err(err) => {
                stream_err = Some(ApiError::bad_request(format!(
                    "Upload bundle body stream error: {err}"
                )));
                break;
            }
        }
    }
    drop(tx);
    let writer_res = writer_task
        .await
        .map_err(|e| ApiError::internal(format!("Upload bundle writer join error: {e}")))?;
    if let Some(err) = stream_err {
        return Err(err);
    }
    writer_res?;

    let st_unpack = Arc::clone(&state);
    let zip_path = tmp_path.clone();
    let unpack_guard = Arc::clone(&tmp_guard);
    let res = run_blocking_tool(move || {
        let _guard = unpack_guard;
        unpack_and_store_upload_bundle_zip(&st_unpack, &zip_path)
    })
    .await?;
    Ok(Json(res))
}

async fn handle_download_bundle(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<ToolDownloadBundleRequest>,
) -> Result<Response, ApiError> {
    if body.hashes.is_empty() {
        return Err(ApiError::bad_request("hashes must not be empty"));
    }
    if body.hashes.len() > TOOL_DOWNLOAD_BUNDLE_MAX_HASHES {
        return Err(ApiError::bad_request(format!(
            "Too many hashes requested ({}); max {TOOL_DOWNLOAD_BUNDLE_MAX_HASHES}",
            body.hashes.len()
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
                "Invalid blake3 hash in tool download bundle request: '{raw}'"
            )));
        }
        if seen.insert(norm.clone()) {
            requested.push(norm);
        }
    }

    let st_build = Arc::clone(&state);
    let (file, tmp_guard, zip_len, included_count, omitted_count) = run_blocking_tool(move || {
        let allowed_hashes: HashSet<String> = {
            let engine = st_build.lock_engine()?;
            engine
                .db()
                .list_tool_bundle_referenced_hashes()
                .map_err(map_tool_error)?
                .into_iter()
                .map(|h| h.to_ascii_lowercase())
                .collect()
        };

        let io_read = st_build.acquire_storage_read()?;
        let cas = st_build.cas_snapshot()?;
        let staging_dir = cas.staging_dir();
        fs::create_dir_all(&staging_dir)
            .map_err(|e| ApiError::internal(format!("Create staging dir failed: {e}")))?;
        let tmp_path = staging_dir.join(format!(".tmp-tool-dl-srv-{}.zip", Uuid::new_v4()));
        let tmp_guard = TempFileGuard(tmp_path.clone());

        let out_file = File::create(&tmp_path)
            .map_err(|e| ApiError::internal(format!("Create tool bundle temp zip failed: {e}")))?;
        let mut zip = ZipWriter::new(BufWriter::with_capacity(128 * 1024, out_file));

        let mut total_uncompressed: u64 = 0;
        let mut included_count: usize = 0;
        let mut omitted_count: usize = 0;

        for hash in requested {
            // Security: ONLY serve blobs referenced by tool_bundle_files.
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
                > TOOL_DOWNLOAD_BUNDLE_MAX_UNCOMPRESSED_BYTES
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
            .map_err(|e| ApiError::internal(format!("Tool bundle ZIP finish failed: {e}")))?;
        buf_writer
            .flush()
            .map_err(|e| ApiError::internal(format!("Tool bundle ZIP flush failed: {e}")))?;
        drop(buf_writer);
        drop(io_read);

        let read_file = File::open(&tmp_path)
            .map_err(|e| ApiError::internal(format!("Open tool bundle temp zip failed: {e}")))?;
        let zip_len = read_file
            .metadata()
            .map_err(|e| ApiError::internal(format!("Stat tool bundle temp zip failed: {e}")))?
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
        builder = builder.header("X-Vault-Bundle-Count", val);
    }
    if let Ok(val) = HeaderValue::from_str(&omitted_count.to_string()) {
        builder = builder.header("X-Vault-Bundle-Omitted", val);
    }
    builder
        .body(body)
        .map_err(|e| ApiError::internal(format!("Failed to build tool bundle response: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::write::SimpleFileOptions;
    use zip::CompressionMethod;
    use axum::body::{to_bytes, Body};
    use axum::http::Request;
    use tempfile::TempDir;
    use tower::ServiceExt;

    fn make_zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            for (name, data) in entries {
                zip.start_file(*name, opts).unwrap();
                zip.write_all(data).unwrap();
            }
            zip.finish().unwrap();
        }
        cursor.into_inner()
    }

    #[tokio::test]
    async fn upload_bundle_roundtrip_dedup_bad_hash_and_oversize_bomb_guard() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let workspace = tmp.path().join("workspace");
        fs::create_dir_all(&workspace).unwrap();
        let state = Arc::new(
            AppState::initialize_with_options(Some(&vault_root), Some(&workspace), None, "docker")
                .unwrap(),
        );
        let app = crate::http_server::build_router(Arc::clone(&state), None);

        let a = b"plugin alpha contents repeated ".repeat(100);
        let b = b"plugin beta binary data".to_vec();
        let ha = CasStore::hash_bytes(&a);
        let hb = CasStore::hash_bytes(&b);

        // Valid upload roundtrip
        let zip_ok = make_zip_bytes(&[(&ha, &a), (&hb, &b)]);
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/tools/blobs/upload-bundle")
                    .header(header::CONTENT_TYPE, "application/zip")
                    .body(Body::from(zip_ok.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
        let parsed: ToolUploadBundleResponse = serde_json::from_slice(&body).unwrap();
        assert!(parsed.ok);
        assert_eq!(parsed.stored_blobs, 2);
        assert_eq!(parsed.skipped_blobs, 0);
        assert_eq!(parsed.total_bytes, (a.len() + b.len()) as u64);

        // Re-uploading same ZIP skips existing blobs
        let resp_dup = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/tools/blobs/upload-bundle")
                    .header(header::CONTENT_TYPE, "application/zip")
                    .body(Body::from(zip_ok))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_dup.status(), StatusCode::OK);
        let parsed_dup: ToolUploadBundleResponse =
            serde_json::from_slice(&to_bytes(resp_dup.into_body(), 1024 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(parsed_dup.stored_blobs, 0);
        assert_eq!(parsed_dup.skipped_blobs, 2);

        // Reject invalid entry name
        let bad_name_zip = make_zip_bytes(&[("../evil", b"boom")]);
        let resp_bad = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/tools/blobs/upload-bundle")
                    .header(header::CONTENT_TYPE, "application/zip")
                    .body(Body::from(bad_name_zip))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_bad.status(), StatusCode::BAD_REQUEST);

        // Reject uppercase hash entry name (must be strict lowercase 64-hex)
        let hc_bytes = b"uppercase test payload";
        let hc_upper = CasStore::hash_bytes(hc_bytes).to_ascii_uppercase();
        let upper_zip = make_zip_bytes(&[(&hc_upper, hc_bytes)]);
        let resp_upper = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/tools/blobs/upload-bundle")
                    .header(header::CONTENT_TYPE, "application/zip")
                    .body(Body::from(upper_zip))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_upper.status(), StatusCode::BAD_REQUEST);

        // Reject mismatched BLAKE3 payload (fail-closed)
        let fake_hash = "0".repeat(64);
        let tamper_zip = make_zip_bytes(&[(&fake_hash, b"tampered")]);
        let resp_tamper = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/tools/blobs/upload-bundle")
                    .header(header::CONTENT_TYPE, "application/zip")
                    .body(Body::from(tamper_zip))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_tamper.status(), StatusCode::BAD_REQUEST);

        // Reject oversized single entry (>128 MiB) without buffering in RAM
        let bomb_hash = "f".repeat(64);
        let bomb_zip_path = tmp.path().join("bomb.zip");
        {
            let f = File::create(&bomb_zip_path).unwrap();
            let mut zip = ZipWriter::new(BufWriter::new(f));
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            zip.start_file(&bomb_hash, opts).unwrap();
            let zeros = vec![0u8; 1024 * 1024];
            for _ in 0..129 {
                zip.write_all(&zeros).unwrap();
            }
            zip.finish().unwrap();
        }
        let bomb_bytes = fs::read(&bomb_zip_path).unwrap();
        let resp_bomb = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/tools/blobs/upload-bundle")
                    .header(header::CONTENT_TYPE, "application/zip")
                    .body(Body::from(bomb_bytes))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_bomb.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn download_bundle_gates_non_tool_hashes_and_packs_cleanly() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let workspace = tmp.path().join("workspace");
        fs::create_dir_all(&workspace).unwrap();
        let state = Arc::new(
            AppState::initialize_with_options(Some(&vault_root), Some(&workspace), None, "docker")
                .unwrap(),
        );
        let app = crate::http_server::build_router(Arc::clone(&state), None);

        let tool_bytes = b"tool addon source code ".repeat(50);
        let tool_hash = CasStore::hash_bytes(&tool_bytes);
        state.put_verified_blob(&tool_hash, &tool_bytes).unwrap();

        let non_tool_bytes = b"SECRET_MODEL_BLOB_MUST_NOT_LEAK";
        let non_tool_hash = CasStore::hash_bytes(non_tool_bytes);
        state
            .put_verified_blob(&non_tool_hash, non_tool_bytes)
            .unwrap();

        // Register only tool_hash in tool_bundle_files
        {
            let engine = state.lock_engine().unwrap();
            engine
                .upsert_tool_bundle_revision(UpsertToolBundleRevisionInput {
                    slug: "test-tool-bundle".into(),
                    name: "Test Tool".into(),
                    kind: "custom_tool".into(),
                    target_app: "Blender".into(),
                    target_version: "4.2".into(),
                    description: String::new(),
                    changelog: "r1".into(),
                    source_node: "nas".into(),
                    default_install_subdir: String::new(),
                    metadata: None,
                    expected_revision_no: None,
                    files: vec![ToolBundleFileRefInput {
                        rel_path: "addon/__init__.py".into(),
                        blake3_hash: tool_hash.clone(),
                        raw_size: tool_bytes.len() as u64,
                        is_executable: false,
                    }],
                })
                .unwrap();
        }

        // Request empty / invalid / >1024 rejected with 400
        for bad_json in [
            serde_json::json!({ "hashes": [] }),
            serde_json::json!({ "hashes": ["bad"] }),
            serde_json::json!({ "hashes": (0..1025).map(|i| format!("{i:064x}")).collect::<Vec<_>>() }),
        ] {
            let r = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/v2/tools/blobs/download-bundle")
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(bad_json.to_string()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::BAD_REQUEST);
        }

        // Mixed request serves tool_hash, refuses/omits non_tool_hash (legacy plain mode)
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/tools/blobs/download-bundle")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({ "hashes": [tool_hash, non_tool_hash] }).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(resp.headers().get("x-vault-bundle-count").unwrap(), "1");
        assert_eq!(resp.headers().get("x-vault-bundle-omitted").unwrap(), "1");
        assert_eq!(
            resp.headers().get(header::CONTENT_TYPE).unwrap(),
            "application/zip"
        );

        let zip_bytes = to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
        let mut archive = ZipArchive::new(std::io::Cursor::new(&zip_bytes)).unwrap();
        assert_eq!(archive.len(), 1);
        let mut entry = archive.by_index(0).unwrap();
        assert_eq!(entry.name(), tool_hash);
        assert_eq!(entry.compression(), CompressionMethod::Deflated);
        let mut got = Vec::new();
        entry.read_to_end(&mut got).unwrap();
        assert_eq!(got, tool_bytes);

        // Opt-in zero-recompress download-bundle returns `{hash}.zst` Stored and still gates non-tool blob
        let resp_z = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/tools/blobs/download-bundle")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(crate::http_server::ACCEPT_ZSTD_BUNDLE_HEADER, "1")
                    .body(Body::from(
                        serde_json::json!({ "hashes": [tool_hash, non_tool_hash] }).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_z.status(), StatusCode::OK);
        assert_eq!(resp_z.headers().get("x-vault-bundle-count").unwrap(), "1");
        assert_eq!(resp_z.headers().get("x-vault-bundle-omitted").unwrap(), "1");
        let zip_z_bytes = to_bytes(resp_z.into_body(), 4 * 1024 * 1024).await.unwrap();
        let mut arch_z = ZipArchive::new(std::io::Cursor::new(&zip_z_bytes)).unwrap();
        assert_eq!(arch_z.len(), 1);
        let mut raw_zst = Vec::new();
        {
            let mut ez = arch_z.by_index(0).unwrap();
            assert_eq!(ez.name(), format!("{tool_hash}.zst"));
            assert_eq!(ez.compression(), CompressionMethod::Stored);
            ez.read_to_end(&mut raw_zst).unwrap();
        }
        let (disk_zst, disk_comp) = state.read_raw_blob_on_disk(&tool_hash).unwrap().unwrap();
        assert_eq!(disk_comp, CompressionKind::Zstd);
        assert_eq!(raw_zst, disk_zst);

        // Client extractor verifies `{hash}.zst` Stored directly into a clean desktop CAS
        let tmp_dst = TempDir::new().unwrap();
        let dst_state = Arc::new(
            AppState::initialize_with_options(
                Some(&tmp_dst.path().join("vault")),
                Some(&tmp_dst.path().join("ws")),
                None,
                "desktop",
            )
            .unwrap(),
        );
        let dl_zip_path = tmp_dst.path().join("dl_zst.zip");
        fs::write(&dl_zip_path, &zip_z_bytes).unwrap();
        let mut exp_sizes = HashMap::new();
        exp_sizes.insert(tool_hash.clone(), tool_bytes.len() as u64);
        let (ex_hashes, ex_bytes) = extract_verified_tool_bundle_zip(
            &dst_state,
            &dl_zip_path,
            &exp_sizes,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(ex_hashes, vec![tool_hash.clone()]);
        assert_eq!(ex_bytes, tool_bytes.len() as u64);
        assert_eq!(dst_state.read_blob_bytes(&tool_hash).unwrap(), tool_bytes);

        // Upload-bundle accepts `{hash}.zst` Stored, rejects uppercase `.ZST`/hash, duplicate mix, and bad BLAKE3
        let reup = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/tools/blobs/upload-bundle")
                    .header(header::CONTENT_TYPE, "application/zip")
                    .body(Body::from(zip_z_bytes))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(reup.status(), StatusCode::OK);

        let upper_zst = make_zip_bytes(&[(&format!("{}.zst", tool_hash.to_ascii_uppercase()), &raw_zst)]);
        let resp_uz = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/tools/blobs/upload-bundle")
                    .header(header::CONTENT_TYPE, "application/zip")
                    .body(Body::from(upper_zst))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_uz.status(), StatusCode::BAD_REQUEST);

        let mut dup_mix = Vec::new();
        {
            let mut zw = ZipWriter::new(std::io::Cursor::new(&mut dup_mix));
            let st_opt = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            zw.start_file(&tool_hash, st_opt).unwrap();
            zw.write_all(&tool_bytes).unwrap();
            zw.start_file(format!("{tool_hash}.zst"), st_opt).unwrap();
            zw.write_all(&raw_zst).unwrap();
            zw.finish().unwrap();
        }
        let resp_dm = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/tools/blobs/upload-bundle")
                    .header(header::CONTENT_TYPE, "application/zip")
                    .body(Body::from(dup_mix))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_dm.status(), StatusCode::BAD_REQUEST);

        let fake_zst_hash = "d".repeat(64);
        let mut bad_zst = Vec::new();
        {
            let mut zw = ZipWriter::new(std::io::Cursor::new(&mut bad_zst));
            let st_opt = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            zw.start_file(format!("{fake_zst_hash}.zst"), st_opt).unwrap();
            zw.write_all(&raw_zst).unwrap();
            zw.finish().unwrap();
        }
        let resp_bz = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/tools/blobs/upload-bundle")
                    .header(header::CONTENT_TYPE, "application/zip")
                    .body(Body::from(bad_zst))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_bz.status(), StatusCode::BAD_REQUEST);
        assert!(state.cas_snapshot().unwrap().locate_existing_blob(&fake_zst_hash).unwrap().is_none());

        // Reject internal whitespace before `.zst`
        let ws_zst = make_zip_bytes(&[(&format!("{tool_hash} .zst"), &raw_zst)]);
        let resp_ws = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/tools/blobs/upload-bundle")
                    .header(header::CONTENT_TYPE, "application/zip")
                    .body(Body::from(ws_zst))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_ws.status(), StatusCode::BAD_REQUEST);

        // Reject tiny `.zst` bomb expanding past MAX_UPLOAD_BUNDLE_ENTRY_BYTES (128 MiB) with 413
        let tmp_bomb_src = TempDir::new().unwrap();
        let st_bomb_src = AppState::initialize_with_options(
            Some(&tmp_bomb_src.path().join("vault")),
            Some(&tmp_bomb_src.path().join("ws")),
            None,
            "docker",
        )
        .unwrap();
        let bomb_raw = vec![0u8; 129 * 1024 * 1024];
        let bomb_hash = CasStore::hash_bytes(&bomb_raw);
        st_bomb_src.put_verified_blob(&bomb_hash, &bomb_raw).unwrap();
        let (bomb_zst, bomb_comp) = st_bomb_src
            .read_raw_blob_on_disk(&bomb_hash)
            .unwrap()
            .unwrap();
        assert_eq!(bomb_comp, CompressionKind::Zstd);
        let mut zst_bomb_zip = Vec::new();
        {
            let mut zw = ZipWriter::new(std::io::Cursor::new(&mut zst_bomb_zip));
            let st_opt = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            zw.start_file(format!("{bomb_hash}.zst"), st_opt).unwrap();
            zw.write_all(&bomb_zst).unwrap();
            zw.finish().unwrap();
        }
        let resp_zb = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/tools/blobs/upload-bundle")
                    .header(header::CONTENT_TYPE, "application/zip")
                    .body(Body::from(zst_bomb_zip))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_zb.status(), StatusCode::PAYLOAD_TOO_LARGE);
        assert!(state
            .cas_snapshot()
            .unwrap()
            .locate_existing_blob(&bomb_hash)
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn pack_and_upload_cancellation_leaves_zero_committed_revision() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("client_vault");
        let workspace = tmp.path().join("client_ws");
        fs::create_dir_all(&workspace).unwrap();
        let state = Arc::new(
            AppState::initialize_with_options(Some(&vault_root), Some(&workspace), None, "desktop")
                .unwrap(),
        );

        // Start a mock NAS server that hangs on /api/blobs/check so cancellation aborts cleanly mid-flight.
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

        let src_dir = tmp.path().join("addon_src");
        fs::create_dir_all(src_dir.join("scripts").join("addons").join("demo")).unwrap();
        fs::write(
            src_dir.join("scripts").join("addons").join("demo").join("__init__.py"),
            b"print('hello')",
        )
        .unwrap();

        let st_run = Arc::clone(&state);
        let src_str = src_dir.to_string_lossy().to_string();
        let pack_task = tokio::spawn(async move {
            pack_and_upload_tool_bundle(
                st_run,
                PackUploadToolRequest {
                    slug: "cancel-demo".into(),
                    name: "Cancel Demo".into(),
                    kind: "blender_addons".into(),
                    target_app: "Blender".into(),
                    target_version: Some("4.2".into()),
                    description: None,
                    changelog: Some("should not commit".into()),
                    source_dir: src_str,
                    selected_items: Some(vec!["scripts/addons/demo".into()]),
                    include_blender_config: Some(false),
                    push_to_nas: Some(true),
                },
            )
            .await
        });

        // Wait until the running tool_upload task reaches checking_remote, then cancel it.
        let mut cancelled_id = None;
        for _ in 0..100 {
            let snap = state.live_transfer_status();
            if let Some(t) = snap
                .tasks
                .iter()
                .find(|t| t.kind == "tool_upload" && t.status == "running" && t.stage == "checking_remote")
            {
                let res = cancel_transfer_task_by_id(&state, &t.id).await.unwrap();
                assert!(res.ok && res.cancelled);
                cancelled_id = Some(t.id.clone());
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let cancelled_id = cancelled_id.expect("tool_upload task should reach checking_remote");

        let pack_err = pack_task.await.unwrap().unwrap_err();
        assert_eq!(pack_err.status, StatusCode::CONFLICT);
        assert_eq!(pack_err.error_code, Some("TASK_CANCELLED"));
        assert_eq!(pack_err.message, "已取消打包上传");

        let final_snap = state.live_transfer_status();
        let task_after = final_snap
            .tasks
            .iter()
            .find(|t| t.id == cancelled_id)
            .unwrap();
        assert_eq!(task_after.status, "cancelled");
        assert!(!task_after.cancellable);

        // Zero revision committed locally!
        assert!(get_tool_bundle_sync(&state, "cancel-demo", None, true).is_err());

        server_task.abort();
    }

    #[test]
    fn discover_local_tool_sources_infers_fresh_and_portable_blender_from_exe() {
        let tmp = TempDir::new().unwrap();
        let fake_appdata_blender = tmp.path().join("appdata_blender");
        fs::create_dir_all(&fake_appdata_blender).unwrap();

        // (a) Fresh Blender 5.3 install: <install>/5.3/scripts exists, APPDATA/5.3 does NOT exist yet
        let fresh_install = tmp.path().join("Blender 5.3");
        fs::create_dir_all(fresh_install.join("5.3").join("scripts")).unwrap();
        let fresh_exe = fresh_install.join("blender.exe");
        fs::write(&fresh_exe, b"EXE").unwrap();

        let fresh = discover_local_tool_sources_with_blender_exe(
            None,
            Some(fresh_exe.to_string_lossy().as_ref()),
            Some(&fake_appdata_blender),
        );
        assert_eq!(
            fresh.default_blender_config_root,
            fake_appdata_blender.to_string_lossy()
        );
        assert_eq!(fresh.configured_blender_exe, fresh_exe.to_string_lossy());
        assert_eq!(fresh.blender_versions.len(), 1);
        assert_eq!(fresh.blender_versions[0].version, "5.3");
        assert!(!fresh.blender_versions[0].is_portable);
        assert!(!fresh.blender_versions[0].config_dir_exists);
        assert_eq!(
            fresh.blender_versions[0].base_dir,
            fake_appdata_blender.join("5.3").to_string_lossy()
        );

        // (b) Portable Blender 5.3 install: <install>/5.3/portable exists
        let port_install = tmp.path().join("blender-5.3.0-windows-x64");
        let port_dir = port_install.join("5.3").join("portable");
        fs::create_dir_all(port_dir.join("scripts").join("addons").join("demo_addon")).unwrap();
        let port_exe = port_install.join("blender.exe");
        fs::write(&port_exe, b"EXE").unwrap();

        let portable = discover_local_tool_sources_with_blender_exe(
            None,
            Some(port_exe.to_string_lossy().as_ref()),
            Some(&fake_appdata_blender),
        );
        assert_eq!(portable.blender_versions.len(), 1);
        assert_eq!(portable.blender_versions[0].version, "5.3");
        assert!(portable.blender_versions[0].is_portable);
        assert!(portable.blender_versions[0].config_dir_exists);
        assert_eq!(
            portable.blender_versions[0].base_dir,
            port_dir.to_string_lossy()
        );
        assert_eq!(portable.blender_versions[0].addon_items.len(), 1);

        // (c) Folder-name fallback when no version subdir exists
        let folder_only = tmp.path().join("blender-4.2.1-windows-x64");
        fs::create_dir_all(&folder_only).unwrap();
        let folder_exe = folder_only.join("blender.exe");
        fs::write(&folder_exe, b"EXE").unwrap();
        let fb = discover_local_tool_sources_with_blender_exe(
            None,
            Some(folder_exe.to_string_lossy().as_ref()),
            Some(&fake_appdata_blender),
        );
        assert_eq!(fb.blender_versions.len(), 1);
        assert_eq!(fb.blender_versions[0].version, "4.2");
        assert!(!fb.blender_versions[0].config_dir_exists);
        assert!(!fb.blender_versions[0].is_portable);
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

        let src_dir = tmp.path().join("compressible_addon");
        let addon_dir = src_dir.join("scripts").join("addons").join("demo");
        fs::create_dir_all(&addon_dir).unwrap();
        let raw_payload = "# TOOL_COMPRESSIBLE_PAYLOAD_0123456789ABCDEF\n".repeat(12_000);
        let raw_size = raw_payload.len() as u64;
        fs::write(addon_dir.join("__init__.py"), raw_payload.as_bytes()).unwrap();

        let res = pack_and_upload_tool_bundle(
            Arc::clone(&pc_state),
            PackUploadToolRequest {
                slug: "wire-telemetry-tool".into(),
                name: "Wire Telemetry Tool".into(),
                kind: "blender_addons".into(),
                target_app: "Blender".into(),
                target_version: Some("4.2".into()),
                description: None,
                changelog: Some("compressible upload".into()),
                source_dir: src_dir.to_string_lossy().to_string(),
                selected_items: Some(vec!["scripts/addons/demo".into()]),
                include_blender_config: Some(false),
                push_to_nas: Some(true),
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
            .find(|t| t.kind == "tool_upload")
            .expect("tool_upload task should exist");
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
                "/api/v2/tools/blobs/upload-bundle",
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
                "/api/v2/tools/:slug",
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

        let fb_res = pack_and_upload_tool_bundle(
            Arc::clone(&fb_pc_state),
            PackUploadToolRequest {
                slug: "wire-telemetry-tool-fb".into(),
                name: "Wire Telemetry Tool FB".into(),
                kind: "blender_addons".into(),
                target_app: "Blender".into(),
                target_version: Some("4.2".into()),
                description: None,
                changelog: Some("fallback upload".into()),
                source_dir: src_dir.to_string_lossy().to_string(),
                selected_items: Some(vec!["scripts/addons/demo".into()]),
                include_blender_config: Some(false),
                push_to_nas: Some(true),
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
            .find(|t| t.kind == "tool_upload")
            .expect("fallback tool_upload task should exist");
        assert_eq!(fb_task_item.status, "succeeded");
        assert_eq!(fb_task_item.total_bytes, Some(zip_sent + put_sent));
        assert_eq!(fb_task_item.transferred_bytes, zip_sent + put_sent);

        fb_task.abort();
    }
}
