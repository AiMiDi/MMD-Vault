use crate::service::{ApiError, AppState};
use crate::v2_downloads::build_content_disposition;
use crate::v2_streaming::body_from_disk_file;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

const DEFAULT_GITHUB_REPO: &str = "AiMiDi/MMD-Vault";
const GITHUB_CACHE_TTL: Duration = Duration::from_secs(15 * 60);
const GITHUB_REFRESH_COOLDOWN: Duration = Duration::from_secs(60);
const GITHUB_HTTP_TIMEOUT: Duration = Duration::from_secs(6);
const GITHUB_USER_AGENT: &str = "model-vault-server/0.1";

const SAFE_RELEASE_EXTENSIONS: &[&str] = &["exe", "msi", "zip", "7z", "sha256", "txt"];

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientReleasesQuery {
    #[serde(default)]
    pub refresh: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalReleaseFileDto {
    pub file_name: String,
    pub size_bytes: u64,
    pub updated_at: Option<String>,
    pub download_url: String,
    pub platform: String,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubReleaseAssetDto {
    pub name: String,
    pub size_bytes: u64,
    pub download_url: String,
    pub content_type: Option<String>,
    pub updated_at: Option<String>,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubReleaseDto {
    pub tag_name: String,
    pub name: String,
    pub published_at: Option<String>,
    pub html_url: String,
    pub body: String,
    pub assets: Vec<GithubReleaseAssetDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientReleasesResponse {
    pub server_version: String,
    pub repo: String,
    pub github_releases_page_url: String,
    pub recommended_download_url: Option<String>,
    pub recommended_source: String,
    pub local_releases_dir: String,
    pub local_files: Vec<LocalReleaseFileDto>,
    pub github_release: Option<GithubReleaseDto>,
    pub github_error: Option<String>,
    pub cached_at: Option<String>,
}

#[derive(Debug, Clone)]
struct CachedGithubRelease {
    repo: String,
    fetched_at: Instant,
    cached_at: String,
    release: Option<GithubReleaseDto>,
    error: Option<String>,
}

fn github_cache() -> &'static RwLock<Option<CachedGithubRelease>> {
    static CACHE: OnceLock<RwLock<Option<CachedGithubRelease>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(None))
}

pub fn release_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v2/client-releases", get(handle_list_client_releases))
        .route(
            "/api/v2/client-releases/local/:filename",
            get(handle_download_local_release),
        )
}

fn resolve_releases_dir(state: &AppState) -> Result<PathBuf, ApiError> {
    if let Ok(env_dir) = std::env::var("MODEL_VAULT_RELEASES_DIR") {
        let trimmed = env_dir.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed));
        }
    }
    let settings = state.get_settings()?;
    Ok(PathBuf::from(settings.vault_root).join("releases"))
}

fn resolve_github_repo() -> String {
    if let Ok(raw) = std::env::var("MODEL_VAULT_GITHUB_REPO") {
        let trimmed = raw.trim().trim_matches('/');
        if is_valid_github_repo(trimmed) {
            return trimmed.to_string();
        }
    }
    DEFAULT_GITHUB_REPO.to_string()
}

fn is_valid_github_repo(repo: &str) -> bool {
    let Some((owner, name)) = repo.split_once('/') else {
        return false;
    };
    if owner.is_empty() || name.is_empty() || name.contains('/') {
        return false;
    }
    let ok_char = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    owner.chars().all(ok_char) && name.chars().all(ok_char)
}

fn has_safe_release_extension(file_name: &str) -> bool {
    let Some(ext) = Path::new(file_name).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    SAFE_RELEASE_EXTENSIONS.contains(&lower.as_str())
}

fn is_allowed_release_file(file_name: &str) -> bool {
    file_name.eq_ignore_ascii_case("release-meta.json") || has_safe_release_extension(file_name)
}

fn validate_release_filename(raw: &str) -> Result<String, ApiError> {
    let name = raw.trim();
    if name.is_empty()
        || name.starts_with('.')
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
        || name.contains(':')
        || name.contains('\0')
    {
        return Err(ApiError::bad_request("非法的客户端安装包文件名"));
    }
    if !is_allowed_release_file(name) {
        return Err(ApiError::bad_request("不支持的客户端安装包文件类型"));
    }
    Ok(name.to_string())
}

fn classify_release_platform(file_name: &str) -> &'static str {
    let lower = file_name.to_ascii_lowercase();
    if lower == "release-meta.json" {
        return "metadata";
    }
    let ext = Path::new(&lower)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    if ext == "sha256" || lower.contains("sha256sums") {
        return "checksum";
    }
    if ext == "exe" || ext == "msi" || lower.contains("windows") || lower.contains("win64") || lower.contains("x64") {
        return "windows";
    }
    if ext == "dmg" || lower.contains("macos") || lower.contains("darwin") {
        return "macos";
    }
    if lower.contains("linux") || lower.contains("appimage") {
        return "linux";
    }
    "all"
}

fn classify_release_kind(file_name: &str) -> &'static str {
    let lower = file_name.to_ascii_lowercase();
    if lower == "release-meta.json" {
        return "metadata";
    }
    let ext = Path::new(&lower)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    match ext {
        "msi" => "msi",
        "exe" => {
            if lower.contains("setup") || lower.contains("nsis") || lower.contains("install") {
                "installer_nsis"
            } else {
                "executable"
            }
        }
        "zip" | "7z" => {
            if lower.contains("portable") {
                "portable_zip"
            } else {
                "archive"
            }
        }
        "sha256" => "checksum",
        "txt" => {
            if lower.contains("sha256") || lower.contains("checksum") {
                "checksum"
            } else {
                "notes"
            }
        }
        _ => "other",
    }
}

fn recommendation_priority(kind: &str) -> u8 {
    match kind {
        "installer_nsis" => 0,
        "msi" => 1,
        "portable_zip" => 2,
        "executable" => 3,
        "archive" => 4,
        _ => 99,
    }
}

fn urlencoded_segment(input: &str) -> String {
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

fn scan_local_releases(dir: &Path) -> Vec<LocalReleaseFileDto> {
    if !dir.is_dir() {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let Ok(file_name_os) = entry.file_name().into_string() else {
            continue;
        };
        if file_name_os.starts_with('.') || !is_allowed_release_file(&file_name_os) {
            continue;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_file() {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let updated_at = meta.modified().ok().map(|st| {
            let dt: DateTime<Utc> = st.into();
            dt.to_rfc3339()
        });
        let platform = classify_release_platform(&file_name_os).to_string();
        let kind = classify_release_kind(&file_name_os).to_string();
        let download_url = format!(
            "/api/v2/client-releases/local/{}",
            urlencoded_segment(&file_name_os)
        );
        files.push(LocalReleaseFileDto {
            file_name: file_name_os,
            size_bytes: meta.len(),
            updated_at,
            download_url,
            platform,
            kind,
        });
    }

    files.sort_by(|a, b| {
        recommendation_priority(&a.kind)
            .cmp(&recommendation_priority(&b.kind))
            .then_with(|| a.file_name.cmp(&b.file_name))
    });
    files
}

fn parse_github_release_json(val: &serde_json::Value) -> Option<GithubReleaseDto> {
    let tag_name = val.get("tag_name")?.as_str()?.trim().to_string();
    let html_url = val
        .get("html_url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let name = val
        .get("name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&tag_name)
        .to_string();
    let published_at = val
        .get("published_at")
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned);
    let body = val
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let mut assets = Vec::new();
    if let Some(arr) = val.get("assets").and_then(|v| v.as_array()) {
        for a in arr {
            let Some(asset_name) = a.get("name").and_then(|v| v.as_str()) else {
                continue;
            };
            let Some(dl_url) = a.get("browser_download_url").and_then(|v| v.as_str()) else {
                continue;
            };
            let size_bytes = a.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
            let content_type = a
                .get("content_type")
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned);
            let updated_at = a
                .get("updated_at")
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned);
            let kind = classify_release_kind(asset_name).to_string();
            assets.push(GithubReleaseAssetDto {
                name: asset_name.to_string(),
                size_bytes,
                download_url: dl_url.to_string(),
                content_type,
                updated_at,
                kind,
            });
        }
    }
    assets.sort_by(|a, b| {
        recommendation_priority(&a.kind)
            .cmp(&recommendation_priority(&b.kind))
            .then_with(|| a.name.cmp(&b.name))
    });

    Some(GithubReleaseDto {
        tag_name,
        name,
        published_at,
        html_url,
        body,
        assets,
    })
}

async fn fetch_github_release_live(repo: &str) -> (Option<GithubReleaseDto>, Option<String>) {
    let client = match reqwest::Client::builder()
        .connect_timeout(GITHUB_HTTP_TIMEOUT)
        .timeout(GITHUB_HTTP_TIMEOUT)
        .user_agent(GITHUB_USER_AGENT)
        .build()
    {
        Ok(c) => c,
        Err(e) => return (None, Some(format!("HTTP 客户端初始化失败: {e}"))),
    };

    let gh_token = std::env::var("MODEL_VAULT_GITHUB_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let endpoints = [
        format!("https://api.github.com/repos/{repo}/releases/tags/desktop-latest"),
        format!("https://api.github.com/repos/{repo}/releases/latest"),
    ];

    let mut last_error: Option<String> = None;
    for (idx, url) in endpoints.iter().enumerate() {
        let mut req = client
            .get(url)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28");
        if let Some(ref tok) = gh_token {
            req = req.header("Authorization", format!("Bearer {tok}"));
        }
        match req.send().await {
            Ok(resp) => {
                let status = resp.status();
                if status.as_u16() == 404 && idx == 0 {
                    last_error = Some("未找到 desktop-latest 标签发布，尝试回退到最新正式版".to_string());
                    continue;
                }
                if !status.is_success() {
                    return (
                        None,
                        Some(format!("GitHub API 返回 HTTP {}", status.as_u16())),
                    );
                }
                match resp.json::<serde_json::Value>().await {
                    Ok(val) => match parse_github_release_json(&val) {
                        Some(rel) => return (Some(rel), None),
                        None => return (None, Some("GitHub Releases 响应格式无效".to_string())),
                    },
                    Err(e) => return (None, Some(format!("解析 GitHub Releases 失败: {e}"))),
                }
            }
            Err(e) => {
                return (None, Some(format!("无法连接 GitHub Releases: {e}")));
            }
        }
    }

    (
        None,
        last_error.or_else(|| Some("未找到可用的 GitHub Desktop 发布".to_string())),
    )
}

async fn get_cached_github_release(
    repo: &str,
    refresh: bool,
) -> (Option<GithubReleaseDto>, Option<String>, Option<String>) {
    {
        let guard = github_cache().read().await;
        if let Some(entry) = guard.as_ref() {
            if entry.repo == repo {
                let age = entry.fetched_at.elapsed();
                let ttl = if refresh {
                    GITHUB_REFRESH_COOLDOWN
                } else {
                    GITHUB_CACHE_TTL
                };
                if age < ttl {
                    return (
                        entry.release.clone(),
                        entry.error.clone(),
                        Some(entry.cached_at.clone()),
                    );
                }
            }
        }
    }

    let (release, error) = fetch_github_release_live(repo).await;
    let cached_at = Utc::now().to_rfc3339();
    let entry = CachedGithubRelease {
        repo: repo.to_string(),
        fetched_at: Instant::now(),
        cached_at: cached_at.clone(),
        release: release.clone(),
        error: error.clone(),
    };
    let mut guard = github_cache().write().await;
    *guard = Some(entry);
    (release, error, Some(cached_at))
}

fn pick_recommended_download(
    local_files: &[LocalReleaseFileDto],
    github_release: Option<&GithubReleaseDto>,
) -> (Option<String>, String) {
    if let Some(best_local) = local_files
        .iter()
        .filter(|f| recommendation_priority(&f.kind) < 99)
        .min_by_key(|f| recommendation_priority(&f.kind))
    {
        return (Some(best_local.download_url.clone()), "local".to_string());
    }
    if let Some(rel) = github_release {
        if let Some(best_gh) = rel
            .assets
            .iter()
            .filter(|a| recommendation_priority(&a.kind) < 99)
            .min_by_key(|a| recommendation_priority(&a.kind))
        {
            return (Some(best_gh.download_url.clone()), "github".to_string());
        }
    }
    (None, "none".to_string())
}

async fn handle_list_client_releases(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ClientReleasesQuery>,
) -> Result<Json<ClientReleasesResponse>, ApiError> {
    let releases_dir = tokio::task::spawn_blocking(move || resolve_releases_dir(&state))
        .await
        .map_err(|e| ApiError::internal(format!("Release task join error: {e}")))??;

    let local_dir_display = releases_dir.to_string_lossy().to_string();
    let scan_dir = releases_dir.clone();
    let local_files = tokio::task::spawn_blocking(move || scan_local_releases(&scan_dir))
        .await
        .map_err(|e| ApiError::internal(format!("Release scan join error: {e}")))?;

    let repo = resolve_github_repo();
    let github_releases_page_url = format!("https://github.com/{repo}/releases");
    let (github_release, github_error, cached_at) =
        get_cached_github_release(&repo, query.refresh).await;

    let (recommended_download_url, recommended_source) =
        pick_recommended_download(&local_files, github_release.as_ref());

    Ok(Json(ClientReleasesResponse {
        server_version: env!("CARGO_PKG_VERSION").to_string(),
        repo,
        github_releases_page_url,
        recommended_download_url,
        recommended_source,
        local_releases_dir: local_dir_display,
        local_files,
        github_release,
        github_error,
        cached_at,
    }))
}

async fn handle_download_local_release(
    State(state): State<Arc<AppState>>,
    AxumPath(filename): AxumPath<String>,
) -> Result<Response, ApiError> {
    let safe_name = validate_release_filename(&filename)?;
    let releases_dir = tokio::task::spawn_blocking(move || resolve_releases_dir(&state))
        .await
        .map_err(|e| ApiError::internal(format!("Release task join error: {e}")))??;

    let name_for_fs = safe_name.clone();
    let (canon_file, file_len) = tokio::task::spawn_blocking(move || {
        if !releases_dir.is_dir() {
            return Err(ApiError::not_found("本地客户端发布目录不存在"));
        }
        let canon_dir = std::fs::canonicalize(&releases_dir)
            .map_err(|_| ApiError::not_found("无法访问本地客户端发布目录"))?;
        let candidate = releases_dir.join(&name_for_fs);
        let sym_meta = std::fs::symlink_metadata(&candidate)
            .map_err(|_| ApiError::not_found("未找到指定的客户端安装包"))?;
        if sym_meta.file_type().is_symlink() || !sym_meta.is_file() {
            return Err(ApiError::bad_request("非法的客户端安装包路径"));
        }
        let canon_file = std::fs::canonicalize(&candidate)
            .map_err(|_| ApiError::not_found("未找到指定的客户端安装包"))?;
        let canon_name_ok = canon_file
            .file_name()
            .and_then(|n| n.to_str())
            .map(is_allowed_release_file)
            .unwrap_or(false);
        if !canon_file.starts_with(&canon_dir)
            || canon_file.parent() != Some(canon_dir.as_path())
            || !canon_file.is_file()
            || !canon_name_ok
        {
            return Err(ApiError::bad_request("非法的客户端安装包路径"));
        }
        let meta = std::fs::metadata(&canon_file)
            .map_err(|_| ApiError::not_found("无法读取客户端安装包元数据"))?;
        Ok((canon_file, meta.len()))
    })
    .await
    .map_err(|e| ApiError::internal(format!("Release download join error: {e}")))??;

    let body = body_from_disk_file(canon_file)
        .map_err(|e| ApiError::internal(format!("打开客户端安装包失败: {e}")))?;

    let content_type = if safe_name.eq_ignore_ascii_case("release-meta.json") {
        HeaderValue::from_static("application/json; charset=utf-8")
    } else {
        HeaderValue::from_static("application/octet-stream")
    };
    let disposition = build_content_disposition(&safe_name);
    Ok((
        [
            (header::CONTENT_TYPE, content_type),
            (
                header::CONTENT_LENGTH,
                HeaderValue::from_str(&file_len.to_string())
                    .unwrap_or_else(|_| HeaderValue::from_static("0")),
            ),
            (
                header::CONTENT_DISPOSITION,
                HeaderValue::from_str(&disposition)
                    .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
            ),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=60"),
            ),
        ],
        body,
    )
        .into_response())
}

#[cfg(test)]
mod unit_tests {
    use super::*;

    #[test]
    fn validates_filenames_and_blocks_traversal() {
        assert!(validate_release_filename("MMD-Vault-Manager_0.1.0_x64-setup.exe").is_ok());
        assert!(validate_release_filename("SHA256SUMS.txt").is_ok());
        assert!(validate_release_filename("portable.zip").is_ok());
        assert!(validate_release_filename("release-meta.json").is_ok());
        assert_eq!(classify_release_kind("release-meta.json"), "metadata");
        assert_eq!(classify_release_platform("release-meta.json"), "metadata");

        for bad in [
            "",
            ".hidden.exe",
            "../secret.exe",
            "a/../b.exe",
            "sub/file.exe",
            "sub\\file.exe",
            "C:evil.exe",
            "evil.exe\0.txt",
            "malware.bat",
            "script.sh",
            "other.json",
            "config.json",
            "..",
            ".",
        ] {
            assert!(
                validate_release_filename(bad).is_err(),
                "expected rejection for '{bad}'"
            );
        }
    }

    #[test]
    fn parses_github_release_payload() {
        let val = serde_json::json!({
            "tag_name": "desktop-latest",
            "name": "MMD Vault Desktop Latest",
            "published_at": "2026-12-29T00:00:00Z",
            "html_url": "https://github.com/AiMiDi/MMD-Vault/releases/tag/desktop-latest",
            "body": "Release notes",
            "assets": [
                {
                    "name": "SHA256SUMS.txt",
                    "size": 120,
                    "browser_download_url": "https://example.com/SHA256SUMS.txt",
                    "content_type": "text/plain",
                    "updated_at": "2026-12-29T00:00:00Z"
                },
                {
                    "name": "MMD-Vault-Manager_0.1.0_x64-setup.exe",
                    "size": 12345678,
                    "browser_download_url": "https://example.com/setup.exe",
                    "content_type": "application/octet-stream",
                    "updated_at": "2026-12-29T00:00:00Z"
                }
            ]
        });
        let rel = parse_github_release_json(&val).expect("parse ok");
        assert_eq!(rel.tag_name, "desktop-latest");
        assert_eq!(rel.assets.len(), 2);
        assert_eq!(rel.assets[0].kind, "installer_nsis");
        assert_eq!(rel.assets[1].kind, "checksum");
    }
}
