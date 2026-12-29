use crate::service::{ApiError, AppState};
use crate::sync_client::{
    apply_remote_auth, detect_cloudflare_access_block, is_cf_access_url, preview_utf8,
    RemoteAuthHeaders,
};
use crate::v2_releases::ClientReleasesResponse;
use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use uuid::Uuid;

const DEFAULT_GITHUB_REPO: &str = "AiMiDi/MMD-Vault";
const GITHUB_USER_AGENT: &str = "model-vault-desktop/0.1";
const MAX_REDIRECT_HOPS: usize = 5;
const MAX_ZIP_ENTRIES: usize = 500;
const MAX_ZIP_UNPACKED_BYTES: u64 = 512 * 1024 * 1024;
const ALLOWED_GITHUB_DOWNLOAD_HOSTS: &[&str] = &[
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "github-releases.githubusercontent.com",
];

// -----------------------------------------------------------------------------
// Build Fingerprint Helpers (injected by src-tauri/build.rs)
// -----------------------------------------------------------------------------

pub fn current_build_commit_full() -> &'static str {
    match option_env!("MODEL_VAULT_GIT_SHA") {
        Some(s) if !s.trim().is_empty() => s.trim(),
        _ => "unknown",
    }
}

pub fn current_build_commit_short() -> String {
    short_sha(current_build_commit_full())
}

pub fn current_build_time() -> &'static str {
    match option_env!("MODEL_VAULT_BUILD_TIME") {
        Some(s) if !s.trim().is_empty() => s.trim(),
        _ => "unknown",
    }
}

pub fn short_sha(full: &str) -> String {
    let trimmed = full.trim();
    if trimmed.len() >= 7 && trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
        trimmed[..7].to_ascii_lowercase()
    } else {
        "unknown".to_string()
    }
}

fn is_valid_sha256_hex(s: &str) -> bool {
    let t = s.trim();
    t.len() == 64 && t.chars().all(|c| c.is_ascii_hexdigit())
}

// -----------------------------------------------------------------------------
// Pure-Rust FIPS 180-4 Streaming SHA-256 (zero extra Cargo deps)
// -----------------------------------------------------------------------------

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

#[derive(Debug, Clone)]
pub struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    pub fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
                0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    pub fn finalize(mut self) -> [u8; 32] {
        let bit_len = self.total_len.wrapping_mul(8);
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            for b in &mut self.buf[self.buf_len..] {
                *b = 0;
            }
            let block = self.buf;
            self.compress(&block);
            self.buf = [0u8; 64];
            self.buf_len = 0;
        } else {
            for b in &mut self.buf[self.buf_len..56] {
                *b = 0;
            }
        }
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let final_block = self.buf;
        self.compress(&final_block);

        let mut out = [0u8; 32];
        for (i, word) in self.state.iter().enumerate() {
            out[i * 4..(i + 1) * 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }

    pub fn finalize_hex(self) -> String {
        let digest = self.finalize();
        let mut s = String::with_capacity(64);
        for b in digest {
            s.push_str(&format!("{b:02x}"));
        }
        s
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }
}

// -----------------------------------------------------------------------------
// DTOs (strict camelCase contract with frontend #278)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopUpdateAssetInfo {
    pub name: String,
    pub kind: String,
    pub size_bytes: u64,
    pub download_url: String,
    pub sha256: Option<String>,
    pub source: String, // "nas" | "github"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopUpdateCheckResult {
    pub current_version: String,
    pub current_commit: String,
    pub current_commit_full: String,
    pub current_build_time: String,
    pub install_mode: String, // "installed_nsis" | "portable" | "installed_system" | "dev"
    pub exe_path: String,
    pub can_self_update: bool,
    pub cannot_update_reason: Option<String>,
    pub update_available: bool,
    pub latest_version: Option<String>,
    pub latest_tag: Option<String>,
    pub latest_commit: Option<String>,
    pub latest_commit_full: Option<String>,
    pub published_at: Option<String>,
    pub release_notes: Option<String>,
    pub release_page_url: String,
    pub selected_asset: Option<DesktopUpdateAssetInfo>,
    pub checksum_verified_source: Option<String>,
    pub source_used: String, // "nas" | "github" | "none"
    pub checked_at: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopUpdateProgress {
    pub stage: String, // "idle"|"checking"|"downloading"|"verifying"|"extracting"|"installing"|"restarting"|"error"
    pub message: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: Option<f64>,
    pub target_asset_name: Option<String>,
    pub target_commit: Option<String>,
    pub error: Option<String>,
    pub updated_at: String,
}

impl Default for DesktopUpdateProgress {
    fn default() -> Self {
        Self {
            stage: "idle".to_string(),
            message: "就绪".to_string(),
            downloaded_bytes: 0,
            total_bytes: None,
            percent: None,
            target_asset_name: None,
            target_commit: None,
            error: None,
            updated_at: Utc::now().to_rfc3339(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopUpdateStartRequest {
    pub prefer_source: Option<String>, // "auto" | "nas" | "github"
    pub allow_same_version_reinstall: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReleaseMetaAssetJson {
    #[serde(default)]
    name: String,
    #[serde(default)]
    size_bytes: u64,
    #[serde(default)]
    sha256: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReleaseMetaJson {
    #[serde(default)]
    version: String,
    #[serde(default)]
    commit_sha: String,
    #[serde(default)]
    short_sha: String,
    #[serde(default)]
    built_at: String,
    #[serde(default)]
    tag_name: String,
    #[serde(default)]
    assets: Vec<ReleaseMetaAssetJson>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdatePlan {
    pub mode: String, // "portable" | "nsis"
    pub pid: u32,
    pub exe_path: String,
    pub exe_dir: String,
    pub installer_path: Option<String>,
    pub extracted_dir: Option<String>,
    pub staging_dir: String,
    #[serde(default)]
    pub allow_same_version_reinstall: bool,
    #[serde(default)]
    pub log_path: String,
}

// -----------------------------------------------------------------------------
// Single-Flight Progress State
// -----------------------------------------------------------------------------

static UPDATE_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

fn progress_store() -> &'static Mutex<DesktopUpdateProgress> {
    static STORE: OnceLock<Mutex<DesktopUpdateProgress>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(DesktopUpdateProgress::default()))
}

pub fn get_desktop_update_status() -> DesktopUpdateProgress {
    progress_store()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default()
}

fn set_progress(mut next: DesktopUpdateProgress) -> DesktopUpdateProgress {
    next.updated_at = Utc::now().to_rfc3339();
    if let Ok(mut guard) = progress_store().lock() {
        *guard = next.clone();
    }
    next
}

fn update_progress_fields<F: FnOnce(&mut DesktopUpdateProgress)>(f: F) -> DesktopUpdateProgress {
    if let Ok(mut guard) = progress_store().lock() {
        f(&mut guard);
        guard.updated_at = Utc::now().to_rfc3339();
        guard.clone()
    } else {
        DesktopUpdateProgress::default()
    }
}

struct InFlightGuard;
impl Drop for InFlightGuard {
    fn drop(&mut self) {
        UPDATE_IN_FLIGHT.store(false, Ordering::SeqCst);
    }
}

// -----------------------------------------------------------------------------
// Install Mode Detection
// -----------------------------------------------------------------------------

fn is_dir_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".mv-write-probe-{}", Uuid::new_v4()));
    match fs::File::create(&probe) {
        Ok(mut f) => {
            let _ = f.write_all(b"ok");
            drop(f);
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn is_under_program_files(exe_path: &Path) -> bool {
    let lower = exe_path.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
    for var in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
        if let Ok(val) = std::env::var(var) {
            let norm = val
                .trim()
                .replace('/', "\\")
                .trim_end_matches('\\')
                .to_ascii_lowercase();
            if !norm.is_empty()
                && (lower == norm || lower.starts_with(&format!("{norm}\\")))
            {
                return true;
            }
        }
    }
    false
}

pub fn detect_install_mode(exe_path: &Path) -> (&'static str, bool, Option<String>) {
    if cfg!(debug_assertions) {
        return (
            "dev",
            false,
            Some("当前为开发调试构建，禁止原地覆盖 target/debug".to_string()),
        );
    }
    let Some(exe_dir) = exe_path.parent() else {
        return (
            "dev",
            false,
            Some("无法确定当前可执行文件所在目录".to_string()),
        );
    };
    if exe_dir.join("uninstall.exe").is_file() {
        return ("installed_nsis", true, None);
    }
    if cfg!(windows) && (is_under_program_files(exe_path) || !is_dir_writable(exe_dir)) {
        return ("installed_system", true, None);
    }
    if is_dir_writable(exe_dir) {
        return ("portable", true, None);
    }
    ("installed_system", true, None)
}

// -----------------------------------------------------------------------------
// Parsing & Version Comparison Helpers
// -----------------------------------------------------------------------------

pub fn parse_sha256sums_text(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(hash_raw) = parts.next() else {
            continue;
        };
        let Some(name_raw) = parts.next() else {
            continue;
        };
        let hash = hash_raw.trim().to_ascii_lowercase();
        if !is_valid_sha256_hex(&hash) {
            continue;
        }
        let name = name_raw
            .trim()
            .trim_start_matches('*')
            .trim_start_matches("./")
            .to_ascii_lowercase();
        if !name.is_empty() {
            map.insert(name, hash);
        }
    }
    map
}

pub fn extract_commit_sha_from_release_body(body: &str) -> Option<String> {
    for line in body.lines() {
        let lower = line.to_ascii_lowercase();
        let Some(pos) = lower.find("commit") else {
            continue;
        };
        let tail = &line[pos + 6..];
        let mut best: Option<String> = None;
        for token in tail.split(|c: char| !c.is_ascii_hexdigit()) {
            if (7..=40).contains(&token.len()) && token.chars().all(|c| c.is_ascii_hexdigit()) {
                match best.as_ref() {
                    Some(prev) if prev.len() >= token.len() => {}
                    _ => best = Some(token.to_ascii_lowercase()),
                }
            }
        }
        if best.is_some() {
            return best;
        }
    }
    None
}

fn parse_semver(v: &str) -> Option<(u64, u64, u64)> {
    let clean = v.trim().trim_start_matches(['v', 'V']);
    let core = clean.split(['-', '+']).next()?;
    let mut it = core.split('.');
    let major = it.next()?.parse::<u64>().ok()?;
    let minor = it.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = it.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

pub fn is_commit_update_available(
    current_version: &str,
    current_commit_full: &str,
    latest_version: Option<&str>,
    latest_commit_full: Option<&str>,
    has_asset: bool,
) -> bool {
    if !has_asset {
        return false;
    }
    let cur_c = current_commit_full.trim().to_ascii_lowercase();
    let cur_c_valid = cur_c.len() >= 7 && cur_c.chars().all(|c| c.is_ascii_hexdigit());
    if let Some(lat_c_raw) = latest_commit_full {
        let lat_c = lat_c_raw.trim().to_ascii_lowercase();
        let lat_c_valid = lat_c.len() >= 7 && lat_c.chars().all(|c| c.is_ascii_hexdigit());
        if cur_c_valid && lat_c_valid {
            let cmp_len = cur_c.len().min(lat_c.len()).min(40);
            return cur_c[..cmp_len] != lat_c[..cmp_len];
        }
    }
    if let (Some(cv), Some(lv)) = (parse_semver(current_version), latest_version.and_then(parse_semver)) {
        if lv != cv {
            return lv > cv;
        }
    }
    !cur_c_valid
}

// -----------------------------------------------------------------------------
// URL Allowlist & Redirect Policy (Fail-Closed SSRF Protection)
// -----------------------------------------------------------------------------

fn parse_url_parts(raw: &str) -> Option<(String, String, u16, String)> {
    let trimmed = raw.trim();
    let (scheme, rest) = trimmed.split_once("://")?;
    let scheme_l = scheme.to_ascii_lowercase();
    if scheme_l != "http" && scheme_l != "https" {
        return None;
    }
    let (authority, path_and_q) = match rest.find(['/', '?', '#']) {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if authority.contains('@') {
        return None;
    }
    let default_port = if scheme_l == "https" { 443 } else { 80 };
    let (host, port) = if let Some(after_bracket) = authority.strip_prefix('[') {
        let (ipv6, tail) = after_bracket.split_once(']')?;
        let p = tail
            .strip_prefix(':')
            .and_then(|ps| ps.parse::<u16>().ok())
            .unwrap_or(default_port);
        (ipv6.to_ascii_lowercase(), p)
    } else if let Some((h, ps)) = authority.rsplit_once(':') {
        let p = ps.parse::<u16>().ok()?;
        (h.to_ascii_lowercase(), p)
    } else {
        (authority.to_ascii_lowercase(), default_port)
    };
    if host.is_empty() || host.chars().any(char::is_whitespace) {
        return None;
    }
    let path = path_and_q.split(['?', '#']).next().unwrap_or("/").to_string();
    Some((scheme_l, host, port, path))
}

pub fn validate_github_download_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let (scheme, host, _port, _path) =
        parse_url_parts(trimmed).ok_or_else(|| format!("无效的 GitHub 下载地址: '{trimmed}'"))?;
    if scheme != "https" {
        return Err(format!("GitHub 下载必须使用 HTTPS: '{trimmed}'"));
    }
    if !ALLOWED_GITHUB_DOWNLOAD_HOSTS.contains(&host.as_str()) {
        return Err(format!("拒绝访问未授权的下载域名: '{host}'"));
    }
    Ok(trimmed.to_string())
}

pub fn validate_nas_download_url(raw: &str, allowed_base_url: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let (base_scheme, base_host, base_port, base_path) = parse_url_parts(allowed_base_url)
        .ok_or_else(|| format!("无效的 NAS 基地址: '{allowed_base_url}'"))?;
    let (scheme, host, port, path) =
        parse_url_parts(trimmed).ok_or_else(|| format!("无效的 NAS 下载地址: '{trimmed}'"))?;
    if (scheme, host, port) != (base_scheme, base_host, base_port) {
        return Err(format!("拒绝 NAS 跨源下载重定向: '{trimmed}'"));
    }
    let clean_base_path = base_path.trim_end_matches('/');
    let expected_prefix = if clean_base_path.is_empty() {
        "/api/v2/client-releases/local/".to_string()
    } else {
        format!("{clean_base_path}/api/v2/client-releases/local/")
    };
    let lower_path = path.to_ascii_lowercase();
    if !path.starts_with(&expected_prefix)
        || path.contains("..")
        || path.contains('\\')
        || lower_path.contains("%2e")
        || lower_path.contains("%2f")
        || lower_path.contains("%5c")
    {
        return Err(format!("非法的 NAS 安装包下载路径: '{path}'"));
    }
    Ok(trimmed.to_string())
}

fn build_allowlisted_client(source: &str, nas_base_url: Option<&str>) -> Result<reqwest::Client, String> {
    let is_github = source == "github";
    let nas_base = nas_base_url.map(|s| s.to_string());
    let policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= MAX_REDIRECT_HOPS {
            return attempt.error("超过最大重定向次数限制");
        }
        let next_url = attempt.url().as_str();
        let check = if is_github {
            validate_github_download_url(next_url)
        } else if let Some(ref base) = nas_base {
            validate_nas_download_url(next_url, base)
        } else {
            Err("未配置允许的 NAS 下载来源".to_string())
        };
        match check {
            Ok(_) => attempt.follow(),
            Err(msg) => attempt.error(msg),
        }
    });

    reqwest::Client::builder()
        .redirect(policy)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(600))
        .user_agent(GITHUB_USER_AGENT)
        .build()
        .map_err(|e| format!("初始化更新 HTTP 客户端失败: {e}"))
}

fn resolve_github_repo() -> String {
    if let Ok(raw) = std::env::var("MODEL_VAULT_GITHUB_REPO") {
        let trimmed = raw.trim().trim_matches('/');
        if let Some((owner, name)) = trimmed.split_once('/') {
            let ok_char = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
            if !owner.is_empty()
                && !name.is_empty()
                && !name.contains('/')
                && owner.chars().all(ok_char)
                && name.chars().all(ok_char)
            {
                return trimmed.to_string();
            }
        }
    }
    DEFAULT_GITHUB_REPO.to_string()
}

fn resolve_nas_base_and_auth(state: &AppState) -> (Option<String>, RemoteAuthHeaders) {
    let settings_url = state
        .get_settings()
        .ok()
        .map(|s| s.remote_vault_url.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty());
    let (mirror_url, _, _, _) = crate::v2_mirror::load_mirror_remote_auth(state);
    let base = settings_url.or_else(|| {
        let m = mirror_url.trim().trim_end_matches('/');
        if m.is_empty() {
            None
        } else {
            Some(m.to_string())
        }
    });
    let mut auth =
        RemoteAuthHeaders::from_state_with_overrides(state, None, None, None).unwrap_or_default();
    if let Some(ref base_url) = base {
        auth = auth.with_session_for_url(state, base_url);
    }
    (base, auth)
}

fn asset_priority_for_mode(install_mode: &str, kind: &str) -> u8 {
    match install_mode {
        "portable" => match kind {
            "portable_zip" => 0,
            "installer_nsis" => 1,
            _ => 99,
        },
        _ => match kind {
            "installer_nsis" => 0,
            _ => 99,
        },
    }
}

fn make_safe_asset_file_name(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    if name.is_empty()
        || name.starts_with('.')
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
        || name.contains(':')
        || name.contains('\0')
    {
        return Err(format!("非法的更新包文件名: '{raw}'"));
    }
    Ok(name.to_string())
}

fn is_safe_release_tag(tag: &str) -> bool {
    !tag.is_empty()
        && !tag.starts_with('.')
        && !tag.contains("..")
        && tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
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

fn classify_github_asset_kind(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".msi") {
        Some("msi")
    } else if lower.ends_with(".exe") {
        if lower.contains("setup") || lower.contains("nsis") || lower.contains("install") {
            Some("installer_nsis")
        } else {
            Some("executable")
        }
    } else if lower.ends_with(".zip") && lower.contains("portable") {
        Some("portable_zip")
    } else {
        None
    }
}

const MAX_RELEASE_META_BYTES: usize = 1024 * 1024;

fn build_candidate_from_release_meta(
    repo: &str,
    meta: ReleaseMetaJson,
    install_mode: &str,
) -> Result<GithubUpdateCandidate, String> {
    let tag = if meta.tag_name.trim().is_empty() {
        "desktop-latest"
    } else {
        meta.tag_name.trim()
    };
    if !is_safe_release_tag(tag) {
        return Err(format!("release-meta.json 包含非法的标签名: '{tag}'"));
    }

    let mut best: Option<(u8, DesktopUpdateAssetInfo)> = None;
    for a in &meta.assets {
        let Ok(safe_name) = make_safe_asset_file_name(&a.name) else {
            continue;
        };
        let sha_clean = a.sha256.trim().to_ascii_lowercase();
        if !is_valid_sha256_hex(&sha_clean) {
            continue;
        }
        let Some(kind) = classify_github_asset_kind(&safe_name) else {
            continue;
        };
        let prio = asset_priority_for_mode(install_mode, kind);
        if prio >= 99 {
            continue;
        }
        let download_url = format!(
            "https://github.com/{repo}/releases/download/{tag}/{}",
            urlencoded_segment(&safe_name)
        );
        let validated_url = validate_github_download_url(&download_url)?;
        let info = DesktopUpdateAssetInfo {
            name: safe_name,
            kind: kind.to_string(),
            size_bytes: a.size_bytes,
            download_url: validated_url,
            sha256: Some(sha_clean),
            source: "github".to_string(),
        };
        match &best {
            Some((prev_p, _)) if *prev_p <= prio => {}
            _ => best = Some((prio, info)),
        }
    }

    let (_, selected_asset) = best.ok_or_else(|| {
        "release-meta.json 中未找到通过文件名与 SHA-256 校验的匹配安装包".to_string()
    })?;

    let published_at = {
        let b = meta.built_at.trim();
        if b.is_empty() {
            None
        } else {
            Some(b.to_string())
        }
    };
    let html_url = format!("https://github.com/{repo}/releases/tag/{tag}");
    let tag_name = Some(tag.to_string());

    Ok(GithubUpdateCandidate {
        selected_asset: Some(selected_asset),
        meta: Some(meta),
        checksum_source: Some("release-meta.json".to_string()),
        tag_name,
        body_commit: None,
        published_at,
        release_notes: None,
        html_url,
    })
}

// -----------------------------------------------------------------------------
// Metadata Fetchers (NAS & GitHub)
// -----------------------------------------------------------------------------

async fn fetch_nas_update_candidate(
    nas_base: &str,
    auth: &RemoteAuthHeaders,
    install_mode: &str,
) -> Result<(Option<DesktopUpdateAssetInfo>, Option<ReleaseMetaJson>, Option<String>, Option<String>, Option<String>), String> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .user_agent(GITHUB_USER_AGENT)
        .build()
        .map_err(|e| format!("初始化 HTTP 客户端失败: {e}"))?;

    let list_url = format!("{nas_base}/api/v2/client-releases?refresh=true");
    let resp = apply_remote_auth(client.get(&list_url), auth)
        .send()
        .await
        .map_err(|e| format!("无法连接 NAS 更新接口 ({nas_base}): {e}"))?;

    let code = resp.status().as_u16();
    let ct = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let final_url = resp.url().to_string();
    if resp.status().is_redirection() {
        let loc = resp
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if is_cf_access_url(loc) {
            return Err("检测到 NAS 更新接口被 Cloudflare Access 重定向拦截，请配置 CF-Access-Client-Id / CF-Access-Client-Secret 或 Bypass /api/*。".to_string());
        }
        return Err(format!("NAS 更新接口返回意外重定向 (HTTP {code})"));
    }
    if !resp.status().is_success() || ct.to_ascii_lowercase().contains("text/html") || is_cf_access_url(&final_url) {
        let raw = resp.bytes().await.unwrap_or_default();
        let preview = preview_utf8(&raw, 4096);
        if let Some(cf) = detect_cloudflare_access_block(code, &ct, &final_url, &preview) {
            return Err(cf);
        }
        return Err(format!("NAS 更新接口返回 HTTP {code}"));
    }

    let payload: ClientReleasesResponse = resp
        .json()
        .await
        .map_err(|e| format!("解析 NAS 更新响应失败: {e}"))?;

    // Check if NAS has local cached release files
    let mut meta_opt: Option<ReleaseMetaJson> = None;
    let mut sha_map: HashMap<String, String> = HashMap::new();
    let mut checksum_src: Option<String> = None;

    if let Some(meta_file) = payload
        .local_files
        .iter()
        .find(|f| f.file_name.eq_ignore_ascii_case("release-meta.json"))
    {
        let meta_url = format!("{nas_base}{}", meta_file.download_url);
        if validate_nas_download_url(&meta_url, nas_base).is_ok() {
            if let Ok(mr) = apply_remote_auth(client.get(&meta_url), auth).send().await {
                if mr.status().is_success() {
                    if let Ok(parsed) = mr.json::<ReleaseMetaJson>().await {
                        for a in &parsed.assets {
                            if is_valid_sha256_hex(&a.sha256) {
                                sha_map.insert(a.name.to_ascii_lowercase(), a.sha256.to_ascii_lowercase());
                            }
                        }
                        if !sha_map.is_empty() {
                            checksum_src = Some("release-meta.json".to_string());
                        }
                        meta_opt = Some(parsed);
                    }
                }
            }
        }
    }

    if sha_map.is_empty() {
        if let Some(sums_file) = payload
            .local_files
            .iter()
            .find(|f| f.file_name.eq_ignore_ascii_case("SHA256SUMS.txt"))
        {
            let sums_url = format!("{nas_base}{}", sums_file.download_url);
            if validate_nas_download_url(&sums_url, nas_base).is_ok() {
                if let Ok(sr) = apply_remote_auth(client.get(&sums_url), auth).send().await {
                    if sr.status().is_success() {
                        if let Ok(txt) = sr.text().await {
                            let parsed = parse_sha256sums_text(&txt);
                            if !parsed.is_empty() {
                                sha_map = parsed;
                                checksum_src = Some("SHA256SUMS.txt".to_string());
                            }
                        }
                    }
                }
            }
        }
    }

    let best_local = payload
        .local_files
        .iter()
        .filter(|f| asset_priority_for_mode(install_mode, &f.kind) < 99)
        .min_by_key(|f| asset_priority_for_mode(install_mode, &f.kind));

    let selected = best_local.map(|f| {
        let abs_url = format!("{nas_base}{}", f.download_url);
        let sha256 = sha_map.get(&f.file_name.to_ascii_lowercase()).cloned();
        DesktopUpdateAssetInfo {
            name: f.file_name.clone(),
            kind: f.kind.clone(),
            size_bytes: f.size_bytes,
            download_url: abs_url,
            sha256,
            source: "nas".to_string(),
        }
    });

    let notes = payload.github_release.as_ref().map(|g| g.body.clone());
    let pub_at = payload
        .github_release
        .as_ref()
        .and_then(|g| g.published_at.clone());
    Ok((selected, meta_opt, checksum_src, notes, pub_at))
}

struct GithubUpdateCandidate {
    selected_asset: Option<DesktopUpdateAssetInfo>,
    meta: Option<ReleaseMetaJson>,
    checksum_source: Option<String>,
    tag_name: Option<String>,
    body_commit: Option<String>,
    published_at: Option<String>,
    release_notes: Option<String>,
    html_url: String,
}

async fn read_response_bytes_capped(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    if let Some(len) = resp.content_length() {
        if len > max_bytes as u64 {
            return Err("release-meta.json 体积超过安全上限".to_string());
        }
    }
    let cap = resp
        .content_length()
        .map(|n| (n as usize).min(max_bytes))
        .unwrap_or(0);
    let mut buf = Vec::with_capacity(cap);
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("读取 release-meta.json 失败: {e}"))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err("release-meta.json 体积超过安全上限".to_string());
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

async fn fetch_github_update_candidate(
    repo: &str,
    install_mode: &str,
) -> Result<GithubUpdateCandidate, String> {
    let dl_client = build_allowlisted_client("github", None)?;

    // 1. Try direct CDN release-meta.json first (zero api.github.com rate limit!)
    let cdn_meta_url =
        format!("https://github.com/{repo}/releases/download/desktop-latest/release-meta.json");
    let cdn_err = match validate_github_download_url(&cdn_meta_url) {
        Ok(valid_url) => match dl_client
            .get(&valid_url)
            .timeout(Duration::from_secs(20))
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {
                match read_response_bytes_capped(resp, MAX_RELEASE_META_BYTES).await {
                    Ok(bytes) => match serde_json::from_slice::<ReleaseMetaJson>(&bytes) {
                        Ok(meta) => {
                            match build_candidate_from_release_meta(repo, meta, install_mode) {
                                Ok(cand) => return Ok(cand),
                                Err(e) => Some(e),
                            }
                        }
                        Err(e) => Some(format!("解析 release-meta.json 失败: {e}")),
                    },
                    Err(e) => Some(e),
                }
            }
            Ok(resp) => Some(format!(
                "直连 release-meta.json 返回 HTTP {}",
                resp.status().as_u16()
            )),
            Err(e) => Some(format!("直连 release-meta.json 失败: {e}")),
        },
        Err(e) => Some(e),
    };

    // 2. Fallback to api.github.com only when direct CDN release-meta.json fails
    let api_client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .user_agent(GITHUB_USER_AGENT)
        .build()
        .map_err(|e| format!("初始化 GitHub API 客户端失败: {e}"))?;

    let gh_token = std::env::var("MODEL_VAULT_GITHUB_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let endpoints = [
        format!("https://api.github.com/repos/{repo}/releases/tags/desktop-latest"),
        format!("https://api.github.com/repos/{repo}/releases/latest"),
    ];

    let cdn_suffix = cdn_err
        .as_deref()
        .map(|e| format!("（直连 release-meta.json 失败：{e}）"))
        .unwrap_or_default();

    let mut rel_json_opt: Option<serde_json::Value> = None;
    let mut last_err = String::new();
    for (idx, url) in endpoints.iter().enumerate() {
        let mut req = api_client
            .get(url)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28");
        if let Some(ref tok) = gh_token {
            req = req.header("Authorization", format!("Bearer {tok}"));
        }
        match req.send().await {
            Ok(resp) if resp.status().is_success() => {
                rel_json_opt = Some(
                    resp.json::<serde_json::Value>()
                        .await
                        .map_err(|e| format!("解析 GitHub Release JSON 失败: {e}"))?,
                );
                break;
            }
            Ok(resp) if resp.status().as_u16() == 404 && idx == 0 => {
                last_err = "未找到 desktop-latest 发布，尝试回退 latest".to_string();
                continue;
            }
            Ok(resp) if resp.status().as_u16() == 403 => {
                let msg = if gh_token.is_none() {
                    format!(
                        "GitHub API 匿名限流 (HTTP 403)，请稍后重试或配置 MODEL_VAULT_GITHUB_TOKEN / 使用 NAS 本地发布源{cdn_suffix}"
                    )
                } else {
                    format!(
                        "GitHub API 访问受限 (HTTP 403)，可能触发限流或令牌权限不足{cdn_suffix}"
                    )
                };
                return Err(msg);
            }
            Ok(resp) => {
                return Err(format!(
                    "GitHub API 返回 HTTP {}{cdn_suffix}",
                    resp.status().as_u16()
                ));
            }
            Err(e) => {
                return Err(format!("无法连接 GitHub Releases: {e}{cdn_suffix}"));
            }
        }
    }

    let rel_json = rel_json_opt.ok_or_else(|| {
        if last_err.is_empty() {
            format!("未找到可用的 GitHub Release{cdn_suffix}")
        } else {
            format!("{last_err}{cdn_suffix}")
        }
    })?;

    let tag_name = rel_json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned);
    let published_at = rel_json
        .get("published_at")
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned);
    let html_url = rel_json
        .get("html_url")
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("https://github.com/{repo}/releases"));
    let body = rel_json
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let assets = rel_json
        .get("assets")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let mut meta_opt: Option<ReleaseMetaJson> = None;
    let mut sha_map: HashMap<String, String> = HashMap::new();
    let mut checksum_src: Option<String> = None;

    // 1. Try authoritative release-meta.json
    if let Some(meta_url) = assets.iter().find_map(|a| {
        let name = a.get("name")?.as_str()?;
        if name.eq_ignore_ascii_case("release-meta.json") {
            a.get("browser_download_url")?.as_str().map(ToOwned::to_owned)
        } else {
            None
        }
    }) {
        if validate_github_download_url(&meta_url).is_ok() {
            if let Ok(mr) = dl_client.get(&meta_url).send().await {
                if mr.status().is_success() {
                    if let Ok(parsed) = mr.json::<ReleaseMetaJson>().await {
                        for a in &parsed.assets {
                            if is_valid_sha256_hex(&a.sha256) {
                                sha_map.insert(a.name.to_ascii_lowercase(), a.sha256.to_ascii_lowercase());
                            }
                        }
                        if !sha_map.is_empty() {
                            checksum_src = Some("release-meta.json".to_string());
                        }
                        meta_opt = Some(parsed);
                    }
                }
            }
        }
    }

    // 2. Fallback to SHA256SUMS.txt
    if sha_map.is_empty() {
        if let Some(sums_url) = assets.iter().find_map(|a| {
            let name = a.get("name")?.as_str()?;
            if name.eq_ignore_ascii_case("SHA256SUMS.txt") {
                a.get("browser_download_url")?.as_str().map(ToOwned::to_owned)
            } else {
                None
            }
        }) {
            if validate_github_download_url(&sums_url).is_ok() {
                if let Ok(sr) = dl_client.get(&sums_url).send().await {
                    if sr.status().is_success() {
                        if let Ok(txt) = sr.text().await {
                            let parsed = parse_sha256sums_text(&txt);
                            if !parsed.is_empty() {
                                sha_map = parsed;
                                checksum_src = Some("SHA256SUMS.txt".to_string());
                            }
                        }
                    }
                }
            }
        }
    }

    let mut best: Option<(u8, DesktopUpdateAssetInfo)> = None;
    for a in &assets {
        let Some(name) = a.get("name").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(dl_url) = a.get("browser_download_url").and_then(|v| v.as_str()) else {
            continue;
        };
        let size_bytes = a.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
        let lower = name.to_ascii_lowercase();
        let Some(kind) = classify_github_asset_kind(name) else {
            continue;
        };
        let prio = asset_priority_for_mode(install_mode, kind);
        if prio >= 99 {
            continue;
        }
        let sha256 = sha_map.get(&lower).cloned();
        let info = DesktopUpdateAssetInfo {
            name: name.to_string(),
            kind: kind.to_string(),
            size_bytes,
            download_url: dl_url.to_string(),
            sha256,
            source: "github".to_string(),
        };
        match &best {
            Some((prev_p, _)) if *prev_p <= prio => {}
            _ => best = Some((prio, info)),
        }
    }

    let body_commit = extract_commit_sha_from_release_body(&body);
    let release_notes = if body.trim().is_empty() {
        None
    } else {
        Some(body)
    };

    Ok(GithubUpdateCandidate {
        selected_asset: best.map(|(_, info)| info),
        meta: meta_opt,
        checksum_source: checksum_src,
        tag_name,
        body_commit,
        published_at,
        release_notes,
        html_url,
    })
}

pub async fn check_desktop_update(
    state: Arc<AppState>,
    prefer_source: Option<String>,
) -> Result<DesktopUpdateCheckResult, ApiError> {
    let prefer = prefer_source
        .as_deref()
        .unwrap_or("auto")
        .trim()
        .to_ascii_lowercase();
    let prefer = match prefer.as_str() {
        "nas" | "github" => prefer,
        _ => "auto".to_string(),
    };

    let exe_path = std::env::current_exe().unwrap_or_default();
    let (install_mode, can_self_update, cannot_update_reason) = detect_install_mode(&exe_path);
    let current_version = env!("CARGO_PKG_VERSION").to_string();
    let current_commit_full = current_build_commit_full().to_string();
    let current_commit = short_sha(&current_commit_full);
    let current_build_time = current_build_time().to_string();
    let repo = resolve_github_repo();
    let default_page_url = format!("https://github.com/{repo}/releases");

    let (nas_base_opt, nas_auth) = resolve_nas_base_and_auth(&state);

    let mut errors: Vec<String> = Vec::new();
    let mut selected_asset: Option<DesktopUpdateAssetInfo> = None;
    let mut latest_version: Option<String> = None;
    let mut latest_tag: Option<String> = None;
    let mut latest_commit_full: Option<String> = None;
    let mut published_at: Option<String> = None;
    let mut release_notes: Option<String> = None;
    let mut release_page_url = default_page_url.clone();
    let mut checksum_verified_source: Option<String> = None;
    let mut source_used = "none".to_string();

    if prefer != "github" {
        if let Some(ref nas_base) = nas_base_opt {
            match fetch_nas_update_candidate(nas_base, &nas_auth, install_mode).await {
                Ok((asset_opt, meta_opt, csum_src, notes_opt, pub_opt)) => {
                    if let Some(asset) = asset_opt {
                        selected_asset = Some(asset);
                        checksum_verified_source = csum_src;
                        if let Some(m) = meta_opt {
                            if !m.version.trim().is_empty() {
                                latest_version = Some(m.version.trim().to_string());
                            }
                            if !m.commit_sha.trim().is_empty() {
                                latest_commit_full = Some(m.commit_sha.trim().to_ascii_lowercase());
                            } else if !m.short_sha.trim().is_empty() {
                                latest_commit_full = Some(m.short_sha.trim().to_ascii_lowercase());
                            }
                            if !m.tag_name.trim().is_empty() {
                                latest_tag = Some(m.tag_name.trim().to_string());
                            }
                            if !m.built_at.trim().is_empty() {
                                published_at = Some(m.built_at.trim().to_string());
                            }
                        }
                        if published_at.is_none() {
                            published_at = pub_opt;
                        }
                        release_notes = notes_opt;
                        source_used = "nas".to_string();
                    } else if prefer == "nas" {
                        errors.push("NAS 本地发布目录中暂无匹配的桌面客户端安装包".to_string());
                    }
                }
                Err(e) => errors.push(format!("NAS 检查失败: {e}")),
            }
        } else if prefer == "nas" {
            errors.push("未配置远端 NAS 地址 (remoteVaultUrl)".to_string());
        }
    }

    if selected_asset.is_none() && prefer != "nas" {
        match fetch_github_update_candidate(&repo, install_mode).await {
            Ok(cand) => {
                release_page_url = cand.html_url;
                latest_tag = cand.tag_name;
                published_at = cand.published_at;
                release_notes = cand.release_notes;
                if let Some(m) = cand.meta {
                    if !m.version.trim().is_empty() {
                        latest_version = Some(m.version.trim().to_string());
                    }
                    if !m.commit_sha.trim().is_empty() {
                        latest_commit_full = Some(m.commit_sha.trim().to_ascii_lowercase());
                    } else if !m.short_sha.trim().is_empty() {
                        latest_commit_full = Some(m.short_sha.trim().to_ascii_lowercase());
                    }
                    if published_at.is_none() && !m.built_at.trim().is_empty() {
                        published_at = Some(m.built_at.trim().to_string());
                    }
                }
                if latest_commit_full.is_none() {
                    latest_commit_full = cand.body_commit;
                }
                if cand.selected_asset.is_some() {
                    selected_asset = cand.selected_asset;
                    checksum_verified_source = cand.checksum_source;
                    source_used = "github".to_string();
                } else {
                    errors.push("GitHub Release 中未找到匹配的 Windows 安装包".to_string());
                }
            }
            Err(e) => errors.push(format!("GitHub 检查失败: {e}")),
        }
    }

    let latest_commit = latest_commit_full.as_deref().map(short_sha);
    let update_available = is_commit_update_available(
        &current_version,
        &current_commit_full,
        latest_version.as_deref(),
        latest_commit_full.as_deref(),
        selected_asset.is_some(),
    );

    let err_out = if selected_asset.is_none() && !errors.is_empty() {
        Some(errors.join("；"))
    } else {
        None
    };

    Ok(DesktopUpdateCheckResult {
        current_version,
        current_commit,
        current_commit_full,
        current_build_time,
        install_mode: install_mode.to_string(),
        exe_path: exe_path.to_string_lossy().to_string(),
        can_self_update,
        cannot_update_reason,
        update_available,
        latest_version,
        latest_tag,
        latest_commit,
        latest_commit_full,
        published_at,
        release_notes,
        release_page_url,
        selected_asset,
        checksum_verified_source,
        source_used,
        checked_at: Utc::now().to_rfc3339(),
        error: err_out,
    })
}

// -----------------------------------------------------------------------------
// Safe ZIP Extraction (Zip-Slip + Symlink + Size/Count Guard)
// -----------------------------------------------------------------------------

pub fn verify_mz_header(path: &Path) -> Result<(), String> {
    let mut f = fs::File::open(path).map_err(|e| format!("无法打开文件校验 PE 头: {e}"))?;
    let mut magic = [0u8; 2];
    f.read_exact(&mut magic)
        .map_err(|e| format!("读取文件 PE 头失败: {e}"))?;
    if magic != *b"MZ" {
        return Err(format!(
            "文件 '{}' 不是有效的 Windows 可执行文件（缺少 MZ 头）",
            path.display()
        ));
    }
    Ok(())
}

pub fn extract_portable_zip_safe(zip_path: &Path, extract_dir: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(extract_dir)
        .map_err(|e| format!("创建解压目录失败 '{}': {e}", extract_dir.display()))?;
    let file = fs::File::open(zip_path)
        .map_err(|e| format!("打开便携包 ZIP 失败 '{}': {e}", zip_path.display()))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| format!("解析便携包 ZIP 失败: {e}"))?;

    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(format!(
            "便携包条目数超限 ({} > {MAX_ZIP_ENTRIES})",
            archive.len()
        ));
    }

    let mut total_unpacked: u64 = 0;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("读取 ZIP 条目 #{i} 失败: {e}"))?;
        let raw_name = entry.name().to_string();
        if raw_name.contains('\0') || raw_name.starts_with('/') || raw_name.starts_with('\\') {
            return Err(format!("ZIP 包含非法绝对路径条目: '{raw_name}'"));
        }
        if let Some(mode) = entry.unix_mode() {
            if (mode & 0o170000) == 0o120000 {
                return Err(format!("ZIP 禁止包含符号链接条目: '{raw_name}'"));
            }
        }
        // Validate every segment against zip-slip & drive prefixes
        let mut rel_parts: Vec<String> = Vec::new();
        for seg in raw_name.split(['/', '\\']) {
            if seg.is_empty() {
                continue;
            }
            if seg == "." || seg == ".." || seg.contains(':') {
                return Err(format!("ZIP 包含危险路径穿越条目: '{raw_name}'"));
            }
            rel_parts.push(seg.to_string());
        }
        if rel_parts.is_empty() {
            continue;
        }
        let mut dest = extract_dir.to_path_buf();
        for p in &rel_parts {
            dest.push(p);
        }
        if !dest.starts_with(extract_dir) {
            return Err(format!("ZIP 条目越界: '{raw_name}'"));
        }

        if entry.is_dir() {
            fs::create_dir_all(&dest)
                .map_err(|e| format!("创建解压子目录失败 '{}': {e}", dest.display()))?;
            continue;
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("创建解压父目录失败 '{}': {e}", parent.display()))?;
        }

        let mut out_file = fs::File::create(&dest)
            .map_err(|e| format!("写入解压文件失败 '{}': {e}", dest.display()))?;
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = entry
                .read(&mut buf)
                .map_err(|e| format!("读取解压内容失败 '{raw_name}': {e}"))?;
            if n == 0 {
                break;
            }
            total_unpacked = total_unpacked.saturating_add(n as u64);
            if total_unpacked > MAX_ZIP_UNPACKED_BYTES {
                return Err("便携包解压体积超过 512 MiB 安全上限".to_string());
            }
            out_file
                .write_all(&buf[..n])
                .map_err(|e| format!("落盘解压文件失败 '{}': {e}", dest.display()))?;
        }
    }

    let exe_candidate = extract_dir.join("mmd-vault-manager.exe");
    if !exe_candidate.is_file() {
        return Err("便携包中缺少 mmd-vault-manager.exe".to_string());
    }
    verify_mz_header(&exe_candidate)?;
    Ok(exe_candidate)
}

// -----------------------------------------------------------------------------
// Static Data-Driven PowerShell Apply Script (Zero Path Interpolation!)
// -----------------------------------------------------------------------------

pub fn generate_apply_script() -> &'static str {
    r#"param(
  [Parameter(Mandatory = $true)]
  [string]$PlanPath
)

$ErrorActionPreference = "Stop"

$script:logPath = Join-Path $env:TEMP "mmd-vault-last-update.log"
$plan = $null
$exePath = ""
$exeDir = ""

function Write-UpdateLog {
  param([string]$Message)
  try {
    if ([string]::IsNullOrWhiteSpace($script:logPath)) { return }
    $ts = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ss.fffZ")
    $line = "[$ts] $Message"
    $parent = Split-Path -Parent $script:logPath
    if (-not [string]::IsNullOrWhiteSpace($parent) -and -not (Test-Path -LiteralPath $parent)) {
      New-Item -ItemType Directory -Path $parent -Force -ErrorAction SilentlyContinue | Out-Null
    }
    Add-Content -LiteralPath $script:logPath -Value $line -Encoding UTF8 -ErrorAction SilentlyContinue
  } catch {
  }
}

function Get-AppProcessesInDir {
  param(
    [string]$Dir,
    [string[]]$Names
  )
  if ([string]::IsNullOrWhiteSpace($Dir)) { return @() }
  $prefix = $Dir.TrimEnd('\', '/') + '\'
  $results = @()
  $procs = Get-Process -Name $Names -ErrorAction SilentlyContinue
  foreach ($proc in $procs) {
    $pp = $null
    try { $pp = $proc.Path } catch { $pp = $null }
    if (-not [string]::IsNullOrWhiteSpace($pp) -and $pp.StartsWith($prefix, [System.StringComparison]::OrdinalIgnoreCase)) {
      $results += [PSCustomObject]@{
        Id   = $proc.Id
        Name = $proc.ProcessName
        Path = $pp
      }
    }
  }
  return @($results)
}

function Test-FileUnlocked {
  param([string]$Path)
  if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $true }
  $fs = $null
  try {
    $fs = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::ReadWrite, [System.IO.FileShare]::None)
    return $true
  } catch [System.UnauthorizedAccessException] {
    Write-UpdateLog "No direct write access to $Path (may require elevation): $($_.Exception.Message)"
    return $true
  } catch {
    return $false
  } finally {
    if ($null -ne $fs) {
      $fs.Close()
      $fs.Dispose()
    }
  }
}

function Get-Sha256OrEmpty {
  param([string]$Path)
  if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return "" }
  try {
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256 -ErrorAction Stop).Hash.ToLowerInvariant()
  } catch {
    return ""
  }
}

function Start-AppIfNotRunning {
  param(
    [string]$TargetExePath,
    [string]$TargetExeDir,
    [string]$Reason
  )
  if ([string]::IsNullOrWhiteSpace($TargetExePath) -or -not (Test-Path -LiteralPath $TargetExePath -PathType Leaf)) {
    Write-UpdateLog "Relaunch skipped ($Reason): executable not found at $TargetExePath"
    return
  }
  $running = @(Get-AppProcessesInDir -Dir $TargetExeDir -Names @("mmd-vault-manager"))
  if ($running.Count -gt 0) {
    $pids = ($running | ForEach-Object { $_.Id }) -join ","
    Write-UpdateLog "Relaunch skipped ($Reason): app already running (pid=$pids)"
    return
  }
  try {
    $rp = Start-Process -FilePath $TargetExePath -WorkingDirectory $TargetExeDir -PassThru
    Write-UpdateLog "Relaunched app ($Reason): pid=$($rp.Id), path=$TargetExePath"
  } catch {
    Write-UpdateLog "Failed to relaunch app ($Reason): $($_.Exception.Message)"
  }
}

try {
  $plan = Get-Content -LiteralPath $PlanPath -Raw -Encoding UTF8 | ConvertFrom-Json
  if ($null -ne $plan.logPath -and -not [string]::IsNullOrWhiteSpace([string]$plan.logPath)) {
    $script:logPath = [string]$plan.logPath
  }
  if (Test-Path -LiteralPath $script:logPath -PathType Leaf) {
    try {
      if ((Get-Item -LiteralPath $script:logPath -ErrorAction Stop).Length -gt 1048576) {
        Clear-Content -LiteralPath $script:logPath -ErrorAction SilentlyContinue
      }
    } catch {
    }
  }

  $targetPid = [int]$plan.pid
  $exePath = [string]$plan.exePath
  $exeDir = [string]$plan.exeDir
  if ([string]::IsNullOrWhiteSpace($exeDir) -and -not [string]::IsNullOrWhiteSpace($exePath)) {
    $exeDir = Split-Path -Parent $exePath
  }
  $allowReinstall = [bool]$plan.allowSameVersionReinstall

  Write-UpdateLog "=== Starting desktop self-update (mode=$($plan.mode), targetPid=$targetPid, allowSameVersionReinstall=$allowReinstall) ==="
  Write-UpdateLog "planPath=$PlanPath, exePath=$exePath, exeDir=$exeDir, logPath=$($script:logPath)"

  $deadline = (Get-Date).AddSeconds(12)
  while ((Get-Date) -lt $deadline) {
    $proc = Get-Process -Id $targetPid -ErrorAction SilentlyContinue
    if ($null -eq $proc) { break }
    Start-Sleep -Milliseconds 250
  }

  $stillRunning = Get-Process -Id $targetPid -ErrorAction SilentlyContinue
  if ($null -ne $stillRunning) {
    Write-UpdateLog "Target PID $targetPid still running after 12s; invoking Stop-Process -Force"
    Stop-Process -Id $targetPid -Force -ErrorAction SilentlyContinue
    $forceDeadline = (Get-Date).AddSeconds(5)
    while ((Get-Date) -lt $forceDeadline) {
      $proc = Get-Process -Id $targetPid -ErrorAction SilentlyContinue
      if ($null -eq $proc) { break }
      Start-Sleep -Milliseconds 200
    }
    if ($null -ne (Get-Process -Id $targetPid -ErrorAction SilentlyContinue)) {
      Write-UpdateLog "WARNING: Target PID $targetPid remained alive after forced stop"
    } else {
      Write-UpdateLog "Target PID $targetPid stopped after Stop-Process -Force"
    }
  } else {
    Write-UpdateLog "Target PID $targetPid exited gracefully"
  }

  $stragglers = @(Get-AppProcessesInDir -Dir $exeDir -Names @("mmd-vault-manager", "vault-server"))
  foreach ($sp in $stragglers) {
    if ($sp.Id -eq $PID) { continue }
    Write-UpdateLog "Stopping lingering process $($sp.Name) (pid=$($sp.Id), path=$($sp.Path))"
    Stop-Process -Id $sp.Id -Force -ErrorAction SilentlyContinue
  }
  if ($stragglers.Count -gt 0) {
    Start-Sleep -Milliseconds 500
  }

  if (Test-Path -LiteralPath $exePath -PathType Leaf) {
    $lockDeadline = (Get-Date).AddSeconds(10)
    $unlocked = $false
    while ((Get-Date) -lt $lockDeadline) {
      if (Test-FileUnlocked -Path $exePath) {
        $unlocked = $true
        break
      }
      Start-Sleep -Milliseconds 250
    }
    if ($unlocked) {
      Write-UpdateLog "File lock check passed: $exePath"
    } else {
      Write-UpdateLog "WARNING: File lock check timed out after 10s: $exePath"
    }
  } else {
    Write-UpdateLog "Target exe not present before update: $exePath"
  }

  $beforeHash = Get-Sha256OrEmpty -Path $exePath
  Write-UpdateLog "Before SHA256: $beforeHash"

  if ($plan.mode -eq "portable") {
    $extractedDir = [string]$plan.extractedDir
    $exeBackup = Join-Path $exeDir "mmd-vault-manager.exe.old"
    $workerDir = Join-Path $exeDir "python\model_vault_worker"
    $workerBackup = Join-Path $exeDir "python\model_vault_worker.old"

    if (Test-Path -LiteralPath $exeBackup) { Remove-Item -LiteralPath $exeBackup -Force -ErrorAction SilentlyContinue }
    if (Test-Path -LiteralPath $workerBackup) { Remove-Item -LiteralPath $workerBackup -Recurse -Force -ErrorAction SilentlyContinue }

    $didBackupExe = $false
    $didBackupWorker = $false
    try {
      if (Test-Path -LiteralPath $exePath) {
        Move-Item -LiteralPath $exePath -Destination $exeBackup -Force
        $didBackupExe = $true
      }
      if (Test-Path -LiteralPath $workerDir) {
        Move-Item -LiteralPath $workerDir -Destination $workerBackup -Force
        $didBackupWorker = $true
      }
      Get-ChildItem -LiteralPath $extractedDir -Force | ForEach-Object {
        Copy-Item -LiteralPath $_.FullName -Destination $exeDir -Recurse -Force
      }
    } catch {
      Write-UpdateLog "Portable copy failed, rolling back: $($_.Exception.Message)"
      if ($didBackupExe -and (Test-Path -LiteralPath $exeBackup)) {
        if (Test-Path -LiteralPath $exePath) { Remove-Item -LiteralPath $exePath -Force -ErrorAction SilentlyContinue }
        Move-Item -LiteralPath $exeBackup -Destination $exePath -Force
      }
      if ($didBackupWorker -and (Test-Path -LiteralPath $workerBackup)) {
        if (Test-Path -LiteralPath $workerDir) { Remove-Item -LiteralPath $workerDir -Recurse -Force -ErrorAction SilentlyContinue }
        Move-Item -LiteralPath $workerBackup -Destination $workerDir -Force
      }
      throw
    }

    Start-Sleep -Milliseconds 300
    $afterHash = Get-Sha256OrEmpty -Path $exePath
    Write-UpdateLog "Portable update applied: beforeHash=$beforeHash, afterHash=$afterHash"
    Start-AppIfNotRunning -TargetExePath $exePath -TargetExeDir $exeDir -Reason "portable-complete"
    Start-Sleep -Milliseconds 600
    if (Test-Path -LiteralPath $exeBackup) { Remove-Item -LiteralPath $exeBackup -Force -ErrorAction SilentlyContinue }
    if (Test-Path -LiteralPath $workerBackup) { Remove-Item -LiteralPath $workerBackup -Recurse -Force -ErrorAction SilentlyContinue }
  } else {
    $installerPath = [string]$plan.installerPath
    if ([string]::IsNullOrWhiteSpace($installerPath) -or -not (Test-Path -LiteralPath $installerPath -PathType Leaf)) {
      throw "NSIS installer not found: $installerPath"
    }

    Write-UpdateLog "Launching NSIS installer passively: $installerPath /P /UPDATE"
    $p = Start-Process -FilePath $installerPath -ArgumentList @("/P", "/UPDATE") -Wait -PassThru
    Start-Sleep -Milliseconds 600
    $afterHash = Get-Sha256OrEmpty -Path $exePath
    Write-UpdateLog "NSIS passive run completed: exitCode=$($p.ExitCode), beforeHash=$beforeHash, afterHash=$afterHash"

    $replaced = ($p.ExitCode -eq 0) -and (-not [string]::IsNullOrEmpty($afterHash)) -and ([string]::IsNullOrEmpty($beforeHash) -or ($afterHash -ne $beforeHash) -or $allowReinstall)
    if (-not $replaced) {
      Write-UpdateLog "Passive NSIS update did not confirm replacement (exitCode=$($p.ExitCode), beforeHash=$beforeHash, afterHash=$afterHash, allowSameVersionReinstall=$allowReinstall); starting interactive fallback installer."
      $p2 = Start-Process -FilePath $installerPath -Wait -PassThru
      Start-Sleep -Milliseconds 600
      $afterHash = Get-Sha256OrEmpty -Path $exePath
      Write-UpdateLog "NSIS interactive fallback completed: exitCode=$($p2.ExitCode), afterHash=$afterHash"
    }

    Start-AppIfNotRunning -TargetExePath $exePath -TargetExeDir $exeDir -Reason "nsis-complete"
  }
} catch {
  Write-UpdateLog "ERROR: $($_.Exception.Message)"
  if (-not [string]::IsNullOrWhiteSpace($exePath)) {
    Start-AppIfNotRunning -TargetExePath $exePath -TargetExeDir $exeDir -Reason "error-recovery"
  }
} finally {
  Write-UpdateLog "=== Desktop self-update script finished ==="
  if ($plan -and $plan.stagingDir -and (Test-Path -LiteralPath $plan.stagingDir)) {
    Start-Sleep -Milliseconds 400
    Remove-Item -LiteralPath $plan.stagingDir -Recurse -Force -ErrorAction SilentlyContinue
  }
}
"#
}

fn write_update_plan_and_script(staging_dir: &Path, plan: &UpdatePlan) -> Result<(PathBuf, PathBuf), String> {
    let plan_path = staging_dir.join("plan.json");
    let script_path = staging_dir.join("apply-update.ps1");
    let plan_bytes = serde_json::to_vec_pretty(plan)
        .map_err(|e| format!("序列化升级计划失败: {e}"))?;
    fs::write(&plan_path, plan_bytes)
        .map_err(|e| format!("写入升级计划失败 '{}': {e}", plan_path.display()))?;

    // Write UTF-8 WITH BOM so Windows PowerShell 5.1 reads it cleanly
    let mut script_bytes = vec![0xEF, 0xBB, 0xBF];
    script_bytes.extend_from_slice(generate_apply_script().as_bytes());
    fs::write(&script_path, script_bytes)
        .map_err(|e| format!("写入升级脚本失败 '{}': {e}", script_path.display()))?;
    Ok((script_path, plan_path))
}

#[cfg(windows)]
fn resolve_powershell_exe() -> PathBuf {
    if let Some(root) = std::env::var_os("SystemRoot") {
        let candidate = PathBuf::from(root)
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe");
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from("powershell.exe")
}

#[cfg(windows)]
fn spawn_detached_apply_script(script_path: &Path, plan_path: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

    let ps_exe = resolve_powershell_exe();
    std::process::Command::new(ps_exe)
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-File",
            &script_path.to_string_lossy(),
            "-PlanPath",
            &plan_path.to_string_lossy(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP)
        .spawn()
        .map_err(|e| format!("启动原地升级脚本失败: {e}"))?;
    Ok(())
}

#[cfg(not(windows))]
fn spawn_detached_apply_script(_script_path: &Path, _plan_path: &Path) -> Result<(), String> {
    Err("原地自动替换升级仅支持 Windows 桌面客户端".to_string())
}

// -----------------------------------------------------------------------------
// End-to-End Safe Update Execution
// -----------------------------------------------------------------------------

pub async fn start_desktop_self_update_with_exit(
    state: Arc<AppState>,
    request: DesktopUpdateStartRequest,
    on_restart: Box<dyn FnOnce() + Send + 'static>,
) -> Result<DesktopUpdateProgress, String> {
    if UPDATE_IN_FLIGHT
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("已有正在进行的桌面客户端升级任务，请稍候。".to_string());
    }
    let guard = InFlightGuard;

    set_progress(DesktopUpdateProgress {
        stage: "checking".to_string(),
        message: "正在检查最新桌面客户端版本与校验信息...".to_string(),
        downloaded_bytes: 0,
        total_bytes: None,
        percent: None,
        target_asset_name: None,
        target_commit: None,
        error: None,
        updated_at: Utc::now().to_rfc3339(),
    });

    let fail = |msg: String| -> Result<DesktopUpdateProgress, String> {
        set_progress(DesktopUpdateProgress {
            stage: "error".to_string(),
            message: msg.clone(),
            downloaded_bytes: 0,
            total_bytes: None,
            percent: None,
            target_asset_name: None,
            target_commit: None,
            error: Some(msg.clone()),
            updated_at: Utc::now().to_rfc3339(),
        });
        Err(msg)
    };

    let check = match check_desktop_update(Arc::clone(&state), request.prefer_source).await {
        Ok(c) => c,
        Err(e) => return fail(e.message),
    };

    if !check.can_self_update {
        return fail(
            check
                .cannot_update_reason
                .unwrap_or_else(|| "当前安装模式不支持原地升级".to_string()),
        );
    }

    let allow_reinstall = request.allow_same_version_reinstall.unwrap_or(false);
    if !check.update_available && !allow_reinstall {
        return fail("当前已是最新版本，无需升级".to_string());
    }

    let Some(asset) = check.selected_asset.clone() else {
        return fail("未找到匹配的 Windows 客户端更新包".to_string());
    };

    // FAIL-CLOSED SHA-256 requirement!
    let expected_sha = match asset.sha256.as_deref().map(|s| s.trim().to_ascii_lowercase()) {
        Some(h) if is_valid_sha256_hex(&h) => h,
        _ => {
            return fail(
                "更新包缺少可信 SHA-256 校验值（release-meta.json / SHA256SUMS.txt），已拒绝安装以保障安全。"
                    .to_string(),
            );
        }
    };

    let safe_name = match make_safe_asset_file_name(&asset.name) {
        Ok(n) => n,
        Err(e) => return fail(e),
    };

    let (nas_base_opt, nas_auth) = resolve_nas_base_and_auth(&state);
    let validated_url = if asset.source == "github" {
        match validate_github_download_url(&asset.download_url) {
            Ok(u) => u,
            Err(e) => return fail(e),
        }
    } else if asset.source == "nas" {
        let Some(ref base) = nas_base_opt else {
            return fail("未配置远端 NAS 地址".to_string());
        };
        match validate_nas_download_url(&asset.download_url, base) {
            Ok(u) => u,
            Err(e) => return fail(e),
        }
    } else {
        return fail(format!("不支持的更新来源: '{}'", asset.source));
    };

    let dl_client = match build_allowlisted_client(&asset.source, nas_base_opt.as_deref()) {
        Ok(c) => c,
        Err(e) => return fail(e),
    };

    let staging_dir = std::env::temp_dir().join(format!("mmd-vault-update-{}", Uuid::new_v4()));
    if let Err(e) = fs::create_dir_all(&staging_dir) {
        return fail(format!("创建临时升级目录失败: {e}"));
    }
    let downloaded_path = staging_dir.join(&safe_name);

    // Move staging cleanup & rest of update onto a background task so IPC returns immediately
    let target_commit = check.latest_commit.clone();
    let initial = set_progress(DesktopUpdateProgress {
        stage: "downloading".to_string(),
        message: format!("正在下载 {safe_name}..."),
        downloaded_bytes: 0,
        total_bytes: if asset.size_bytes > 0 { Some(asset.size_bytes) } else { None },
        percent: Some(0.0),
        target_asset_name: Some(safe_name.clone()),
        target_commit: target_commit.clone(),
        error: None,
        updated_at: Utc::now().to_rfc3339(),
    });

    let install_mode = check.install_mode.clone();
    let exe_path_str = check.exe_path.clone();
    let is_nas = asset.source == "nas";
    let asset_kind = asset.kind.clone();
    let asset_size = asset.size_bytes;
    let transfers = Arc::clone(&state.transfers);
    let transfer_task_id = format!("desktop-update-{}", Uuid::new_v4());
    transfers.start_task(
        &transfer_task_id,
        "desktop_update",
        format!("客户端原地升级：{safe_name}"),
        "download",
        if asset_size > 0 { Some(asset_size) } else { None },
        None,
        None,
        false,
    );

    tokio::spawn(async move {
        let _guard = guard;
        let run_res: Result<(), String> = async {
            let mut req = dl_client.get(&validated_url);
            if is_nas {
                req = apply_remote_auth(req, &nas_auth);
            }
            let mut resp = req
                .send()
                .await
                .map_err(|e| format!("下载更新包失败: {e}"))?;
            if !resp.status().is_success() {
                return Err(format!("下载更新包返回 HTTP {}", resp.status().as_u16()));
            }
            let total_opt = resp
                .content_length()
                .filter(|&n| n > 0)
                .or_else(|| if asset_size > 0 { Some(asset_size) } else { None });
            transfers.update_task(
                &transfer_task_id,
                Some("downloading"),
                Some(&format!("正在下载 {safe_name}...")),
                Some(0.0),
                Some(0),
                Some(total_opt),
                None,
                None,
            );

            let mut out_file = fs::File::create(&downloaded_path)
                .map_err(|e| format!("创建更新包缓存文件失败: {e}"))?;
            let mut hasher = Sha256::new();
            let mut downloaded: u64 = 0;

            while let Some(chunk) = resp
                .chunk()
                .await
                .map_err(|e| format!("下载数据流中断: {e}"))?
            {
                out_file
                    .write_all(&chunk)
                    .map_err(|e| format!("写入更新包缓存失败: {e}"))?;
                hasher.update(&chunk);
                let chunk_len = chunk.len() as u64;
                downloaded = downloaded.saturating_add(chunk_len);
                let pct = total_opt.map(|t| ((downloaded as f64 / t as f64) * 100.0).min(100.0));
                transfers.record_task_download_bytes(&transfer_task_id, chunk_len);
                transfers.update_task(
                    &transfer_task_id,
                    Some("downloading"),
                    None,
                    total_opt.map(|t| (downloaded as f64 / t as f64).min(1.0)),
                    Some(downloaded),
                    None,
                    None,
                    None,
                );
                update_progress_fields(|p| {
                    p.stage = "downloading".to_string();
                    p.downloaded_bytes = downloaded;
                    p.total_bytes = total_opt;
                    p.percent = pct;
                });
            }
            out_file
                .sync_all()
                .map_err(|e| format!("刷新更新包缓存失败: {e}"))?;
            drop(out_file);

            transfers.update_task(
                &transfer_task_id,
                Some("verifying"),
                Some("正在校验更新包 SHA-256 完整性..."),
                Some(1.0),
                None,
                None,
                None,
                None,
            );
            update_progress_fields(|p| {
                p.stage = "verifying".to_string();
                p.message = "正在校验更新包 SHA-256 完整性...".to_string();
                p.percent = Some(100.0);
            });

            let actual_sha = hasher.finalize_hex();
            if actual_sha != expected_sha {
                return Err(format!(
                    "SHA-256 校验失败（期望 {expected_sha}，实际 {actual_sha}），已中止并清理临时文件"
                ));
            }

            let exe_path = PathBuf::from(&exe_path_str);
            let exe_dir = exe_path
                .parent()
                .ok_or_else(|| "无法确定可执行文件目录".to_string())?
                .to_path_buf();
            let log_path = if is_dir_writable(&exe_dir) {
                exe_dir.join("last-update.log")
            } else {
                std::env::temp_dir().join("mmd-vault-last-update.log")
            };
            let log_path_str = log_path.to_string_lossy().to_string();

            let plan = if asset_kind == "portable_zip" && install_mode == "portable" {
                transfers.update_task(
                    &transfer_task_id,
                    Some("extracting"),
                    Some("正在安全解压便携包..."),
                    Some(1.0),
                    None,
                    None,
                    None,
                    None,
                );
                update_progress_fields(|p| {
                    p.stage = "extracting".to_string();
                    p.message = "正在安全解压便携包...".to_string();
                });
                let extract_dir = staging_dir.join("extracted");
                let dl_clone = downloaded_path.clone();
                let ext_clone = extract_dir.clone();
                tokio::task::spawn_blocking(move || extract_portable_zip_safe(&dl_clone, &ext_clone))
                    .await
                    .map_err(|e| format!("解压任务异常: {e}"))??;
                UpdatePlan {
                    mode: "portable".to_string(),
                    pid: std::process::id(),
                    exe_path: exe_path.to_string_lossy().to_string(),
                    exe_dir: exe_dir.to_string_lossy().to_string(),
                    installer_path: None,
                    extracted_dir: Some(extract_dir.to_string_lossy().to_string()),
                    staging_dir: staging_dir.to_string_lossy().to_string(),
                    allow_same_version_reinstall: allow_reinstall,
                    log_path: log_path_str,
                }
            } else {
                verify_mz_header(&downloaded_path)?;
                UpdatePlan {
                    mode: "nsis".to_string(),
                    pid: std::process::id(),
                    exe_path: exe_path.to_string_lossy().to_string(),
                    exe_dir: exe_dir.to_string_lossy().to_string(),
                    installer_path: Some(downloaded_path.to_string_lossy().to_string()),
                    extracted_dir: None,
                    staging_dir: staging_dir.to_string_lossy().to_string(),
                    allow_same_version_reinstall: allow_reinstall,
                    log_path: log_path_str,
                }
            };

            transfers.update_task(
                &transfer_task_id,
                Some("installing"),
                Some("正在启动原地替换安装程序..."),
                Some(1.0),
                None,
                None,
                None,
                None,
            );
            update_progress_fields(|p| {
                p.stage = "installing".to_string();
                p.message = "正在启动原地替换安装程序...".to_string();
            });
            let (script_path, plan_path) = write_update_plan_and_script(&staging_dir, &plan)?;
            spawn_detached_apply_script(&script_path, &plan_path)?;

            transfers.finish_task(&transfer_task_id, "succeeded", "升级程序已接管，即将自动重启");
            update_progress_fields(|p| {
                p.stage = "restarting".to_string();
                p.message = "升级程序已接管，即将自动关闭并重启…".to_string();
            });
            Ok(())
        }
        .await;

        match run_res {
            Ok(()) => {
                tokio::time::sleep(Duration::from_millis(450)).await;
                on_restart();
            }
            Err(err_msg) => {
                let _ = fs::remove_dir_all(&staging_dir);
                transfers.finish_task(&transfer_task_id, "failed", &err_msg);
                update_progress_fields(|p| {
                    p.stage = "error".to_string();
                    p.message = err_msg.clone();
                    p.error = Some(err_msg);
                });
            }
        }
    });

    Ok(initial)
}

// -----------------------------------------------------------------------------
// Desktop-Only Read-Only HTTP Routes
// -----------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopUpdateCheckQuery {
    pub prefer_source: Option<String>,
}

pub fn desktop_update_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/v2/desktop/update/check",
            get(handle_http_desktop_update_check),
        )
        .route(
            "/api/v2/desktop/update/status",
            get(handle_http_desktop_update_status),
        )
}

async fn handle_http_desktop_update_check(
    State(state): State<Arc<AppState>>,
    Query(query): Query<DesktopUpdateCheckQuery>,
) -> Result<Json<DesktopUpdateCheckResult>, ApiError> {
    if state.runtime_mode() != "desktop" {
        return Err(ApiError::forbidden(
            "桌面端更新检查接口仅在桌面客户端 (desktop) 模式下可用。",
        ));
    }
    let res = check_desktop_update(state, query.prefer_source).await?;
    Ok(Json(res))
}

async fn handle_http_desktop_update_status(
    State(state): State<Arc<AppState>>,
) -> Result<Json<DesktopUpdateProgress>, ApiError> {
    if state.runtime_mode() != "desktop" {
        return Err(ApiError::forbidden(
            "桌面端更新状态接口仅在桌面客户端 (desktop) 模式下可用。",
        ));
    }
    Ok(Json(get_desktop_update_status()))
}

// -----------------------------------------------------------------------------
// Unit Tests
// -----------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn sha256_hex(data: &[u8]) -> String {
        let mut h = Sha256::new();
        h.update(data);
        h.finalize_hex()
    }

    #[test]
    fn sha256_matches_nist_vectors_and_streaming() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            sha256_hex(b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu"),
            "cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1"
        );
        let mut stream_h = Sha256::new();
        for chunk in b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu".chunks(7) {
            stream_h.update(chunk);
        }
        assert_eq!(
            stream_h.finalize_hex(),
            "cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1"
        );
    }

    #[test]
    fn parses_sha256sums_body_commit_and_update_availability() {
        let hash_a = "a".repeat(64);
        let hash_b = "b".repeat(64);
        let sums = format!(
            "# comment\n{hash_a}  MMD-Vault-Manager_0.1.0_x64-setup.exe\n{hash_b} *./portable.zip\nbadhash ignored.exe\n"
        );
        let map = parse_sha256sums_text(&sums);
        assert_eq!(map.get("mmd-vault-manager_0.1.0_x64-setup.exe"), Some(&hash_a));
        assert_eq!(map.get("portable.zip"), Some(&hash_b));
        assert!(!map.contains_key("ignored.exe"));

        let body = "### Release\n- **Commit**: `0123abc` (`0123abcdef0123456789abcdef0123456789abcd`)\n";
        assert_eq!(
            extract_commit_sha_from_release_body(body).as_deref(),
            Some("0123abcdef0123456789abcdef0123456789abcd")
        );

        assert!(!is_commit_update_available(
            "0.1.0",
            "0123abcdef0123456789abcdef0123456789abcd",
            Some("0.1.0"),
            Some("0123abcdef0123456789abcdef0123456789abcd"),
            true
        ));
        assert!(is_commit_update_available(
            "0.1.0",
            "0123abcdef",
            Some("0.1.0"),
            Some("deadbeef0123456789abcdef0123456789abcdef"),
            true
        ));
        assert!(is_commit_update_available("0.1.0", "unknown", Some("0.1.0"), None, true));
        assert!(!is_commit_update_available("0.1.0", "unknown", Some("0.2.0"), None, false));
    }

    #[test]
    fn enforces_github_and_nas_download_allowlists() {
        assert!(validate_github_download_url(
            "https://github.com/AiMiDi/MMD-Vault/releases/download/desktop-latest/setup.exe"
        )
        .is_ok());
        assert!(validate_github_download_url(
            "https://objects.githubusercontent.com/github-production-release-asset-2e65be/file"
        )
        .is_ok());
        assert!(validate_github_download_url("http://github.com/a/b").is_err());
        assert!(validate_github_download_url("https://evil.example.com/setup.exe").is_err());
        assert!(validate_github_download_url("https://github.com.evil.com/setup.exe").is_err());

        let base = "https://nas.example.com:17420";
        assert!(validate_nas_download_url(
            "https://nas.example.com:17420/api/v2/client-releases/local/setup.exe",
            base
        )
        .is_ok());
        assert!(validate_nas_download_url(
            "https://evil.example.com/api/v2/client-releases/local/setup.exe",
            base
        )
        .is_err());
        assert!(validate_nas_download_url(
            "https://nas.example.com:17420/api/v2/client-releases/local/../secret",
            base
        )
        .is_err());
        assert!(validate_nas_download_url(
            "https://nas.example.com:17420/api/library",
            base
        )
        .is_err());
        assert!(validate_nas_download_url(
            "https://nas.example.com/vault/api/v2/client-releases/local/setup.exe",
            "https://nas.example.com/vault"
        )
        .is_ok());
        assert_eq!(asset_priority_for_mode("portable", "portable_zip"), 0);
        assert_eq!(asset_priority_for_mode("portable", "installer_nsis"), 1);
        assert_eq!(asset_priority_for_mode("portable", "msi"), 99);
        assert_eq!(asset_priority_for_mode("installed_nsis", "installer_nsis"), 0);
        assert_eq!(asset_priority_for_mode("installed_nsis", "msi"), 99);
        assert_eq!(asset_priority_for_mode("installed_nsis", "executable"), 99);
    }

    #[test]
    fn zip_extraction_blocks_traversal_and_extracts_valid_portable_zip() {
        let tmp = TempDir::new().unwrap();

        for bad_entry in ["../evil.exe", "/abs.exe", "C:\\evil.exe"] {
            let zpath = tmp.path().join("bad.zip");
            let f = fs::File::create(&zpath).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            zw.start_file(bad_entry, zip::write::SimpleFileOptions::default())
                .unwrap();
            zw.write_all(b"MZbad").unwrap();
            zw.finish().unwrap();
            let out = tmp.path().join("bad_out");
            assert!(
                extract_portable_zip_safe(&zpath, &out).is_err(),
                "expected zip-slip rejection for '{bad_entry}'"
            );
        }

        let good_zip = tmp.path().join("good.zip");
        let f = fs::File::create(&good_zip).unwrap();
        let mut zw = zip::ZipWriter::new(f);
        zw.start_file("mmd-vault-manager.exe", zip::write::SimpleFileOptions::default())
            .unwrap();
        zw.write_all(b"MZfake-exe-binary").unwrap();
        zw.start_file(
            "python/model_vault_worker/__init__.py",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zw.write_all(b"# worker\n").unwrap();
        zw.finish().unwrap();

        let good_out = tmp.path().join("good_out");
        let exe = extract_portable_zip_safe(&good_zip, &good_out).unwrap();
        assert_eq!(exe, good_out.join("mmd-vault-manager.exe"));
        assert!(good_out.join("python/model_vault_worker/__init__.py").is_file());
    }

    #[test]
    fn apply_script_and_plan_use_json_data_with_zero_path_interpolation() {
        let tmp = TempDir::new().unwrap();
        let sentinel_path = r"C:\Weird Path With $(whoami) & 'Quotes'\mmd-vault-manager.exe";
        let log_path = tmp.path().join("last-update.log").to_string_lossy().to_string();
        let plan = UpdatePlan {
            mode: "portable".to_string(),
            pid: 4242,
            exe_path: sentinel_path.to_string(),
            exe_dir: r"C:\Weird Dir".to_string(),
            installer_path: None,
            extracted_dir: Some(tmp.path().join("extracted").to_string_lossy().to_string()),
            staging_dir: tmp.path().to_string_lossy().to_string(),
            allow_same_version_reinstall: true,
            log_path: log_path.clone(),
        };
        let (script_path, plan_path) = write_update_plan_and_script(tmp.path(), &plan).unwrap();
        let script_bytes = fs::read(&script_path).unwrap();
        assert!(script_bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
        let script_text = String::from_utf8(script_bytes[3..].to_vec()).unwrap();
        assert!(!script_text.contains(sentinel_path));
        assert!(!script_text.contains("$(whoami)"));
        assert!(script_text.contains("ConvertFrom-Json"));
        assert!(script_text.contains("\"/P\""));
        assert!(script_text.contains("\"/UPDATE\""));
        assert!(script_text.contains("last-update.log"));
        assert!(script_text.contains("Stop-Process"));
        assert!(script_text.contains("Get-FileHash"));
        assert!(script_text.contains("[System.IO.File]::Open("));
        assert!(script_text.contains("Write-UpdateLog"));
        assert!(!script_text.contains("\"/S\""));

        let parsed: UpdatePlan = serde_json::from_slice(&fs::read(&plan_path).unwrap()).unwrap();
        assert_eq!(parsed.exe_path, sentinel_path);
        assert_eq!(parsed.pid, 4242);
        assert!(parsed.allow_same_version_reinstall);
        assert_eq!(parsed.log_path, log_path);

        // Verify PowerShell 5.1 AST parses cleanly with zero errors and no PS7-only operators
        for forbidden in [" ?? ", "?.", " && ", " || "] {
            assert!(
                !script_text.contains(forbidden),
                "unexpected PS7+ operator '{forbidden}' in apply script"
            );
        }
        #[cfg(windows)]
        {
            let ps_check = std::process::Command::new(resolve_powershell_exe())
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    &format!(
                        "$errors = $null; $tokens = $null; $src = [System.IO.File]::ReadAllText('{}', [System.Text.Encoding]::UTF8); [void][System.Management.Automation.Language.Parser]::ParseInput($src, [ref]$tokens, [ref]$errors); if ($errors.Count -gt 0) {{ $errors | ForEach-Object {{ Write-Error $_.Message }}; exit 1 }}",
                        script_path.to_string_lossy().replace('\'', "''")
                    ),
                ])
                .output()
                .expect("run Windows PowerShell 5.1 AST parse check");
            assert!(
                ps_check.status.success(),
                "PowerShell 5.1 parse failed: stdout={} stderr={}",
                String::from_utf8_lossy(&ps_check.stdout),
                String::from_utf8_lossy(&ps_check.stderr)
            );
        }
    }

    #[test]
    fn builds_direct_candidate_from_release_meta_with_strict_validation() {
        let sha_setup = "1".repeat(64);
        let sha_portable = "2".repeat(64);
        let sha_msi = "3".repeat(64);
        let sample_meta: ReleaseMetaJson = serde_json::from_value(serde_json::json!({
            "version": "0.1.0",
            "commitSha": "500238d7b77963a06f60ed39a2708acc50af41c2",
            "shortSha": "500238d",
            "builtAt": "2026-12-29T09:39:51Z",
            "tagName": "desktop-latest",
            "assets": [
                {
                    "name": "MMD-Vault-Manager_0.1.0_x64-setup.exe",
                    "kind": "installer_nsis",
                    "sizeBytes": 21190791,
                    "sha256": sha_setup
                },
                {
                    "name": "MMD-Vault-Manager_0.1.0_x64_en-US.msi",
                    "kind": "msi",
                    "sizeBytes": 30126080,
                    "sha256": sha_msi
                },
                {
                    "name": "MMD-Vault-Manager_0.1.0_x64-portable.zip",
                    "kind": "portable_zip",
                    "sizeBytes": 16898081,
                    "sha256": sha_portable
                }
            ]
        }))
        .expect("deserialize release meta");

        // installed_nsis selects setup.exe with exact URL, sha256, checksum_source
        let nsis_cand = build_candidate_from_release_meta(
            "AiMiDi/MMD-Vault",
            sample_meta.clone(),
            "installed_nsis",
        )
        .expect("nsis candidate ok");
        let nsis_asset = nsis_cand.selected_asset.expect("nsis asset");
        assert_eq!(nsis_asset.name, "MMD-Vault-Manager_0.1.0_x64-setup.exe");
        assert_eq!(nsis_asset.kind, "installer_nsis");
        assert_eq!(nsis_asset.size_bytes, 21190791);
        assert_eq!(
            nsis_asset.download_url,
            "https://github.com/AiMiDi/MMD-Vault/releases/download/desktop-latest/MMD-Vault-Manager_0.1.0_x64-setup.exe"
        );
        assert_eq!(nsis_asset.sha256.as_deref(), Some(sha_setup.as_str()));
        assert_eq!(nsis_asset.source, "github");
        assert_eq!(
            nsis_cand.checksum_source.as_deref(),
            Some("release-meta.json")
        );
        assert_eq!(
            nsis_cand.published_at.as_deref(),
            Some("2026-12-29T09:39:51Z")
        );
        assert_eq!(
            nsis_cand.html_url,
            "https://github.com/AiMiDi/MMD-Vault/releases/tag/desktop-latest"
        );
        assert_eq!(nsis_cand.tag_name.as_deref(), Some("desktop-latest"));

        // portable selects portable.zip
        let portable_cand = build_candidate_from_release_meta(
            "AiMiDi/MMD-Vault",
            sample_meta,
            "portable",
        )
        .expect("portable candidate ok");
        let portable_asset = portable_cand.selected_asset.expect("portable asset");
        assert_eq!(
            portable_asset.name,
            "MMD-Vault-Manager_0.1.0_x64-portable.zip"
        );
        assert_eq!(portable_asset.kind, "portable_zip");
        assert_eq!(portable_asset.size_bytes, 16898081);
        assert_eq!(
            portable_asset.download_url,
            "https://github.com/AiMiDi/MMD-Vault/releases/download/desktop-latest/MMD-Vault-Manager_0.1.0_x64-portable.zip"
        );
        assert_eq!(portable_asset.sha256.as_deref(), Some(sha_portable.as_str()));

        // unsafe asset name alone is rejected
        let unsafe_asset_meta = ReleaseMetaJson {
            version: "0.1.0".to_string(),
            tag_name: "desktop-latest".to_string(),
            assets: vec![ReleaseMetaAssetJson {
                name: "../evil-setup.exe".to_string(),
                size_bytes: 100,
                sha256: sha_setup.clone(),
            }],
            ..Default::default()
        };
        assert!(build_candidate_from_release_meta(
            "AiMiDi/MMD-Vault",
            unsafe_asset_meta,
            "installed_nsis"
        )
        .is_err());

        // invalid SHA-256 is rejected (and skipped in favor of valid fallback in portable mode)
        let bad_sha_only = ReleaseMetaJson {
            version: "0.1.0".to_string(),
            tag_name: "desktop-latest".to_string(),
            assets: vec![ReleaseMetaAssetJson {
                name: "MMD-Vault-Manager_0.1.0_x64-setup.exe".to_string(),
                size_bytes: 100,
                sha256: "not-a-valid-sha256".to_string(),
            }],
            ..Default::default()
        };
        assert!(build_candidate_from_release_meta(
            "AiMiDi/MMD-Vault",
            bad_sha_only,
            "installed_nsis"
        )
        .is_err());

        let mixed_portable_meta = ReleaseMetaJson {
            version: "0.1.0".to_string(),
            tag_name: "v0.1.0".to_string(),
            assets: vec![
                ReleaseMetaAssetJson {
                    name: "MMD-Vault-Manager_0.1.0_x64-portable.zip".to_string(),
                    size_bytes: 100,
                    sha256: "deadbeef".to_string(),
                },
                ReleaseMetaAssetJson {
                    name: "MMD-Vault-Manager_0.1.0_x64-setup.exe".to_string(),
                    size_bytes: 200,
                    sha256: sha_setup.clone(),
                },
            ],
            ..Default::default()
        };
        let fallback_cand = build_candidate_from_release_meta(
            "AiMiDi/MMD-Vault",
            mixed_portable_meta,
            "portable",
        )
        .expect("falls back to valid setup.exe");
        assert_eq!(
            fallback_cand.selected_asset.unwrap().name,
            "MMD-Vault-Manager_0.1.0_x64-setup.exe"
        );

        // unsafe tag names are rejected
        for bad_tag in ["../evil", "v1/../../x", "tag?foo=bar", ".hidden"] {
            let bad_tag_meta = ReleaseMetaJson {
                version: "0.1.0".to_string(),
                tag_name: bad_tag.to_string(),
                assets: vec![ReleaseMetaAssetJson {
                    name: "MMD-Vault-Manager_0.1.0_x64-setup.exe".to_string(),
                    size_bytes: 200,
                    sha256: sha_setup.clone(),
                }],
                ..Default::default()
            };
            assert!(
                build_candidate_from_release_meta(
                    "AiMiDi/MMD-Vault",
                    bad_tag_meta,
                    "installed_nsis"
                )
                .is_err(),
                "expected rejection for tag '{bad_tag}'"
            );
        }
    }
}
