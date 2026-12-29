use crate::api_types::{BlobCheckRequest, BlobCheckResponse};
use crate::image_meta::content_type_for_path;
use crate::service::{ApiError, AppState};
use crate::sync_client::{
    apply_remote_auth, detect_cloudflare_access_block, preview_utf8, same_origin_redirect_policy,
    RemoteAuthHeaders,
};
use crate::transfer_telemetry::CountingDownloadReader;
use crate::v2_downloads::build_content_disposition;
use crate::v2_mirror::{detect_local_software_paths_with_state, resolve_remote_tool_endpoint};
use crate::v2_streaming::body_from_blocking_reader;
use axum::extract::{DefaultBodyLimit, Path as AxumPath, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Local;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;
use vault_core::{
    is_valid_tool_kind, is_valid_tool_slug, normalize_rel_path, CasStore, CompressionKind,
    ToolBundleDetail, ToolBundleFileEntry, ToolBundleFileRefInput, ToolBundleSummary,
    UpsertToolBundleRevisionInput, VaultError, TOOL_BUNDLE_KINDS,
};

const TOOL_MANIFEST_BODY_LIMIT: usize = 16 * 1024 * 1024;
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
    Router::new()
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
            "/api/v2/tools/:slug",
            get(handle_get_tool)
                .put(handle_upsert_tool)
                .delete(handle_delete_tool),
        )
        .route(
            "/api/v2/tools/:slug/files/*rel_path",
            get(handle_get_tool_file),
        )
        .layer(DefaultBodyLimit::max(TOOL_MANIFEST_BODY_LIMIT))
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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalToolDiscoveryResult {
    pub pmx_editor: LocalPmxEditorSource,
    pub blender_versions: Vec<LocalBlenderVersionSource>,
    pub platform: String,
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
    pub message: String,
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

struct TransferTaskGuard {
    state: Arc<AppState>,
    id: String,
    finished: bool,
}

impl TransferTaskGuard {
    fn start(
        state: Arc<AppState>,
        kind: &str,
        title: String,
        direction: &str,
        total_bytes: Option<u64>,
        total_items: Option<u64>,
    ) -> Self {
        let id = format!("{kind}:{}", Uuid::new_v4());
        state.transfers.start_task(
            id.clone(),
            kind,
            title,
            direction,
            total_bytes,
            total_items,
            None,
            false,
        );
        Self {
            state,
            id,
            finished: false,
        }
    }

    fn id(&self) -> &str {
        &self.id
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
            self.state
                .transfers
                .finish_task(&self.id, "failed", "任务异常中止");
        }
    }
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

    while let Some((dir_path, rel_prefix)) = stack.pop() {
        let entries = fs::read_dir(&dir_path).map_err(|e| {
            ApiError::bad_request(format!("读取目录失败 {}: {e}", dir_path.display()))
        })?;
        let is_top_level = rel_prefix.is_empty();

        for entry_res in entries {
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

pub(crate) fn discover_local_tool_sources_from(
    configured_exe_path: Option<&str>,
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
    let blender_root = blender_root_override
        .map(Path::to_path_buf)
        .or_else(default_blender_config_root);
    if let Some(root) = blender_root.filter(|p| p.is_dir()) {
        if let Ok(entries) = fs::read_dir(&root) {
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
                    list_immediate_blender_items(
                        &extensions_dir,
                        "extensions/user_default",
                        "extension",
                    )
                } else {
                    Vec::new()
                };
                let config_dir = base_dir.join("config");
                let has_userpref = config_dir.join("userpref.blend").is_file();
                let has_startup = config_dir.join("startup.blend").is_file();

                blender_versions.push(LocalBlenderVersionSource {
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
                });
            }
        }
    }

    blender_versions.sort_by(|a, b| {
        let ka = parse_version_sort_key(&a.version);
        let kb = parse_version_sort_key(&b.version);
        kb.cmp(&ka).then_with(|| b.version.cmp(&a.version))
    });

    LocalToolDiscoveryResult {
        pmx_editor: pmx,
        blender_versions,
        platform: std::env::consts::OS.to_string(),
    }
}

pub fn discover_local_tool_sources(state: &AppState) -> Result<LocalToolDiscoveryResult, ApiError> {
    ensure_not_docker(state)?;
    let configured_exe = state
        .get_settings()
        .ok()
        .map(|s| s.pmx_editor_path.trim().to_string())
        .filter(|s| !s.is_empty());
    let exe_path = configured_exe
        .or_else(|| detect_local_software_paths_with_state(state).pmx_editor_path);
    Ok(discover_local_tool_sources_from(exe_path.as_deref(), None))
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

async fn push_bundle_to_remote_nas(
    state: &Arc<AppState>,
    base_url: &str,
    auth: &RemoteAuthHeaders,
    input: &UpsertToolBundleRevisionInput,
    task_id: &str,
) -> Result<(usize, usize, u64), String> {
    let client = build_tool_http_client().map_err(|e| e.message)?;

    let mut unique_map: HashMap<String, (u64, String)> = HashMap::new();
    for f in &input.files {
        unique_map
            .entry(f.blake3_hash.to_ascii_lowercase())
            .or_insert_with(|| (f.raw_size, f.rel_path.clone()));
    }
    let all_hashes: Vec<String> = unique_map.keys().cloned().collect();
    let mut missing_hashes: Vec<String> = Vec::new();

    for chunk in all_hashes.chunks(BLOB_CHECK_BATCH_SIZE) {
        let req_body = BlobCheckRequest {
            hashes: chunk.to_vec(),
        };
        let resp = apply_remote_auth(
            client
                .post(format!("{base_url}/api/blobs/check"))
                .json(&req_body),
            auth,
        )
        .send()
        .await
        .map_err(|e| format!("检查 NAS 已有块失败: {e}"))?;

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
            .map_err(|e| format!("读取 /api/blobs/check 响应失败: {e}"))?;
        let preview = preview_utf8(&bytes, 1024);
        if let Some(cf_err) =
            detect_cloudflare_access_block(status.as_u16(), &content_type, &final_url, &preview)
        {
            return Err(cf_err);
        }
        if !status.is_success() {
            return Err(format!(
                "NAS /api/blobs/check 失败 (HTTP {}): {}",
                status.as_u16(),
                preview
            ));
        }
        let check: BlobCheckResponse = serde_json::from_slice(&bytes)
            .map_err(|e| format!("解析 /api/blobs/check 响应失败: {e}"))?;
        for h in check.missing {
            let clean = h.trim().to_ascii_lowercase();
            if !clean.is_empty() {
                missing_hashes.push(clean);
            }
        }
    }

    let skipped_blobs = all_hashes.len().saturating_sub(missing_hashes.len());
    let total_missing_bytes: u64 = missing_hashes
        .iter()
        .filter_map(|h| unique_map.get(h).map(|(sz, _)| *sz))
        .sum();
    state.transfers.update_task(
        task_id,
        Some("uploading"),
        Some(&format!(
            "待增量上传 {} 个新文件块（跳过 {} 个已存在块）",
            missing_hashes.len(),
            skipped_blobs
        )),
        Some(if missing_hashes.is_empty() { 0.9 } else { 0.1 }),
        Some(0),
        Some(Some(total_missing_bytes)),
        Some(0),
        Some(Some(missing_hashes.len() as u64)),
    );

    let mut uploaded_blobs = 0usize;
    let mut uploaded_bytes = 0u64;
    for (idx, hash) in missing_hashes.iter().enumerate() {
        let (raw_size, label) = unique_map
            .get(hash)
            .cloned()
            .unwrap_or((0, hash.clone()));
        let h_read = hash.clone();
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
            .map_err(|e| format!("读取本地 CAS 块失败: {e}"))??;

        let wire_len = payload.len() as u64;
        let reported_raw = if raw_size > 0 { raw_size } else { wire_len };
        let mut req_builder = client
            .put(format!("{base_url}/api/blobs/{hash}"))
            .header("Content-Type", "application/octet-stream");
        if is_zstd {
            req_builder = req_builder
                .header("X-Vault-Codec", "zstd")
                .header("X-Vault-Raw-Size", reported_raw.to_string());
        }
        let resp = apply_remote_auth(req_builder.body(payload), auth)
            .send()
            .await
            .map_err(|e| format!("上传文件块 {hash} 失败: {e}"))?;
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
            .map_err(|e| format!("读取上传响应失败: {e}"))?;
        let preview = preview_utf8(&bytes, 1024);
        if let Some(cf_err) =
            detect_cloudflare_access_block(status.as_u16(), &content_type, &final_url, &preview)
        {
            return Err(cf_err);
        }
        if !status.is_success() {
            return Err(format!(
                "NAS PUT /api/blobs/{hash} 失败 (HTTP {}): {}",
                status.as_u16(),
                preview
            ));
        }

        uploaded_blobs += 1;
        uploaded_bytes = uploaded_bytes.saturating_add(wire_len);
        state.transfers.record_task_upload_bytes(task_id, wire_len);
        let prog = 0.1 + 0.8 * ((idx + 1) as f64 / missing_hashes.len().max(1) as f64);
        state.transfers.update_task(
            task_id,
            Some("uploading"),
            Some(&format!(
                "正在上传 {}/{} · {}",
                idx + 1,
                missing_hashes.len(),
                label
            )),
            Some(prog),
            None,
            None,
            Some((idx + 1) as u64),
            None,
        );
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
    let resp = apply_remote_auth(
        client
            .put(format!("{base_url}/api/v2/tools/{}", input.slug))
            .json(input),
        auth,
    )
    .send()
    .await
    .map_err(|e| format!("提交工具套件清单到 NAS 失败: {e}"))?;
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
        .map_err(|e| format!("读取 NAS 清单提交响应失败: {e}"))?;
    let preview = preview_utf8(&bytes, 1024);
    if let Some(cf_err) =
        detect_cloudflare_access_block(status.as_u16(), &content_type, &final_url, &preview)
    {
        return Err(cf_err);
    }
    if !status.is_success() {
        return Err(format!(
            "NAS PUT /api/v2/tools/{} 失败 (HTTP {}): {}",
            input.slug,
            status.as_u16(),
            preview
        ));
    }

    Ok((uploaded_blobs, skipped_blobs, uploaded_bytes))
}

async fn download_remote_blob_into_cas(
    state: &Arc<AppState>,
    client: &reqwest::Client,
    base_url: &str,
    auth: &RemoteAuthHeaders,
    hash: &str,
    expected_raw_size: u64,
    task_id: &str,
) -> Result<u64, ApiError> {
    if base_url.trim().is_empty() {
        return Err(ApiError::bad_request(format!(
            "本地缺少文件块 {hash}，且未配置远端 NAS 地址。"
        )));
    }
    let staging_dir = {
        let st = Arc::clone(state);
        run_blocking_tool(move || Ok(st.cas_snapshot()?.staging_dir())).await?
    };
    let tmp_path = staging_dir.join(format!(".tmp-tool-dl-{}.part", Uuid::new_v4()));
    let tmp_guard = Arc::new(TempFileGuard(tmp_path.clone()));

    let mut resp = apply_remote_auth(client.get(format!("{base_url}/api/blobs/{hash}")), auth)
        .send()
        .await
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
        match resp.chunk().await {
            Ok(Some(first)) => {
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
            Ok(None) => {}
            Err(err) => {
                return Err(ApiError::internal(format!(
                    "下载文件块 {hash} 首包读取失败: {err}"
                )));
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
            match resp.chunk().await {
                Ok(Some(chunk)) => {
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
                Ok(None) => break,
                Err(err) => {
                    stream_err = Some(ApiError::internal(format!(
                        "下载文件块 {hash} 中断: {err}"
                    )));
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

    // Fail-closed BLAKE3 & raw-size verification inside put_verified_blob_file_with_codec.
    let st_put = Arc::clone(state);
    let hash_owned = hash.to_string();
    let verify_path = tmp_path.clone();
    run_blocking_tool(move || {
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

    let mut task_guard = TransferTaskGuard::start(
        Arc::clone(&state),
        "tool_upload",
        format!("打包入库：{name}"),
        "upload",
        None,
        None,
    );
    let task_id = task_guard.id().to_string();
    state
        .transfers
        .update_task(&task_id, Some("scanning"), Some("正在扫描本机目录..."), Some(-1.0), None, None, None, None);

    // Phase 1 & 2: Scan + stage into local CAS + commit SQLite revision.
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

    let (local_bundle, upsert_input) = run_blocking_tool(move || {
        let scanned = scan_source_dir_for_pack(
            &source_dir,
            &kind_c,
            &selected_items,
            include_blender_config,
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
        let detail = engine
            .upsert_tool_bundle_revision(input.clone())
            .map_err(map_tool_error)?;
        Ok((detail, input))
    })
    .await?;

    // Phase 3: Optional incremental push to remote NAS.
    let mut remote_synced = false;
    let mut remote_error: Option<String> = None;
    let mut uploaded_blobs = 0usize;
    let mut skipped_blobs = 0usize;
    let mut uploaded_bytes = 0u64;

    if push_to_nas && !base_url.trim().is_empty() {
        state.transfers.update_task(
            &task_id,
            Some("checking_remote"),
            Some("正在对比 NAS 已有文件块..."),
            Some(0.45),
            None,
            None,
            None,
            None,
        );
        match push_bundle_to_remote_nas(&state, &base_url, &auth, &upsert_input, &task_id).await {
            Ok((up_n, skip_n, up_bytes)) => {
                remote_synced = true;
                uploaded_blobs = up_n;
                skipped_blobs = skip_n;
                uploaded_bytes = up_bytes;
            }
            Err(err_msg) => {
                tracing::warn!("Tool bundle '{slug}' saved locally but NAS push failed: {err_msg}");
                remote_error = Some(err_msg);
            }
        }
    }

    let rev_no = local_bundle.bundle.current_revision_no;
    let file_count = local_bundle.bundle.file_count;
    let message = if remote_synced {
        format!(
            "已入库 {slug} r{rev_no}（{file_count} 个文件）并增量推送至 NAS（新上传 {uploaded_blobs} 块，跳过 {skipped_blobs} 块）。"
        )
    } else if let Some(ref re) = remote_error {
        format!(
            "已保存本地 {slug} r{rev_no}（{file_count} 个文件），但推送 NAS 失败：{re}"
        )
    } else if push_to_nas {
        format!(
            "已保存本地 {slug} r{rev_no}（{file_count} 个文件）；未配置 NAS 远端地址，跳过远端推送。"
        )
    } else {
        format!("已保存本地 {slug} r{rev_no}（{file_count} 个文件）。")
    };

    task_guard.finish("succeeded", message.clone());

    Ok(PackUploadToolResult {
        ok: true,
        local_bundle,
        remote_synced,
        remote_error,
        uploaded_blobs,
        skipped_blobs,
        uploaded_bytes,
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

    let mut task_guard = TransferTaskGuard::start(
        Arc::clone(&state),
        "tool_align",
        format!("对齐工具套件：{slug}"),
        "download",
        None,
        None,
    );
    let task_id = task_guard.id().to_string();

    let target_dir_c = target_dir.clone();
    let detail_c = detail.clone();
    let req_rev = req.revision_no;
    let plan = run_blocking_tool(move || compute_align_plan(&detail_c, req_rev, &target_dir_c)).await?;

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
        run_blocking_tool(move || {
            let _io = st_chk.acquire_storage_read()?;
            let cas = st_chk.cas_snapshot()?;
            let mut missing = Vec::new();
            for (h, sz) in needed_blobs {
                if cas.locate_existing_blob(&h)?.is_none() {
                    missing.push((h, sz));
                }
            }
            Ok(missing)
        })
        .await?
    };

    let mut downloaded_blobs = 0usize;
    let mut downloaded_bytes = 0u64;
    if !missing_blobs.is_empty() {
        let client = build_tool_http_client()?;
        for (idx, (hash, raw_size)) in missing_blobs.iter().enumerate() {
            let got = download_remote_blob_into_cas(
                &state,
                &client,
                &base_url,
                &auth,
                hash,
                *raw_size,
                &task_id,
            )
            .await?;
            downloaded_blobs += 1;
            downloaded_bytes = downloaded_bytes.saturating_add(got);
            let prog = 0.05 + 0.55 * ((idx + 1) as f64 / missing_blobs.len().max(1) as f64);
            state.transfers.update_task(
                &task_id,
                Some("downloading"),
                Some(&format!(
                    "已从 NAS 下载 {}/{} 个文件块...",
                    idx + 1,
                    missing_blobs.len()
                )),
                Some(prog),
                None,
                None,
                None,
                None,
            );
        }
    }

    // Apply writes atomically with backup-before-overwrite.
    let st_apply = Arc::clone(&state);
    let target_dir_apply = target_dir.clone();
    let tid_apply = task_id.clone();
    let (added_files, updated_files, removed_files, backup_dir_opt) =
        run_blocking_tool(move || {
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
                    Some(&format!("正在写入 {done_items}/{total_write_items} · {}", entry.rel_path)),
                    Some(prog),
                    None,
                    None,
                    Some(done_items),
                    None,
                );
            }

            for (entry, existing_path) in &plan.to_update {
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
                    Some(&format!("正在更新 {done_items}/{total_write_items} · {}", entry.rel_path)),
                    Some(prog),
                    None,
                    None,
                    Some(done_items),
                    None,
                );
            }

            if exact_mirror {
                for (rel, _path) in &plan.local_only {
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
        })
        .await?;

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
